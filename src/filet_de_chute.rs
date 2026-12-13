//! TSK-1339 : filet de securite contre la chute sans fin. Un joueur passe sous une surface (trou de collision,
//! collider pas encore charge pendant le deplacement) tombe indefiniment : aucun sol n'existe plus sous lui. Apres
//! `CHUTE_AVANT_SAUVETAGE` secondes de chute a la vitesse maximale, sans aucun sol jusqu'a `PORTEE_SOUS` metres sous
//! lui, il est ramene au dernier endroit ou il touchait le sol. Sans appui connu (position sauvegardee deja sous la
//! carte), il est pose sur la surface la plus haute au-dessus de lui : sous une ville, le premier obstacle vu d'en
//! dessous est le relief sur lequel la ville est posee, pas la rue. Une vraie chute (falaise, saut) a un sol dessous :
//! elle n'est pas touchee.
//!
//! Detection immediate (2026-12-07) : des que l'appui est perdu, si rien n'attend dessous (ni collider a quelque
//! distance que ce soit, ni terrain ADT de la tuile, ni eau) et que la tuile et ses WMO sont poses, le joueur est
//! recale apres `CONFIRMATION` s sur son dernier appui, recule de `RECUL` a l'oppose du deplacement. Le filet de 2 s
//! reste le dernier recours.

use avian3d::prelude::{SpatialQuery, SpatialQueryFilter};
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;

use crate::camera_follow::{Avatar, PlayerJumpState};
use crate::coords::{to_world, world_to_tile};
use crate::net_entities::PlayerStats;
use crate::settings::ControleDuJoueur;
use crate::tiles::{PlacementSpawnQueue, StreamedTiles, TerrainDeTuile, WorldOrigin};
use crate::water::WaterVolumes;

/// Duree de chute (s) a la vitesse maximale avant de chercher a sauver : ~60 m de chute.
pub const CHUTE_AVANT_SAUVETAGE: f32 = 2.0;
/// Vitesse verticale (yd/s) a partir de laquelle la chute compte (la vitesse maximale est -35).
pub const VITESSE_DE_CHUTE: f32 = -30.0;
/// Portee des rayons : sous le joueur (un sol existe-t-il encore ?) et au-dessus (la surface traversee).
pub const PORTEE_SOUS: f32 = 1000.0;
pub const PORTEE_DESSUS: f32 = 2000.0;
/// Detection immediate : duree (s) sans aucun sol avant de recaler (laisse passer une image sans collider).
pub const CONFIRMATION: f32 = 0.25;
/// Recul (yd) du dernier appui, a l'oppose du deplacement.
pub const RECUL: f32 = 0.75;

#[derive(Resource, Default)]
pub struct FiletDeChute {
    pub en_chute_depuis: f32,
    /// Dernier endroit ou le joueur touchait le sol.
    pub dernier_appui: Option<Vec3>,
    /// Duree de chute sans aucun sol dessous (detection immediate).
    pub sans_sol_depuis: f32,
    /// Nombre de recalages depuis le lancement (journal `[chute]`).
    pub recalages: u32,
}

/// Ou reposer le joueur, ou rien : `sol_dessous` vrai, la chute est legitime (un sol l'attend). Sinon le dernier
/// appui, a defaut la plus haute surface au-dessus (`x`, `z` du joueur).
pub fn ou_reposer(en_chute_depuis: f32, sol_dessous: bool, dernier_appui: Option<Vec3>, position: Vec3, plus_haute_dessus: Option<f32>) -> Option<Vec3> {
    if en_chute_depuis < CHUTE_AVANT_SAUVETAGE || sol_dessous {
        return None;
    }
    dernier_appui.map(|a| a + Vec3::Y * 0.1).or_else(|| plus_haute_dessus.map(|y| Vec3::new(position.x, y + 0.1, position.z)))
}

