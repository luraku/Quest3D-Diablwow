//! TSK-984 suite 3 : objets du serveur local. Tables de butin (`creature_loot_template`,
//! `reference_loot_template`), gabarits (`item_template`), sac a dos du personnage, blocs
//! `SMSG_UPDATE_OBJECT` des objets d'inventaire, `SMSG_ITEM_QUERY_SINGLE_RESPONSE` et
//! `SMSG_ITEM_PUSH_RESULT`.
//!
//! Les tables `item_template` et `reference_loot_template` ne sont dans la base que si
//! `scripts/importer_acore.py` les a exportees ; sans elles, le butin reste en argent.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;
use rand::RngExt;

use crate::base::{Base, EntreeDeButin, GabaritDItem};
use crate::personnages::{ObjetPossede, Personnage, EMPLACEMENTS_DU_SAC};
use crate::peuplement::{champs, paquet_de_valeurs, Champs};
use crate::quetes::Envoi;

const UPDATETYPE_CREATE_OBJECT: u8 = 2;
const TYPEID_ITEM: u8 = 1;
const UPDATEFLAG_LOWGUID: u16 = 0x0008;
const TYPEMASK_ITEM: u32 = 0x01 | 0x02;
/// `HIGHGUID_ITEM` dans les seize bits hauts.
pub(crate) const GUID_HAUT_D_OBJET: u64 = 0x4000 << 48;
/// `INVENTORY_SLOT_ITEM_START` : premiere case du sac a dos dans `SMSG_ITEM_PUSH_RESULT`.
const PREMIERE_CASE_DU_SAC: u32 = 23;
/// Au plus huit objets par cadavre.
const OBJETS_PAR_CADAVRE: usize = 8;

/// Un objet tire au sort sur un cadavre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjetDeButin {
    pub entree: u32,
    pub nombre: u32,
    pub modele: u32,
    pub pris: bool,
}

/// Tables de butin et gabarits d'objets charges une fois pour les creatures de la carte.
#[derive(Debug, Default)]
pub struct Butins {
    pub tables: HashMap<u32, Vec<EntreeDeButin>>,
    pub references: HashMap<u32, Vec<EntreeDeButin>>,
    pub gabarits: HashMap<u32, GabaritDItem>,
}

impl Butins {
    /// Charge les tables des `lootid` donnes, leurs references (trois niveaux) et les gabarits
    /// de tout objet qu'elles nomment.
    pub fn charger(base: &Base, lootids: impl Iterator<Item = u32>) -> Self {
        let mut b = Self::default();
        let mut a_resoudre: Vec<u32> = Vec::new();
        for id in lootids.filter(|&id| id != 0) {
            if b.tables.contains_key(&id) {
                continue;
            }
            let table = base.table_de_butin(id);
            a_resoudre.extend(table.iter().filter(|e| e.reference != 0).map(|e| e.reference));
            b.tables.insert(id, table);
        }
        for _ in 0..3 {
            let suivantes: Vec<u32> = std::mem::take(&mut a_resoudre);
            for id in suivantes {
                if b.references.contains_key(&id) {
                    continue;
                }
                let table = base.table_de_reference(id);
                a_resoudre.extend(table.iter().filter(|e| e.reference != 0).map(|e| e.reference));
                b.references.insert(id, table);
            }
        }
        let objets: Vec<u32> = b.tables.values().chain(b.references.values()).flatten().map(|e| e.objet).filter(|&o| o != 0).collect();
        for o in objets {
            if let std::collections::hash_map::Entry::Vacant(e) = b.gabarits.entry(o) {
                if let Some(g) = base.gabarit_d_item(o) {
                    e.insert(g);
                }
            }
        }
        b
    }

    /// Tire les objets d'un cadavre : chaque ligne hors groupe est jouee a sa chance (0 : toujours),
    /// un groupe donne au plus un objet (pondere par les chances), une reference tire
    /// `min..=max` objets de sa table. Les objets de quete ne sont pas tires (pas de suivi).
    pub fn tirer(&self, lootid: u32) -> Vec<ObjetDeButin> {
        let mut objets = Vec::new();
        if let Some(table) = self.tables.get(&lootid) {
            self.tirer_la_table(table, &mut objets, 0);
        }
        objets.truncate(OBJETS_PAR_CADAVRE);
        objets
    }

    fn tirer_la_table(&self, table: &[EntreeDeButin], objets: &mut Vec<ObjetDeButin>, profondeur: u8) {
        let mut rng = rand::rng();
        let chance_de = |e: &EntreeDeButin| if e.chance <= 0.0 { 100.0 } else { e.chance.abs() };
        let mut groupes: Vec<u32> = table.iter().filter(|e| e.groupe != 0).map(|e| e.groupe).collect();
        groupes.sort_unstable();
        groupes.dedup();
        for groupe in groupes {
            let membres: Vec<&EntreeDeButin> = table.iter().filter(|e| e.groupe == groupe && !e.quete).collect();
            let total: f32 = membres.iter().map(|e| chance_de(e)).sum();
            if total <= 0.0 {
                continue;
            }
            let mut tirage = rng.random_range(0.0..total.max(100.0));
            for e in membres {
                tirage -= chance_de(e);
                if tirage < 0.0 {
                    self.ajouter(e, objets, profondeur);
                    break;
                }
            }
        }
        for e in table.iter().filter(|e| e.groupe == 0 && !e.quete) {
            if rng.random_range(0.0..100.0) < chance_de(e) {
                self.ajouter(e, objets, profondeur);
            }
        }
    }

    fn ajouter(&self, e: &EntreeDeButin, objets: &mut Vec<ObjetDeButin>, profondeur: u8) {
        if e.reference != 0 {
            if profondeur >= 3 {
                return;
            }
            if let Some(table) = self.references.get(&e.reference) {
                let fois = rand::rng().random_range(e.min.max(1)..=e.max.max(e.min.max(1)));
                for _ in 0..fois {
                    self.tirer_la_table(table, objets, profondeur + 1);
                }
            }
            return;
        }
        let Some(g) = self.gabarits.get(&e.objet) else { return };
        let nombre = if e.max > e.min { rand::rng().random_range(e.min.max(1)..=e.max) } else { e.min.max(1) };
        objets.push(ObjetDeButin { entree: e.objet, nombre, modele: g.modele, pris: false });
    }
}

