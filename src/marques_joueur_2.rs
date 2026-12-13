//! TSK-991 etape 9 -- les marques au-dessus des tetes dans la vue du joueur 2 : plaques de nom,
//! icones de role, `!` / `?` des donneurs de quete, fleches des noeuds de recolte, bulles de
//! discussion (conception § 2.5, decision 14 pour le joueur 1).
//!
//! Meme procede que pour le joueur 1 (`role_icons::projeter_au_dessus`, `questgiver_status`,
//! `noeuds_recolte`, `chat_ui`, `nameplates`) : le point du monde est projete par la camera 3D du
//! joueur 2 (`Camera::world_to_viewport`, qui rend une position de la fenetre), puis rapporte a sa
//! moitie droite par `quest3d_multi::interface::projection::au_dessus_en_unites` (centre de la moitie,
//! unites d'interface, element masque hors d'elle). Les marques sont des `Text2d` / `Sprite` /
//! `Mesh2d` sur la couche `COUCHE_INTERFACE_2` (11), dessinees par la camera d'interface du joueur 2
//! (moitie droite, repere centre sur sa vue, hauteur virtuelle) : la `GuiCamera` du joueur 1 (couche
//! 0) ne les voit pas, et la camera d'interface 2 ne voit pas celles du joueur 1 (couche 0).
//!
//! Carte : sur la meme carte, le joueur 2 marque les entites de la scene commune ; quand sa carte est
//! chargee a part (etape 4 ter, couche 10), seulement celles de sa carte (`DeLaCarte2`). Inversement,
//! les marques du joueur 1 ignorent les entites `DeLaCarte2` (a +100 000 unites, elles se projetaient
//! pres de son horizon).
//!
//! Ce qui est propre au joueur 2 vient de sa session : etats de quete (`SMSG_QUESTGIVER_STATUS`,
//! demandes par sa session pour les creatures proches de son avatar), bulles (messages recus par sa
//! session), metiers (champs de son personnage). Communs : noms, gabarits d'objets (demandes par
//! l'une ou l'autre session), roles des PNJ (sondes du joueur 1), reglages (plaques, fleches, icones).
//!
//! Rien de ce module n'existe a un joueur : `ajouter` n'est appele que si l'ecran partage est demande
//! au lancement, et ses systemes ne dessinent que si la vue du joueur 2 montre le jeu.

use std::collections::HashMap;

use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use quest3d_multi::cartes::DeLaCarte2;
use quest3d_multi::interface::curseur::ZoneDeLInterface;
use quest3d_multi::interface::joueur_2::{zone_de_la_moitie_droite, InterfaceJoueur2};
use quest3d_multi::interface::rendu::COUCHE_INTERFACE_2;

use crate::ecran_partage::{CameraJoueur2, DonneesJoueur2};
use crate::net_entities::{NameCache, NameKey, NameplateStats, RemoteEntity};
use crate::sessions::AvatarSecondaire;

/// Portee des marques du joueur 2 (yards depuis sa camera) : celle des plaques du joueur 1.
pub const PORTEE_DES_MARQUES: f32 = crate::nameplates::NAMEPLATE_RANGE;
/// Portee des demandes d'etat de quete et de gabarits de sa session (yards depuis son avatar).
pub const PORTEE_DES_DEMANDES: f32 = crate::noeuds_recolte::PORTEE_REQUETE;
/// Gabarits d'objets demandes par sa session, au plus, par image (comme le joueur 1).
const GABARITS_PAR_IMAGE: usize = 2;

/// Genre d'une marque du joueur 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Genre {
    Plaque,
    Role,
    Quete,
    Fleche,
    Bulle,
}

/// Une marque dessinee dans la vue du joueur 2, au-dessus de l'entite `guid`. `cle` decrit son
/// contenu (texte, role) : une marque dont la cle change est refaite.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MarqueDuJoueur2 {
    pub guid: u64,
    pub genre: Genre,
    pub cle: String,
}

/// La vue du joueur 2 pour ses marques : fenetre, camera 3D, etat de son interface, sa carte.
#[derive(SystemParam)]
pub struct VueDuJoueur2<'w, 's> {
    fenetres: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<CameraJoueur2>>,
    interface: Option<Res<'w, InterfaceJoueur2>>,
    carte_2: Option<Res<'w, crate::carte_2::CarteDuJoueur2>>,
}

/// De quoi projeter un point du monde dans la moitie du joueur 2, a cette image.
pub struct Projecteur<'a> {
    fenetre: &'a Window,
    camera: &'a Camera,
    global: &'a GlobalTransform,
    zone: ZoneDeLInterface,
    /// La carte du joueur 2 est chargee a part : il ne voit que les entites `DeLaCarte2`.
    sur_la_carte_2: bool,
}

