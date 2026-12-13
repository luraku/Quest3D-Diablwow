//! TSK-1082 : banque du serveur local.
//!
//! Cases du sac a dos 0 (`INVENTORY_SLOT_BAG_0` = 255) comme les numerote le client 3.3.5a :
//! 23..38 sac a dos, 39..66 les 28 cases de banque, 67..73 les 7 emplacements de sac de banque.
//! L'achat d'un emplacement (`CMSG_BUY_BANK_SLOT`) suit `WorldSession::HandleBuyBankSlotOpcode`
//! d'AzerothCore : prix de `BankBagSlotPrices.dbc` (ligne `achetes + 1`), octet 2 de
//! `PLAYER_BYTES_2`, argent retire, `SMSG_BUY_BANK_SLOT_RESULT`.
//!
//! Limite : un sac pose dans un emplacement de banque est garde comme objet, son contenu n'est pas
//! gere (le serveur local n'a pas de conteneurs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;

use crate::base::GabaritDItem;
use crate::personnages::{ObjetPossede, Personnage, EMPLACEMENTS_DU_SAC};
use crate::peuplement::{champs, paquet_de_valeurs, Champs};
use crate::quetes::Envoi;

pub const PREMIERE_CASE_DU_SAC: u8 = 23;
pub const PREMIERE_CASE_DE_BANQUE: u8 = 39;
pub const CASES_DE_BANQUE: usize = 28;
pub const PREMIER_SAC_DE_BANQUE: u8 = 67;
pub const SACS_DE_BANQUE: usize = 7;

/// `BankBagSlotResult` d'AzerothCore.
pub const ERR_BANKSLOT_FAILED_TOO_MANY: u32 = 0;
pub const ERR_BANKSLOT_INSUFFICIENT_FUNDS: u32 = 1;
pub const ERR_BANKSLOT_NOTBANKER: u32 = 2;
pub const ERR_BANKSLOT_OK: u32 = 3;

/// `InventoryResult` 3.3.5a (TrinityCore/AzerothCore `Item.h`).
pub const EQUIP_ERR_ITEM_DOESNT_GO_TO_SLOT: u8 = 3;
pub const EQUIP_ERR_SLOT_IS_EMPTY: u8 = 22;
pub const EQUIP_ERR_NOT_A_BAG: u8 = 30;
pub const EQUIP_ERR_MUST_PURCHASE_THAT_BAG_SLOT: u8 = 34;
pub const EQUIP_ERR_INVENTORY_FULL: u8 = 50;
pub const EQUIP_ERR_BANK_FULL: u8 = 51;

/// Classe d'objet « conteneur » (`item_template.class` 1).
const CLASSE_CONTENEUR: u32 = 1;

/// Bas du GUID des objets de banque : au-dela du sac (1..16) et du rachat (0x40..0x4B).
const BAS_DE_BANQUE: u64 = 0x80;

/// `BankBagSlotPrices.dbc` (0 ID, 1 Cost) : `prix[i]` est le prix de l'emplacement `i + 1`.
pub fn lire_les_prix(dbc: &[u8]) -> Option<Vec<u32>> {
    let t = quest3d_formats::dbc::DbcTable::parse(dbc).ok()?;
    if t.field_count < 2 {
        return None;
    }
    let mut lignes: Vec<(u32, u32)> = (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).map(|r| (r.get_u32(0), r.get_u32(1))).collect();
    lignes.sort_unstable();
    let mut prix = Vec::new();
    for (id, cout) in lignes {
        if id as usize != prix.len() + 1 {
            break; // un trou : les emplacements suivants ne s'achetent pas
        }
        prix.push(cout);
    }
    Some(prix)
}

