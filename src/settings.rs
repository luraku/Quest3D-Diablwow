//! TSK-199 / TSK-205 / TSK-206 -- Panneau des réglages visuels et graphiques accessible via la touche dédiée 'O'
//! (Streaming relief/distance de vue, FOV caméra, curseur de vitesse de déplacement, filtres post-processing temps réel, exposition, éclairage).
//!
//! TSK-459 phase 3 : le rendu egui (`settings_ui_system`) a été retiré et
//! remplacé par le portage FrameXML natif
//! `settings_native::settings_native_ui_system` (`SettingsFrame`, onglets
//! Vidéo/Audio). Ce module ne conserve que les ressources d'état
//! (`VisualOptionsOpen`, `PlayerMovementSpeed`, `GraphicFilter`,
//! `QuestTrailOption`), le raccourci clavier et les systèmes d'application
//! continue (`apply_graphic_filter_system`, `update_fog_system`).

use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use bevy::render::view::ColorGrading;

use crate::coords::ADT_TILE_YD;
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_entities::PlayerStats;
use crate::tiles::ViewDistance;

/// État d'ouverture du panneau des options visuelles (touche 'O')
#[derive(Resource, Default)]
pub struct VisualOptionsOpen(pub bool);

/// TSK-205 -- Vitesse de déplacement configurable du joueur
#[derive(Resource)]
pub struct PlayerMovementSpeed {
    pub walk_speed: f32,
    pub run_speed: f32,
}

impl Default for PlayerMovementSpeed {
    fn default() -> Self {
        Self {
            walk_speed: 2.5,
            run_speed: 7.0, // Vitesse standard WoW officiel par défaut
        }
    }
}

/// TSK-762 -- vitesses imposées par le serveur (`SMSG_FORCE_*_CHANGE`), en yards par seconde,
/// dans l'ordre de `quest3d_net::world::speed_change::TYPES_VITESSE`. `None` tant que le
/// serveur n'a rien annoncé. La course du serveur inclut déjà monture et forme : quand elle
/// est connue, elle remplace les bonus locaux au lieu de s'y ajouter.
#[derive(Resource, Default)]
pub struct VitessesServeur(pub [Option<f32>; 9]);

impl VitessesServeur {
    const COURSE_DE_BASE: f32 = 7.0;

    pub fn enregistrer(&mut self, type_vitesse: quest3d_net::world::speed_change::TypeVitesse, vitesse: f32) {
        self.0[type_vitesse.indice()] = Some(vitesse);
    }

    /// Facteur à appliquer à la vitesse de base du joueur (course serveur / 7 yd/s).
    pub fn facteur_de_course(&self) -> Option<f32> {
        self.0[quest3d_net::world::speed_change::TypeVitesse::Course.indice()].map(|v| v / Self::COURSE_DE_BASE)
    }

    /// TSK-949 : facteur de vol (vitesse de vol serveur / 7 yd/s), `None` tant que le serveur
    /// n'a rien annonce.
    pub fn facteur_de_vol(&self) -> Option<f32> {
        self.0[quest3d_net::world::speed_change::TypeVitesse::Vol.indice()].map(|v| v / Self::COURSE_DE_BASE)
    }
}

/// TSK-762 C04 -- dernière vitesse annoncée par le serveur pour chaque AUTRE unité
/// (`SMSG_SPLINE_SET_*`, `MSG_MOVE_SET_*`), dans l'ordre de `TYPES_VITESSE`. Aucun
/// consommateur pour l'instant : l'animation d'une unité distante se déduit de son
/// déplacement mesuré (`net_entities.rs`), cet état sert aux critères suivants.
#[derive(Resource, Default)]
pub struct VitessesDesUnites(pub std::collections::HashMap<u64, [Option<f32>; 9]>);

impl VitessesDesUnites {
    pub fn enregistrer(&mut self, guid: u64, type_vitesse: quest3d_net::world::speed_change::TypeVitesse, vitesse: f32) {
        self.0.entry(guid).or_default()[type_vitesse.indice()] = Some(vitesse);
    }

    /// TSK-943 : la vitesse annoncee pour une unite (celle du vehicule pilote).
    pub fn vitesse(&self, guid: u64, type_vitesse: quest3d_net::world::speed_change::TypeVitesse) -> Option<f32> {
        self.0.get(&guid).and_then(|v| v[type_vitesse.indice()])
    }
}

/// TSK-762 C08 -- états de mouvement des autres unités (`SMSG_SPLINE_MOVE_*`), un champ de bits
/// par GUID (`EtatDeSpline::bit`). Aucun consommateur encore : racine, survol, nage, vol et
/// gravité de ces unités ne changent pas leur rendu.
#[derive(Resource, Default)]
pub struct EtatsDesUnites(pub std::collections::HashMap<u64, u8>);

impl EtatsDesUnites {
    pub fn appliquer(&mut self, guid: u64, etat: quest3d_net::world::spline_state::EtatDeSpline, actif: bool) {
        let bits = self.0.entry(guid).or_insert(0);
        if actif {
            *bits |= etat.bit();
        } else {
            *bits &= !etat.bit();
        }
    }

    #[cfg(test)]
    pub fn actif(&self, guid: u64, etat: quest3d_net::world::spline_state::EtatDeSpline) -> bool {
        self.0.get(&guid).is_some_and(|b| b & etat.bit() != 0)
    }
}

/// TSK-762 C04 -- oublie les unités qui ne sont plus suivies (détruites ou hors de vue).
pub fn purger_vitesses_des_unites_system(
    tracked: Res<crate::net_entities::TrackedEntities>,
    mut vitesses: ResMut<VitessesDesUnites>,
    mut etats: ResMut<EtatsDesUnites>,
) {
    if tracked.is_changed() {
        vitesses.0.retain(|guid, _| tracked.0.contains_key(guid));
        etats.0.retain(|guid, _| tracked.0.contains_key(guid));
    }
}

