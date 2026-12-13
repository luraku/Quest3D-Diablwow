//! TSK-103 -- interaction PNJ (touche) et état du dialogue gossip/questgiver
//! (`GossipWindow`, alimenté par `apply_gossip_events_system` depuis les
//! `GossipUiEvent` mis de côté par `net_movement::world_events_system`). Le
//! rendu et le routage des clics vers `WorldCommand` sont pris en charge par
//! `gossip_native::gossip_native_ui_system` (TSK-454 étape 3.6, FrameXML
//! natif -- remplace l'ancien rendu bevy_egui de ce module).

use bevy::prelude::*;

use crate::camera_follow::Avatar;
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use quest3d_net::world::gossip::{GossipMessage, QuestDetails, QuestOfferReward, QuestRequestItems};
use quest3d_net::world::WorldCommand;
use crate::net_entities::{GossipUiEvent, NameCache, PendingGossipEvents, QuestTitles, RemoteEntity};
use crate::net_movement::WorldConnection;
use crate::CameraMode;

/// Distance (unités monde) sous laquelle la touche d'interaction cible un
/// PNJ -- portée confortable pour les dialogues et vendeurs.
const INTERACT_DISTANCE: f32 = 12.0;

/// TSK-489 -- entrées `gameobject_template` (WotLK build 12340) de type 34
/// (`GAMEOBJECT_TYPE_GUILD_BANK`), vérifiées sur le jeu de données serveur
/// AzerothCore WotLK (`data/sql/base/db_world/gameobject_template.sql`),
/// **pas** sur l'ancienne hypothèse TSK-489 (`entry=144131`, qui est en
/// réalité une boîte aux lettres -- `type=19 'Mailbox'`, vérifié dans le
/// même fichier). Quest3D n'a pas de `CMSG_GAMEOBJECT_QUERY` pour lire
/// `type` à la volée (cf. commentaire de `NameCache::gameobject_guid_to_entry`),
/// donc cette liste explicite est le seul moyen de distinguer un coffre de
/// guilde d'un autre GameObject côté client.
const GUILD_VAULT_ENTRIES: &[u32] = &[
    132834, 187289, 187290, 187291, 187292, 187293, 187294, 187295, 187296,
    187299, 187329, 187332, 187334, 187336, 187337, 187365, 187390, 188126,
    188127, 191319, 193086, 193087, 193088, 193089,
];

#[derive(Resource, Default)]
pub enum GossipWindow {
    #[default]
    Closed,
    Menu(GossipMessage),
    Details(QuestDetails),
    OfferReward(QuestOfferReward),
    RequestItems(QuestRequestItems),
}

