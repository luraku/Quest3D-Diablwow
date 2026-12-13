//! Scenario `etapes` du harnais : une suite de gestes donnee en ligne de
//! commande (`--steps "touche:Minus;attendre:1;capture:options"`).
//!
//! Chaque geste passe par la meme porte que le joueur -- un `KeyboardInput`
//! pour une touche, le curseur et le bouton de la souris pour un clic -- et
//! non par l'etat que le geste est cense modifier. Sans cela le scenario
//! prouverait ce qu'il pose lui-meme (cf. la regle « pas de preuve circulaire »).
//!
//! Gestes :
//! - `attendre:<secondes>`
//! - `touche:<KeyCode>` (nom serde de `KeyCode`, ex. `Minus`, `KeyT`, `Enter`)
//! - `clic:<widget>` / `clic-droit:<widget>` : au centre du rectangle resolu
//! - `capture:<nom>` : `screenshots/etapes_<nom>_<horodatage>.jpg`
//! - `sonde:<code Lua>` : imprime la valeur rendue
//! - `visible:<widget>` / `cache:<widget>` : assertion sur l'arene, echec du
//!   run si elle ne tient pas
//! - `arene:<widget>` : imprime le widget et la chaine de ses parents
//! - `texte:<caracteres>` : frappe chaque caractere (touche logique), pour
//!   ecrire dans une zone de saisie
//! - `cible:<nom>` : cible la creature suivie de ce nom (sous-chaine, sans casse) la plus proche,
//!   amicale ou non, par `CurrentTarget` + `SetSelection` comme `TargetNearestEnemy`
//! - `camera:<cap°>:<pente°>:<distance>` : cadre la camera de suivi (cap 0 = vers -Z)
//! - `camera-vers:<nom>[:<pente°>:<distance>]` : tourne la camera de suivi vers la creature de ce nom
//! - `camera-vers-objet:<entree>[:<pente°>:<distance>]` : tourne la camera de suivi pour voir
//!   l'objet du monde de cette entree le plus proche (le personnage entre la camera et l'objet)
//! - `objet-absent:<entree>` : assertion, aucun objet du monde de cette entree n'est suivi
//!   (noeud recolte puis retire par le serveur)
//! - `clic-ici:` : clic gauche la ou est le curseur (TSK-1439 : clic au sol en vue du dessus)
//! - `curseur:<fx>:<fy>` : pose le curseur a cette fraction de la fenetre (0..1, depuis le coin haut gauche)
//! - `survol:<nom>` : pose le curseur sur la creature suivie de ce nom (sous-chaine, sans casse) la plus proche
//! - `survol-objet:<entree>` : pose le curseur sur l'objet du monde de cette entree le plus proche
//!   (noeud de recolte, coffre), projete a l'ecran, sans cliquer
//! - `attendre-sort:<id>:<secondes>` : attend le prochain `SPELL_GO` de ce sort lance par le joueur (annonce du
//!   serveur, ex. la survie qui lance seule les sorts du heros), au plus la duree donnee ; suivi d'un
//!   `capture:`, une capture par sort (TSK-1188)
//! - `ecris-fichier:<chemin>` / `attends-fichier:<chemin>:<secondes>` : barriere entre deux
//!   clients lances ensemble (TSK-784) ; l'attente depasse son delai, le run echoue

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::app::AppExit;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};
use quest3d_gui::render::GuiState;

/// Un geste du scenario.
#[derive(Debug, Clone, PartialEq)]
pub enum Etape {
    Attendre(f32),
    Touche(KeyCode),
    /// Touche tenue enfoncee pendant une duree (deplacements).
    /// Touches tenues ensemble (`maintenir:ShiftLeft+KeyW:2`, TSK-1029 : la marche).
    Maintenir(Vec<KeyCode>, f32),
    /// `appuyer:` / `relacher:` (TSK-1029) : touches tenues pendant les gestes suivants (capture en marche).
    Appuyer(Vec<KeyCode>, bool),
    Clic(String, MouseButton),
    ClicIci(MouseButton),
    /// Active le bouton Bevy UI (`ui_widgets::Button`) dont un texte enfant porte ce libelle.
    Bouton(String),
    Capture(String),
    Sonde(String),
    Visible(String, bool),
    Arene(String),
    /// Entites Bevy dessinant un widget : visibilite, position, texte.
    Entites(String),
    Texte(String),
    /// Un cran de molette (1 vers le haut, -1 vers le bas) sur un widget.
    Molette(String, f32),
    /// Glisser a la souris depuis le centre d'un widget, de (dx, dy) unites
    /// d'interface (y vers le haut).
    Glisser(String, f32, f32),
    /// Glisser a la souris depuis le centre d'un widget source vers le centre d'un widget cible.
    GlisserVers(String, String),
    /// Cible la creature suivie dont le nom contient ce texte.
    Cible(String),
    /// Cap et pente en degres, distance : cadrage de la camera de suivi.
    Camera(f32, f32, f32),
    /// Tourne la camera de suivi vers la creature de ce nom.
    CameraVers(String),
    /// Pose le curseur sur l'objet du monde de cette entree le plus proche.
    SurvolObjet(u32),
    /// TSK-1439 : pose le curseur sur la creature de ce nom ; a une fraction de la fenetre.
    Survol(String),
    Curseur(f32, f32),
    /// Tourne la camera vers l'objet du monde de cette entree ; pente (°) et distance facultatives.
    CameraVersObjet(u32, Option<(f32, f32)>),
    /// Echec si un objet du monde de cette entree est encore suivi.
    ObjetAbsent(u32),
    /// Cree le fichier : « j'ai fini mon geste » pour un autre client.
    EcrisFichier(String),
    /// Attend qu'un autre client ait cree le fichier, au plus la duree donnee.
    AttendsFichier(String, f32),
    /// TSK-1188 : attend le prochain `SPELL_GO` de ce sort lance par le joueur, au plus la duree donnee.
    AttendreSort(u32, f32),
}

/// TSK-1188 : nombre de `SPELL_GO` du joueur par sort, tenu par `net_entities` (lu par `attendre-sort`).
pub static SORTS_DU_JOUEUR: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());

/// Un `SPELL_GO` du joueur de plus pour ce sort.
pub fn compter_le_sort(sort: u32) {
    let mut v = SORTS_DU_JOUEUR.lock().unwrap_or_else(|e| e.into_inner());
    match v.iter_mut().find(|(s, _)| *s == sort) {
        Some((_, n)) => *n += 1,
        None => v.push((sort, 1)),
    }
}

