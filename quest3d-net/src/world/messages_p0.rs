// TSK-760 -- décodeurs des messages serveur dont l'audit du 2026-10-02
// (`docs/audits/server-messages-2026-10-02`) a prouvé le format faux ou partiel.
//
// Chaque fonction suit le sérialiseur d'AzerothCore cité en tête, et renvoie
// `None` sur un paquet tronqué : `Packet::read_*` rend zéro en fin de tampon,
// ce qui produirait sinon un état plausible à partir d'un paquet incomplet.

use crate::packet::Packet;

/// `Object::SendDestroyToPlayer` (`Object.cpp:280`) : GUID u64 fixe (pas packed),
/// puis un octet `onDeath` qui déclenche `CGUnit_C::OnDeath()` côté client.
pub fn parse_destroy_object(packet: &mut Packet) -> Option<(u64, bool)> {
    if !packet.has_remaining(9) {
        return None;
    }
    let guid = packet.read_u64();
    let on_death = packet.read_u8() != 0;
    Some((guid, on_death))
}

/// `WorldPackets::Misc::Weather::Write` (`MiscPackets.cpp:20`) : type u32,
/// intensité f32, puis `Abrupt` u8 (changement immédiat, pas un identifiant de son).
pub fn parse_weather(packet: &mut Packet) -> Option<(u32, f32, bool)> {
    if !packet.has_remaining(9) {
        return None;
    }
    let weather_type = packet.read_u32();
    let grade = packet.read_f32();
    let abrupt = packet.read_u8() != 0;
    Some((weather_type, grade, abrupt))
}

/// `Player::SendQuestReward` (`PlayerQuest.cpp:2394`). Le paquet ne contient
/// aucun objet : les objets rendus passent par le dialogue d'offre de récompense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuestCompleteInfo {
    pub quest_id: u32,
    pub xp: u32,
    pub money: u32,
    pub honor: u32,
    pub bonus_talents: u32,
    pub arena_points: u32,
}

pub fn parse_quest_complete(packet: &mut Packet) -> Option<QuestCompleteInfo> {
    if !packet.has_remaining(24) {
        return None;
    }
    Some(QuestCompleteInfo {
        quest_id: packet.read_u32(),
        xp: packet.read_u32(),
        money: packet.read_u32(),
        honor: packet.read_u32(),
        bonus_talents: packet.read_u32(),
        arena_points: packet.read_u32(),
    })
}