/// Le dessus de la plus haute surface au-dessus de `p` : rayons successifs vers le haut (au plus 8 surfaces).
fn plus_haute_surface(spatial_query: &SpatialQuery, p: Vec3) -> Option<f32> {
    let filtre = SpatialQueryFilter::default();
    let mut depart = p;
    let mut plus_haute = None;
    for _ in 0..8 {
        let reste = PORTEE_DESSUS - (depart.y - p.y);
        if reste <= 0.0 {
            break;
        }
        let Some(h) = spatial_query.cast_ray(depart, Dir3::Y, reste, true, &filtre) else { break };
        let y = depart.y + h.distance;
        plus_haute = Some(y);
        depart = Vec3::new(p.x, y + 0.05, p.z);
    }
    // Le dessus de cette surface (epaisseur d'un plancher ou d'un toit).
    plus_haute.map(|y| spatial_query.cast_ray(Vec3::new(p.x, y + 3.0, p.z), Dir3::NEG_Y, 4.0, true, &filtre).map_or(y, |d| y + 3.0 - d.distance))
}

/// Etat qui autorise le recalage immediat : en descente, ni vol, ni nage, ni eau, ni trajectoire imposee (taxi,
/// vehicule, cinematique), ni mort. Un saut volontaire n'est surveille qu'une fois en descente.
pub fn chute_a_surveiller(saut: &PlayerJumpState, impose: bool, mort: bool) -> bool {
    saut.is_jumping && saut.vertical_velocity <= 0.0 && !saut.en_vol && !saut.nageait && !saut.dans_l_eau && !impose && !mort
}

/// Ce qui attend sous le joueur a cette image.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dessous {
    /// Un collider, a n'importe quelle distance.
    pub sol_physique: bool,
    /// Le terrain ADT de la tuile (maillage pose, collider ou non) sous les pieds.
    pub terrain: bool,
    /// Une surface d'eau sous les pieds.
    pub eau: bool,
    /// La tuile sous le joueur est posee et ses placements (WMO) ne sont plus en file : sinon « pas de sol » n'est
    /// qu'un collider pas encore charge.
    pub tuile_prete: bool,
}

impl Dessous {
    pub fn trou(&self) -> bool {
        self.tuile_prete && !self.sol_physique && !self.terrain && !self.eau
    }
}

/// Duree sans sol mise a jour, et vrai quand le trou est confirme (`CONFIRMATION` secondes de suite).
pub fn trou_confirme(sans_sol_depuis: f32, dt: f32, surveiller: bool, dessous: &Dessous) -> (f32, bool) {
    if !surveiller || !dessous.trou() {
        return (0.0, false);
    }
    let t = sans_sol_depuis + dt;
    (t, t >= CONFIRMATION)
}

/// Le dernier appui recule de `RECUL` dans le sens inverse du deplacement (de l'appui vers la position de chute),
/// pour ne pas retomber aussitot dans le meme trou.
pub fn recule(appui: Vec3, position: Vec3) -> Vec3 {
    appui - Vec3::new(position.x - appui.x, 0.0, position.z - appui.z).normalize_or_zero() * RECUL
}

/// Hauteur la plus haute du maillage a la verticale de `(x, z)` qui ne depasse pas `plafond` (triangles en XZ).
pub fn hauteur_du_maillage(positions: &[[f32; 3]], indices: impl Iterator<Item = usize>, x: f32, z: f32, plafond: f32) -> Option<f32> {
    let v: Vec<usize> = indices.collect();
    let mut meilleure: Option<f32> = None;
    for t in v.chunks_exact(3) {
        let (Some(a), Some(b), Some(c)) = (positions.get(t[0]), positions.get(t[1]), positions.get(t[2])) else { continue };
        let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
        if d.abs() < 1e-9 {
            continue;
        }
        let l1 = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / d;
        let l2 = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / d;
        let l3 = 1.0 - l1 - l2;
        if l1 < -1e-4 || l2 < -1e-4 || l3 < -1e-4 {
            continue;
        }
        let y = l1 * a[1] + l2 * b[1] + l3 * c[1];
        if y <= plafond && meilleure.is_none_or(|m| y > m) {
            meilleure = Some(y);
        }
    }
    meilleure
}

/// Le sol sous le dernier appui recule (a defaut l'appui lui-meme, si le recul tombe hors d'un sol proche).
fn appui_recule(spatial_query: &SpatialQuery, appui: Vec3, position: Vec3) -> Vec3 {
    let r = recule(appui, position);
    spatial_query
        .cast_ray(r + Vec3::Y, Dir3::NEG_Y, 2.0, true, &SpatialQueryFilter::default())
        .map_or(appui, |h| Vec3::new(r.x, r.y + 1.0 - h.distance, r.z))
}