/// TSK-1188 : `QUEST3D_CAPTURE_PAR_SORT=<n>` : capture `screenshots/sort_<id>_<k>.jpg` 0,3 s apres chacun des n
/// premiers `SPELL_GO` de chaque sort du joueur, quel que soit l'ordre ou la survie les apprend (banc des sorts).
pub fn capture_par_sort_system(mut commands: Commands, time: Res<Time>, mut vus: Local<Vec<(u32, u32)>>, mut a_prendre: Local<Vec<(u32, u32, f32)>>) {
    static N: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let n = *N.get_or_init(|| quest3d_plateforme::env::var("QUEST3D_CAPTURE_PAR_SORT").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
    if n == 0 {
        return;
    }
    let maintenant = time.elapsed_secs();
    for (sort, compte) in SORTS_DU_JOUEUR.lock().unwrap_or_else(|e| e.into_inner()).iter().copied() {
        let deja = vus.iter().find(|(s, _)| *s == sort).map_or(0, |(_, c)| *c);
        for k in deja..compte.min(n) {
            a_prendre.push((sort, k + 1, maintenant + 0.3));
        }
        match vus.iter_mut().find(|(s, _)| *s == sort) {
            Some(v) => v.1 = compte,
            None => vus.push((sort, compte)),
        }
    }
    a_prendre.retain(|&(sort, k, quand)| {
        if quand > maintenant {
            return true;
        }
        let _ = quest3d_plateforme::fs::create_dir_all("screenshots");
        let chemin = std::path::PathBuf::from(format!("screenshots/sort_{sort}_{k}.jpg"));
        println!("[quest3d][harness] capture par sort : {}", chemin.display());
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(chemin));
        false
    });
}

fn lancements_du_sort(sort: u32) -> u32 {
    SORTS_DU_JOUEUR.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(s, _)| *s == sort).map_or(0, |(_, n)| *n)
}

impl Etape {
    pub fn lire(texte: &str) -> Result<Etape, String> {
        let (verbe, arg) = texte.trim().split_once(':').ok_or_else(|| format!("geste sans « : » : {texte}"))?;
        Ok(match verbe {
            "attendre" => Etape::Attendre(arg.parse().map_err(|_| format!("durée illisible : {arg}"))?),
            "touche" => Etape::Touche(
                serde_json::from_str(&format!("\"{arg}\"")).map_err(|_| format!("touche inconnue : {arg}"))?,
            ),
            "maintenir" => {
                let (touche, duree) = arg.split_once(':').ok_or_else(|| format!("maintenir sans durée : {arg}"))?;
                Etape::Maintenir(
                    touches(touche)?,
                    duree.parse().map_err(|_| format!("durée illisible : {duree}"))?,
                )
            }
            "appuyer" | "relacher" => Etape::Appuyer(touches(arg)?, verbe == "appuyer"),
            "clic" => Etape::Clic(arg.to_string(), MouseButton::Left),
            "clic-droit" => Etape::Clic(arg.to_string(), MouseButton::Right),
            // TSK-1189 : clic droit la ou est le curseur (apres `survol-objet`) : utiliser un objet du monde.
            "clic-droit-ici" => Etape::ClicIci(MouseButton::Right),
            "clic-ici" => Etape::ClicIci(MouseButton::Left),
            "survol" => Etape::Survol(arg.trim().to_string()),
            "curseur" => {
                let (x, y) = arg.split_once(':').ok_or_else(|| format!("curseur attend fx:fy : {arg}"))?;
                Etape::Curseur(x.parse().map_err(|_| format!("fx illisible : {x}"))?, y.parse().map_err(|_| format!("fy illisible : {y}"))?)
            }
            "bouton" => Etape::Bouton(arg.trim().to_string()),
            "capture" => Etape::Capture(arg.to_string()),
            "sonde" => Etape::Sonde(arg.to_string()),
            "visible" => Etape::Visible(arg.to_string(), true),
            "cache" => Etape::Visible(arg.to_string(), false),
            "arene" => Etape::Arene(arg.to_string()),
            "entites" => Etape::Entites(arg.to_string()),
            "texte" => Etape::Texte(arg.to_string()),
            "glisser" => {
                let mut parts = arg.rsplitn(3, ':');
                let (dy, dx, nom) = (parts.next(), parts.next(), parts.next());
                let (Some(dy), Some(dx), Some(nom)) = (dy, dx, nom) else {
                    return Err(format!("glisser attend Widget:dx:dy : {arg}"));
                };
                Etape::Glisser(
                    nom.to_string(),
                    dx.parse().map_err(|_| format!("dx illisible : {dx}"))?,
                    dy.parse().map_err(|_| format!("dy illisible : {dy}"))?,
                )
            }
            "glisser-vers" => {
                let (source, cible) = arg.split_once(':').ok_or_else(|| format!("glisser-vers attend Source:Cible : {arg}"))?;
                Etape::GlisserVers(source.trim().to_string(), cible.trim().to_string())
            }
            "cible" => Etape::Cible(arg.trim().to_string()),
            "camera-vers" => Etape::CameraVers(arg.trim().to_string()),
                        "camera-vers-objet" => {
                let mut m = arg.trim().splitn(3, ':');
                let entree = m.next().unwrap_or("").parse().map_err(|_| format!("entree d'objet illisible : {arg}"))?;
                let reglage = match (m.next(), m.next()) {
                    (Some(p), Some(d)) => Some((p.parse().map_err(|_| format!("pente illisible : {p}"))?, d.parse().map_err(|_| format!("distance illisible : {d}"))?)),
                    _ => None,
                };
                Etape::CameraVersObjet(entree, reglage)
            }
                        "objet-absent" => Etape::ObjetAbsent(arg.trim().parse().map_err(|_| format!("entree d'objet illisible : {arg}"))?),
            "survol-objet" => Etape::SurvolObjet(arg.trim().parse().map_err(|_| format!("entree d'objet illisible : {arg}"))?),
            "camera" => {
                let v: Vec<f32> = arg.split(':').map(|x| x.parse().map_err(|_| format!("camera illisible : {arg}"))).collect::<Result<_, _>>()?;
                let [cap, pente, distance] = v[..] else { return Err(format!("camera attend cap:pente:distance : {arg}")) };
                Etape::Camera(cap, pente, distance)
            }
            "ecris-fichier" => Etape::EcrisFichier(arg.to_string()),
            "attendre-sort" => {
                let (sort, delai) = arg.split_once(':').ok_or_else(|| format!("attendre-sort sans délai : {arg}"))?;
                Etape::AttendreSort(sort.trim().parse().map_err(|_| format!("sort illisible : {sort}"))?, delai.parse().map_err(|_| format!("délai illisible : {delai}"))?)
            }
            "attends-fichier" => {
                let (chemin, delai) = arg.rsplit_once(':').ok_or_else(|| format!("attends-fichier sans délai : {arg}"))?;
                Etape::AttendsFichier(chemin.to_string(), delai.parse().map_err(|_| format!("délai illisible : {delai}"))?)
            }
            "molette" => {
                let (nom, cran) = arg.rsplit_once(':').ok_or_else(|| format!("molette sans cran : {arg}"))?;
                Etape::Molette(nom.to_string(), cran.parse().map_err(|_| format!("cran illisible : {cran}"))?)
            }
            _ => return Err(format!("geste inconnu : {verbe}")),
        })
    }
}

/// `ShiftLeft+KeyW` -> les touches, dans l'ordre.
fn touches(texte: &str) -> Result<Vec<KeyCode>, String> {
    texte.split('+').map(|t| serde_json::from_str(&format!("\"{t}\"")).map_err(|_| format!("touche inconnue : {t}"))).collect()
}

pub fn lire_les_etapes(texte: &str) -> Result<Vec<Etape>, String> {
    texte.split(';').filter(|e| !e.trim().is_empty()).map(Etape::lire).collect()
}

