//! TSK-984 etape 2 : le peuplement d'une carte (creatures et objets de la base) charge une fois au
//! demarrage, les blocs de creation que le client relit, et la simulation des deplacements d'une
//! session (errance dans un rayon, chemins de `waypoint_data`) diffuses par `SMSG_MONSTER_MOVE`.
//! Chaque session simule ses propres creatures : sans visibilite entre joueurs a cette etape, c'est
//! suffisant et evite tout verrou partage.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;
use rand::RngExt;

use crate::base::{Base, CreaturePosee, ObjetPose, PointDeChemin};

pub const HIGHGUID_UNIT: u64 = 0xF130;
pub const HIGHGUID_GAMEOBJECT: u64 = 0xF110;
/// Distance de vue des creatures et objets (yards), proche de la valeur par defaut d'AzerothCore.
pub const DISTANCE_DE_VUE: f32 = 100.0;

pub fn guid_de_creature(c: &CreaturePosee) -> u64 {
    HIGHGUID_UNIT << 48 | (c.entree as u64) << 24 | c.guid_bas as u64
}

pub fn guid_d_objet(o: &ObjetPose) -> u64 {
    HIGHGUID_GAMEOBJECT << 48 | (o.entree as u64) << 24 | o.guid_bas as u64
}

pub struct Peuplement {
    pub creatures: Vec<CreaturePosee>,
    pub objets: Vec<ObjetPose>,
    pub chemins: HashMap<u32, Vec<PointDeChemin>>,
    /// Guid -> indice dans `creatures`.
    pub index: HashMap<u64, usize>,
    /// TSK-984 suite 3 : tables de butin et gabarits d'objets des creatures de la carte.
    pub butins: crate::objets::Butins,
    /// TSK-1063 : sorts du client (vide sans client).
    pub sorts: std::sync::Arc<crate::sorts::CatalogueDesSorts>,
    /// Hauteur du sol lue dans le client (aucune sans client).
    pub sol: Option<std::sync::Arc<crate::sol::Sol>>,
    /// TSK-1082 : `BankBagSlotPrices.dbc` (vide sans client : aucun emplacement a vendre).
    pub prix_de_banque: Vec<u32>,
}

impl Peuplement {
    pub fn charger(base: &Base, carte: u32) -> Self {
        Self::charger_avec_les_evenements(base, carte, &[])
    }

    /// TSK-1064 : sans les apparitions des evenements (fetes, invasions, Foire de Sombrelune), sauf
    /// celles des evenements `actifs` : un vrai serveur ne les montre que pendant leur evenement.
    pub fn charger_avec_les_evenements(base: &Base, carte: u32, actifs: &[u32]) -> Self {
        let exclues = base.apparitions_d_evenement("game_event_creature", actifs);
        let creatures: Vec<_> = base.creatures_de_la_carte(carte).into_iter().filter(|c| !exclues.contains(&c.guid_bas)).collect();
        let exclus = base.apparitions_d_evenement("game_event_gameobject", actifs);
        let objets: Vec<_> = base.objets_de_la_carte(carte).into_iter().filter(|o| !exclus.contains(&o.guid_bas)).collect();
        let mut chemins = HashMap::new();
        for id in creatures.iter().filter_map(|c| c.chemin) {
            chemins.entry(id).or_insert_with(|| base.chemin(id));
        }
        let index = creatures.iter().enumerate().map(|(i, c)| (guid_de_creature(c), i)).collect();
        let butins = crate::objets::Butins::charger(base, creatures.iter().map(|c| c.butin));
        Self { creatures, objets, chemins, index, butins, sorts: Default::default(), sol: None, prix_de_banque: Vec::new() }
    }

    pub fn vide() -> Self {
        Self { creatures: Vec::new(), objets: Vec::new(), chemins: HashMap::new(), index: HashMap::new(), butins: Default::default(), sorts: Default::default(), sol: None, prix_de_banque: Vec::new() }
    }

    pub fn creature(&self, guid: u64) -> Option<&CreaturePosee> {
        self.index.get(&guid).map(|i| &self.creatures[*i])
    }
}