#[allow(clippy::too_many_arguments)] // systeme Bevy : une ressource ou requete par parametre
pub fn filet_de_chute_system(
    time: Res<Time>,
    spatial_query: SpatialQuery,
    mut etat: ResMut<FiletDeChute>,
    mut saut: ResMut<PlayerJumpState>,
    mut avatar: Query<&mut Transform, With<Avatar>>,
    monde: (Option<Res<StreamedTiles>>, Option<Res<PlacementSpawnQueue>>, Option<Res<WorldOrigin>>, Option<Res<WaterVolumes>>),
    joueur: (Option<Res<ControleDuJoueur>>, Option<Res<PlayerStats>>),
    terrains: Query<(&TerrainDeTuile, &Mesh3d)>,
    meshes: Res<Assets<Mesh>>,
) {
    let Ok(mut t) = avatar.single_mut() else { return };
    let (streamed, file, origine, eau) = monde;
    // Appui : au sol avec un sol mesure sous les pieds (pas l'attente d'apparition, ou rien n'est encore sous lui).
    if !saut.is_jumping && saut.sol_precedent.is_some() {
        etat.dernier_appui = Some(t.translation);
    }
    let filtre = SpatialQueryFilter::default();
    let p = t.translation;
    let origine = origine.map_or((0.0, 0.0), |o| (o.x, o.y));
    let (wx, wy) = to_world(p.x, p.z, origine.0, origine.1);

    // Detection immediate : appui perdu et rien dessous (ni collider, ni terrain ADT, ni eau), confirme `CONFIRMATION` s.
    let impose = joueur.0.as_deref().is_some_and(|c| c.en_vehicule || c.en_trajectoire || c.en_cinematique);
    let mort = joueur.1.as_deref().is_some_and(|s| s.health == Some(0));
    let surveiller = chute_a_surveiller(&saut, impose, mort);
    let mut sol_dessous = None;
    let dessous = if surveiller {
        let tuile = world_to_tile(wx, wy);
        let file_proche = file.as_deref().is_some_and(|f| f.is_active() && f.tuile().is_none_or(|q| (q.0 - tuile.0).abs() <= 1 && (q.1 - tuile.1).abs() <= 1));
        let tuile_prete = streamed.as_deref().is_some_and(|s| s.contient(tuile)) && !file_proche;
        let sol_physique = spatial_query.cast_ray(p, Dir3::NEG_Y, f32::MAX, true, &filtre).is_some();
        sol_dessous = Some(sol_physique);
        let eau = !sol_physique && eau.as_deref().and_then(|e| e.get_water_at(Vec3::new(p.x, p.y - 1.0e4, p.z))).is_some_and(|w| w.water_y <= p.y);
        let terrain = tuile_prete && !sol_physique && !eau && terrains.iter().filter(|(td, _)| td.tuile == tuile).any(|(_, m)| {
            let Some(mesh) = meshes.get(&m.0) else { return false };
            let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return false };
            match mesh.indices() {
                Some(i) => hauteur_du_maillage(pos, i.iter(), p.x, p.z, p.y).is_some(),
                None => hauteur_du_maillage(pos, 0..pos.len(), p.x, p.z, p.y).is_some(),
            }
        });
        Dessous { sol_physique, terrain, eau, tuile_prete }
    } else {
        Dessous::default()
    };
    let (duree, confirme) = trou_confirme(etat.sans_sol_depuis, time.delta_secs(), surveiller, &dessous);
    etat.sans_sol_depuis = duree;
    if let (true, Some(appui)) = (confirme, etat.dernier_appui) {
        let r = appui_recule(&spatial_query, appui, p) + Vec3::Y * 0.1;
        recaler(&mut etat, &mut saut, &mut t, p, r, (wx, wy), "aucun sol sous le point de chute (ni collider, ni terrain, ni eau)");
        return;
    }

    // Dernier recours (filet d'origine) : 2 s de chute a pleine vitesse, aucun sol dessous.
    if !(saut.is_jumping && saut.vertical_velocity <= VITESSE_DE_CHUTE) {
        etat.en_chute_depuis = 0.0;
        return;
    }
    etat.en_chute_depuis += time.delta_secs();
    if etat.en_chute_depuis < CHUTE_AVANT_SAUVETAGE {
        return;
    }
    let sol_dessous = sol_dessous.unwrap_or_else(|| spatial_query.cast_ray(p, Dir3::NEG_Y, PORTEE_SOUS, true, &filtre).is_some());
    let plus_haute = if sol_dessous || etat.dernier_appui.is_some() { None } else { plus_haute_surface(&spatial_query, p) };
    let appui = etat.dernier_appui.map(|a| appui_recule(&spatial_query, a, p));
    match ou_reposer(etat.en_chute_depuis, sol_dessous, appui, p, plus_haute) {
        Some(r) => recaler(&mut etat, &mut saut, &mut t, p, r, (wx, wy), "chute sans fin (dernier recours apres 2 s)"),
        None if !sol_dessous && etat.en_chute_depuis >= CHUTE_AVANT_SAUVETAGE + 5.0 => {
            warn!("[chute] chute sans fin en ({:.1}, {:.1}, {:.1}) et aucune surface au-dessus", p.x, p.y, p.z);
            etat.en_chute_depuis = CHUTE_AVANT_SAUVETAGE;
        }
        None => {}
    }
}