/// Etat du deroulement : le geste courant, et ce qu'il reste a relacher.
#[derive(Default)]
pub struct Deroulement {
    index: usize,
    attente: Option<Timer>,
    touche_a_relacher: Option<KeyCode>,
    /// Relachee a la fin de l'attente en cours.
    touche_maintenue: Vec<KeyCode>,
    bouton_a_relacher: Option<MouseButton>,
    /// Le curseur est pose une image avant l'appui : pose et appui dans la
    /// meme image, le deplacement arrivait entre l'appui et le relachement, le
    /// seuil de glisser etait franchi et aucun `OnClick` ne partait.
    bouton_a_presser: Option<MouseButton>,
    /// TSK-1016 : position visee par le dernier `clic`, et nombre d'images ou
    /// le curseur y est reste. macOS peut livrer en retard l'evenement d'un
    /// deplacement precedent : l'appui tombait alors sur l'ancien widget, ou le
    /// curseur bougeait bouton enfonce et la camera du monde tournait.
    curseur_vise: Option<(Vec2, u8, u16)>,
    /// Comme le clic : le curseur est pose une image avant le cran.
    molette_a_envoyer: Option<f32>,
    /// Glissement en cours : depart et arrivee (pixels fenetre), etape.
    glissement: Option<(Vec2, Vec2, u8)>,
    /// Barriere en cours : le fichier attendu et le temps qu'il reste.
    fichier_attendu: Option<(String, Timer)>,
    /// TSK-1188 : sort attendu, lancements deja vus au debut de l'attente, temps qu'il reste.
    sort_attendu: Option<(u32, u32, Timer)>,
    fini: bool,
}

fn logique(touche: KeyCode) -> Key {
    match touche {
        KeyCode::Enter | KeyCode::NumpadEnter => Key::Enter,
        KeyCode::Escape => Key::Escape,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Space => Key::Space,
        _ => Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
    }
}

fn clavier(touche: KeyCode, etat: ButtonState) -> KeyboardInput {
    KeyboardInput {
        key_code: touche,
        logical_key: logique(touche),
        state: etat,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    }
}