const UPDATEFLAG_LIVING: u16 = 0x0020;
const UPDATEFLAG_STATIONARY_POSITION: u16 = 0x0040;
const UPDATETYPE_CREATE_OBJECT: u8 = 0x02;
const UPDATETYPE_OUT_OF_RANGE: u8 = 0x04;
const TYPEID_UNIT: u8 = 3;
const TYPEID_GAMEOBJECT: u8 = 5;
const TYPEMASK_UNIT: u32 = 0x01 | 0x08;
const TYPEMASK_GAMEOBJECT: u32 = 0x01 | 0x20;

/// Index des champs de mise a jour 3.3.5a utilises par le serveur.
pub mod champs {
    pub const OBJECT_FIELD_GUID: u32 = 0;
    pub const OBJECT_FIELD_TYPE: u32 = 2;
    pub const OBJECT_FIELD_ENTRY: u32 = 3;
    pub const OBJECT_FIELD_SCALE_X: u32 = 4;
    pub const UNIT_FIELD_BYTES_0: u32 = 23;
    pub const UNIT_FIELD_HEALTH: u32 = 24;
    pub const UNIT_FIELD_POWER1: u32 = 25;
    pub const UNIT_FIELD_MAXHEALTH: u32 = 32;
    pub const UNIT_FIELD_MAXPOWER1: u32 = 33;
    pub const UNIT_FIELD_LEVEL: u32 = 54;
    pub const UNIT_FIELD_FACTIONTEMPLATE: u32 = 55;
    pub const UNIT_FIELD_FLAGS: u32 = 59;
    pub const UNIT_VIRTUAL_ITEM_SLOT_ID: u32 = 56;
    pub const UNIT_FIELD_BASEATTACKTIME: u32 = 62;
    pub const UNIT_FIELD_MINDAMAGE: u32 = 70;
    pub const UNIT_FIELD_MAXDAMAGE: u32 = 71;
    pub const UNIT_FIELD_STAT0: u32 = 84;
    pub const UNIT_FIELD_RESISTANCES: u32 = 99;
    pub const UNIT_FIELD_BASE_MANA: u32 = 120;
    pub const UNIT_FIELD_BASE_HEALTH: u32 = 121;
    pub const UNIT_FIELD_ATTACK_POWER: u32 = 123;
    pub const ITEM_FIELD_OWNER: u32 = 6;
    pub const ITEM_FIELD_CONTAINED: u32 = 8;
    pub const ITEM_FIELD_STACK_COUNT: u32 = 14;
    pub const ITEM_FIELD_DURABILITY: u32 = 60;
    pub const ITEM_FIELD_MAXDURABILITY: u32 = 61;
    pub const PLAYER_VISIBLE_ITEM_1_ENTRYID: u32 = 283;
    pub const PLAYER_FIELD_PACK_SLOT_1: u32 = 370;
    pub const UNIT_FIELD_BOUNDINGRADIUS: u32 = 65;
    pub const UNIT_FIELD_BYTES_1: u32 = 74;
    pub const UNIT_FIELD_COMBATREACH: u32 = 66;
    pub const UNIT_FIELD_DISPLAYID: u32 = 67;
    pub const UNIT_FIELD_NATIVEDISPLAYID: u32 = 68;
    pub const UNIT_DYNAMIC_FLAGS: u32 = 79;
    pub const UNIT_NPC_FLAGS: u32 = 82;
    pub const GAMEOBJECT_DISPLAYID: u32 = 8;
    pub const GAMEOBJECT_FLAGS: u32 = 9;
    pub const GAMEOBJECT_PARENTROTATION: u32 = 10;
    pub const GAMEOBJECT_BYTES_1: u32 = 17;
    /// TSK-995 suite 3 : `PLAYER_FLAGS` (0x10 = fantome).
    pub const PLAYER_FLAGS: u32 = 150;
    pub const PLAYER_GUILDID: u32 = 151;
    pub const PLAYER_GUILDRANK: u32 = 152;
    pub const PLAYER_BYTES: u32 = 153;
    pub const PLAYER_BYTES_2: u32 = 154;
    pub const PLAYER_BYTES_3: u32 = 155;
    pub const PLAYER_QUEST_LOG_START: u32 = 158;
    pub const PLAYER_XP: u32 = 634;
    pub const PLAYER_NEXT_LEVEL_XP: u32 = 635;
    pub const PLAYER_FIELD_COINAGE: u32 = 1170;
    /// TSK-999 : entree des munitions choisies.
    pub const PLAYER_AMMO_ID: u32 = 1198;
    /// TSK-994 suite 3 : anneau de rachat : 12 GUID (0x1D8), puis, apres le trousseau, les jetons,
    /// les bonus et `PLAYER_PVP_MEDALS`, 12 prix (0x4B1) et 12 horodatages (0x4BD). Les valeurs
    /// 496 et 508 posees d'abord etaient celles du trousseau (`KEYRING_SLOT_1`).
    pub const PLAYER_FIELD_VENDORBUYBACK_SLOT_1: u32 = 472;
    pub const PLAYER_FIELD_BUYBACK_PRICE_1: u32 = 1201;
    pub const PLAYER_FIELD_BUYBACK_TIMESTAMP_1: u32 = 1213;
}
use champs::*;