/// GUID d'un objet du sac a dos (une case du personnage, stable entre les sessions).
pub fn guid_d_objet_du_sac(perso: &Personnage, case: usize) -> u64 {
    GUID_HAUT_D_OBJET | ((perso.guid & 0xFFFF_FFFF) << 8) | (case as u64 + 1)
}

/// Range `nombre` objets `entree` dans le sac (pile existante d'abord, puis une case libre).
/// Rend la case, si elle est nouvelle, et le total porte ; `None` si le sac est plein.
pub fn ranger(perso: &mut Personnage, entree: u32, nombre: u32, empilable: u32) -> Option<(usize, bool, u32)> {
    if let Some(i) = perso.sac.iter().position(|o| o.entree == entree && o.nombre + nombre <= empilable.max(1)) {
        perso.sac[i].nombre += nombre;
        let total = perso.sac.iter().filter(|o| o.entree == entree).map(|o| o.nombre).sum();
        return Some((i, false, total));
    }
    // TSK-994 : une case videe par une vente (entree 0) est reprise avant d'en ouvrir une nouvelle.
    if let Some(i) = perso.sac.iter().position(|o| o.entree == 0) {
        perso.sac[i] = ObjetPossede { entree, nombre, durabilite: None, contenu: 0 };
        let total = perso.sac.iter().filter(|o| o.entree == entree).map(|o| o.nombre).sum();
        return Some((i, true, total));
    }
    if perso.sac.len() >= EMPLACEMENTS_DU_SAC {
        return None;
    }
    perso.sac.push(ObjetPossede { entree, nombre, durabilite: None, contenu: 0 });
    let total = perso.sac.iter().filter(|o| o.entree == entree).map(|o| o.nombre).sum();
    Some((perso.sac.len() - 1, true, total))
}

/// Bloc CREATE_OBJECT d'un objet du sac (ajoute au paquet en cours).
pub fn ecrire_l_objet_du_sac(p: &mut Packet, perso: &Personnage, case: usize, objet: &ObjetPossede, durabilite: u32) {
    let guid = guid_d_objet_du_sac(perso, case);
    ecrire_un_objet(p, perso, guid, objet.entree, objet.nombre, objet.durabilite.unwrap_or(durabilite).min(durabilite), durabilite);
}

/// Bloc CREATE_OBJECT d'un objet porte par le joueur, au GUID donne (case du sac ou creneau de rachat).
pub(crate) fn ecrire_un_objet(p: &mut Packet, perso: &Personnage, guid: u64, entree: u32, nombre: u32, durabilite: u32, durabilite_max: u32) {
    p.write_u8(UPDATETYPE_CREATE_OBJECT);
    p.write_packed_guid(guid);
    p.write_u8(TYPEID_ITEM);
    p.write_u16(UPDATEFLAG_LOWGUID);
    p.write_u32(guid as u32);
    let mut c = Champs::nouveau();
    c.poser(champs::OBJECT_FIELD_GUID, guid as u32);
    c.poser(champs::OBJECT_FIELD_GUID + 1, (guid >> 32) as u32);
    c.poser(champs::OBJECT_FIELD_TYPE, TYPEMASK_ITEM);
    c.poser(champs::OBJECT_FIELD_ENTRY, entree);
    c.poser_f32(champs::OBJECT_FIELD_SCALE_X, 1.0);
    c.poser(champs::ITEM_FIELD_OWNER, perso.guid as u32);
    c.poser(champs::ITEM_FIELD_OWNER + 1, (perso.guid >> 32) as u32);
    c.poser(champs::ITEM_FIELD_CONTAINED, perso.guid as u32);
    c.poser(champs::ITEM_FIELD_CONTAINED + 1, (perso.guid >> 32) as u32);
    c.poser(champs::ITEM_FIELD_STACK_COUNT, nombre);
    if durabilite_max > 0 {
        c.poser(champs::ITEM_FIELD_DURABILITY, durabilite);
        c.poser(champs::ITEM_FIELD_MAXDURABILITY, durabilite_max);
    }
    c.ecrire(p);
}

// ---------------------------------------------------------------------------------------------
// TSK-994 suite 3 : catalogue de marchand, rachat, remboursement, usure a la mort.
// ---------------------------------------------------------------------------------------------

/// Taille du catalogue d'un marchand et de l'anneau de rachat ; premier creneau reseau du rachat.
pub const ARTICLES_AU_CATALOGUE: usize = 12;
pub const CRENEAUX_DE_RACHAT: usize = 12;
pub const PREMIER_CRENEAU_DE_RACHAT: u32 = 74;
/// Un achat se rembourse pendant deux heures (`CMSG_ITEM_REFUND`).
pub const DELAI_DE_REMBOURSEMENT: Duration = Duration::from_secs(2 * 3600);
/// `BuyResult` 3.3.5a : pas assez d'argent ; `InventoryResult` sac plein.
pub const ACHAT_PAS_ASSEZ_D_ARGENT: u8 = 2;
pub const ACHAT_INTROUVABLE: u8 = 0;
/// `SMSG_ITEM_REFUND_RESULT` : l'objet n'est pas remboursable.
pub const REMBOURSEMENT_REFUSE: u8 = 10;

/// Le catalogue du serveur local : les objets a prix d'achat connus des butins (consommables,
/// armes, armures), dans l'ordre des entrees. Sans table `npc_vendor`, tous les marchands le partagent.
pub fn catalogue(gabarits: &HashMap<u32, GabaritDItem>) -> Vec<GabaritDItem> {
    let mut c: Vec<GabaritDItem> = gabarits.values().filter(|g| g.prix_d_achat > 0 && matches!(g.classe, 0 | 2 | 4)).cloned().collect();
    c.sort_by_key(|g| g.entree);
    c.truncate(ARTICLES_AU_CATALOGUE);
    c
}

/// `SMSG_LIST_INVENTORY` (`Creature::SendInventoryList`... `WorldSession::SendListInventory` d'AzerothCore) :
/// marchand, nombre, puis par article creneau 1-base, entree, modele, quantite illimitee, prix,
/// durabilite, lot, cout etendu 0. Vide : nombre 0 et une erreur.
pub fn paquet_de_catalogue(marchand: u64, catalogue: &[GabaritDItem]) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(marchand);
    p.write_u8(catalogue.len() as u8);
    if catalogue.is_empty() {
        p.write_u8(0);
    }
    for (i, g) in catalogue.iter().enumerate() {
        p.write_u32(i as u32 + 1);
        p.write_u32(g.entree);
        p.write_u32(g.modele);
        p.write_u32(0xFFFF_FFFF);
        p.write_u32(g.prix_d_achat);
        p.write_u32(g.durabilite);
        p.write_u32(1);
        p.write_u32(0);
    }
    (opcodes::SMSG_LIST_INVENTORY, p.data)
}

