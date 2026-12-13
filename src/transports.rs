//! TSK-819 -- donnees des transports lues dans le client : trajets des navires et zeppelins (`TaxiPathNode.dbc`),
//! animations des ascenseurs et du tram (`TransportAnimation.dbc`). Le calcul de position est dans `quest3d_world::transports`.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use quest3d_world::transports::{AnimationPlateforme, Cinetique, NoeudDeTrajet, Trajet};

/// Disposition mesuree sur le client reel : `TaxiPathNode.dbc` 11 colonnes (id, chemin, indice, carte, x, y, z,
/// drapeau, delai, evenements), `TransportAnimation.dbc` 7 colonnes (id, objet, temps ms, x, y, z, sequence).
#[derive(Resource, Default)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct DonneesDeTransport {
    noeuds: HashMap<u32, Vec<NoeudDeTrajet>>,
    animations: HashMap<u32, AnimationPlateforme>,
    trajets: std::sync::Mutex<HashMap<(u32, u32, u32), Option<std::sync::Arc<Trajet>>>>,
}

impl DonneesDeTransport {
    pub fn load(mpq: &MpqSet) -> Self {
        let table = |fichier: &str, champs: usize| -> Option<DbcTable> {
            let t = mpq.read(&format!("DBFilesClient\\{fichier}")).and_then(|o| DbcTable::parse(&o).ok())?;
            if t.field_count as usize != champs {
                warn!("[transports] {fichier} : {} colonnes, {champs} attendues", t.field_count);
                return None;
            }
            Some(t)
        };
        let mut noeuds: HashMap<u32, Vec<(u32, NoeudDeTrajet)>> = HashMap::new();
        if let Some(t) = table("TaxiPathNode.dbc", 11) {
            for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                noeuds.entry(r.get_u32(1)).or_default().push((
                    r.get_u32(2),
                    NoeudDeTrajet {
                        carte: r.get_u32(3),
                        position: Vec3::new(r.get_f32(4), r.get_f32(5), r.get_f32(6)),
                        drapeau: r.get_u32(7),
                        delai: r.get_u32(8),
                    },
                ));
            }
        }
        let noeuds = noeuds
            .into_iter()
            .map(|(chemin, mut v)| {
                v.sort_by_key(|(indice, _)| *indice);
                (chemin, v.into_iter().map(|(_, n)| n).collect())
            })
            .collect();
        let mut brut: HashMap<u32, Vec<(u32, Vec3)>> = HashMap::new();
        if let Some(t) = table("TransportAnimation.dbc", 7) {
            for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                brut.entry(r.get_u32(1)).or_default().push((r.get_u32(2), Vec3::new(r.get_f32(3), r.get_f32(4), r.get_f32(5))));
            }
        }
        let animations: HashMap<u32, AnimationPlateforme> =
            brut.into_iter().filter_map(|(objet, v)| AnimationPlateforme::depuis_noeuds(v).map(|a| (objet, a))).collect();
        info!("[transports] {} trajets de navire, {} animations de plateforme", { let n: &HashMap<u32, Vec<NoeudDeTrajet>> = &noeuds; n.len() }, animations.len());
        Self { noeuds, animations, trajets: Default::default() }
    }

    /// Animation d'un ascenseur ou du tram, par entree d'objet.
    pub fn animation(&self, objet: u32) -> Option<&AnimationPlateforme> {
        self.animations.get(&objet)
    }

    /// Trajet d'un navire ou d'un zeppelin : `chemin` = `Data0`, vitesse = `Data1`, acceleration = `Data2` du gabarit.
    pub fn trajet(&self, chemin: u32, vitesse: u32, acceleration: u32) -> Option<std::sync::Arc<Trajet>> {
        let mut cache = self.trajets.lock().ok()?;
        cache
            .entry((chemin, vitesse, acceleration))
            .or_insert_with(|| {
                let n = self.noeuds.get(&chemin)?;
                Trajet::generer(n, Cinetique { vitesse: vitesse as f32, acceleration: acceleration as f32 }).map(std::sync::Arc::new)
            })
            .clone()
    }

    #[cfg(test)]
    pub fn nombre_de_trajets(&self) -> usize {
        self.noeuds.len()
    }
}