/// TSK-762 C05 -- le serveur a-t-il retiré au joueur le contrôle de son personnage
/// (`SMSG_CLIENT_CONTROL_UPDATE` : étourdissement, peur, charme, véhicule) ? Distinct de l'état
/// de contrôle des sorts locaux (`CrowdControlState`) : deux sources, deux états, pas de
/// remise à zéro de l'un par l'autre.
#[derive(Resource)]
pub struct ControleDuJoueur {
    pub rendu: bool,
    /// TSK-762 C06 : immobilisation imposée (`SMSG_FORCE_MOVE_ROOT`). On peut tourner la caméra,
    /// pas se déplacer.
    pub enracine: bool,
    /// TSK-941 : passager d'un vehicule : l'avatar suit le vehicule, le clavier ne le deplace plus.
    pub en_vehicule: bool,
    /// TSK-943 : unite dont le serveur a donne le controle au joueur (`SMSG_CLIENT_CONTROL_UPDATE`
    /// pour un autre GUID : le vehicule pilote). Ses mouvements partent sous ce GUID.
    pub mover: Option<u64>,
    /// TSK-944 : trajectoire imposee par le serveur en cours (vol en taxi, charge) : l'avatar la
    /// suit, le clavier ne le deplace plus.
    pub en_trajectoire: bool,
    /// TSK-949 : le serveur a accorde le vol (`SMSG_MOVE_SET_CAN_FLY`, monture volante dans une
    /// zone ou l'on vole) ; sans lui, les drapeaux de vol ne partent jamais.
    pub vol_autorise: bool,
    /// TSK-984 lot V : survol de cinematique en cours : la camera vole, le clavier ne deplace pas.
    pub en_cinematique: bool,
    /// TSK-995 : etats imposes par le serveur (`SMSG_MOVE_WATER_WALK`, `FEATHER_FALL`, `SET_HOVER`,
    /// `GRAVITY_DISABLE`, `SET_COLLISION_HGT`), accuses puis gardes pour la physique et les drapeaux.
    pub marche_sur_l_eau: bool,
    pub chute_lente: bool,
    pub vol_stationnaire: bool,
    pub sans_gravite: bool,
    pub hauteur_de_collision: f32,
}

impl Default for ControleDuJoueur {
    fn default() -> Self {
        Self { rendu: true, enracine: false, en_vehicule: false, mover: None, en_trajectoire: false, vol_autorise: false, en_cinematique: false, marche_sur_l_eau: false, chute_lente: false, vol_stationnaire: false, sans_gravite: false, hauteur_de_collision: 2.03 }
    }
}

impl ControleDuJoueur {
    pub fn peut_bouger(&self) -> bool {
        self.rendu && !self.enracine && !self.en_vehicule && !self.en_trajectoire && !self.en_cinematique
    }

    /// TSK-943 : le vehicule que le joueur pilote (controle recu pour une autre unite, et le joueur
    /// est passager d'un vehicule).
    pub fn pilote(&self) -> Option<u64> {
        if self.en_vehicule { self.mover } else { None }
    }

    /// Applique un root/unroot du serveur ; même règle que `appliquer` pour l'unité visée.
    pub fn enraciner(&mut self, guid: u64, guid_du_joueur: u64, enracine: bool) -> bool {
        if guid != guid_du_joueur {
            return false;
        }
        self.enracine = enracine;
        true
    }

    /// Applique une mise à jour du serveur. Pour le personnage du joueur : son contrôle. Pour une
    /// autre unité (charme, véhicule, TSK-943) : elle devient le `mover` (ou cesse de l'être) sans
    /// toucher au contrôle du personnage ; rend `false` dans ce cas.
    pub fn appliquer(&mut self, guid: u64, guid_du_joueur: u64, autorise: bool) -> bool {
        if guid != guid_du_joueur {
            if autorise {
                self.mover = Some(guid);
            } else if self.mover == Some(guid) {
                self.mover = None;
            }
            return false;
        }
        self.rendu = autorise;
        true
    }
}

/// TSK-206 -- Modes de filtres graphiques Post-Processing en temps réel
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GraphicFilterMode {
    #[default]
    Standard,          // Rendu WoW classique naturel
    CartoonCelShading, // 🎨 Rendu Cartoon / Cel-Shading (lignes tranchées, couleurs vives, forts contrastes)
    FantasyVibrant,    // ✨ Fantasy Féerique (couleurs saturées et chaudes, ciels éclatants)
    CinematicRealistic,// 🎬 Cinématique Réaliste (Tone-mapping ACES, contraste dramatique, tons froids)
    FilmNoirVintage,   // 🎞️ Film Noir & Vintage (Monochrome contrasté, ombres d'encre, ambiance rétro)
    StealthShadows,    // 👤 Vision des Ombres / Furtivité (Noir & blanc désaturé, contraste spectral sombre)
}

/// Ressource de filtre graphique actif
#[derive(Resource, Default)]
pub struct GraphicFilter(pub GraphicFilterMode);

/// TSK-947 -- anticrenelage de la camera principale : 0 aucun, 1 MSAA x2, 2 MSAA x4 (defaut de
/// Bevy), 3 MSAA x8, 4 FXAA, 5 SMAA. Le TAA demande les prepasses de profondeur et de vecteurs de
/// mouvement : non propose.
#[derive(Resource, Clone, Copy, PartialEq, Eq)]
pub struct AntiCrenelage(pub u8);

impl Default for AntiCrenelage {
    fn default() -> Self {
        Self(2)
    }
}

/// TSK-1167 : option « Lumiere RT » (`quest3dSolari`) voulue par le joueur ; effective selon le socle.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct LumiereRt(pub bool);

/// TSK-1168 : option DLSS (`quest3dDlss`) voulue : 0 coupe, 1 auto, 2 DLAA, 3 qualite, 4 equilibre, 5 performance.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct DlssVoulu(pub u8);

pub const LIBELLES_ANTICRENELAGE: [&str; 6] = ["Aucun", "MSAA x2", "MSAA x4", "MSAA x8", "FXAA", "SMAA"];

/// TSK-1025 C03 : mode reellement applique. MSAA x8 est ramene a x4 quand la carte ne l'accepte pas
/// (le GPU de reference n'accepte que 1, 2 ou 4 echantillons sur `Rgba8UnormSrgb` : x8 etait une erreur
/// wgpu fatale) ; TSK-1160 : `msaa8` vient du socle. Avec la SSAO, tout MSAA devient FXAA (TSK-965).
pub fn mode_d_anticrenelage_effectif(mode: u8, ssao: bool, msaa8: bool) -> u8 {
    let mode = if mode == 3 && !msaa8 { 2 } else { mode };
    if ssao && matches!(mode, 1..=3) { 4 } else { mode }
}