/// Un objet vendu, repris tant qu'il reste dans l'anneau de rachat.
#[derive(Debug, Clone)]
pub struct Rachat {
    pub entree: u32,
    pub nombre: u32,
    pub prix: u32,
    pub quand: Instant,
}

/// GUID de l'objet pose dans un creneau de rachat (hors des cases du sac).
pub fn guid_de_rachat(perso: &Personnage, creneau: usize) -> u64 {
    GUID_HAUT_D_OBJET | ((perso.guid & 0xFFFF_FFFF) << 8) | (0x40 + creneau as u64)
}

/// `SMSG_UPDATE_OBJECT` de creation de l'objet d'un creneau de rachat (le client en lit l'entree et la quantite).
pub fn paquet_d_objet_de_rachat(perso: &Personnage, creneau: usize, r: &Rachat, durabilite: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(1);
    ecrire_un_objet(&mut p, perso, guid_de_rachat(perso, creneau), r.entree, r.nombre, durabilite, durabilite);
    (opcodes::SMSG_UPDATE_OBJECT, p.data)
}

/// Les douze creneaux de rachat du joueur (`PLAYER_FIELD_VENDORBUYBACK_SLOT_1`, prix, horodatage).
pub fn poser_les_rachats(c: &mut Champs, perso: &Personnage, rachats: &[Rachat], horodatage: u32) {
    for i in 0..CRENEAUX_DE_RACHAT {
        let (guid, prix, quand) = match rachats.get(i) {
            Some(r) => (guid_de_rachat(perso, i), r.prix, horodatage.saturating_sub(r.quand.elapsed().as_secs() as u32)),
            None => (0, 0, 0),
        };
        c.poser(champs::PLAYER_FIELD_VENDORBUYBACK_SLOT_1 + 2 * i as u32, guid as u32);
        c.poser(champs::PLAYER_FIELD_VENDORBUYBACK_SLOT_1 + 2 * i as u32 + 1, (guid >> 32) as u32);
        c.poser(champs::PLAYER_FIELD_BUYBACK_PRICE_1 + i as u32, prix);
        c.poser(champs::PLAYER_FIELD_BUYBACK_TIMESTAMP_1 + i as u32, quand);
    }
}

/// Un objet vendu entre dans l'anneau (le plus ancien sort quand il est plein) ; rend le creneau et
/// l'objet retire de l'anneau s'il y en a un.
pub fn ajouter_au_rachat(rachats: &mut Vec<Rachat>, r: Rachat) -> (usize, Option<usize>) {
    let mut sorti = None;
    if rachats.len() >= CRENEAUX_DE_RACHAT {
        rachats.remove(0);
        sorti = Some(0);
    }
    rachats.push(r);
    (rachats.len() - 1, sorti)
}

/// Retire tout l'exemplaire `guid` du sac (remboursement) : `SMSG_DESTROY_OBJECT`, case videe.
pub fn retirer(perso: &mut Personnage, guid: u64) -> Option<(u32, u32, Vec<Envoi>)> {
    let case = case_du_guid(perso, guid)?;
    let ObjetPossede { entree, nombre, .. } = perso.sac[case];
    perso.sac[case] = ObjetPossede { entree: 0, nombre: 0, durabilite: None, contenu: 0 };
    while perso.sac.last().is_some_and(|o| o.entree == 0) {
        perso.sac.pop();
    }
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u8(0);
    let mut c = Champs::nouveau();
    c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * case as u32, 0);
    c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * case as u32 + 1, 0);
    Some((entree, nombre, vec![(opcodes::SMSG_DESTROY_OBJECT, p.data), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &c))]))
}

/// `SMSG_ITEM_REFUND_INFO_RESPONSE` / `SMSG_ITEM_REFUND_RESULT` : argent rendu, pas d'honneur ni
/// d'arene ni d'objets de cout etendu, secondes restantes.
pub fn paquet_de_remboursement(opcode: u16, guid: u64, argent: u32, restant: Duration) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    if opcode == opcodes::SMSG_ITEM_REFUND_RESULT {
        p.write_u8(0);
    }
    p.write_u32(argent);
    p.write_u32(0);
    p.write_u32(0);
    for _ in 0..5 {
        p.write_u32(0);
        p.write_u32(0);
    }
    p.write_u32(restant.as_secs() as u32);
    (opcode, p.data)
}

/// Mort du joueur : chaque objet a durabilite perd un dixieme de son maximum (`ITEM_FIELD_DURABILITY`).
pub fn user_a_la_mort(perso: &mut Personnage, gabarits: &HashMap<u32, GabaritDItem>) -> Vec<Envoi> {
    let mut envois = Vec::new();
    for case in 0..perso.sac.len() {
        let entree = perso.sac[case].entree;
        let Some(max) = gabarits.get(&entree).map(|g| g.durabilite).filter(|d| *d > 0) else { continue };
        let courante = perso.sac[case].durabilite.unwrap_or(max).min(max);
        let usee = courante.saturating_sub((max / 10).max(1));
        perso.sac[case].durabilite = Some(usee);
        let mut c = Champs::nouveau();
        c.poser(champs::ITEM_FIELD_DURABILITY, usee);
        envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(guid_d_objet_du_sac(perso, case), &c)));
    }
    envois
}

/// `SMSG_UPDATE_OBJECT` qui cree un objet du sac.
pub fn paquet_d_objet_du_sac(perso: &Personnage, case: usize, durabilite: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(1);
    ecrire_l_objet_du_sac(&mut p, perso, case, &perso.sac[case], durabilite);
    (opcodes::SMSG_UPDATE_OBJECT, p.data)
}

/// Les cases du sac a dos du joueur (`PLAYER_FIELD_PACK_SLOT_1`), a poser dans son bloc.
pub fn poser_le_sac(c: &mut Champs, perso: &Personnage) {
    for (i, _) in perso.sac.iter().enumerate().filter(|(_, o)| o.entree != 0) {
        let guid = guid_d_objet_du_sac(perso, i);
        c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * i as u32, guid as u32);
        c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * i as u32 + 1, (guid >> 32) as u32);
    }
}

