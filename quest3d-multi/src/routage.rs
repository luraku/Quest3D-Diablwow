//! Evenements de la session 2 (TSK-991 etapes 3 et 4, conception § 2.4) et choix de son royaume.
//! Deplace le 2026-12-02 de `src/routage_joueur_2.rs` (`classer`, `FileDuJoueur2`, `meme_carte`) et
//! de `src/sessions.rs` (`garder_hors_carte`, `choisir_le_royaume`), sans changement ; le binaire
//! garde le gestionnaire reduit (qui ecrit dans le contexte du joueur 2) et la fusion des champs
//! propres (`PlayerStats`).

use std::collections::{HashMap, VecDeque};

use bevy::prelude::Resource;
use quest3d_net::world::update_object::ObjectUpdate;
use quest3d_net::world::WorldEvent;

/// Ou va un evenement de la session 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Monde,
    Joueur,
    Ignore,
}

/// Classe un evenement recu par la session 2 (fonction pure, table testee). Les evenements de
/// connexion (`Characters`, `Connected`, `ConnectFailed`, `Disconnected`) et de transfert
/// (`TeleportNewWorld`, `ForcedTeleport`) sont traites avant, par `session_secondaire_system`.
pub fn classer(ev: &WorldEvent) -> Destination {
    use Destination::*;
    match ev {
        WorldEvent::Object(_)
        | WorldEvent::ObjectDestroyed { .. }
        | WorldEvent::PlayerName { .. }
        | WorldEvent::CreatureName { .. }
        // TSK-991 etape 9 : gabarit d'un objet (noeud de recolte) demande par la session 2 pour les
        // fleches du joueur 2 ; il vaut pour les deux joueurs.
        | WorldEvent::GameObjectInfo(_)
        // TSK-991 decision 22 : fiches d'objet, de quete et textes de PNJ demandes par la session 2
        // (sacs, journal, dialogues de la VM 2) : des caches communs aux deux joueurs.
        | WorldEvent::ItemInfo(_)
        | WorldEvent::QuestQueryResponse(_)
        | WorldEvent::NpcText { .. } => Monde,
        WorldEvent::Combat(_)
        | WorldEvent::SpellCooldown { .. }
        | WorldEvent::InitialSpellCooldowns(_)
        | WorldEvent::CooldownCleared(_)
        | WorldEvent::RechargeEffacee { .. }
        | WorldEvent::RechargeModifiee { .. }
        | WorldEvent::ActionButtons(_)
        | WorldEvent::InitialSpells(_)
        | WorldEvent::LearnedSpell(_)
        | WorldEvent::RemovedSpell(_)
        | WorldEvent::SortRemplace { .. }
        | WorldEvent::ChatMessage(_)
        | WorldEvent::Aura(_)
        | WorldEvent::AurasCompletes(..)
        | WorldEvent::GainDXp(_)
        | WorldEvent::MonteeDeNiveau(_)
        | WorldEvent::Loot(_)
        | WorldEvent::LootRemoved(_)
        | WorldEvent::Gossip(_)
        | WorldEvent::GossipComplete
        | WorldEvent::QuestDetails(_)
        | WorldEvent::QuestOfferReward(_)
        | WorldEvent::QuestComplete { .. }
        | WorldEvent::QuestRequestItems(_)
        | WorldEvent::Quete(_)
        | WorldEvent::InventoryChangeFailure { .. }
        | WorldEvent::Inventaire(_)
        | WorldEvent::Joueur(_)
        | WorldEvent::Personnage(_)
        | WorldEvent::Systeme(_)
        | WorldEvent::MirrorTimer(_)
        | WorldEvent::BindPointUpdate { .. }
        | WorldEvent::ForcedSpeedChange(_)
        | WorldEvent::ChannelStart(_)
        | WorldEvent::ChannelUpdate(_)
        // TSK-991 etape 9 : `!` / `?` au-dessus des donneurs de quete, propres au joueur 2.
        | WorldEvent::QuestgiverStatus { .. }
        // TSK-991 decision 17 : la meteo de sa zone, pour son ciel.
        | WorldEvent::Weather { .. }
        // TSK-991 decision 22 : quetes finies et refus du serveur (journal et dialogues de la VM 2),
        // mises aux des du groupe (`GroupLootFrame` de sa VM).
        | WorldEvent::QuestsCompleted(_)
        | WorldEvent::QuestInvalid { .. }
        | WorldEvent::Groupe(_) => Joueur,
        // Heure, ambiance, musique, phases, cinematiques, avant-jeu, latence : la session 1
        // les fournit pour la vue commune ; le reste (hotel des ventes, banque, courrier, guilde,
        // calendrier...) attend l'interface du joueur 2 (etapes 5 a 8).
        _ => Ignore,
    }
}