/// Progression d'un transport vue a la creation de son objet, avec sa position de depart (les ascenseurs et le tram
/// se deplacent par rapport a elle). Portee par l'entite de l'objet de jeu.
#[derive(Component)]
pub struct ProgressionTransport {
    pub ms: u32,
    pub recu: quest3d_plateforme::time::Instant,
    pub depart: Vec3,
    pub orientation: f32,
}

/// Pose monde (x, y, z, orientation serveur) courante de chaque transport suivi, tenue a jour par
/// `deplacer_transports_system` : sert a composer la position monde d'un passager d'apres son ancrage.
#[derive(Resource, Default)]
pub struct PosesDeTransport(pub HashMap<u64, (Vec3, f32)>);

impl PosesDeTransport {
    /// Position monde d'un passager ancre (pose locale serveur), si son transport est suivi.
    pub fn position_monde(&self, a: &quest3d_net::world::update_object::Ancrage) -> Option<Vec3> {
        let &pose = self.0.get(&a.guid)?;
        Some(quest3d_world::transports::pose_monde(pose, (Vec3::new(a.x, a.y, a.z), a.orientation)).0)
    }
}

/// Deplace chaque image les transports dont la progression est connue (TSK-819). Navires et zeppelins
/// (`go_type` 15) suivent leur trajet ; ascenseurs et tram (`go_type` 11) leur animation de plateforme.
pub fn deplacer_transports_system(
    mut transports: Query<(&crate::net_entities::RemoteEntity, &ProgressionTransport, &mut Transform, Has<quest3d_multi::cartes::DeLaCarte2>)>,
    names: Option<Res<crate::net_entities::NameCache>>,
    gabarits: Option<Res<crate::noeuds_recolte::GabaritsObjets>>,
    donnees: Option<Res<DonneesDeTransport>>,
    origin: Option<Res<crate::tiles::WorldOrigin>>,
    mut poses: ResMut<PosesDeTransport>,
    carte_2: Option<Res<crate::carte_2::CarteDuJoueur2>>,
) {
    // TSK-991 etape 4 ter : un transport de la carte du joueur 2 se place avec l'origine de sa carte.
    let origine_2 = carte_2.as_deref().and_then(crate::carte_2::CarteDuJoueur2::origine);
    // Ces ressources n'existent qu'une fois en jeu.
    let (Some(donnees), Some(names), Some(gabarits), Some(origin)) = (donnees, names, gabarits, origin) else { return };
    for (remote, prog, mut tf, de_la_carte_2) in &mut transports {
        let Some(&entry) = names.gameobject_guid_to_entry.get(&remote.guid) else { continue };
        let Some(info) = gabarits.par_entree.get(&entry) else { continue };
        let ms = u64::from(prog.ms) + prog.recu.elapsed().as_millis() as u64;
        let (position, orientation) = match info.go_type {
            15 => {
                let Some(t) = donnees.trajet(info.data[0], info.data[1], info.data[2]) else { continue };
                let e = t.etat(ms);
                (e.position, e.orientation)
            }
            11 => {
                let Some(a) = donnees.animation(entry) else { continue };
                let d = prog.depart;
                (a.position(d, prog.orientation, (ms % u64::from(a.duree_ms().max(1))) as u32), prog.orientation)
            }
            _ => continue,
        };
        poses.0.insert(remote.guid, (position, orientation));
        let (ox, oy) = match origine_2.filter(|_| de_la_carte_2) {
            Some(o) => o,
            None => (origin.x, origin.y),
        };
        tf.translation = crate::coords::to_scene(position.x, position.y, position.z, ox, oy);
        tf.rotation = Quat::from_rotation_y(orientation + crate::camera_follow::M2_YAW_OFF);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// TSK-819 : arrimage du joueur local (comme le client 3.3.5 : debout sur un transport, sa position devient relative
// au transport, il est porte par lui, et ses MSG_MOVE_* portent MOVEMENTFLAG_ONTRANSPORT + GUID + pose locale).
// AzerothCore (`HandleMovementOpcodes`) ajoute le passager au premier paquet qui porte le drapeau, le retire au premier
// qui ne le porte plus.
// ---------------------------------------------------------------------------------------------------------------

/// Portee du sondage du pont sous les pieds (yards) : au-dela, le joueur n'est pas « debout » sur ce qu'il voit.
pub const PORTEE_DU_PONT: f32 = 1.5;
/// Hauteur (yards) sous le pont au-dela de laquelle un passager en l'air est tombe du transport (a la mer, du quai).
pub const CHUTE_HORS_DU_TRANSPORT: f32 = 3.0;
/// Decalage local maximal accepte par AzerothCore (`HandleMovementOpcodes` rejette au-dela de 250 yd sur chaque axe
/// pour un transport ; on reste bien en dessous pour ne pas se faire renvoyer a l'origine).
pub const DECALAGE_LOCAL_MAX: f32 = 200.0;

/// Etat d'arrimage du joueur local, ecrit par `arrimer_le_joueur_system`, lu par `send_movement_system`.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct ArrimageDuJoueur {
    /// GUID du transport porteur.
    pub transport: Option<u64>,
    /// Pose monde (serveur) du transport a l'image precedente : sert a porter le joueur d'une image a l'autre.
    pub pose_precedente: Option<quest3d_world::transports::Pose>,
    /// Bloc transport a envoyer avec le prochain mouvement (pose locale du joueur), `None` hors transport.
    pub envoi: Option<quest3d_net::world::movement::TransportMove>,
    /// Incremente a chaque montee ou descente : `send_movement_system` envoie alors un battement immediat.
    pub changements: u32,
    /// Hauteur locale des pieds la derniere fois que le joueur se tenait sur le pont (repere du transport).
    pub pont_local: Option<f32>,
}

/// Ce que le sondage vertical voit sous les pieds : hauteur du sol et transport auquel il appartient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolSousLesPieds {
    /// Distance des pieds au sol (positive : sol en dessous).
    pub ecart: f32,
    pub transport: Option<u64>,
}