/// Pose le joueur en `r`, arrete la chute et journalise. La position recalee part au serveur a l'image suivante :
/// `follow_camera_system` voit la fin de la chute (`en_l_air` faux) et `send_movement_system` envoie
/// `MSG_MOVE_FALL_LAND` avec la position courante de l'avatar.
fn recaler(etat: &mut FiletDeChute, saut: &mut PlayerJumpState, t: &mut Transform, p: Vec3, r: Vec3, monde: (f32, f32), cause: &str) {
    etat.recalages += 1;
    warn!(
        "[chute] recalage n°{} : de ({:.1}, {:.1}, {:.1}) [monde {:.1}, {:.1}, {:.1}] a ({:.1}, {:.1}, {:.1}) ; cause : {cause}",
        etat.recalages, p.x, p.y, p.z, monde.0, monde.1, p.y, r.x, r.y, r.z
    );
    t.translation = r;
    saut.is_jumping = false;
    saut.vertical_velocity = 0.0;
    saut.jump_forward_velocity = Vec3::ZERO;
    etat.en_chute_depuis = 0.0;
    etat.sans_sol_depuis = 0.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk1339_le_filet_ne_repose_qu_une_chute_sans_sol_apres_le_delai() {
        let p = Vec3::new(10.0, -50.0, 20.0);
        let appui = Some(Vec3::new(12.0, 99.0, 21.0));
        assert_eq!(ou_reposer(0.5, false, appui, p, None), None, "chute trop courte");
        assert_eq!(ou_reposer(3.0, true, appui, p, None), None, "un sol attend dessous : chute legitime");
        assert_eq!(ou_reposer(3.0, false, appui, p, Some(75.0)), Some(Vec3::new(12.0, 99.1, 21.0)), "retour au dernier appui");
        assert_eq!(ou_reposer(3.0, false, None, p, Some(99.5)), Some(Vec3::new(10.0, 99.6, 20.0)), "sans appui : la plus haute surface");
        assert_eq!(ou_reposer(3.0, false, None, p, None), None, "rien au-dessus : rien a faire");
    }

    fn en_chute() -> PlayerJumpState {
        PlayerJumpState { is_jumping: true, vertical_velocity: -3.0, ..Default::default() }
    }

    const TROU: Dessous = Dessous { sol_physique: false, terrain: false, eau: false, tuile_prete: true };

    /// Avance la detection image par image (1/60 s) ; rend l'image du recalage, ou rien.
    fn images_avant_recalage(surveiller: bool, dessous: Dessous, images: usize) -> Option<usize> {
        let mut duree = 0.0;
        for n in 1..=images {
            let (d, confirme) = trou_confirme(duree, 1.0 / 60.0, surveiller, &dessous);
            duree = d;
            if confirme {
                return Some(n);
            }
        }
        None
    }

    #[test]
    fn tsk1339_filet_aucun_sol_confirme_recale_vite() {
        let n = images_avant_recalage(true, TROU, 600).expect("trou confirme");
        assert!((14..=16).contains(&n), "confirmation en ~0,25 s, pas 2 s : {n} images");
        assert_eq!(trou_confirme(0.0, 1.0 / 60.0, true, &TROU), (1.0 / 60.0, false), "une image ne suffit pas");
    }

    #[test]
    fn tsk1339_filet_un_sol_dessous_meme_tres_loin_ou_de_l_eau_ou_le_terrain_empeche_le_recalage() {
        for d in [Dessous { sol_physique: true, ..TROU }, Dessous { terrain: true, ..TROU }, Dessous { eau: true, ..TROU }] {
            assert_eq!(images_avant_recalage(true, d, 600), None, "{d:?}");
        }
    }

    #[test]
    fn tsk1339_filet_tuile_non_chargee_rien() {
        assert_eq!(images_avant_recalage(true, Dessous { tuile_prete: false, ..TROU }, 600), None);
    }

    #[test]
    fn tsk1339_filet_taxi_nage_vol_mort_ou_montee_du_saut_rien() {
        assert!(chute_a_surveiller(&en_chute(), false, false), "chute ordinaire surveillee");
        assert!(!chute_a_surveiller(&en_chute(), true, false), "taxi, vehicule ou cinematique");
        assert!(!chute_a_surveiller(&en_chute(), false, true), "mort");
        assert!(!chute_a_surveiller(&PlayerJumpState { nageait: true, ..en_chute() }, false, false), "nage");
        assert!(!chute_a_surveiller(&PlayerJumpState { dans_l_eau: true, ..en_chute() }, false, false), "dans l'eau");
        assert!(!chute_a_surveiller(&PlayerJumpState { en_vol: true, ..en_chute() }, false, false), "vol");
        assert!(!chute_a_surveiller(&PlayerJumpState { vertical_velocity: 5.0, ..en_chute() }, false, false), "montee d'un saut volontaire");
        assert!(!chute_a_surveiller(&PlayerJumpState::default(), false, false), "au sol");
        assert_eq!(images_avant_recalage(false, TROU, 600), None, "non surveille : rien");
    }

    #[test]
    fn tsk1339_filet_le_recalage_recule_a_l_oppose_du_deplacement() {
        let appui = Vec3::new(10.0, 50.0, 20.0);
        // Chute vers +x (et plus bas) : recul vers -x, a la hauteur de l'appui.
        let r = recule(appui, Vec3::new(12.0, 45.0, 20.0));
        assert!((r - Vec3::new(10.0 - RECUL, 50.0, 20.0)).length() < 1e-5, "{r:?}");
        let r = recule(appui, Vec3::new(10.0, 40.0, 17.0));
        assert!((r - Vec3::new(10.0, 50.0, 20.0 + RECUL)).length() < 1e-5, "{r:?}");
        assert_eq!(recule(appui, Vec3::new(10.0, 30.0, 20.0)), appui, "chute verticale : pas de direction, l'appui");
    }

    #[test]
    fn tsk1339_filet_hauteur_du_terrain_sous_les_pieds() {
        // Deux triangles : carre 0..4 en x et z, pente de y = x.
        let pos = [[0.0, 0.0, 0.0], [4.0, 4.0, 0.0], [4.0, 4.0, 4.0], [0.0, 0.0, 4.0]];
        let idx = [0usize, 1, 2, 0, 2, 3];
        let h = hauteur_du_maillage(&pos, idx.iter().copied(), 1.0, 3.0, 100.0).expect("dans le carre");
        assert!((h - 1.0).abs() < 1e-5, "{h}");
        assert_eq!(hauteur_du_maillage(&pos, idx.iter().copied(), 1.0, 3.0, 0.5), None, "terrain au-dessus du joueur : pas un sol");
        assert_eq!(hauteur_du_maillage(&pos, idx.iter().copied(), 5.0, 3.0, 100.0), None, "hors du maillage (trou de terrain)");
    }
}
