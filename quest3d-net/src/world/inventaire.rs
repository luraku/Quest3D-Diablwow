//! TSK-994 -- objets : recharges d'objet, durees, enchantements temporaires, journal
//! d'enchantement, remboursement, durabilite perdue a la mort, competences d'armes, nom d'objet,
//! conteneur ouvert, butin (liste, case changee, notification), ventes en attente, formateur,
//! achat et vente chez un marchand.
//!
//! Formats AzerothCore 3.3.5 (`Player::SendItemDurations`, `Item::SendTimeUpdate`,
//! `Player::SendEnchantmentLog`, `Player::SendRefundInfo`, `Player::RefundItem`,
//! `Player::SendDurabilityLoss`, `Player::SendProficiency`, `WorldSession::HandleItemNameQueryOpcode`,
//! `WorldSession::SendListInventory`, `HandleBuyItemInSlotOpcode`, `HandleSellItemOpcode`...).

use crate::packet::Packet;
use crate::world::opcodes;

/// `SMSG_SELL_ITEM` : resultats (`SellResult`).
pub const VENTE_OK: u8 = 0;
pub const VENTE_OBJET_INTROUVABLE: u8 = 1;
pub const VENTE_IMPOSSIBLE: u8 = 2;
pub const VENTE_MARCHAND_INTROUVABLE: u8 = 3;
pub const VENTE_PAS_ASSEZ_D_ARGENT: u8 = 4;
pub const VENTE_PAS_VOTRE_OBJET: u8 = 5;
pub const VENTE_LIE: u8 = 6;
/// `SMSG_TRAINER_BUY_FAILED` : raisons.
pub const FORMATEUR_PAS_ASSEZ_D_ARGENT: u32 = 0;
pub const FORMATEUR_PAS_ASSEZ_DE_COMPETENCE: u32 = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct Remboursement {
    pub guid: u64,
    pub argent: u32,
    pub honneur: u32,
    pub arene: u32,
    /// Objets rendus `(entree, nombre)` (cinq au plus, les vides omis).
    pub objets: Vec<(u32, u32)>,
    /// Secondes restantes avant la fin du remboursement (infos seulement).
    pub secondes: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementInventaire {
    /// `SMSG_ITEM_COOLDOWN` : l'objet a lance son sort, sa recharge commence.
    RechargeDObjet { guid: u64, sort: u32 },
    /// `SMSG_ITEM_TIME_UPDATE` : secondes restantes d'un objet a duree.
    DureeDObjet { guid: u64, secondes: u32 },
    /// `SMSG_ITEM_ENCHANT_TIME_UPDATE` : secondes restantes d'un enchantement temporaire.
    DureeDEnchantement { objet: u64, emplacement: u32, secondes: u32, joueur: u64 },
    /// `SMSG_ENCHANTMENTLOG` : qui a enchante quel objet avec quel enchantement.
    JournalDEnchantement { cible: u64, lanceur: u64, objet: u32, enchantement: u32 },
    /// `SMSG_ITEM_REFUND_INFO_RESPONSE`.
    InfosDeRemboursement(Remboursement),
    /// `SMSG_ITEM_REFUND_RESULT` : `erreur` 0 = rembourse (avec le detail), sinon refus.
    ResultatDeRemboursement { guid: u64, erreur: u8, detail: Option<Remboursement> },
    /// `SMSG_DURABILITY_DAMAGE_DEATH` : pour cent de durabilite perdu (10 par defaut).
    PerteDeDurabilite(u32),
    /// `SMSG_SET_PROFICIENCY` : classe d'objet (2 armes, 4 armures) et masque de sous-classes.
    Competence { classe: u8, masque: u32 },
    /// `SMSG_ITEM_NAME_QUERY_RESPONSE`.
    NomDObjet { entree: u32, nom: String, type_d_inventaire: u32 },
    /// `SMSG_OPEN_CONTAINER` : GUID du conteneur a ouvrir.
    OuvrirConteneur(u64),
    /// `SMSG_LOOT_ITEM_NOTIFY`.
    ButinNotifie { entree: u32 },
    /// `SMSG_LOOT_SLOT_CHANGED` : une case du butin change.
    CaseDeButinChangee { case: u8, entree: u32, nombre: u32, modele: u32, genre: u8 },
    /// `SMSG_LOOT_LIST` : maitre du butin et pilleur designe d'un cadavre (0 = personne).
    ListeDeButin { cadavre: u64, maitre: u64, pilleur: u64 },
    /// `SMSG_DYNAMIC_DROP_ROLL_RESULT`.
    JetDynamique,
    /// `SMSG_AUCTION_LIST_PENDING_SALES` : ventes `(objet, vendeur, argent, heures)`.
    VentesEnAttente(Vec<(String, String, u32, f32)>),
    /// `SMSG_TRAINER_BUY_SUCCEEDED` / `_FAILED`.
    FormateurAchat { formateur: u64, sort: u32 },
    FormateurEchec { formateur: u64, sort: u32, raison: u32 },
    /// `SMSG_BUY_ITEM` : marchand, case 1.. du catalogue, stock restant (-1 illimite), nombre achete.
    Achat { marchand: u64, case: u32, stock: i32, nombre: u32 },
    /// `SMSG_SELL_ITEM` : marchand, objet vendu, resultat `VENTE_*`.
    Vente { marchand: u64, objet: u64, resultat: u8 },
}

pub const OPCODES_INVENTAIRE: &[u16] = &[
    opcodes::SMSG_ITEM_COOLDOWN,
    opcodes::SMSG_ITEM_TIME_UPDATE,
    opcodes::SMSG_ITEM_ENCHANT_TIME_UPDATE,
    opcodes::SMSG_ENCHANTMENTLOG,
    opcodes::SMSG_ITEM_REFUND_INFO_RESPONSE,
    opcodes::SMSG_ITEM_REFUND_RESULT,
    opcodes::SMSG_DURABILITY_DAMAGE_DEATH,
    opcodes::SMSG_SET_PROFICIENCY,
    opcodes::SMSG_ITEM_NAME_QUERY_RESPONSE,
    opcodes::SMSG_OPEN_CONTAINER,
    opcodes::SMSG_LOOT_ITEM_NOTIFY,
    opcodes::SMSG_LOOT_SLOT_CHANGED,
    opcodes::SMSG_LOOT_LIST,
    opcodes::SMSG_DYNAMIC_DROP_ROLL_RESULT,
    opcodes::SMSG_AUCTION_LIST_PENDING_SALES,
    opcodes::SMSG_TRAINER_BUY_SUCCEEDED,
    opcodes::SMSG_TRAINER_BUY_FAILED,
    opcodes::SMSG_BUY_ITEM,
    opcodes::SMSG_SELL_ITEM,
];

fn lire_remboursement(p: &mut Packet, guid: u64) -> Option<Remboursement> {
    if !p.has_remaining(12 + 40 + 4) {
        return None;
    }
    let argent = p.read_u32();
    let honneur = p.read_u32();
    let arene = p.read_u32();
    let mut objets = Vec::new();
    for _ in 0..5 {
        let (entree, nombre) = (p.read_u32(), p.read_u32());
        if entree != 0 {
            objets.push((entree, nombre));
        }
    }
    let secondes = p.read_u32();
    Some(Remboursement { guid, argent, honneur, arene, objets, secondes })
}

pub fn parse_inventaire(opcode: u16, mut p: Packet) -> Option<EvenementInventaire> {
    use EvenementInventaire as E;
    Some(match opcode {
        opcodes::SMSG_ITEM_COOLDOWN => {
            if !p.has_remaining(12) {
                return None;
            }
            E::RechargeDObjet { guid: p.read_u64(), sort: p.read_u32() }
        }
        opcodes::SMSG_ITEM_TIME_UPDATE => {
            if !p.has_remaining(12) {
                return None;
            }
            E::DureeDObjet { guid: p.read_u64(), secondes: p.read_u32() }
        }
        opcodes::SMSG_ITEM_ENCHANT_TIME_UPDATE => {
            if !p.has_remaining(24) {
                return None;
            }
            E::DureeDEnchantement { objet: p.read_u64(), emplacement: p.read_u32(), secondes: p.read_u32(), joueur: p.read_u64() }
        }
        opcodes::SMSG_ENCHANTMENTLOG => {
            if !p.has_remaining(24) {
                return None;
            }
            E::JournalDEnchantement { cible: p.read_u64(), lanceur: p.read_u64(), objet: p.read_u32(), enchantement: p.read_u32() }
        }
        opcodes::SMSG_ITEM_REFUND_INFO_RESPONSE => {
            if !p.has_remaining(8) {
                return None;
            }
            let guid = p.read_u64();
            E::InfosDeRemboursement(lire_remboursement(&mut p, guid)?)
        }
        opcodes::SMSG_ITEM_REFUND_RESULT => {
            if !p.has_remaining(9) {
                return None;
            }
            let guid = p.read_u64();
            let erreur = p.read_u8();
            let detail = if erreur == 0 { lire_remboursement(&mut p, guid) } else { None };
            E::ResultatDeRemboursement { guid, erreur, detail }
        }
        opcodes::SMSG_DURABILITY_DAMAGE_DEATH => E::PerteDeDurabilite(if p.has_remaining(4) { p.read_u32() } else { 10 }),
        opcodes::SMSG_SET_PROFICIENCY => {
            if !p.has_remaining(5) {
                return None;
            }
            E::Competence { classe: p.read_u8(), masque: p.read_u32() }
        }
        opcodes::SMSG_ITEM_NAME_QUERY_RESPONSE => {
            if !p.has_remaining(5) {
                return None;
            }
            let entree = p.read_u32();
            let nom = p.read_string();
            E::NomDObjet { entree, nom, type_d_inventaire: if p.has_remaining(4) { p.read_u32() } else { 0 } }
        }
        opcodes::SMSG_OPEN_CONTAINER => {
            if !p.has_remaining(8) {
                return None;
            }
            E::OuvrirConteneur(p.read_u64())
        }
        opcodes::SMSG_LOOT_ITEM_NOTIFY => E::ButinNotifie { entree: if p.has_remaining(4) { p.read_u32() } else { 0 } },
        opcodes::SMSG_LOOT_SLOT_CHANGED => {
            if !p.has_remaining(1 + 4 + 4 + 4 + 4 + 4 + 1) {
                return None;
            }
            let case = p.read_u8();
            let entree = p.read_u32();
            let nombre = p.read_u32();
            let modele = p.read_u32();
            let _suffixe = p.read_u32();
            let _propriete = p.read_u32();
            E::CaseDeButinChangee { case, entree, nombre, modele, genre: p.read_u8() }
        }
        opcodes::SMSG_LOOT_LIST => {
            if !p.has_remaining(8 + 2) {
                return None;
            }
            let cadavre = p.read_u64();
            let maitre = p.read_packed_guid();
            let pilleur = if p.has_remaining(1) { p.read_packed_guid() } else { 0 };
            E::ListeDeButin { cadavre, maitre, pilleur }
        }
        opcodes::SMSG_DYNAMIC_DROP_ROLL_RESULT => E::JetDynamique,
        opcodes::SMSG_AUCTION_LIST_PENDING_SALES => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut ventes = Vec::with_capacity(n.min(32));
            for _ in 0..n {
                if !p.has_remaining(2) {
                    break;
                }
                let objet = p.read_string();
                let vendeur = p.read_string();
                if !p.has_remaining(12) {
                    break;
                }
                let argent = p.read_u32();
                let _inconnu = p.read_u32();
                let heures = p.read_f32();
                ventes.push((objet, vendeur, argent, heures));
            }
            E::VentesEnAttente(ventes)
        }
        opcodes::SMSG_TRAINER_BUY_SUCCEEDED => {
            if !p.has_remaining(12) {
                return None;
            }
            E::FormateurAchat { formateur: p.read_u64(), sort: p.read_u32() }
        }
        opcodes::SMSG_TRAINER_BUY_FAILED => {
            if !p.has_remaining(16) {
                return None;
            }
            E::FormateurEchec { formateur: p.read_u64(), sort: p.read_u32(), raison: p.read_u32() }
        }
        opcodes::SMSG_BUY_ITEM => {
            if !p.has_remaining(20) {
                return None;
            }
            E::Achat { marchand: p.read_u64(), case: p.read_u32(), stock: p.read_u32() as i32, nombre: p.read_u32() }
        }
        opcodes::SMSG_SELL_ITEM => {
            if !p.has_remaining(17) {
                return None;
            }
            E::Vente { marchand: p.read_u64(), objet: p.read_u64(), resultat: p.read_u8() }
        }
        _ => return None,
    })
}

