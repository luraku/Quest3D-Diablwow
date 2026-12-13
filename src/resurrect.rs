//! TSK-179 -- Système de libération d'esprit et de résurrection

use bevy::prelude::*;
use quest3d_net::world::WorldCommand;

use crate::camera_follow::Avatar;
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_entities::{CombatLog, CombatLogKind, NameKey, PlayerStats, RemoteEntity, TrackedEntities};
use crate::net_movement::WorldConnection;

/// Raccourci (touche X par défaut) : libère l'esprit en cas de mort (téléportation au cimetière)
/// et demande la résurrection si un Gardien des âmes (Spirit Healer) est à portée.
/// TSK-921 : la derniere proposition de resurrection recue, en attente de la boite FrameXML.
#[derive(Resource, Default)]
pub struct ResurrectionProposee(pub Option<quest3d_net::world::progression::DemandeDeResurrection>);

/// TSK-921 : remet la proposition au FrameXML (`RESURRECT_REQUEST`, boite `StaticPopup`
/// RESURRECT) quand la famille des boites est en Lua ; sinon l'accepte d'office.
pub fn proposer_la_resurrection_system(
    mut proposee: ResMut<ResurrectionProposee>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    registre: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    world_conn: Res<WorldConnection>,
    mut combat_log: ResMut<CombatLog>,
) {
    let Some(demande) = proposee.0.take() else { return };
    let en_lua = registre.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Popups));
    if en_lua {
        if let Some(engine) = lua_runtime.as_ref().and_then(|r| r.0.read().ok()) {
            engine.state.write().resurrection_proposee = Some((demande.guid, demande.nom.clone(), demande.par_un_gardien));
            crate::gui_host::declencher_evenement_lua(&engine, "proposer_la_resurrection_system", "RESURRECT_REQUEST", &[demande.nom.as_str()]);
            combat_log.push(format!("{} vous propose une résurrection.", demande.nom), CombatLogKind::Info);
            return;
        }
    }
    info!("TSK-921: {} propose une resurrection (gardien : {}) -- acceptee d'office (pas de boite Lua)", demande.nom, demande.par_un_gardien);
    combat_log.push(format!("{} vous ressuscite.", demande.nom), CombatLogKind::SpellCast);
    if let Ok(guard) = world_conn.handle.lock() {
        if let Some(handle) = guard.as_ref() {
            let _ = handle.commands_tx.send(WorldCommand::ResurrectResponse { guid: demande.guid, accepter: true });
        }
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn resurrect_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    world_conn: Res<WorldConnection>,
    player_stats: Res<PlayerStats>,
    tracked: Res<TrackedEntities>,
    remote_q: Query<(&Transform, &RemoteEntity)>,
    avatar_q: Query<&Transform, With<Avatar>>,
    mut combat_log: ResMut<CombatLog>,
    mut esprit_libere: Local<bool>,
) {
    // TSK-921 : une fois l'esprit libere, la meme touche reprend le corps (le serveur verifie la
    // distance au cadavre et le delai) ; l'etat retombe des que le joueur revit.
    if player_stats.health.is_some_and(|h| h > 0) {
        *esprit_libere = false;
    }
    if !action_just_pressed(&bindings, &keys, Action::ReleaseSpiritOrResurrect) {
        return;
    }

    let Ok(guard) = world_conn.handle.lock() else { return };
    let Some(handle) = guard.as_ref() else { return };

    let is_dead = player_stats.health == Some(0);

    // Recherche d'un Gardien des âmes (Spirit Healer) à proximité
    // Entrées Spirit Healer connues : 6491 (Alliance), 6492 (Horde/Neutre), 29259 (WotLK)
    let mut spirit_healer_guid = None;
    let avatar_pos = avatar_q.single().ok().map(|t| t.translation);

    for (&guid, &entity) in tracked.0.iter() {
        if let Ok((transform, remote)) = remote_q.get(entity) {
            if let Some(NameKey::Creature(entry)) = remote.name_key {
                if entry == 6491 || entry == 6492 || entry == 29259 {
                    if let Some(pos) = avatar_pos {
                        let dist = transform.translation.distance(pos);
                        if dist < 40.0 {
                            spirit_healer_guid = Some(guid);
                            break;
                        }
                    } else {
                        spirit_healer_guid = Some(guid);
                        break;
                    }
                }
            }
        }
    }

    if let Some(spirit_guid) = spirit_healer_guid {
        info!("resurrect_system: demande de résurrection auprès du Gardien des âmes (guid=0x{spirit_guid:X})");
        let _ = handle.commands_tx.send(WorldCommand::SpiritHealerActivate(spirit_guid));
        combat_log.push(
            "✨ Demande de résurrection envoyée au Gardien des âmes !".to_string(),
            CombatLogKind::SpellCast,
        );
    } else if is_dead && *esprit_libere {
        info!("resurrect_system: reprise du corps (CMSG_RECLAIM_CORPSE)");
        let _ = handle.commands_tx.send(WorldCommand::ReclaimCorpse);
        combat_log.push("Vous tentez de reprendre votre corps...".to_string(), CombatLogKind::Info);
    } else if is_dead {
        info!("resurrect_system: demande de libération de l'esprit (CMSG_REPOP_REQUEST)");
        *esprit_libere = true;
        let _ = handle.commands_tx.send(WorldCommand::RepopRequest);
        combat_log.push(
            "👻 Libération de l'esprit : téléportation vers le cimetière le plus proche...".to_string(),
            CombatLogKind::Info,
        );
    } else {
        info!("resurrect_system: le personnage est déjà vivant et aucun Gardien des âmes n'est à proximité");
        combat_log.push(
            "Vous êtes déjà en vie. (Appuyez sur X en cas de mort pour libérer votre esprit)".to_string(),
            CombatLogKind::Info,
        );
    }
}