/// Applique le mode d'anticrenelage choisi a la camera principale quand il change.
pub fn appliquer_l_anticrenelage_system(
    mode: Res<AntiCrenelage>,
    mut commands: Commands,
    camera: Query<(Entity, Has<bevy::pbr::ScreenSpaceAmbientOcclusion>), With<crate::split_screen::PrimaryCamera>>,
    mut applique: Local<Option<(u8, bool, bool, bool)>>,
    socle: Option<Res<crate::socle::SocleGraphique>>,
    lumiere_rt: Option<Res<LumiereRt>>,
    dlss: Option<Res<DlssVoulu>>,
) {
    // TSK-965 : l'occlusion ambiante (SSAO) ne supporte pas le MSAA : il est force a Off tant qu'elle est active.
    // TSK-1023 : on lit la SSAO posee sur la camera, pas la ressource. Un `SetCVar` venu du Lua entre les deux
    // systemes chaines remettait le MSAA une trame avant le retrait de la SSAO (erreur wgpu fatale).
    let Ok((entity, ssao_pose)) = camera.single() else { return };
    // TSK-1167 : Solari exige Msaa::Off, comme la SSAO.
    let ssao = ssao_pose || lumiere_rt.is_some_and(|l| crate::socle::solari_actif(&l, socle.as_deref()));
    // Le socle arrive au demarrage : le savoir change le mode effectif de x8.
    let msaa8 = socle.as_deref().is_some_and(|s| s.0.exigences(quest3d_socle::Fonctionnalite::Msaa8).is_ok());
    // TSK-1168 : DLSS fait l'anticrenelage ; ni MSAA ni FXAA/SMAA par-dessus.
    let par_dlss = dlss.is_some_and(|d| crate::socle::dlss_actif(&d, socle.as_deref()));
    if *applique == Some((mode.0, ssao, msaa8, par_dlss)) {
        return;
    }
    use bevy::anti_alias::{fxaa::Fxaa, smaa::Smaa};
    use bevy::render::view::Msaa;
    let mut cmd = commands.entity(entity);
    cmd.remove::<Fxaa>().remove::<Smaa>();
    let mode_effectif = if par_dlss { 0 } else { mode_d_anticrenelage_effectif(mode.0, ssao, msaa8) };
    match mode_effectif {
        0 => {
            cmd.insert(Msaa::Off);
        }
        1 => {
            cmd.insert(Msaa::Sample2);
        }
        4 => {
            cmd.insert((Msaa::Off, Fxaa::default()));
        }
        5 => {
            cmd.insert((Msaa::Off, Smaa::default()));
        }
        3 => {
            cmd.insert(Msaa::Sample8);
        }
        _ => {
            cmd.insert(Msaa::Sample4);
        }
    }
    let raison = match (mode.0, mode_effectif) {
        (m, e) if m == e => "",
        _ if par_dlss => " (DLSS actif)",
        (3, 2) => " (MSAA x8 ramene a x4)",
        _ => " (MSAA remplace par FXAA : SSAO ou lumiere RT active)",
    };
    info!("[rendu] anticrenelage : {}{}", LIBELLES_ANTICRENELAGE.get(mode_effectif as usize).unwrap_or(&"?"), raison);
    *applique = Some((mode.0, ssao, msaa8, par_dlss));
}

/// TSK-1025 : les caméras 2D posées sur la fenêtre (interface, cinématique) suivent le MSAA de la
/// caméra principale. Bevy ne partage la texture principale qu'entre caméras de même MSAA ; la caméra
/// d'interface (sans effacement, MSAA x4 par défaut) recopiait sinon sa propre texture et l'image 3D
/// n'arrivait jamais à l'écran (anticrénelage « Aucun », « MSAA x2 », FXAA, SMAA).
/// TSK-1026 : idem pour `Hdr` (le bloom l'impose a la camera principale et ne le retire pas) : sans lui,
/// la camera d'interface gardait sa propre texture et les barres de nom laissaient des trainees.
/// Les cameras d'interface partagent la texture principale de la camera 3D seulement si leur MSAA,
/// leur HDR et leurs usages de texture sont identiques (cle de `prepare_view_targets`) ; sinon chacune
/// dessine dans sa propre texture, jamais effacee : traînees des plaques et des icones (TSK-1025 MSAA,
/// TSK-1026 HDR, 2026-11-10 lumiere RT : Solari ajoute `STORAGE_BINDING` a la camera 3D).
/// TSK-1132 : hors du jeu, la reference est la camera 3D du menu (`MainMenuCamera`). Sans elle, apres une
/// deconnexion la camera d'interface gardait le MSAA, le HDR ou les usages de la camera du jeu (detruite),
/// ne partageait plus la texture de la camera du menu et recopiait par-dessus sa propre texture, jamais
/// effacee : derniere image du monde, HUD, ecran de connexion et boite « Retrieving character list »
/// empiles sous la selection des personnages, decor 3D du menu invisible.
#[allow(clippy::type_complexity)]
pub fn aligner_le_msaa_des_cameras_2d_system(
    mut commands: Commands,
    principale: Query<
        (&bevy::render::view::Msaa, Has<bevy::camera::Hdr>, Option<&bevy::camera::CameraMainTextureUsages>, Has<crate::split_screen::PrimaryCamera>),
        Or<(With<crate::split_screen::PrimaryCamera>, With<crate::MainMenuCamera>)>,
    >,
    mut cameras_2d: Query<
        (Entity, &mut bevy::render::view::Msaa, Has<bevy::camera::Hdr>, Option<&bevy::camera::CameraMainTextureUsages>),
        (With<Camera2d>, Without<crate::split_screen::PrimaryCamera>, Without<crate::MainMenuCamera>),
    >,
) {
    let Some((&msaa, hdr, usages)) = camera_de_reference(principale.iter().map(|(m, h, u, p)| ((m, h, u), p))) else { return };
    let usages = usages.map_or_else(|| bevy::camera::CameraMainTextureUsages::default().0, |u| u.0);
    for (e, mut m, hdr_2d, usages_2d) in &mut cameras_2d {
        m.set_if_neq(msaa);
        if hdr && !hdr_2d {
            commands.entity(e).insert(bevy::camera::Hdr);
        } else if !hdr && hdr_2d {
            commands.entity(e).remove::<bevy::camera::Hdr>();
        }
        let usages_2d = usages_2d.map_or_else(|| bevy::camera::CameraMainTextureUsages::default().0, |u| u.0);
        if usages_2d != usages {
            commands.entity(e).insert(bevy::camera::CameraMainTextureUsages(usages));
        }
    }
}

/// TSK-1132 : la camera principale du jeu si elle existe (une seule), sinon celle du menu (une seule).
fn camera_de_reference<T>(cameras: impl Iterator<Item = (T, bool)>) -> Option<T> {
    let (mut principales, mut menus) = (Vec::new(), Vec::new());
    for (c, principale) in cameras {
        if principale { principales.push(c) } else { menus.push(c) }
    }
    let unique = |mut v: Vec<T>| if v.len() == 1 { v.pop() } else { None };
    if principales.is_empty() { unique(menus) } else { unique(principales) }
}

