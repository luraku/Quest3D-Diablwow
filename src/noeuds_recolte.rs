//! TSK-757 -- fleche au-dessus des noeuds de recolte (herboristerie, minage) que le joueur
//! peut recolter. Fonction propre a Quest3D : le client 3.3.5a d'origine ne signale pas les
//! noeuds.
//!
//! Un noeud n'est pas reconnu par son nom : c'est un `GameObject` dont le gabarit
//! (`SMSG_GAMEOBJECT_QUERY_RESPONSE`) est de type COFFRE (3) et dont le verrou (`data[0]`,
//! `Lock.dbc`) demande la serrurerie Herboristerie ou Minage. Le niveau requis est le
//! `Skill` du verrou, compare a `PLAYER_SKILL_INFO` (`skills::PlayerSkills`).
//!
//! Le rendu reutilise le composant partage de `role_icons.rs` (projection au-dessus de
//! l'entite) ; la CVar de TSK-758 ne le pilote pas : TSK-757 a sa propre CVar.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use quest3d_net::world::{GameObjectInfo, WorldCommand};

use crate::net_entities::{NameCache, RemoteEntity};
use crate::net_movement::WorldConnection;
use crate::skills::PlayerSkills;

pub const TYPE_COFFRE: u32 = 3;
/// `LockType.dbc` : 2 = Herbalism, 3 = Mining (noms verifies dans le client, voir les tests).
const SERRURERIE_HERBORISTERIE: u32 = 2;
const SERRURERIE_MINAGE: u32 = 3;
/// `Lock.dbc` : `Type[n] == 2` = verrou de competence (`LOCK_KEY_SKILL`).
const CLE_COMPETENCE: u32 = 2;
/// `SkillLine.dbc`.
const COMPETENCE_HERBORISTERIE: u32 = 182;
const COMPETENCE_MINAGE: u32 = 186;
/// Distance max (m) pour interroger un gabarit : evite la rafale a l'entree d'une zone.
pub(crate) const PORTEE_REQUETE: f32 = 120.0;
const REQUETES_PAR_IMAGE: usize = 2;
pub(crate) const HAUTEUR_FLECHE: f32 = 2.2;

/// Ce que demande un verrou de recolte : competence (`SkillLine`) et niveau.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exigence {
    pub competence: u32,
    pub niveau: u32,
}

/// `Lock.dbc` 3.3.5a : `Type[8]` champs 1..9, `Index[8]` 9..17, `Skill[8]` 17..25. Ne garde que
/// les verrous d'herboristerie et de minage.
pub fn table_verrous(lock_dbc: &[u8]) -> HashMap<u32, Exigence> {
    let mut sortie = HashMap::new();
    let Ok(t) = quest3d_formats::dbc::DbcTable::parse(lock_dbc) else { return sortie };
    if t.field_count < 25 {
        return sortie;
    }
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        for n in 0..8 {
            if r.get_u32(1 + n) != CLE_COMPETENCE {
                continue;
            }
            let competence = match r.get_u32(9 + n) {
                SERRURERIE_HERBORISTERIE => COMPETENCE_HERBORISTERIE,
                SERRURERIE_MINAGE => COMPETENCE_MINAGE,
                _ => continue,
            };
            sortie.insert(r.get_u32(0), Exigence { competence, niveau: r.get_u32(17 + n) });
            break;
        }
    }
    sortie
}

