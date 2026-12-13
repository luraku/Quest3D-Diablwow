//! TSK-995 suite 3 : ce que le serveur local emet autour du joueur hors combat : teleportation
//! (`MSG_MOVE_TELEPORT_ACK`), montures (`SMSG_MOUNTRESULT`, `UNIT_FIELD_MOUNTDISPLAYID`,
//! `SMSG_DISMOUNT`), peche (flotteur `FISHINGNODE`, `SMSG_GAMEOBJECT_CUSTOM_ANIM`, poisson),
//! ivresse (`SMSG_CROSSED_INEBRIATION_THRESHOLD`) et point d'interet de dialogue (`SMSG_GOSSIP_POI`).

use std::time::{Duration, Instant};

use quest3d_net::packet::Packet;
use quest3d_net::world::joueur as net;
use quest3d_net::world::opcodes;

use crate::base::ObjetPose;
use crate::peuplement::{self, champs, paquet_de_valeurs, Champs, Peuplement};
use crate::quetes::Envoi;

/// Cimetiere de Comte-du-Nord : la ou l'esprit libere apparait (carte 0).
pub const CIMETIERE: (u32, f32, f32, f32) = (0, -8913.0, -131.0, 83.0);

/// `MSG_MOVE_TELEPORT_ACK` (`Player::SendTeleportAckPacket` d'AzerothCore) : GUID packe, compteur,
/// puis l'etat de mouvement (drapeaux, drapeaux 2, temps, position, orientation, temps de chute).
pub fn paquet_de_teleportation(guid: u64, compteur: u32, position: (f32, f32, f32), orientation: f32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(guid);
    p.write_u32(compteur);
    p.write_u32(0);
    p.write_u16(0);
    p.write_u32(0);
    p.write_f32(position.0);
    p.write_f32(position.1);
    p.write_f32(position.2);
    p.write_f32(orientation);
    p.write_u32(0);
    (opcodes::MSG_MOVE_TELEPORT_ACK, p.data)
}

/// TSK-1427 : changement de carte (`Player::TeleportTo` d'AzerothCore, transfert lointain) :
/// `SMSG_TRANSFER_PENDING` (carte), puis `SMSG_NEW_WORLD` (carte, x, y, z, orientation). Le client
/// charge la carte (ecran de chargement) et repond `MSG_MOVE_WORLDPORT_ACK` ; il oublie alors tout ce
/// qu'il voyait de l'ancienne carte, sauf le joueur.
pub fn paquets_de_changement_de_carte(carte: u32, position: (f32, f32, f32), orientation: f32) -> Vec<Envoi> {
    let mut attente = Packet::new(0);
    attente.write_u32(carte);
    let mut monde = Packet::new(0);
    monde.write_u32(carte);
    monde.write_f32(position.0);
    monde.write_f32(position.1);
    monde.write_f32(position.2);
    monde.write_f32(orientation);
    vec![(opcodes::SMSG_TRANSFER_PENDING, attente.data), (opcodes::SMSG_NEW_WORLD, monde.data)]
}

/// TSK-1427 : teleportation de `depuis` (carte du joueur) vers `vers` : sur la meme carte,
/// `MSG_MOVE_TELEPORT_ACK` (`compteur`) ; sinon le changement de carte.
pub fn paquets_de_teleportation_vers(guid: u64, compteur: u32, depuis: u32, vers: (u32, f32, f32, f32), orientation: f32) -> Vec<Envoi> {
    let (carte, x, y, z) = vers;
    if carte == depuis {
        vec![paquet_de_teleportation(guid, compteur, (x, y, z), orientation)]
    } else {
        paquets_de_changement_de_carte(carte, (x, y, z), orientation)
    }
}

// ---------------------------------------------------------------------------------------------
// Montures
// ---------------------------------------------------------------------------------------------

/// `MountResult` 3.3.5a.
pub const MONTURE_OK: u32 = 10;
pub const MONTURE_DEJA_MONTE: u32 = 2;
/// `UNIT_FIELD_MOUNTDISPLAYID`.
pub const UNIT_FIELD_MOUNTDISPLAYID: u32 = 69;