/// TSK-965 : post-traitements modernes, tous a 0 par defaut (preset « fidele » : le rendu d'origine).
/// `ssao` 0 off, 1 faible, 2 eleve ; `bloom` 0 off, 1 naturel, 2 marque ; `tonemapping` 0 fidele
/// (`SomewhatBoringDisplayTransform`), 1 AgX, 2 TonyMcMapface, 3 epaule (TSK-1424) ; `ombres_douces` 0 materiel 2x2, 1 gaussien.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct PostTraitement {
    pub ssao: u8,
    pub bloom: u8,
    pub tonemapping: u8,
    pub ombres_douces: u8,
}

/// `quest3dTonemapping` : 0 fidele (`SomewhatBoringDisplayTransform`), 1 AgX, 2 TonyMcMapface,
/// 3 epaule (TSK-1424 : `Linear` chez Bevy, la courbe est la passe `tonemap_epaule`).
pub fn tonemapping_de_la_cvar(valeur: u8) -> bevy::core_pipeline::tonemapping::Tonemapping {
    use bevy::core_pipeline::tonemapping::Tonemapping;
    match valeur {
        1 => Tonemapping::AgX,
        2 => Tonemapping::TonyMcMapface,
        crate::tonemap_epaule::REGLAGE_EPAULE => Tonemapping::Linear,
        _ => Tonemapping::SomewhatBoringDisplayTransform,
    }
}

pub fn appliquer_le_post_traitement_system(
    post: Res<PostTraitement>,
    eau: Res<crate::water::QualiteDeLEau>,
    mut commands: Commands,
    camera: Query<Entity, With<crate::split_screen::PrimaryCamera>>,
    mut applique: Local<Option<(PostTraitement, u8)>>,
) {
    if *applique == Some((*post, eau.0)) {
        return;
    }
    let Ok(entity) = camera.single() else { return };
    use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
    use bevy::light::ShadowFilteringMethod;
    use bevy::pbr::{ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel};
    use bevy::post_process::bloom::Bloom;
    let mut cmd = commands.entity(entity);
    cmd.remove::<ScreenSpaceAmbientOcclusion>().remove::<Bloom>();
    match post.ssao {
        0 => {
            // L'eau (qualite >= 2, TSK-966) et l'occlusion GPU (TSK-841) posent aussi `DepthPrepass` :
            // la retirer ici pendant qu'un autre systeme la remet faisait diverger le bind group de la
            // vue et le pipeline PBR (« BindGroupLayout ... not compatible »), erreur wgpu fatale.
            // TSK-1023 : la retirer en cours de partie suffit aussi a cette erreur (qualite de l'eau 3 -> 0,
            // SSAO 0, 2026-11-02) : une fois posee, elle reste jusqu'au redemarrage.
            cmd.remove::<NormalPrepass>();
        }
        n => {
            let quality_level = if n == 1 { ScreenSpaceAmbientOcclusionQualityLevel::Low } else { ScreenSpaceAmbientOcclusionQualityLevel::High };
            cmd.insert((DepthPrepass, NormalPrepass, ScreenSpaceAmbientOcclusion { quality_level, ..default() }));
        }
    }
    match post.bloom {
        0 => {}
        1 => {
            cmd.insert(Bloom { intensity: 0.08, ..Bloom::NATURAL });
        }
        _ => {
            cmd.insert(Bloom { intensity: 0.2, ..Bloom::NATURAL });
        }
    }
    // TSK-1118 : le tonemapping n'est ecrit que par `apply_graphic_filter_system` (reglage ou filtre) :
    // deux ecrivains d'un meme composant donnaient un resultat qui dependait de l'ordre des systemes.
    cmd.insert(match post.ombres_douces {
        0 => ShadowFilteringMethod::Hardware2x2,
        _ => ShadowFilteringMethod::Gaussian,
    });
    info!("[rendu] post-traitement : {post:?}");
    *applique = Some((*post, eau.0));
}

/// TSK-222 -- Option d'activation du fil d'Ariane lumineux 3D pour les quêtes terminées
#[derive(Resource)]
pub struct QuestTrailOption(pub bool);

/// TSK-1148 : coupe par defaut (le client 3.3.5a n'a pas ce fil) ; Echap > Video > Quest3D > Interface.
impl Default for QuestTrailOption {
    fn default() -> Self {
        Self(false)
    }
}

/// Système de bascule du panneau d'options sur la touche configurée
pub fn visual_options_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut open: ResMut<VisualOptionsOpen>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    // TSK-677 : `=` et `O` etaient aussi acceptees en dur, en plus de la
    // touche choisie dans le menu -- qui annoncait donc une touche de moins
    // qu'il n'y en avait.
    let triggered = action_just_pressed(&bindings, &keys, Action::ToggleVisualOptions);

    if triggered {
        // TSK-651 : une touche, un menu (TSK-650). Des que le panneau du
        // client porte la categorie « Quest3D » (`options_quest3d`), la
        // touche l'ouvre sur cette categorie ; le panneau natif ne sert plus
        // qu'a l'interface sans Lua, ou le `VideoOptionsFrame` n'existe pas.
        let ouvert_par_le_client = lua_runtime
            .as_ref()
            .and_then(|r| r.0.read().ok())
            .and_then(|engine| {
                engine
                    .lua
                    .load(
                        r#"
                        if not (Quest3DOptionsPanel and VideoOptionsFrame and OptionsFrame_OpenToCategory) then
                            return false
                        end
                        if VideoOptionsFrame:IsShown() then
                            VideoOptionsFrame_Toggle()
                        else
                            VideoOptionsFrame_Toggle()
                            OptionsFrame_OpenToCategory(VideoOptionsFrame, "Quest3D")
                        end
                        return true
                    "#,
                    )
                    .eval::<bool>()
                    .map_err(|e| warn!("[options] ouverture du panneau du client en echec : {e}"))
                    .ok()
            })
            .unwrap_or(false);
        if ouvert_par_le_client {
            open.0 = false;
        } else {
            open.0 = !open.0;
        }
    }
}