// Demandes du client.

/// `CMSG_ITEM_REFUND_INFO` : GUID de l'objet.
pub fn build_item_refund_info(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_ITEM_REFUND_INFO);
    p.write_u64(guid);
    p
}

/// `CMSG_ITEM_REFUND` : GUID de l'objet a rendre.
pub fn build_item_refund(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_ITEM_REFUND);
    p.write_u64(guid);
    p
}

/// `CMSG_ITEM_NAME_QUERY` : entree et GUID.
pub fn build_item_name_query(entree: u32, guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_ITEM_NAME_QUERY);
    p.write_u32(entree);
    p.write_u64(guid);
    p
}

/// `CMSG_ITEM_TEXT_QUERY` : GUID de l'objet (lettre, livre).
pub fn build_item_text_query(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_ITEM_TEXT_QUERY);
    p.write_u64(guid);
    p
}

/// `CMSG_GUILD_BANK_UPDATE_TAB` : banque, onglet 0.., nom, icone.
pub fn build_guild_bank_update_tab(banque: u64, onglet: u8, nom: &str, icone: &str) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GUILD_BANK_UPDATE_TAB);
    p.write_u64(banque);
    p.write_u8(onglet);
    p.write_string(nom);
    p.write_string(icone);
    p
}

/// `CMSG_AUCTION_LIST_PENDING_SALES` : vide.
pub fn build_auction_list_pending_sales() -> Packet {
    Packet::new(opcodes::CMSG_AUCTION_LIST_PENDING_SALES)
}