/// Sorts de monture connus du serveur local : (sort, modele de la monture).
const MONTURES: &[(u32, u32)] = &[(458, 2404), (470, 2402), (472, 2403), (6648, 2405)];

/// Le modele de monture d'un sort, s'il en est un.
pub fn modele_de_monture(sort: u32) -> Option<u32> {
    MONTURES.iter().find(|(s, _)| *s == sort).map(|(_, m)| *m)
}

/// `CMSG_CAST_SPELL` d'une monture : le modele est pose, le resultat annonce. `None` si le sort
/// n'est pas une monture ; `MONTURE_DEJA_MONTE` seul si le joueur l'est deja.
pub fn monter(joueur: u64, sort: u32, monture: &mut Option<u32>) -> Option<Vec<Envoi>> {
    let modele = modele_de_monture(sort)?;
    if monture.is_some() {
        let r = net::build_mount_result(MONTURE_DEJA_MONTE);
        return Some(vec![(r.opcode, r.data)]);
    }
    *monture = Some(modele);
    let mut c = Champs::nouveau();
    c.poser(UNIT_FIELD_MOUNTDISPLAYID, modele);
    let r = net::build_mount_result(MONTURE_OK);
    Some(vec![(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(joueur, &c)), (r.opcode, r.data)])
}

/// `CMSG_CANCEL_MOUNT_AURA` (ou la mort) : `SMSG_DISMOUNT` et modele a zero. Rien si a pied.
pub fn descendre(joueur: u64, monture: &mut Option<u32>) -> Vec<Envoi> {
    if monture.take().is_none() {
        return Vec::new();
    }
    let mut c = Champs::nouveau();
    c.poser(UNIT_FIELD_MOUNTDISPLAYID, 0);
    let r = net::build_dismount(joueur);
    vec![(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(joueur, &c)), (r.opcode, r.data)]
}

// ---------------------------------------------------------------------------------------------
// Peche
// ---------------------------------------------------------------------------------------------

/// Sorts de peche (rangs 1 a 3, 3.3.5a).
pub const SORTS_DE_PECHE: &[u32] = &[7620, 7731, 7732, 18248];
/// Flotteur (`gameobject_template` 35591, modele 668, genre `FISHINGNODE`).
pub const ENTREE_DU_FLOTTEUR: u32 = 35591;
const MODELE_DU_FLOTTEUR: u32 = 668;
const GENRE_FLOTTEUR: u32 = 17;
/// Poisson pris : Raw Brilliant Smallfish.
pub const POISSON: u32 = 6291;
const DELAI_DE_MORSURE_MIN: Duration = Duration::from_secs(4);
const DELAI_DE_MORSURE_MAX: Duration = Duration::from_secs(10);
const DELAI_AVANT_PERTE: Duration = Duration::from_secs(5);
const PORTEE_DU_LANCER: f32 = 10.0;
const GO_STATE_ACTIVE: u8 = 0;
const GO_STATE_READY: u8 = 1;

/// Une ligne a l'eau : le flotteur, l'instant ou le poisson mord, celui ou il repart.
#[derive(Debug, Clone)]
pub struct Peche {
    pub flotteur: ObjetPose,
    pub mord_a: Instant,
    pub a_mordu: bool,
    pub fin: Instant,
}

impl Peche {
    pub fn guid(&self) -> u64 {
        peuplement::guid_d_objet(&self.flotteur)
    }

