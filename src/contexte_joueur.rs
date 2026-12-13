//! TSK-991 etape 1 -- le contexte d'un joueur : les ressources propres a un joueur (moteur Lua,
//! interface, caracteristiques, connexion, guid, statut, position, intention de mouvement,
//! recharges, chat, cible, files d'evenements, controle), regroupees pour etre echangees avec
//! celles du monde avant d'executer la pile des systemes pour le joueur 2.
//!
//! Les systemes existants ne changent pas : ils lisent toujours `Res<PlayerStats>`,
//! `Res<LuaRuntime>`... ; c'est `basculer` qui decide de quel joueur ces ressources parlent.
//! Le contexte range dans `Contextes::ranges[i]` est celui du joueur `i` tant qu'il n'est pas
//! actif ; quand `i` devient actif, la case `i` recoit a la place le contexte du joueur qui l'etait.
//!
//! TSK-991 etape 6 : l'echange ne marque plus les ressources modifiees
//! (`quest3d_multi::contexte::echanger_sans_marque`) : chaque contexte garde ses marques de
//! changement, les systemes du joueur 1 qui testent `is_changed()` ne voient pas la pile du joueur 2.
//! Le contexte porte aussi ce que lisent les systemes de cette pile (`pile_joueur_2.rs`) :
//! apparence (nom, race, classe), incantation, grimoire et barres, auras.
//!
//! TSK-991 decision 22 : et ce que lisent les familles en plus de la VM 2 (sacs, dialogues, journal,
//! butin, discussion) : un registre des familles propre a la VM 2, l'etat de ses sacs, de son butin,
//! de son dialogue, son journal, ses quetes finies, et sa file d'evenements d'interface.

use bevy::prelude::*;

use crate::chat_ui::ChatLog;
use crate::combat_target::CurrentTarget;
use crate::familles_reseau::EvenementsDesFamilles;
use crate::gui_bridge::LuaRuntime;
use crate::guilde::EvenementsGuilde;
use crate::net_entities::{PendingCombatEvents, PlayerStats};
use crate::net_movement::IntentionDeMouvement;
use crate::net_shared::{LocalPlayerGuid, PlayerWorldPos, WorldConnection, WorldStatusRes};
use crate::settings::ControleDuJoueur;
use crate::social::EvenementsSociaux;
use crate::auras::PlayerAuras;
use crate::net_movement::LocalPlayerAppearance;
use crate::spell_mechanics::{PlayerCastingState, SpellCooldowns};
use crate::spell_ui::Spellbook;
use crate::gossip_ui::GossipWindow;
use crate::gui_host::{BagsUiConfig, UiFamilyRegistry};
use crate::inventory::InventoryOpen;
use crate::loot_ui::LootWindowState;
use crate::net_entities::QuestLog;
use crate::quest_tracker::CompletedQuests;
use bevy::ecs::message::Messages;
use quest3d_gui::input::GuiInputEvent;
use quest3d_gui::GuiState;
use quest3d_multi::contexte::{echanger_sans_marque, Marques};

/// Les ressources propres a un joueur.
pub struct ContexteJoueur {
    pub lua: LuaRuntime,
    pub gui: GuiState,
    pub stats: PlayerStats,
    pub connexion: WorldConnection,
    pub guid: LocalPlayerGuid,
    pub statut: WorldStatusRes,
    pub position: PlayerWorldPos,
    pub intention: IntentionDeMouvement,
    pub recharges: SpellCooldowns,
    pub chat: ChatLog,
    pub cible: CurrentTarget,
    pub sociaux: EvenementsSociaux,
    pub familles: EvenementsDesFamilles,
    pub guilde: EvenementsGuilde,
    pub combat: PendingCombatEvents,
    pub controle: ControleDuJoueur,
    /// TSK-991 etape 6 : lus par la pile du joueur 2 (`sync_lua_player_system`, `_casting_bar_`,
    /// `_action_bars_`, `sync_lua_auras_system`).
    pub apparence: LocalPlayerAppearance,
    pub incantation: PlayerCastingState,
    pub grimoire: Spellbook,
    pub auras: PlayerAuras,
    /// TSK-991 decision 22 : lus par les familles en plus de la VM 2 (sacs, dialogues, journal,
    /// butin) : ouverture des sacs, empreintes de leur synchronisation, registre des familles de la VM,
    /// butin ouvert, dialogue ouvert, journal du serveur, quetes finies, et la file des evenements
    /// d'interface (`GuiInputEvent`) lue par les synchronisations (clic sur le sac a dos...).
    pub inventaire_ouvert: InventoryOpen,
    pub config_des_sacs: BagsUiConfig,
    pub registre: UiFamilyRegistry,
    pub butin: LootWindowState,
    pub dialogue: GossipWindow,
    pub journal: QuestLog,
    pub quetes_finies: CompletedQuests,
    pub entrees_gui: Messages<GuiInputEvent>,
    /// Marques de changement des ressources rangees (etape 6).
    pub marques: Marques,
}