/// Champs de mise a jour : index -> valeur, serialises en masque puis valeurs.
pub struct Champs {
    valeurs: Vec<(u32, u32)>,
}

impl Champs {
    pub fn nouveau() -> Self {
        Self { valeurs: Vec::new() }
    }

    pub fn poser(&mut self, index: u32, valeur: u32) {
        self.valeurs.push((index, valeur));
    }

    pub fn poser_f32(&mut self, index: u32, valeur: f32) {
        self.poser(index, valeur.to_bits());
    }

    pub fn ecrire(&self, p: &mut Packet) {
        let plus_haut = self.valeurs.iter().map(|(i, _)| *i).max().unwrap_or(0);
        let blocs = (plus_haut / 32 + 1) as usize;
        let mut masques = vec![0u32; blocs];
        let mut tries = self.valeurs.clone();
        tries.sort_by_key(|(i, _)| *i);
        for (index, _) in &tries {
            masques[(*index / 32) as usize] |= 1 << (index % 32);
        }
        p.write_u8(blocs as u8);
        for m in masques {
            p.write_u32(m);
        }
        for (_, valeur) in tries {
            p.write_u32(valeur);
        }
    }
}

/// Niveau stable d'une creature dans l'intervalle de son gabarit (tire du guid, pas de l'aleatoire).
pub fn niveau_de(c: &CreaturePosee) -> u8 {
    let (min, max) = (c.niveau_min.max(1), c.niveau_max.max(c.niveau_min).max(1));
    min + (c.guid_bas % (max - min + 1) as u32) as u8
}

/// Vie approximative par niveau (AzerothCore lit `creature_classlevelstats`, non importee).
pub fn vie_de(c: &CreaturePosee) -> u32 {
    let niveau = niveau_de(c) as f32;
    ((niveau.powf(1.6) * 3.0 + 40.0) * c.modif_vie.max(0.1)).round().max(1.0) as u32
}

fn ressource_de_classe(classe: u8) -> u8 {
    match classe {
        1 => 1,
        4 => 3,
        _ => 0,
    }
}