/// Lit les prix dans le client dont `data` est le dossier `Data` (ou son parent).
pub fn prix_depuis_le_client(data: &Path) -> Result<Vec<u32>, String> {
    let data: PathBuf = if data.join("Data").is_dir() { data.join("Data") } else { data.to_path_buf() };
    let langue = quest3d_mpq::langue_du_client(&data);
    let set = quest3d_mpq::MpqSet::open_without_backups(&data, &[data.join(&langue)]).map_err(|e| format!("archives de {} : {e}", data.display()))?;
    let octets = set.read("DBFilesClient\\BankBagSlotPrices.dbc").ok_or("BankBagSlotPrices.dbc absent des archives")?;
    lire_les_prix(&octets).ok_or_else(|| "BankBagSlotPrices.dbc illisible".to_string())
}

/// `PLAYER_BYTES_2` : pilosite (octet 0) et emplacements de banque achetes (octet 2).
pub fn octets_2_du_joueur(perso: &Personnage) -> u32 {
    perso.pilosite as u32 | (perso.sacs_de_banque_achetes as u32) << 16
}

fn resultat(code: u32) -> Envoi {
    (opcodes::SMSG_BUY_BANK_SLOT_RESULT, code.to_le_bytes().to_vec())
}

/// `CMSG_BUY_BANK_SLOT` : rend le resultat et les paquets (valeurs du joueur puis resultat).
pub fn acheter_un_emplacement(perso: &mut Personnage, prix: &[u32], banquier: bool) -> (u32, Vec<Envoi>) {
    if !banquier {
        return (ERR_BANKSLOT_NOTBANKER, vec![resultat(ERR_BANKSLOT_NOTBANKER)]);
    }
    let suivant = perso.sacs_de_banque_achetes as usize + 1;
    let Some(&cout) = prix.get(suivant - 1).filter(|_| suivant <= SACS_DE_BANQUE) else {
        return (ERR_BANKSLOT_FAILED_TOO_MANY, vec![resultat(ERR_BANKSLOT_FAILED_TOO_MANY)]);
    };
    if perso.argent < cout {
        return (ERR_BANKSLOT_INSUFFICIENT_FUNDS, vec![resultat(ERR_BANKSLOT_INSUFFICIENT_FUNDS)]);
    }
    perso.sacs_de_banque_achetes = suivant as u8;
    perso.argent -= cout;
    let mut c = Champs::nouveau();
    c.poser(champs::PLAYER_BYTES_2, octets_2_du_joueur(perso));
    c.poser(champs::PLAYER_FIELD_COINAGE, perso.argent);
    (ERR_BANKSLOT_OK, vec![(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &c)), resultat(ERR_BANKSLOT_OK)])
}

/// Une case du sac 255 geree par le serveur local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lieu {
    Sac(usize),
    Banque(usize),
    SacDeBanque(usize),
}

impl Lieu {
    pub fn de_la_case(case: u8) -> Option<Self> {
        let c = case as usize;
        let (s, b, sb) = (PREMIERE_CASE_DU_SAC as usize, PREMIERE_CASE_DE_BANQUE as usize, PREMIER_SAC_DE_BANQUE as usize);
        match c {
            _ if (s..s + EMPLACEMENTS_DU_SAC).contains(&c) => Some(Lieu::Sac(c - s)),
            _ if (b..b + CASES_DE_BANQUE).contains(&c) => Some(Lieu::Banque(c - b)),
            _ if (sb..sb + SACS_DE_BANQUE).contains(&c) => Some(Lieu::SacDeBanque(c - sb)),
            _ => None,
        }
    }

    pub fn case(self) -> u8 {
        match self {
            Lieu::Sac(i) => PREMIERE_CASE_DU_SAC + i as u8,
            Lieu::Banque(i) => PREMIERE_CASE_DE_BANQUE + i as u8,
            Lieu::SacDeBanque(i) => PREMIER_SAC_DE_BANQUE + i as u8,
        }
    }

    /// `PLAYER_FIELD_INV_SLOT_HEAD + 2 * case` (le sac a dos commence a `PACK_SLOT_1`, case 23).
    pub fn champ(self) -> u32 {
        champs::PLAYER_FIELD_PACK_SLOT_1 + 2 * (self.case() as u32 - PREMIERE_CASE_DU_SAC as u32)
    }