/// `Player::SendCanTakeQuestResponse` (`PlayerQuest.cpp:2439`) : motif u32
/// (`QUEST_FAILED_*`, `INVALIDREASON_*`).
pub fn parse_quest_invalid(packet: &mut Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

const EQUIP_ERR_CANT_EQUIP_LEVEL_I: u8 = 1;
const EQUIP_ERR_EVENT_AUTOEQUIP_BIND_CONFIRM: u8 = 81;
const EQUIP_ERR_ITEM_MAX_LIMIT_CATEGORY_COUNT_EXCEEDED: u8 = 84;
const EQUIP_ERR_ITEM_MAX_LIMIT_CATEGORY_SOCKETED_EXCEEDED: u8 = 85;
const EQUIP_ERR_PURCHASE_LEVEL_TOO_LOW: u8 = 87;
const EQUIP_ERR_ITEM_MAX_LIMIT_CATEGORY_EQUIPPED_EXCEEDED: u8 = 89;

/// Champs conditionnels de `SMSG_INVENTORY_CHANGE_FAILURE` selon le code d'erreur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InventoryFailureDetail {
    #[default]
    Aucun,
    /// `EQUIP_ERR_CANT_EQUIP_LEVEL_I`, `EQUIP_ERR_PURCHASE_LEVEL_TOO_LOW`.
    NiveauRequis(u32),
    /// `EQUIP_ERR_EVENT_AUTOEQUIP_BIND_CONFIRM`.
    ConfirmationDeLiaison { item_guid: u64, slot: u32, container_guid: u64 },
    /// `EQUIP_ERR_ITEM_MAX_LIMIT_CATEGORY_*`.
    CategorieLimite(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryFailure {
    pub error_code: u8,
    pub item_guid: u64,
    pub item2_guid: u64,
    pub bag_type_subclass: u8,
    pub detail: InventoryFailureDetail,
}

/// `Player::SendEquipError` (`PlayerStorage.cpp:4093`) : code u8 ; si le code
/// n'est pas `EQUIP_ERR_OK`, deux GUID u64 fixes, un octet de sous-classe de sac,
/// puis les champs propres au code d'erreur.
pub fn parse_inventory_change_failure(packet: &mut Packet) -> Option<InventoryFailure> {
    if !packet.has_remaining(1) {
        return None;
    }
    let error_code = packet.read_u8();
    if error_code == 0 {
        return Some(InventoryFailure {
            error_code,
            item_guid: 0,
            item2_guid: 0,
            bag_type_subclass: 0,
            detail: InventoryFailureDetail::Aucun,
        });
    }
    if !packet.has_remaining(17) {
        return None;
    }
    let item_guid = packet.read_u64();
    let item2_guid = packet.read_u64();
    let bag_type_subclass = packet.read_u8();
    let detail = match error_code {
        EQUIP_ERR_CANT_EQUIP_LEVEL_I | EQUIP_ERR_PURCHASE_LEVEL_TOO_LOW => {
            if !packet.has_remaining(4) {
                return None;
            }
            InventoryFailureDetail::NiveauRequis(packet.read_u32())
        }
        EQUIP_ERR_EVENT_AUTOEQUIP_BIND_CONFIRM => {
            if !packet.has_remaining(20) {
                return None;
            }
            InventoryFailureDetail::ConfirmationDeLiaison {
                item_guid: packet.read_u64(),
                slot: packet.read_u32(),
                container_guid: packet.read_u64(),
            }
        }
        EQUIP_ERR_ITEM_MAX_LIMIT_CATEGORY_COUNT_EXCEEDED
        | EQUIP_ERR_ITEM_MAX_LIMIT_CATEGORY_SOCKETED_EXCEEDED
        | EQUIP_ERR_ITEM_MAX_LIMIT_CATEGORY_EQUIPPED_EXCEEDED => {
            if !packet.has_remaining(4) {
                return None;
            }
            InventoryFailureDetail::CategorieLimite(packet.read_u32())
        }
        _ => InventoryFailureDetail::Aucun,
    };
    Some(InventoryFailure { error_code, item_guid, item2_guid, bag_type_subclass, detail })
}

/// Entrée de recharge de `Player::SendInitialSpells` (`Player.cpp:2838`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InitialSpellCooldown {
    pub spell_id: u32,
    pub item_id: u16,
    pub category: u16,
    /// Millisecondes restantes ; `1` avec `category_cooldown_ms == 0x8000_0000`
    /// est le format spécial d'AzerothCore pour une recharge infinie.
    pub cooldown_ms: u32,
    pub category_cooldown_ms: u32,
}

impl InitialSpellCooldown {
    pub fn est_infinie(&self) -> bool {
        self.cooldown_ms == 1 && self.category_cooldown_ms == 0x8000_0000
    }
}

/// Format : u8, u16 nombre de sorts, (u32 sort, u16 emplacement) × n, u16 nombre
/// de recharges, (u32 sort, u16 objet, u16 catégorie, u32 recharge, u32 recharge
/// de catégorie) × m. Renvoie `None` si le paquet est tronqué.
pub fn parse_initial_spells_complet(packet: &mut Packet) -> Option<(Vec<u32>, Vec<InitialSpellCooldown>)> {
    if !packet.has_remaining(3) {
        return None;
    }
    let _unknown = packet.read_u8();
    let count = packet.read_u16() as usize;
    if !packet.has_remaining(count * 6 + 2) {
        return None;
    }
    let mut spells = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let spell_id = packet.read_u32();
        let _slot = packet.read_u16();
        if spell_id != 0 {
            spells.push(spell_id);
        }
    }
    let cooldown_count = packet.read_u16() as usize;
    if !packet.has_remaining(cooldown_count * 16) {
        return None;
    }
    let mut cooldowns = Vec::with_capacity(cooldown_count.min(4096));
    for _ in 0..cooldown_count {
        cooldowns.push(InitialSpellCooldown {
            spell_id: packet.read_u32(),
            item_id: packet.read_u16(),
            category: packet.read_u16(),
            cooldown_ms: packet.read_u32(),
            category_cooldown_ms: packet.read_u32(),
        });
    }
    Some((spells, cooldowns))
}