/// PNJ ciblé ou le plus proche du joueur (dans `INTERACT_DISTANCE`) reçoit un
/// CMSG_GOSSIP_HELLO ou CMSG_GAMEOBJ_USE quand la touche d'interaction (F) ou clic droit est pressé.
/// `GAMEOBJECT_TYPE_MAILBOX`.
const GAMEOBJECT_TYPE_MAILBOX: u8 = 19;
/// TSK-999 : `GAMEOBJECT_TYPE_SPELL_FOCUS` -- un focalisateur ne s'utilise pas, le client signale
/// seulement son usage (`CMSG_GAMEOBJ_REPORT_USE`).
const GAMEOBJECT_TYPE_SPELL_FOCUS: u8 = 8;
/// TSK-1445 : `GAMEOBJECT_TYPE_CHEST` (les coffres de la survie, mais aussi herbes et filons).
const GAMEOBJECT_TYPE_CHEST: u8 = 3;
/// TSK-1000 : `UNIT_NPC_FLAG_GOSSIP`, `_FLIGHTMASTER`, `_PETITIONER`.
const NPC_FLAG_GOSSIP: u32 = 0x1;
const NPC_FLAG_FLIGHTMASTER: u32 = 0x2000;
const NPC_FLAG_PETITIONER: u32 = 0x4000;

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn interact_system(
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    bindings: Res<KeyBindings>,
    world_conn: Res<WorldConnection>,
    mode: Res<CameraMode>,
    // TSK-1434 : cible, auto-attaque et faction du joueur, pour attaquer un ennemi au lieu de lui parler.
    (mut current_target, mut auto_attacking, apparence): (
        Option<ResMut<crate::combat_target::CurrentTarget>>,
        Option<ResMut<crate::combat_target::AutoAttacking>>,
        Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    ),
    // TSK-991 : fenetres et moitie du joueur 1 en un parametre (systeme au plafond de 16).
    souris: crate::souris_du_joueur_1::Souris,
    camera_ray_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    avatar_q: Query<&Transform, (With<Avatar>, Without<Camera3d>)>,
    camera_q: Query<&Transform, (With<Camera3d>, Without<Avatar>)>,
    remote_q: Query<(&RemoteEntity, &Transform, Option<&crate::net_entities::NameplateStats>)>,
    name_cache: Res<NameCache>,
    mut boite_aux_lettres: ResMut<crate::mail_ui::MailWindowState>,
    gabarits: Res<crate::noeuds_recolte::GabaritsObjets>,
    (livre, survie): (Res<crate::spell_ui::Spellbook>, Option<Res<crate::survie_ui::Survie>>),
    mut coffre: Option<ResMut<crate::bank_ui::GuildBankWindowState>>,
) {
    let f_pressed = action_just_pressed(&bindings, &keys, Action::Interact);
    let right_clicked = mouse_buttons.just_pressed(MouseButton::Right);

    if !f_pressed && !right_clicked {
        return;
    }

    let player_pos = match *mode {
        CameraMode::Follow | CameraMode::Cinema => avatar_q.single().ok().map(|t| t.translation),
        CameraMode::Fps | CameraMode::Orbit => camera_q.single().ok().map(|t| t.translation),
    }
    .or_else(|| camera_q.single().ok().map(|t| t.translation))
    .or_else(|| avatar_q.single().ok().map(|t| t.translation));

    let Some(player_pos) = player_pos else {
        warn!("Interact: pas de position joueur (avatar/caméra introuvable)");
        return;
    };

    let candidates: Vec<_> = remote_q
        .iter()
        .map(|(remote, transform, stats)| (remote.guid, transform.translation.distance(player_pos), stats.copied(), transform.translation))
        .collect();

    let mut chosen_target: Option<(u64, f32, Option<crate::net_entities::NameplateStats>)> = None;

    // Si clic droit : raycast depuis le curseur
    if right_clicked {
        if let Some(window) = souris.fenetres.iter().next() {
            // TSK-991 : en ecran partage, rien depuis la moitie droite (hors du champ de la camera 1).
            if let Some(cursor_pos) = souris.curseur_du_monde(window) {
                if let Ok((camera, cam_global_tf)) = camera_ray_q.single() {
                    if let Ok(ray) = camera.viewport_to_world(cam_global_tf, cursor_pos) {
                        let ray_origin = ray.origin;
                        let ray_dir = ray.direction.as_vec3();
                        let mut closest_hit: Option<(u64, f32, Option<crate::net_entities::NameplateStats>)> = None;
                        let mut min_t = f32::MAX;

                        for &(guid, dist, stats, pos) in &candidates {
                            if dist > 35.0 {
                                continue;
                            }
                            let center = pos + Vec3::Y * 0.8;
                            let v = center - ray_origin;
                            let t = v.dot(ray_dir);
                            if t > 0.1 && t < min_t {
                                let proj = ray_origin + ray_dir * t;
                                if center.distance(proj) <= 1.6 {
                                    min_t = t;
                                    closest_hit = Some((guid, dist, stats));
                                }
                            }
                        }
                        if let Some(hit) = closest_hit {
                            chosen_target = Some(hit);
                        }
                    }
                }
            }
        }
    }

    if chosen_target.is_none() && f_pressed {
        // Priorité 1 : Cible active sélectionnée si à portée
        let target_candidate = current_target
            .as_ref()
            .and_then(|t| t.0)
            .filter(|tg| (*tg >> 48) != 0) // un joueur ciblé n'est pas une cible d'interaction (portail d'invocation : cible = joueur à invoquer)
            .and_then(|tg| candidates.iter().find(|(g, dist, _, _)| *g == tg && *dist <= INTERACT_DISTANCE + 4.0))
            .map(|(g, d, s, _)| (*g, *d, *s));

        // Priorité 2 : Butin récoltable / cadavre à portée immédiate (<= 3.5m)
        let nearby_loot = candidates
            .iter()
            .filter(|(_, dist, stats, _)| *dist <= 3.5 && stats.map(|s| s.is_lootable).unwrap_or(false))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(g, d, s, _)| (*g, *d, *s));

        // Priorité 3 : Entité la plus proche dans INTERACT_DISTANCE (PNJ, GameObject, Boîte aux lettres, etc.)
        let closest_any = candidates
            .iter()
            // Un autre joueur (guid haut 0) n'est pas une cible d'interaction : collé a un portail,
            // il masquait l'objet et la touche envoyait un CMSG_GOSSIP_HELLO a un joueur.
            .filter(|(g, dist, _, _)| *dist <= INTERACT_DISTANCE && (*g >> 48) != 0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(g, d, s, _)| (*g, *d, *s));

        // TSK-1445 : en partie de survie, un coffre a portee passe avant tout : les ennemis colles au heros
        // (et la cible de la visee assistee) prenaient la touche, le coffre ne s'ouvrait jamais.
        let coffre_de_survie = survie
            .is_some_and(|s| s.en_cours)
            .then(|| {
                candidates
                    .iter()
                    .filter(|(g, dist, _, _)| *dist <= INTERACT_DISTANCE && name_cache.gameobject_guid_to_type.get(g) == Some(&GAMEOBJECT_TYPE_CHEST))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(g, d, s, _)| (*g, *d, *s))
            })
            .flatten();

        chosen_target = coffre_de_survie.or(target_candidate).or(nearby_loot).or(closest_any);
    }

    if let Some((guid, dist, stats)) = chosen_target {
        let Ok(guard) = world_conn.handle.lock() else {
            return;
        };
        let Some(handle) = guard.as_ref() else {
            return;
        };

        let is_corpse_or_loot = stats.map(|s| s.is_lootable || s.is_dead).unwrap_or(false);
        let is_gameobject = (guid >> 48) == 0xF110;

        let is_guild_vault = is_gameobject
            && name_cache
                .gameobject_guid_to_entry
                .get(&guid)
                .is_some_and(|entry| GUILD_VAULT_ENTRIES.contains(entry));
        let is_banker = stats.map(|s| s.is_banker).unwrap_or(false);
        // TSK-949 : `UNIT_NPC_FLAG_SPELLCLICK` (0x01000000) -- vehicule de quete, canon, catapulte.
        let is_spellclick = !is_gameobject && stats.and_then(|s| s.npc_flags).is_some_and(|f| f & 0x0100_0000 != 0);
        // TSK-1000 : un maitre de vol ou un vendeur de chartes sans dialogue (`UNIT_NPC_FLAG_GOSSIP`)
        // recoit directement sa requete, comme le client 3.3.5.
        let drapeaux_pnj = if is_gameobject { 0 } else { stats.and_then(|s| s.npc_flags).unwrap_or(0) };
        let sans_dialogue = drapeaux_pnj & NPC_FLAG_GOSSIP == 0;
        let is_flightmaster = sans_dialogue && drapeaux_pnj & NPC_FLAG_FLIGHTMASTER != 0;
        let is_petitioner = sans_dialogue && drapeaux_pnj & NPC_FLAG_PETITIONER != 0;
        let horde = apparence.as_ref().is_some_and(|a| crate::net_entities::race_is_horde(a.race));

        if let (true, Some(cible), Some(auto)) = (a_attaquer(guid, stats.as_ref(), horde), current_target.as_mut(), auto_attacking.as_mut()) {
            info!("Interact: ennemi (guid=0x{guid:X}) a {dist:.2} unites -- cible et auto-attaque");
            crate::smsg_log::log_smsg(&format!("INTERACT_ATTAQUE guid=0x{guid:X} dist={dist:.2}"));
            for commande in engager(guid, &mut cible.0, &mut auto.0) {
                let _ = handle.commands_tx.send(commande);
            }
        } else if is_flightmaster {
            info!("Interact: Maitre de vol sans dialogue (guid=0x{guid:X}) a {dist:.2} unites -- envoi CMSG_TAXIQUERYAVAILABLENODES");
            let _ = handle.commands_tx.send(WorldCommand::TaxiQueryAvailableNodes(guid));
        } else if is_petitioner {
            info!("Interact: Vendeur de chartes sans dialogue (guid=0x{guid:X}) a {dist:.2} unites -- envoi CMSG_PETITION_SHOWLIST");
            let _ = handle.commands_tx.send(WorldCommand::PetitionShowList(guid));
        } else if is_spellclick {
            info!("Interact: PNJ a clic de sort (guid=0x{guid:X}) a {dist:.2} unites -- envoi CMSG_SPELLCLICK");
            crate::smsg_log::log_smsg(&format!("INTERACT_SPELLCLICK guid=0x{guid:X} dist={dist:.2}"));
            let _ = handle.commands_tx.send(WorldCommand::SpellClick(guid));
        } else if is_guild_vault {
            // TSK-489 -- un coffre de guilde n'ouvre pas via CMSG_GAMEOBJ_USE
            // (no-op côté serveur pour ce type de GameObject, cf. WoWee
            // `game_handler_callbacks.cpp`) : il faut CMSG_GUILD_BANKER_ACTIVATE.
            info!("Interact: Coffre de guilde trouvé (guid=0x{guid:X}) à {dist:.2} unités -- envoi CMSG_GUILD_BANKER_ACTIVATE");
            crate::smsg_log::log_smsg(&format!("INTERACT_GUILD_BANKER_ACTIVATE guid=0x{guid:X} dist={dist:.2}"));
            let _ = handle.commands_tx.send(WorldCommand::GuildBankerActivate(guid));
            // TSK-545 : le coffre visé, pour les gestes du FrameXML (jamais un GUID supposé).
            if let Some(c) = coffre.as_mut() {
                c.vault_guid = guid;
            }
            // TSK-1000 : l'or encore retirable aujourd'hui se demande avec le coffre.
            let _ = handle.commands_tx.send(WorldCommand::GuildBankMoneyWithdrawn);
        } else if is_gameobject && name_cache.gameobject_guid_to_type.get(&guid) == Some(&GAMEOBJECT_TYPE_MAILBOX) {
            // TSK-488 : le serveur ne repond rien a l'usage d'une boite aux
            // lettres (`SMSG_SHOW_MAILBOX` n'existe que pour les PNJ) ; le
            // client l'ouvre lui-meme et demande la liste (WoWee `openMailbox`).
            info!("Interact: Boite aux lettres (guid=0x{guid:X}) a {dist:.2} unites -- ouverture et CMSG_GET_MAIL_LIST");
            crate::smsg_log::log_smsg(&format!("INTERACT_MAILBOX guid=0x{guid:X} dist={dist:.2}"));
            let _ = handle.commands_tx.send(WorldCommand::GameObjectUse(guid));
            let _ = handle.commands_tx.send(WorldCommand::GetMailList(guid));
            boite_aux_lettres.open = true;
            boite_aux_lettres.mailbox_guid = guid;
            boite_aux_lettres.data = None;
        } else if is_gameobject && name_cache.gameobject_guid_to_type.get(&guid) == Some(&GAMEOBJECT_TYPE_SPELL_FOCUS) {
            info!("Interact: Focalisateur de sort (guid=0x{guid:X}) a {dist:.2} unites -- envoi CMSG_GAMEOBJ_REPORT_USE");
            let _ = handle.commands_tx.send(WorldCommand::GameobjReportUse(guid));
        } else if let Some(exigence) = is_gameobject.then(|| name_cache.gameobject_guid_to_entry.get(&guid)).flatten().and_then(|e| gabarits.exigence(*e)) {
            // Noeud de recolte : le sort du metier, lance sur l'objet (sans metier, l'usage simple,
            // que le serveur refuse comme le client d'origine).
            match crate::noeuds_recolte::sort_de_recolte(exigence, &livre.known_spells) {
                Some(sort) => {
                    info!("Interact: Noeud de recolte (guid=0x{guid:X}) a {dist:.2} unites -- sort {sort}");
                    crate::smsg_log::log_smsg(&format!("INTERACT_RECOLTE guid=0x{guid:X} sort={sort} dist={dist:.2}"));
                    let _ = handle.commands_tx.send(WorldCommand::CastSpell { spell_id: sort, target_guid: guid });
                }
                None => {
                    info!("Interact: Noeud de recolte (guid=0x{guid:X}) sans le metier {} -- CMSG_GAMEOBJ_USE", exigence.competence);
                    let _ = handle.commands_tx.send(WorldCommand::GameObjectUse(guid));
                }
            }
        } else if is_gameobject {
            info!("Interact: Objet du monde / Récolte trouvé (guid=0x{guid:X}) à {dist:.2} unités -- envoi CMSG_GAMEOBJ_USE");
            crate::smsg_log::log_smsg(&format!("INTERACT_GAMEOBJ_USE guid=0x{guid:X} dist={dist:.2}"));
            let _ = handle.commands_tx.send(WorldCommand::GameObjectUse(guid));
        } else if is_corpse_or_loot {
            info!("Interact: Cadavre/Butin trouvé (guid=0x{guid:X}) à {dist:.2} unités -- envoi CMSG_LOOT");
            crate::smsg_log::log_smsg(&format!("INTERACT_LOOT guid=0x{guid:X} dist={dist:.2}"));
            let _ = handle.commands_tx.send(WorldCommand::Loot(guid));
        } else if is_banker {
            info!("Interact: PNJ banquier trouvé (guid=0x{guid:X}) à {dist:.2} unités -- envoi CMSG_BANKER_ACTIVATE");
            crate::smsg_log::log_smsg(&format!("INTERACT_BANKER_ACTIVATE guid=0x{guid:X} dist={dist:.2}"));
            let _ = handle.commands_tx.send(WorldCommand::BankerActivate(guid));
        } else {
            info!("Interact: PNJ trouvé (guid=0x{guid:X}) à {dist:.2} unités -- envoi CMSG_GOSSIP_HELLO");
            crate::smsg_log::log_smsg(&format!("INTERACT_GOSSIP_HELLO guid=0x{guid:X} dist={dist:.2}"));
            let _ = handle.commands_tx.send(WorldCommand::GossipHello(guid));
        }
    } else if f_pressed {
        if let Some((closest_guid, closest_dist, _, _)) = candidates.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
            info!(
                "Interact: aucune entité dans les {INTERACT_DISTANCE} unités (la plus proche: 0x{closest_guid:X} à {closest_dist:.2} unités)"
            );
        } else {
            info!("Interact: aucune entité distante spawnée à proximité");
        }
    }
}