    /// Le lancer : flotteur pose a `PORTEE_DU_LANCER` devant le joueur, a sa hauteur (le serveur
    /// local ne connait pas le niveau de l'eau). Rend la peche et ses paquets (sort lance, creation).
    pub fn lancer(joueur: u64, carte: u32, position: (f32, f32, f32), orientation: f32, sort: u32, maintenant: Instant) -> (Peche, Vec<Envoi>) {
        let flotteur = ObjetPose {
            guid_bas: (joueur & 0xFF_FFFF) as u32,
            entree: ENTREE_DU_FLOTTEUR,
            carte,
            x: position.0 + PORTEE_DU_LANCER * orientation.cos(),
            y: position.1 + PORTEE_DU_LANCER * orientation.sin(),
            z: position.2,
            orientation,
            rotation: [0.0, 0.0, 0.0, 1.0],
            etat: GO_STATE_READY,
            genre: GENRE_FLOTTEUR,
            modele: MODELE_DU_FLOTTEUR,
            taille: 1.0,
        };
        let attente = DELAI_DE_MORSURE_MIN + Duration::from_millis(rand::random_range(0..(DELAI_DE_MORSURE_MAX - DELAI_DE_MORSURE_MIN).as_millis() as u64));
        let peche = Peche { flotteur, mord_a: maintenant + attente, a_mordu: false, fin: maintenant + attente + DELAI_AVANT_PERTE };
        let mut p = Packet::new(0);
        p.write_u32(1);
        peuplement::ecrire_l_objet(&mut p, &peche.flotteur, GO_STATE_READY);
        let mut sort_lance = Packet::new(0);
        sort_lance.write_packed_guid(joueur);
        sort_lance.write_packed_guid(joueur);
        sort_lance.write_u8(0);
        sort_lance.write_u32(sort);
        sort_lance.write_u32(0x100);
        sort_lance.write_u32(0);
        sort_lance.write_u8(0);
        sort_lance.write_u8(0);
        sort_lance.write_u32(0);
        sort_lance.write_packed_guid(joueur);
        let envois = vec![(opcodes::SMSG_SPELL_GO, sort_lance.data), (opcodes::SMSG_UPDATE_OBJECT, p.data)];
        (peche, envois)
    }

    /// Un pas de temps : le poisson mord (etat actif, animation), ou repart (flotteur detruit).
    /// Rend les paquets et `true` quand la peche est finie.
    pub fn avancer(&mut self, maintenant: Instant) -> (Vec<Envoi>, bool) {
        if !self.a_mordu && maintenant >= self.mord_a {
            self.a_mordu = true;
            let mut c = Champs::nouveau();
            c.poser(champs::GAMEOBJECT_BYTES_1, GO_STATE_ACTIVE as u32 | (GENRE_FLOTTEUR & 0xFF) << 8 | 100 << 24);
            let mut anim = Packet::new(0);
            anim.write_u64(self.guid());
            anim.write_u32(0);
            return (vec![(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(self.guid(), &c)), (opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM, anim.data)], false);
        }
        if maintenant >= self.fin {
            return (vec![paquet_de_destruction(self.guid())], true);
        }
        (Vec::new(), false)
    }

    /// `CMSG_GAMEOBJ_USE` sur le flotteur : le poisson si la ligne a mordu. Le flotteur disparait.
    pub fn relever(&self) -> (Option<u32>, Vec<Envoi>) {
        (self.a_mordu.then_some(POISSON), vec![paquet_de_destruction(self.guid())])
    }
}

fn paquet_de_destruction(guid: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u8(0);
    (opcodes::SMSG_DESTROY_OBJECT, p.data)
}

// ---------------------------------------------------------------------------------------------
// Ivresse
// ---------------------------------------------------------------------------------------------

/// Seuils `DrunkenState` 3.3.5a : sobre, gris, ivre, ivre mort.
pub const SEUILS_D_IVRESSE: [u8; 3] = [10, 50, 90];
const PAR_VERRE: u8 = 25;
const DECRUE: Duration = Duration::from_secs(2);

/// Taux d'ivresse (0 a 100) et son seuil annonce.
#[derive(Debug, Clone)]
pub struct Ivresse {
    pub taux: u8,
    seuil_annonce: u32,
    prochaine_decrue: Instant,
}

impl Default for Ivresse {
    fn default() -> Self {
        Self { taux: 0, seuil_annonce: 0, prochaine_decrue: Instant::now() }
    }
}

