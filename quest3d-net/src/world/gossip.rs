// TSK-103 -- interaction PNJ donneur de quête : gossip (menu de dialogue)
// + liste/détails de quête. Formats vérifiés dans WoWee
// (`GossipMessageParser::parse`/`QuestDetailsParser::parse`,
// `handleQuestgiverQuestList`, `src/game/world_packets_world.cpp`) avant
// implémentation, même démarche que TSK-088/TSK-099/TSK-101 (cf. DEC-002).

use crate::packet::Packet;

use super::opcodes;

#[derive(Debug, Clone)]
pub struct GossipOption {
    pub id: u32,
    pub icon: u8,
    pub is_coded: bool,
    pub box_money: u32,
    pub text: String,
    pub box_text: String,
}

#[derive(Debug, Clone)]
pub struct GossipQuestItem {
    pub quest_id: u32,
    pub quest_icon: u32,
    pub quest_level: i32,
    pub quest_flags: u32,
    pub is_repeatable: u8,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct GossipMessage {
    pub npc_guid: u64,
    pub menu_id: u32,
    pub title_text_id: u32,
    pub options: Vec<GossipOption>,
    pub quests: Vec<GossipQuestItem>,
}

#[derive(Debug, Clone, Default)]
pub struct QuestRewardItem {
    pub item_id: u32,
    pub count: u32,
    pub display_info_id: u32,
}

#[derive(Debug, Clone, Default)]
pub struct QuestDetails {
    pub npc_guid: u64,
    pub quest_id: u32,
    pub title: String,
    pub details: String,
    pub objectives: String,
    pub suggested_players: u32,
    pub reward_choice_items: Vec<QuestRewardItem>,
    pub reward_items: Vec<QuestRewardItem>,
    pub reward_money: u32,
    pub reward_xp: u32,
}

#[derive(Debug, Clone, Default)]
pub struct QuestOfferReward {
    pub npc_guid: u64,
    pub quest_id: u32,
    pub title: String,
    pub reward_text: String,
    pub reward_choice_items: Vec<QuestRewardItem>,
    pub reward_items: Vec<QuestRewardItem>,
    pub reward_money: u32,
    pub reward_xp: u32,
}

#[derive(Debug, Clone, Default)]
pub struct QuestRequestItems {
    pub npc_guid: u64,
    pub quest_id: u32,
    pub title: String,
    pub completion_text: String,
    pub completable: bool,
}

const MAX_GOSSIP_OPTIONS: u32 = 64;
const MAX_GOSSIP_QUESTS: u32 = 64;

/// SMSG_GOSSIP_MESSAGE -- menu d'options, plus une éventuelle liste de
/// quêtes en pied de menu (pas systématique).
pub fn parse_gossip_message(packet: &mut Packet) -> Option<GossipMessage> {
    if !packet.has_remaining(20) {
        return None;
    }
    let mut msg = GossipMessage {
        npc_guid: packet.read_u64(),
        menu_id: packet.read_u32(),
        title_text_id: packet.read_u32(),
        ..Default::default()
    };
    let option_count = packet.read_u32().min(MAX_GOSSIP_OPTIONS);
    for _ in 0..option_count {
        if !packet.has_remaining(12) {
            break;
        }
        msg.options.push(GossipOption {
            id: packet.read_u32(),
            icon: packet.read_u8(),
            is_coded: packet.read_u8() != 0,
            box_money: packet.read_u32(),
            text: packet.read_string(),
            box_text: packet.read_string(),
        });
    }
    if !packet.has_remaining(4) {
        return Some(msg);
    }
    let quest_count = packet.read_u32().min(MAX_GOSSIP_QUESTS);
    for _ in 0..quest_count {
        if !packet.has_remaining(18) {
            break;
        }
        msg.quests.push(GossipQuestItem {
            quest_id: packet.read_u32(),
            quest_icon: packet.read_u32(),
            quest_level: packet.read_u32() as i32,
            quest_flags: packet.read_u32(),
            is_repeatable: packet.read_u8(),
            title: packet.read_string(),
        });
    }
    Some(msg)
}

/// SMSG_QUESTGIVER_QUEST_LIST -- envoyé seul quand le PNJ n'a que des
/// quêtes (pas de menu de dialogue) : header/emote en tête au lieu de
/// menuId/titleTextId, questCount sur 1 octet (pas 4).
pub fn parse_questgiver_quest_list(packet: &mut Packet) -> Option<GossipMessage> {
    if !packet.has_remaining(8) {
        return None;
    }
    let npc_guid = packet.read_u64();
    let _header = packet.read_string();
    if packet.has_remaining(8) {
        packet.read_u32(); // emoteDelay
        packet.read_u32(); // emote
    }
    let mut quests = Vec::new();
    if packet.has_remaining(1) {
        let quest_count = packet.read_u8() as u32;
        for _ in 0..quest_count {
            if !packet.has_remaining(12) {
                break;
            }
            let quest_id = packet.read_u32();
            let quest_icon = packet.read_u32();
            let quest_level = packet.read_u32() as i32;
            let (quest_flags, is_repeatable) = if packet.has_remaining(5) {
                (packet.read_u32(), packet.read_u8())
            } else {
                (0, 0)
            };
            let title = packet.read_string();
            if quest_id != 0 {
                quests.push(GossipQuestItem { quest_id, quest_icon, quest_level, quest_flags, is_repeatable, title });
            }
        }
    }
    Some(GossipMessage { npc_guid, quests, ..Default::default() })
}

/// SMSG_QUESTGIVER_QUEST_DETAILS -- format WotLK 3.3.5a (informUnit u64
/// avant questId ; ce client ne parle qu'à un serveur WotLK, pas besoin
/// du fallback vanilla/TBC de WoWee).
pub fn parse_quest_details(packet: &mut Packet) -> Option<QuestDetails> {
    if !packet.has_remaining(20) {
        return None;
    }
    let npc_guid = packet.read_u64();
    let _inform_unit = packet.read_u64();
    let mut data = QuestDetails {
        npc_guid,
        quest_id: packet.read_u32(),
        ..Default::default()
    };
    data.title = packet.read_string();
    data.details = packet.read_string();
    data.objectives = packet.read_string();
    if !packet.has_remaining(10) {
        return Some(data);
    }
    packet.read_u8(); // activateAccept
    packet.read_u32(); // flags
    data.suggested_players = packet.read_u32();
    packet.read_u8(); // isFinished

    if packet.has_remaining(4) {
        let choice_count = packet.read_u32();
        let choice_count = if choice_count > 6 { 0 } else { choice_count };
        for _ in 0..choice_count {
            if !packet.has_remaining(12) {
                break;
            }
            let item_id = packet.read_u32();
            let count = packet.read_u32();
            let display_info_id = packet.read_u32();
            if item_id != 0 {
                data.reward_choice_items.push(QuestRewardItem { item_id, count, display_info_id });
            }
        }
    }
    if packet.has_remaining(4) {
        let reward_count = packet.read_u32();
        let reward_count = if reward_count > 4 { 0 } else { reward_count };
        for _ in 0..reward_count {
            if !packet.has_remaining(12) {
                break;
            }
            let item_id = packet.read_u32();
            let count = packet.read_u32();
            let display_info_id = packet.read_u32();
            if item_id != 0 {
                data.reward_items.push(QuestRewardItem { item_id, count, display_info_id });
            }
        }
    }
    if packet.has_remaining(4) {
        data.reward_money = packet.read_u32();
    }
    if packet.has_remaining(4) {
        data.reward_xp = packet.read_u32();
    }
    Some(data)
}

pub fn build_gossip_hello(npc_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GOSSIP_HELLO);
    p.write_u64(npc_guid);
    p
}

