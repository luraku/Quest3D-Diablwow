//! TSK-991 decisions 21 et 22 (2026-12-03) -- le menu du jeu FrameXML et les familles en plus de la
//! VM 2 (sacs, dialogues et quetes, journal et suivi, butin, discussion).
//!
//! Les synchronisations des familles sont celles du joueur 1 (`gui_host::sync_lua_bags_system`,
//! `dialogue_lua`, `journal_lua`, `butin_lua`, `gui_host::sync_lua_chat_system`,
//! `gui_host::reexporter_les_familles_system`), instanciees une seconde fois dans la pile du joueur 2
//! (`pile_joueur_2.rs`) : elles y lisent le contexte du joueur 2 (ses stats et son inventaire, son
//! butin, son dialogue, son journal, son chat, son registre des familles, sa file d'evenements
//! d'interface) et envoient leurs gestes par sa connexion (session 2). Ce module ajoute ce que le
//! joueur 1 fait ailleurs, dans des systemes qui ne valent que pour lui :
//! - [`menu_du_joueur_2_system`] : Start / B sur `GameMenuFrame`, Deconnexion = quitter la partie a
//!   deux (`Logout()` de la VM 2), `Quit()` ignore ;
//! - [`objets_du_joueur_2_system`] : le curseur Lua unique (TSK-591) de la VM 2 deplace, fractionne,
//!   detruit, equipe ou utilise un objet : un paquet par geste, par la session 2 (le joueur 1 le fait
//!   dans `gui_bridge::sync_lua_game_state_system`, qui touche aussi sa camera, sa musique, la sortie
//!   du client : il ne tourne pas dans la pile du joueur 2) ;
//! - [`jets_du_joueur_2_system`] : ses mises aux des de groupe vers `GroupLootFrame` de sa VM ;
//! - [`interaction_du_joueur_2_system`] : Y de sa manette (cadavre, objet, PNJ), hors de la pile ;
//! - [`vider_les_entrees_gui_2_system`] : sa file d'evenements d'interface, tournee a chaque passage.
//!
//! Rien de cela n'existe a un joueur : `ajouter` n'est appele que si l'ecran partage est demande au
//! lancement, et la pile ne tourne qu'avec la session 2 en jeu et la VM 2 prete.

use bevy::ecs::message::Messages;
use bevy::prelude::*;
use quest3d_gui::input::GuiInputEvent;
use quest3d_multi::entrees::{interaction_du_joueur_2, CandidatDInteraction, Interaction};
use quest3d_multi::interface::joueur_2::{DemandeAuMenu2, MenuFrameXmlDuJoueur2, SCRIPT_BASCULER_LE_MENU_2, SCRIPT_FERMER_LE_MENU_2};
use quest3d_net::world::WorldCommand;

use crate::gui_bridge::LuaRuntime;
use crate::net_entities::{NameCache, PlayerStats};
use crate::sessions::{AvatarSecondaire, Sessions};

/// Quitter la partie a deux : la session 2 est fermee (apres une demande de deconnexion par elle),
/// le joueur 1 reprend toute la fenetre. Menu natif (« Quitter la partie a deux », repli) comme
/// menu FrameXML (« Deconnexion »).
pub fn quitter_la_partie_a_deux(sessions: &mut Sessions, par: &str) {
    if let Some(session) = sessions.secondaires.iter().find(|s| s.indice == 1) {
        if let Some(h) = session.handle.lock().ok().as_ref().and_then(|h| h.as_ref()) {
            let _ = h.commands_tx.send(WorldCommand::LogoutRequest);
        }
    }
    info!("[ecran partage] le joueur 2 quitte la partie a deux ({par}) : le joueur 1 reprend toute la fenetre");
    sessions.secondaires.retain(|s| s.indice != 1);
}

/// Dans la pile : la demande de la manette (Start, B) appliquee a `GameMenuFrame` de la VM 2, son
/// etat releve ; `Logout()` de la VM 2 (bouton Deconnexion) ferme la session 2 seulement ; `Quit()`
/// (bouton desactive, `/quit`) est ignore : il fermerait le client du joueur 1.
pub fn menu_du_joueur_2_system(lua: Res<LuaRuntime>, mut menu: ResMut<MenuFrameXmlDuJoueur2>, mut sessions: ResMut<Sessions>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:menu_du_joueur_2");
    let Ok(engine) = lua.0.read() else { return };
    if let Some(demande) = menu.demande.take() {
        let script = match demande {
            DemandeAuMenu2::Basculer => SCRIPT_BASCULER_LE_MENU_2,
            DemandeAuMenu2::Fermer => SCRIPT_FERMER_LE_MENU_2,
        };
        if let Err(e) = engine.lua.load(script).set_name("menu_du_joueur_2").exec() {
            warn!("[vm2] menu du jeu : {e}");
        }
    }
    let ouvert = engine.lua.load("return GameMenuFrame ~= nil and GameMenuFrame:IsShown() == true").eval::<bool>().unwrap_or(false);
    if menu.ouvert != ouvert {
        menu.ouvert = ouvert;
        info!("[ecran partage] joueur 2 : menu du jeu FrameXML {}", if ouvert { "ouvert" } else { "ferme" });
    }
    let (deconnexion, quitter) = {
        let mut st = engine.state.write();
        (std::mem::take(&mut st.pending_logout), std::mem::take(&mut st.pending_quit))
    };
    if quitter {
        warn!("[vm2] Quit() du joueur 2 ignore : il fermerait le client du joueur 1 (Deconnexion quitte la partie a deux)");
    }
    if deconnexion {
        quitter_la_partie_a_deux(&mut sessions, "Deconnexion du menu du jeu");
    }
}