/// `SMSG_ITEM_PUSH_RESULT` : un objet range dans le sac (butin, `recu` 0 ; cree 0).
pub fn paquet_d_objet_recu(perso: &Personnage, case: usize, entree: u32, nombre: u32, total: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(perso.guid);
    p.write_u32(0); // pille
    p.write_u32(0); // pas cree
    p.write_u32(1); // montre dans le chat
    p.write_u8(255); // sac a dos
    p.write_u32(PREMIERE_CASE_DU_SAC + case as u32);
    p.write_u32(entree);
    p.write_u32(0); // facteur de suffixe
    p.write_u32(0); // propriete aleatoire
    p.write_u32(nombre);
    p.write_u32(total);
    (opcodes::SMSG_ITEM_PUSH_RESULT, p.data)
}

/// `SMSG_ITEM_QUERY_SINGLE_RESPONSE` (disposition 3.3.5a, sans `BuyCount`) ; sans gabarit,
/// l'entree marquee inconnue.
pub fn paquet_de_gabarit_d_item(entree: u32, gabarit: Option<&GabaritDItem>) -> Envoi {
    let mut p = Packet::new(0);
    let Some(g) = gabarit else {
        p.write_u32(entree | 0x8000_0000);
        return (opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE, p.data);
    };
    p.write_u32(g.entree);
    p.write_u32(g.classe);
    p.write_u32(g.sous_classe);
    p.write_u32(u32::MAX); // SoundOverrideSubclass
    p.write_string(&g.nom);
    for _ in 0..3 {
        p.write_u8(0);
    }
    p.write_u32(g.modele);
    p.write_u32(g.qualite);
    p.write_u32(g.drapeaux);
    p.write_u32(0); // Flags2
    p.write_u32(g.prix_d_achat);
    p.write_u32(g.prix_de_vente);
    p.write_u32(g.type_d_inventaire);
    p.write_u32(u32::MAX); // classes
    p.write_u32(u32::MAX); // races
    p.write_u32(g.niveau_d_objet);
    p.write_u32(g.niveau_requis);
    for _ in 0..7 {
        p.write_u32(0); // competence, rang, sort, honneur, cite, faction, rang de reputation
    }
    p.write_u32(g.maximum);
    p.write_u32(g.empilable);
    p.write_u32(0); // cases de conteneur
    p.write_u32(g.statistiques.len() as u32);
    for (genre, valeur) in &g.statistiques {
        p.write_u32(*genre);
        p.write_u32(*valeur as u32);
    }
    p.write_u32(0); // ScalingStatDistribution
    p.write_u32(0); // ScalingStatValue
    p.write_f32(g.degats_min);
    p.write_f32(g.degats_max);
    p.write_u32(g.ecole_de_degats);
    p.write_f32(0.0);
    p.write_f32(0.0);
    p.write_u32(0);
    p.write_u32(g.armure);
    for _ in 0..6 {
        p.write_u32(0); // resistances
    }
    p.write_u32(g.delai_ms);
    p.write_u32(0); // munitions
    p.write_f32(0.0); // portee
    for _ in 0..5 {
        p.write_u32(0); // sort
        p.write_u32(0); // declencheur
        p.write_u32(0); // charges
        p.write_u32(u32::MAX); // recharge
        p.write_u32(0); // categorie
        p.write_u32(u32::MAX); // recharge de categorie
    }
    p.write_u32(g.liaison);
    p.write_string(&g.description);
    p.write_u32(0); // PageText
    p.write_u32(0); // LanguageID
    p.write_u32(0); // PageMaterial
    p.write_u32(0); // quete de depart
    p.write_u32(0); // serrure
    p.write_u32(g.materiau);
    p.write_u32(g.fourreau);
    p.write_u32(0); // RandomProperty
    p.write_u32(0); // RandomSuffix
    p.write_u32(0); // blocage
    p.write_u32(0); // ensemble
    p.write_u32(g.durabilite);
    p.write_u32(0); // zone
    p.write_u32(0); // carte
    p.write_u32(0); // famille de sac
    p.write_u32(0); // totem
    for _ in 0..3 {
        p.write_u32(0); // couleur de chasse
        p.write_u32(0); // contenu
    }
    p.write_u32(0); // bonus de chasses
    p.write_u32(0); // GemProperties
    p.write_u32(0); // desenchantement
    p.write_f32(0.0); // ArmorDamageModifier
    p.write_u32(0); // duree
    p.write_u32(0); // ItemLimitCategory
    p.write_u32(0); // HolidayId
    (opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE, p.data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::name_query::parse_item_query_response;
    use quest3d_net::world::update_object::{parse_update_object, ObjectType, ObjectUpdate};

    fn gabarit(entree: u32) -> GabaritDItem {
        GabaritDItem {
            entree,
            classe: 2,
            sous_classe: 7,
            nom: "Worn Shortsword".into(),
            modele: 1542,
            qualite: 1,
            drapeaux: 0,
            prix_d_achat: 35,
            prix_de_vente: 7,
            type_d_inventaire: 21,
            niveau_d_objet: 2,
            niveau_requis: 1,
            maximum: 0,
            empilable: 1,
            statistiques: vec![(7, 1)],
            degats_min: 1.0,
            degats_max: 3.0,
            ecole_de_degats: 0,
            armure: 0,
            delai_ms: 1900,
            liaison: 1,
            description: String::new(),
            materiau: 1,
            fourreau: 3,
            durabilite: 20,
        }
    }

    fn butins() -> Butins {
        let mut b = Butins::default();
        b.gabarits.insert(25, gabarit(25));
        b.gabarits.insert(2589, GabaritDItem { entree: 2589, nom: "Linen Cloth".into(), classe: 7, empilable: 20, modele: 7324, ..gabarit(2589) });
        b.gabarits.insert(117, GabaritDItem { entree: 117, nom: "Tough Jerky".into(), classe: 0, empilable: 20, modele: 6353, ..gabarit(117) });
        let e = |objet, reference, chance, groupe, min, max| EntreeDeButin { objet, reference, chance, quete: false, groupe, min, max };
        b.tables.insert(6, vec![e(25, 0, 0.0, 0, 1, 1), e(0, 20014, 100.0, 0, 1, 1), e(2589, 0, 0.0, 0, 2, 2), e(9999, 0, 100.0, 0, 1, 1)]);
        b.references.insert(20014, vec![e(117, 0, 50.0, 1, 1, 1), e(2589, 0, 50.0, 1, 1, 1)]);
        b
    }

    #[test]
    fn le_tirage_suit_les_chances_les_groupes_et_les_references() {
        let b = butins();
        for _ in 0..20 {
            let objets = b.tirer(6);
            assert!(objets.iter().any(|o| o.entree == 25 && o.nombre == 1 && o.modele == 1542), "{objets:?}");
            assert!(objets.iter().any(|o| o.entree == 2589 && o.nombre == 2), "{objets:?}");
            // La reference donne exactement un objet de son groupe ; 9999 sans gabarit est ignore.
            assert_eq!(objets.iter().filter(|o| o.entree == 117 || (o.entree == 2589 && o.nombre == 1)).count(), 1, "{objets:?}");
            assert!(!objets.iter().any(|o| o.entree == 9999));
        }
        assert!(b.tirer(77).is_empty());
    }

    #[test]
    fn le_sac_empile_et_se_remplit() {
        let mut perso = Personnage::vide();
        perso.guid = 9;
        assert_eq!(ranger(&mut perso, 2589, 2, 20), Some((0, true, 2)));
        assert_eq!(ranger(&mut perso, 2589, 3, 20), Some((0, false, 5)));
        assert_eq!(ranger(&mut perso, 2589, 18, 20), Some((1, true, 23)));
        assert_eq!(ranger(&mut perso, 25, 1, 1), Some((2, true, 1)));
        assert_eq!(ranger(&mut perso, 25, 1, 1), Some((3, true, 2)));
        for _ in 0..12 {
            ranger(&mut perso, 117, 1, 1).unwrap();
        }
        assert_eq!(perso.sac.len(), EMPLACEMENTS_DU_SAC);
        assert_eq!(ranger(&mut perso, 117, 1, 1), None);
        let g0 = guid_d_objet_du_sac(&perso, 0);
        assert_ne!(g0, guid_d_objet_du_sac(&perso, 1));
        assert_eq!(g0 >> 48, 0x4000);
    }

    #[test]
    fn l_objet_du_sac_et_le_gabarit_sont_relus_par_le_client() {
        let mut perso = Personnage::vide();
        perso.guid = 9;
        perso.sac.push(ObjetPossede { entree: 2589, nombre: 5, durabilite: None, contenu: 0 });
        let (op, corps) = paquet_d_objet_du_sac(&perso, 0, 0);
        let maj = parse_update_object(Packet::with_data(op, corps));
        assert_eq!(maj.len(), 1);
        match &maj[0] {
            ObjectUpdate::Create { guid, object_type, fields, .. } => {
                assert_eq!(*guid, guid_d_objet_du_sac(&perso, 0));
                assert_eq!(*object_type, ObjectType::Item);
                assert_eq!(fields.entry, Some(2589));
                assert_eq!(fields.stack_count, Some(5));
            }
            autre => panic!("{autre:?}"),
        }
        let (op, corps) = paquet_de_gabarit_d_item(25, Some(&gabarit(25)));
        let info = parse_item_query_response(&mut Packet::with_data(op, corps)).expect("gabarit");
        assert_eq!((info.entry, info.name.as_str(), info.display_id, info.quality, info.inventory_type), (25, "Worn Shortsword", 1542, 1, 21));
        assert_eq!((info.damage, info.delay_ms, info.sell_price, info.stackable, info.max_durability), (Some((1.0, 3.0)), Some(1900), Some(7), Some(1), Some(20)));
        assert_eq!(info.stats, vec![(7, 1)]);
        let (_, corps) = paquet_de_gabarit_d_item(4242, None);
        assert!(parse_item_query_response(&mut Packet::with_data(opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE, corps)).is_none());
    }

    /// TSK-994 suite 3 : le catalogue garde les objets a prix d'achat des classes vendables, le
    /// client le relit ; l'anneau de rachat tourne a douze ; le remboursement et l'usure a la mort
    /// produisent les paquets attendus.
    #[test]
    fn le_catalogue_le_rachat_le_remboursement_et_l_usure() {
        use quest3d_net::world::inventaire::{parse_inventaire, EvenementInventaire as I};
        use quest3d_net::world::vendor::parse_list_inventory;
        let mut gabarits = HashMap::new();
        gabarits.insert(25, GabaritDItem { prix_d_achat: 35, durabilite: 20, ..gabarit(25) });
        gabarits.insert(2589, GabaritDItem { entree: 2589, classe: 7, prix_d_achat: 65, ..gabarit(2589) });
        gabarits.insert(117, GabaritDItem { entree: 117, classe: 0, prix_d_achat: 25, empilable: 20, durabilite: 0, ..gabarit(117) });
        gabarits.insert(118, GabaritDItem { entree: 118, classe: 0, prix_d_achat: 0, ..gabarit(118) });
        let catalogue = catalogue(&gabarits);
        assert_eq!(catalogue.iter().map(|g| g.entree).collect::<Vec<_>>(), vec![25, 117], "ni le tissu (classe 7) ni l'objet sans prix");
        let (op, corps) = paquet_de_catalogue(9, &catalogue);
        let liste = parse_list_inventory(Packet::with_data(op, corps)).expect("catalogue");
        assert_eq!((liste.vendor_guid, liste.items.len(), liste.items[0].item_entry, liste.items[0].price_copper, liste.items[0].durability, liste.items[1].slot), (9, 2, 25, 35, 20, 2));
        let (op, corps) = paquet_de_catalogue(9, &[]);
        assert!(parse_list_inventory(Packet::with_data(op, corps)).is_some_and(|l| l.items.is_empty()));

        let mut rachats = Vec::new();
        for i in 0..CRENEAUX_DE_RACHAT as u32 {
            assert_eq!(ajouter_au_rachat(&mut rachats, Rachat { entree: 100 + i, nombre: 1, prix: 7, quand: Instant::now() }), (i as usize, None));
        }
        assert_eq!(ajouter_au_rachat(&mut rachats, Rachat { entree: 200, nombre: 1, prix: 7, quand: Instant::now() }), (11, Some(0)), "le plus ancien sort");
        assert_eq!((rachats.len(), rachats[0].entree, rachats[11].entree), (12, 101, 200));
        let perso = Personnage { guid: 7, ..Personnage::vide() };
        let mut c = Champs::nouveau();
        poser_les_rachats(&mut c, &perso, &rachats, 1_000_000);
        let blocs = parse_update_object(Packet::with_data(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(7, &c)));
        assert!(matches!(&blocs[0], ObjectUpdate::Values { fields, .. } if fields.buyback_items[0] == Some(guid_de_rachat(&perso, 0)) && fields.buyback_items[11] == Some(guid_de_rachat(&perso, 11))));
        let (op, corps) = paquet_d_objet_de_rachat(&perso, 3, &rachats[3], 20);
        let blocs = parse_update_object(Packet::with_data(op, corps));
        assert!(matches!(&blocs[0], ObjectUpdate::Create { object_type: ObjectType::Item, guid, fields, .. } if *guid == guid_de_rachat(&perso, 3) && fields.entry == Some(104)));

        let mut perso = Personnage { guid: 7, sac: vec![ObjetPossede { entree: 25, nombre: 1, durabilite: None, contenu: 0 }, ObjetPossede { entree: 117, nombre: 3, durabilite: None, contenu: 0 }], ..Personnage::vide() };
        let guid = guid_d_objet_du_sac(&perso, 0);
        let (entree, nombre, envois) = retirer(&mut perso, guid).expect("retire");
        assert_eq!((entree, nombre, envois[0].0, envois[1].0, perso.sac[0].entree), (25, 1, opcodes::SMSG_DESTROY_OBJECT, opcodes::SMSG_UPDATE_OBJECT, 0));
        assert!(retirer(&mut perso, guid).is_none());
        let (op, corps) = paquet_de_remboursement(opcodes::SMSG_ITEM_REFUND_RESULT, guid, 35, Duration::from_secs(90));
        assert!(matches!(parse_inventaire(op, Packet::with_data(op, corps)), Some(I::ResultatDeRemboursement { erreur: 0, detail: Some(d), .. }) if d.argent == 35 && d.secondes == 90));

        perso.sac[0] = ObjetPossede { entree: 25, nombre: 1, durabilite: None, contenu: 0 };
        let usure = user_a_la_mort(&mut perso, &gabarits);
        assert_eq!((usure.len(), perso.sac[0].durabilite, perso.sac[1].durabilite), (1, Some(18), None), "l'epee perd 2, la viande rien");
        let (op, corps) = paquet_d_objet_du_sac(&perso, 0, 20);
        let blocs = parse_update_object(Packet::with_data(op, corps));
        assert!(matches!(&blocs[0], ObjectUpdate::Create { fields, .. } if fields.durability == Some(18) && fields.max_durability == Some(20)));
    }
}

/// TSK-994 : la case du sac designee par un GUID d'objet du joueur (`guid_d_objet_du_sac`), si elle est occupee.
pub fn case_du_guid(perso: &Personnage, guid: u64) -> Option<usize> {
    if guid & GUID_HAUT_D_OBJET != GUID_HAUT_D_OBJET || (guid >> 8) & 0xFFFF_FFFF != perso.guid & 0xFFFF_FFFF {
        return None;
    }
    let case = (guid & 0xFF) as usize;
    (case >= 1 && case <= perso.sac.len() && perso.sac[case - 1].entree != 0).then(|| case - 1)
}

/// TSK-994 : `CMSG_SELL_ITEM` : la pile (ou `nombre` objets) part au marchand contre son prix de
/// vente ; rend le resultat `SellResult` et les paquets (`SMSG_SELL_ITEM`, destruction ou
/// nouvelle pile, case du sac et argent du joueur).
pub fn vendre(perso: &mut Personnage, marchand: u64, guid: u64, nombre: u32, gabarits: &HashMap<u32, GabaritDItem>) -> (u8, Vec<Envoi>) {
    use quest3d_net::world::inventaire as inv;
    let Some(case) = case_du_guid(perso, guid) else {
        let r = inv::build_sell_item_response(marchand, guid, inv::VENTE_OBJET_INTROUVABLE);
        return (inv::VENTE_OBJET_INTROUVABLE, vec![(r.opcode, r.data)]);
    };
    let entree = perso.sac[case].entree;
    let Some(gabarit) = gabarits.get(&entree) else {
        let r = inv::build_sell_item_response(marchand, guid, inv::VENTE_IMPOSSIBLE);
        return (inv::VENTE_IMPOSSIBLE, vec![(r.opcode, r.data)]);
    };
    if gabarit.prix_de_vente == 0 {
        let r = inv::build_sell_item_response(marchand, guid, inv::VENTE_IMPOSSIBLE);
        return (inv::VENTE_IMPOSSIBLE, vec![(r.opcode, r.data)]);
    }
    let vendus = if nombre == 0 { perso.sac[case].nombre } else { nombre.min(perso.sac[case].nombre) };
    perso.argent = perso.argent.saturating_add(gabarit.prix_de_vente.saturating_mul(vendus));
    let mut envois = Vec::new();
    let r = inv::build_sell_item_response(marchand, guid, inv::VENTE_OK);
    envois.push((r.opcode, r.data));
    if vendus >= perso.sac[case].nombre {
        perso.sac[case] = ObjetPossede { entree: 0, nombre: 0, durabilite: None, contenu: 0 };
        while perso.sac.last().is_some_and(|o| o.entree == 0) {
            perso.sac.pop();
        }
        let mut p = Packet::new(0);
        p.write_u64(guid);
        p.write_u8(0);
        envois.push((opcodes::SMSG_DESTROY_OBJECT, p.data));
        let mut c = Champs::nouveau();
        c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * case as u32, 0);
        c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * case as u32 + 1, 0);
        c.poser(champs::PLAYER_FIELD_COINAGE, perso.argent);
        envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &c)));
    } else {
        perso.sac[case].nombre -= vendus;
        let mut c = Champs::nouveau();
        c.poser(champs::ITEM_FIELD_STACK_COUNT, perso.sac[case].nombre);
        envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(guid, &c)));
        let mut c = Champs::nouveau();
        c.poser(champs::PLAYER_FIELD_COINAGE, perso.argent);
        envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &c)));
    }
    (inv::VENTE_OK, envois)
}