pub fn build_questgiver_hello(npc_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTGIVER_HELLO);
    p.write_u64(npc_guid);
    p
}

/// `code` n'est écrit que s'il est non vide (gossip "codé", rare) --
/// WoWee (`GossipSelectOptionPacket::build`) ne l'écrit pas du tout sinon.
pub fn build_gossip_select_option(npc_guid: u64, menu_id: u32, option_id: u32, code: Option<&str>) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_GOSSIP_SELECT_OPTION);
    p.write_u64(npc_guid);
    p.write_u32(menu_id);
    p.write_u32(option_id);
    if let Some(code) = code {
        if !code.is_empty() {
            p.write_string(code);
        }
    }
    p
}

pub fn build_questgiver_query_quest(npc_guid: u64, quest_id: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTGIVER_QUERY_QUEST);
    p.write_u64(npc_guid);
    p.write_u32(quest_id);
    p.write_u8(1); // isDialogContinued = 1 pour WotLK
    p
}

pub fn build_questgiver_accept_quest(npc_guid: u64, quest_id: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTGIVER_ACCEPT_QUEST);
    p.write_u64(npc_guid);
    p.write_u32(quest_id);
    p.write_u32(0); // unk1 attendu par AzerothCore / WotLK
    p
}

/// TSK-123 -- icône !/? au-dessus des PNJ donneurs de quête. Le serveur
/// connaît déjà l'état du quest log du joueur, pas besoin de le suivre
/// côté client -- il suffit d'interroger périodiquement chaque PNJ visible
/// (même stratégie que WoWee `sendQuestGiverStatusQueries`).
pub fn build_questgiver_status_query(npc_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTGIVER_STATUS_QUERY);
    p.write_u64(npc_guid);
    p
}