pub fn seuil_d_ivresse(taux: u8) -> u32 {
    SEUILS_D_IVRESSE.iter().filter(|s| taux >= **s).count() as u32
}

impl Ivresse {
    /// Un verre bu : le seuil franchi est annonce avec l'objet qui l'a fait franchir.
    pub fn boire(&mut self, joueur: u64, objet: u32, maintenant: Instant) -> Vec<Envoi> {
        self.taux = self.taux.saturating_add(PAR_VERRE).min(100);
        self.prochaine_decrue = maintenant + DECRUE;
        self.annoncer(joueur, objet)
    }

    /// La decrue : un point toutes les deux secondes ; un seuil repasse est annonce (objet 0).
    pub fn avancer(&mut self, joueur: u64, maintenant: Instant) -> Vec<Envoi> {
        if self.taux == 0 || maintenant < self.prochaine_decrue {
            return Vec::new();
        }
        self.prochaine_decrue = maintenant + DECRUE;
        self.taux -= 1;
        self.annoncer(joueur, 0)
    }

    fn annoncer(&mut self, joueur: u64, objet: u32) -> Vec<Envoi> {
        let seuil = seuil_d_ivresse(self.taux);
        if seuil == self.seuil_annonce {
            return Vec::new();
        }
        self.seuil_annonce = seuil;
        let r = net::build_crossed_inebriation_threshold(joueur, seuil, objet);
        vec![(r.opcode, r.data)]
    }
}

/// Une boisson alcoolisee se reconnait a son nom (le gabarit local n'a pas l'effet d'ivresse).
pub fn est_alcoolise(classe: u32, nom: &str) -> bool {
    if classe != 0 {
        return false;
    }
    let n = nom.to_ascii_lowercase();
    ["ale", "beer", "wine", "rum", "mead", "brew", "stout", "lager", "grog", "cider", "whiskey", "malt", "biere", "vin ", "hydromel"].iter().any(|m| n.contains(m))
}

// ---------------------------------------------------------------------------------------------
// Point d'interet de dialogue
// ---------------------------------------------------------------------------------------------

/// `UNIT_NPC_FLAG_*` vises par les options de dialogue « Ou est ... ? ».
const CIBLES_DE_POI: &[(&[&str], u32)] = &[
    (&["inn", "auberge"], 0x10000),
    (&["bank", "banque"], 0x20000),
    (&["auction", "vente"], 0x200000),
    (&["stable", "ecurie"], 0x400000),
    (&["trainer", "maitre", "class"], 0x10),
    (&["flight", "gryphon", "wind rider", "vol"], 0x2000),
    (&["guild", "guilde"], 0x40000),
    (&["vendor", "merchant", "goods", "supplies", "marchand"], 0x80),
];
const ICONE_DE_POI: u32 = 6;

/// `SMSG_GOSSIP_POI` d'une option de dialogue a point d'interet (`ActionPoiID`, sans la table
/// `points_of_interest`) : le PNJ le plus proche portant le drapeau que le texte de l'option
/// designe, sinon le PNJ qui parle.
pub fn point_d_interet(peuplement: &Peuplement, carte: u32, depuis: (f32, f32), texte: &str) -> Envoi {
    let t = texte.to_ascii_lowercase();
    let drapeau = CIBLES_DE_POI.iter().find(|(mots, _)| mots.iter().any(|m| t.contains(m))).map(|(_, d)| *d);
    let cible = drapeau.and_then(|d| {
        peuplement
            .creatures
            .iter()
            .filter(|c| c.carte == carte && c.drapeaux_pnj & d != 0)
            .min_by(|a, b| distance2(depuis, (a.x, a.y)).total_cmp(&distance2(depuis, (b.x, b.y))))
            .map(|c| (c.x, c.y))
    });
    let (x, y) = cible.unwrap_or(depuis);
    let r = net::build_gossip_poi(99, x, y, ICONE_DE_POI, 0, texte);
    (r.opcode, r.data)
}