/// TSK-994 : `CMSG_USE_ITEM` : l'objet lance son sort (`SMSG_ITEM_COOLDOWN` puis `SMSG_SPELL_COOLDOWN`
/// d'une minute) ; un consommable (classe 0) est retire du sac.
pub fn utiliser(perso: &mut Personnage, guid: u64, sort: u32, gabarits: &HashMap<u32, GabaritDItem>) -> Vec<Envoi> {
    use quest3d_net::world::inventaire as inv;
    let Some(case) = case_du_guid(perso, guid) else { return Vec::new() };
    let mut envois = Vec::new();
    if sort != 0 {
        let r = inv::build_item_cooldown(guid, sort);
        envois.push((r.opcode, r.data));
        let mut p = Packet::new(0);
        p.write_u64(perso.guid);
        p.write_u8(0);
        p.write_u32(sort);
        p.write_u32(60_000);
        envois.push((opcodes::SMSG_SPELL_COOLDOWN, p.data));
    }
    let consommable = gabarits.get(&perso.sac[case].entree).is_some_and(|g| g.classe == 0);
    if consommable {
        envois.extend(consommer_un(perso, case));
    }
    envois
}

/// TSK-999 : retire un exemplaire de la case (pile reduite, ou objet detruit et case videe).
pub fn consommer_un(perso: &mut Personnage, case: usize) -> Vec<Envoi> {
    let guid = guid_d_objet_du_sac(perso, case);
    let mut envois = Vec::new();
    perso.sac[case].nombre = perso.sac[case].nombre.saturating_sub(1);
    if perso.sac[case].nombre == 0 {
        perso.sac[case] = ObjetPossede { entree: 0, nombre: 0, durabilite: None, contenu: 0 };
        while perso.sac.last().is_some_and(|o| o.entree == 0) {
            perso.sac.pop();
        }
        let mut p = Packet::new(0);
        p.write_u64(guid);
        p.write_u8(0);
        envois.push((opcodes::SMSG_DESTROY_OBJECT, p.data));
        let mut c = Champs::nouveau();
        c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * case as u32, 0);
        c.poser(champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * case as u32 + 1, 0);
        envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &c)));
    } else {
        let mut c = Champs::nouveau();
        c.poser(champs::ITEM_FIELD_STACK_COUNT, perso.sac[case].nombre);
        envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(guid, &c)));
    }
    envois
}