/// SMSG_QUESTGIVER_STATUS (WotLK) -- `npcGuid(u64) + status(u8)`, 9 octets.
pub fn parse_questgiver_status(packet: &mut Packet) -> Option<(u64, u8)> {
    if !packet.has_remaining(9) {
        return None;
    }
    let npc_guid = packet.read_u64();
    let status = packet.read_u8();
    Some((npc_guid, status))
}

/// TSK-369 : SMSG_QUESTGIVER_QUEST_COMPLETE (0x191, WotLK) -- juste le quest_id de la quête
/// que le serveur vient de valider (`CMSG_QUESTGIVER_CHOOSE_REWARD` acquitté). Cf. WoWee
/// `quest_handler.cpp:711` -- même payload minimal (uint32 questId).
pub fn parse_quest_complete(packet: &mut Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

/// TSK-168 : SMSG_QUESTGIVER_OFFER_REWARD (WotLK) -- dialogue de récompense / complétion.
pub fn parse_quest_offer_reward(packet: &mut Packet) -> Option<QuestOfferReward> {
    if !packet.has_remaining(20) {
        return None;
    }
    let npc_guid = packet.read_u64();
    let quest_id = packet.read_u32();
    let title = packet.read_string();
    let reward_text = packet.read_string();
    let mut data = QuestOfferReward {
        npc_guid,
        quest_id,
        title,
        reward_text,
        ..Default::default()
    };
    if !packet.has_remaining(9) {
        return Some(data);
    }
    packet.read_u8(); // autoFinish
    packet.read_u32(); // questFlags
    packet.read_u32(); // suggestedPlayers

    if packet.has_remaining(4) {
        let emote_count = packet.read_u32().min(32);
        for _ in 0..emote_count {
            if !packet.has_remaining(8) {
                break;
            }
            packet.read_u32();
            packet.read_u32();
        }
    }
    if packet.has_remaining(4) {
        let choice_count = packet.read_u32().min(6);
        for _ in 0..choice_count {
            if !packet.has_remaining(12) {
                break;
            }
            let item_id = packet.read_u32();
            let count = packet.read_u32();
            let display_info_id = packet.read_u32();
            if item_id != 0 {
                data.reward_choice_items.push(QuestRewardItem { item_id, count, display_info_id });
            }
        }
    }
    if packet.has_remaining(4) {
        let reward_count = packet.read_u32().min(4);
        for _ in 0..reward_count {
            if !packet.has_remaining(12) {
                break;
            }
            let item_id = packet.read_u32();
            let count = packet.read_u32();
            let display_info_id = packet.read_u32();
            if item_id != 0 {
                data.reward_items.push(QuestRewardItem { item_id, count, display_info_id });
            }
        }
    }
    if packet.has_remaining(4) {
        data.reward_money = packet.read_u32();
    }
    if packet.has_remaining(4) {
        data.reward_xp = packet.read_u32();
    }
    Some(data)
}

pub fn build_questgiver_complete_quest(npc_guid: u64, quest_id: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTGIVER_COMPLETE_QUEST);
    p.write_u64(npc_guid);
    p.write_u32(quest_id);
    p
}

pub fn build_questgiver_request_reward(npc_guid: u64, quest_id: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTGIVER_REQUEST_REWARD);
    p.write_u64(npc_guid);
    p.write_u32(quest_id);
    p
}

pub fn build_questgiver_choose_reward(npc_guid: u64, quest_id: u32, reward_index: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTGIVER_CHOOSE_REWARD);
    p.write_u64(npc_guid);
    p.write_u32(quest_id);
    p.write_u32(reward_index);
    p
}