impl ContexteJoueur {
    /// Un contexte neuf autour d'un moteur Lua (sans FrameXML charge : etape 2).
    pub fn neuf(lua: LuaRuntime) -> Self {
        Self {
            lua,
            gui: GuiState::default(),
            stats: PlayerStats::default(),
            connexion: WorldConnection::default(),
            guid: LocalPlayerGuid::default(),
            statut: WorldStatusRes::default(),
            position: PlayerWorldPos::default(),
            intention: IntentionDeMouvement::default(),
            recharges: SpellCooldowns::default(),
            chat: ChatLog::default(),
            cible: CurrentTarget::default(),
            sociaux: EvenementsSociaux::default(),
            familles: EvenementsDesFamilles::default(),
            guilde: EvenementsGuilde::default(),
            combat: PendingCombatEvents::default(),
            controle: ControleDuJoueur::default(),
            apparence: LocalPlayerAppearance::default(),
            incantation: PlayerCastingState::default(),
            grimoire: Spellbook::default(),
            auras: PlayerAuras::default(),
            inventaire_ouvert: InventoryOpen::default(),
            config_des_sacs: BagsUiConfig::default(),
            registre: UiFamilyRegistry::default(),
            butin: LootWindowState::default(),
            dialogue: GossipWindow::default(),
            journal: QuestLog::default(),
            quetes_finies: CompletedQuests::default(),
            entrees_gui: Messages::default(),
            marques: Marques::default(),
        }
    }

    /// Echange chaque champ avec la ressource du monde, sans marque de changement (etape 6) ; une
    /// ressource absente est creee a partir du champ (le champ recoit alors sa valeur par defaut).
    pub fn echanger(&mut self, world: &mut World) {
        let m = &mut self.marques;
        echanger_sans_marque(world, &mut self.lua, m, LuaRuntime::default);
        echanger_sans_marque(world, &mut self.gui, m, GuiState::default);
        echanger_sans_marque(world, &mut self.stats, m, PlayerStats::default);
        echanger_sans_marque(world, &mut self.connexion, m, WorldConnection::default);
        echanger_sans_marque(world, &mut self.guid, m, LocalPlayerGuid::default);
        echanger_sans_marque(world, &mut self.statut, m, WorldStatusRes::default);
        echanger_sans_marque(world, &mut self.position, m, PlayerWorldPos::default);
        echanger_sans_marque(world, &mut self.intention, m, IntentionDeMouvement::default);
        echanger_sans_marque(world, &mut self.recharges, m, SpellCooldowns::default);
        echanger_sans_marque(world, &mut self.chat, m, ChatLog::default);
        echanger_sans_marque(world, &mut self.cible, m, CurrentTarget::default);
        echanger_sans_marque(world, &mut self.sociaux, m, EvenementsSociaux::default);
        echanger_sans_marque(world, &mut self.familles, m, EvenementsDesFamilles::default);
        echanger_sans_marque(world, &mut self.guilde, m, EvenementsGuilde::default);
        echanger_sans_marque(world, &mut self.combat, m, PendingCombatEvents::default);
        echanger_sans_marque(world, &mut self.controle, m, ControleDuJoueur::default);
        echanger_sans_marque(world, &mut self.apparence, m, LocalPlayerAppearance::default);
        echanger_sans_marque(world, &mut self.incantation, m, PlayerCastingState::default);
        echanger_sans_marque(world, &mut self.grimoire, m, Spellbook::default);
        echanger_sans_marque(world, &mut self.auras, m, PlayerAuras::default);
        echanger_sans_marque(world, &mut self.inventaire_ouvert, m, InventoryOpen::default);
        echanger_sans_marque(world, &mut self.config_des_sacs, m, BagsUiConfig::default);
        echanger_sans_marque(world, &mut self.registre, m, UiFamilyRegistry::default);
        echanger_sans_marque(world, &mut self.butin, m, LootWindowState::default);
        echanger_sans_marque(world, &mut self.dialogue, m, GossipWindow::default);
        echanger_sans_marque(world, &mut self.journal, m, QuestLog::default);
        echanger_sans_marque(world, &mut self.quetes_finies, m, CompletedQuests::default);
        echanger_sans_marque(world, &mut self.entrees_gui, m, Messages::default);
    }
}

/// Les contextes ranges (hors du monde) et l'indice du joueur dont les ressources sont en place.
#[derive(Resource, Default)]
pub struct Contextes {
    pub ranges: Vec<Option<ContexteJoueur>>,
    pub actif: u8,
}