/// TSK-999 : papiers cadeaux de 3.3.5 et le cadeau emballe qu'ils produisent (`ItemHandler.cpp`).
pub const PAPIERS_CADEAUX: [(u32, u32); 6] = [(5042, 5043), (5048, 5044), (17302, 17303), (17307, 17304), (17308, 17305), (21830, 21831)];
/// Codes `SMSG_INVENTORY_CHANGE_FAILURE` (InventoryResult 3.3.5).
pub const INV_ERR_OBJET_INTROUVABLE: u8 = 22;
pub const INV_ERR_PAS_UN_PAPIER: u8 = 55;
pub const INV_ERR_EMPILABLE: u8 = 57;
pub const INV_ERR_DEJA_EMBALLE: u8 = 59;
pub const INV_ERR_MAUVAIS_EMPLACEMENT: u8 = 3;

/// Case du sac a dos designee par (sac, case) du client : sac 255, cases 23 a 38.
pub fn case_du_client(sac: u8, case: u8) -> Option<usize> {
    (sac == 255 && (PREMIERE_CASE_DU_SAC as u8..PREMIERE_CASE_DU_SAC as u8 + 16).contains(&case)).then(|| (case - PREMIERE_CASE_DU_SAC as u8) as usize)
}

fn remplacer_l_objet(perso: &Personnage, case: usize) -> Vec<Envoi> {
    let guid = guid_d_objet_du_sac(perso, case);
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u8(0);
    vec![(opcodes::SMSG_DESTROY_OBJECT, p.data), paquet_d_objet_du_sac(perso, case, 0)]
}