impl VueDuJoueur2<'_, '_> {
    /// `None` quand la vue du joueur 2 ne montre pas le jeu (pas d'ecran partage, ecran d'attente) :
    /// ses marques sont alors retirees.
    pub fn projecteur(&self) -> Option<Projecteur<'_>> {
        if !self.interface.as_deref().is_some_and(|i| i.vue_en_jeu) {
            return None;
        }
        let fenetre = self.fenetres.iter().next()?;
        let (camera, global) = self.cameras.iter().next()?;
        Some(Projecteur {
            fenetre,
            camera,
            global,
            zone: zone_de_la_moitie_droite(fenetre),
            sur_la_carte_2: self.carte_2.as_deref().is_some_and(|c| c.chargee()),
        })
    }
}

impl Projecteur<'_> {
    /// L'entite est-elle dans le monde du joueur 2 (sa carte) et a portee de sa camera ?
    pub fn voit(&self, de_la_carte_2: bool, position: Vec3, portee: f32) -> bool {
        de_la_carte_2 == self.sur_la_carte_2 && position.distance(self.global.translation()) <= portee
    }

    /// Le point `monde` (+ `hauteur`) dans le repere de la camera d'interface du joueur 2 (unites,
    /// origine au centre de sa moitie), `None` derriere sa camera ou hors de sa moitie.
    pub fn au_dessus(&self, monde: Vec3, hauteur: f32, z: f32) -> Option<Vec3> {
        let vp = self.camera.world_to_viewport(self.global, monde + Vec3::Y * hauteur).ok()?;
        quest3d_multi::interface::projection::au_dessus_en_unites(vp, self.fenetre.width(), self.fenetre.height(), Some(self.zone)).map(|p| p.extend(z))
    }
}

/// Une marque voulue a cette image.
struct Voulue {
    guid: u64,
    position: Vec3,
    cle: String,
    couleur: Color,
}

type Marques<'w, 's> = Query<'w, 's, (Entity, &'static mut MarqueDuJoueur2, &'static mut Transform, Option<&'static mut Text2d>, Option<&'static mut TextColor>)>;

/// Met les marques d'un genre en accord avec celles voulues : deplace et met a jour celles qui restent
/// (texte refait sur place), retire les autres, cree les nouvelles par `creer` (racine et enfants sur la
/// couche du joueur 2).
fn synchroniser(commands: &mut Commands, marques: &mut Marques, genre: Genre, voulues: Vec<Voulue>, mut creer: impl FnMut(&mut Commands, &Voulue) -> Entity) {
    let mut restantes: HashMap<u64, Voulue> = voulues.into_iter().map(|v| (v.guid, v)).collect();
    for (entite, mut marque, mut transform, texte, couleur) in marques.iter_mut() {
        if marque.genre != genre {
            continue;
        }
        let Some(v) = restantes.remove(&marque.guid) else {
            commands.entity(entite).try_despawn();
            continue;
        };
        if marque.cle != v.cle {
            match texte {
                Some(mut t) => {
                    t.0 = v.cle.clone();
                    marque.cle = v.cle.clone();
                }
                None => {
                    // Contenu non textuel (icone de role) : refaite.
                    commands.entity(entite).try_despawn();
                    restantes.insert(v.guid, v);
                    continue;
                }
            }
        }
        if transform.translation != v.position {
            transform.translation = v.position;
        }
        if let Some(mut c) = couleur {
            if c.0 != v.couleur {
                c.0 = v.couleur;
            }
        }
    }
    for v in restantes.values() {
        let e = creer(commands, v);
        commands.entity(e).insert((MarqueDuJoueur2 { guid: v.guid, genre, cle: v.cle.clone() }, RenderLayers::layer(COUCHE_INTERFACE_2)));
    }
}

fn police(asset_server: Option<&AssetServer>, taille: f32) -> TextFont {
    let mut f = TextFont::from_font_size(taille);
    if let Some(server) = asset_server {
        f.font = server.load(quest3d_gui::render::chemin_de_police("fonts/frizqt__.ttf")).into();
    }
    f
}

fn nom_de(remote: &RemoteEntity, noms: &NameCache) -> Option<String> {
    match remote.name_key? {
        NameKey::Creature(e) => noms.creatures.get(&e).cloned(),
        NameKey::Player(g) => noms.players.get(&g).cloned(),
        NameKey::Item(_) => None,
    }
}