/// Plafond de la file du joueur 2 : au-dela, les plus anciens tombent (rien ne doit grossir sans
/// fin si le gestionnaire ne passe pas).
pub const FILE_MAX: usize = 512;
/// Evenements de combat gardes dans le contexte 2 (lus par la pile du joueur 2, etape 6).
pub const COMBATS_GARDES: usize = 64;

/// Les evenements propres au joueur 2, en attente du gestionnaire reduit.
#[derive(Resource, Default)]
pub struct FileDuJoueur2(pub VecDeque<WorldEvent>);

impl FileDuJoueur2 {
    pub fn pousser(&mut self, ev: WorldEvent) {
        if self.0.len() >= FILE_MAX {
            self.0.pop_front();
        }
        self.0.push_back(ev);
    }
}

/// Les deux sessions sont-elles sur la meme carte ? Inconnu d'un cote : oui (comportement d'avant).
pub fn meme_carte(principale: Option<u32>, secondaire: Option<u32>) -> bool {
    match (principale, secondaire) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// Plafond des creations gardees hors carte par session.
pub const HORS_CARTE_MAX: usize = 4096;

/// TSK-991 etape 4 : un bloc recu par une session sur une autre carte que la principale. Les
/// creations sont gardees (rejouees au retour sur la meme carte), les sorties de vue les retirent,
/// le reste est jete (positions et champs d'une carte que la scene ne montre pas).
pub fn garder_hors_carte(hors_carte: &mut HashMap<u64, ObjectUpdate>, update: ObjectUpdate) {
    match update {
        ObjectUpdate::Create { guid, .. } => {
            if hors_carte.len() < HORS_CARTE_MAX || hors_carte.contains_key(&guid) {
                hors_carte.insert(guid, update);
            }
        }
        ObjectUpdate::OutOfRange(guids) => {
            for g in guids {
                hors_carte.remove(&g);
            }
        }
        _ => {}
    }
}

/// TSK-991 (decision 2 du 2026-12-02, AzerothCore distant ensuite) : le royaume que la session 2
/// doit rejoindre parmi ceux annonces : celui de la session principale (meme adresse, sinon meme
/// id), le premier a defaut (serveur local : un seul royaume).
pub fn choisir_le_royaume(royaumes: &[(u32, String)], principal: Option<&(u32, String, u16)>) -> Option<usize> {
    if royaumes.is_empty() {
        return None;
    }
    let Some((id, hote, port)) = principal else { return Some(0) };
    let adresse = format!("{hote}:{port}");
    royaumes.iter().position(|(_, a)| *a == adresse).or_else(|| royaumes.iter().position(|(i, _)| i == id)).or(Some(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::update_object::{ObjectType, UpdateFields};

    fn creation(guid: u64) -> ObjectUpdate {
        ObjectUpdate::Create { guid, object_type: ObjectType::Unit, position: None, fields: UpdateFields::default() }
    }

    fn valeurs(guid: u64) -> ObjectUpdate {
        ObjectUpdate::Values { guid, fields: UpdateFields::default() }
    }

    /// Deplace de `src/routage_joueur_2.rs` (meme nom, memes assertions).
    /// TSK-991 etape 3 : table de classement.
    #[test]
    fn la_table_de_classement_separe_monde_joueur_et_ignore() {
        let monde = [
            WorldEvent::Object(Box::new(ObjectUpdate::OutOfRange(vec![1]))),
            WorldEvent::ObjectDestroyed { guid: 1, on_death: false },
            WorldEvent::PlayerName { guid: 1, name: "Un".into() },
            WorldEvent::CreatureName { entry: 6, name: "Kobold".into() },
            WorldEvent::GameObjectInfo(Box::new(quest3d_net::world::name_query::GameObjectInfo { entry: 1731, go_type: 3, display_id: 0, name: "Cuivre".into(), data: [0; 24] })),
            WorldEvent::NpcText { text_id: 1, masculin: "Salut".into(), feminin: String::new() },
        ];
        let joueur = [
            WorldEvent::SpellCooldown { guid: 2, paires: vec![(133, 8000)] },
            WorldEvent::CooldownCleared(133),
            WorldEvent::ActionButtons(vec![]),
            WorldEvent::InitialSpells(vec![133]),
            WorldEvent::LearnedSpell(5),
            WorldEvent::LootRemoved(0),
            WorldEvent::GossipComplete,
            WorldEvent::QuestComplete { quest_id: 1, xp: 2, money: 3, honor: 0, bonus_talents: 0, arena_points: 0 },
            WorldEvent::BindPointUpdate { x: 0.0, y: 0.0, z: 0.0, map_id: 0, zone_id: 12 },
            WorldEvent::QuestgiverStatus { npc_guid: 7, status: 8 },
            WorldEvent::Weather { weather_type: 1, grade: 0.5, abrupt: false },
            WorldEvent::QuestsCompleted(vec![1, 2]),
            WorldEvent::QuestInvalid { reason: 4 },
            WorldEvent::Groupe(quest3d_net::world::groupe::EvenementGroupe::TousOntPasse { source: 7, emplacement: 0, objet: 6948 }),
        ];
        let ignore = [
            WorldEvent::GameTime { game_time: 0, speed: 0.016 },
            WorldEvent::TriggerCinematic(81),
            WorldEvent::Pong { counter: 1, latency_ms: 30 },
            WorldEvent::Characters(vec![]),
            WorldEvent::LogoutComplete,
        ];
        for e in &monde {
            assert_eq!(classer(e), Destination::Monde, "{e:?}");
        }
        for e in &joueur {
            assert_eq!(classer(e), Destination::Joueur, "{e:?}");
        }
        for e in &ignore {
            assert_eq!(classer(e), Destination::Ignore, "{e:?}");
        }
    }

    /// Deplace de `src/sessions.rs` (meme nom, memes assertions).
    /// TSK-991 etape 4 : les creations d'une autre carte sont gardees, retirees a leur sortie de
    /// vue, et le reste est jete.
    #[test]
    fn les_creations_hors_carte_sont_gardees_jusqu_au_retour() {
        let mut h = HashMap::new();
        garder_hors_carte(&mut h, creation(7));
        garder_hors_carte(&mut h, creation(8));
        garder_hors_carte(&mut h, valeurs(7));
        assert_eq!(h.len(), 2);
        assert!(matches!(h.get(&7), Some(ObjectUpdate::Create { .. })));
        garder_hors_carte(&mut h, ObjectUpdate::OutOfRange(vec![8]));
        assert!(h.contains_key(&7) && !h.contains_key(&8));
        for g in 0..(HORS_CARTE_MAX as u64 + 10) {
            garder_hors_carte(&mut h, creation(1000 + g));
        }
        assert_eq!(h.len(), HORS_CARTE_MAX, "borne");
    }

    /// TSK-991 : la session 2 rejoint le royaume de la session 1 (AzerothCore a plusieurs royaumes).
    #[test]
    fn la_session_2_rejoint_le_royaume_de_la_session_1() {
        let annonces = vec![(1, "10.0.0.5:8085".to_string()), (2, "10.0.0.5:8086".to_string())];
        assert_eq!(choisir_le_royaume(&annonces, None), Some(0));
        assert_eq!(choisir_le_royaume(&annonces, Some(&(2, "10.0.0.5".into(), 8086))), Some(1));
        assert_eq!(choisir_le_royaume(&annonces, Some(&(2, "autre".into(), 1))), Some(1), "par l'id");
        assert_eq!(choisir_le_royaume(&annonces, Some(&(9, "autre".into(), 1))), Some(0));
        assert_eq!(choisir_le_royaume(&[], None), None);
    }

    #[test]
    fn la_file_du_joueur_2_est_bornee() {
        let mut file = FileDuJoueur2::default();
        for _ in 0..FILE_MAX + 10 {
            file.pousser(WorldEvent::GossipComplete);
        }
        assert_eq!(file.0.len(), FILE_MAX);
        assert!(meme_carte(Some(0), Some(0)) && !meme_carte(Some(0), Some(1)) && meme_carte(None, Some(1)) && meme_carte(Some(0), None));
    }
}
