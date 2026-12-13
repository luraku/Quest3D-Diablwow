//! TSK-446 -- État de la boîte aux lettres (MailBox / MailFrame).
//!
//! Interaction : réutilise la touche générique d'interaction (`interact_system`
//! dans `gossip_ui.rs`), qui envoie déjà `CMSG_GAMEOBJ_USE` pour tout GameObject
//! à portée -- il n'existe pas encore de raycast souris dans ce MVP (cf. le
//! commentaire de `gossip_ui::interact_system`), donc le double-clic/clic droit
//! demandé par le ticket n'est pas câblé ; c'est la même limitation que pour
//! tous les autres GameObjects interactifs (marchand, entraîneur, butin...).
//! Le serveur répond par `SMSG_SHOW_MAILBOX` uniquement si le GameObject visé
//! est bien une boîte aux lettres, ce qui ouvre `MailWindowState` et déclenche
//! automatiquement `CMSG_GET_MAIL_LIST` (cf. `net_movement.rs`).
//!
//! TSK-454 étape 2.5 : le rendu egui (`mail_ui_system`) a été retiré et
//! remplacé par le portage FrameXML natif `mail_native::mail_native_ui_system`
//! (`MailFrame`). Ce module ne conserve que l'état partagé (`MailWindowState`,
//! peuplé par `net_movement.rs` à l'ouverture de la boîte aux lettres et par
//! le traitement de `SMSG_MAIL_LIST_RESULT`).

use bevy::prelude::*;

/// Onglet actif dans la fenêtre Boîte aux Lettres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MailTab {
    #[default]
    Inbox,
    Send,
}

/// État de la fenêtre Boîte aux Lettres.
#[derive(Resource, Default)]
pub struct MailWindowState {
    pub open: bool,
    pub mailbox_guid: u64,
    pub data: Option<quest3d_net::world::MailList>,
    pub current_tab: MailTab,
}