    pub fn guid(self, perso: &Personnage) -> u64 {
        match self {
            Lieu::Sac(i) => crate::objets::guid_d_objet_du_sac(perso, i),
            Lieu::Banque(i) => crate::objets::GUID_HAUT_D_OBJET | ((perso.guid & 0xFFFF_FFFF) << 8) | (BAS_DE_BANQUE + i as u64),
            Lieu::SacDeBanque(i) => crate::objets::GUID_HAUT_D_OBJET | ((perso.guid & 0xFFFF_FFFF) << 8) | (BAS_DE_BANQUE + (CASES_DE_BANQUE + i) as u64),
        }
    }
}

fn liste(perso: &mut Personnage, lieu: Lieu) -> (&mut Vec<ObjetPossede>, usize) {
    match lieu {
        Lieu::Sac(i) => (&mut perso.sac, i),
        Lieu::Banque(i) => (&mut perso.banque, i),
        Lieu::SacDeBanque(i) => (&mut perso.sacs_de_banque, i),
    }
}

pub fn objet(perso: &Personnage, lieu: Lieu) -> Option<&ObjetPossede> {
    let (l, i) = match lieu {
        Lieu::Sac(i) => (&perso.sac, i),
        Lieu::Banque(i) => (&perso.banque, i),
        Lieu::SacDeBanque(i) => (&perso.sacs_de_banque, i),
    };
    l.get(i).filter(|o| o.entree != 0)
}

const VIDE: ObjetPossede = ObjetPossede { entree: 0, nombre: 0, durabilite: None, contenu: 0 };

fn poser(perso: &mut Personnage, lieu: Lieu, o: ObjetPossede) {
    let (l, i) = liste(perso, lieu);
    if l.len() <= i {
        l.resize(i + 1, VIDE);
    }
    l[i] = o;
}

/// Toutes les cases de banque et sacs de banque occupes (connexion).
pub fn lieux_de_banque_occupes(perso: &Personnage) -> Vec<Lieu> {
    (0..CASES_DE_BANQUE).map(Lieu::Banque).chain((0..SACS_DE_BANQUE).map(Lieu::SacDeBanque)).filter(|l| objet(perso, *l).is_some()).collect()
}

/// Bloc CREATE_OBJECT d'un objet de banque (ajoute au paquet en cours).
pub fn ecrire_l_objet(p: &mut Packet, perso: &Personnage, lieu: Lieu, durabilite_max: u32) {
    if let Some(o) = objet(perso, lieu) {
        crate::objets::ecrire_un_objet(p, perso, lieu.guid(perso), o.entree, o.nombre, o.durabilite.unwrap_or(durabilite_max).min(durabilite_max), durabilite_max);
    }
}

/// Les cases de banque occupees du joueur (`PLAYER_FIELD_BANK_SLOT_1`, `BANKBAG_SLOT_1`).
pub fn poser_la_banque(c: &mut Champs, perso: &Personnage) {
    for lieu in lieux_de_banque_occupes(perso) {
        let guid = lieu.guid(perso);
        c.poser(lieu.champ(), guid as u32);
        c.poser(lieu.champ() + 1, (guid >> 32) as u32);
    }
}