/// Deroule les gestes, un par image au plus (une touche ou un bouton pressé
/// est relache a l'image suivante, comme une frappe breve).
/// Le nom (celui de l'arene) du cadre au bout d'un chemin de cles Lua depuis `_G`.
fn nom_du_chemin_lua(lua: &quest3d_lua::mlua::Lua, chemin: &str) -> Option<String> {
    lua.load(r#"local o = _G ; for k in (...):gmatch("[^.]+") do if type(o) ~= "table" then return nil end ; o = o[k] end ; return type(o) == "table" and (rawget(o, "__name") or rawget(o, "name")) or nil"#)
        .call::<Option<String>>(chemin)
        .ok()
        .flatten()
}

/// TSK-991 : les fenetres et la moitie du joueur 1 en un parametre (systeme au plafond de 16).
#[derive(bevy::ecs::system::SystemParam)]
pub struct PointeurDuHarnais<'w, 's> {
    pub fenetres: Query<'w, 's, &'static mut Window>,
    pub moitie: crate::souris_du_joueur_1::MoitieDuJoueur1<'w, 's>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn derouler_les_etapes_system(
    mut etapes: ResMut<EtapesDuScenario>,
    mut deroulement: Local<Deroulement>,
    time: Res<Time>,
    mut clavier_w: MessageWriter<KeyboardInput>,
    mut souris: ResMut<ButtonInput<MouseButton>>,
    pointeur: PointeurDuHarnais,
    gui_state: Res<GuiState>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
    mut molette_w: MessageWriter<bevy::input::mouse::MouseWheel>,
    mut mouvements: MessageReader<bevy::input::mouse::MouseMotion>,
    mut geste_monde: ResMut<GesteMonde>,
    entites: Query<(
        &quest3d_gui::GuiWidgetEntity,
        &Visibility,
        Option<&InheritedVisibility>,
        &GlobalTransform,
        Option<&Text2d>,
    )>,
) {
    let PointeurDuHarnais { mut fenetres, moitie } = pointeur;
    if !etapes.actif || deroulement.fini {
        return;
    }
    // Glissement, une image par phase : appui, franchissement du seuil de
    // glisser, arrivee, relachement.
    if let Some((depart, arrivee, phase)) = deroulement.glissement.take() {
        let Ok(mut fenetre) = fenetres.single_mut() else { return };
        match phase {
            0 => souris.press(MouseButton::Left),
            1 => fenetre.set_cursor_position(Some(depart + (arrivee - depart).normalize_or_zero() * 8.0)),
            2 => fenetre.set_cursor_position(Some(arrivee)),
            _ => {
                souris.release(MouseButton::Left);
                return;
            }
        }
        deroulement.glissement = Some((depart, arrivee, phase + 1));
        return;
    }
    if let Some(cran) = deroulement.molette_a_envoyer.take() {
        molette_w.write(bevy::input::mouse::MouseWheel {
            unit: bevy::input::mouse::MouseScrollUnit::Line,
            x: 0.0,
            y: cran,
            window: Entity::PLACEHOLDER,
            phase: bevy::input::touch::TouchPhase::Moved,
        });
        return;
    }
    if let Some(touche) = deroulement.touche_a_relacher.take() {
        clavier_w.write(clavier(touche, ButtonState::Released));
        return;
    }
    if let Some(bouton) = deroulement.bouton_a_relacher.take() {
        souris.release(bouton);
        return;
    }
    if let Some(bouton) = deroulement.bouton_a_presser {
        // Trois images de suite sur la cible avant l'appui (au plus deux secondes d'attente).
        if let Some((cible, stables, total)) = deroulement.curseur_vise.as_mut() {
            *total += 1;
            *stables += 1;
            // Un mouvement de souris, bouton tenu, fait tourner la camera de suivi.
            if mouvements.read().count() > 0 && *total < 120 {
                *stables = 0;
            }
            if let Ok(mut fenetre) = fenetres.single_mut() {
                if fenetre.cursor_position().is_none_or(|p| p.distance(*cible) > 1.0) && *total < 120 {
                    fenetre.set_cursor_position(Some(*cible));
                    *stables = 0;
                    return;
                }
            }
            if *stables < 3 && *total < 120 {
                return;
            }
        }
        deroulement.curseur_vise = None;
        deroulement.bouton_a_presser = None;
        souris.press(bouton);
        deroulement.bouton_a_relacher = Some(bouton);
        return;
    }
    let (index, total) = (deroulement.index, etapes.liste.len());
    if let Some(attente) = deroulement.attente.as_mut() {
        let avant = attente.elapsed_secs();
        attente.tick(time.delta());
        if !attente.is_finished() {
            // TSK-1195 : pouls d'une longue attente, ecrit par le fil principal : la veille de gel des scripts
            // (`jeu_solo.sh`) le compte comme une etape ; un jeu fige ne l'ecrit plus (le fil reseau, lui, ecrit encore).
            if (avant / 20.0).floor() < (attente.elapsed_secs() / 20.0).floor() {
                println!("[quest3d][harness] [Etapes {}/{}] attente en cours ({:.0} s)", index, total, attente.elapsed_secs());
            }
            return;
        }
        deroulement.attente = None;
        if !deroulement.touche_maintenue.is_empty() {
            for touche in std::mem::take(&mut deroulement.touche_maintenue) {
                clavier_w.write(clavier(touche, ButtonState::Released));
            }
            return;
        }
    }

    if let Some((chemin, delai)) = deroulement.fichier_attendu.as_mut() {
        delai.tick(time.delta());
        if std::path::Path::new(chemin.as_str()).existe() {
            println!("[quest3d][harness] [Etapes] barrière franchie : {chemin}");
            deroulement.fichier_attendu = None;
        } else if delai.is_finished() {
            eprintln!("[quest3d][harness] ÉCHEC [Etapes] barrière jamais franchie : {chemin}");
            exit.write(AppExit::from_code(1));
            return;
        } else {
            return;
        }
    }

    if let Some((sort, vus, delai)) = deroulement.sort_attendu.as_mut() {
        delai.tick(time.delta());
        if lancements_du_sort(*sort) > *vus {
            println!("[quest3d][harness] [Etapes] sort #{sort} lancé");
            deroulement.sort_attendu = None;
        } else if delai.is_finished() {
            eprintln!("[quest3d][harness] ÉCHEC [Etapes] sort #{sort} jamais lancé");
            exit.write(AppExit::from_code(1));
            return;
        } else {
            return;
        }
    }

    let Some(etape) = etapes.liste.get(deroulement.index).cloned() else {
        if etapes.pilote {
            // TSK-980 : pilote par un scenario Lua, le harnais attend le geste suivant.
            etapes.au_repos = true;
            return;
        }
        println!("[quest3d][harness] [Etapes] Toutes les étapes sont passées.");
        deroulement.fini = true;
        commands.insert_resource(crate::test_harness::ExitDelay(Timer::from_seconds(1.5, TimerMode::Once)));
        return;
    };
    etapes.au_repos = false;
    deroulement.index += 1;
    let numero = deroulement.index;
    let total = etapes.liste.len();

    // En pilotage Lua, un echec termine le scenario (rapport) sans quitter le jeu.
    let echec = |exit: &mut MessageWriter<AppExit>, etapes: &mut EtapesDuScenario, message: String| {
        eprintln!("[quest3d][harness] ÉCHEC [Etapes {numero}/{total}] {message}");
        if etapes.pilote {
            etapes.erreur = Some(message);
        } else {
            exit.write(AppExit::from_code(1));
        }
    };

    match etape {
        Etape::Attendre(s) => {
            deroulement.attente = Some(Timer::from_seconds(s, TimerMode::Once));
        }
        Etape::Cible(_) | Etape::Camera(..) | Etape::CameraVers(_) | Etape::SurvolObjet(_) | Etape::Survol(_) | Etape::Curseur(..) | Etape::CameraVersObjet(..) | Etape::ObjetAbsent(_) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] {etape:?}");
            geste_monde.0 = Some(etape);
        }
        Etape::EcrisFichier(chemin) => {
            if let Some(dossier) = std::path::Path::new(&chemin).parent() {
                let _ = quest3d_plateforme::fs::create_dir_all(dossier);
            }
            match quest3d_plateforme::fs::write(&chemin, b"ok") {
                Ok(()) => println!("[quest3d][harness] [Etapes {numero}/{total}] fichier écrit : {chemin}"),
                Err(e) => echec(&mut exit, &mut etapes, format!("écriture de {chemin} impossible : {e}")),
            }
        }
        Etape::AttendreSort(sort, delai) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] attend le sort #{sort} ({delai}s au plus)");
            deroulement.sort_attendu = Some((sort, lancements_du_sort(sort), Timer::from_seconds(delai, TimerMode::Once)));
        }
        Etape::AttendsFichier(chemin, delai) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] attend le fichier {chemin} ({delai}s au plus)");
            deroulement.fichier_attendu = Some((chemin, Timer::from_seconds(delai, TimerMode::Once)));
        }
        Etape::Touche(touche) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] touche {touche:?}");
            clavier_w.write(clavier(touche, ButtonState::Pressed));
            deroulement.touche_a_relacher = Some(touche);
        }
        Etape::Maintenir(touche, duree) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] maintenir {touche:?} {duree}s");
            for &t in &touche {
                clavier_w.write(clavier(t, ButtonState::Pressed));
            }
            deroulement.touche_maintenue = touche;
            deroulement.attente = Some(Timer::from_seconds(duree, TimerMode::Once));
        }
        Etape::Appuyer(touches, appui) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] {} {touches:?}", if appui { "appuyer" } else { "relacher" });
            for t in touches {
                clavier_w.write(clavier(t, if appui { ButtonState::Pressed } else { ButtonState::Released }));
            }
        }
        Etape::Clic(nom, bouton) => {
            // TSK-1283 : un chemin Lua (`AccountLogin.UI.PasswordEditBox`) vise un cadre sans nom (interface 4.4).
            let nom = match (gui_state.arena.by_name.contains_key(&nom), lua_runtime.as_ref().and_then(|r| r.0.read().ok())) {
                (false, Some(lua)) if nom.contains('.') => nom_du_chemin_lua(&lua.lua, &nom).unwrap_or(nom),
                _ => nom,
            };
            let Some(&idx) = gui_state.arena.by_name.get(&nom) else {
                return echec(&mut exit, &mut etapes, format!("{nom} absent de l'arène"));
            };
            let Some(rect) = gui_state.rects.get(&idx).copied() else {
                return echec(&mut exit, &mut etapes, format!("{nom} sans géométrie résolue"));
            };
            let Ok(mut fenetre) = fenetres.single_mut() else { return };
            let Vec2 { x, y } = centre_en_fenetre(rect, &fenetre, &moitie);
            println!("[quest3d][harness] [Etapes {numero}/{total}] clic {bouton:?} sur {nom} {rect:?}");
            fenetre.set_cursor_position(Some(Vec2::new(x, y)));
            deroulement.curseur_vise = Some((Vec2::new(x, y), 0, 0));
            deroulement.bouton_a_presser = Some(bouton);
        }
        Etape::ClicIci(bouton) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] clic {bouton:?} sur place");
            deroulement.bouton_a_presser = Some(bouton);
        }
        Etape::Glisser(nom, dx, dy) => {
            let Some(&idx) = gui_state.arena.by_name.get(&nom) else {
                return echec(&mut exit, &mut etapes, format!("{nom} absent de l'arène"));
            };
            let Some(rect) = gui_state.rects.get(&idx).copied() else {
                return echec(&mut exit, &mut etapes, format!("{nom} sans géométrie résolue"));
            };
            let Ok(mut fenetre) = fenetres.single_mut() else { return };
            let echelle = quest3d_gui::ui_scale::unites_vers_pixels(fenetre.height());
            let depart = centre_en_fenetre(rect, &fenetre, &moitie);
            let arrivee = depart + Vec2::new(dx * echelle, -dy * echelle);
            println!("[quest3d][harness] [Etapes {numero}/{total}] glisser {nom} de ({dx}, {dy})");
            fenetre.set_cursor_position(Some(depart));
            deroulement.glissement = Some((depart, arrivee, 0));
        }
        Etape::GlisserVers(source, cible) => {
            let Some(&s_idx) = gui_state.arena.by_name.get(&source) else {
                return echec(&mut exit, &mut etapes, format!("{source} absent de l'arène"));
            };
            let Some(s_rect) = gui_state.rects.get(&s_idx).copied() else {
                return echec(&mut exit, &mut etapes, format!("{source} sans géométrie résolue"));
            };
            let Some(&c_idx) = gui_state.arena.by_name.get(&cible) else {
                return echec(&mut exit, &mut etapes, format!("{cible} absent de l'arène"));
            };
            let Some(c_rect) = gui_state.rects.get(&c_idx).copied() else {
                return echec(&mut exit, &mut etapes, format!("{cible} sans géométrie résolue"));
            };
            let Ok(mut fenetre) = fenetres.single_mut() else { return };
            let depart = centre_en_fenetre(s_rect, &fenetre, &moitie);
            let arrivee = centre_en_fenetre(c_rect, &fenetre, &moitie);
            println!("[quest3d][harness] [Etapes {numero}/{total}] glisser de {source} vers {cible}");
            fenetre.set_cursor_position(Some(depart));
            deroulement.glissement = Some((depart, arrivee, 0));
        }
        Etape::Molette(nom, cran) => {
            let Some(&idx) = gui_state.arena.by_name.get(&nom) else {
                return echec(&mut exit, &mut etapes, format!("{nom} absent de l'arène"));
            };
            let Some(rect) = gui_state.rects.get(&idx).copied() else {
                return echec(&mut exit, &mut etapes, format!("{nom} sans géométrie résolue"));
            };
            let Ok(mut fenetre) = fenetres.single_mut() else { return };
            let Vec2 { x, y } = centre_en_fenetre(rect, &fenetre, &moitie);
            println!("[quest3d][harness] [Etapes {numero}/{total}] molette {cran} sur {nom} {rect:?}");
            fenetre.set_cursor_position(Some(Vec2::new(x, y)));
            deroulement.molette_a_envoyer = Some(cran);
        }
        Etape::Capture(nom) => {
            let dir = std::path::PathBuf::from("screenshots");
            let _ = quest3d_plateforme::fs::create_dir_all(&dir);
            let horodatage = quest3d_plateforme::time::SystemTime::now()
                .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let chemin = dir.join(format!("etapes_{nom}_{horodatage}.jpg"));
            println!("[quest3d][harness] [Etapes {numero}/{total}] capture {}", chemin.display());
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(chemin));
            deroulement.attente = Some(Timer::from_seconds(0.5, TimerMode::Once));
        }
        Etape::Sonde(code) => {
            let lu = lua_runtime
                .as_ref()
                .and_then(|r| r.0.read().ok())
                .map(|engine| {
                    engine
                        .lua
                        .load(&code)
                        .eval::<quest3d_lua::mlua::Value>()
                        .map(|v| format!("{v:?}"))
                        .unwrap_or_else(|e| format!("erreur : {e}"))
                })
                .unwrap_or_else(|| "pas de moteur Lua".into());
            println!("[quest3d][harness] [Etapes {numero}/{total}] sonde {code} -> {lu}");
        }
        Etape::Bouton(libelle) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] bouton {libelle:?}");
            commands.queue(move |world: &mut World| {
                let mut q = world.query_filtered::<(Entity, &Children), With<bevy::ui_widgets::Button>>();
                let boutons: Vec<(Entity, Vec<Entity>)> = q.iter(world).map(|(e, c)| (e, c.to_vec())).collect();
                let trouve = boutons.into_iter().find(|(_, enfants)| enfants.iter().any(|&c| world.get::<Text>(c).is_some_and(|t| t.0 == libelle || sans_accents(&t.0) == sans_accents(&libelle))));
                match trouve {
                    Some((e, _)) => world.trigger(bevy::ui_widgets::Activate { entity: e }),
                    None => eprintln!("[quest3d][harness] ÉCHEC [Etapes] bouton : aucun bouton « {libelle} »"),
                }
            });
        }
        Etape::Texte(texte) => {
            println!("[quest3d][harness] [Etapes {numero}/{total}] texte {texte:?}");
            let neutre = KeyCode::Unidentified(bevy::input::keyboard::NativeKeyCode::Unidentified);
            for c in texte.chars() {
                let logique = if c == ' ' { Key::Space } else { Key::Character(c.to_string().into()) };
                for etat in [ButtonState::Pressed, ButtonState::Released] {
                    clavier_w.write(KeyboardInput {
                        key_code: neutre,
                        logical_key: logique.clone(),
                        state: etat,
                        text: Some(c.to_string().into()),
                        repeat: false,
                        window: Entity::PLACEHOLDER,
                    });
                }
            }
        }
        Etape::Entites(nom) => {
            let Some(&idx) = gui_state.arena.by_name.get(&nom) else {
                return echec(&mut exit, &mut etapes, format!("{nom} absent de l'arène"));
            };
            let lignes: Vec<String> = entites
                .iter()
                .filter(|(w, ..)| w.0 == idx)
                .map(|(_, v, h, t, texte)| {
                    format!(
                        "{:?}/{} a {:?} texte={:?}",
                        v,
                        h.is_none_or(|h| h.get()),
                        t.translation(),
                        texte.map(|x| x.0.chars().take(30).collect::<String>())
                    )
                })
                .collect();
            println!("[quest3d][harness] [Etapes {numero}/{total}] entites {nom} ({}) : {}", lignes.len(), lignes.join(" ; "));
        }
        Etape::Arene(nom) => {
            let mut chaine = Vec::new();
            let mut courant = gui_state.arena.by_name.get(&nom).copied();
            while let Some(i) = courant {
                let n = &gui_state.arena.nodes[i];
                chaine.push(format!(
                    "{}[{:?} {:?}/{} vu={} rect={:?} tex={:?} couleur={:?} texte={:?}]",
                    n.name,
                    n.kind,
                    n.strata,
                    n.level,
                    n.visible,
                    gui_state.rects.get(&i),
                    n.texture_file,
                    n.color,
                    n.text.as_deref().map(|t| t.chars().take(40).collect::<String>())
                ));
                courant = n.parent;
            }
            println!("[quest3d][harness] [Etapes {numero}/{total}] arene {}", chaine.join(" <- "));
            // TSK-1182 : bilan des descendants (un cadre vu mais vide a l'ecran).
            if let Some(&racine) = gui_state.arena.by_name.get(&nom) {
                let (mut pile, mut tous, mut vus, mut contenu) = (vec![racine], 0, 0, Vec::new());
                while let Some(i) = pile.pop() {
                    let n = &gui_state.arena.nodes[i];
                    pile.extend(&n.children);
                    tous += 1;
                    if gui_state.arena.is_visible(i) {
                        vus += 1;
                        if (n.text.is_some() || n.texture_file.is_some()) && contenu.len() < 12 {
                            contenu.push(format!("{}:{:?}:{:?}", n.text.as_deref().or(n.texture_file.as_deref()).unwrap_or("").chars().take(24).collect::<String>(), gui_state.rects.get(&i).map(|r| (r.x as i32, r.y as i32, r.w as i32, r.h as i32)), n.strata));
                        }
                    }
                }
                println!("[quest3d][harness] [Etapes {numero}/{total}] arene {nom} : {tous} noeuds, {vus} visibles ; {}", contenu.join(" | "));
            }
        }
        Etape::Visible(nom, attendu) => {
            let Some(&idx) = gui_state.arena.by_name.get(&nom) else {
                if attendu {
                    return echec(&mut exit, &mut etapes, format!("{nom} absent de l'arène, attendu visible"));
                }
                println!("[quest3d][harness] [Etapes {numero}/{total}] {nom} absent de l'arène (conforme)");
                return;
            };
            let vu = gui_state.arena.is_visible(idx);
            if vu != attendu {
                let propre = gui_state.arena.nodes[idx].visible;
                return echec(
                    &mut exit,
                    &mut etapes,
                    format!("{nom} : visible={vu} (le sien={propre}), attendu {attendu}"),
                );
            }
            println!("[quest3d][harness] [Etapes {numero}/{total}] {nom} visible={vu} (conforme)");
        }
    }
}