/// Les gestes d'objet que le curseur Lua de la VM 2 a poses (deplacer, fractionner, detruire,
/// equiper, retirer, echanger deux pieces portees, utiliser), en commandes reseau : une par geste,
/// avec les memes conversions que le joueur 1 (`gui_bridge::sync_lua_game_state_system`). Les gestes
/// rares (glyphe, nourrir le familier, livre, banque, emballage, munitions) ne sont pas repris.
pub fn commandes_d_objets(st: &mut quest3d_lua::LuaGameState, stats: &PlayerStats, noms: &NameCache) -> Vec<WorldCommand> {
    use crate::gui_host::lua_bag_slot_to_network as reseau;
    let mut v = Vec::new();
    for (from_bag, from_slot, to_bag, to_slot) in st.pending_item_moves.drain(..) {
        if let (Some((src_bag, src_slot)), Some((dst_bag, dst_slot))) = (reseau(from_bag, from_slot), reseau(to_bag, to_slot)) {
            v.push(WorldCommand::SwapItem { dst_bag, dst_slot, src_bag, src_slot });
        }
    }
    for (from_bag, from_slot, to_bag, to_slot, count) in st.pending_item_splits.drain(..) {
        if let (Some((src_bag, src_slot)), Some((dst_bag, dst_slot))) = (reseau(from_bag, from_slot), reseau(to_bag, to_slot)) {
            v.push(WorldCommand::SplitItem { src_bag, src_slot, dst_bag, dst_slot, count });
        }
    }
    for (bag, slot, count) in st.pending_item_destroys.drain(..) {
        if let Some((bag, slot)) = reseau(bag, slot) {
            v.push(WorldCommand::DestroyItem { bag, slot, count });
        }
    }
    for (from_bag, from_slot, equip_index) in st.pending_bag_equips.drain(..) {
        if let Some((src_bag, src_slot)) = reseau(from_bag, from_slot) {
            v.push(WorldCommand::SwapItem { dst_bag: 255, dst_slot: 19 + equip_index as u8, src_bag, src_slot });
        }
    }
    for (inventory_slot, to_bag, to_slot) in st.pending_item_unequips.drain(..) {
        if let Some((dst_bag, dst_slot)) = reseau(to_bag, to_slot) {
            v.push(WorldCommand::SwapItem { dst_bag, dst_slot, src_bag: 255, src_slot: inventory_slot.saturating_sub(1) as u8 });
        }
    }
    for (from_bag, from_slot, inventory_slot) in st.pending_item_equips.drain(..) {
        if let Some((src_bag, src_slot)) = reseau(from_bag, from_slot) {
            v.push(WorldCommand::SwapItem { dst_bag: 255, dst_slot: inventory_slot.saturating_sub(1) as u8, src_bag, src_slot });
        }
    }
    for (from_slot, to_slot) in st.pending_equip_swaps.drain(..) {
        v.push(WorldCommand::SwapInvItem { depuis: from_slot.saturating_sub(1) as u8, vers: to_slot.saturating_sub(1) as u8 });
    }
    for (bag, slot) in std::mem::take(&mut st.pending_item_uses) {
        let Some((net_bag, net_slot)) = reseau(bag, slot) else { continue };
        let guid = crate::gui_bridge::guid_de_la_case(stats, noms, bag, slot);
        if crate::gui_bridge::objet_se_porte(noms, guid) {
            v.push(WorldCommand::AutoEquipItem { bag: net_bag, slot: net_slot });
        } else {
            v.push(WorldCommand::UseItem { bag: net_bag, slot: net_slot, item_guid: guid, spell_id: noms.sort_d_utilisation_du_guid(guid) });
        }
    }
    v
}

/// Dans la pile : les gestes d'objet de la VM 2 partent par la session 2 (contexte 2 : ses stats,
/// sa connexion).
pub fn objets_du_joueur_2_system(lua: Res<LuaRuntime>, stats: Res<PlayerStats>, noms: Res<NameCache>, connexion: Res<crate::net_shared::WorldConnection>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:objets_du_joueur_2");
    let Ok(engine) = lua.0.read() else { return };
    let commandes = commandes_d_objets(&mut engine.state.write(), &stats, &noms);
    if !commandes.is_empty() {
        info!("[vm2] {} geste(s) d'objet du joueur 2 envoye(s) par sa session", commandes.len());
    }
    for c in commandes {
        connexion.send(c);
    }
}