/// Deplace (ou echange, ou empile) l'objet de la case `de` vers la case `vers` du sac 255.
/// Rend les paquets : destructions, creations aux nouveaux GUID, cases du joueur.
pub fn deplacer(perso: &mut Personnage, de: u8, vers: u8, gabarits: &HashMap<u32, GabaritDItem>) -> Result<Vec<Envoi>, u8> {
    let (Some(a), Some(b)) = (Lieu::de_la_case(de), Lieu::de_la_case(vers)) else {
        return Err(EQUIP_ERR_ITEM_DOESNT_GO_TO_SLOT);
    };
    if a == b {
        return Ok(Vec::new());
    }
    let source = objet(perso, a).cloned().ok_or(EQUIP_ERR_SLOT_IS_EMPTY)?;
    let cible = objet(perso, b).cloned();
    for (lieu, o) in [(b, Some(&source)), (a, cible.as_ref())] {
        let Lieu::SacDeBanque(i) = lieu else { continue };
        if i >= perso.sacs_de_banque_achetes as usize {
            return Err(EQUIP_ERR_MUST_PURCHASE_THAT_BAG_SLOT);
        }
        if let Some(o) = o {
            if gabarits.get(&o.entree).is_some_and(|g| g.classe != CLASSE_CONTENEUR) {
                return Err(EQUIP_ERR_NOT_A_BAG);
            }
        }
    }
    let mut envois = Vec::new();
    for lieu in [a, b] {
        if objet(perso, lieu).is_some() {
            let mut p = Packet::new(0);
            p.write_u64(lieu.guid(perso));
            p.write_u8(0);
            envois.push((opcodes::SMSG_DESTROY_OBJECT, p.data));
        }
    }
    let empilable = gabarits.get(&source.entree).map_or(1, |g| g.empilable.max(1));
    match cible {
        // Meme objet empilable : la pile cible se remplit, le reste demeure a la source.
        Some(c) if c.entree == source.entree && empilable > 1 && c.contenu == 0 && source.contenu == 0 => {
            let place = empilable.saturating_sub(c.nombre);
            let pris = place.min(source.nombre);
            poser(perso, b, ObjetPossede { nombre: c.nombre + pris, ..c });
            let reste = source.nombre - pris;
            poser(perso, a, if reste > 0 { ObjetPossede { nombre: reste, ..source } } else { VIDE });
        }
        c => {
            poser(perso, b, source);
            poser(perso, a, c.unwrap_or(VIDE));
        }
    }
    let mut champs_du_joueur = Champs::nouveau();
    for lieu in [a, b] {
        if let Some(o) = objet(perso, lieu) {
            let max = gabarits.get(&o.entree).map_or(0, |g| g.durabilite);
            let mut p = Packet::new(0);
            p.write_u32(1);
            crate::objets::ecrire_un_objet(&mut p, perso, lieu.guid(perso), o.entree, o.nombre, o.durabilite.unwrap_or(max).min(max), max);
            envois.push((opcodes::SMSG_UPDATE_OBJECT, p.data));
            let guid = lieu.guid(perso);
            champs_du_joueur.poser(lieu.champ(), guid as u32);
            champs_du_joueur.poser(lieu.champ() + 1, (guid >> 32) as u32);
        } else {
            champs_du_joueur.poser(lieu.champ(), 0);
            champs_du_joueur.poser(lieu.champ() + 1, 0);
        }
    }
    envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(perso.guid, &champs_du_joueur)));
    Ok(envois)
}

/// `CMSG_AUTOBANK_ITEM` : de la case `de` (sac a dos) vers la premiere case de banque libre.
pub fn deposer(perso: &mut Personnage, de: u8, gabarits: &HashMap<u32, GabaritDItem>) -> Result<Vec<Envoi>, u8> {
    if !matches!(Lieu::de_la_case(de), Some(Lieu::Sac(_))) {
        return Err(EQUIP_ERR_ITEM_DOESNT_GO_TO_SLOT);
    }
    let libre = (0..CASES_DE_BANQUE).map(Lieu::Banque).find(|l| objet(perso, *l).is_none()).ok_or(EQUIP_ERR_BANK_FULL)?;
    deplacer(perso, de, libre.case(), gabarits)
}