/// Le texte d'une plaque du joueur 2 : niveau et nom, puis la barre de vie (comme la plaque
/// « classique » du joueur 1).
pub fn texte_de_plaque(nom: &str, niveau: Option<u32>, vie: u32, vie_max: u32) -> String {
    let niveau = match niveau {
        Some(l) if (1..=83).contains(&l) => format!("[{l}] "),
        Some(l) if l >= 84 => "[??] ".to_string(),
        _ => String::new(),
    };
    let ratio = if vie_max > 0 { (vie as f32 / vie_max as f32).clamp(0.0, 1.0) } else { 1.0 };
    format!("{niveau}{nom}\n{} {vie} / {vie_max}", crate::nameplates::format_hp_bar(ratio, 10))
}

/// Plaques de nom des unites vivantes a portee, dans la vue du joueur 2 (reaction vue de sa faction).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy, un parametre par ressource ou requete
pub fn plaques_du_joueur_2_system(
    mut commands: Commands,
    vue: VueDuJoueur2,
    mode: Option<Res<crate::nameplates::NameplateMode>>,
    noms: Res<NameCache>,
    contextes: Option<Res<crate::contexte_joueur::Contextes>>,
    asset_server: Option<Res<AssetServer>>,
    entites: Query<(&RemoteEntity, Option<&NameplateStats>, &GlobalTransform, Has<DeLaCarte2>), Without<AvatarSecondaire>>,
    mut marques: Marques,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:plaques_du_joueur_2");
    let mut voulues = Vec::new();
    let actif = mode.as_deref().is_none_or(|m| *m != crate::nameplates::NameplateMode::Disabled);
    if let (Some(p), true) = (vue.projecteur(), actif) {
        let race = contextes.as_deref().and_then(|c| c.du_joueur(1)).map(|c| c.apparence.race).unwrap_or(0);
        let horde = crate::net_entities::race_is_horde(race);
        for (remote, stats, tf, carte_2) in &entites {
            let unite = matches!(remote.name_key, Some(NameKey::Creature(_)) | Some(NameKey::Player(_)));
            if !unite || stats.is_some_and(|s| s.is_dead || s.health == Some(0)) || !p.voit(carte_2, tf.translation(), PORTEE_DES_MARQUES) {
                continue;
            }
            let Some(position) = p.au_dessus(tf.translation(), 2.35, 110.0) else { continue };
            let nom = nom_de(remote, &noms).unwrap_or_else(|| format!("0x{:X}", remote.guid));
            let (vie, vie_max) = (stats.and_then(|s| s.health).unwrap_or(100), stats.and_then(|s| s.max_health).unwrap_or(100));
            let reaction = stats.map(|s| s.reaction(horde)).unwrap_or(crate::net_entities::UnitReaction::Neutral);
            let (r, g, b) = crate::accessibilite::couleur_de_reaction(reaction);
            voulues.push(Voulue {
                guid: remote.guid,
                position,
                cle: texte_de_plaque(&nom, stats.and_then(|s| s.level), vie, vie_max),
                couleur: Color::srgb(r * 0.78 + 0.22, g * 0.78 + 0.22, b * 0.78 + 0.22),
            });
        }
    }
    let font = police(asset_server.as_deref(), 13.0);
    synchroniser(&mut commands, &mut marques, Genre::Plaque, voulues, |c, v| {
        c.spawn((Text2d::new(v.cle.clone()), TextColor(v.couleur), font.clone(), TextLayout::justify(bevy::text::Justify::Center), Transform::from_translation(v.position))).id()
    });
}