/// Regle de montee et de descente. `sol` : le sol le plus haut sous les pieds dans `PORTEE_DU_PONT`, `None` si
/// rien (saut, chute) ; `sous_le_pont` : de combien les pieds sont passes sous le pont (repere du transport),
/// negatif pendant un saut.
pub fn decider_l_arrimage(actuel: Option<u64>, sol: Option<SolSousLesPieds>, sous_le_pont: Option<f32>) -> Option<u64> {
    match sol {
        // Debout sur un transport : on y monte (ou on change de transport).
        Some(SolSousLesPieds { transport: Some(t), .. }) => Some(t),
        // Debout sur autre chose (quai, terrain) : on descend.
        Some(SolSousLesPieds { transport: None, .. }) => None,
        // En l'air : on reste passager tant qu'on ne s'est pas trop eloigne du pont (un saut a bord ne debarque pas).
        None => actuel.filter(|_| sous_le_pont.is_some_and(|d| d < CHUTE_HORS_DU_TRANSPORT)),
    }
}

/// Pose monde du passager apres le deplacement du transport de `avant` a `apres` : sa pose locale ne change pas.
pub fn porter(avant: quest3d_world::transports::Pose, apres: quest3d_world::transports::Pose, passager: quest3d_world::transports::Pose) -> quest3d_world::transports::Pose {
    let local = quest3d_world::transports::pose_locale(avant, passager);
    quest3d_world::transports::pose_monde(apres, local)
}