// Constructeurs pour le serveur local et les tests.

pub fn build_item_cooldown(guid: u64, sort: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ITEM_COOLDOWN);
    p.write_u64(guid);
    p.write_u32(sort);
    p
}

pub fn build_item_time_update(guid: u64, secondes: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ITEM_TIME_UPDATE);
    p.write_u64(guid);
    p.write_u32(secondes);
    p
}

pub fn build_item_enchant_time_update(objet: u64, emplacement: u32, secondes: u32, joueur: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ITEM_ENCHANT_TIME_UPDATE);
    p.write_u64(objet);
    p.write_u32(emplacement);
    p.write_u32(secondes);
    p.write_u64(joueur);
    p
}

pub fn build_enchantment_log(cible: u64, lanceur: u64, objet: u32, enchantement: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ENCHANTMENTLOG);
    p.write_u64(cible);
    p.write_u64(lanceur);
    p.write_u32(objet);
    p.write_u32(enchantement);
    p
}

fn ecrire_remboursement(p: &mut Packet, r: &Remboursement) {
    p.write_u32(r.argent);
    p.write_u32(r.honneur);
    p.write_u32(r.arene);
    for i in 0..5 {
        let (e, n) = r.objets.get(i).copied().unwrap_or((0, 0));
        p.write_u32(e);
        p.write_u32(n);
    }
    p.write_u32(r.secondes);
}