/// Icones de role des PNJ (marchand, maitre de classe, aubergiste...) dans la vue du joueur 2.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy, un parametre par ressource ou requete
pub fn roles_du_joueur_2_system(
    mut commands: Commands,
    vue: VueDuJoueur2,
    option: Option<Res<crate::role_icons::RoleIconsOption>>,
    etat: Option<Res<crate::role_icons::RoleIconState>>,
    donnees: Option<Res<DonneesJoueur2>>,
    cache: Option<Res<crate::icon_cache::IconCache>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut icones: Option<ResMut<crate::role_icons::RoleIconImages>>,
    entites: Query<(&RemoteEntity, &NameplateStats, &GlobalTransform, Has<DeLaCarte2>), Without<AvatarSecondaire>>,
    mut marques: Marques,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:roles_du_joueur_2");
    use crate::role_icons::{decoder_role, RoleId};
    let mut voulues = Vec::new();
    let mut roles: HashMap<u64, RoleId> = HashMap::new();
    if let (Some(p), true) = (vue.projecteur(), option.as_deref().is_none_or(|o| o.0)) {
        for (remote, stats, tf, carte_2) in &entites {
            let Some(flags) = stats.npc_flags else { continue };
            let resolution = match remote.name_key {
                Some(NameKey::Creature(e)) => etat.as_deref().and_then(|s| s.par_entree.get(&e).copied()),
                _ => None,
            };
            let Some(role) = decoder_role(flags, resolution) else { continue };
            if !p.voit(carte_2, tf.translation(), PORTEE_DES_MARQUES) {
                continue;
            }
            let Some(mut position) = p.au_dessus(tf.translation(), crate::role_icons::HAUTEUR_ICONE, 120.0) else { continue };
            // Un `!`/`?` du joueur 2 occupe deja la place : l'icone monte au-dessus.
            if donnees.as_deref().and_then(|d| d.statuts_de_quete.get(&remote.guid)).is_some_and(|s| matches!(*s, 2..=10)) {
                position.y += crate::role_icons::DECALAGE_QUETE_PX;
            }
            roles.insert(remote.guid, role);
            voulues.push(Voulue { guid: remote.guid, position, cle: format!("{role:?}"), couleur: Color::WHITE });
        }
    }
    synchroniser(&mut commands, &mut marques, Genre::Role, voulues, |c, v| {
        let role = roles[&v.guid];
        let def = role.def();
        let [r, g, b] = def.famille.couleur();
        let image = match (icones.as_deref_mut(), images.as_deref_mut()) {
            (Some(i), Some(a)) => i.image(cache.as_deref(), a, def.icone),
            _ => None,
        };
        let couche = RenderLayers::layer(COUCHE_INTERFACE_2);
        let mut racine = c.spawn((Sprite::from_color(Color::srgb_u8(r, g, b), Vec2::splat(28.0)), Transform::from_translation(v.position)));
        racine.with_children(|e| match image {
            Some(handle) => {
                e.spawn((Sprite { image: handle, custom_size: Some(Vec2::splat(24.0)), ..default() }, Transform::from_xyz(0.0, 0.0, 0.1), couche.clone()));
            }
            None => {
                e.spawn((Text2d::new(def.glyphe), TextColor(Color::BLACK), TextFont::from_font_size(20.0), Transform::from_xyz(0.0, 0.0, 0.1), couche.clone()));
            }
        });
        racine.id()
    });
}

/// `!` / `?` au-dessus des donneurs de quete, d'apres les etats de quete de la session 2.
#[allow(clippy::type_complexity)] // systeme Bevy (parametres et filtres de requetes)
pub fn quetes_du_joueur_2_system(
    mut commands: Commands,
    vue: VueDuJoueur2,
    donnees: Option<Res<DonneesJoueur2>>,
    asset_server: Option<Res<AssetServer>>,
    entites: Query<(&RemoteEntity, &GlobalTransform, Has<DeLaCarte2>), Without<AvatarSecondaire>>,
    mut marques: Marques,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:quetes_du_joueur_2");
    let mut voulues = Vec::new();
    if let (Some(p), Some(d)) = (vue.projecteur(), donnees.as_deref()) {
        for (remote, tf, carte_2) in &entites {
            let Some(&statut) = d.statuts_de_quete.get(&remote.guid) else { continue };
            let Some((texte, couleur)) = crate::questgiver_status::status_label(statut) else { continue };
            if !p.voit(carte_2, tf.translation(), PORTEE_DES_MARQUES) {
                continue;
            }
            let Some(position) = p.au_dessus(tf.translation(), 3.1, 121.0) else { continue };
            voulues.push(Voulue { guid: remote.guid, position, cle: texte.to_string(), couleur });
        }
    }
    let font = police(asset_server.as_deref(), 30.0);
    synchroniser(&mut commands, &mut marques, Genre::Quete, voulues, |c, v| {
        c.spawn((Text2d::new(v.cle.clone()), TextColor(v.couleur), font.clone(), Transform::from_translation(v.position))).id()
    });
}