/// Bloc CREATE_OBJECT d'une creature vivante a la position donnee (ajoute au paquet en cours) ;
/// `vie` remplace la vie du gabarit quand la creature est deja en combat.
pub fn ecrire_la_creature(p: &mut Packet, c: &CreaturePosee, position: (f32, f32, f32, f32), vie: Option<(u32, u32)>) {
    p.write_u8(UPDATETYPE_CREATE_OBJECT);
    p.write_packed_guid(guid_de_creature(c));
    p.write_u8(TYPEID_UNIT);
    p.write_u16(UPDATEFLAG_LIVING);
    p.write_u32(0);
    p.write_u16(0);
    p.write_u32(0);
    p.write_f32(position.0);
    p.write_f32(position.1);
    p.write_f32(position.2);
    p.write_f32(position.3);
    p.write_u32(0);
    let marche = 2.5 * c.vitesse_de_marche.max(0.1);
    let course = 7.0 * c.vitesse_de_course.max(0.1);
    for vitesse in [marche, course, 4.5, 4.722, 2.5, 7.0, 4.5, std::f32::consts::PI, std::f32::consts::PI] {
        p.write_f32(vitesse);
    }
    let guid = guid_de_creature(c);
    let ressource = ressource_de_classe(c.classe);
    let (vie, vie_max) = vie.unwrap_or((vie_de(c), vie_de(c)));
    let mut champs = Champs::nouveau();
    champs.poser(OBJECT_FIELD_GUID, guid as u32);
    champs.poser(OBJECT_FIELD_GUID + 1, (guid >> 32) as u32);
    champs.poser(OBJECT_FIELD_TYPE, TYPEMASK_UNIT);
    champs.poser(OBJECT_FIELD_ENTRY, c.entree);
    champs.poser_f32(OBJECT_FIELD_SCALE_X, if c.echelle > 0.0 { c.echelle } else { 1.0 });
    champs.poser(UNIT_FIELD_BYTES_0, (c.classe as u32) << 8 | (ressource as u32) << 24);
    champs.poser(UNIT_FIELD_HEALTH, vie);
    champs.poser(UNIT_FIELD_MAXHEALTH, vie_max);
    if ressource == 0 {
        champs.poser(UNIT_FIELD_POWER1, 100);
        champs.poser(UNIT_FIELD_MAXPOWER1, 100);
    }
    champs.poser(UNIT_FIELD_LEVEL, niveau_de(c) as u32);
    champs.poser(UNIT_FIELD_FACTIONTEMPLATE, c.faction);
    champs.poser(UNIT_FIELD_FLAGS, c.drapeaux_d_unite);
    champs.poser(UNIT_FIELD_BASEATTACKTIME, 2000);
    // TSK-984 suite 3 : armes tenues (creature_equip_template).
    for (i, objet) in c.equipement.iter().enumerate().filter(|(_, o)| **o != 0) {
        champs.poser(UNIT_VIRTUAL_ITEM_SLOT_ID + i as u32, *objet);
    }
    champs.poser_f32(UNIT_FIELD_BOUNDINGRADIUS, 0.389);
    champs.poser_f32(UNIT_FIELD_COMBATREACH, 1.5);
    champs.poser(UNIT_FIELD_DISPLAYID, c.modele);
    champs.poser(UNIT_FIELD_NATIVEDISPLAYID, c.modele);
    champs.poser(UNIT_DYNAMIC_FLAGS, 0);
    champs.poser(UNIT_NPC_FLAGS, c.drapeaux_pnj);
    champs.ecrire(p);
}

/// Bloc CREATE_OBJECT d'un objet pose (position fixe).
/// `etat` : l'etat courant (`o.etat` par defaut, ou celui bascule par un joueur, TSK-989 suite).
pub fn ecrire_l_objet(p: &mut Packet, o: &ObjetPose, etat: u8) {
    p.write_u8(UPDATETYPE_CREATE_OBJECT);
    let guid = guid_d_objet(o);
    p.write_packed_guid(guid);
    p.write_u8(TYPEID_GAMEOBJECT);
    p.write_u16(UPDATEFLAG_STATIONARY_POSITION);
    p.write_f32(o.x);
    p.write_f32(o.y);
    p.write_f32(o.z);
    p.write_f32(o.orientation);
    let mut champs = Champs::nouveau();
    champs.poser(OBJECT_FIELD_GUID, guid as u32);
    champs.poser(OBJECT_FIELD_GUID + 1, (guid >> 32) as u32);
    champs.poser(OBJECT_FIELD_TYPE, TYPEMASK_GAMEOBJECT);
    champs.poser(OBJECT_FIELD_ENTRY, o.entree);
    champs.poser_f32(OBJECT_FIELD_SCALE_X, if o.taille > 0.0 { o.taille } else { 1.0 });
    champs.poser(GAMEOBJECT_DISPLAYID, o.modele);
    champs.poser(GAMEOBJECT_FLAGS, 0);
    for (i, r) in o.rotation.iter().enumerate() {
        champs.poser_f32(GAMEOBJECT_PARENTROTATION + i as u32, *r);
    }
    champs.poser(GAMEOBJECT_BYTES_1, etat as u32 | (o.genre & 0xFF) << 8 | 100 << 24);
    champs.ecrire(p);
}

/// TSK-989 : genres d'objets que `CMSG_GAMEOBJ_USE` bascule (porte, bouton, coffre, piege, goober).
pub fn objet_basculable(genre: u32) -> bool {
    matches!(genre, 0 | 1 | 3 | 6 | 10)
}