/// TSK-1434 : une creature (ou un familier, un vehicule) vivante, attaquable et sans role de PNJ. Le client
/// d'origine l'attaque au clic droit ou a la touche d'interaction (WoWee `startAutoAttack`) ; avant, elle
/// recevait un `CMSG_GOSSIP_HELLO` que le serveur ignore, et l'auto-attaque ne partait jamais.
fn a_attaquer(guid: u64, stats: Option<&crate::net_entities::NameplateStats>, horde: bool) -> bool {
    matches!(guid >> 48, 0xF130 | 0xF140 | 0xF150)
        && stats.is_some_and(|s| !s.is_dead && s.health != Some(0) && s.attaquable(horde) && s.npc_flags.unwrap_or(0) == 0)
}

/// TSK-1434 : cibler `guid` (`CMSG_SET_SELECTION` s'il change) et lancer l'auto-attaque (`CMSG_ATTACKSWING`),
/// sauf si elle frappe deja cette cible : un second clic droit ne l'arrete pas.
fn engager(guid: u64, cible: &mut Option<u64>, auto: &mut bool) -> Vec<WorldCommand> {
    let mut commandes = Vec::new();
    let nouvelle = *cible != Some(guid);
    if nouvelle {
        *cible = Some(guid);
        commandes.push(WorldCommand::SetSelection(guid));
    }
    if nouvelle || !*auto {
        *auto = true;
        commandes.push(WorldCommand::AttackSwing(guid));
    }
    commandes
}