/// Dans la pile : les mises aux des du groupe recues par la session 2 vers la VM 2 (comme
/// `social::poser_evenement_de_groupe` du joueur 1) ; `butin_lua::sync_lua_butin_system` de sa pile
/// les annonce (`START_LOOT_ROLL`) et renvoie son choix par sa session.
pub fn jets_du_joueur_2_system(lua: Res<LuaRuntime>, noms: Res<NameCache>, donnees: Option<ResMut<crate::ecran_partage::DonneesJoueur2>>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:jets_du_joueur_2");
    use quest3d_net::world::groupe::EvenementGroupe as E;
    let Some(mut donnees) = donnees else { return };
    if donnees.jets.is_empty() {
        return;
    }
    let Ok(engine) = lua.0.read() else { return };
    for jet in std::mem::take(&mut donnees.jets) {
        match jet {
            E::DebutJet { source, emplacement, objet, nombre, delai_ms, masque } => {
                let info = noms.items.get(&objet);
                let mut st = engine.state.write();
                let id = st.prochain_jet;
                st.prochain_jet += 1;
                let fin = f64::from(st.current_time) + f64::from(delai_ms) / 1000.0;
                st.jets_de_butin.retain(|j| !(j.source == source && j.emplacement == emplacement));
                st.jets_de_butin.push(quest3d_lua::state::JetDeButin {
                    id,
                    source,
                    emplacement,
                    objet,
                    nom: info.map(|i| i.name.clone()).unwrap_or_default(),
                    quantite: nombre,
                    qualite: info.map_or(1, |i| i.quality as u32),
                    fin,
                    delai_ms,
                    masque,
                    ..Default::default()
                });
            }
            E::JetGagne { source, emplacement, .. } | E::TousOntPasse { source, emplacement, .. } => {
                let retire = {
                    let mut st = engine.state.write();
                    let i = st.jets_de_butin.iter().position(|j| j.source == source && j.emplacement == emplacement);
                    i.map(|i| st.jets_de_butin.remove(i))
                };
                if let Some(j) = retire.filter(|j| j.annonce) {
                    if let Err(e) = engine.fire_event("CANCEL_LOOT_ROLL", &[j.id.to_string().as_str()]) {
                        warn!("[vm2] CANCEL_LOOT_ROLL en echec : {e}");
                    }
                }
            }
            _ => {}
        }
    }
}

/// Fin de la pile : la file d'evenements d'interface du joueur 2 (son contexte) tourne, comme celle
/// du joueur 1 a chaque image (`message_update_system`) : chaque evenement est lu une image.
pub fn vider_les_entrees_gui_2_system(mut file: ResMut<Messages<GuiInputEvent>>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:vider_les_entrees_gui_2");
    file.update();
}

/// TSK-991 decision 22 : Y de la manette du joueur 2 interagit avec ce qui est devant lui (sa cible a
/// portee, un cadavre tout proche, sinon l'entite la plus proche), par sa session : butin (`CMSG_LOOT`),
/// objet du monde (`CMSG_GAMEOBJ_USE`), PNJ (`CMSG_GOSSIP_HELLO`). Les reponses du serveur ouvrent le
/// butin, le dialogue ou la quete de sa VM.
pub fn interaction_du_joueur_2_system(
    entrees: Res<crate::ecran_partage::EntreesJoueur2>,
    sessions: Res<Sessions>,
    contextes: Option<Res<crate::contexte_joueur::Contextes>>,
    avatars: Query<&Transform, With<AvatarSecondaire>>,
    entites: Query<(&crate::net_entities::RemoteEntity, &GlobalTransform, Option<&crate::net_entities::NameplateStats>), Without<AvatarSecondaire>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:interaction_du_joueur_2");
    if !entrees.interagir {
        return;
    }
    let Some(guid_2) = sessions.guid_de(1) else { return };
    let Some(avatar) = avatars.iter().next() else { return };
    let candidats: Vec<CandidatDInteraction> = entites
        .iter()
        .filter(|(r, _, _)| r.guid != guid_2)
        .map(|(r, t, s)| CandidatDInteraction {
            guid: r.guid,
            distance: t.translation().distance(avatar.translation),
            cadavre: s.is_some_and(|s| s.is_lootable || s.is_dead),
        })
        .collect();
    let cible = contextes.and_then(|c| c.du_joueur(1).and_then(|c| c.cible.0));
    let Some((guid, genre)) = interaction_du_joueur_2(&candidats, cible) else {
        info!("[ecran partage] joueur 2 : rien a portee d'interaction");
        return;
    };
    let commande = match genre {
        Interaction::Butin => WorldCommand::Loot(guid),
        Interaction::Objet => WorldCommand::GameObjectUse(guid),
        Interaction::Dialogue => WorldCommand::GossipHello(guid),
    };
    let Some(session) = sessions.secondaires.iter().find(|s| s.indice == 1) else { return };
    if let Some(h) = session.handle.lock().ok().as_ref().and_then(|h| h.as_ref()) {
        info!("[ecran partage] joueur 2 : interaction {genre:?} avec 0x{guid:X}");
        let _ = h.commands_tx.send(commande);
    }
}