/// TSK-989 : l'etat oppose d'un objet (1 pret / ferme <-> 0 actif / ouvert) et le VALUES qui
/// l'annonce (`GAMEOBJECT_BYTES_1`) ; `None` si l'objet ne se bascule pas.
pub fn bascule_d_etat(o: &ObjetPose, etat_courant: u8) -> Option<(u8, (u16, Vec<u8>))> {
    if !objet_basculable(o.genre) {
        return None;
    }
    let nouvel_etat = if etat_courant == 1 { 0 } else { 1 };
    let mut champs = Champs::nouveau();
    champs.poser(GAMEOBJECT_BYTES_1, nouvel_etat as u32 | (o.genre & 0xFF) << 8 | 100 << 24);
    Some((nouvel_etat, (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(guid_d_objet(o), &champs))))
}

/// Un `SMSG_UPDATE_OBJECT` avec un seul bloc VALUES.
pub fn paquet_de_valeurs(guid: u64, champs: &Champs) -> Vec<u8> {
    let mut p = Packet::new(0);
    p.write_u32(1);
    p.write_u8(0x00);
    p.write_packed_guid(guid);
    champs.ecrire(&mut p);
    p.data
}

/// Un `SMSG_UPDATE_OBJECT` qui retire des entites de la vue.
pub fn paquet_hors_de_portee(guids: &[u64]) -> Vec<u8> {
    let mut p = Packet::new(0);
    p.write_u32(1);
    p.write_u8(UPDATETYPE_OUT_OF_RANGE);
    p.write_u32(guids.len() as u32);
    for g in guids {
        p.write_packed_guid(*g);
    }
    p.data
}

/// `SMSG_MONSTER_MOVE` lineaire vers une destination (un seul point, non compresse).
pub fn paquet_de_deplacement(guid: u64, depart: (f32, f32, f32), arrivee: (f32, f32, f32), duree_ms: u32, numero: u32) -> Vec<u8> {
    let mut p = Packet::new(0);
    p.write_packed_guid(guid);
    p.write_u8(0);
    p.write_f32(depart.0);
    p.write_f32(depart.1);
    p.write_f32(depart.2);
    p.write_u32(numero);
    p.write_u8(0); // MonsterMoveNormal
    p.write_u32(0); // drapeaux : lineaire, un point
    p.write_u32(duree_ms.max(1));
    p.write_u32(1);
    p.write_f32(arrivee.0);
    p.write_f32(arrivee.1);
    p.write_f32(arrivee.2);
    p.data
}

/// TSK-1427 suite : `SMSG_MONSTER_MOVE` lineaire a plusieurs points (`points` sans le depart, la
/// destination en dernier), au format de `PacketBuilder::WriteLinearPath` d'AzerothCore : nombre de
/// points, destination en clair, puis chaque point intermediaire en ecart compresse au milieu du
/// depart et de la destination (11 bits x, 11 bits y, 10 bits z, pas de 0,25 ; ±256 m en x et y,
/// ±128 m en z). Un seul point : comme `paquet_de_deplacement`.
pub fn paquet_de_trajet(guid: u64, depart: (f32, f32, f32), points: &[(f32, f32, f32)], duree_ms: u32, numero: u32) -> Vec<u8> {
    let Some(&arrivee) = points.last() else { return paquet_de_deplacement(guid, depart, depart, duree_ms, numero) };
    let mut p = Packet::new(0);
    p.write_packed_guid(guid);
    p.write_u8(0);
    p.write_f32(depart.0);
    p.write_f32(depart.1);
    p.write_f32(depart.2);
    p.write_u32(numero);
    p.write_u8(0); // MonsterMoveNormal
    p.write_u32(0); // drapeaux : lineaire, chemin compresse
    p.write_u32(duree_ms.max(1));
    p.write_u32(points.len() as u32);
    p.write_f32(arrivee.0);
    p.write_f32(arrivee.1);
    p.write_f32(arrivee.2);
    let milieu = ((depart.0 + arrivee.0) * 0.5, (depart.1 + arrivee.1) * 0.5, (depart.2 + arrivee.2) * 0.5);
    for q in &points[..points.len() - 1] {
        let ecart = |m: f32, v: f32, bits: u32| (((m - v) / 0.25).round() as i32 as u32) & ((1 << bits) - 1);
        p.write_u32(ecart(milieu.0, q.0, 11) | ecart(milieu.1, q.1, 11) << 11 | ecart(milieu.2, q.2, 10) << 22);
    }
    p.data
}

