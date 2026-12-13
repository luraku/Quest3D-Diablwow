//! TSK-991 etape 3 -- routage des evenements de la session 2 (conception § 2.4). Avant, tout ce
//! que la session 2 recevait hors des blocs d'objets etait jete. Chaque evenement est classe :
//! - `Monde` : ce qui decrit la scene commune (blocs d'objets par l'arbitre, destructions, noms) ;
//! - `Joueur` : ce qui est propre au joueur 2 (combat, recharges, barres, chat, progression,
//!   auras, quetes...) : file `FileDuJoueur2`, consommee par un gestionnaire reduit qui n'ecrit
//!   que dans le contexte du joueur 2 (`Contextes`) et `DonneesJoueur2`, jamais dans l'etat du
//!   client (`NextState<AppState>`), l'ambiance ou la musique du joueur 1 ;
//! - `Ignore` : ce que la session 1 fournit deja (heure, meteo, ambiance, phases, etats de
//!   l'avant-jeu...).
//!
//! Les champs prives du personnage 2 (XP, argent, inventaire, mana exacte), que l'arbitre
//! ecartait, sont fusionnes dans le `PlayerStats` de son contexte avant l'arbitrage.


use bevy::prelude::*;
use quest3d_net::world::update_object::ObjectUpdate;
use quest3d_net::world::WorldEvent;

// TSK-991 (2026-12-02) : table de classement, file et meme carte deplacees dans `quest3d-multi`.
pub use quest3d_multi::routage::{classer, meme_carte, Destination, FileDuJoueur2, COMBATS_GARDES};

/// TSK-991 etape 9 : bulles de discussion gardees pour la vue du joueur 2 (une par emetteur).
pub const BULLES_MAX: usize = 16;
#[cfg(test)]
use quest3d_multi::routage::FILE_MAX;

/// Fusionne dans `stats` les champs d'un bloc qui decrit le personnage `guid` lui-meme
/// (`Create` ou `Values`) ; rend vrai s'il l'a fait.
pub fn fusionner_les_champs_propres(update: &ObjectUpdate, guid: u64, stats: &mut crate::net_entities::PlayerStats) -> bool {
    match update {
        ObjectUpdate::Create { guid: g, fields, .. } | ObjectUpdate::Values { guid: g, fields } if *g == guid => {
            stats.merge(fields);
            true
        }
        _ => false,
    }
}

/// TSK-991 etape 9 : les competences (metiers) du personnage `guid` d'un bloc qui le decrit, pour les
/// fleches de recolte du joueur 2 ; rend vrai s'il l'a fait.
pub fn fusionner_les_competences_propres(update: &ObjectUpdate, guid: u64, competences: &mut crate::skills::PlayerSkills) -> bool {
    match update {
        ObjectUpdate::Create { guid: g, fields, .. } | ObjectUpdate::Values { guid: g, fields } if *g == guid => {
            competences.merge(fields);
            true
        }
        _ => false,
    }
}

/// TSK-991 decision 22 : le journal de quetes du personnage `guid` d'un bloc qui le decrit (journal et
/// suivi de sa VM) ; rend vrai s'il l'a fait.
pub fn fusionner_le_journal_propre(update: &ObjectUpdate, guid: u64, journal: &mut crate::net_entities::QuestLog) -> bool {
    match update {
        ObjectUpdate::Create { guid: g, fields, .. } | ObjectUpdate::Values { guid: g, fields } if *g == guid => {
            journal.merge(fields);
            true
        }
        _ => false,
    }
}