/// Codes de `SMSG_AUTH_RESPONSE` (`SharedDefines.h:3591`).
pub const AUTH_OK: u8 = 0x0C;
pub const AUTH_WAIT_QUEUE: u8 = 0x1B;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthResponse {
    Ok,
    /// `WorldSession::SendAuthWaitQueue` : position dans la file ; le serveur
    /// renvoie `AUTH_OK` quand elle est écoulée.
    WaitQueue { position: u32 },
    Refuse(u8),
}

pub fn parse_auth_response(packet: &mut Packet) -> Option<AuthResponse> {
    if !packet.has_remaining(1) {
        return None;
    }
    match packet.read_u8() {
        AUTH_OK => Some(AuthResponse::Ok),
        AUTH_WAIT_QUEUE => {
            if !packet.has_remaining(4) {
                return None;
            }
            Some(AuthResponse::WaitQueue { position: packet.read_u32() })
        }
        code => Some(AuthResponse::Refuse(code)),
    }
}

const MAIL_ERR_EQUIP_ERROR: u32 = 1;
const MAIL_ITEM_TAKEN: u32 = 2;

/// `Player::SendMailResult` (`Player.cpp:2940`) : courrier, action, erreur, puis
/// soit l'erreur d'inventaire (`MAIL_ERR_EQUIP_ERROR`), soit pour un objet pris
/// (`MAIL_ITEM_TAKEN`) le GUID bas et le nombre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendMailResultInfo {
    pub mail_id: u32,
    pub action: u32,
    pub error: u32,
    pub equip_error: Option<u32>,
    pub item_guid_low: Option<u32>,
    pub item_count: Option<u32>,
}

pub fn parse_send_mail_result(packet: &mut Packet) -> Option<SendMailResultInfo> {
    if !packet.has_remaining(12) {
        return None;
    }
    let mail_id = packet.read_u32();
    let action = packet.read_u32();
    let error = packet.read_u32();
    let mut info = SendMailResultInfo {
        mail_id,
        action,
        error,
        equip_error: None,
        item_guid_low: None,
        item_count: None,
    };
    if error == MAIL_ERR_EQUIP_ERROR {
        if !packet.has_remaining(4) {
            return None;
        }
        info.equip_error = Some(packet.read_u32());
    } else if action == MAIL_ITEM_TAKEN {
        if !packet.has_remaining(8) {
            return None;
        }
        info.item_guid_low = Some(packet.read_u32());
        info.item_count = Some(packet.read_u32());
    }
    Some(info)
}

/// `SMSG_CREATURE_QUERY_RESPONSE` (`QueryHandler.cpp:157`), champs du template.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreatureTemplate {
    pub entry: u32,
    pub name: String,
    pub sous_titre: String,
    pub icone: String,
    pub type_flags: u32,
    pub creature_type: u32,
    pub family: u32,
    pub rank: u32,
    pub kill_credit: [u32; 2],
    pub display_ids: [u32; 4],
    pub mod_health: f32,
    pub mod_mana: f32,
    pub racial_leader: bool,
    pub quest_items: [u32; 6],
    pub movement_id: u32,
}