/// Bloc transport d'un paquet de mouvement : pose locale du joueur dans le repere du transport. `None` si le
/// decalage est absurde (pose du transport fausse) : mieux vaut ne pas annoncer de transport que d'etre renvoye.
pub fn bloc_de_transport(guid: u64, transport: quest3d_world::transports::Pose, joueur: quest3d_world::transports::Pose) -> Option<quest3d_net::world::movement::TransportMove> {
    let (p, o) = quest3d_world::transports::pose_locale(transport, joueur);
    if p.x.abs() > DECALAGE_LOCAL_MAX || p.y.abs() > DECALAGE_LOCAL_MAX || p.z.abs() > DECALAGE_LOCAL_MAX || !p.is_finite() {
        return None;
    }
    // `time_ms` : temps du mouvement (WoWee `transportTime = time`), pose par le thread ecrivain.
    Some(quest3d_net::world::movement::TransportMove { guid, x: p.x, y: p.y, z: p.z, orientation: o, time_ms: 0 })
}

/// Transport (GUID) dont `entite` est une partie (collider d'un groupe WMO ou racine M2) : on remonte les parents.
fn transport_de_l_entite(
    entite: Entity,
    parents: &Query<&ChildOf>,
    transports: &Query<&crate::net_entities::RemoteEntity, With<ProgressionTransport>>,
) -> Option<u64> {
    let mut e = entite;
    for _ in 0..8 {
        if let Ok(r) = transports.get(e) {
            return Some(r.guid);
        }
        e = parents.get(e).ok()?.parent();
    }
    None
}

/// Avant la camera : le passager est porte par le deplacement de son transport depuis l'image precedente
/// (position et lacet), avant que ses propres entrees ne le deplacent.
pub fn porter_le_joueur_system(
    mut arrimage: ResMut<ArrimageDuJoueur>,
    poses: Res<PosesDeTransport>,
    origin: Option<Res<crate::tiles::WorldOrigin>>,
    mut avatar: Query<&mut Transform, With<crate::camera_follow::Avatar>>,
) {
    let (Some(guid), Some(origin)) = (arrimage.transport, origin) else { return };
    let Some(&apres) = poses.0.get(&guid) else { return };
    let Ok(mut tf) = avatar.single_mut() else { return };
    if let Some(avant) = arrimage.pose_precedente.filter(|a| *a != apres) {
        let (wx, wy) = crate::coords::to_world(tf.translation.x, tf.translation.z, origin.x, origin.y);
        let ((nx, ny, nz), dyaw) = {
            let (p, _) = porter(avant, apres, (Vec3::new(wx, wy, tf.translation.y), 0.0));
            ((p.x, p.y, p.z), apres.1 - avant.1)
        };
        let scene = crate::coords::to_scene(nx, ny, nz, origin.x, origin.y);
        tf.translation = Vec3::new(scene.x, nz, scene.z);
        tf.rotate_y(dyaw);
    }
    arrimage.pose_precedente = Some(apres);
}