/// Le gestionnaire reduit du joueur 2 : vide sa file et met a jour son contexte (recharges, chat,
/// combat) et ses boutons. N'ecrit jamais dans les ressources du joueur 1.
pub fn gestionnaire_du_joueur_2_system(
    time: Res<Time>,
    mut file: ResMut<FileDuJoueur2>,
    mut contextes: ResMut<crate::contexte_joueur::Contextes>,
    mut donnees: ResMut<crate::ecran_partage::DonneesJoueur2>,
    noms: Option<Res<crate::net_entities::NameCache>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:gestionnaire_du_joueur_2");
    let Some(contexte) = contextes.du_joueur_mut(1) else {
        // Pas de contexte (hors ecran partage) : la file est videe sans effet.
        file.0.clear();
        return;
    };
    contexte.recharges.0.tick(time.delta_secs());
    if contexte.incantation.is_casting {
        contexte.incantation.elapsed += time.delta_secs();
    }
    for ev in file.0.drain(..) {
        traiter(ev, contexte, &mut donnees, noms.as_deref());
    }
}

/// TSK-991 etape 9 : l'incantation du joueur 2 s'interrompt quand il bouge, comme celle du joueur 1
/// (`spell_mechanics::update_player_casting_system`, qui ne lit que l'avatar et l'incantation du
/// joueur 1) : position de depart posee a l'annonce du serveur si sa barre ne l'a pas fait, avatar 2
/// a plus de `SEUIL_D_INTERRUPTION` d'elle : fin locale (`UNIT_SPELLCAST_INTERRUPTED` dans sa VM) et
/// annulation envoyee par sa session (`CMSG_CANCEL_CAST`), sinon le serveur irait au bout du sort.
pub fn interrompre_l_incantation_du_joueur_2_system(
    contextes: Option<ResMut<crate::contexte_joueur::Contextes>>,
    donnees: Option<ResMut<crate::ecran_partage::DonneesJoueur2>>,
    avatars: Query<&Transform, With<crate::sessions::AvatarSecondaire>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:interrompre_l_incantation_du_joueur_2");
    let (Some(mut contextes), Some(mut donnees)) = (contextes, donnees) else { return };
    let Some(contexte) = contextes.du_joueur_mut(1) else { return };
    let Some(ici) = avatars.iter().next().map(|t| t.translation) else { return };
    let incantation = &mut contexte.incantation;
    if std::mem::take(&mut donnees.depart_a_poser) && incantation.is_casting {
        incantation.start_pos = ici;
    }
    if quest3d_multi::entrees::incantation_interrompue(incantation.is_casting, incantation.interruptible_on_move, incantation.start_pos, ici) {
        let sort = incantation.spell_id;
        info!("[ecran partage] joueur 2 : incantation de #{sort} interrompue par le deplacement ({:.2} yd)", (ici - incantation.start_pos).length());
        incantation.interrompre_localement();
        contexte.connexion.send(quest3d_net::world::WorldCommand::AnnulerIncantation(sort));
    }
}