/// Etat d'une creature mobile suivie par une session.
pub struct Mobile {
    pub position: (f32, f32, f32),
    /// Prochain point du chemin (indice dans `chemins[id]`).
    pub etape: usize,
    pub arrivee: Instant,
    pub prochain_depart: Instant,
    pub en_route: bool,
}

/// Ce que la simulation doit envoyer a la session.
pub struct Deplacement {
    pub guid: u64,
    pub paquet: Vec<u8>,
}

/// Simulation des creatures visibles d'une session.
pub struct Simulation {
    pub mobiles: HashMap<u64, Mobile>,
    numero: u32,
    /// Hauteur du sol : une creature qui erre suit le terrain (sinon la hauteur de sa pose).
    pub sol: Option<std::sync::Arc<crate::sol::Sol>>,
}

impl Default for Simulation {
    fn default() -> Self {
        Self::new()
    }
}

impl Simulation {
    pub fn new() -> Self {
        Self { mobiles: HashMap::new(), numero: 1, sol: None }
    }

    /// Une simulation dont les creatures errantes suivent le terrain.
    pub fn avec_le_sol(sol: Option<std::sync::Arc<crate::sol::Sol>>) -> Self {
        Self { sol, ..Self::new() }
    }

    /// Position courante d'une creature (sa pose d'origine si elle n'est pas suivie).
    pub fn position_de(&self, c: &CreaturePosee) -> (f32, f32, f32) {
        self.mobiles.get(&guid_de_creature(c)).map(|m| m.position).unwrap_or((c.x, c.y, c.z))
    }

    /// Commence a suivre une creature qui bouge (errance ou chemin), avec un premier depart rapide.
    pub fn suivre(&mut self, c: &CreaturePosee, maintenant: Instant) {
        if c.type_de_mouvement == 0 || (c.type_de_mouvement == 1 && c.rayon_d_errance <= 0.0) || (c.type_de_mouvement == 2 && c.chemin.is_none()) {
            return;
        }
        let attente = rand::rng().random_range(500..3000);
        self.mobiles.entry(guid_de_creature(c)).or_insert(Mobile {
            position: (c.x, c.y, c.z),
            etape: 0,
            arrivee: maintenant,
            prochain_depart: maintenant + Duration::from_millis(attente),
            en_route: false,
        });
    }

    pub fn oublier(&mut self, guid: u64) {
        self.mobiles.remove(&guid);
    }

    /// Place une creature (poursuite en combat) et suspend son errance pour une heure.
    pub fn placer(&mut self, guid: u64, position: (f32, f32, f32), maintenant: Instant) {
        let mobile = self.mobiles.entry(guid).or_insert(Mobile { position, etape: 0, arrivee: maintenant, prochain_depart: maintenant, en_route: false });
        mobile.position = position;
        mobile.en_route = false;
        mobile.prochain_depart = maintenant + Duration::from_secs(3600);
    }