/// Apres la camera (le joueur a bouge et s'est pose) : montee ou descente selon ce qu'il a sous les pieds, puis
/// bloc transport a envoyer. Un transport disparu (hors de portee, changement de carte) fait descendre.
#[allow(clippy::too_many_arguments)]
pub fn arrimer_le_joueur_system(
    mut arrimage: ResMut<ArrimageDuJoueur>,
    poses: Res<PosesDeTransport>,
    spatial_query: avian3d::prelude::SpatialQuery,
    origin: Option<Res<crate::tiles::WorldOrigin>>,
    tracked: Option<Res<crate::net_entities::TrackedEntities>>,
    avatar: Query<&Transform, With<crate::camera_follow::Avatar>>,
    parents: Query<&ChildOf>,
    transports: Query<&crate::net_entities::RemoteEntity, With<ProgressionTransport>>,
) {
    let (Some(origin), Ok(tf)) = (origin, avatar.single()) else { return };
    let pieds = tf.translation.y;
    // Le pont le plus haut sous les pieds (meme sondage que le sol de `follow_camera_system`).
    let depart = tf.translation + Vec3::Y * 0.9;
    let filtre = avian3d::prelude::SpatialQueryFilter::default();
    let sol = spatial_query
        .ray_hits(depart, Dir3::NEG_Y, 0.9 + PORTEE_DU_PONT, 8, true, &filtre)
        .into_iter()
        .filter(|h| h.normal.y >= 0.342)
        .map(|h| SolSousLesPieds { ecart: pieds - (depart.y - h.distance), transport: transport_de_l_entite(h.entity, &parents, &transports) })
        .filter(|s| s.ecart > -0.7)
        .min_by(|a, b| a.ecart.total_cmp(&b.ecart));
    let suivi = |g: u64| tracked.as_ref().is_some_and(|t| t.0.contains_key(&g)) && poses.0.contains_key(&g);
    let (wx, wy) = crate::coords::to_world(tf.translation.x, tf.translation.z, origin.x, origin.y);
    let orientation = crate::net_movement::orientation_serveur(tf.rotation, crate::camera_follow::M2_YAW_OFF);
    let joueur = (Vec3::new(wx, wy, pieds), orientation);
    let local_z = |g: u64| poses.0.get(&g).map(|&t| quest3d_world::transports::pose_locale(t, joueur).0.z);
    let actuel = arrimage.transport.filter(|&g| suivi(g));
    let sous_le_pont = actuel.and_then(|g| Some(arrimage.pont_local? - local_z(g)?));
    let nouveau = decider_l_arrimage(actuel, sol, sous_le_pont).filter(|&g| suivi(g));
    if nouveau != arrimage.transport {
        match (arrimage.transport, nouveau) {
            (_, Some(g)) => info!("TSK-819: le joueur monte sur le transport 0x{g:X}"),
            (Some(g), None) => info!("TSK-819: le joueur descend du transport 0x{g:X}"),
            _ => {}
        }
        arrimage.transport = nouveau;
        arrimage.pose_precedente = nouveau.and_then(|g| poses.0.get(&g).copied());
        arrimage.changements = arrimage.changements.wrapping_add(1);
        arrimage.pont_local = None;
    }
    // Debout sur le pont : sa hauteur locale sert a reconnaitre une chute par-dessus bord.
    if let (Some(g), Some(SolSousLesPieds { transport: Some(t), .. })) = (arrimage.transport, sol) {
        if g == t {
            arrimage.pont_local = local_z(g);
        }
    }
    arrimage.envoi = arrimage.transport.and_then(|g| bloc_de_transport(g, *poses.0.get(&g)?, joueur));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> Option<MpqSet> {
        let data = quest3d_mpq::chemin_du_client_de_test();
        if !std::path::Path::new(data).existe() {
            return None;
        }
        let enus = format!("{data}/enUS");
        MpqSet::open(data, &[enus.as_str()]).ok()
    }

    /// Les 20 transports du serveur (`Data0` chemin, `Data1` vitesse, `Data2` acceleration, releves dans `gameobject_template`).
    const TRANSPORTS: &[(&str, u32, u32, u32)] = &[
        ("Maiden's Fancy", 241, 30, 1),
        ("Thundercaller", 302, 30, 1),
        ("Iron Eagle", 285, 30, 1),
        ("Lady Mehley", 292, 30, 1),
        ("Moonspray", 293, 30, 1),
        ("Bravery", 967, 30, 1),
    ];

    /// Tranche (TSK-819, 2026-10-10) : la vitesse n'est pas constante dans un segment. Mesure sur le « Moonspray » :
    /// de 21 a 55 m/s sur un segment droit, puis retour a 21 m/s a la jonction. Cause : la fraction du segment est
    /// convertie en position par la spline de Catmull-Rom, dont le parametre n'est pas proportionnel a la distance quand
    /// les points de controle sont inegalement espaces ; AzerothCore fait de meme (`evaluate_percent`). Le seuil de 110 %
    /// de la vitesse du modele etait donc trop strict : on borne a 2,2 fois (pic mesure 59 m/s pour 30) et on exige que
    /// la vitesse moyenne reste sous la vitesse du modele (le navire ne « triche » pas sur le tour).
    /// TSK-1186 : sonde des arrets du Moonspray (chemin 293) : positions ou il est immobile (a quai).
    /// `cargo test --bin quest3d tsk1186_arrets -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tsk1186_arrets_du_moonspray() {
        let Some(mpq) = client() else { return };
        let d = DonneesDeTransport::load(&mpq);
        let (_, chemin, vitesse, acceleration) = TRANSPORTS.iter().find(|t| t.1 == 293).copied().expect("Moonspray");
        let t = d.trajet(chemin, vitesse, acceleration).unwrap();
        let mut avant = false;
        for k in 0..(u64::from(t.duree_ms()) / 1000) {
            let e = t.etat(k * 1000);
            if e.immobile != avant {
                println!("[sonde] t={k} s immobile={} carte={} pos={:?}", e.immobile, e.carte, e.position);
                avant = e.immobile;
            }
        }
        println!("[sonde] tour {} s", t.duree_ms() / 1000);
    }

    #[test]
    fn les_trajets_des_navires_du_serveur_se_construisent_avec_les_donnees_du_client() {
        let Some(mpq) = client() else { return };
        let d = DonneesDeTransport::load(&mpq);
        assert!(d.nombre_de_trajets() > 100, "TaxiPathNode lu : {}", d.nombre_de_trajets());
        for (nom, chemin, vitesse, acceleration) in TRANSPORTS {
            let t = d.trajet(*chemin, *vitesse, *acceleration).unwrap_or_else(|| panic!("{nom} : trajet {chemin} introuvable"));
            let tour = t.duree_ms();
            // Un tour dure de quelques minutes a une demi-heure : une aberration signale un portage faux.
            assert!((120_000..=3_600_000).contains(&tour), "{nom} : tour de {} s", tour / 1000);
            // Continuite : aucune position ne saute plus loin que la vitesse du modele ne l'autorise (ou changement de carte).
            let pas = 1000u64;
            let mut avant = t.etat(0);
            let mut en_mouvement = 0;
            let mut somme = 0.0f32;
            for k in 1..(u64::from(tour) / pas) {
                let e = t.etat(k * pas);
                if e.carte == avant.carte && !avant.immobile && !e.immobile {
                    let v = (e.position - avant.position).length();
                    assert!(v <= *vitesse as f32 * 2.2, "{nom} : saut de {v:.1} m en 1 s a t={} s", k);
                    somme += v;
                    en_mouvement += 1;
                }
                avant = e;
            }
            assert!(en_mouvement > 30, "{nom} : le navire doit se deplacer ({en_mouvement})");
            let moyenne = somme / en_mouvement as f32;
            assert!(moyenne > 5.0 && moyenne <= *vitesse as f32, "{nom} : vitesse moyenne {moyenne:.1} m/s pour {vitesse}");
        }
    }

    #[test]
    fn le_zeppelin_d_orgrimmar_a_undercity_s_arrete_une_minute_a_chaque_quai_sur_deux_cartes() {
        let Some(mpq) = client() else { return };
        let d = DonneesDeTransport::load(&mpq);
        let t = d.trajet(302, 30, 1).expect("chemin 302");
        assert_eq!(t.cartes(), vec![0, 1], "Tirisfal (0) et Kalimdor (1)");
        // Releve : quai d'Orgrimmar (1318, -4658) et quai d'Undercity (2062, 293), arret de 60 s.
        let mut a_quai = Vec::new();
        for k in 0..(u64::from(t.duree_ms()) / 1000) {
            let e = t.etat(k * 1000);
            if e.immobile {
                a_quai.push((k, e.carte, e.position));
            }
        }
        assert!(a_quai.iter().any(|(_, c, p)| *c == 1 && (p.x - 1318.1).abs() < 1.0 && (p.y + 4658.0).abs() < 1.0), "quai d'Orgrimmar");
        assert!(a_quai.iter().any(|(_, c, p)| *c == 0 && (p.x - 2062.4).abs() < 1.0 && (p.y - 293.0).abs() < 1.0), "quai d'Undercity");
        let secondes_a_orgrimmar = a_quai.iter().filter(|(_, c, p)| *c == 1 && (p.x - 1318.1).abs() < 1.0).count();
        assert!((58..=62).contains(&secondes_a_orgrimmar), "arret de {secondes_a_orgrimmar} s au quai d'Orgrimmar");
    }

    #[test]
    fn un_passager_ancre_est_compose_avec_la_pose_du_transport() {
        use quest3d_net::world::update_object::Ancrage;
        let mut poses = PosesDeTransport::default();
        poses.0.insert(7, (Vec3::new(100.0, 200.0, 10.0), std::f32::consts::FRAC_PI_2));
        // 3 m devant le navire (x local) : un navire cap au nord (pi/2) place le passager 3 m plus au nord.
        let p = poses.position_monde(&Ancrage { guid: 7, x: 3.0, y: 0.0, z: 2.0, orientation: 0.0 }).unwrap();
        assert!((p - Vec3::new(100.0, 203.0, 12.0)).length() < 1e-4, "{p:?}");
        assert!(poses.position_monde(&Ancrage { guid: 8, x: 0.0, y: 0.0, z: 0.0, orientation: 0.0 }).is_none());
    }

    /// TSK-819 : montee sur un pont, saut a bord sans debarquer, descente sur le quai, chute a la mer.
    #[test]
    fn tsk819_regle_de_montee_et_de_descente() {
        let pont = Some(SolSousLesPieds { ecart: 0.0, transport: Some(7) });
        let quai = Some(SolSousLesPieds { ecart: 0.0, transport: None });
        assert_eq!(decider_l_arrimage(None, pont, None), Some(7), "debout sur le pont : a bord");
        assert_eq!(decider_l_arrimage(Some(7), None, Some(-1.5)), Some(7), "saut a bord : reste passager");
        assert_eq!(decider_l_arrimage(Some(7), None, Some(1.0)), Some(7), "petite marche descendue en l'air : reste");
        assert_eq!(decider_l_arrimage(Some(7), quai, Some(0.0)), None, "pose sur le quai : descend");
        assert_eq!(decider_l_arrimage(Some(7), None, Some(6.0)), None, "tombe par-dessus bord : descend");
        assert_eq!(decider_l_arrimage(Some(7), None, None), None, "hauteur du pont inconnue en l'air : descend");
        assert_eq!(decider_l_arrimage(None, None, None), None);
        assert_eq!(decider_l_arrimage(Some(7), Some(SolSousLesPieds { ecart: 0.1, transport: Some(9) }), None), Some(9), "passe d'un transport a l'autre");
    }

    /// TSK-819 : un passager immobile suit le transport qui avance et tourne ; sa pose locale ne change pas.
    #[test]
    fn tsk819_le_passager_est_porte_par_le_transport() {
        use std::f32::consts::FRAC_PI_2;
        let avant = (Vec3::new(100.0, 200.0, 10.0), 0.0);
        let apres = (Vec3::new(110.0, 200.0, 12.0), FRAC_PI_2);
        let passager = (Vec3::new(105.0, 200.0, 11.0), 0.3);
        let (p, o) = porter(avant, apres, passager);
        // Decalage local (5, 0, 1) tourne d'un quart de tour : (0, 5, 1) autour du transport.
        assert!((p - Vec3::new(110.0, 205.0, 13.0)).length() < 1e-3, "{p:?}");
        assert!((o - (0.3 + FRAC_PI_2)).abs() < 1e-4);
        let local_avant = quest3d_world::transports::pose_locale(avant, passager);
        let local_apres = quest3d_world::transports::pose_locale(apres, (p, o));
        assert!((local_avant.0 - local_apres.0).length() < 1e-3);
    }

    /// TSK-819 : le bloc envoye est la pose locale (relue par le serveur), et un decalage absurde n'est pas annonce.
    #[test]
    fn tsk819_bloc_de_transport_du_joueur() {
        let navire = (Vec3::new(-3000.0, 1000.0, 5.0), std::f32::consts::PI);
        let b = bloc_de_transport(0xF120_0000_0000_0042, navire, (Vec3::new(-3004.0, 1002.0, 8.0), 0.5)).expect("bloc");
        assert_eq!(b.guid, 0xF120_0000_0000_0042);
        assert!((b.x - 4.0).abs() < 1e-3 && (b.y + 2.0).abs() < 1e-3 && (b.z - 3.0).abs() < 1e-3, "{b:?}");
        // Recompose : la pose monde du serveur (`CalculatePassengerPosition`) retombe sur le joueur.
        let (monde, _) = quest3d_world::transports::pose_monde(navire, (Vec3::new(b.x, b.y, b.z), b.orientation));
        assert!((monde - Vec3::new(-3004.0, 1002.0, 8.0)).length() < 1e-2);
        assert!(bloc_de_transport(1, navire, (Vec3::new(0.0, 0.0, 0.0), 0.0)).is_none(), "transport a 3 km : pas de bloc");
    }

    /// TSK-819 : le paquet de mouvement ecrit avec ce bloc porte MOVEMENTFLAG_ONTRANSPORT (0x200) et le GUID packe.
    #[test]
    fn tsk819_le_paquet_de_mouvement_porte_le_transport() {
        use quest3d_net::world::movement::{build_movement_packet, MovementInfo};
        let b = bloc_de_transport(0x42, (Vec3::ZERO, 0.0), (Vec3::new(1.0, 2.0, 3.0), 0.0));
        let info = MovementInfo { x: 1.0, y: 2.0, z: 3.0, transport: b, ..Default::default() };
        let p = build_movement_packet(quest3d_net::world::opcodes::MSG_MOVE_HEARTBEAT, 1, info);
        let corps = &p.data;
        // GUID packe du joueur (masque 0x01 + octet 0x01), puis flags u32.
        let flags = u32::from_le_bytes([corps[2], corps[3], corps[4], corps[5]]);
        assert_eq!(flags & 0x200, 0x200, "MOVEMENTFLAG_ONTRANSPORT");
        // Apres flags(4) flags2(2) time(4) xyz o(16) : GUID packe du transport.
        assert_eq!(&corps[2 + 4 + 2 + 4 + 16..2 + 4 + 2 + 4 + 16 + 2], &[0x01, 0x42]);
    }

    #[test]
    fn les_ascenseurs_et_le_tram_ont_leur_animation() {
        let Some(mpq) = client() else { return };
        let d = DonneesDeTransport::load(&mpq);
        // 2074 : 5 points sur 3333 ms ; 4170 : un ascenseur des Mesas de 30 s.
        assert_eq!(d.animation(2074).map(|a| a.duree_ms()), Some(3333));
        assert_eq!(d.animation(4170).map(|a| a.duree_ms()), Some(30033));
        // Le tram de Deeprun (176080) existe et se deplace.
        let tram = d.animation(176080).expect("tram");
        assert!(tram.duree_ms() > 10_000 && tram.decalage(tram.duree_ms() / 2).length() > 10.0);
        assert!(d.animation(1).is_none());
    }
}