/// TSK-206 -- Applique les profils de filtres graphiques et de post-processing en direct sur la caméra 3D
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn apply_graphic_filter_system(
    filter: Res<GraphicFilter>,
    player_stats: Option<Res<PlayerStats>>,
    mut camera_q: Query<(Entity, &mut ColorGrading, &mut DistanceFog, &mut Tonemapping), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut commands: Commands,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut sun_q: Query<&mut DirectionalLight>,
    post: Option<Res<PostTraitement>>,
    mut applique: Local<Option<(GraphicFilterMode, bool, u8)>>,
) {
    let Ok((camera, mut grading, mut fog, mut tonemapping)) = camera_q.single_mut() else {
        return;
    };

    let is_dead = player_stats.as_ref().map(|s| matches!(s.health, Some(0))).unwrap_or(false);
    // TSK-1118 : ecrit a chaque image, le tonemapping du filtre ecrasait celui de `quest3dTonemapping` pose
    // une fois par `appliquer_le_post_traitement_system` ; le resultat dependait de l'ordre des deux
    // systemes dans l'image (different en Bevy 0.19 et 0.20). On n'agit plus qu'a un changement.
    let reglage = post.as_ref().map_or(0, |p| p.tonemapping);
    let etat = (filter.0, is_dead, reglage);
    if applique.as_ref() == Some(&etat) {
        return;
    }
    *applique = Some(etat);

    // TSK-1424 : la courbe a epaule n'est pas un `Tonemapping` de Bevy : sa passe suit ce marqueur,
    // pose seulement quand le reglage la choisit et qu'aucun filtre ni la mort n'imposent le leur.
    if !is_dead && filter.0 == GraphicFilterMode::Standard && reglage == crate::tonemap_epaule::REGLAGE_EPAULE {
        commands.entity(camera).insert(crate::tonemap_epaule::TonemapEpaule);
    } else {
        commands.entity(camera).remove::<crate::tonemap_epaule::TonemapEpaule>();
    }

    if is_dead {
        grading.global.post_saturation = 0.0;
        grading.global.exposure = -0.2;
        fog.color = Color::srgb(0.65, 0.7, 0.75);
        *tonemapping = Tonemapping::TonyMcMapface;
        return;
    }

    match filter.0 {
        GraphicFilterMode::Standard => {
            grading.global.post_saturation = 1.0;
            grading.global.exposure = 0.0;
            grading.global.temperature = 0.0;
            grading.global.tint = 0.0;
            grading.global.hue = 0.0;
            grading.shadows.contrast = 1.0;
            grading.midtones.contrast = 1.0;
            grading.highlights.contrast = 1.0;
            // TSK-1118 : sans filtre, le tonemapping est celui du reglage (`quest3dTonemapping`).
            *tonemapping = tonemapping_de_la_cvar(reglage);
            ambient.color = Color::WHITE;
            for mut sun in sun_q.iter_mut() {
                sun.color = Color::WHITE;
            }
            fog.color = Color::srgb(0.75, 0.8, 0.85);
        }
        GraphicFilterMode::CartoonCelShading => {
            grading.global.post_saturation = 1.6;
            grading.global.exposure = 0.15;
            grading.global.temperature = 0.05;
            grading.shadows.contrast = 1.35;
            grading.midtones.contrast = 1.3;
            grading.highlights.contrast = 1.25;
            *tonemapping = Tonemapping::Reinhard;
            ambient.color = Color::srgb(1.0, 0.95, 0.9);
            for mut sun in sun_q.iter_mut() {
                sun.color = Color::srgb(1.0, 0.98, 0.92);
            }
            fog.color = Color::srgb(0.55, 0.75, 1.0);
        }
        GraphicFilterMode::FantasyVibrant => {
            grading.global.post_saturation = 1.8;
            grading.global.exposure = 0.2;
            grading.global.temperature = 0.15;
            grading.global.tint = 0.05;
            grading.shadows.contrast = 1.15;
            grading.midtones.contrast = 1.2;
            grading.highlights.contrast = 1.3;
            *tonemapping = Tonemapping::AgX;
            ambient.color = Color::srgb(1.0, 0.92, 0.82);
            for mut sun in sun_q.iter_mut() {
                sun.color = Color::srgb(1.0, 0.95, 0.85);
            }
            fog.color = Color::srgb(0.8, 0.7, 0.95);
        }
        GraphicFilterMode::CinematicRealistic => {
            grading.global.post_saturation = 0.85;
            grading.global.exposure = -0.1;
            grading.global.temperature = -0.1;
            grading.global.tint = -0.05;
            grading.shadows.contrast = 1.25;
            grading.midtones.contrast = 1.1;
            grading.highlights.contrast = 1.15;
            *tonemapping = Tonemapping::AcesFitted;
            ambient.color = Color::srgb(0.85, 0.9, 1.0);
            for mut sun in sun_q.iter_mut() {
                sun.color = Color::srgb(1.0, 0.98, 0.95);
            }
            fog.color = Color::srgb(0.55, 0.6, 0.7);
        }
        GraphicFilterMode::FilmNoirVintage => {
            grading.global.post_saturation = 0.0;
            grading.global.exposure = 0.1;
            grading.global.temperature = 0.1;
            grading.shadows.contrast = 1.5;
            grading.midtones.contrast = 1.4;
            grading.highlights.contrast = 1.3;
            *tonemapping = Tonemapping::SomewhatBoringDisplayTransform;
            ambient.color = Color::srgb(0.95, 0.9, 0.8);
            for mut sun in sun_q.iter_mut() {
                sun.color = Color::srgb(0.95, 0.92, 0.85);
            }
            fog.color = Color::srgb(0.25, 0.25, 0.28);
        }
        GraphicFilterMode::StealthShadows => {
            grading.global.post_saturation = 0.05; // Noir & blanc quasi total
            grading.global.exposure = -0.15;       // Ambiance sombre des ombres
            grading.global.temperature = -0.1;     // Légère froideur spectrale
            grading.global.tint = 0.1;
            grading.shadows.contrast = 1.65;       // Ombres très découpées
            grading.midtones.contrast = 1.35;
            grading.highlights.contrast = 1.2;
            *tonemapping = Tonemapping::AgX;
            ambient.color = Color::srgb(0.35, 0.4, 0.55);
            for mut sun in sun_q.iter_mut() {
                sun.color = Color::srgb(0.45, 0.5, 0.65);
            }
            fog.color = Color::srgb(0.12, 0.14, 0.18);
        }
    }
}