/// TSK-999 : `CMSG_WRAP_ITEM` -- le papier (un exemplaire consomme) emballe l'objet de `case`, qui
/// devient le cadeau correspondant ; l'objet est detruit puis recree au meme GUID.
pub fn emballer(perso: &mut Personnage, case_du_papier: usize, case: usize) -> Result<Vec<Envoi>, u8> {
    let papier = perso.sac.get(case_du_papier).filter(|o| o.entree != 0).ok_or(INV_ERR_OBJET_INTROUVABLE)?.entree;
    let cadeau = PAPIERS_CADEAUX.iter().find(|(p, _)| *p == papier).map(|(_, c)| *c).ok_or(INV_ERR_PAS_UN_PAPIER)?;
    let cible = perso.sac.get(case).filter(|o| o.entree != 0).ok_or(INV_ERR_OBJET_INTROUVABLE)?;
    if case == case_du_papier {
        return Err(INV_ERR_PAS_UN_PAPIER);
    }
    if cible.contenu != 0 {
        return Err(INV_ERR_DEJA_EMBALLE);
    }
    if cible.nombre != 1 {
        return Err(INV_ERR_EMPILABLE);
    }
    let contenu = cible.entree;
    perso.sac[case] = ObjetPossede { entree: cadeau, nombre: 1, durabilite: None, contenu };
    let mut envois = remplacer_l_objet(perso, case);
    envois.extend(consommer_un(perso, case_du_papier));
    Ok(envois)
}

/// TSK-999 : `CMSG_OPEN_ITEM` -- un cadeau rend son contenu (detruit puis recree au meme GUID) ;
/// un autre objet n'a rien a ouvrir sur le serveur local.
pub fn ouvrir(perso: &mut Personnage, case: usize) -> Result<Vec<Envoi>, u8> {
    let objet = perso.sac.get(case).filter(|o| o.entree != 0).ok_or(INV_ERR_OBJET_INTROUVABLE)?;
    if objet.contenu == 0 {
        return Err(INV_ERR_OBJET_INTROUVABLE);
    }
    perso.sac[case] = ObjetPossede { entree: objet.contenu, nombre: 1, durabilite: None, contenu: 0 };
    Ok(remplacer_l_objet(perso, case))
}

/// TSK-999 : `CMSG_SET_AMMO` -- des munitions (classe 6) presentes dans le sac, ou aucune (0) ;
/// `PLAYER_AMMO_ID` suit.
pub fn choisir_les_munitions(perso: &mut Personnage, entree: u32, gabarits: &HashMap<u32, GabaritDItem>) -> Result<Vec<Envoi>, u8> {
    if entree != 0 {
        let dans_le_sac = perso.sac.iter().any(|o| o.entree == entree);
        let des_munitions = gabarits.get(&entree).is_some_and(|g| g.classe == 6);
        if !dans_le_sac || !des_munitions {
            return Err(INV_ERR_OBJET_INTROUVABLE);
        }
    }
    perso.munitions = entree;
    let mut c = Champs::nouveau();
    c.poser(champs::PLAYER_AMMO_ID, entree);
    Ok(vec![(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &c))])
}