pub fn apply_gossip_events_system(
    mut pending: ResMut<PendingGossipEvents>,
    mut window: ResMut<GossipWindow>,
    mut titles: ResMut<QuestTitles>,
    world_db: Option<Res<crate::world_db::WorldDatabase>>,
) {
    while let Some(event) = pending.0.pop_front() {
        // TSK-155 / TSK-287 : capture les titres et détails de quêtes,
        // les intègre dans le cache RAM et les persiste dans la base SQLite locale.
        match &event {
            GossipUiEvent::Gossip(msg) => {
                for quest in &msg.quests {
                    titles.merge(quest.quest_id, &quest.title, "");
                }
            }
            GossipUiEvent::QuestDetails(details) => {
                titles.merge_details(details);
                if let Some(ref db) = world_db {
                    if let Some(q_text) = titles.0.get(&details.quest_id) {
                        db.save_quest(details.quest_id, q_text);
                    }
                }
            }
            GossipUiEvent::OfferReward(offer) => {
                titles.merge_offer(offer);
                if let Some(ref db) = world_db {
                    if let Some(q_text) = titles.0.get(&offer.quest_id) {
                        db.save_quest(offer.quest_id, q_text);
                    }
                }
            }
            GossipUiEvent::RequestItems(req) => {
                titles.merge(req.quest_id, &req.title, &req.completion_text);
            }
            GossipUiEvent::Complete => {}
            GossipUiEvent::Invalid => {}
        }
        info!("[dialogue] reseau : {}", match &event {
            GossipUiEvent::Gossip(_) => "menu",
            GossipUiEvent::Complete => "fin du menu",
            GossipUiEvent::QuestDetails(_) => "detail",
            GossipUiEvent::OfferReward(_) => "recompense",
            GossipUiEvent::RequestItems(_) => "objets demandes",
            GossipUiEvent::Invalid => "refus",
        });
        *window = match event {
            GossipUiEvent::Gossip(msg) => GossipWindow::Menu(msg),
            GossipUiEvent::Complete => GossipWindow::Closed,
            GossipUiEvent::QuestDetails(details) => GossipWindow::Details(details),
            GossipUiEvent::OfferReward(offer) => GossipWindow::OfferReward(offer),
            GossipUiEvent::RequestItems(req) => GossipWindow::RequestItems(req),
            // TSK-365 -- rendu refusé par le serveur (SMSG_QUESTGIVER_QUEST_INVALID) : ferme le
            // dialogue plutôt que de laisser la dernière fenêtre affichée dans un état incohérent.
            GossipUiEvent::Invalid => GossipWindow::Closed,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_entities::NameplateStats;

    const LOUP: u64 = 0xF130_0000_0B4A_0001;

    /// TSK-1434 : un loup hostile s'attaque ; un PNJ a dialogue, un mort, un objet, un joueur ou une creature
    /// sans etat connu gardent l'interaction.
    #[test]
    fn tsk1434_le_clic_droit_attaque_un_ennemi_et_parle_aux_autres() {
        let loup = NameplateStats { health: Some(50), max_health: Some(50), level: Some(2), ..Default::default() };
        assert!(a_attaquer(LOUP, Some(&loup), false));
        let pnj = NameplateStats { npc_flags: Some(NPC_FLAG_GOSSIP), ..loup };
        assert!(!a_attaquer(LOUP, Some(&pnj), false), "PNJ a dialogue");
        let mort = NameplateStats { health: Some(0), ..loup };
        assert!(!a_attaquer(LOUP, Some(&mort), false), "cadavre : butin");
        let intouchable = NameplateStats { unit_flags: Some(0x2), ..loup };
        assert!(!a_attaquer(LOUP, Some(&intouchable), false), "UNIT_FLAG_NON_ATTACKABLE");
        assert!(!a_attaquer(LOUP, None, false), "etat inconnu");
        assert!(!a_attaquer(0xF110_0000_0000_0001, Some(&loup), false), "objet du monde");
        assert!(!a_attaquer(0x0000_0000_0000_0011, Some(&loup), false), "joueur");
    }

    /// TSK-1434 : le premier clic cible et attaque ; le second ne renvoie rien ; une autre cible relance.
    #[test]
    fn tsk1434_engager_cible_puis_attaque_une_seule_fois() {
        let (mut cible, mut auto) = (None, false);
        let c = engager(LOUP, &mut cible, &mut auto);
        assert!(matches!(c.as_slice(), [WorldCommand::SetSelection(LOUP), WorldCommand::AttackSwing(LOUP)]), "{} commandes", c.len());
        assert_eq!((cible, auto), (Some(LOUP), true));
        assert!(engager(LOUP, &mut cible, &mut auto).is_empty(), "deja en train de frapper ce loup");
        auto = false;
        assert!(matches!(engager(LOUP, &mut cible, &mut auto).as_slice(), [WorldCommand::AttackSwing(LOUP)]), "deja cible : reprend l'attaque");
        let autre = LOUP + 1;
        assert!(matches!(engager(autre, &mut cible, &mut auto).as_slice(), [WorldCommand::SetSelection(_), WorldCommand::AttackSwing(_)]));
    }
}