/// TSK-959 : le plan lointain de la camera principale suit la distance de vue (Bevy le laisse a
/// 1 000 unites par defaut, ce qui coupait les tuiles au-dela de deux rayons) : une tuile et demie
/// au-dela du rayon, jamais moins de 2 000.
pub fn update_far_plane_system(
    view_distance: Res<ViewDistance>,
    mut projections: Query<&mut Projection, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    vue_dessus: Option<Res<quest3d_vue_dessus::VueDessus>>,
) {
    // TSK-1439 : vue du dessus complete, l'horizon n'est jamais a l'ecran : plan lointain court.
    let voulu = if vue_dessus.is_some_and(|v| v.melange >= 1.0) {
        quest3d_vue_dessus::camera::PLAN_LOINTAIN
    } else {
        ((view_distance.radius as f32 + 1.5) * ADT_TILE_YD).max(2000.0)
    };
    for mut p in &mut projections {
        // TSK-991 (2026-12-04) : lire sans `DerefMut`. `&mut *p` marquait `Projection` changee a chaque
        // image sans changement ; en ecran partage, `recopier_le_reglage_system::<Projection>` la
        // reinserait alors a chaque image sur la camera 2.
        let a_changer = matches!(&*p, Projection::Perspective(pp) if (pp.far - voulu).abs() > 1.0);
        if a_changer {
            if let Projection::Perspective(pp) = &mut *p {
                pp.far = voulu;
            }
        }
    }
}

#[cfg(test)]
mod tsk991_plan_lointain {
    use super::*;

    /// Le plan lointain n'est ecrit (et `Projection` marquee changee) que s'il change.
    #[test]
    fn tsk991_le_plan_lointain_ne_marque_rien_sans_changement() {
        #[derive(Resource, Default)]
        struct Changements(u32);
        fn compter(q: Query<Ref<Projection>, With<crate::split_screen::PrimaryCamera>>, mut n: ResMut<Changements>) {
            if q.iter().any(|p| p.is_changed()) {
                n.0 += 1;
            }
        }
        let mut app = App::new();
        app.insert_resource(ViewDistance { radius: 3 }).init_resource::<Changements>();
        app.add_systems(Update, (update_far_plane_system, compter).chain());
        app.world_mut().spawn((Camera3d::default(), crate::split_screen::PrimaryCamera, Projection::Perspective(PerspectiveProjection::default())));
        for _ in 0..5 {
            app.update();
        }
        // Image 1 : ajout et plan pose ; images 2 a 5 : rien.
        assert_eq!(app.world().resource::<Changements>().0, 1);
        app.world_mut().resource_mut::<ViewDistance>().radius = 5;
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Changements>().0, 2, "un changement de distance : une seule marque");
    }

    /// TSK-1439 : la vue du dessus complete raccourcit le plan lointain ; presente mais sans effet,
    /// elle ne change rien.
    #[test]
    fn tsk1439_le_plan_lointain_de_la_vue_du_dessus() {
        let far = |app: &mut App| {
            let mut q = app.world_mut().query::<&Projection>();
            match q.single(app.world()).unwrap() {
                Projection::Perspective(p) => p.far,
                _ => unreachable!(),
            }
        };
        let mut app = App::new();
        app.insert_resource(ViewDistance { radius: 3 }).insert_resource(quest3d_vue_dessus::VueDessus::nouvelle(true));
        app.add_systems(Update, update_far_plane_system);
        app.world_mut().spawn((Camera3d::default(), crate::split_screen::PrimaryCamera, Projection::Perspective(PerspectiveProjection::default())));
        app.update();
        assert_eq!(far(&mut app), 4.5 * ADT_TILE_YD, "ressource sans effet : comme avant");
        app.world_mut().resource_mut::<quest3d_vue_dessus::VueDessus>().melange = 1.0;
        app.update();
        assert_eq!(far(&mut app), quest3d_vue_dessus::camera::PLAN_LOINTAIN);
    }
}

/// Keeps the camera's fog reach in sync with `ViewDistance` so unloaded
/// tiles fade into the sky color at the streaming radius' edge instead of
/// popping into an empty void.
pub fn update_fog_system(
    view_distance: Res<ViewDistance>,
    mut cam_q: Query<&mut DistanceFog, With<Camera3d>>,
    ambiance: Option<Res<crate::sky::AmbianceCourante>>,
) {
    // TSK-927 : quand les tables de lumiere du client donnent la portee du brouillard de la
    // zone, c'est `sky.rs` qui la pose (bornee par la distance de vue) ; ne pas l'ecraser.
    if ambiance.as_ref().is_some_and(|a| a.valeur.is_some()) {
        return;
    }
    let end = (view_distance.radius as f32 - 0.5) * ADT_TILE_YD;
    for mut fog in &mut cam_q {
        fog.falloff = FogFalloff::Linear {
            start: end * 0.4,
            end,
        };
    }
}

#[cfg(test)]
mod tsk1025_msaa_partage {
    use super::*;
    use bevy::render::view::Msaa;

    #[test]
    fn msaa_x8_est_ramene_a_x4() {
        assert_eq!(mode_d_anticrenelage_effectif(3, false, false), 2);
        assert_eq!(mode_d_anticrenelage_effectif(3, true, false), 4);
        assert_eq!(mode_d_anticrenelage_effectif(1, false, false), 1);
        assert_eq!(mode_d_anticrenelage_effectif(5, true, false), 5);
        // TSK-1160 : une carte qui accepte x8 le garde ; la SSAO le remplace toujours par FXAA.
        assert_eq!(mode_d_anticrenelage_effectif(3, false, true), 3);
        assert_eq!(mode_d_anticrenelage_effectif(3, true, true), 4);
    }

    #[test]
    fn la_camera_d_interface_prend_le_msaa_de_la_camera_principale() {
        let mut app = App::new();
        app.add_systems(Update, aligner_le_msaa_des_cameras_2d_system);
        app.world_mut().spawn((Camera3d::default(), Msaa::Off, crate::split_screen::PrimaryCamera));
        let gui = app.world_mut().spawn((Camera2d, Msaa::Sample4)).id();
        let image = app.world_mut().spawn((Camera3d::default(), Msaa::Sample4)).id();
        app.update();
        assert_eq!(*app.world().get::<Msaa>(gui).unwrap(), Msaa::Off);
        assert_eq!(*app.world().get::<Msaa>(image).unwrap(), Msaa::Sample4, "les cameras 3D secondaires gardent le leur");
    }

    #[test]
    fn la_camera_d_interface_suit_le_hdr_de_la_camera_principale() {
        use bevy::camera::Hdr;
        let mut app = App::new();
        app.add_systems(Update, aligner_le_msaa_des_cameras_2d_system);
        let p = app.world_mut().spawn((Camera3d::default(), Msaa::Sample4, Hdr, crate::split_screen::PrimaryCamera)).id();
        let gui = app.world_mut().spawn((Camera2d, Msaa::Sample4)).id();
        app.update();
        assert!(app.world().get::<Hdr>(gui).is_some());
        app.world_mut().entity_mut(p).remove::<Hdr>();
        app.update();
        assert!(app.world().get::<Hdr>(gui).is_none());
    }