#[cfg(test)]
mod tests_tsk999 {
    use super::*;

    #[test]
    fn emballer_puis_ouvrir_rend_l_objet_et_consomme_le_papier() {
        let mut perso = Personnage { guid: 7, sac: vec![ObjetPossede { entree: 5042, nombre: 2, durabilite: None, contenu: 0 }, ObjetPossede { entree: 118, nombre: 1, durabilite: None, contenu: 0 }], ..Personnage::vide() };
        assert_eq!(emballer(&mut perso, 0, 1).unwrap().iter().map(|(o, _)| *o).collect::<Vec<_>>(), vec![opcodes::SMSG_DESTROY_OBJECT, opcodes::SMSG_UPDATE_OBJECT, opcodes::SMSG_UPDATE_OBJECT]);
        assert_eq!((perso.sac[1].entree, perso.sac[1].contenu, perso.sac[0].nombre), (5043, 118, 1));
        assert_eq!(emballer(&mut perso, 0, 1), Err(INV_ERR_DEJA_EMBALLE));
        assert_eq!(emballer(&mut perso, 1, 0), Err(INV_ERR_PAS_UN_PAPIER));
        assert_eq!(ouvrir(&mut perso, 0), Err(INV_ERR_OBJET_INTROUVABLE), "un papier ne s'ouvre pas");
        assert_eq!(ouvrir(&mut perso, 1).unwrap().len(), 2);
        assert_eq!((perso.sac[1].entree, perso.sac[1].contenu), (118, 0));
        assert_eq!(case_du_client(255, 24), Some(1));
        assert_eq!(case_du_client(19, 0), None);
    }

    #[test]
    fn les_munitions_doivent_etre_dans_le_sac() {
        let mut perso = Personnage { guid: 7, sac: vec![ObjetPossede { entree: 2512, nombre: 20, durabilite: None, contenu: 0 }], ..Personnage::vide() };
        let mut gabarits = HashMap::new();
        gabarits.insert(2512, GabaritDItem { entree: 2512, classe: 6, ..GabaritDItem::default() });
        assert_eq!(choisir_les_munitions(&mut perso, 2516, &gabarits), Err(INV_ERR_OBJET_INTROUVABLE));
        assert_eq!(choisir_les_munitions(&mut perso, 2512, &gabarits).unwrap()[0].0, opcodes::SMSG_UPDATE_OBJECT);
        assert_eq!(perso.munitions, 2512);
        assert!(choisir_les_munitions(&mut perso, 0, &gabarits).is_ok());
        assert_eq!(perso.munitions, 0);
    }
}

#[cfg(test)]
mod tests_tsk994 {
    use super::*;

    fn gabarit(entree: u32, classe: u32, prix_de_vente: u32) -> GabaritDItem {
        GabaritDItem { entree, classe, prix_de_vente, ..GabaritDItem::default() }
    }

    #[test]
    fn la_vente_paie_et_vide_la_case_qui_est_reprise_ensuite() {
        let mut perso = Personnage { guid: 7, sac: vec![ObjetPossede { entree: 2092, nombre: 1, durabilite: None, contenu: 0 }, ObjetPossede { entree: 159, nombre: 5, durabilite: None, contenu: 0 }], ..Personnage::vide() };
        let gabarits: HashMap<u32, GabaritDItem> = [(2092, gabarit(2092, 2, 35)), (159, gabarit(159, 0, 1))].into_iter().collect();
        let guid_dague = guid_d_objet_du_sac(&perso, 0);
        assert_eq!(case_du_guid(&perso, guid_dague), Some(0));
        assert_eq!(case_du_guid(&perso, guid_dague | 0x40), None);
        let (resultat, envois) = vendre(&mut perso, 0xF130_0000_0001, guid_dague, 0, &gabarits);
        assert_eq!(resultat, quest3d_net::world::inventaire::VENTE_OK);
        assert_eq!(perso.argent, 35);
        assert_eq!(perso.sac[0].entree, 0);
        assert_eq!(envois.iter().map(|(o, _)| *o).collect::<Vec<_>>(), vec![opcodes::SMSG_SELL_ITEM, opcodes::SMSG_DESTROY_OBJECT, opcodes::SMSG_UPDATE_OBJECT]);
        // Deux eaux vendues sur cinq : la pile diminue.
        let guid_eau = guid_d_objet_du_sac(&perso, 1);
        let (resultat, envois) = vendre(&mut perso, 1, guid_eau, 2, &gabarits);
        assert_eq!((resultat, perso.argent, perso.sac[1].nombre, envois.len()), (0, 37, 3, 3));
        // La case videe est reprise par le prochain objet range.
        assert_eq!(ranger(&mut perso, 25, 1, 1), Some((0, true, 1)));
        let (resultat, _) = vendre(&mut perso, 1, 0x4000_0000_0000_0099, 0, &gabarits);
        assert_eq!(resultat, quest3d_net::world::inventaire::VENTE_OBJET_INTROUVABLE);
    }

    #[test]
    fn utiliser_une_potion_lance_la_recharge_et_la_consomme() {
        let mut perso = Personnage { guid: 7, sac: vec![ObjetPossede { entree: 118, nombre: 2, durabilite: None, contenu: 0 }], ..Personnage::vide() };
        let gabarits: HashMap<u32, GabaritDItem> = [(118, gabarit(118, 0, 1))].into_iter().collect();
        let guid = guid_d_objet_du_sac(&perso, 0);
        let envois = utiliser(&mut perso, guid, 439, &gabarits);
        assert_eq!(envois.iter().map(|(o, _)| *o).collect::<Vec<_>>(), vec![opcodes::SMSG_ITEM_COOLDOWN, opcodes::SMSG_SPELL_COOLDOWN, opcodes::SMSG_UPDATE_OBJECT]);
        assert_eq!(perso.sac[0].nombre, 1);
        let envois = utiliser(&mut perso, guid, 439, &gabarits);
        assert_eq!(envois.last().map(|(o, _)| *o), Some(opcodes::SMSG_UPDATE_OBJECT));
        assert!(perso.sac.is_empty());
        assert!(utiliser(&mut perso, guid, 439, &gabarits).is_empty());
    }
}
