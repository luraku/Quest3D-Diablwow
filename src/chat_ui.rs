//! TSK-105 / TSK-461 : Système de Chat en Jeu & Bulles de Dialogue 3D (Chat Bubbles).

use std::collections::VecDeque;
use bevy::prelude::*;
use quest3d_net::world::chat::*;
use quest3d_net::world::WorldCommand;

use crate::net_entities::TrackedEntities;
use crate::net_movement::{LocalPlayerAppearance, WorldConnection};

const MAX_CHAT_HISTORY: usize = 150;

/// TSK-566 : type de message purement local au client — il n'a pas
/// d'équivalent réseau WoW et ne peut donc entrer en collision avec les
/// `CHAT_MSG_*` du protocole (qui s'arrêtent à `CHAT_MSG_CHANNEL` = 0x11).
/// Il porte les lignes du journal de combat reversées dans le chat, afin
/// qu'elles apparaissent sous l'onglet « Tout » et non seulement sous
/// « Combat » — c'est ce filtre d'onglet qui rendait invisibles les refus du
/// serveur (« [Éclat lunaire] a échoué : sort inconnu »).
pub const CHAT_MSG_COMBAT_LOG: u8 = 0xFE;

#[derive(Resource)]
pub struct ChatVisible(pub bool);

impl Default for ChatVisible {
    fn default() -> Self {
        Self(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatTab {
    All,
    Say,
    PartyGuild,
    System,
    Combat,
}

#[derive(Debug, Clone)]
pub struct ChatMessageEntry {
    pub sender_name: String,
    pub sender_guid: u64,
    pub channel_name: Option<String>,
    pub text: String,
    pub chat_type: u8,
    pub color: Color,
    pub timestamp: String,
}

#[derive(Resource)]
pub struct ChatLog {
    pub messages: VecDeque<ChatMessageEntry>,
    pub active_tab: ChatTab,
    /// Compte tous les messages jamais recus (TSK-650). La file est bornee et
    /// perd ses plus vieux : sa longueur peut rester la meme alors que son
    /// contenu a change, et un curseur qui s'y fierait sauterait des messages.
    pub total_recus: u64,
    /// TSK-1157 : lignes `Q3DS|` du serveur, lues par `survie_ui`.
    pub survie: Vec<String>,
}

impl Default for ChatLog {
    fn default() -> Self {
        let mut log = Self {
            messages: VecDeque::new(),
            active_tab: ChatTab::All,
            total_recus: 0,
            survie: Vec::new(),
        };
        log.push_system("Bienvenue sur Quest3D (AzerothCore 3.3.5a / WotLK HD) ! Appuyez sur [Entrée] ou [/] pour parler.");
        log
    }
}

impl ChatLog {
    pub fn push(&mut self, entry: ChatMessageEntry) {
        // TSK-1157 : les lignes de l'interface de survie ne sont pas du chat.
        if entry.chat_type == CHAT_MSG_SYSTEM && entry.text.starts_with(quest3d_serveur::survie::interface::PREFIXE) {
            self.survie.push(entry.text);
            return;
        }
        self.messages.push_back(entry);
        self.total_recus += 1;
        while self.messages.len() > MAX_CHAT_HISTORY {
            self.messages.pop_front();
        }
    }

    /// TSK-566 : reverse une ligne du journal de combat dans le chat. Sans nom
    /// d'expéditeur, pour que `line_prefix` n'ajoute aucun préfixe.
    pub fn push_combat(&mut self, text: &str, color: Color) {
        let now = chrono_lite_timestamp();
        self.push(ChatMessageEntry {
            sender_name: String::new(),
            sender_guid: 0,
            channel_name: None,
            text: text.to_string(),
            chat_type: CHAT_MSG_COMBAT_LOG,
            color,
            timestamp: now,
        });
    }

    pub fn push_system(&mut self, text: &str) {
        let now = chrono_lite_timestamp();
        self.push(ChatMessageEntry {
            sender_name: "Système".to_string(),
            sender_guid: 0,
            channel_name: None,
            text: text.to_string(),
            chat_type: CHAT_MSG_SYSTEM,
            color: Color::srgb(1.0, 0.90, 0.31),
            timestamp: now,
        });
    }
}

#[derive(Resource)]
#[allow(dead_code)]
pub struct ChatInputState {
    pub is_open: bool,
    pub buffer: String,
    pub current_channel: u32,
    pub whisper_target: Option<String>,
}

impl Default for ChatInputState {
    fn default() -> Self {
        Self {
            is_open: false,
            buffer: String::new(),
            current_channel: CHAT_MSG_SAY as u32,
            whisper_target: None,
        }
    }
}

/// Bulle de dialogue 3D flottante au-dessus d'une entité
#[derive(Debug, Clone)]
pub struct ChatBubbleItem {
    pub sender_guid: u64,
    pub text: String,
    pub color: Color,
    pub timer: Timer,
}

#[derive(Resource, Default)]
pub struct ChatBubbles(pub Vec<ChatBubbleItem>);

pub fn chrono_lite_timestamp() -> String {
    let secs = quest3d_plateforme::time::SystemTime::now()
        .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let hours = (secs / 3600) % 24;
    let mins = (secs / 60) % 60;
    format!("{hours:02}:{mins:02}")
}

/// Détermine la couleur selon le type de message WoW officiel
pub fn color_for_chat_type(chat_type: u8) -> Color {
    match chat_type {
        CHAT_MSG_SAY => Color::WHITE,
        CHAT_MSG_YELL => Color::srgb(1.0, 0.25, 0.25),
        CHAT_MSG_PARTY => Color::srgb(0.67, 0.67, 1.0),
        CHAT_MSG_RAID => Color::srgb(1.0, 0.50, 0.0),
        CHAT_MSG_GUILD => Color::srgb(0.25, 1.0, 0.25),
        CHAT_MSG_WHISPER | CHAT_MSG_WHISPER_INFORM => Color::srgb(1.0, 0.50, 1.0),
        CHAT_MSG_EMOTE | CHAT_MSG_TEXT_EMOTE => Color::srgb(1.0, 0.65, 0.0),
        CHAT_MSG_SYSTEM => Color::srgb(1.0, 0.90, 0.31),
        CHAT_MSG_MONSTER_SAY => Color::srgb(0.94, 0.94, 0.78),
        CHAT_MSG_MONSTER_YELL => Color::srgb(1.0, 0.24, 0.24),
        CHAT_MSG_MONSTER_EMOTE => Color::srgb(1.0, 0.70, 0.20),
        CHAT_MSG_MONSTER_WHISPER => Color::srgb(1.0, 0.59, 1.0),
        CHAT_MSG_CHANNEL => Color::srgb(0.78, 0.78, 0.78),
        _ => Color::srgb(0.86, 0.86, 0.86),
    }
}

/// Nom affiché d'un émetteur de chat. Le serveur joint le nom d'une créature à
/// ses paroles : on le prend d'abord. Sinon on cherche le joueur par GUID, puis
/// la créature par son *entrée* (bits 24..48 du GUID, pas les 32 bits bas qui
/// ne sont que le compteur d'instance). TSK-763.
pub fn nom_de_l_emetteur(
    guid: u64,
    nom_du_message: Option<&str>,
    joueurs: &std::collections::HashMap<u64, String>,
    creatures: &std::collections::HashMap<u32, String>,
) -> String {
    if let Some(nom) = nom_du_message.filter(|n| !n.is_empty()) {
        return nom.to_string();
    }
    if let Some(nom) = joueurs.get(&guid) {
        return nom.clone();
    }
    let haut = (guid >> 48) & 0xFFFF;
    if matches!(haut, 0xF130 | 0xF150 | 0xF110) {
        let entree = ((guid >> 24) & 0x00FF_FFFF) as u32;
        if let Some(nom) = creatures.get(&entree) {
            return nom.clone();
        }
        return format!("Créature #{entree}");
    }
    format!("Entité_{guid:X}")
}

/// Langue que le serveur accepte d'un joueur de cette race. Il refuse la langue
/// universelle (0) de la part d'un joueur et journalise une tentative de triche,
/// quelle que soit la teneur du message -- commande GM comprise. Toutes les races
/// d'une faction partagent une langue : le commun cote Alliance, l'orc cote Horde.
pub fn langue_parlee(apparence: Option<&crate::net_movement::LocalPlayerAppearance>) -> u32 {
    const COMMUN: u32 = 7;
    const ORC: u32 = 1;
    // Races de la Horde en 3.3.5 : orc 2, mort-vivant 5, tauren 6, troll 8,
    // gobelin 9, elfe de sang 10. Les autres sont alliees.
    match apparence.map(|a| a.race) {
        Some(2 | 5 | 6 | 8 | 9 | 10) => ORC,
        _ => COMMUN,
    }
}

/// Traite et envoie une commande ou un message de chat
pub fn send_chat_command(
    raw_text: &str,
    world_conn: &WorldConnection,
    chat_log: &mut ChatLog,
    chat_bubbles: &mut ChatBubbles,
    local_appearance: &LocalPlayerAppearance,
    local_guid: u64,
) {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return;
    }

    let now = chrono_lite_timestamp();

    if trimmed.starts_with('/') {
        let mut parts = trimmed.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let body = parts.next().unwrap_or("");

        match cmd.to_lowercase().as_str() {
            "/s" | "/say" => {
                world_conn.send(WorldCommand::SendChatMessage {
                    chat_type: CHAT_MSG_SAY as u32,
                    language: langue_parlee(Some(local_appearance)),
                    target: None,
                    text: body.to_string(),
                });
                chat_bubbles.0.push(ChatBubbleItem {
                    sender_guid: local_guid,
                    text: body.to_string(),
                    color: Color::WHITE,
                    timer: Timer::from_seconds(7.0, TimerMode::Once),
                });
            }
            "/y" | "/yell" => {
                world_conn.send(WorldCommand::SendChatMessage {
                    chat_type: CHAT_MSG_YELL as u32,
                    language: langue_parlee(Some(local_appearance)),
                    target: None,
                    text: body.to_string(),
                });
                chat_bubbles.0.push(ChatBubbleItem {
                    sender_guid: local_guid,
                    text: body.to_string(),
                    color: Color::srgb(1.0, 0.25, 0.25),
                    timer: Timer::from_seconds(8.0, TimerMode::Once),
                });
            }
            "/p" | "/party" => {
                world_conn.send(WorldCommand::SendChatMessage {
                    chat_type: CHAT_MSG_PARTY as u32,
                    language: langue_parlee(Some(local_appearance)),
                    target: None,
                    text: body.to_string(),
                });
            }
            "/g" | "/guild" => {
                world_conn.send(WorldCommand::SendChatMessage {
                    chat_type: CHAT_MSG_GUILD as u32,
                    language: langue_parlee(Some(local_appearance)),
                    target: None,
                    text: body.to_string(),
                });
            }
            "/e" | "/emote" => {
                world_conn.send(WorldCommand::SendChatMessage {
                    chat_type: CHAT_MSG_EMOTE as u32,
                    language: langue_parlee(Some(local_appearance)),
                    target: None,
                    text: body.to_string(),
                });
            }
            "/help" => {
                chat_log.push_system("Commandes disponibles : /s (Dire), /y (Crier), /p (Groupe), /g (Guilde), /w <nom> <msg> (Chuchoter), /e (Émote).");
                return;
            }
            _ => {
                chat_log.push_system(&format!("Commande inconnue '{}'. Tapez /help pour la liste.", cmd));
                return;
            }
        }
    } else {
        world_conn.send(WorldCommand::SendChatMessage {
            chat_type: CHAT_MSG_SAY as u32,
            language: langue_parlee(Some(local_appearance)),
            target: None,
            text: raw_text.to_string(),
        });
        chat_bubbles.0.push(ChatBubbleItem {
            sender_guid: local_guid,
            text: raw_text.to_string(),
            color: Color::WHITE,
            timer: Timer::from_seconds(7.0, TimerMode::Once),
        });
    }

    chat_log.push(ChatMessageEntry {
        sender_name: local_appearance.name.clone(),
        sender_guid: local_guid,
        channel_name: None,
        text: raw_text.to_string(),
        chat_type: CHAT_MSG_SAY,
        color: color_for_chat_type(CHAT_MSG_SAY),
        timestamp: now,
    });
}

#[derive(Component)]
pub struct ChatBubbleMarker {
    pub guid: u64,
}

/// Rendu des bulles de dialogue 3D ("Chat Bubbles") en billboards natifs
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn render_chat_bubbles_system(
    mut commands: Commands,
    time: Res<Time>,
    mut chat_bubbles: ResMut<ChatBubbles>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    tracked: Res<TrackedEntities>,
    // TSK-991 etape 9 : pas d'emetteur de la carte du joueur 2 (a un joueur, aucun n'existe).
    transforms: Query<&GlobalTransform, (Without<ChatBubbleMarker>, Without<quest3d_multi::cartes::DeLaCarte2>)>,
    mut bubbles_q: Query<(Entity, &mut Transform, &mut TextColor, &ChatBubbleMarker)>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("bulles_de_chat");
    let Ok((camera, cam_global)) = camera_q.single() else {
        return;
    };
    let Some(window) = windows.iter().next() else {
        return;
    };

    chat_bubbles.0.retain_mut(|bubble| {
        bubble.timer.tick(time.delta());
        !bubble.timer.is_finished()
    });

    if chat_bubbles.0.is_empty() {
        for (entity, _, _, _) in &bubbles_q {
            commands.entity(entity).despawn();
        }
        return;
    }

    let mut active_guids = std::collections::HashSet::new();

    for bubble in &chat_bubbles.0 {
        active_guids.insert(bubble.sender_guid);

        // Un `Text2d` n'est pas un billboard 3D : comme les marqueurs de quête, on
        // projette la tête de l'émetteur dans l'espace de la caméra d'interface
        // (sinon le texte sort miroir, vu depuis la caméra de jeu). TSK-763.
        let Some(&entity) = tracked.0.get(&bubble.sender_guid) else {
            continue;
        };
        let Ok(t) = transforms.get(entity) else {
            continue;
        };
        // TSK-991 : rapportee a la moitie du joueur 1 en ecran partage.
        let Some(pos_2d) = crate::role_icons::projeter_au_dessus(
            window,
            moitie.zone(window),
            camera,
            cam_global,
            t.translation(),
            2.3,
            5.0,
        ) else {
            continue;
        };

        let alpha = (bubble.timer.fraction_remaining() * 2.0).min(1.0);
        let linear = bubble.color.to_linear();
        let text_color = Color::srgba(linear.red, linear.green, linear.blue, alpha);

        let existing = bubbles_q.iter_mut().find(|(_, _, _, m)| m.guid == bubble.sender_guid);

        if let Some((_, mut tf, mut col, _)) = existing {
            tf.translation = pos_2d;
            tf.rotation = Quat::IDENTITY;
            col.0 = text_color;
        } else {
            commands.spawn((
                Text2d::new(bubble.text.clone()),
                TextColor(text_color),
                TextFont::from_font_size(crate::accessibilite::taille_des_bulles()),
                Transform::from_translation(pos_2d),
                ChatBubbleMarker { guid: bubble.sender_guid },
            ));
        }
    }

    for (entity, _, _, marker) in &bubbles_q {
        if !active_guids.contains(&marker.guid) {
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::nom_de_l_emetteur;
    use std::collections::HashMap;

    #[test]
    fn tsk763_le_pnj_qui_parle_est_nomme_par_son_entree() {
        let mut creatures = HashMap::new();
        creatures.insert(0x594, "Rema Schneider".to_string());
        // Entrée 0x594, compteur 0x1E9 : les 32 bits bas (0x1E9) ne sont pas l'entrée.
        let guid = 0xF130_0005_9400_01E9_u64;
        assert_eq!(
            nom_de_l_emetteur(guid, None, &HashMap::new(), &creatures),
            "Rema Schneider"
        );
    }

    #[test]
    fn tsk763_le_nom_joint_au_message_prime() {
        let guid = 0xF130_0005_9400_01E9_u64;
        assert_eq!(
            nom_de_l_emetteur(guid, Some("Corbett"), &HashMap::new(), &HashMap::new()),
            "Corbett"
        );
    }

    #[test]
    fn tsk763_une_creature_inconnue_n_affiche_pas_un_guid_brut() {
        let guid = 0xF130_0005_9400_01E9_u64;
        assert_eq!(
            nom_de_l_emetteur(guid, None, &HashMap::new(), &HashMap::new()),
            "Créature #1428"
        );
    }
}