/// TSK-173 / TSK-240 : SMSG_QUESTGIVER_REQUEST_ITEMS (WotLK 3.3.5a) -- état de progression et validation.
pub fn parse_quest_request_items(packet: &mut Packet) -> Option<QuestRequestItems> {
    if !packet.has_remaining(16) {
        return None;
    }
    let npc_guid = packet.read_u64();
    let quest_id = packet.read_u32();
    let title = packet.read_string();
    let completion_text = packet.read_string();

    let mut data = QuestRequestItems {
        npc_guid,
        quest_id,
        title,
        completion_text,
        completable: false,
    };

    if !packet.has_remaining(24) {
        return Some(data);
    }
    let _emote_delay = packet.read_u32();
    let _emote = packet.read_u32();
    let _close_on_cancel = packet.read_u32();
    let _quest_flags = packet.read_u32();
    let _suggested_players = packet.read_u32();
    let _req_money = packet.read_u32();

    if !packet.has_remaining(4) {
        return Some(data);
    }
    let req_items_count = packet.read_u32().min(16);
    for _ in 0..req_items_count {
        if !packet.has_remaining(12) {
            break;
        }
        let _item_id = packet.read_u32();
        let _item_count = packet.read_u32();
        let _display_id = packet.read_u32();
    }

    if packet.has_remaining(4) {
        let can_complete_flag = packet.read_u32();
        data.completable = (can_complete_flag & 0x03) != 0;
    }

    Some(data)
}

/// `CMSG_NPC_TEXT_QUERY` : le texte d'accueil d'un menu de dialogue
/// (`title_text_id` de `SMSG_GOSSIP_MESSAGE`).
pub fn build_npc_text_query(text_id: u32, npc_guid: u64) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_NPC_TEXT_QUERY);
    p.write_u32(text_id);
    p.write_u64(npc_guid);
    p
}

/// `SMSG_NPC_TEXT_UPDATE` : huit variantes (probabilite, texte masculin,
/// texte feminin, langue, trois emotes) ; on garde la plus probable non vide
/// (format d'AzerothCore `QueryHandler.cpp`).
pub fn parse_npc_text_update(packet: &mut Packet) -> Option<(u32, String, String)> {
    if !packet.has_remaining(4) {
        return None;
    }
    let text_id = packet.read_u32();
    let mut meilleure: Option<(f32, String, String)> = None;
    for _ in 0..8 {
        if !packet.has_remaining(4) {
            break;
        }
        let probabilite = packet.read_f32();
        let masculin = packet.read_string();
        let feminin = packet.read_string();
        if !packet.has_remaining(28) {
            break;
        }
        for _ in 0..7 {
            packet.read_u32();
        }
        let vide = masculin.is_empty() && feminin.is_empty();
        if !vide && meilleure.as_ref().is_none_or(|m| probabilite > m.0) {
            meilleure = Some((probabilite, masculin, feminin));
        }
    }
    meilleure.map(|(_, m, f)| (text_id, m, f))
}

/// TSK-544 -- `SMSG_QUEST_QUERY_RESPONSE` : la fiche d'une quete telle que le
/// serveur la donne au journal. Ordre exact d'AzerothCore
/// (`Quest::InitializeQueryData`, QuestDef.cpp) ; seuls les champs lus par
/// le journal sont gardes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuestQueryResponse {
    pub quest_id: u32,
    /// -1 : niveau du joueur (quete qui s'adapte).
    pub level: i32,
    /// > 0 : zone (`AreaTable`) ; < 0 : categorie (`QuestSort`), negative.
    pub zone_or_sort: i32,
    pub quest_type: u32,
    pub suggested_players: u32,
    pub reward_money: i32,
    pub reward_spell: u32,
    pub flags: u32,
    /// (objet, nombre), vides retires.
    pub reward_items: Vec<(u32, u32)>,
    pub reward_choice_items: Vec<(u32, u32)>,
    pub title: String,
    pub objectives: String,
    pub details: String,
    pub area_description: String,
    pub completed_text: String,
    /// (creature ou objet -- objet si bit 31 --, nombre requis), 4 emplacements.
    pub required_npc_or_go: [(u32, u32); 4],
    /// (objet, nombre requis), 6 emplacements.
    pub required_items: [(u32, u32); 6],
    pub objective_texts: [String; 4],
}

pub fn build_quest_query(quest_id: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUEST_QUERY);
    p.write_u32(quest_id);
    p
}

/// `CMSG_QUESTLOG_REMOVE_QUEST` : abandonne la quete de l'emplacement donne.
pub fn build_questlog_remove_quest(slot: u8) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_QUESTLOG_REMOVE_QUEST);
    p.write_u8(slot);
    p
}