/// Une créature inconnue est annoncée par `entry | 0x8000_0000` seul : renvoyé
/// comme `Err(entry)` pour que l'appelant sache qu'aucun template n'existe.
pub fn parse_creature_template(packet: &mut Packet) -> Option<Result<CreatureTemplate, u32>> {
    if !packet.has_remaining(4) {
        return None;
    }
    let raw = packet.read_u32();
    if raw & 0x8000_0000 != 0 {
        return Some(Err(raw & 0x7FFF_FFFF));
    }
    let name = packet.read_string();
    // name2, name3, name4 : toujours vides (un octet nul chacun).
    if !packet.has_remaining(3) {
        return None;
    }
    let _ = (packet.read_u8(), packet.read_u8(), packet.read_u8());
    let sous_titre = packet.read_string();
    let icone = packet.read_string();
    // flags, type, family, rank, 2 kill credits, 4 modèles, 2 modificateurs,
    // chef racial u8, 6 objets de quête, movement id.
    if !packet.has_remaining(4 * 4 + 8 + 16 + 8 + 1 + 24 + 4) {
        return None;
    }
    let type_flags = packet.read_u32();
    let creature_type = packet.read_u32();
    let family = packet.read_u32();
    let rank = packet.read_u32();
    let kill_credit = [packet.read_u32(), packet.read_u32()];
    let display_ids = [packet.read_u32(), packet.read_u32(), packet.read_u32(), packet.read_u32()];
    let mod_health = packet.read_f32();
    let mod_mana = packet.read_f32();
    let racial_leader = packet.read_u8() != 0;
    let mut quest_items = [0u32; 6];
    for item in &mut quest_items {
        *item = packet.read_u32();
    }
    let movement_id = packet.read_u32();
    Some(Ok(CreatureTemplate {
        entry: raw,
        name,
        sous_titre,
        icone,
        type_flags,
        creature_type,
        family,
        rank,
        kill_credit,
        display_ids,
        mod_health,
        mod_mana,
        racial_leader,
        quest_items,
        movement_id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(octets: &[u8]) -> Packet {
        let mut p = Packet::new(0);
        for &o in octets {
            p.write_u8(o);
        }
        p
    }

    fn u32s(valeurs: &[u32]) -> Vec<u8> {
        valeurs.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn destroy_object_lit_un_guid_fixe_puis_on_death() {
        let guid: u64 = 0xF130_0000_1234_5678;
        let mut octets = guid.to_le_bytes().to_vec();
        octets.push(1);
        assert_eq!(parse_destroy_object(&mut paquet(&octets)), Some((guid, true)));
        octets[8] = 0;
        assert_eq!(parse_destroy_object(&mut paquet(&octets)), Some((guid, false)));
    }

    #[test]
    fn destroy_object_tronque_est_rejete() {
        for n in 0..9 {
            assert_eq!(parse_destroy_object(&mut paquet(&vec![0xAA; n])), None, "{n} octets");
        }
    }

    #[test]
    fn weather_accepte_neuf_octets_dont_abrupt() {
        let mut octets = 3u32.to_le_bytes().to_vec();
        octets.extend(0.75f32.to_le_bytes());
        octets.push(1);
        assert_eq!(parse_weather(&mut paquet(&octets)), Some((3, 0.75, true)));
        assert_eq!(octets.len(), 9);
    }

    #[test]
    fn weather_tronque_est_rejete() {
        for n in 0..9 {
            assert_eq!(parse_weather(&mut paquet(&vec![0; n])), None, "{n} octets");
        }
    }

    #[test]
    fn quest_complete_conserve_xp_argent_honneur() {
        let octets = u32s(&[4641, 250, 1200, 0, 1, 0]);
        let info = parse_quest_complete(&mut paquet(&octets)).expect("paquet complet");
        assert_eq!(
            info,
            QuestCompleteInfo { quest_id: 4641, xp: 250, money: 1200, honor: 0, bonus_talents: 1, arena_points: 0 }
        );
        for n in 0..24 {
            assert!(parse_quest_complete(&mut paquet(&octets[..n])).is_none(), "{n} octets");
        }
    }

    #[test]
    fn quest_invalid_conserve_le_motif() {
        assert_eq!(parse_quest_invalid(&mut paquet(&u32s(&[13]))), Some(13));
        assert_eq!(parse_quest_invalid(&mut paquet(&[1, 0, 0])), None);
    }

    fn echec(code: u8, suite: &[u8]) -> Vec<u8> {
        let mut octets = vec![code];
        octets.extend(0x0100_0000_0000_0042u64.to_le_bytes());
        octets.extend(0u64.to_le_bytes());
        octets.push(0);
        octets.extend_from_slice(suite);
        octets
    }

    #[test]
    fn inventory_failure_decode_guids_et_niveau_requis() {
        let octets = echec(EQUIP_ERR_CANT_EQUIP_LEVEL_I, &u32s(&[20]));
        let f = parse_inventory_change_failure(&mut paquet(&octets)).expect("complet");
        assert_eq!(f.error_code, 1);
        assert_eq!(f.item_guid, 0x0100_0000_0000_0042);
        assert_eq!(f.item2_guid, 0);
        assert_eq!(f.detail, InventoryFailureDetail::NiveauRequis(20));
        // Tronqué avant le niveau : rejeté, pas décodé avec un niveau nul.
        assert!(parse_inventory_change_failure(&mut paquet(&octets[..octets.len() - 1])).is_none());
    }

    #[test]
    fn inventory_failure_decode_confirmation_de_liaison_et_categorie() {
        let mut suite = 7u64.to_le_bytes().to_vec();
        suite.extend(u32s(&[23]));
        suite.extend(9u64.to_le_bytes());
        let f = parse_inventory_change_failure(&mut paquet(&echec(81, &suite))).expect("complet");
        assert_eq!(
            f.detail,
            InventoryFailureDetail::ConfirmationDeLiaison { item_guid: 7, slot: 23, container_guid: 9 }
        );
        let f = parse_inventory_change_failure(&mut paquet(&echec(84, &u32s(&[5])))).expect("complet");
        assert_eq!(f.detail, InventoryFailureDetail::CategorieLimite(5));
    }

    #[test]
    fn inventory_failure_ok_ne_porte_que_le_code() {
        let f = parse_inventory_change_failure(&mut paquet(&[0])).expect("1 octet");
        assert_eq!(f.error_code, 0);
        // Un code non nul sans ses GUID est tronqué.
        assert!(parse_inventory_change_failure(&mut paquet(&[3, 1, 2])).is_none());
        // Code sans champ conditionnel : seulement l'en-tête commun.
        let f = parse_inventory_change_failure(&mut paquet(&echec(3, &[]))).expect("complet");
        assert_eq!(f.detail, InventoryFailureDetail::Aucun);
    }

    fn initial_spells(sorts: &[u32], recharges: &[(u32, u16, u16, u32, u32)]) -> Vec<u8> {
        let mut octets = vec![0u8];
        octets.extend((sorts.len() as u16).to_le_bytes());
        for s in sorts {
            octets.extend(s.to_le_bytes());
            octets.extend(0u16.to_le_bytes());
        }
        octets.extend((recharges.len() as u16).to_le_bytes());
        for (sort, objet, categorie, recharge, recharge_cat) in recharges {
            octets.extend(sort.to_le_bytes());
            octets.extend(objet.to_le_bytes());
            octets.extend(categorie.to_le_bytes());
            octets.extend(recharge.to_le_bytes());
            octets.extend(recharge_cat.to_le_bytes());
        }
        octets
    }

    #[test]
    fn initial_spells_conserve_les_recharges() {
        let octets = initial_spells(&[133, 168], &[(133, 0, 0, 4500, 0), (2487, 6948, 1, 0, 60_000), (9, 0, 0, 1, 0x8000_0000)]);
        let (sorts, recharges) = parse_initial_spells_complet(&mut paquet(&octets)).expect("complet");
        assert_eq!(sorts, vec![133, 168]);
        assert_eq!(recharges.len(), 3);
        assert_eq!(recharges[0].cooldown_ms, 4500);
        assert_eq!((recharges[1].item_id, recharges[1].category, recharges[1].category_cooldown_ms), (6948, 1, 60_000));
        assert!(recharges[2].est_infinie());
        assert!(!recharges[0].est_infinie());
    }

    #[test]
    fn initial_spells_sans_recharge_et_tronque() {
        let octets = initial_spells(&[133], &[]);
        let (sorts, recharges) = parse_initial_spells_complet(&mut paquet(&octets)).expect("complet");
        assert_eq!((sorts.len(), recharges.len()), (1, 0));
        let avec = initial_spells(&[133], &[(1, 0, 0, 10, 0)]);
        for n in [0, 2, 5, 8, 10, avec.len() - 1] {
            assert!(parse_initial_spells_complet(&mut paquet(&avec[..n])).is_none(), "{n} octets");
        }
    }

    #[test]
    fn auth_response_ok_file_et_refus() {
        assert_eq!(parse_auth_response(&mut paquet(&[0x0C])), Some(AuthResponse::Ok));
        let mut file = vec![0x1B];
        file.extend(u32s(&[42]));
        file.push(0);
        assert_eq!(parse_auth_response(&mut paquet(&file)), Some(AuthResponse::WaitQueue { position: 42 }));
        assert_eq!(parse_auth_response(&mut paquet(&[0x0D])), Some(AuthResponse::Refuse(0x0D)));
        assert_eq!(parse_auth_response(&mut paquet(&[0x1B, 1])), None);
        assert_eq!(parse_auth_response(&mut paquet(&[])), None);
    }

    #[test]
    fn send_mail_result_decode_les_champs_conditionnels() {
        let nominal = parse_send_mail_result(&mut paquet(&u32s(&[7, 0, 0]))).expect("12 octets");
        assert_eq!((nominal.equip_error, nominal.item_guid_low, nominal.item_count), (None, None, None));

        let equip = parse_send_mail_result(&mut paquet(&u32s(&[7, 2, 1, 51]))).expect("erreur d'inventaire");
        assert_eq!(equip.equip_error, Some(51));
        assert_eq!(equip.item_guid_low, None);

        let pris = parse_send_mail_result(&mut paquet(&u32s(&[7, 2, 0, 900, 5]))).expect("objet pris");
        assert_eq!((pris.item_guid_low, pris.item_count, pris.equip_error), (Some(900), Some(5), None));

        assert!(parse_send_mail_result(&mut paquet(&u32s(&[7, 2, 1]))).is_none());
        assert!(parse_send_mail_result(&mut paquet(&u32s(&[7, 2, 0, 900]))).is_none());
        assert!(parse_send_mail_result(&mut paquet(&u32s(&[7, 2]))).is_none());
    }

    fn template_creature() -> Vec<u8> {
        let mut o = u32s(&[299]);
        o.extend(b"Garde de Hurlevent\0");
        o.extend([0, 0, 0]);
        o.extend(b"Directions\0");
        o.extend(b"Speak\0");
        o.extend(u32s(&[0x1000, 7, 0, 1, 11, 22, 3001, 3002, 0, 0]));
        o.extend(1.5f32.to_le_bytes());
        o.extend(2.5f32.to_le_bytes());
        o.push(1);
        o.extend(u32s(&[10, 11, 0, 0, 0, 0, 77]));
        o
    }

    #[test]
    fn creature_template_complet() {
        let octets = template_creature();
        let t = parse_creature_template(&mut paquet(&octets)).expect("complet").expect("connue");
        assert_eq!(t.entry, 299);
        assert_eq!(t.name, "Garde de Hurlevent");
        assert_eq!((t.sous_titre.as_str(), t.icone.as_str()), ("Directions", "Speak"));
        assert_eq!((t.type_flags, t.creature_type, t.family, t.rank), (0x1000, 7, 0, 1));
        assert_eq!(t.kill_credit, [11, 22]);
        assert_eq!(t.display_ids, [3001, 3002, 0, 0]);
        assert_eq!((t.mod_health, t.mod_mana, t.racial_leader), (1.5, 2.5, true));
        assert_eq!(t.quest_items, [10, 11, 0, 0, 0, 0]);
        assert_eq!(t.movement_id, 77);
        for n in [3, 8, octets.len() - 1] {
            assert!(parse_creature_template(&mut paquet(&octets[..n])).is_none(), "{n} octets");
        }
    }

    #[test]
    fn creature_template_inconnue() {
        let octets = u32s(&[299 | 0x8000_0000]);
        assert_eq!(parse_creature_template(&mut paquet(&octets)), Some(Err(299)));
    }
}

/// TSK-781 -- `SMSG_SPELL_COOLDOWN` : GUID (8), drapeaux (1), puis des paires (sort, recharge en ms)
/// jusqu'a la fin du paquet (`Unit::BuildCooldownPacket`, AzerothCore). Une paire tronquee est ignoree.
pub fn parse_spell_cooldown(packet: &mut Packet) -> Vec<(u32, u32)> {
    if !packet.has_remaining(9) {
        return Vec::new();
    }
    let _guid = packet.read_u64();
    let _flags = packet.read_u8();
    let mut out = Vec::new();
    while packet.has_remaining(8) {
        let spell = packet.read_u32();
        let ms = packet.read_u32();
        out.push((spell, ms));
    }
    out
}

/// TSK-781 -- `SMSG_COOLDOWN_EVENT` : sort (4) puis GUID (8) ; la recharge du sort est levee.
pub fn parse_cooldown_event(packet: &mut Packet) -> Option<u32> {
    if !packet.has_remaining(4) {
        return None;
    }
    Some(packet.read_u32())
}

#[cfg(test)]
mod tests_tsk781 {
    use super::*;

    #[test]
    fn la_recharge_annoncee_apres_un_lancement_se_lit_par_paires() {
        let mut p = Packet::new(0);
        p.write_u64(0x12);
        p.write_u8(1);
        p.write_u32(8690);
        p.write_u32(900_000);
        p.write_u32(39937);
        p.write_u32(900_000);
        let mut p = Packet::with_data(0, p.data);
        assert_eq!(parse_spell_cooldown(&mut p), vec![(8690, 900_000), (39937, 900_000)]);
    }

    #[test]
    fn la_levee_de_recharge_donne_le_sort() {
        let mut p = Packet::new(0);
        p.write_u32(8690);
        p.write_u64(0x12);
        assert_eq!(parse_cooldown_event(&mut Packet::with_data(0, p.data)), Some(8690));
    }
}