fn distance2(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

#[cfg(test)]
mod tests {
    /// TSK-1427 : meme carte : un `MSG_MOVE_TELEPORT_ACK` ; autre carte : `SMSG_TRANSFER_PENDING` (carte)
    /// puis `SMSG_NEW_WORLD` (carte, x, y, z, o), relus comme le client les lit.
    #[test]
    fn la_teleportation_change_de_carte_par_transfer_pending_et_new_world() {
        let meme = super::paquets_de_teleportation_vers(0x42, 3, 0, (0, 1.0, 2.0, 3.0), 0.5);
        assert_eq!(meme.len(), 1);
        assert_eq!(meme[0].0, quest3d_net::world::opcodes::MSG_MOVE_TELEPORT_ACK);
        let autre = super::paquets_de_teleportation_vers(0x42, 3, 0, (36, -16.4, -383.1, 61.8), 1.5);
        let ops: Vec<u16> = autre.iter().map(|e| e.0).collect();
        assert_eq!(ops, vec![quest3d_net::world::opcodes::SMSG_TRANSFER_PENDING, quest3d_net::world::opcodes::SMSG_NEW_WORLD]);
        assert_eq!(autre[0].1, 36u32.to_le_bytes().to_vec());
        let m = &autre[1].1;
        let f = |k: usize| f32::from_le_bytes(m[k..k + 4].try_into().unwrap());
        assert_eq!(m.len(), 20);
        assert_eq!(u32::from_le_bytes(m[0..4].try_into().unwrap()), 36);
        assert_eq!((f(4), f(8), f(12), f(16)), (-16.4, -383.1, 61.8, 1.5));
        // Le client (quest3d-net) lit l'attente de transfert et le nouveau monde.
        use quest3d_net::packet::Packet;
        use quest3d_net::world::area_trigger::{parse, EvenementDeclencheur};
        assert_eq!(parse(autre[0].0, Packet::with_data(autre[0].0, autre[0].1.clone())), Some(EvenementDeclencheur::TransfertEnCours { carte: 36 }));
        let lu = quest3d_net::world::dispatch::dispatch_packet(Packet::with_data(autre[1].0, autre[1].1.clone()));
        assert!(matches!(lu.as_slice(), [quest3d_net::world::WorldEvent::TeleportNewWorld { map_id: 36, .. }]), "{lu:?}");
    }

    use super::*;
    use quest3d_net::world::joueur::{parse_joueur, EvenementJoueur as J};
    use quest3d_net::world::update_object::{parse_update_object, ObjectType, ObjectUpdate};

    #[test]
    fn la_monture_se_pose_et_se_retire() {
        let mut monture = None;
        assert!(monter(7, 1, &mut monture).is_none(), "pas une monture");
        let envois = monter(7, 458, &mut monture).expect("cheval brun");
        assert_eq!(monture, Some(2404));
        assert_eq!(envois[0].0, opcodes::SMSG_UPDATE_OBJECT);
        let r = Packet::with_data(envois[1].0, envois[1].1.clone());
        assert_eq!(parse_joueur(r.opcode, r), Some(J::ResultatDeMonture(MONTURE_OK)));
        let encore = monter(7, 470, &mut monture).unwrap();
        assert_eq!(encore.len(), 1, "deja monte : le resultat seul");
        let bas = descendre(7, &mut monture);
        assert_eq!((monture, bas.len(), bas[1].0), (None, 2, opcodes::SMSG_DISMOUNT));
        assert!(descendre(7, &mut monture).is_empty());
    }

    #[test]
    fn la_ligne_mord_puis_rend_un_poisson() {
        let t0 = Instant::now();
        let (mut peche, envois) = Peche::lancer(7, 0, (0.0, 0.0, 10.0), 0.0, 7620, t0);
        assert_eq!(envois[0].0, opcodes::SMSG_SPELL_GO);
        let blocs = parse_update_object(Packet::with_data(opcodes::SMSG_UPDATE_OBJECT, envois[1].1.clone()));
        assert!(matches!(&blocs[0], ObjectUpdate::Create { object_type: ObjectType::GameObject, position: Some(p), .. } if (p.x - 10.0).abs() < 0.01));
        assert!((peche.flotteur.x - 10.0).abs() < 0.01);
        assert_eq!(peche.relever().0, None, "pas encore mordu");
        let (rien, fini) = peche.avancer(t0 + Duration::from_secs(1));
        assert!(rien.is_empty() && !fini);
        let (morsure, fini) = peche.avancer(t0 + DELAI_DE_MORSURE_MAX);
        assert!(!fini);
        assert_eq!((morsure[0].0, morsure[1].0), (opcodes::SMSG_UPDATE_OBJECT, opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM));
        assert_eq!(peche.relever().0, Some(POISSON));
        let (perdu, fini) = peche.avancer(t0 + DELAI_DE_MORSURE_MAX + DELAI_AVANT_PERTE);
        assert!(fini && perdu[0].0 == opcodes::SMSG_DESTROY_OBJECT);
    }

    #[test]
    fn l_ivresse_franchit_les_seuils_et_redescend() {
        let t0 = Instant::now();
        let mut i = Ivresse::default();
        assert!(est_alcoolise(0, "Rhapsody Malt") && est_alcoolise(0, "Thunder Ale") && !est_alcoolise(0, "Refreshing Spring Water") && !est_alcoolise(2, "Ale Sword"));
        let r = i.boire(7, 2894, t0);
        assert_eq!((i.taux, r.len()), (25, 1));
        let r = Packet::with_data(r[0].0, r[0].1.clone());
        assert_eq!(parse_joueur(r.opcode, r), Some(J::Ivresse { guid: 7, seuil: 1, objet: 2894 }));
        assert_eq!(i.boire(7, 2894, t0).len(), 1, "50 : ivre, nouveau seuil");
        assert_eq!(i.taux, 50);
        assert!(i.boire(7, 2894, t0).is_empty(), "75 : toujours ivre");
        assert_eq!(seuil_d_ivresse(50), 2);
        let mut t = t0 + DECRUE;
        let mut annonces = 0;
        for _ in 0..200 {
            annonces += i.avancer(7, t).len();
            t += DECRUE;
        }
        assert_eq!((i.taux, annonces), (0, 2), "ivre -> gris -> sobre");
    }

    #[test]
    fn le_point_d_interet_vise_le_pnj_du_drapeau() {
        let mut p = Peuplement::vide();
        let aubergiste = crate::base::CreaturePosee {
            guid_bas: 5, entree: 6, carte: 0, x: 50.0, y: 0.0, z: 0.0, orientation: 0.0, type_de_mouvement: 0, rayon_d_errance: 0.0,
            chemin: None, niveau_min: 1, niveau_max: 1, faction: 25, drapeaux_pnj: 0x10000, drapeaux_d_unite: 0, vitesse_de_marche: 1.0,
            vitesse_de_course: 1.0, modif_vie: 1.0, classe: 1, modele: 1, echelle: 1.0, menu: 0, argent_min: 2, argent_max: 2, type_de_creature: 7,
            equipement: [0; 3], butin: 0,
        };
        p.creatures.push(aubergiste);
        let (op, corps) = point_d_interet(&p, 0, (0.0, 0.0), "The inn");
        let r = Packet::with_data(op, corps);
        assert!(matches!(parse_joueur(r.opcode, r), Some(J::PointDInteret { x, y, nom, .. }) if (x - 50.0).abs() < 0.01 && y.abs() < 0.01 && nom == "The inn"));
        let (op, corps) = point_d_interet(&p, 0, (3.0, 4.0), "Rien de connu");
        let r = Packet::with_data(op, corps);
        assert!(matches!(parse_joueur(r.opcode, r), Some(J::PointDInteret { x, y, .. }) if x == 3.0 && y == 4.0), "repli : la ou parle le PNJ");
    }
}