    /// Fait avancer une creature suivie : arrivee, attente, nouveau depart.
    pub fn avancer(&mut self, c: &CreaturePosee, chemins: &HashMap<u32, Vec<PointDeChemin>>, maintenant: Instant) -> Option<Deplacement> {
        let guid = guid_de_creature(c);
        let numero = self.numero;
        let mobile = self.mobiles.get_mut(&guid)?;
        if mobile.en_route {
            if maintenant < mobile.arrivee {
                return None;
            }
            mobile.en_route = false;
            let pause_ms = match c.type_de_mouvement {
                2 => c
                    .chemin
                    .and_then(|id| chemins.get(&id))
                    .and_then(|points| points.get(mobile.etape))
                    .map(|p| p.delai_ms)
                    .unwrap_or(0),
                _ => rand::rng().random_range(4000..15000),
            };
            mobile.prochain_depart = maintenant + Duration::from_millis(pause_ms as u64);
            if c.type_de_mouvement == 2 {
                let longueur = c.chemin.and_then(|id| chemins.get(&id)).map(|p| p.len()).unwrap_or(0);
                if longueur > 0 {
                    mobile.etape = (mobile.etape + 1) % longueur;
                }
            }
            return None;
        }
        if maintenant < mobile.prochain_depart {
            return None;
        }
        let (destination, vitesse) = match c.type_de_mouvement {
            2 => {
                let point = *chemins.get(&c.chemin?)?.get(mobile.etape)?;
                let vitesse = if point.court { 7.0 * c.vitesse_de_course.max(0.1) } else { 2.5 * c.vitesse_de_marche.max(0.1) };
                ((point.x, point.y, point.z), vitesse)
            }
            _ => {
                let angle: f32 = rand::rng().random_range(0.0..std::f32::consts::TAU);
                let rayon: f32 = rand::rng().random_range(1.0..c.rayon_d_errance.max(1.0));
                let (x, y) = (c.x + rayon * angle.cos(), c.y + rayon * angle.sin());
                // Le terrain s'il est proche de la pose (pas sous un pont ni hors d'un batiment).
                let z = self.sol.as_ref().map_or(c.z, |s| s.poser(c.carte, x, y, c.z, 4.0));
                ((x, y, z), 2.5 * c.vitesse_de_marche.max(0.1))
            }
        };
        let depart = mobile.position;
        let distance = ((destination.0 - depart.0).powi(2) + (destination.1 - depart.1).powi(2) + (destination.2 - depart.2).powi(2)).sqrt();
        let duree_ms = ((distance / vitesse.max(0.1)) * 1000.0) as u32;
        mobile.position = destination;
        mobile.en_route = true;
        mobile.arrivee = maintenant + Duration::from_millis(duree_ms as u64);
        self.numero = numero.wrapping_add(1);
        Some(Deplacement { guid, paquet: paquet_de_deplacement(guid, depart, destination, duree_ms, numero) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::monster_move::parse_monster_move;
    use quest3d_net::world::update_object::{parse_update_object, ObjectType, ObjectUpdate};

    fn creature() -> CreaturePosee {
        CreaturePosee {
            guid_bas: 11,
            entree: 1215,
            carte: 0,
            x: -9056.0,
            y: 152.6,
            z: 115.1,
            orientation: 3.1,
            equipement: [1906, 0, 0],
            butin: 1215,
            type_de_mouvement: 1,
            rayon_d_errance: 5.0,
            chemin: None,
            niveau_min: 3,
            niveau_max: 5,
            faction: 12,
            drapeaux_pnj: 1,
            drapeaux_d_unite: 768,
            vitesse_de_marche: 1.0,
            vitesse_de_course: 1.14,
            modif_vie: 1.0,
            classe: 1,
            modele: 1859,
            echelle: 1.0,
            menu: 0,
            argent_min: 1,
            argent_max: 5,
            type_de_creature: 7,
        }
    }

    #[test]
    fn les_blocs_de_creature_et_d_objet_sont_relus_par_le_client() {
        let objet = ObjetPose { guid_bas: 66, entree: 176896, carte: 0, x: -8132.8, y: -1706.7, z: 137.8, orientation: 1.35, rotation: [0.0, 0.0, 0.62, 0.78], etat: 1, genre: 2, modele: 14, taille: 0.59 };
        // TSK-989 : un piege a feu de camp (genre 2) ne se bascule pas ; un coffre (3) si, et le client relit l'etat.
        assert!(bascule_d_etat(&objet, 1).is_none());
        let coffre = ObjetPose { genre: 3, ..objet.clone() };
        let (etat, (op, corps)) = bascule_d_etat(&coffre, 1).expect("coffre");
        assert_eq!((etat, op), (0, opcodes::SMSG_UPDATE_OBJECT));
        match parse_update_object(Packet::with_data(op, corps)).first() {
            Some(ObjectUpdate::Values { guid, fields }) => {
                assert_eq!(*guid, guid_d_objet(&coffre));
                assert_eq!((fields.gameobject_state, fields.gameobject_type), (Some(0), Some(3)));
            }
            autre => panic!("{autre:?}"),
        }
        assert_eq!(bascule_d_etat(&coffre, 0).map(|b| b.0), Some(1));
        let mut p = Packet::new(0);
        p.write_u32(2);
        ecrire_la_creature(&mut p, &creature(), (-9056.0, 152.6, 115.1, 3.1), None);
        ecrire_l_objet(&mut p, &objet, 0);
        let blocs = parse_update_object(Packet::with_data(0xA9, p.data));
        assert_eq!(blocs.len(), 2);
        match &blocs[0] {
            ObjectUpdate::Create { guid, object_type, position, fields } => {
                assert_eq!(*guid, guid_de_creature(&creature()));
                assert_eq!(*object_type, ObjectType::Unit);
                assert!((position.as_ref().unwrap().y - 152.6).abs() < 0.01);
                assert_eq!(fields.entry, Some(1215));
                assert_eq!(fields.display_id, Some(1859));
                assert_eq!(fields.npc_flags, Some(1));
                assert!(fields.level.unwrap() >= 3 && fields.level.unwrap() <= 5);
            }
            autre => panic!("{autre:?}"),
        }
        match &blocs[1] {
            ObjectUpdate::Create { object_type, fields, position, .. } => {
                assert_eq!(*object_type, ObjectType::GameObject);
                assert_eq!(fields.entry, Some(176896));
                assert_eq!(fields.gameobject_type, Some(2));
                assert_eq!(fields.gameobject_state, Some(0), "l'etat passe en parametre est ecrit");
                assert!((position.as_ref().unwrap().x - -8132.8).abs() < 0.01);
            }
            autre => panic!("{autre:?}"),
        }
    }

    #[test]
    fn hors_de_portee_et_deplacement_sont_relus_par_le_client() {
        let guid = guid_de_creature(&creature());
        let blocs = parse_update_object(Packet::with_data(0xA9, paquet_hors_de_portee(&[guid, 42])));
        assert!(matches!(&blocs[0], ObjectUpdate::OutOfRange(g) if g == &vec![guid, 42]));
        let paquet = paquet_de_deplacement(guid, (0.0, 0.0, 0.0), (10.0, 0.0, 0.0), 4000, 1);
        match parse_monster_move(Packet::with_data(0xDD, paquet)) {
            Some(ObjectUpdate::Spline { guid: g, points, duration_ms }) => {
                assert_eq!(g, guid);
                assert_eq!(duration_ms, 4000);
                assert_eq!(points.len(), 1);
                assert!((points[0].x - 10.0).abs() < 0.01);
            }
            autre => panic!("{autre:?}"),
        }
    }

    #[test]
    fn l_errance_part_puis_attend() {
        let c = creature();
        let mut simulation = Simulation::new();
        let t0 = Instant::now();
        simulation.suivre(&c, t0);
        let chemins = HashMap::new();
        assert!(simulation.avancer(&c, &chemins, t0).is_none());
        let depart = simulation.avancer(&c, &chemins, t0 + Duration::from_secs(4)).expect("depart");
        assert_eq!(depart.guid, guid_de_creature(&c));
        let position = simulation.position_de(&c);
        assert!(((position.0 - c.x).powi(2) + (position.1 - c.y).powi(2)).sqrt() <= 5.01);
        // En route : rien tant qu'elle n'est pas arrivee, puis une pause avant le depart suivant.
        assert!(simulation.avancer(&c, &chemins, t0 + Duration::from_secs(4)).is_none());
        assert!(simulation.avancer(&c, &chemins, t0 + Duration::from_secs(30)).is_none());
        assert!(simulation.avancer(&c, &chemins, t0 + Duration::from_secs(31)).is_none());
        assert!(simulation.avancer(&c, &chemins, t0 + Duration::from_secs(60)).is_some());
    }

    #[test]
    fn un_chemin_est_suivi_point_par_point_en_boucle() {
        let mut c = creature();
        c.type_de_mouvement = 2;
        c.chemin = Some(7);
        (c.x, c.y, c.z) = (1.0, 0.0, 0.0);
        let mut chemins = HashMap::new();
        chemins.insert(7, vec![
            PointDeChemin { x: 0.0, y: 0.0, z: 0.0, delai_ms: 0, court: false },
            PointDeChemin { x: 10.0, y: 0.0, z: 0.0, delai_ms: 1000, court: true },
        ]);
        let mut simulation = Simulation::new();
        let t0 = Instant::now();
        simulation.suivre(&c, t0);
        let mut t = t0 + Duration::from_secs(3);
        let mut destinations = Vec::new();
        for _ in 0..400 {
            if simulation.avancer(&c, &chemins, t).is_some() {
                destinations.push(simulation.position_de(&c).0);
            }
            t += Duration::from_millis(250);
        }
        assert!(destinations.len() >= 3, "{destinations:?}");
        assert_eq!(&destinations[..3], &[0.0, 10.0, 0.0]);
    }
}