/// Fleches des noeuds de recolte que le joueur 2 sait recolter (ses metiers), grisees si son niveau
/// est trop bas, comme celles du joueur 1.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy, un parametre par ressource ou requete
pub fn fleches_du_joueur_2_system(
    mut commands: Commands,
    vue: VueDuJoueur2,
    option: Option<Res<crate::noeuds_recolte::FlechesRecolteOption>>,
    gabarits: Option<Res<crate::noeuds_recolte::GabaritsObjets>>,
    noms: Res<NameCache>,
    donnees: Option<Res<DonneesJoueur2>>,
    mut maillages: Option<ResMut<Assets<Mesh>>>,
    mut materiaux: Option<ResMut<Assets<ColorMaterial>>>,
    entites: Query<(&RemoteEntity, &GlobalTransform, Has<DeLaCarte2>)>,
    mut marques: Marques,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:fleches_du_joueur_2");
    use crate::noeuds_recolte::{evaluer, Etat};
    let mut voulues = Vec::new();
    if let (Some(p), Some(g), Some(d), true) = (vue.projecteur(), gabarits.as_deref(), donnees.as_deref(), option.as_deref().is_none_or(|o| o.0)) {
        for (remote, tf, carte_2) in &entites {
            let Some(&entry) = noms.gameobject_guid_to_entry.get(&remote.guid) else { continue };
            let Some(exigence) = g.exigence(entry) else { continue };
            let etat = evaluer(exigence, &d.competences.skills);
            if etat == Etat::SansMetier || !p.voit(carte_2, tf.translation(), PORTEE_DES_MARQUES) {
                continue;
            }
            let Some(position) = p.au_dessus(tf.translation(), crate::noeuds_recolte::HAUTEUR_FLECHE, 119.0) else { continue };
            let couleur = if etat == Etat::Recoltable { Color::srgb(1.0, 0.85, 0.1) } else { Color::srgb(0.55, 0.55, 0.55) };
            voulues.push(Voulue { guid: remote.guid, position, cle: format!("{etat:?}"), couleur });
        }
    }
    // La couleur suit l'etat (cle) : une fleche qui change d'etat est refaite.
    synchroniser(&mut commands, &mut marques, Genre::Fleche, voulues, |c, v| {
        let mut e = c.spawn(Transform::from_translation(v.position));
        if let (Some(ms), Some(mt)) = (maillages.as_deref_mut(), materiaux.as_deref_mut()) {
            e.insert((
                Mesh2d(ms.add(Triangle2d::new(Vec2::new(-11.0, 10.0), Vec2::new(11.0, 10.0), Vec2::new(0.0, -12.0)))),
                MeshMaterial2d(mt.add(ColorMaterial::from_color(v.couleur))),
            ));
        }
        e.id()
    });
}

/// Bulles de discussion recues par la session 2, au-dessus de leur emetteur dans la vue du joueur 2.
#[allow(clippy::type_complexity)] // systeme Bevy (parametres et filtres de requetes)
pub fn bulles_du_joueur_2_system(
    mut commands: Commands,
    time: Res<Time>,
    vue: VueDuJoueur2,
    donnees: Option<ResMut<DonneesJoueur2>>,
    suivies: Option<Res<crate::net_entities::TrackedEntities>>,
    positions: Query<(&GlobalTransform, Has<DeLaCarte2>), Without<MarqueDuJoueur2>>,
    mut marques: Marques,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:bulles_du_joueur_2");
    let mut voulues = Vec::new();
    if let Some(mut d) = donnees {
        d.bulles.retain_mut(|b| {
            b.timer.tick(time.delta());
            !b.timer.is_finished()
        });
        if let (Some(p), Some(suivies)) = (vue.projecteur(), suivies.as_deref()) {
            for b in &d.bulles {
                let Some((tf, carte_2)) = suivies.0.get(&b.sender_guid).and_then(|e| positions.get(*e).ok()) else { continue };
                if !p.voit(carte_2, tf.translation(), PORTEE_DES_MARQUES) {
                    continue;
                }
                let Some(position) = p.au_dessus(tf.translation(), 2.3, 5.0) else { continue };
                let alpha = (b.timer.fraction_remaining() * 2.0).min(1.0);
                let l = b.color.to_linear();
                voulues.push(Voulue { guid: b.sender_guid, position, cle: b.text.clone(), couleur: Color::srgba(l.red, l.green, l.blue, alpha) });
            }
        }
    }
    let taille = crate::accessibilite::taille_des_bulles();
    synchroniser(&mut commands, &mut marques, Genre::Bulle, voulues, |c, v| {
        c.spawn((Text2d::new(v.cle.clone()), TextColor(v.couleur), TextFont::from_font_size(taille), Transform::from_translation(v.position))).id()
    });
}

/// Ce que la session 2 demande au serveur pour les marques de son joueur : l'etat de quete des
/// creatures proches de son avatar (toutes les `STATUS_QUERY_INTERVAL_SECS`, comme le joueur 1) et
/// les gabarits des objets proches encore inconnus (noeuds de recolte).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy, un parametre par ressource ou requete
pub fn demandes_du_joueur_2_system(
    time: Res<Time>,
    sessions: Res<crate::sessions::Sessions>,
    interface: Option<Res<InterfaceJoueur2>>,
    noms: Res<NameCache>,
    mut gabarits: Option<ResMut<crate::noeuds_recolte::GabaritsObjets>>,
    avatars: Query<&Transform, With<AvatarSecondaire>>,
    entites: Query<(&RemoteEntity, &GlobalTransform), Without<AvatarSecondaire>>,
    mut attente: Local<f32>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:demandes_du_joueur_2");
    if !interface.as_deref().is_some_and(|i| i.vue_en_jeu) {
        return;
    }
    let Some(ici) = avatars.iter().next().map(|t| t.translation) else { return };
    let Some(session) = sessions.secondaires.iter().find(|s| s.indice == 1 && matches!(s.statut, crate::sessions::StatutDeSession::EnJeu { .. })) else { return };
    let Ok(verrou) = session.handle.lock() else { return };
    let Some(handle) = verrou.as_ref() else { return };
    let proches = entites.iter().filter(|(_, tf)| tf.translation().distance(ici) <= PORTEE_DES_DEMANDES);
    *attente -= time.delta_secs();
    let etats = *attente <= 0.0;
    if etats {
        *attente = crate::questgiver_status::STATUS_QUERY_INTERVAL_SECS;
    }
    let mut a_demander = 0;
    for (remote, _) in proches {
        if etats && matches!(remote.name_key, Some(NameKey::Creature(_))) {
            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::QuestgiverStatusQuery(remote.guid));
        }
        if a_demander < GABARITS_PAR_IMAGE {
            if let (Some(&entry), Some(g)) = (noms.gameobject_guid_to_entry.get(&remote.guid), gabarits.as_deref_mut()) {
                if g.a_demander(entry) {
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::QueryGameObject { entry, guid: remote.guid });
                    a_demander += 1;
                }
            }
        }
    }
}

