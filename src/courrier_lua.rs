//! Boite aux lettres sous le FrameXML (TSK-548) : `MailFrame.xml` s'ouvre a
//! l'usage d'une boite (TSK-488), lit la liste du serveur et renvoie ses
//! gestes ; apres chaque reponse du serveur, la liste est redemandee.

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::state::{IntentionCourrier, LettreLua};
use quest3d_net::world::WorldCommand;

use crate::gui_host::{UiFamily, UiFamilyRegistry};
use crate::mail_ui::MailWindowState;
use crate::net_entities::{NameCache, PlayerStats};

/// Reponses du serveur aux gestes de courrier (`SMSG_SEND_MAIL_RESULT`),
/// posees par `net_movement` : (courrier, action, erreur).
#[derive(Resource, Default)]
pub struct ReponsesDeCourrier(pub Vec<(u32, u32, u32)>);

#[derive(Default)]
pub struct EtatCourrierLua {
    ouvert: bool,
    derniers: Vec<LettreLua>,
    demandes: std::collections::HashSet<u32>,
    signature: String,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_courrier_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut boite: ResMut<MailWindowState>,
    mut reponses: ResMut<ReponsesDeCourrier>,
    noms: Res<NameCache>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    stats: Res<PlayerStats>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    joueur: Res<crate::net_shared::LocalPlayerGuid>,
    apparence: Res<crate::net_movement::LocalPlayerAppearance>,
    mut etat: Local<EtatCourrierLua>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Mail)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let boite_guid = boite.mailbox_guid;

    // Liste : noms des expediteurs et des objets demandes une fois chacun.
    let lettres: Vec<LettreLua> = boite
        .data
        .as_ref()
        .map(|liste| {
            liste
                .messages
                .iter()
                .map(|m| {
                    let expediteur = match m.message_type {
                        // Le joueur lui-meme (courrier d'un MJ envoye sous son nom) n'est
                        // pas dans le cache des autres joueurs.
                        0 if m.sender_guid == joueur.0 && !apparence.name.is_empty() => apparence.name.clone(),
                        0 => noms.players.get(&m.sender_guid).cloned().unwrap_or_else(|| {
                            if etat.demandes.insert(0x4000_0000 | (m.sender_guid as u32 & 0x3FFF_FFFF)) {
                                world_conn.send(WorldCommand::QueryPlayerName(m.sender_guid));
                            }
                            "?".into()
                        }),
                        2 => "Auction House".into(),
                        3 => noms.creatures.get(&m.sender_entry).cloned().unwrap_or_else(|| {
                            if etat.demandes.insert(m.sender_entry) {
                                world_conn.send(WorldCommand::QueryCreatureName { entry: m.sender_entry, guid: 0 });
                            }
                            "?".into()
                        }),
                        _ => "?".into(),
                    };
                    let objets = m
                        .attachments
                        .iter()
                        .map(|a| {
                            let info = noms.items.get(&a.item_id).filter(|i| i.du_serveur);
                            if info.is_none() && etat.demandes.insert(0x8000_0000 | a.item_id) {
                                world_conn.send(WorldCommand::QueryItem { entry: a.item_id, guid: 0 });
                            }
                            let icone = info
                                .and_then(|i| icones.as_deref().and_then(|c| c.get_item_icon_name(i.display_id)))
                                .map(|n| format!("Interface\\Icons\\{n}"))
                                .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
                            (
                                info.map_or_else(|| format!("Item {}", a.item_id), |i| i.name.clone()),
                                icone,
                                a.stack_count.max(1),
                                info.map_or(1, |i| i.quality as u32),
                                a.item_guid_low,
                            )
                        })
                        .collect();
                    LettreLua {
                        id: m.message_id,
                        modele: m.mail_template_id,
                        expediteur,
                        sujet: if m.message_type == 2 {
                            sujet_d_enchere(&m.subject, |entree| {
                                let nom = noms.items.get(&entree).filter(|i| i.du_serveur).map(|i| i.name.clone());
                                if nom.is_none() && etat.demandes.insert(0x8000_0000 | entree) {
                                    world_conn.send(WorldCommand::QueryItem { entry: entree, guid: 0 });
                                }
                                nom
                            })
                        } else {
                            m.subject.clone()
                        },
                        corps: m.body.clone(),
                        argent: m.money,
                        contre_remboursement: m.cod,
                        jours: m.expiration_time,
                        lue: m.read,
                        objets,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    // Gestes.
    let gestes = std::mem::take(&mut engine.state.write().intentions_courrier);
    for geste in gestes {
        info!("[courrier] geste {geste:?}");
        let commande = match geste {
            IntentionCourrier::Lire { id } => Some(WorldCommand::MailMarkAsRead { mailbox_guid: boite_guid, mail_id: id }),
            IntentionCourrier::PrendreArgent { id } => Some(WorldCommand::MailTakeMoney { mailbox_guid: boite_guid, mail_id: id }),
            IntentionCourrier::PrendreObjet { id, objet } => Some(WorldCommand::MailTakeItem { mailbox_guid: boite_guid, mail_id: id, item_guid_low: objet }),
            IntentionCourrier::Supprimer { id, modele } => Some(WorldCommand::MailDelete { mailbox_guid: boite_guid, mail_id: id, mail_template_id: modele }),
            IntentionCourrier::Retourner { id } => Some(WorldCommand::MailReturn { mailbox_guid: boite_guid, mail_id: id }),
            IntentionCourrier::CreerLettre { id } => Some(WorldCommand::MailCreateTextItem { boite: boite_guid, courrier: id }),
            IntentionCourrier::Envoyer { destinataire, sujet, corps, argent, pieces, contre_remboursement } => {
                let item_guids = pieces
                    .iter()
                    .map(|&(sac, case)| crate::gui_bridge::guid_de_la_case(&stats, &noms, sac, case))
                    .filter(|g| *g != 0)
                    .collect();
                Some(WorldCommand::SendMail { mailbox_guid: boite_guid, recipient: destinataire, subject: sujet, body: corps, money: argent, cod: contre_remboursement, item_guids })
            }
            IntentionCourrier::Fermer => {
                boite.open = false;
                None
            }
        };
        if let Some(c) = commande {
            world_conn.send(c);
        }
    }

    // Reponses : evenement du FrameXML, puis liste redemandee.
    for (courrier, action, erreur) in std::mem::take(&mut reponses.0) {
        info!("[courrier] reponse : courrier {courrier}, action {action}, erreur {erreur}");
        let ev = match (action, erreur) {
            (0, 0) => "MAIL_SEND_SUCCESS",
            (_, 0) => "MAIL_SUCCESS",
            _ => "MAIL_FAILED",
        };
        if let Err(e) = engine.fire_event(ev, &[]) {
            warn!("[courrier] {ev} en echec : {e}");
        }
        if boite.open {
            world_conn.send(WorldCommand::GetMailList(boite_guid));
        }
    }

    // Ouverture, fermeture, liste.
    let ouvert = boite.open;
    let liste_changee = lettres != etat.derniers;
    if liste_changee {
        etat.derniers = lettres.clone();
        engine.state.write().courriers = lettres;
    }
    if ouvert != etat.ouvert {
        etat.ouvert = ouvert;
        engine.state.write().courrier_ouvert = ouvert;
        let ev = if ouvert { "MAIL_SHOW" } else { "MAIL_CLOSED" };
        info!("[courrier] {ev}");
        if let Err(e) = engine.fire_event(ev, &[]) {
            warn!("[courrier] {ev} en echec : {e}");
        }
    }
    if ouvert && liste_changee {
        if let Err(e) = engine.fire_event("MAIL_INBOX_UPDATE", &[]) {
            warn!("[courrier] MAIL_INBOX_UPDATE en echec : {e}");
        }
    }

    // Reexport pendant l'ouverture.
    let signature: String = if ouvert {
        engine
            .lua
            .load("return (__generation_affichage or 0) .. ':' .. tostring(InboxFrame and InboxFrame.openMailID) .. ':' .. tostring(MailFrame and MailFrame.selectedTab)")
            .eval::<String>()
            .unwrap_or_default()
            // TSK-1349 : sujet et pieces jointes (nom, icone) aussi : en Cata la fiche d'un objet peut arriver apres le
            // nom de l'expediteur, et l'affichage restait sur « Item N » et le point d'interrogation.
            + &format!("|{:?}", etat.derniers.iter().map(|l| (&l.expediteur, &l.sujet, l.argent, &l.objets, l.lue)).collect::<Vec<_>>())
            + &format!("|{:?}", engine.state.read().courrier_pieces)
    } else {
        String::new()
    };
    if signature == etat.signature {
        return;
    }
    etat.signature = signature;
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Mail.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}

/// TSK-838 : sujet d'un courrier de l'hotel des ventes. AzerothCore envoie
/// `objet:propriete:reponse:vente:quantite` (`AuctionEntry::BuildAuctionMailSubject`) ; le client le
/// met en forme avec ses chaines (`AUCTION_WON_MAIL_SUBJECT`...) et le nom de l'objet.
/// TSK-1349 : TrinityCore 4.4 (`AuctionHouseMgr::BuildAuctionMailSubject`) ajoute mascotte, contexte et bonus
/// (`objet:0:type:enchere:quantite:mascotte:0:0:0:0:contexte:nb:bonus...`) ; les cinq premiers champs gardent leur sens
/// (types 4.4 : 4 retiree, 5 annulee, 6 facture).
pub fn sujet_d_enchere(brut: &str, nom: impl FnOnce(u32) -> Option<String>) -> String {
    let champs: Vec<&str> = brut.strip_suffix(':').unwrap_or(brut).split(':').collect();
    let Some(v) = champs.iter().map(|x| x.parse::<u32>().ok()).collect::<Option<Vec<u32>>>() else { return brut.to_string() };
    let &[entree, _, reponse, _, quantite, ..] = &v[..] else { return brut.to_string() };
    let modele = match reponse {
        0 => "Outbid on %s",
        1 => "Auction won: %s",
        2 => "Auction successful: %s",
        3 => "Auction expired: %s",
        4 | 5 => "Auction cancelled: %s",
        6 => "Sale Pending: %s",
        _ => return brut.to_string(),
    };
    let objet = nom(entree).unwrap_or_else(|| format!("Item {entree}"));
    let objet = if quantite > 1 { format!("{objet} ({quantite})") } else { objet };
    modele.replace("%s", &objet)
}

#[cfg(test)]
mod tests_tsk838 {
    use super::sujet_d_enchere;

    #[test]
    fn le_sujet_d_un_courrier_d_enchere_est_mis_en_forme() {
        assert_eq!(sujet_d_enchere("117:0:1:5:5", |_| Some("Tough Jerky".into())), "Auction won: Tough Jerky (5)");
        assert_eq!(sujet_d_enchere("2589:0:2:9:1", |_| None), "Auction successful: Item 2589");
        assert_eq!(sujet_d_enchere("Bonjour", |_| None), "Bonjour");
        // TSK-1349 : forme 4.4 (champ final vide apres le dernier deux-points).
        assert_eq!(sujet_d_enchere("2140:0:3:11:1:0:0:0:0:0:0:0:0:", |_| Some("Dague".into())), "Auction expired: Dague");
        assert_eq!(sujet_d_enchere("117:0:1:5:5:0:0:0:0:0:0:1:42", |_| Some("Viande".into())), "Auction won: Viande (5)");
        assert_eq!(sujet_d_enchere("1:2:x:4:5", |_| None), "1:2:x:4:5");
    }
}