/// TSK-744 -- `CMSG_QUERY_QUESTS_COMPLETED` (0x500) : demande l'ensemble des quêtes terminées au serveur.
pub fn build_query_quests_completed() -> Packet {
    Packet::new(opcodes::CMSG_QUERY_QUESTS_COMPLETED)
}

/// TSK-744 -- `SMSG_QUERY_QUESTS_COMPLETED_RESPONSE` (0x501) :
/// Format WotLK 3.3.5a (AzerothCore `QuestHandler.cpp::HandleQueryQuestsCompleted`) :
/// `count(u32) + count * quest_id(u32)`
pub fn parse_query_quests_completed_response(packet: &mut Packet) -> Option<Vec<u32>> {
    if !packet.has_remaining(4) {
        return None;
    }
    let count = packet.read_u32() as usize;
    if !packet.has_remaining(count * 4) {
        return None;
    }
    let mut quest_ids = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        quest_ids.push(packet.read_u32());
    }
    Some(quest_ids)
}

pub fn parse_quest_query_response(packet: &mut Packet) -> Option<QuestQueryResponse> {
    if !packet.has_remaining(4 * 5) {
        return None;
    }
    let mut q = QuestQueryResponse { quest_id: packet.read_u32(), ..Default::default() };
    packet.read_u32(); // methode
    q.level = packet.read_u32() as i32;
    packet.read_u32(); // niveau minimum
    q.zone_or_sort = packet.read_u32() as i32;
    q.quest_type = packet.read_u32();
    q.suggested_players = packet.read_u32();
    for _ in 0..4 {
        packet.read_u32(); // reputation objectif (deux factions)
    }
    packet.read_u32(); // quete suivante
    packet.read_u32(); // XPId
    q.reward_money = packet.read_u32() as i32;
    packet.read_u32(); // argent au niveau maximum
    q.reward_spell = packet.read_u32();
    packet.read_u32(); // sort lance
    packet.read_u32(); // honneur
    packet.read_f32(); // multiplicateur d'honneur
    packet.read_u32(); // objet de depart
    q.flags = packet.read_u32();
    for _ in 0..5 {
        packet.read_u32(); // titre, joueurs tues, talents, arene, masque de reputation
    }
    if !packet.has_remaining(4 * (8 + 12 + 15 + 4)) {
        return None;
    }
    for _ in 0..4 {
        let (id, n) = (packet.read_u32(), packet.read_u32());
        if id != 0 {
            q.reward_items.push((id, n));
        }
    }
    for _ in 0..6 {
        let (id, n) = (packet.read_u32(), packet.read_u32());
        if id != 0 {
            q.reward_choice_items.push((id, n));
        }
    }
    for _ in 0..15 {
        packet.read_u32(); // reputations recompensees
    }
    for _ in 0..4 {
        packet.read_u32(); // point d'interet
    }
    q.title = packet.read_string();
    q.objectives = packet.read_string();
    q.details = packet.read_string();
    q.area_description = packet.read_string();
    q.completed_text = packet.read_string();
    if !packet.has_remaining(4 * (16 + 12)) {
        return None;
    }
    for r in q.required_npc_or_go.iter_mut() {
        let cible = packet.read_u32();
        let nombre = packet.read_u32();
        packet.read_u32(); // objet lache
        packet.read_u32();
        *r = (cible, nombre);
    }
    for r in q.required_items.iter_mut() {
        *r = (packet.read_u32(), packet.read_u32());
    }
    for t in q.objective_texts.iter_mut() {
        *t = packet.read_string();
    }
    Some(q)
}

#[cfg(test)]
mod tests_fiche_de_quete {
    use super::*;