/// Geste qui touche au monde (cible, camera) : execute par `gestes_monde_system`,
/// le systeme des etapes ayant deja trop de parametres.
#[derive(Resource, Default)]
pub struct GesteMonde(pub Option<Etape>);

/// Objet du monde de cette entree le plus proche de `depuis` : guid et position.
fn objet_le_plus_proche(
    entree: u32,
    depuis: Vec3,
    remote_q: &Query<(&crate::net_entities::RemoteEntity, &Transform, Option<&crate::net_entities::NameplateStats>)>,
    noms: &crate::net_entities::NameCache,
) -> Option<(u64, Vec3)> {
    remote_q
        .iter()
        .filter(|(r, _, _)| noms.gameobject_guid_to_entry.get(&r.guid) == Some(&entree))
        .map(|(r, t, _)| (r.guid, t.translation))
        .min_by(|a, b| a.1.distance(depuis).total_cmp(&b.1.distance(depuis)))
}

/// Nom de la creature suivie la plus proche de `depuis` contenant `motif`.
fn creature_nommee(
    motif: &str,
    depuis: Vec3,
    remote_q: &Query<(&crate::net_entities::RemoteEntity, &Transform, Option<&crate::net_entities::NameplateStats>)>,
    noms: &crate::net_entities::NameCache,
) -> Option<(u64, String, Vec3)> {
    let motif = motif.to_lowercase();
    remote_q
        .iter()
        .filter_map(|(r, t, stats)| {
            // Une creature morte (vie connue a 0) n'est pas une cible : le geste vise comme un joueur.
            if stats.is_some_and(|s| s.health == Some(0)) {
                return None;
            }
            // Creature, ou autre joueur (invitation, rituel : on cible un membre du groupe par son nom).
            let nom = match r.name_key? {
                crate::net_entities::NameKey::Creature(entree) => noms.creatures.get(&entree)?,
                crate::net_entities::NameKey::Player(guid) => noms.players.get(&guid)?,
                _ => return None,
            };
            nom.to_lowercase().contains(&motif).then(|| (r.guid, nom.clone(), t.translation))
        })
        .min_by(|a, b| a.2.distance(depuis).total_cmp(&b.2.distance(depuis)))
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn gestes_monde_system(
    mut geste: ResMut<GesteMonde>,
    avatar_q: Query<&Transform, With<crate::camera_follow::Avatar>>,
    vue_q: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    remote_q: Query<(&crate::net_entities::RemoteEntity, &Transform, Option<&crate::net_entities::NameplateStats>)>,
    noms: Res<crate::net_entities::NameCache>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    mut cible: ResMut<crate::combat_target::CurrentTarget>,
    mut camera_q: Query<&mut crate::camera_follow::FollowCamera>,
    mut exit: MessageWriter<AppExit>,
    vue_3d: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut fenetres: Query<&mut Window>,
) {
    let Some(etape) = geste.0.take() else { return };
    let depuis = avatar_q.single().or_else(|_| vue_q.single()).map(|t| t.translation).unwrap_or(Vec3::ZERO);
    match etape {
        Etape::Cible(nom) => {
            let Some((guid, vrai_nom, pos)) = creature_nommee(&nom, depuis, &remote_q, &noms) else {
                let vues: Vec<String> = remote_q.iter().filter_map(|(r, t, _)| match r.name_key {
                    Some(crate::net_entities::NameKey::Creature(e)) => Some(format!("{}@{:.0}m", noms.creatures.get(&e).map_or(format!("#{e}"), |n| n.clone()), t.translation.distance(depuis))),
                    Some(crate::net_entities::NameKey::Player(g)) => Some(format!("joueur {}@{:.0}m", noms.players.get(&g).map_or(format!("0x{g:X}"), |n| n.clone()), t.translation.distance(depuis))),
                    _ => None,
                }).take(60).collect();
                eprintln!("[quest3d][harness] ÉCHEC [Etapes] cible : aucune creature suivie ne contient « {nom} » (depuis {depuis:?}, avatar={}, vues : {})", avatar_q.single().is_ok(), vues.join(", "));
                exit.write(AppExit::from_code(1));
                return;
            };
            cible.0 = Some(guid);
            if let Ok(guard) = world_conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SetSelection(guid));
                }
            }
            println!("[quest3d][harness] [Etapes] cible {vrai_nom} 0x{guid:X} a {:.1} m", pos.distance(depuis));
        }
        Etape::Camera(cap, pente, distance) => {
            for mut c in &mut camera_q {
                c.yaw = cap.to_radians();
                c.pitch = pente.to_radians();
                c.distance = distance;
                c.current_distance = distance;
            }
        }
        Etape::ObjetAbsent(entree) => match objet_le_plus_proche(entree, depuis, &remote_q, &noms) {
            Some((guid, pos)) => {
                eprintln!("[quest3d][harness] ÉCHEC [Etapes] objet-absent : objet {entree} 0x{guid:X} encore suivi a {:.1} m", pos.distance(depuis));
                exit.write(AppExit::from_code(1));
            }
            None => println!("[quest3d][harness] [Etapes] objet {entree} absent (conforme)"),
        },
        Etape::CameraVersObjet(entree, reglage) => {
            let Some(pos) = objet_le_plus_proche(entree, depuis, &remote_q, &noms).map(|(_, p)| p) else {
                eprintln!("[quest3d][harness] ÉCHEC [Etapes] camera-vers-objet : objet {entree} absent");
                exit.write(AppExit::from_code(1));
                return;
            };
            let d = pos - depuis;
            for mut c in &mut camera_q {
                c.yaw = (-d.x).atan2(-d.z);
                if let Some((pente, distance)) = reglage {
                    c.pitch = pente.to_radians();
                    c.distance = distance;
                    c.current_distance = distance;
                }
            }
            println!("[quest3d][harness] [Etapes] camera vers l'objet {entree} a {:.1} m", d.length());
        }
        Etape::SurvolObjet(entree) => {
            let objet = objet_le_plus_proche(entree, depuis, &remote_q, &noms);
            let ecran = objet.and_then(|(_, pos)| {
                let (camera, global) = vue_3d.single().ok()?;
                // Meme point que la detection du survol (`noeuds_recolte`) : 0,5 m au-dessus du sol.
                camera.world_to_viewport(global, pos + Vec3::Y * 0.5).ok()
            });
            let (Some((guid, pos)), Some(ecran), Ok(mut fenetre)) = (objet, ecran, fenetres.single_mut()) else {
                eprintln!("[quest3d][harness] ÉCHEC [Etapes] survol-objet : objet {entree} absent ou hors champ ({objet:?})");
                exit.write(AppExit::from_code(1));
                return;
            };
            fenetre.set_cursor_position(Some(ecran));
            println!("[quest3d][harness] [Etapes] curseur sur l'objet {entree} 0x{guid:X} a {:.1} m, ecran {ecran:?}", pos.distance(depuis));
        }
        Etape::Survol(nom) => {
            let unite = creature_nommee(&nom, depuis, &remote_q, &noms);
            // Le centre de la sphere de clic (`mouse_target_picking_system`, vue du dessus) : 1 m au-dessus des pieds.
            let ecran = unite.as_ref().and_then(|(_, _, pos)| {
                let (camera, global) = vue_3d.single().ok()?;
                camera.world_to_viewport(global, *pos + Vec3::Y).ok()
            });
            let (Some((guid, vrai_nom, pos)), Some(ecran), Ok(mut fenetre)) = (unite, ecran, fenetres.single_mut()) else {
                eprintln!("[quest3d][harness] ÉCHEC [Etapes] survol : aucune creature « {nom} » a l'ecran");
                exit.write(AppExit::from_code(1));
                return;
            };
            fenetre.set_cursor_position(Some(ecran));
            println!("[quest3d][harness] [Etapes] curseur sur {vrai_nom} 0x{guid:X} a {:.1} m, ecran {ecran:?}", pos.distance(depuis));
        }
        Etape::Curseur(fx, fy) => {
            if let Ok(mut fenetre) = fenetres.single_mut() {
                let p = Vec2::new(fx * fenetre.width(), fy * fenetre.height());
                fenetre.set_cursor_position(Some(p));
                println!("[quest3d][harness] [Etapes] curseur en {p:?}");
            }
        }
        Etape::CameraVers(arg) => {
            // « nom » ou « nom:pente°:distance » (le nom peut contenir des espaces, pas de « : »).
            let mut morceaux = arg.splitn(3, ':');
            let nom = morceaux.next().unwrap_or("").to_string();
            let reglage = match (morceaux.next().and_then(|x| x.parse::<f32>().ok()), morceaux.next().and_then(|x| x.parse::<f32>().ok())) {
                (Some(p), Some(d)) => Some((p, d)),
                _ => None,
            };
            let Some((_, vrai_nom, pos)) = creature_nommee(&nom, depuis, &remote_q, &noms) else {
                eprintln!("[quest3d][harness] ÉCHEC [Etapes] camera-vers : aucune creature suivie ne contient « {nom} »");
                exit.write(AppExit::from_code(1));
                return;
            };
            let d = pos - depuis;
            for mut c in &mut camera_q {
                c.yaw = (-d.x).atan2(-d.z);
                if let Some((pente, distance)) = reglage {
                    c.pitch = pente.to_radians();
                    c.distance = distance;
                    c.current_distance = distance;
                }
            }
            println!("[quest3d][harness] [Etapes] camera vers {vrai_nom} (cap {:.0}°)", (-d.x).atan2(-d.z).to_degrees());
        }
        _ => {}
    }
}