impl Contextes {
    /// Range le contexte neuf du joueur `indice` (sans effet s'il existe deja).
    pub fn ajouter(&mut self, indice: u8, contexte: ContexteJoueur) {
        let i = indice as usize;
        if self.ranges.len() <= i {
            self.ranges.resize_with(i + 1, || None);
        }
        if self.ranges[i].is_none() {
            self.ranges[i] = Some(contexte);
        }
    }

    /// TSK-991 : le contexte range du joueur `indice` (aucun s'il est actif ou inconnu).
    pub fn du_joueur(&self, indice: u8) -> Option<&ContexteJoueur> {
        self.ranges.get(indice as usize).and_then(Option::as_ref)
    }

    pub fn du_joueur_mut(&mut self, indice: u8) -> Option<&mut ContexteJoueur> {
        self.ranges.get_mut(indice as usize).and_then(Option::as_mut)
    }

    pub fn a_le_joueur(&self, indice: u8) -> bool {
        indice == self.actif || self.ranges.get(indice as usize).is_some_and(Option::is_some)
    }
}

/// Met en place les ressources du joueur `indice` ; celles du joueur actif sont rangees a sa place.
/// Rend faux si ce joueur n'a pas de contexte.
pub fn basculer(world: &mut World, indice: u8) -> bool {
    let actif = world.resource::<Contextes>().actif;
    if actif == indice {
        return true;
    }
    let contexte = world.resource_mut::<Contextes>().ranges.get_mut(indice as usize).and_then(Option::take);
    let Some(mut contexte) = contexte else { return false };
    contexte.echanger(world);
    let mut contextes = world.resource_mut::<Contextes>();
    let case = actif as usize;
    if contextes.ranges.len() <= case {
        contextes.ranges.resize_with(case + 1, || None);
    }
    contextes.ranges[case] = Some(contexte);
    contextes.actif = indice;
    true
}

/// Cree le contexte du joueur 2 des qu'une seconde session existe en ecran partage (moteur Lua
/// neuf, sans FrameXML : la VM 2 reduite, chargee hors du thread principal, le remplace a son
/// arrivee, `pile_joueur_2::recevoir_la_vm_2_system`).
pub fn preparer_le_contexte_du_joueur_2_system(world: &mut World) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:preparer_le_contexte_du_joueur_2");
    let voulu = world.get_resource::<crate::ecran_partage::EcranPartage>().is_some_and(|e| e.actif)
        && world.get_resource::<crate::sessions::Sessions>().is_some_and(|s| !s.secondaires.is_empty());
    if !voulu || world.resource::<Contextes>().a_le_joueur(1) {
        return;
    }
    let lua = LuaRuntime::default();
    world.resource_mut::<Contextes>().ajouter(1, ContexteJoueur::neuf(lua));
    info!("[contexte] contexte du joueur 2 cree (moteur Lua neuf)");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monde() -> World {
        let mut world = World::new();
        world.insert_resource(Contextes::default());
        world.insert_resource(LocalPlayerGuid(1));
        world.insert_resource(PlayerStats::default());
        world.insert_resource(CurrentTarget(Some(7)));
        let mut chat = ChatLog::default();
        chat.push_system("joueur 1");
        world.insert_resource(chat);
        world.insert_resource(LuaRuntime::default());
        world
    }

    #[test]
    fn basculer_echange_les_ressources_et_les_rend() {
        let mut world = monde();
        let mut deux = ContexteJoueur::neuf(LuaRuntime::default());
        deux.guid = LocalPlayerGuid(2);
        deux.chat.push_system("joueur 2");
        world.resource_mut::<Contextes>().ajouter(1, deux);
        assert!(!basculer(&mut world, 3), "pas de joueur 3");
        assert!(basculer(&mut world, 1));
        assert_eq!(world.resource::<LocalPlayerGuid>().0, 2);
        assert_eq!(world.resource::<CurrentTarget>().0, None, "la cible du joueur 2 est vide");
        assert!(world.resource::<ChatLog>().messages.back().is_some_and(|m| m.text == "joueur 2"));
        // Les ressources absentes du monde sont creees.
        assert!(world.get_resource::<GuiState>().is_some());
        assert!(world.get_resource::<WorldConnection>().is_some());
        assert_eq!(world.resource::<Contextes>().actif, 1);
        // Le joueur 1 est range a la case 1 pendant que le 2 est actif, puis revient.
        assert!(basculer(&mut world, 1), "deja actif : sans effet");
        assert!(basculer(&mut world, 0));
        assert_eq!(world.resource::<LocalPlayerGuid>().0, 1);
        assert_eq!(world.resource::<CurrentTarget>().0, Some(7));
        assert!(world.resource::<ChatLog>().messages.back().is_some_and(|m| m.text == "joueur 1"));
        assert!(world.resource::<Contextes>().a_le_joueur(1));
        assert_eq!(world.resource::<Contextes>().actif, 0);
    }
}