    /// Paquet ecrit champ par champ dans l'ordre d'AzerothCore
    /// (QuestDef.cpp l.332-430), avec des valeurs distinctes pour qu'un
    /// decalage d'un champ se lise dans le resultat.
    #[test]
    fn la_fiche_se_lit_dans_l_ordre_d_azerothcore() {
        let mut p = Packet::new(opcodes::SMSG_QUEST_QUERY_RESPONSE);
        for v in [18u32, 2, 5, 3, 9] {
            p.write_u32(v); // id, methode, niveau, niveau min, zone 9
        }
        p.write_u32(2); // type
        p.write_u32(3); // joueurs suggeres
        for _ in 0..4 {
            p.write_u32(0);
        }
        p.write_u32(0); // suivante
        p.write_u32(0); // XPId
        p.write_u32(75); // argent
        p.write_u32(0);
        p.write_u32(1234); // sort
        p.write_u32(0);
        p.write_u32(0);
        p.write_f32(0.0);
        p.write_u32(0);
        p.write_u32(0x80000); // drapeaux
        for _ in 0..5 {
            p.write_u32(0);
        }
        for (id, n) in [(0u32, 0u32), (0, 0), (0, 0), (0, 0)] {
            p.write_u32(id);
            p.write_u32(n);
        }
        for (id, n) in [(2224u32, 1u32), (5580, 1), (0, 0), (0, 0), (0, 0), (0, 0)] {
            p.write_u32(id);
            p.write_u32(n);
        }
        for _ in 0..15 {
            p.write_u32(0);
        }
        p.write_u32(0);
        p.write_f32(0.0);
        p.write_f32(0.0);
        p.write_u32(0);
        for t in ["Brotherhood of Thieves", "Bring 8 bandanas.", "Recently...", "", "Done."] {
            p.write_string(t);
        }
        for (cible, n) in [(0u32, 0u32), (0x8000_0000 | 42, 2), (0, 0), (0, 0)] {
            p.write_u32(cible);
            p.write_u32(n);
            p.write_u32(0);
            p.write_u32(0);
        }
        for (id, n) in [(752u32, 8u32), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)] {
            p.write_u32(id);
            p.write_u32(n);
        }
        for t in ["", "Objet use", "", ""] {
            p.write_string(t);
        }
        let mut lu = Packet::with_data(p.opcode, p.data);
        let q = parse_quest_query_response(&mut lu).expect("fiche lisible");
        assert_eq!((q.quest_id, q.level, q.zone_or_sort), (18, 5, 9));
        assert_eq!((q.quest_type, q.suggested_players, q.reward_money, q.reward_spell), (2, 3, 75, 1234));
        assert_eq!(q.flags, 0x80000);
        assert!(q.reward_items.is_empty());
        assert_eq!(q.reward_choice_items, vec![(2224, 1), (5580, 1)]);
        assert_eq!(q.title, "Brotherhood of Thieves");
        assert_eq!(q.objectives, "Bring 8 bandanas.");
        assert_eq!(q.completed_text, "Done.");
        assert_eq!(q.required_npc_or_go[1], (0x8000_002A, 2));
        assert_eq!(q.required_items[0], (752, 8));
        assert_eq!(q.objective_texts[1], "Objet use");
        assert!(!lu.has_remaining(1), "tout le paquet est consomme");
    }

    #[test]
    fn l_abandon_porte_l_emplacement() {
        let p = build_questlog_remove_quest(3);
        assert_eq!((p.opcode, p.data.as_slice()), (opcodes::CMSG_QUESTLOG_REMOVE_QUEST, &[3u8][..]));
    }

    #[test]
    fn query_quests_completed_roundtrip() {
        let req = build_query_quests_completed();
        assert_eq!(req.opcode, opcodes::CMSG_QUERY_QUESTS_COMPLETED);
        assert!(req.data.is_empty());

        let mut resp = Packet::new(opcodes::SMSG_QUERY_QUESTS_COMPLETED_RESPONSE);
        resp.write_u32(3);
        resp.write_u32(101);
        resp.write_u32(102);
        resp.write_u32(205);

        let mut reader = Packet::with_data(resp.opcode, resp.data);
        let parsed = parse_query_quests_completed_response(&mut reader);
        assert_eq!(parsed, Some(vec![101, 102, 205]));
    }
}

#[cfg(test)]
mod tests_texte_pnj {
    use super::*;

    #[test]
    fn la_variante_la_plus_probable_est_gardee() {
        let mut p = Packet::new(opcodes::SMSG_NPC_TEXT_UPDATE);
        p.write_u32(68);
        for (prob, texte) in [(0.0f32, ""), (1.0, "Salut $N."), (0.5, "Autre")] {
            p.write_f32(prob);
            p.write_string(texte);
            p.write_string(texte);
            for _ in 0..7 {
                p.write_u32(0);
            }
        }
        for _ in 0..5 {
            p.write_f32(0.0);
            p.write_string("");
            p.write_string("");
            for _ in 0..7 {
                p.write_u32(0);
            }
        }
        let mut lu = Packet::with_data(p.opcode, p.data);
        assert_eq!(parse_npc_text_update(&mut lu), Some((68, "Salut $N.".into(), "Salut $N.".into())));
    }
}