/// Les gestes lus sur la ligne de commande.
#[derive(Resource, Default, Clone)]
pub struct EtapesDuScenario {
    pub actif: bool,
    pub liste: Vec<Etape>,
    /// TSK-980 : les gestes sont fournis au fil de l'eau par un scenario Lua ; au bout de la liste,
    /// le harnais attend (`au_repos`) au lieu de finir, et un echec remplit `erreur`.
    pub pilote: bool,
    pub au_repos: bool,
    pub erreur: Option<String>,
}

/// TSK-1315 : centre d'un widget en position curseur (pixels, origine haut-gauche), bande du
/// format borne (TSK-970) comprise : le meme calcul que le hit-test, a l'envers. TSK-991 : en
/// ecran partage, dans la moitie du joueur 1 (hors ecran partage, `screen_to_window` comme avant).
fn centre_en_fenetre(rect: quest3d_gui::Rect, fenetre: &Window, moitie: &crate::souris_du_joueur_1::MoitieDuJoueur1) -> Vec2 {
    let centre = Vec2::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    crate::souris_du_joueur_1::point_en_fenetre(centre, fenetre, moitie)
}

/// TSK-1157 : libelle de bouton sans accents (« Démoniste humaine » = « Demoniste humaine ») : les scenarios
/// ecrits avant l'accentuation de l'interface de survie restent valables.
pub fn sans_accents(t: &str) -> String {
    t.chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'À' | 'Â' | 'Ä' => 'A',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'î' | 'ï' => 'i',
            'Î' | 'Ï' => 'I',
            'ô' | 'ö' => 'o',
            'Ô' | 'Ö' => 'O',
            'ù' | 'û' | 'ü' => 'u',
            'Ù' | 'Û' | 'Ü' => 'U',
            'ç' => 'c',
            'Ç' => 'C',
            autre => autre,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn un_libelle_sans_accents_vise_le_bouton_accentue() {
        assert_eq!(super::sans_accents("Démoniste humaine"), "Demoniste humaine");
        assert_eq!(super::sans_accents("Prêtre troll — Défaite"), "Pretre troll — Defaite");
    }

    use super::*;

    #[test]
    fn les_gestes_se_lisent() {
        let e = lire_les_etapes("touche:Minus; attendre:1.5;clic:ChatFrame2Tab;capture:x;cache:Foo").unwrap();
        assert_eq!(e[0], Etape::Touche(KeyCode::Minus));
        assert_eq!(e[1], Etape::Attendre(1.5));
        assert_eq!(e[2], Etape::Clic("ChatFrame2Tab".into(), MouseButton::Left));
        assert_eq!(e[4], Etape::Visible("Foo".into(), false));
        assert_eq!(lire_les_etapes("maintenir:KeyW:1.5").unwrap(), vec![Etape::Maintenir(vec![KeyCode::KeyW], 1.5)]);
        assert_eq!(
            lire_les_etapes("maintenir:ShiftLeft+KeyW:2").unwrap(),
            vec![Etape::Maintenir(vec![KeyCode::ShiftLeft, KeyCode::KeyW], 2.0)]
        );
        assert_eq!(
            lire_les_etapes("appuyer:ShiftLeft+KeyW;relacher:KeyW").unwrap(),
            vec![Etape::Appuyer(vec![KeyCode::ShiftLeft, KeyCode::KeyW], true), Etape::Appuyer(vec![KeyCode::KeyW], false)]
        );
        assert!(lire_les_etapes("touche:PasUneTouche").is_err());
        assert_eq!(lire_les_etapes("cible:Garde").unwrap(), vec![Etape::Cible("Garde".into())]);
        assert_eq!(lire_les_etapes("survol-objet:1731").unwrap(), vec![Etape::SurvolObjet(1731)]);
        assert_eq!(lire_les_etapes("survol:Loup;curseur:0.5:0.25;clic-ici:").unwrap(), vec![Etape::Survol("Loup".into()), Etape::Curseur(0.5, 0.25), Etape::ClicIci(MouseButton::Left)]);
        assert_eq!(lire_les_etapes("clic-droit-ici:").unwrap(), vec![Etape::ClicIci(MouseButton::Right)]);
        assert!(lire_les_etapes("survol-objet:filon").is_err());
        assert_eq!(lire_les_etapes("camera-vers-objet:1731:35:7").unwrap(), vec![Etape::CameraVersObjet(1731, Some((35.0, 7.0)))]);
        assert_eq!(lire_les_etapes("objet-absent:1731").unwrap(), vec![Etape::ObjetAbsent(1731)]);
        assert_eq!(lire_les_etapes("camera-vers-objet:1618").unwrap(), vec![Etape::CameraVersObjet(1618, None)]);
        assert_eq!(lire_les_etapes("camera:90:-0.2:12").unwrap(), vec![Etape::Camera(90.0, -0.2, 12.0)]);
        assert!(lire_les_etapes("camera:90:12").is_err());
        assert_eq!(
            lire_les_etapes("ecris-fichier:/tmp/a/b;attends-fichier:/tmp/a/c:30").unwrap(),
            vec![Etape::EcrisFichier("/tmp/a/b".into()), Etape::AttendsFichier("/tmp/a/c".into(), 30.0)]
        );
        assert!(lire_les_etapes("attends-fichier:/tmp/x").is_err());
        assert_eq!(lire_les_etapes("attendre-sort:133:20").unwrap(), vec![Etape::AttendreSort(133, 20.0)]);
        assert!(lire_les_etapes("attendre-sort:133").is_err());
        let avant = lancements_du_sort(987_654);
        compter_le_sort(987_654);
        assert_eq!(lancements_du_sort(987_654), avant + 1);
    }

    #[test]
    fn tsk1283_un_chemin_lua_donne_le_nom_du_cadre() {
        let lua = quest3d_lua::mlua::Lua::new();
        lua.load(r#"Racine = { UI = { Champ = { name = "AnonymousFrame_0x1" } } }"#).exec().unwrap();
        assert_eq!(nom_du_chemin_lua(&lua, "Racine.UI.Champ").as_deref(), Some("AnonymousFrame_0x1"));
        assert_eq!(nom_du_chemin_lua(&lua, "Racine.Absent.Champ"), None);
    }
}

/// TSK-1315 : `clic:GameMenuButtonOptions` du 2026-11-22 (PC, fenetre 3096x1296, `quest3dUIAspect`
/// 1 = 16:9 borne) n'ouvrait pas `VideoOptionsFrame`. Mesure sans fenetre : le menu de jeu reel
/// (pack FrameXML du client) monte avec le HUD et les familles qui couvrent le centre de l'ecran.
#[cfg(test)]
mod tests_tsk1315 {
    use crate::gui_host::{init_ui_family, mount_ui_family, register_wow_file_loader, UiFamily};
    use bevy::prelude::Vec2;
    use quest3d_gui::{GuiState, Rect};
    use quest3d_lua::mlua::prelude::*;
    use quest3d_lua::LuaEngine;

    /// 16:9 borne : l'espace virtuel fait 768 * 16/9 de large, quelle que soit la fenetre.
    const ECRAN: Rect = Rect { x: 0.0, y: 0.0, w: 768.0 * 16.0 / 9.0, h: 768.0 };
    const FENETRE: (f32, f32) = (3096.0, 1296.0);
    /// Le HUD et ce qui peut recouvrir le centre en jeu ; `Bags` : `ShowUIPanel` ferme le sac a dos.
    const FAMILLES: [UiFamily; 9] = [
        UiFamily::Bags, UiFamily::ActionBars, UiFamily::PlayerFrame, UiFamily::TargetFrame, UiFamily::Minimap,
        UiFamily::Chat, UiFamily::Buffs, UiFamily::Popups, UiFamily::GameMenu,
    ];

    fn menu_ouvert() -> (LuaEngine, GuiState) {
        let engine = LuaEngine::new().expect("moteur Lua");
        register_wow_file_loader(&engine.lua, "wotlk-stock").expect("chargeur");
        let mut gui_state = GuiState::default();
        gui_state.load(quest3d_gui::parser::parse_framexml(crate::hud_native::HUD_FRAMEXML), ECRAN);
        for famille in FAMILLES {
            init_ui_family(&engine, famille, "wotlk-stock").expect("famille initialisee");
        }
        // Echap : `ToggleGameMenu` montre le menu (meme voie que la touche en jeu).
        engine.lua.load("ShowUIPanel(GameMenuFrame)").exec().expect("ouverture du menu");
        for famille in FAMILLES {
            mount_ui_family(&engine.lua, &mut gui_state, famille, ECRAN).expect("famille montee");
        }
        (engine, gui_state)
    }

    #[test]
    fn tsk1315_le_clic_au_centre_de_video_ouvre_videooptionsframe() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let (engine, gui_state) = menu_ouvert();
        let idx = *gui_state.arena.by_name.get("GameMenuButtonOptions").expect("bouton Video dans l'arene");
        assert!(gui_state.arena.is_visible(idx), "le bouton Video doit etre visible menu ouvert");
        let r = *gui_state.rects.get(&idx).expect("bouton sans rectangle");
        let centre = Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        let nom = |i: Option<usize>| i.map(|i| gui_state.arena.nodes[i].name.clone());

        // 1. Au centre du bouton, aucun cadre ne le recouvre.
        assert_eq!(
            nom(quest3d_gui::topmost_widget_at(&gui_state, centre)).as_deref(),
            Some("GameMenuButtonOptions"),
            "pile sous le curseur : {:?}",
            quest3d_gui::input::widgets_at(&gui_state, centre)
        );

        // 2. Le curseur que posait le harnais (sans la bande du 16:9 borne) tombait a cote :
        //    en 3096x1296, la bande fait (3096 - 1296 * 16/9) / 2 = 396 px.
        let (w, h) = FENETRE;
        let echelle = h / 768.0;
        let bande = (w - h * 16.0 / 9.0) / 2.0;
        let ancien_curseur_x = centre.x * echelle;
        let point_vu_par_le_hit_test = (ancien_curseur_x - bande) / echelle;
        eprintln!(
            "[TSK-1315] bouton {r:?} ; ancien curseur x={ancien_curseur_x:.0} px -> x={point_vu_par_le_hit_test:.1} ; bande {bande:.0} px ; touche {:?}",
            nom(quest3d_gui::topmost_widget_at(&gui_state, Vec2::new(point_vu_par_le_hit_test, centre.y)))
        );
        assert!(
            point_vu_par_le_hit_test < r.x,
            "l'ancien calcul du harnais visait {point_vu_par_le_hit_test:.1}, a gauche du bouton ({:.1}..{:.1})",
            r.x,
            r.x + r.w
        );
        assert_ne!(
            nom(quest3d_gui::topmost_widget_at(&gui_state, Vec2::new(point_vu_par_le_hit_test, centre.y))).as_deref(),
            Some("GameMenuButtonOptions")
        );
        // Le nouveau calcul retombe au centre du bouton (meme formule que `screen_to_window`).
        let nouveau_curseur_x = centre.x * echelle + bande;
        assert!(((nouveau_curseur_x - bande) / echelle - centre.x).abs() < 0.01);

        // 3. Le `OnClick` du bouton, par la voie du pont (script inline de l'arene), ouvre la fenetre.
        let inline = gui_state.arena.nodes[idx].scripts.get("OnClick").cloned();
        let bouton = engine.lua.create_string("LeftButton").unwrap();
        engine
            .fire_frame_script_with_args(
                "GameMenuButtonOptions",
                "OnClick",
                LuaMultiValue::from_vec(vec![LuaValue::String(bouton)]),
                inline.as_deref(),
            )
            .expect("OnClick du bouton Video");
        let ouvert: bool = engine.lua.load("return VideoOptionsFrame:IsShown() and true or false").eval().unwrap();
        assert!(ouvert, "VideoOptionsFrame doit s'ouvrir au clic sur Video");
    }
}