pub fn build_item_refund_info_response(r: &Remboursement) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ITEM_REFUND_INFO_RESPONSE);
    p.write_u64(r.guid);
    ecrire_remboursement(&mut p, r);
    p
}

pub fn build_item_refund_result(guid: u64, erreur: u8, detail: Option<&Remboursement>) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ITEM_REFUND_RESULT);
    p.write_u64(guid);
    p.write_u8(erreur);
    if let (0, Some(r)) = (erreur, detail) {
        ecrire_remboursement(&mut p, r);
    }
    p
}

pub fn build_durability_damage_death(pour_cent: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_DURABILITY_DAMAGE_DEATH);
    p.write_u32(pour_cent);
    p
}

pub fn build_set_proficiency(classe: u8, masque: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_SET_PROFICIENCY);
    p.write_u8(classe);
    p.write_u32(masque);
    p
}

pub fn build_item_name_query_response(entree: u32, nom: &str, type_d_inventaire: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_ITEM_NAME_QUERY_RESPONSE);
    p.write_u32(entree);
    p.write_string(nom);
    p.write_u32(type_d_inventaire);
    p
}

pub fn build_open_container(guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_OPEN_CONTAINER);
    p.write_u64(guid);
    p
}

pub fn build_loot_list(cadavre: u64, maitre: u64, pilleur: u64) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_LOOT_LIST);
    p.write_u64(cadavre);
    p.write_packed_guid(maitre);
    p.write_packed_guid(pilleur);
    p
}

pub fn build_auction_list_pending_sales_response(ventes: &[(&str, &str, u32, f32)]) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_AUCTION_LIST_PENDING_SALES);
    p.write_u32(ventes.len() as u32);
    for (objet, vendeur, argent, heures) in ventes {
        p.write_string(objet);
        p.write_string(vendeur);
        p.write_u32(*argent);
        p.write_u32(0);
        p.write_f32(*heures);
    }
    p
}

pub fn build_trainer_buy_succeeded(formateur: u64, sort: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_TRAINER_BUY_SUCCEEDED);
    p.write_u64(formateur);
    p.write_u32(sort);
    p
}

pub fn build_trainer_buy_failed(formateur: u64, sort: u32, raison: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_TRAINER_BUY_FAILED);
    p.write_u64(formateur);
    p.write_u32(sort);
    p.write_u32(raison);
    p
}