/// Un evenement `Joueur` applique au contexte du joueur 2 (fonction sans systeme, testee).
pub fn traiter(ev: WorldEvent, contexte: &mut crate::contexte_joueur::ContexteJoueur, donnees: &mut crate::ecran_partage::DonneesJoueur2, noms: Option<&crate::net_entities::NameCache>) {
    match ev {
        WorldEvent::ActionButtons(boutons) => {
            donnees.boutons = crate::hud_joueur_2::six_premiers(&boutons);
            // TSK-991 etape 6 : les barres de la VM 2 (`sync_lua_action_bars_system` de sa pile).
            contexte.grimoire.apply_server_action_buttons(&boutons);
        }
        WorldEvent::InitialSpells(sorts) => {
            contexte.grimoire.known_spells.clear();
            for sort in sorts {
                contexte.grimoire.add_spell(sort);
            }
        }
        // TSK-991 etape 6 : auras propres du joueur 2 (cadre des buffs et `UnitAura("player")` de la VM 2).
        WorldEvent::Aura(update) => {
            if update.target_guid == contexte.guid.0 && contexte.guid.0 != 0 {
                contexte.auras.apply_update(update);
            }
        }
        WorldEvent::AurasCompletes(guid, liste) => {
            if guid == contexte.guid.0 && guid != 0 {
                contexte.auras.auras = liste;
            }
        }
        WorldEvent::SpellCooldown { paires, .. } => {
            for (sort, ms) in paires {
                if ms > 0 {
                    contexte.recharges.trigger_cooldown(sort, ms as f32 / 1000.0, false);
                }
            }
        }
        WorldEvent::InitialSpellCooldowns(recharges) => {
            for r in recharges {
                let ms = r.cooldown_ms.max(if r.category_cooldown_ms == 0x8000_0000 { 0 } else { r.category_cooldown_ms });
                if ms > 1 {
                    contexte.recharges.trigger_cooldown(r.spell_id, ms as f32 / 1000.0, false);
                }
            }
        }
        WorldEvent::CooldownCleared(sort) | WorldEvent::RechargeEffacee { spell_id: sort, .. } => {
            contexte.recharges.0.cooldowns.remove(&sort);
        }
        WorldEvent::ChatMessage(m) => {
            let auteur = m.sender_name.clone().or_else(|| noms.and_then(|n| n.players.get(&m.sender_guid).cloned())).unwrap_or_default();
            // TSK-991 etape 9 : bulle au-dessus de l'emetteur dans la vue du joueur 2 (comme le joueur 1,
            // `net_movement` : tout message d'un emetteur connu ; dessinee s'il est dans la scene).
            if m.sender_guid != 0 {
                donnees.bulles.retain(|b| b.sender_guid != m.sender_guid);
                donnees.bulles.push(crate::chat_ui::ChatBubbleItem {
                    sender_guid: m.sender_guid,
                    text: m.text.clone(),
                    color: crate::chat_ui::color_for_chat_type(m.chat_type),
                    timer: Timer::from_seconds(7.0, TimerMode::Once),
                });
                if donnees.bulles.len() > BULLES_MAX {
                    donnees.bulles.remove(0);
                }
            }
            // TSK-991 decision 22 : un message type (dire, crier, groupe, canal, chuchotement...), comme
            // le joueur 1 (`net_movement`) : la discussion FrameXML de sa VM le range par canal
            // (`CHAT_MSG_*`). Son propre message porte son nom.
            let auteur = if m.sender_guid != 0 && m.sender_guid == contexte.guid.0 && !contexte.apparence.name.is_empty() { contexte.apparence.name.clone() } else { auteur };
            contexte.chat.push(crate::chat_ui::ChatMessageEntry {
                sender_name: auteur,
                sender_guid: m.sender_guid,
                channel_name: m.channel_name,
                color: crate::chat_ui::color_for_chat_type(m.chat_type),
                chat_type: m.chat_type,
                text: m.text,
                timestamp: String::new(),
            });
        }
        // TSK-991 decision 22 : son butin (fenetre de butin de sa VM), libere par sa session quand il
        // est vide, comme celui du joueur 1 (`loot_ui::apply_loot_events_system`, sans ramassage
        // automatique : sa VM n'a pas les variables du joueur 1).
        WorldEvent::Loot(butin) => {
            crate::loot_ui::appliquer(&mut contexte.butin, crate::loot_ui::LootUiEvent::Open(butin));
        }
        WorldEvent::LootRemoved(emplacement) => {
            if let Some(source) = crate::loot_ui::appliquer(&mut contexte.butin, crate::loot_ui::LootUiEvent::Removed(emplacement)) {
                info!("[ecran partage] joueur 2 : butin vide, liberation de 0x{source:X}");
                contexte.connexion.send(quest3d_net::world::WorldCommand::LootRelease(source));
            }
        }
        // TSK-991 decision 22 : ses dialogues et quetes (`QuestFrame`, `GossipFrame` de sa VM), comme
        // `gossip_ui::apply_gossip_events_system` pour le joueur 1.
        WorldEvent::Gossip(menu) => contexte.dialogue = crate::gossip_ui::GossipWindow::Menu(menu),
        WorldEvent::GossipComplete | WorldEvent::QuestInvalid { .. } => contexte.dialogue = crate::gossip_ui::GossipWindow::Closed,
        WorldEvent::QuestDetails(d) => contexte.dialogue = crate::gossip_ui::GossipWindow::Details(*d),
        WorldEvent::QuestOfferReward(r) => contexte.dialogue = crate::gossip_ui::GossipWindow::OfferReward(*r),
        WorldEvent::QuestRequestItems(r) => contexte.dialogue = crate::gossip_ui::GossipWindow::RequestItems(r),
        WorldEvent::QuestComplete { quest_id, .. } => {
            contexte.journal.remove_by_quest_id(quest_id);
            contexte.quetes_finies.quest_ids.insert(quest_id);
        }
        WorldEvent::QuestsCompleted(ids) => {
            contexte.quetes_finies.quest_ids.extend(ids);
            contexte.quetes_finies.initial_query_sent = true;
        }
        // TSK-991 decision 22 : ses mises aux des (`GroupLootFrame` de sa VM).
        WorldEvent::Groupe(g) => {
            use quest3d_net::world::groupe::EvenementGroupe as E;
            if matches!(g, E::DebutJet { .. } | E::JetGagne { .. } | E::TousOntPasse { .. }) && donnees.jets.len() < crate::ecran_partage::JETS_MAX {
                donnees.jets.push(g);
            }
        }
        // TSK-991 etape 9 : `!` / `?` des donneurs de quete vus par le joueur 2.
        WorldEvent::QuestgiverStatus { npc_guid, status } => {
            donnees.statuts_de_quete.insert(npc_guid, status);
        }
        WorldEvent::GainDXp(g) => contexte.chat.push_system(&format!("Joueur 2 : +{} XP", g.total)),
        WorldEvent::MonteeDeNiveau(n) => contexte.chat.push_system(&format!("Joueur 2 : niveau {} atteint", n.niveau)),
        // TSK-991 decision 17 : sa meteo (comme `net_movement` pour le joueur 1).
        WorldEvent::Weather { weather_type, grade, abrupt } => {
            donnees.meteo.weather_type = crate::sky::type_depuis_etat_du_serveur(weather_type);
            donnees.meteo.target_grade = grade;
            if abrupt {
                donnees.meteo.current_grade = grade;
            }
        }
        WorldEvent::Combat(c) => {
            if incantation_du_joueur_2(&c, contexte) {
                donnees.depart_a_poser = true;
            }
            // TSK-991 decision 19 : ses sons de combat (joues par `son_a_deux::sons_du_joueur_2_system`).
            if let Some(cle) = quest3d_multi::son::cle_de_combat(&c) {
                for son in quest3d_multi::son::sons_du_joueur_2(&c, contexte.guid.0) {
                    if donnees.sons_de_combat.len() < crate::ecran_partage::SONS_MAX {
                        donnees.sons_de_combat.push((cle, son));
                    }
                }
            }
            if contexte.combat.0.len() >= COMBATS_GARDES {
                contexte.combat.0.pop_front();
            }
            contexte.combat.0.push_back(*c);
        }
        // Les autres evenements du joueur 2 (familles absentes de sa VM : marchand, banque, metiers...)
        // sont lus et laisses.
        _ => {}
    }
}

