//! TSK-489 -- État de la banque personnelle (BankFrame) et du coffre de
//! guilde (GuildBankFrame).
//!
//! Interaction : réutilise la touche générique d'interaction
//! (`interact_system` dans `gossip_ui.rs`) -- même mécanisme que la boîte aux
//! lettres (TSK-446). Le PNJ banquier envoie `CMSG_BANKER_ACTIVATE`
//! (`stats.is_banker`, `UNIT_NPC_FLAG_BANKER`), le GameObject coffre de
//! guilde envoie `CMSG_GUILD_BANKER_ACTIVATE` (reconnu via
//! `NameCache::gameobject_guid_to_entry`, cf. `gossip_ui.rs`).
//!
//! Le contenu de la banque personnelle n'arrive pas via un paquet dédié :
//! `SMSG_SHOW_BANK` ne fait qu'annoncer l'ouverture (GUID du banquier) et les
//! emplacements (`PLAYER_FIELD_BANK_SLOT_1`/`PLAYER_FIELD_BANKBAG_SLOT_1`)
//! sont déjà tenus à jour dans `PlayerStats` (mêmes update fields que le sac
//! à dos). `BankWindowState` ne garde donc que l'état d'ouverture ; le rendu
//! natif lit `PlayerStats::bank_items`/`bank_bag_items` directement.

use bevy::prelude::*;

/// État de la fenêtre Banque personnelle.
#[derive(Resource, Default)]
pub struct BankWindowState {
    pub open: bool,
    pub banker_guid: u64,
}

/// État de la fenêtre Coffre de guilde.
#[derive(Resource, Default)]
pub struct GuildBankWindowState {
    pub open: bool,
    pub vault_guid: u64,
    pub data: Option<quest3d_net::world::GuildBankList>,
    /// TSK-545 : cases connues par onglet (de 0), recomposees envoi apres envoi.
    pub cases: std::collections::HashMap<u8, std::collections::BTreeMap<u8, quest3d_net::world::bank::GuildBankItemSlot>>,
    /// TSK-545 : retraits d'objets restants par onglet (`withdrawAmount` du dernier envoi de l'onglet).
    pub retraits: std::collections::HashMap<u8, i32>,
    /// TSK-545 : compteur d'envois fusionnes, que la synchronisation Lua suit.
    pub version: u32,
}

impl GuildBankWindowState {
    /// Fusionne un `SMSG_GUILD_BANK_LIST` reçu. Un envoi partiel (`tabs_included == false`, après
    /// un dépôt, un retrait ou un déplacement) ne porte que les cases changées, une case vidée ayant
    /// l'objet 0 : les autres cases et la liste des onglets sont gardées. Un envoi complet remplace les
    /// cases de son onglet ; la liste des onglets ne vient qu'avec l'envoi complet de l'onglet 0
    /// (TSK-545, AC `GuildBankQueryResults::Write`).
    pub fn merge_list(&mut self, list: quest3d_net::world::GuildBankList) {
        self.version = self.version.wrapping_add(1);
        let cases = self.cases.entry(list.tab_id).or_default();
        if list.tabs_included {
            cases.clear();
        }
        for case in &list.items {
            if case.item_entry == 0 {
                cases.remove(&case.slot_id);
            } else {
                cases.insert(case.slot_id, case.clone());
            }
        }
        self.retraits.insert(list.tab_id, list.withdraw_amount);
        let items: Vec<_> = cases.values().cloned().collect();
        let onglets_recus = list.tabs_included && list.tab_id == 0;
        match &mut self.data {
            Some(existing) => {
                existing.money = list.money;
                existing.tab_id = list.tab_id;
                existing.withdraw_amount = list.withdraw_amount;
                existing.items = items;
                if onglets_recus {
                    existing.tabs = list.tabs;
                    existing.tabs_included = true;
                }
            }
            None => self.data = Some(quest3d_net::world::GuildBankList { items, ..list }),
        }
    }

    /// Coffre ferme : plus rien d'affiche, la prochaine ouverture repart des envois du serveur.
    pub fn fermer(&mut self) {
        self.open = false;
        self.data = None;
        self.cases.clear();
        self.retraits.clear();
        self.version = self.version.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::bank::{GuildBankItemSlot, GuildBankTab};
    use quest3d_net::world::GuildBankList;

    fn case(slot_id: u8, item_entry: u32, stack_count: u32) -> GuildBankItemSlot {
        GuildBankItemSlot { slot_id, item_entry, stack_count, ..Default::default() }
    }

    /// TSK-545 : un envoi partiel ne vide pas l'onglet ; une case a 0 est videe ; l'onglet 2 garde
    /// les onglets de l'onglet 0.
    #[test]
    fn tsk545_les_envois_partiels_ne_perdent_pas_les_autres_cases() {
        let mut c = GuildBankWindowState::default();
        c.merge_list(GuildBankList {
            money: 10,
            tab_id: 0,
            tabs_included: true,
            tabs: vec![GuildBankTab { name: "A".into(), icon: String::new() }, GuildBankTab { name: "B".into(), icon: String::new() }],
            items: vec![case(0, 2589, 5), case(4, 2592, 1)],
            ..Default::default()
        });
        c.merge_list(GuildBankList { money: 10, tab_id: 0, items: vec![case(0, 0, 0), case(7, 2589, 3)], ..Default::default() });
        let cases: Vec<u8> = c.cases[&0].keys().copied().collect();
        assert_eq!(cases, vec![4, 7]);
        c.merge_list(GuildBankList { money: 12, tab_id: 1, withdraw_amount: 3, tabs_included: true, items: vec![case(2, 4306, 20)], ..Default::default() });
        let d = c.data.as_ref().unwrap();
        assert_eq!(d.tabs.len(), 2, "les onglets restent ceux de l'onglet 0");
        assert_eq!((d.money, d.tab_id, c.retraits[&1]), (12, 1, 3));
        assert_eq!(c.cases[&0].len(), 2, "l'onglet 0 est garde");
        c.fermer();
        assert!(c.data.is_none() && c.cases.is_empty());
    }
}