    /// TSK-1132 : la machine d'etats d'une deconnexion. En jeu, la camera principale (MSAA coupe, HDR, usages
    /// RT) impose sa configuration a la camera d'interface ; a la sortie du jeu elle est detruite et la camera
    /// du menu (MSAA x4, sans HDR) revient. La camera d'interface doit reprendre la configuration du menu,
    /// sinon elle ne partage plus sa texture et recopie la sienne, jamais effacee, par-dessus le menu.
    #[test]
    fn tsk1132_apres_la_deconnexion_l_interface_suit_la_camera_du_menu() {
        use bevy::camera::{CameraMainTextureUsages, Hdr};
        use bevy::render::render_resource::TextureUsages;
        use bevy::state::app::{AppExtStates, StatesPlugin};
        use crate::AppState;
        let mut app = App::new();
        // Comme `bevy_render::camera` : toute camera porte un `Msaa` (x4 par defaut).
        app.register_required_components::<Camera, Msaa>();
        app.add_plugins(StatesPlugin)
            .init_state::<AppState>()
            .add_systems(Startup, (crate::setup_main_menu_camera, crate::gui_bridge::setup_gui_camera_system))
            .add_systems(OnEnter(AppState::MainMenu), (crate::setup_main_menu_camera, crate::gui_bridge::setup_gui_camera_system))
            .add_systems(OnEnter(AppState::Loading), crate::cleanup_main_menu_camera)
            .add_systems(OnExit(AppState::InGame), |mut c: Commands| c.despawn_all::<With<Camera3d>>())
            .add_systems(Update, aligner_le_msaa_des_cameras_2d_system);
        let config = |app: &mut App| {
            let w = app.world_mut();
            let mut q = w.query_filtered::<(&Msaa, Has<Hdr>, Option<&CameraMainTextureUsages>), With<quest3d_gui::GuiCamera>>();
            let v: Vec<_> = q.iter(w).map(|(m, h, u)| (*m, h, u.map_or(CameraMainTextureUsages::default().0, |u| u.0))).collect();
            assert_eq!(v.len(), 1, "une seule camera d'interface");
            v[0]
        };
        let menus = |app: &mut App| {
            let w = app.world_mut();
            w.query_filtered::<Entity, With<crate::MainMenuCamera>>().iter(w).count()
        };
        let defaut = (Msaa::Sample4, false, CameraMainTextureUsages::default().0);
        app.update();
        assert_eq!(menus(&mut app), 1);
        assert_eq!(config(&mut app), defaut, "avant-jeu : texture partagee avec la camera du menu");

        // Entree en jeu : le menu cede la place a la camera du monde, reglee comme en jeu.
        app.world_mut().resource_mut::<NextState<AppState>>().set(AppState::Loading);
        app.update();
        let rt = CameraMainTextureUsages::default().with(TextureUsages::STORAGE_BINDING);
        app.world_mut().spawn((Camera3d::default(), Msaa::Off, Hdr, rt, crate::split_screen::PrimaryCamera));
        app.world_mut().resource_mut::<NextState<AppState>>().set(AppState::InGame);
        app.update();
        app.update();
        assert_eq!(menus(&mut app), 0);
        assert_eq!(config(&mut app), (Msaa::Off, true, rt.0), "en jeu : la camera d'interface suit celle du monde");

        // Deconnexion : retour au menu.
        app.world_mut().resource_mut::<NextState<AppState>>().set(AppState::MainMenu);
        app.update();
        app.update();
        assert_eq!(menus(&mut app), 1, "une seule camera du menu apres la deconnexion");
        assert_eq!(config(&mut app), defaut, "apres la deconnexion : la camera d'interface reprend la configuration du menu");
    }

    /// TSK-1132 : la camera du jeu l'emporte sur celle du menu ; deux candidates du meme rang, aucune.
    #[test]
    fn tsk1132_la_camera_de_reference() {
        assert_eq!(camera_de_reference([(1, false), (2, true)].into_iter()), Some(2));
        assert_eq!(camera_de_reference([(1, false)].into_iter()), Some(1));
        assert_eq!(camera_de_reference([(1, false), (3, false)].into_iter()), None);
        assert_eq!(camera_de_reference([(1, true), (2, true), (3, false)].into_iter()), None);
        assert_eq!(camera_de_reference(std::iter::empty::<(u8, bool)>()), None);
    }

    /// Lumiere RT (Solari) : la camera 3D ajoute `STORAGE_BINDING` a sa texture principale ; la
    /// camera d'interface doit suivre, sinon elle n'en partage plus la texture (traînees).
    #[test]
    fn la_camera_d_interface_suit_les_usages_de_texture_de_la_camera_principale() {
        use bevy::camera::CameraMainTextureUsages;
        use bevy::render::render_resource::TextureUsages;
        let mut app = App::new();
        app.add_systems(Update, aligner_le_msaa_des_cameras_2d_system);
        let rt = CameraMainTextureUsages::default().with(TextureUsages::STORAGE_BINDING);
        let p = app.world_mut().spawn((Camera3d::default(), Msaa::Off, rt, crate::split_screen::PrimaryCamera)).id();
        let gui = app.world_mut().spawn((Camera2d, Msaa::Off)).id();
        app.update();
        assert_eq!(app.world().get::<CameraMainTextureUsages>(gui).unwrap().0, rt.0);
        app.world_mut().entity_mut(p).insert(CameraMainTextureUsages::default());
        app.update();
        assert_eq!(app.world().get::<CameraMainTextureUsages>(gui).unwrap().0, CameraMainTextureUsages::default().0);
    }
}

#[cfg(test)]
mod tests_vitesses_serveur {
    use super::{ControleDuJoueur, EtatsDesUnites, VitessesDesUnites, VitessesServeur};
    use quest3d_net::world::speed_change::TypeVitesse;

    #[test]
    fn tsk762_le_controle_ne_se_perd_que_pour_le_personnage_du_joueur() {
        let mut c = ControleDuJoueur::default();
        assert!(c.rendu, "le contrôle est rendu par défaut");
        assert!(!c.appliquer(99, 7, false), "autre unité : ignoré");
        assert!(c.rendu);
        assert!(c.appliquer(7, 7, false));
        assert!(!c.rendu);
        assert!(c.appliquer(7, 7, true));
        assert!(c.rendu);
    }

    #[test]
    fn tsk762_les_etats_de_spline_s_activent_et_se_levent_independamment() {
        use quest3d_net::world::spline_state::EtatDeSpline::*;
        let mut e = EtatsDesUnites::default();
        e.appliquer(7, Racine, true);
        e.appliquer(7, Vol, true);
        assert!(e.actif(7, Racine) && e.actif(7, Vol) && !e.actif(7, Nage));
        e.appliquer(7, Racine, false);
        assert!(!e.actif(7, Racine) && e.actif(7, Vol), "lever la racine laisse le vol");
        assert!(!e.actif(8, Vol));
    }