pub fn build_buy_item(marchand: u64, case: u32, stock: i32, nombre: u32) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_BUY_ITEM);
    p.write_u64(marchand);
    p.write_u32(case);
    p.write_u32(stock as u32);
    p.write_u32(nombre);
    p
}

pub fn build_sell_item_response(marchand: u64, objet: u64, resultat: u8) -> Packet {
    let mut p = Packet::new(opcodes::SMSG_SELL_ITEM);
    p.write_u64(marchand);
    p.write_u64(objet);
    p.write_u8(resultat);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relire(p: Packet) -> Option<EvenementInventaire> {
        parse_inventaire(p.opcode, p)
    }

    #[test]
    fn tsk994_les_evenements_d_objets_se_lisent() {
        use EvenementInventaire as E;
        assert_eq!(relire(build_item_cooldown(0x4000_0000_0000_0101, 439)), Some(E::RechargeDObjet { guid: 0x4000_0000_0000_0101, sort: 439 }));
        assert_eq!(relire(build_item_time_update(5, 3600)), Some(E::DureeDObjet { guid: 5, secondes: 3600 }));
        assert_eq!(relire(build_item_enchant_time_update(5, 1, 1800, 7)), Some(E::DureeDEnchantement { objet: 5, emplacement: 1, secondes: 1800, joueur: 7 }));
        assert_eq!(relire(build_enchantment_log(7, 7, 2092, 2504)), Some(E::JournalDEnchantement { cible: 7, lanceur: 7, objet: 2092, enchantement: 2504 }));
        let r = Remboursement { guid: 9, argent: 1234, honneur: 0, arene: 10, objets: vec![(29434, 2)], secondes: 7000 };
        assert_eq!(relire(build_item_refund_info_response(&r)), Some(E::InfosDeRemboursement(r.clone())));
        assert_eq!(relire(build_item_refund_result(9, 0, Some(&r))), Some(E::ResultatDeRemboursement { guid: 9, erreur: 0, detail: Some(r.clone()) }));
        assert_eq!(relire(build_item_refund_result(9, 10, None)), Some(E::ResultatDeRemboursement { guid: 9, erreur: 10, detail: None }));
        assert_eq!(relire(build_durability_damage_death(10)), Some(E::PerteDeDurabilite(10)));
        assert_eq!(relire(Packet::new(opcodes::SMSG_DURABILITY_DAMAGE_DEATH)), Some(E::PerteDeDurabilite(10)));
        assert_eq!(relire(build_set_proficiency(2, 0x1FF)), Some(E::Competence { classe: 2, masque: 0x1FF }));
        assert_eq!(relire(build_item_name_query_response(2092, "Dague usee", 13)), Some(E::NomDObjet { entree: 2092, nom: "Dague usee".into(), type_d_inventaire: 13 }));
        assert_eq!(relire(build_open_container(5)), Some(E::OuvrirConteneur(5)));
        assert_eq!(relire(build_loot_list(0xF130_0000_0001, 7, 0)), Some(E::ListeDeButin { cadavre: 0xF130_0000_0001, maitre: 7, pilleur: 0 }));
        assert_eq!(
            relire(build_auction_list_pending_sales_response(&[("Dague", "Alpha", 500, 1.5)])),
            Some(E::VentesEnAttente(vec![("Dague".into(), "Alpha".into(), 500, 1.5)]))
        );
        assert_eq!(relire(build_trainer_buy_succeeded(3, 100)), Some(E::FormateurAchat { formateur: 3, sort: 100 }));
        assert_eq!(relire(build_trainer_buy_failed(3, 100, 0)), Some(E::FormateurEchec { formateur: 3, sort: 100, raison: 0 }));
        assert_eq!(relire(build_buy_item(3, 1, -1, 5)), Some(E::Achat { marchand: 3, case: 1, stock: -1, nombre: 5 }));
        assert_eq!(relire(build_sell_item_response(3, 9, VENTE_OK)), Some(E::Vente { marchand: 3, objet: 9, resultat: 0 }));
        assert!(relire(Packet::new(opcodes::SMSG_BUY_ITEM)).is_none());
        assert_eq!(build_item_refund(9).data, 9u64.to_le_bytes());
        assert_eq!(build_item_name_query(2092, 9).data.len(), 12);
        assert_eq!(build_guild_bank_update_tab(1, 0, "Or", "INV_Misc_Coin_01").data.len(), 8 + 1 + 3 + 17);
    }
}