/// Branche les marques du joueur 2 (appele seulement si l'ecran partage est demande au lancement).
pub fn ajouter(app: &mut App) {
    app.add_systems(
        Update,
        (
            demandes_du_joueur_2_system,
            (plaques_du_joueur_2_system, roles_du_joueur_2_system, quetes_du_joueur_2_system, fleches_du_joueur_2_system, bulles_du_joueur_2_system)
                .chain()
                .after(crate::interface_joueur_2::etat_de_l_interface_2_system)
                .after(crate::ecran_partage::suivre_l_avatar_2_system),
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::{RenderTarget, Viewport};
    use bevy::window::{WindowRef, WindowResolution};

    const L: f32 = 1920.0;
    const H: f32 = 1080.0;

    /// Une `App` sans rendu : fenetre 1920x1080, camera 3D du joueur 1 (moitie gauche, `PrimaryCamera`)
    /// et sa `GuiCamera`, camera 3D du joueur 2 (moitie droite) et sa camera d'interface ; les deux
    /// cameras 3D regardent vers -Z, le joueur 1 depuis l'origine, le joueur 2 depuis x = 500.
    fn app(vue_en_jeu: bool) -> App {
        let mut app = App::new();
        app.add_plugins((bevy::app::TaskPoolPlugin::default(), bevy::asset::AssetPlugin::default(), bevy::image::ImagePlugin::default()))
            .init_asset::<bevy::text::Font>()
            .init_resource::<bevy::render::texture::ManualTextureViews>()
            .add_message::<bevy::window::WindowResized>()
            .add_message::<bevy::window::WindowCreated>()
            .add_message::<bevy::window::WindowScaleFactorChanged>()
            .init_resource::<NameCache>()
            .init_resource::<Time>()
            .init_resource::<DonneesJoueur2>()
            .insert_resource(InterfaceJoueur2 { vue_en_jeu, ..default() })
            .add_systems(First, bevy::render::camera::camera_system)
            .add_systems(
                Update,
                (plaques_du_joueur_2_system, roles_du_joueur_2_system, quetes_du_joueur_2_system, crate::role_icons::render_role_icons_system),
            )
            .init_resource::<crate::role_icons::RoleIconsOption>()
            .init_resource::<crate::role_icons::RoleIconState>()
            .init_resource::<crate::role_icons::RoleIconImages>()
            .init_resource::<crate::net_entities::QuestgiverStatuses>();
        let mut fenetre = Window { resolution: WindowResolution::new(1920, 1080), ..default() };
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn((fenetre, PrimaryWindow));
        let vp = |i| {
            let (p, t) = crate::ecran_partage::viewport_de(i, UVec2::new(1920, 1080));
            Some(Viewport { physical_position: p, physical_size: t, ..default() })
        };
        let perspective = || Projection::Perspective(PerspectiveProjection::default());
        app.world_mut().spawn((
            Camera3d::default(),
            Camera { viewport: vp(0), ..default() },
            RenderTarget::Window(WindowRef::Primary),
            perspective(),
            GlobalTransform::default(),
            crate::split_screen::PrimaryCamera,
        ));
        app.world_mut().spawn((Camera2d, Camera { order: 1, viewport: vp(0), ..default() }, quest3d_gui::GuiCamera));
        app.world_mut().spawn((
            Camera3d::default(),
            Camera { order: quest3d_multi::vues::ORDRE_CAMERA_2, viewport: vp(1), ..default() },
            RenderTarget::Window(WindowRef::Primary),
            perspective(),
            GlobalTransform::from_translation(Vec3::new(500.0, 0.0, 0.0)),
            CameraJoueur2::default(),
        ));
        app.world_mut().spawn(quest3d_multi::interface::joueur_2::camera_d_interface_2());
        app
    }

    /// Un PNJ marchand (rôle) vivant en `position`.
    fn pnj(app: &mut App, guid: u64, position: Vec3, carte_2: bool) -> Entity {
        let stats = NameplateStats { health: Some(50), max_health: Some(100), level: Some(5), npc_flags: Some(crate::role_icons::NPC_MARCHAND), ..default() };
        let remote = RemoteEntity { guid, base_color: Color::WHITE, name_key: Some(NameKey::Creature(guid as u32)) };
        let mut e = app.world_mut().spawn((remote, stats, GlobalTransform::from_translation(position)));
        if carte_2 {
            e.insert(DeLaCarte2);
        }
        e.id()
    }

    fn marques(app: &mut App, genre: Genre) -> Vec<(u64, Vec3, Option<RenderLayers>)> {
        let w = app.world_mut();
        w.query::<(&MarqueDuJoueur2, &Transform, Option<&RenderLayers>)>()
            .iter(w)
            .filter(|(m, ..)| m.genre == genre)
            .map(|(m, t, c)| (m.guid, t.translation, c.cloned()))
            .collect()
    }

    fn marques_du_joueur_1(app: &mut App) -> Vec<(u64, Option<RenderLayers>)> {
        let w = app.world_mut();
        w.query::<(&crate::role_icons::RoleMarker, Option<&RenderLayers>)>().iter(w).map(|(m, c)| (m.guid, c.cloned())).collect()
    }

    /// Le point au centre de la vue du joueur 2 tombe au centre du repere de sa camera d'interface ; un
    /// point hors de sa moitie (derriere sa camera, ou vu seulement du joueur 1) n'a pas de marque.
    /// Plaque, icone de role et `!` sont sur la seule couche 11.
    #[test]
    fn tsk991_9_les_marques_du_joueur_2_sont_projetees_dans_sa_moitie() {
        let mut app = app(true);
        app.world_mut().resource_mut::<NameCache>().creatures.insert(7, "Marchand".into());
        app.world_mut().resource_mut::<DonneesJoueur2>().statuts_de_quete.insert(7, 8);
        // Devant la camera 2, sur son axe (a 3 yd sous l'oeil pour que la tete y soit) ; derriere elle.
        pnj(&mut app, 7, Vec3::new(500.0, -2.35, -20.0), false);
        pnj(&mut app, 8, Vec3::new(500.0, 0.0, 20.0), false);
        app.update();
        app.update();
        let plaques = marques(&mut app, Genre::Plaque);
        assert_eq!(plaques.len(), 1, "{plaques:?}");
        let (guid, p, couche) = &plaques[0];
        assert_eq!(*guid, 7);
        assert!(p.truncate().length() < 1e-2, "au centre de la moitie droite : {p}");
        assert_eq!(couche.as_ref(), Some(&RenderLayers::layer(COUCHE_INTERFACE_2)));
        let roles = marques(&mut app, Genre::Role);
        assert_eq!(roles.iter().map(|r| r.0).collect::<Vec<_>>(), vec![7]);
        assert!(roles[0].1.y > p.y + crate::role_icons::DECALAGE_QUETE_PX * 0.5, "l'icone monte au-dessus du `!`");
        let quetes = marques(&mut app, Genre::Quete);
        assert_eq!(quetes.iter().map(|q| q.0).collect::<Vec<_>>(), vec![7], "`!` du joueur 2 (etat de sa session)");
        // Les enfants de l'icone aussi sur la couche 11.
        let w = app.world_mut();
        for (marque, enfants) in w.query::<(&MarqueDuJoueur2, &Children)>().iter(w) {
            for e in enfants.iter() {
                assert_eq!(w.get::<RenderLayers>(e), Some(&RenderLayers::layer(COUCHE_INTERFACE_2)), "{marque:?}");
            }
        }
        // Le PNJ part sur le cote, hors du champ de la camera 2 : sa marque disparait.
        let w = app.world_mut();
        let mut q = w.query::<(&RemoteEntity, &mut GlobalTransform)>();
        for (r, mut t) in q.iter_mut(w) {
            if r.guid == 7 {
                *t = GlobalTransform::from_translation(Vec3::new(560.0, 0.0, -10.0));
            }
        }
        app.update();
        assert!(marques(&mut app, Genre::Plaque).is_empty());
        // Projection pure : un point de la fenetre hors de la moitie droite est masque.
        let zone = ZoneDeLInterface { origine: Vec2::new(960.0, 0.0), taille: Vec2::new(960.0, H) };
        assert_eq!(quest3d_multi::interface::projection::au_dessus_en_unites(Vec2::new(480.0, 540.0), L, H, Some(zone)), None);
    }

    /// Aucune marque du joueur 2 dans la vue du joueur 1 et inversement : le PNJ vu du joueur 1 a la
    /// sienne (couche 0, `GuiCamera`), pas de marque du joueur 2 ; le PNJ vu du joueur 2 a la sienne
    /// (couche 11), pas de marque du joueur 1 ; les couches des deux cameras d'interface sont disjointes.
    #[test]
    fn tsk991_9_aucune_marque_d_un_joueur_dans_la_vue_de_l_autre() {
        let mut app = app(true);
        pnj(&mut app, 1, Vec3::new(0.0, -2.35, -20.0), false);
        pnj(&mut app, 2, Vec3::new(500.0, -2.35, -20.0), false);
        app.update();
        app.update();
        let j2: Vec<u64> = marques(&mut app, Genre::Role).into_iter().map(|m| m.0).collect();
        let j1 = marques_du_joueur_1(&mut app);
        assert_eq!(j2, vec![2], "joueur 2 : son PNJ seulement");
        assert_eq!(j1.iter().map(|m| m.0).collect::<Vec<_>>(), vec![1], "joueur 1 : son PNJ seulement");
        assert!(j1.iter().all(|(_, c)| c.is_none()), "marques du joueur 1 sur la couche 0");
        let w = app.world_mut();
        let gui = w.query_filtered::<Option<&RenderLayers>, With<quest3d_gui::GuiCamera>>().single(w).unwrap().cloned().unwrap_or_default();
        let i2 = w.query_filtered::<&RenderLayers, With<quest3d_multi::interface::joueur_2::CameraInterfaceJoueur2>>().single(w).unwrap().clone();
        assert!(!gui.intersects(&RenderLayers::layer(COUCHE_INTERFACE_2)), "la GuiCamera ne voit pas les marques du joueur 2");
        assert!(!i2.intersects(&RenderLayers::default()), "la camera d'interface 2 ne voit pas celles du joueur 1");
    }

    /// Deux cartes : la carte du joueur 2 chargee a part, il ne marque que les entites `DeLaCarte2` ;
    /// le joueur 1 ne marque jamais une entite de la carte 2, meme projetable depuis sa camera (a
    /// +100 000 unites dans son axe).
    #[test]
    fn tsk991_9_chaque_joueur_ne_marque_que_sa_carte() {
        let mut app = app(true);
        let mut carte = crate::carte_2::CarteDuJoueur2::default();
        carte.monde = Some(crate::carte_2::MondeDeLaCarte2::nouveau(1, Some("Kalimdor")));
        assert!(carte.chargee());
        app.insert_resource(carte);
        pnj(&mut app, 3, Vec3::new(500.0, -2.35, -20.0), false);
        pnj(&mut app, 4, Vec3::new(500.0, -2.35, -25.0), true);
        pnj(&mut app, 5, Vec3::new(0.0, -2.35, -100_000.0), true);
        app.update();
        app.update();
        assert_eq!(marques(&mut app, Genre::Role).into_iter().map(|m| m.0).collect::<Vec<_>>(), vec![4]);
        assert!(marques_du_joueur_1(&mut app).is_empty(), "le joueur 1 ne marque pas la carte 2");
    }

    /// Ecran d'attente (ou fin de l'ecran partage) : plus aucune marque du joueur 2 ; a un joueur, rien
    /// n'est dessine (la vue n'est pas en jeu).
    #[test]
    fn tsk991_9_sans_vue_de_jeu_aucune_marque_du_joueur_2() {
        let mut app = app(true);
        pnj(&mut app, 2, Vec3::new(500.0, -2.35, -20.0), false);
        app.update();
        app.update();
        assert_eq!(marques(&mut app, Genre::Plaque).len(), 1);
        app.world_mut().resource_mut::<InterfaceJoueur2>().vue_en_jeu = false;
        app.update();
        for g in [Genre::Plaque, Genre::Role, Genre::Quete] {
            assert!(marques(&mut app, g).is_empty(), "{g:?}");
        }
        let mut seul = self::app(false);
        pnj(&mut seul, 2, Vec3::new(500.0, -2.35, -20.0), false);
        seul.update();
        seul.update();
        let w = seul.world_mut();
        assert_eq!(w.query::<&MarqueDuJoueur2>().iter(w).count(), 0);
    }

    #[test]
    fn tsk991_9_texte_de_plaque() {
        assert_eq!(texte_de_plaque("Kobold", Some(3), 50, 100), format!("[3] Kobold\n{} 50 / 100", crate::nameplates::format_hp_bar(0.5, 10)));
        assert!(texte_de_plaque("Boss", Some(90), 1, 1).starts_with("[??] Boss"));
    }
}