/// TSK-991 etape 6 : l'incantation du joueur 2 (barre d'incantation de la VM 2 :
/// `UNIT_SPELLCAST_START`, `_STOP`, `_FAILED`, `_INTERRUPTED` par `sync_lua_casting_bar_system`),
/// depuis les annonces du serveur a sa session, comme celle du joueur 1 (`net_entities`).
///
/// TSK-991 etape 9 : rend vrai quand une incantation nait de l'annonce du serveur (et non du lancement
/// par sa barre, qui a deja pose sa position de depart) : elle est interruptible au mouvement, comme
/// celle du joueur 1 (`net_entities`, `SMSG_SPELL_START`), et sa position de depart reste a poser.
pub fn incantation_du_joueur_2(c: &quest3d_net::world::combat::CombatEvent, contexte: &mut crate::contexte_joueur::ContexteJoueur) -> bool {
    use crate::spell_mechanics::{FinIncantation, MotifFin};
    use quest3d_net::world::combat::CombatEvent;
    let moi = contexte.guid.0;
    let incantation = &mut contexte.incantation;
    let finir = |motif: MotifFin, spell_id: u32, incantation: &mut crate::spell_mechanics::PlayerCastingState| {
        if incantation.is_casting && incantation.spell_id == spell_id {
            incantation.is_casting = false;
            incantation.fins.push(FinIncantation { motif, spell_id, nom: incantation.spell_name.clone() });
        }
    };
    match c {
        CombatEvent::SpellStart { caster_guid, spell_id, cast_time, .. } if *caster_guid == moi && moi != 0 => {
            if incantation.is_casting && incantation.spell_id == *spell_id {
                incantation.cast_time = *cast_time as f32 / 1000.0;
            } else if *cast_time > 0 {
                incantation.is_casting = true;
                incantation.spell_id = *spell_id;
                incantation.spell_name = crate::spell_ui::spell_info(*spell_id).0.to_string();
                incantation.cast_time = *cast_time as f32 / 1000.0;
                incantation.elapsed = 0.0;
                incantation.interruptible_on_move = true;
                incantation.is_hearthstone = false;
                incantation.is_group_portal = false;
                return true;
            }
        }
        CombatEvent::SpellGo { caster_guid, spell_id, .. } if *caster_guid == moi && moi != 0 => {
            if incantation.is_casting && incantation.spell_id == *spell_id {
                incantation.is_casting = false;
            }
        }
        CombatEvent::SpellFailure { caster_guid, spell_id, .. } if *caster_guid == moi && moi != 0 => finir(MotifFin::Interruption, *spell_id, incantation),
        // `SMSG_CAST_FAILED` n'est envoye qu'au lanceur : a la session 2, c'est le joueur 2.
        CombatEvent::CastFailed { spell_id, .. } => finir(MotifFin::Echec, *spell_id, incantation),
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::update_object::{ObjectType, UpdateFields};

    /// TSK-991 etape 3 : un bloc `Values` du guid de la session 2 va dans les stats du joueur 2
    /// (XP, argent, vie), pas ceux d'une autre entite.
    #[test]
    fn un_bloc_du_guid_2_remplit_les_stats_du_joueur_2() {
        let mut stats = crate::net_entities::PlayerStats::default();
        let fields = UpdateFields { health: Some(70), max_health: Some(90), xp: Some(1234), coinage: Some(5678), ..Default::default() };
        let bloc = ObjectUpdate::Values { guid: 2, fields: fields.clone() };
        assert!(!fusionner_les_champs_propres(&bloc, 3, &mut stats), "autre guid : rien");
        assert_eq!(stats.health, None);
        assert!(fusionner_les_champs_propres(&bloc, 2, &mut stats));
        assert_eq!((stats.health, stats.max_health, stats.xp, stats.coinage), (Some(70), Some(90), Some(1234), Some(5678)));
        let creation = ObjectUpdate::Create { guid: 2, object_type: ObjectType::Player, position: None, fields: UpdateFields { level: Some(9), ..Default::default() } };
        assert!(fusionner_les_champs_propres(&creation, 2, &mut stats));
        assert_eq!((stats.level, stats.health), (Some(9), Some(70)), "fusion, pas remplacement");
    }

    /// TSK-991 etape 3 : le gestionnaire reduit ecrit recharges, boutons, chat et combat du
    /// joueur 2 dans son contexte, et sa file est bornee.
    #[test]
    fn le_gestionnaire_reduit_remplit_le_contexte_du_joueur_2() {
        use quest3d_net::world::spell::ActionButton;
        let mut contexte = crate::contexte_joueur::ContexteJoueur::neuf(crate::gui_bridge::LuaRuntime::default());
        let mut donnees = crate::ecran_partage::DonneesJoueur2::default();
        traiter(WorldEvent::ActionButtons(vec![(0, ActionButton::Spell(133)), (3, ActionButton::Spell(116))]), &mut contexte, &mut donnees, None);
        assert_eq!(donnees.boutons[0], Some(ActionButton::Spell(133)));
        assert_eq!(donnees.boutons[3], Some(ActionButton::Spell(116)));
        traiter(WorldEvent::SpellCooldown { guid: 2, paires: vec![(133, 8000)] }, &mut contexte, &mut donnees, None);
        assert_eq!(contexte.recharges.get_remaining(133).map(|r| r.1), Some(8.0));
        traiter(WorldEvent::CooldownCleared(133), &mut contexte, &mut donnees, None);
        assert_eq!(contexte.recharges.get_remaining(133), None);
        traiter(WorldEvent::GainDXp(quest3d_net::world::progression::GainDXp { victime: 9, total: 45, par_un_combat: true, base: 45 }), &mut contexte, &mut donnees, None);
        assert!(contexte.chat.messages.back().is_some_and(|m| m.text.contains("+45 XP")));
        let mut file = FileDuJoueur2::default();
        for _ in 0..FILE_MAX + 10 {
            file.pousser(WorldEvent::GossipComplete);
        }
        assert_eq!(file.0.len(), FILE_MAX);
        assert!(meme_carte(Some(0), Some(0)) && !meme_carte(Some(0), Some(1)) && meme_carte(None, Some(1)) && meme_carte(Some(0), None));
    }

    /// TSK-991 etape 6 : auras, incantation et barres du joueur 2 vont a son contexte (pile du joueur 2) ;
    /// celles d'une autre unite non.
    #[test]
    fn tsk991_6_auras_incantation_et_barres_du_joueur_2() {
        use quest3d_net::world::auras::{AuraInfo, AuraUpdate};
        use quest3d_net::world::combat::{CombatEvent, SpellCastTargets};
        use quest3d_net::world::spell::ActionButton;
        let mut contexte = crate::contexte_joueur::ContexteJoueur::neuf(crate::gui_bridge::LuaRuntime::default());
        contexte.guid = crate::net_shared::LocalPlayerGuid(2);
        let mut donnees = crate::ecran_partage::DonneesJoueur2::default();
        let aura = |cible: u64, sort: u32| AuraUpdate { target_guid: cible, slot: 1, aura: Some(AuraInfo { slot: 1, spell_id: sort, flags: 0, level: 1, stacks: 1, duration_ms: 0, remaining_ms: 0, is_debuff: false, caster_guid: cible }) };
        traiter(WorldEvent::Aura(aura(9, 1)), &mut contexte, &mut donnees, None);
        assert!(contexte.auras.auras.is_empty(), "aura d'une autre unite");
        traiter(WorldEvent::Aura(aura(2, 1459)), &mut contexte, &mut donnees, None);
        assert_eq!(contexte.auras.auras.iter().map(|a| a.spell_id).collect::<Vec<_>>(), vec![1459]);
        traiter(WorldEvent::ActionButtons(vec![(0, ActionButton::Spell(133))]), &mut contexte, &mut donnees, None);
        assert_eq!(contexte.grimoire.bars[0].slots[0], Some(crate::spell_ui::ActionSlot::Spell(133)));
        let debut = |lanceur: u64| WorldEvent::Combat(Box::new(CombatEvent::SpellStart { caster_guid: lanceur, spell_id: 133, cast_time: 2500, cast_count: 0, targets: SpellCastTargets::default() }));
        traiter(debut(9), &mut contexte, &mut donnees, None);
        assert!(!contexte.incantation.is_casting, "incantation d'une autre unite");
        traiter(debut(2), &mut contexte, &mut donnees, None);
        assert!(contexte.incantation.is_casting && contexte.incantation.spell_id == 133 && (contexte.incantation.cast_time - 2.5).abs() < 1e-6);
        traiter(WorldEvent::Combat(Box::new(CombatEvent::SpellFailure { caster_guid: 2, cast_count: 0, spell_id: 133, result: 0, autres: false })), &mut contexte, &mut donnees, None);
        assert!(!contexte.incantation.is_casting);
        assert_eq!(contexte.incantation.fins.first().map(|f| f.motif), Some(crate::spell_mechanics::MotifFin::Interruption));
    }

    /// Une `App` avec le contexte du joueur 2 (connexion de test), ses donnees, son avatar en `ici` et
    /// le systeme d'interruption ; rend le recepteur des commandes de sa session.
    fn app_incantation(ici: Vec3) -> (App, std::sync::mpsc::Receiver<quest3d_net::world::WorldCommand>) {
        let mut contexte = crate::contexte_joueur::ContexteJoueur::neuf(crate::gui_bridge::LuaRuntime::default());
        contexte.guid = crate::net_shared::LocalPlayerGuid(2);
        let (tx, rx) = std::sync::mpsc::channel();
        let (_tx_ev, rx_ev) = std::sync::mpsc::channel();
        *contexte.connexion.handle.lock().unwrap() = Some(quest3d_net::world::WorldHandle { events_rx: rx_ev, commands_tx: tx });
        let mut contextes = crate::contexte_joueur::Contextes::default();
        contextes.ajouter(1, contexte);
        let mut app = App::new();
        app.insert_resource(contextes)
            .init_resource::<crate::ecran_partage::DonneesJoueur2>()
            .add_systems(Update, interrompre_l_incantation_du_joueur_2_system);
        app.world_mut().spawn((Transform::from_translation(ici), crate::sessions::AvatarSecondaire));
        (app, rx)
    }

    fn deplacer_l_avatar_2(app: &mut App, ici: Vec3) {
        let w = app.world_mut();
        let mut q = w.query_filtered::<&mut Transform, With<crate::sessions::AvatarSecondaire>>();
        q.single_mut(w).unwrap().translation = ici;
    }

    /// TSK-991 etape 9 : une incantation du joueur 2 annoncee par le serveur prend la position de son
    /// avatar comme depart ; immobile ou sous le seuil, elle continue ; quand il bouge, elle s'arrete
    /// (fin « interruption » pour sa VM) et l'annulation part par sa session. Le joueur 1 n'est pas touche.
    #[test]
    fn tsk991_9_l_incantation_du_joueur_2_s_interrompt_quand_il_bouge() {
        use quest3d_net::world::combat::{CombatEvent, SpellCastTargets};
        let depart = Vec3::new(100_010.0, 4.0, -30.0);
        let (mut app, rx) = app_incantation(depart);
        {
            let w = app.world_mut();
            let mut contextes = w.resource_mut::<crate::contexte_joueur::Contextes>();
            let mut donnees = crate::ecran_partage::DonneesJoueur2::default();
            let c = contextes.du_joueur_mut(1).unwrap();
            traiter(WorldEvent::Combat(Box::new(CombatEvent::SpellStart { caster_guid: 2, spell_id: 133, cast_time: 2500, cast_count: 0, targets: SpellCastTargets::default() })), c, &mut donnees, None);
            assert!(c.incantation.is_casting && c.incantation.interruptible_on_move);
            assert!(donnees.depart_a_poser, "depart a poser depuis l'avatar 2");
            w.insert_resource(donnees);
        }
        app.update();
        let incantation = |app: &App| app.world().resource::<crate::contexte_joueur::Contextes>().du_joueur(1).unwrap().incantation.clone();
        assert_eq!(incantation(&app).start_pos, depart);
        assert!(incantation(&app).is_casting, "immobile : continue");
        deplacer_l_avatar_2(&mut app, depart + Vec3::new(0.2, 0.0, 0.0));
        app.update();
        assert!(incantation(&app).is_casting, "sous le seuil : continue");
        assert!(rx.try_recv().is_err());
        deplacer_l_avatar_2(&mut app, depart + Vec3::new(0.0, 0.0, 1.5));
        app.update();
        let fin = incantation(&app);
        assert!(!fin.is_casting, "deplacement : interrompue");
        assert_eq!(fin.fins.last().map(|f| (f.motif, f.spell_id)), Some((crate::spell_mechanics::MotifFin::Interruption, 133)));
        assert!(matches!(rx.try_recv(), Ok(quest3d_net::world::WorldCommand::AnnulerIncantation(133))), "annulation par la session 2");
        // Le joueur 1 (ressource du monde, absente ici) n'a pas d'incantation touchee.
        assert!(app.world().get_resource::<crate::spell_mechanics::PlayerCastingState>().is_none());
        // Sans contexte 2 (un joueur), le systeme ne fait rien.
        let mut seul = App::new();
        seul.add_systems(Update, interrompre_l_incantation_du_joueur_2_system);
        seul.update();
    }

    /// TSK-991 etape 9 : les etats de quete et les bulles recus par la session 2 vont aux donnees du
    /// joueur 2 (pas aux `QuestgiverStatuses` / `ChatBubbles` du joueur 1) ; une bulle par emetteur.
    #[test]
    fn tsk991_9_quetes_et_bulles_du_joueur_2() {
        use quest3d_net::world::chat::ChatMessage;
        let mut contexte = crate::contexte_joueur::ContexteJoueur::neuf(crate::gui_bridge::LuaRuntime::default());
        let mut donnees = crate::ecran_partage::DonneesJoueur2::default();
        traiter(WorldEvent::QuestgiverStatus { npc_guid: 7, status: 8 }, &mut contexte, &mut donnees, None);
        assert_eq!(donnees.statuts_de_quete.get(&7), Some(&8));
        let message = |texte: &str| WorldEvent::ChatMessage(ChatMessage { chat_type: 0, language: 0, sender_guid: 9, sender_name: None, channel_name: None, text: texte.into(), tag: 0 });
        traiter(message("Bonjour"), &mut contexte, &mut donnees, None);
        traiter(message("Encore"), &mut contexte, &mut donnees, None);
        assert_eq!(donnees.bulles.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), vec!["Encore"]);
        assert_eq!(classer(&WorldEvent::QuestgiverStatus { npc_guid: 7, status: 8 }), Destination::Joueur);
    }

    /// TSK-991 decisions 17 et 19 : la meteo recue par la session 2 et ses sons de combat vont a ses donnees,
    /// pas au joueur 1.
    #[test]
    fn tsk991_17_19_meteo_et_sons_du_joueur_2_vont_a_ses_donnees() {
        use quest3d_net::world::combat::CombatEvent;
        let mut contexte = crate::contexte_joueur::ContexteJoueur::neuf(crate::gui_bridge::LuaRuntime::default());
        contexte.guid = crate::net_shared::LocalPlayerGuid(2);
        let mut donnees = crate::ecran_partage::DonneesJoueur2::default();
        traiter(WorldEvent::Weather { weather_type: 86, grade: 0.8, abrupt: false }, &mut contexte, &mut donnees, None);
        assert_eq!(donnees.meteo.weather_type, crate::sky::WEATHER_TYPE_STORM);
        assert_eq!((donnees.meteo.target_grade, donnees.meteo.current_grade), (0.8, 0.0));
        traiter(WorldEvent::Weather { weather_type: 7, grade: 0.5, abrupt: true }, &mut contexte, &mut donnees, None);
        assert_eq!((donnees.meteo.weather_type, donnees.meteo.current_grade), (crate::sky::WEATHER_TYPE_SNOW, 0.5));
        let coup = |a: u64, v: u64| WorldEvent::Combat(Box::new(CombatEvent::Damage { attacker_guid: a, victim_guid: v, total_damage: 3, crit: true, miss: false }));
        traiter(coup(2, 9), &mut contexte, &mut donnees, None);
        traiter(coup(1, 9), &mut contexte, &mut donnees, None);
        assert_eq!(donnees.sons_de_combat.len(), 1, "seul le coup du joueur 2");
        assert_eq!(donnees.sons_de_combat[0].1, quest3d_multi::son::SonDeCombat::Melee { coup_porte: true, crit: true });
        for _ in 0..crate::ecran_partage::SONS_MAX + 5 {
            traiter(coup(2, 9), &mut contexte, &mut donnees, None);
        }
        assert_eq!(donnees.sons_de_combat.len(), crate::ecran_partage::SONS_MAX, "borne");
    }
}