/// `CMSG_AUTOSTORE_BANK_ITEM` : de la banque `de` vers la premiere case libre du sac a dos.
pub fn retirer(perso: &mut Personnage, de: u8, gabarits: &HashMap<u32, GabaritDItem>) -> Result<Vec<Envoi>, u8> {
    if !matches!(Lieu::de_la_case(de), Some(Lieu::Banque(_) | Lieu::SacDeBanque(_))) {
        return Err(EQUIP_ERR_ITEM_DOESNT_GO_TO_SLOT);
    }
    let libre = (0..EMPLACEMENTS_DU_SAC).map(Lieu::Sac).find(|l| objet(perso, *l).is_none()).ok_or(EQUIP_ERR_INVENTORY_FULL)?;
    deplacer(perso, de, libre.case(), gabarits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};

    fn perso(argent: u32) -> Personnage {
        Personnage { guid: 7, argent, pilosite: 2, ..Personnage::vide() }
    }

    const PRIX: [u32; 7] = [1000, 7500, 25000, 100000, 250000, 250000, 250000];

    /// TSK-1082 : achat dans l'ordre, prix de la ligne suivante, argent retire, octet 2 de
    /// `PLAYER_BYTES_2` ; pas assez d'argent, pas banquier, plus d'emplacement.
    #[test]
    fn tsk1082_l_achat_d_un_emplacement_suit_azerothcore() {
        let mut p = perso(9000);
        assert_eq!(acheter_un_emplacement(&mut p, &PRIX, false).0, ERR_BANKSLOT_NOTBANKER);
        let (code, envois) = acheter_un_emplacement(&mut p, &PRIX, true);
        assert_eq!(code, ERR_BANKSLOT_OK);
        assert_eq!((p.sacs_de_banque_achetes, p.argent), (1, 8000));
        assert_eq!(envois.last().unwrap(), &(opcodes::SMSG_BUY_BANK_SLOT_RESULT, ERR_BANKSLOT_OK.to_le_bytes().to_vec()));
        let blocs = parse_update_object(Packet::with_data(opcodes::SMSG_UPDATE_OBJECT, envois[0].1.clone()));
        match &blocs[0] {
            ObjectUpdate::Values { fields, .. } => assert_eq!(fields.coinage, Some(8000)),
            autre => panic!("{autre:?}"),
        }
        assert_eq!(octets_2_du_joueur(&p), 2 | 1 << 16);
        let (code, _) = acheter_un_emplacement(&mut p, &PRIX, true);
        assert_eq!(code, ERR_BANKSLOT_OK);
        assert_eq!((p.sacs_de_banque_achetes, p.argent), (2, 500));
        assert_eq!(acheter_un_emplacement(&mut p, &PRIX, true).0, ERR_BANKSLOT_INSUFFICIENT_FUNDS);
        assert_eq!(p.sacs_de_banque_achetes, 2);
        let mut riche = Personnage { sacs_de_banque_achetes: 7, ..perso(u32::MAX) };
        assert_eq!(acheter_un_emplacement(&mut riche, &PRIX, true).0, ERR_BANKSLOT_FAILED_TOO_MANY);
        assert_eq!(acheter_un_emplacement(&mut perso(u32::MAX), &[], true).0, ERR_BANKSLOT_FAILED_TOO_MANY, "table absente");
    }

    /// TSK-1082 : sac -> banque (39..66), banque -> sac, empilement, sac de banque non achete,
    /// et la banque survit a l'aller-retour JSON du personnage.
    #[test]
    fn tsk1082_les_cases_de_banque_se_remplissent_et_se_sauvent() {
        let mut g = HashMap::new();
        let pain = GabaritDItem {
            entree: 117,
            empilable: 20,
            ..Default::default()
        };
        g.insert(117, pain);
        let mut p = perso(0);
        p.sac = vec![ObjetPossede { entree: 117, nombre: 5, durabilite: None, contenu: 0 }, ObjetPossede { entree: 117, nombre: 18, durabilite: None, contenu: 0 }];
        let envois = deposer(&mut p, 23, &g).expect("depot");
        assert_eq!(objet(&p, Lieu::Banque(0)).map(|o| o.nombre), Some(5));
        assert!(objet(&p, Lieu::Sac(0)).is_none());
        assert_eq!(envois[0].0, opcodes::SMSG_DESTROY_OBJECT);
        // Le dernier paquet pose PLAYER_FIELD_BANK_SLOT_1 (case 39) au GUID de la banque.
        let mut c = Champs::nouveau();
        poser_la_banque(&mut c, &p);
        assert_eq!(Lieu::Banque(0).champ(), champs::PLAYER_FIELD_PACK_SLOT_1 + 32);
        assert_eq!(Lieu::SacDeBanque(0).champ(), champs::PLAYER_FIELD_PACK_SLOT_1 + 32 + 56);
        // Empilement : 18 + 5 dans une pile de 20 -> 20 en banque, 3 restent au sac.
        deplacer(&mut p, 24, 39, &g).expect("empilement");
        assert_eq!(objet(&p, Lieu::Banque(0)).map(|o| o.nombre), Some(20));
        assert_eq!(objet(&p, Lieu::Sac(1)).map(|o| o.nombre), Some(3));
        // Sac de banque non achete.
        assert_eq!(deplacer(&mut p, 24, 67, &g), Err(EQUIP_ERR_MUST_PURCHASE_THAT_BAG_SLOT));
        p.sacs_de_banque_achetes = 1;
        assert_eq!(deplacer(&mut p, 24, 67, &g), Err(EQUIP_ERR_NOT_A_BAG));
        // Retrait vers la premiere case libre du sac (0).
        retirer(&mut p, 39, &g).expect("retrait");
        assert_eq!(objet(&p, Lieu::Sac(0)).map(|o| o.nombre), Some(20));
        deposer(&mut p, 23, &g).unwrap();
        // Les GUID de banque ne recouvrent ni le sac ni le rachat.
        let guids: std::collections::HashSet<u64> = (0..16).map(|i| Lieu::Sac(i).guid(&p)).chain((0..28).map(|i| Lieu::Banque(i).guid(&p))).chain((0..7).map(|i| Lieu::SacDeBanque(i).guid(&p))).chain((0..12).map(|i| crate::objets::guid_de_rachat(&p, i))).collect();
        assert_eq!(guids.len(), 16 + 28 + 7 + 12);
        // Persistance JSON.
        let json = serde_json::to_string(&p).unwrap();
        let relu: Personnage = serde_json::from_str(&json).unwrap();
        assert_eq!(relu.banque, p.banque);
        assert_eq!(relu.sacs_de_banque_achetes, 1);
        assert_eq!(lieux_de_banque_occupes(&relu), vec![Lieu::Banque(0)]);
        // Une ancienne sauvegarde sans banque se relit.
        let ancien: serde_json::Value = serde_json::to_value(Personnage::vide()).unwrap();
        let mut ancien = ancien.as_object().unwrap().clone();
        ancien.remove("banque");
        ancien.remove("sacs_de_banque");
        ancien.remove("sacs_de_banque_achetes");
        let relu: Personnage = serde_json::from_value(serde_json::Value::Object(ancien)).unwrap();
        assert!(relu.banque.is_empty() && relu.sacs_de_banque_achetes == 0);
    }

    /// TSK-1082 : les vrais prix de `BankBagSlotPrices.dbc` (si le client est monte).
    #[test]
    fn tsk1082_les_prix_viennent_du_client() {
        let Some(d) = std::env::var_os("QUEST3D_MPQ_CLIENT").map(PathBuf::from).filter(|d| d.is_dir()) else {
            eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
            return;
        };
        let prix = prix_depuis_le_client(&d).expect("prix");
        eprintln!("BankBagSlotPrices : {prix:?}");
        assert!(prix.len() >= SACS_DE_BANQUE, "{prix:?}");
        assert!(prix[0] > 0 && prix.windows(2).all(|w| w[0] <= w[1]), "{prix:?}");
    }
}