/// Exigence de recolte d'un gabarit, `None` si ce n'est pas un noeud.
pub fn exigence_du_gabarit(go_type: u32, lock_id: u32, verrous: &HashMap<u32, Exigence>) -> Option<Exigence> {
    if go_type != TYPE_COFFRE || lock_id == 0 {
        return None;
    }
    verrous.get(&lock_id).copied()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Etat {
    /// Metier appris et niveau suffisant.
    Recoltable,
    /// Metier appris, niveau trop bas : la tentative reste possible, la fleche est grisee.
    TropBas,
    /// Metier non appris : pas de fleche.
    SansMetier,
}

pub fn evaluer(exigence: Exigence, competences: &HashMap<u32, quest3d_net::world::skills::SkillInfo>) -> Etat {
    match competences.get(&exigence.competence) {
        None => Etat::SansMetier,
        Some(c) if (c.current_value as u32) < exigence.niveau => Etat::TropBas,
        Some(_) => Etat::Recoltable,
    }
}

/// CVar `quest3dGatherArrows` (0/1, defaut 1).
#[derive(Resource)]
pub struct FlechesRecolteOption(pub bool);

impl Default for FlechesRecolteOption {
    fn default() -> Self {
        Self(true)
    }
}

#[derive(Resource, Default)]
pub struct GabaritsObjets {
    pub par_entree: HashMap<u32, GameObjectInfo>,
    demandes: HashSet<u32>,
    /// `Lock.dbc` filtre, charge une fois.
    verrous: Option<HashMap<u32, Exigence>>,
}

impl GabaritsObjets {
    /// Exigence de recolte d'une entree d'objet, si son gabarit est connu et que c'est un noeud.
    /// `None` aussi tant que `Lock.dbc` n'est pas charge (lu par `rendre_fleches_system`).
    pub fn exigence(&self, entry: u32) -> Option<Exigence> {
        let info = self.par_entree.get(&entry)?;
        exigence_du_gabarit(info.go_type, info.data[0], self.verrous.as_ref()?)
    }

    /// TSK-991 etape 9 : faut-il demander ce gabarit (ni connu, ni deja demande) ? Le note demande.
    pub(crate) fn a_demander(&mut self, entry: u32) -> bool {
        !self.par_entree.contains_key(&entry) && self.demandes.insert(entry)
    }
}

/// Rangs des sorts de recolte, d'Apprenti a Grand maitre (Herb Gathering, Mining).
const RANGS_HERBORISTERIE: [u32; 6] = [2366, 2368, 3570, 11993, 28695, 50300];
const RANGS_MINAGE: [u32; 6] = [2575, 2576, 3564, 10248, 29354, 50310];

/// Le sort a lancer sur un noeud : le plus haut rang connu du metier qu'il demande. Le client
/// 3.3.5a ouvre un noeud verrouille par ce sort (`CMSG_CAST_SPELL` sur l'objet) ;
/// `CMSG_GAMEOBJ_USE` ne l'ouvre pas.
pub fn sort_de_recolte(exigence: Exigence, connus: &[u32]) -> Option<u32> {
    let rangs: &[u32] = match exigence.competence {
        COMPETENCE_HERBORISTERIE => &RANGS_HERBORISTERIE,
        COMPETENCE_MINAGE => &RANGS_MINAGE,
        _ => return None,
    };
    rangs.iter().rev().copied().find(|r| connus.contains(r))
}

/// Icone de role d'un noeud (herbes ou minerais), pour la minicarte.
pub fn role_du_noeud(e: Exigence) -> crate::role_icons::RoleId {
    if e.competence == COMPETENCE_HERBORISTERIE {
        crate::role_icons::RoleId::NoeudHerbes
    } else {
        crate::role_icons::RoleId::NoeudMinerais
    }
}

#[derive(Component)]
pub struct FlecheNoeud {
    pub guid: u64,
}

fn charger_verrous(cache: Option<&crate::icon_cache::IconCache>) -> HashMap<u32, Exigence> {
    cache
        .and_then(|c| c.mpq())
        .and_then(|m| m.read(r"DBFilesClient\Lock.dbc"))
        .map(|b| table_verrous(&b))
        .unwrap_or_default()
}

/// Transports (navires `0x1FC`, ascenseurs et tram `0xF120`) : leur gabarit porte le trajet (`Data0..2`), il faut
/// l'avoir meme loin du joueur (TSK-819).
fn est_un_transport(guid: u64) -> bool {
    matches!(guid >> 52, 0x1FC | 0xF12)
}

/// Demande le gabarit des objets de jeu proches, une fois par `entry`, au plus
/// `REQUETES_PAR_IMAGE` par image.
pub fn demander_gabarits_system(
    mut gabarits: ResMut<GabaritsObjets>,
    names: Res<NameCache>,
    world_conn: Res<WorldConnection>,
    avatar_q: Query<&Transform, With<crate::camera_follow::Avatar>>,
    remote_q: Query<(&RemoteEntity, &GlobalTransform)>,
) {
    // Pas de garde sur la CVar des fleches : la recolte (`sort_de_recolte`) et l'infobulle du
    // noeud lisent aussi ces gabarits.
    let Ok(avatar) = avatar_q.single() else { return };
    let mut a_demander = Vec::new();
    for (remote, tf) in &remote_q {
        let Some(&entry) = names.gameobject_guid_to_entry.get(&remote.guid) else { continue };
        if gabarits.par_entree.contains_key(&entry)
            || gabarits.demandes.contains(&entry)
            || a_demander.iter().any(|(e, _)| *e == entry)
            || (tf.translation().distance(avatar.translation) > PORTEE_REQUETE && !est_un_transport(remote.guid))
        {
            continue;
        }
        a_demander.push((entry, remote.guid));
        if a_demander.len() >= REQUETES_PAR_IMAGE {
            break;
        }
    }
    if a_demander.is_empty() {
        return;
    }
    let Ok(garde) = world_conn.handle.lock() else { return };
    let Some(handle) = garde.as_ref() else { return };
    for (entry, guid) in a_demander {
        let _ = handle.commands_tx.send(WorldCommand::QueryGameObject { entry, guid });
        gabarits.demandes.insert(entry);
    }
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn rendre_fleches_system(
    mut commands: Commands,
    option: Res<FlechesRecolteOption>,
    mut gabarits: ResMut<GabaritsObjets>,
    names: Res<NameCache>,
    skills: Res<PlayerSkills>,
    cache: Option<Res<crate::icon_cache::IconCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materiaux: ResMut<Assets<ColorMaterial>>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    // TSK-991 etape 9 : pas d'entite de la carte du joueur 2 (a un joueur, aucune n'existe).
    remote_q: Query<(&RemoteEntity, &GlobalTransform), Without<quest3d_multi::cartes::DeLaCarte2>>,
    mut fleches: Query<(Entity, &mut Transform, &FlecheNoeud, &MeshMaterial2d<ColorMaterial>)>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let Some(window) = windows.iter().next() else { return };
    // TSK-991 : la moitie du joueur 1 en ecran partage (fleches rapportees a sa vue).
    let zone = moitie.zone(window);
    let Ok((camera, cam_global)) = camera_q.single() else { return };
    if gabarits.verrous.is_none() {
        if cache.as_deref().and_then(|c| c.mpq()).is_none() {
            return; // MPQ pas encore pretes : on reessaie a l'image suivante
        }
        gabarits.verrous = Some(charger_verrous(cache.as_deref()));
    }
    let mut actifs = HashSet::new();
    if option.0 {
        let verrous = gabarits.verrous.as_ref().unwrap();
        for (remote, tf) in &remote_q {
            let Some(entry) = names.gameobject_guid_to_entry.get(&remote.guid) else { continue };
            let Some(info) = gabarits.par_entree.get(entry) else { continue };
            let Some(exigence) = exigence_du_gabarit(info.go_type, info.data[0], verrous) else { continue };
            let etat = evaluer(exigence, &skills.skills);
            if etat == Etat::SansMetier {
                continue;
            }
            let Some(pos) = crate::role_icons::projeter_au_dessus(window, zone, camera, cam_global, tf.translation(), HAUTEUR_FLECHE, 119.0) else {
                continue;
            };
            actifs.insert(remote.guid);
            let couleur = if etat == Etat::Recoltable { Color::srgb(1.0, 0.85, 0.1) } else { Color::srgb(0.55, 0.55, 0.55) };
            if let Some((_, mut t, _, mat)) = fleches.iter_mut().find(|(_, _, f, _)| f.guid == remote.guid) {
                t.translation = pos;
                if let Some(mut m) = materiaux.get_mut(&mat.0) {
                    m.color = couleur;
                }
                continue;
            }
            commands.spawn((
                Mesh2d(meshes.add(Triangle2d::new(Vec2::new(-11.0, 10.0), Vec2::new(11.0, 10.0), Vec2::new(0.0, -12.0)))),
                MeshMaterial2d(materiaux.add(ColorMaterial::from_color(couleur))),
                Transform::from_translation(pos),
                FlecheNoeud { guid: remote.guid },
            ));
        }
    }
    for (entite, _, f, _) in &fleches {
        if !actifs.contains(&f.guid) {
            commands.entity(entite).despawn();
        }
    }
}

/// Couleurs de l'infobulle : `HIGHLIGHT_FONT_COLOR` et `RED_FONT_COLOR` du FrameXML.
const BLANC: (f32, f32, f32) = (1.0, 1.0, 1.0);
const ROUGE: (f32, f32, f32) = (1.0, 0.125, 0.125);

/// Seconde ligne de l'infobulle d'un noeud, comme le client 3.3.5a : « Requires Mining »
/// (`ITEM_REQ_SKILL`), en rouge si le metier manque ou si son niveau est trop bas.
pub fn ligne_d_exigence(exigence: Exigence, competences: &HashMap<u32, quest3d_net::world::skills::SkillInfo>, nom_du_metier: &str) -> (String, (f32, f32, f32)) {
    let couleur = if evaluer(exigence, competences) == Etat::Recoltable { BLANC } else { ROUGE };
    (format!("Requires {nom_du_metier}"), couleur)
}

/// Nom du metier pour l'infobulle : `SkillLine.dbc`, sinon le nom anglais.
fn nom_du_metier(competence: u32, table: Option<&crate::skills::TableDesCompetences>) -> String {
    match table.map(|t| t.ligne(competence)) {
        Some(crate::skills::LigneDeCompetence::Visible { nom, .. }) if !nom.is_empty() => nom,
        _ if competence == COMPETENCE_MINAGE => "Mining".into(),
        _ => "Herbalism".into(),
    }
}

/// Montre l'infobulle d'un noeud : arguments `nom, ligne, r, g, b`.
pub(crate) const LUA_MONTRER_INFOBULLE: &str = r#"local nom, ligne, r, g, b = ...
if not GameTooltip then return end
GameTooltip:Hide()
GameTooltip_SetDefaultAnchor(GameTooltip, UIParent)
GameTooltip:SetText(nom, 1, 1, 1)
GameTooltip:AddLine(ligne, r, g, b)
GameTooltip:Show()"#;
/// La cache si c'est encore celle du noeud (un bouton survole a pu la prendre).
pub(crate) const LUA_CACHER_INFOBULLE: &str = "if GameTooltip and GameTooltip:IsOwned(UIParent) then GameTooltip:Hide() end";

/// Infobulle au survol d'un noeud de recolte (nom, metier requis), dans le `GameTooltip` du
/// FrameXML, ancre par defaut comme pour une unite. Le client d'origine la remplit en C ; aucun
/// evenement Lua ne la demande. Ne touche a l'infobulle que si c'est la sienne (`IsOwned`).
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn infobulle_noeud_system(
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    remote_q: Query<(&RemoteEntity, &GlobalTransform)>,
    names: Res<NameCache>,
    gabarits: Res<GabaritsObjets>,
    skills: Res<PlayerSkills>,
    table: Option<Res<crate::skills::TableDesCompetences>>,
    gui_input: Option<Res<quest3d_gui::input::GuiInputState>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut survol: Local<Option<u64>>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let Some(runtime) = lua_runtime else { return };
    let survole = (|| {
        if gui_input.as_ref().is_some_and(|g| g.hovered.is_some()) {
            return None;
        }
        // TSK-991 : en ecran partage, rien depuis la moitie droite (hors du champ de la camera 1).
        let curseur = crate::souris_du_joueur_1::curseur_du_monde(windows.iter().next()?, &moitie)?;
        let (camera, cam_global) = camera_q.single().ok()?;
        let rayon = camera.viewport_to_world(cam_global, curseur).ok()?;
        let (origine, direction) = (rayon.origin, rayon.direction.as_vec3());
        let mut meilleur: Option<(u64, f32)> = None;
        for (remote, tf) in &remote_q {
            let Some(entry) = names.gameobject_guid_to_entry.get(&remote.guid) else { continue };
            if gabarits.exigence(*entry).is_none() {
                continue;
            }
            // Un noeud est bas : centre a 0,5 m du sol, tolerance de 1,5 m autour du rayon.
            let centre = tf.translation() + Vec3::Y * 0.5;
            let t = (centre - origine).dot(direction);
            if t <= 0.2 || t > 60.0 || centre.distance(origine + direction * t) > 1.5 {
                continue;
            }
            if meilleur.is_none_or(|(_, m)| t < m) {
                meilleur = Some((remote.guid, t));
            }
        }
        meilleur.map(|(g, _)| g)
    })();
    if survole == *survol {
        return;
    }
    let Ok(engine) = runtime.0.read() else { return };
    let contenu = survole.and_then(|guid| {
        let entry = names.gameobject_guid_to_entry.get(&guid)?;
        let info = gabarits.par_entree.get(entry)?;
        let exigence = gabarits.exigence(*entry)?;
        let (ligne, couleur) = ligne_d_exigence(exigence, &skills.skills, &nom_du_metier(exigence.competence, table.as_deref()));
        Some((info.name.clone(), ligne, couleur))
    });
    let resultat = match contenu {
        Some((nom, ligne, (r, g, b))) => engine
            .lua
            .load(LUA_MONTRER_INFOBULLE)
            .call::<()>((nom, ligne, r, g, b)),
        None => engine.lua.load(LUA_CACHER_INFOBULLE).exec(),
    };
    if let Err(e) = resultat {
        warn!("[recolte] infobulle du noeud : {e}");
    }
    *survol = survole;
}

pub struct NoeudsRecoltePlugin;

impl Plugin for NoeudsRecoltePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FlechesRecolteOption>()
            .init_resource::<GabaritsObjets>()
            .add_systems(Update, (demander_gabarits_system, rendre_fleches_system, infobulle_noeud_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::skills::SkillInfo;

    fn comp(id: u32, v: u16) -> HashMap<u32, SkillInfo> {
        HashMap::from([(id, SkillInfo { skill_id: id, current_value: v, max_value: 75, bonus: 0 })])
    }

    #[test]
    fn l_infobulle_dit_le_metier_requis_en_rouge_s_il_manque() {
        let minage = Exigence { competence: 186, niveau: 50 };
        assert_eq!(ligne_d_exigence(minage, &comp(186, 60), "Mining"), ("Requires Mining".into(), BLANC));
        assert_eq!(ligne_d_exigence(minage, &comp(186, 10), "Mining").1, ROUGE, "niveau trop bas");
        assert_eq!(ligne_d_exigence(minage, &comp(182, 300), "Mining").1, ROUGE, "metier absent");
    }

    #[test]
    fn le_sort_de_recolte_est_le_plus_haut_rang_connu_du_bon_metier() {
        let minage = Exigence { competence: 186, niveau: 1 };
        let herbes = Exigence { competence: 182, niveau: 1 };
        assert_eq!(sort_de_recolte(minage, &[2366, 2575]), Some(2575));
        assert_eq!(sort_de_recolte(minage, &[2575, 2576, 3564]), Some(3564));
        assert_eq!(sort_de_recolte(herbes, &[2575, 2366, 2368]), Some(2368));
        assert_eq!(sort_de_recolte(minage, &[2366]), None, "herboriste sans minage");
    }

    #[test]
    fn un_noeud_est_un_coffre_a_verrou_de_recolte() {
        let verrous = HashMap::from([(19, Exigence { competence: 186, niveau: 50 })]);
        assert_eq!(exigence_du_gabarit(3, 19, &verrous), Some(Exigence { competence: 186, niveau: 50 }));
        assert_eq!(exigence_du_gabarit(3, 0, &verrous), None, "coffre sans verrou");
        assert_eq!(exigence_du_gabarit(3, 77, &verrous), None, "verrou qui n'est pas de recolte");
        assert_eq!(exigence_du_gabarit(5, 19, &verrous), None, "pas un coffre");
    }

    #[test]
    fn sans_metier_trop_bas_suffisant() {
        let ex = Exigence { competence: 186, niveau: 50 };
        assert_eq!(evaluer(ex, &HashMap::new()), Etat::SansMetier);
        assert_eq!(evaluer(ex, &comp(182, 300)), Etat::SansMetier, "un autre metier ne compte pas");
        assert_eq!(evaluer(ex, &comp(186, 49)), Etat::TropBas);
        assert_eq!(evaluer(ex, &comp(186, 50)), Etat::Recoltable);
        assert_eq!(evaluer(ex, &comp(186, 300)), Etat::Recoltable);
        // changement de niveau : meme noeud, etat different
        assert_ne!(evaluer(ex, &comp(186, 10)), evaluer(ex, &comp(186, 60)));
    }

    /// Les verrous reels du client : types de verrou nommes par `LockType.dbc`, exigences
    /// herboristerie/minage de `Lock.dbc` (valeurs lues le 2026-10-02).
    #[test]
    fn verrous_reels_du_client() {
        let dir = std::path::PathBuf::from(quest3d_mpq::chemin_du_client_de_test());
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]) else { return };
        let lt = quest3d_formats::dbc::DbcTable::parse(&mpq.read(r"DBFilesClient\LockType.dbc").unwrap()).unwrap();
        assert_eq!(lt.get_row(SERRURERIE_HERBORISTERIE).unwrap().get_string(1), "Herbalism");
        assert_eq!(lt.get_row(SERRURERIE_MINAGE).unwrap().get_string(1), "Mining");
        let verrous = table_verrous(&mpq.read(r"DBFilesClient\Lock.dbc").unwrap());
        assert_eq!(verrous[&8], Exigence { competence: 182, niveau: 25 });
        assert_eq!(verrous[&9], Exigence { competence: 182, niveau: 50 });
        assert_eq!(verrous[&18], Exigence { competence: 186, niveau: 25 });
        assert_eq!(verrous[&22], Exigence { competence: 186, niveau: 125 });
        assert!(verrous.len() > 30, "{} verrous de recolte", verrous.len());
        // jamais d'autre competence que les deux metiers
        assert!(verrous.values().all(|e| e.competence == 182 || e.competence == 186));
        let sl = quest3d_formats::dbc::DbcTable::parse(&mpq.read(r"DBFilesClient\SkillLine.dbc").unwrap()).unwrap();
        assert_eq!(sl.get_row(182).unwrap().get_string(3), "Herbalism");
        assert_eq!(sl.get_row(186).unwrap().get_string(3), "Mining");
    }
}