    #[test]
    fn tsk762_le_root_interdit_le_deplacement_sans_toucher_au_controle() {
        let mut c = ControleDuJoueur::default();
        assert!(c.peut_bouger());
        assert!(!c.enraciner(99, 7, true), "autre unité : ignoré");
        assert!(c.peut_bouger());
        assert!(c.enraciner(7, 7, true));
        assert!(!c.peut_bouger());
        assert!(c.rendu, "le root ne retire pas le contrôle");
        c.enraciner(7, 7, false);
        assert!(c.peut_bouger());
        c.appliquer(7, 7, false);
        c.enraciner(7, 7, false);
        assert!(!c.peut_bouger(), "lever le root ne rend pas un contrôle retiré");
    }

    #[test]
    fn tsk762_les_unites_qui_ne_sont_plus_suivies_sont_oubliees() {
        use bevy::prelude::*;
        let mut app = App::new();
        app.init_resource::<crate::net_entities::TrackedEntities>()
            .init_resource::<VitessesDesUnites>()
            .init_resource::<EtatsDesUnites>()
            .add_systems(Update, super::purger_vitesses_des_unites_system);
        let entite = app.world_mut().spawn_empty().id();
        app.world_mut().resource_mut::<crate::net_entities::TrackedEntities>().0.insert(7, entite);
        {
            let mut v = app.world_mut().resource_mut::<VitessesDesUnites>();
            v.enregistrer(7, TypeVitesse::Course, 4.5);
            v.enregistrer(8, TypeVitesse::Course, 9.0);
        }
        app.update();
        let v = app.world().resource::<VitessesDesUnites>();
        assert_eq!(v.vitesse(7, TypeVitesse::Course), Some(4.5), "suivie : conservée");
        assert_eq!(v.vitesse(8, TypeVitesse::Course), None, "non suivie : oubliée");
    }

    #[test]
    fn tsk762_la_vitesse_d_une_autre_unite_est_retenue_par_guid() {
        let mut v = VitessesDesUnites::default();
        assert_eq!(v.vitesse(7, TypeVitesse::Course), None);
        v.enregistrer(7, TypeVitesse::Course, 4.5);
        v.enregistrer(8, TypeVitesse::Course, 9.0);
        v.enregistrer(7, TypeVitesse::Course, 5.0);
        assert_eq!(v.vitesse(7, TypeVitesse::Course), Some(5.0));
        assert_eq!(v.vitesse(7, TypeVitesse::Nage), None);
        assert_eq!(v.vitesse(8, TypeVitesse::Course), Some(9.0));
    }

    #[test]
    fn tsk762_la_course_du_serveur_donne_le_facteur_de_deplacement() {
        let mut v = VitessesServeur::default();
        assert_eq!(v.facteur_de_course(), None);
        v.enregistrer(TypeVitesse::Nage, 4.7);
        assert_eq!(v.facteur_de_course(), None, "seule la course pilote le facteur");
        v.enregistrer(TypeVitesse::Course, 14.0);
        assert_eq!(v.facteur_de_course(), Some(2.0));
        v.enregistrer(TypeVitesse::Course, 0.0);
        assert_eq!(v.facteur_de_course(), Some(0.0), "course nulle : le joueur est immobilisé");
    }
}

#[cfg(test)]
mod tests_tsk1118 {
    use super::*;
    use bevy::core_pipeline::tonemapping::Tonemapping;

    fn app(reglage: u8) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(GraphicFilter(GraphicFilterMode::Standard));
        app.insert_resource(PostTraitement { tonemapping: reglage, ..Default::default() });
        app.init_resource::<GlobalAmbientLight>();
        app.world_mut().spawn((Camera3d::default(), crate::split_screen::PrimaryCamera, ColorGrading::default(), DistanceFog::default(), Tonemapping::TonyMcMapface));
        app.add_systems(Update, apply_graphic_filter_system);
        app
    }

    fn tonemapping(app: &mut App) -> Tonemapping {
        *app.world_mut().query::<&Tonemapping>().single(app.world()).unwrap()
    }

    /// Sans filtre, l'image suit `quest3dTonemapping` des la premiere image et a chaque changement, et une
    /// ecriture d'un autre systeme n'est plus ecrasee a chaque image.
    #[test]
    fn le_tonemapping_suit_le_reglage() {
        let mut app = app(0);
        app.update();
        assert_eq!(tonemapping(&mut app), Tonemapping::SomewhatBoringDisplayTransform);
        app.world_mut().resource_mut::<PostTraitement>().tonemapping = 1;
        app.update();
        assert_eq!(tonemapping(&mut app), Tonemapping::AgX);
        app.world_mut().resource_mut::<PostTraitement>().tonemapping = 0;
        app.update();
        assert_eq!(tonemapping(&mut app), Tonemapping::SomewhatBoringDisplayTransform);
        app.update();
        assert_eq!(tonemapping(&mut app), Tonemapping::SomewhatBoringDisplayTransform, "stable sans changement");
    }

    fn epaule(app: &mut App) -> bool {
        app.world_mut().query_filtered::<(), With<crate::tonemap_epaule::TonemapEpaule>>().iter(app.world()).count() == 1
    }

    /// TSK-1424 : le choix 3 passe Bevy en `Linear` et pose le marqueur de la passe a epaule ; un autre
    /// choix ou un filtre graphique le retirent. Le defaut (0) reste le rendu fidele, sans epaule.
    #[test]
    fn le_reglage_epaule_pose_la_passe() {
        let mut app = app(0);
        app.update();
        assert!(!epaule(&mut app), "pas d'epaule par defaut");
        app.world_mut().resource_mut::<PostTraitement>().tonemapping = 3;
        app.update();
        assert_eq!(tonemapping(&mut app), Tonemapping::Linear);
        assert!(epaule(&mut app));
        app.world_mut().resource_mut::<GraphicFilter>().0 = GraphicFilterMode::CinematicRealistic;
        app.update();
        assert!(!epaule(&mut app), "un filtre graphique impose son tonemapping");
        app.world_mut().resource_mut::<GraphicFilter>().0 = GraphicFilterMode::Standard;
        app.update();
        assert!(epaule(&mut app));
        app.world_mut().resource_mut::<PostTraitement>().tonemapping = 2;
        app.update();
        assert!(!epaule(&mut app));
        assert_eq!(tonemapping(&mut app), Tonemapping::TonyMcMapface);
    }
}
