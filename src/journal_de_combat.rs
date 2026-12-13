//! TSK-675 -- alimente le journal de combat du FrameXML.
//!
//! `Blizzard_CombatLog` n'ecrit que ce qu'un `COMBAT_LOG_EVENT` lui apporte :
//! un sous-evenement (`SWING_DAMAGE`, `SPELL_DAMAGE`...), la source, la cible
//! et les champs propres au sous-evenement, dans l'ordre du client 3.3.5a. Le
//! journal de l'hote (`net_entities::CombatLog`) ne garde que du texte deja
//! formate : ce module repart des `CombatEvent` du reseau, qui portent encore
//! les GUID, les montants et le sort.

use std::collections::VecDeque;

use bevy::prelude::*;
use quest3d_lua::api::combat_log::{Champ, EvenementDeCombat, Partie};
use quest3d_net::world::combat::CombatEvent;

use crate::gui_host::{UiFamily, UiFamilyRegistry};

// `COMBATLOG_OBJECT_*` (`Constants.lua`).
const AFFILIATION_MINE: u32 = 0x0001;
const AFFILIATION_OUTSIDER: u32 = 0x0008;
const REACTION_FRIENDLY: u32 = 0x0010;
const REACTION_NEUTRAL: u32 = 0x0020;
const REACTION_HOSTILE: u32 = 0x0040;
const CONTROL_PLAYER: u32 = 0x0100;
const CONTROL_NPC: u32 = 0x0200;
const TYPE_PLAYER: u32 = 0x0400;
const TYPE_NPC: u32 = 0x0800;
const TYPE_PET: u32 = 0x1000;
const TYPE_OBJECT: u32 = 0x4000;

/// Evenements en attente, dans l'ordre d'arrivee.
#[derive(Resource, Default)]
pub struct JournalDeCombatStructure {
    pub a_emettre: VecDeque<EvenementDeCombat>,
    /// Nom du joueur local, que `net_entities` ne peut pas lire lui-meme
    /// (il n'importe pas `net_movement`).
    pub nom_du_joueur: String,
}

/// Tient `nom_du_joueur` a jour.
pub fn suivre_le_nom_du_joueur_system(
    apparence: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    mut journal: ResMut<JournalDeCombatStructure>,
) {
    let Some(apparence) = apparence else { return };
    if journal.nom_du_joueur != apparence.name {
        journal.nom_du_joueur = apparence.name.clone();
    }
}

/// Drapeaux d'une partie. Le serveur ne dit pas la reaction d'une unite dans
/// ces paquets : une unite qui frappe le joueur, ou que le joueur frappe, est
/// dite hostile, les autres neutres. L'affiliation et le type viennent du GUID
/// (partie haute : 0x0000 joueur, 0xF130 creature, 0xF140 familier).
pub fn drapeaux(guid: u64, joueur: u64, contre_le_joueur: bool) -> u32 {
    if guid == joueur {
        return AFFILIATION_MINE | REACTION_FRIENDLY | CONTROL_PLAYER | TYPE_PLAYER;
    }
    let reaction = if contre_le_joueur { REACTION_HOSTILE } else { REACTION_NEUTRAL };
    let haut = (guid >> 48) as u16;
    let (controle, genre) = match haut {
        0x0000 => (CONTROL_PLAYER, TYPE_PLAYER),
        0xF140 => (CONTROL_NPC, TYPE_PET),
        0xF110 | 0xF120 => (CONTROL_NPC, TYPE_OBJECT),
        _ => (CONTROL_NPC, TYPE_NPC),
    };
    AFFILIATION_OUTSIDER | reaction | controle | genre
}

fn horodatage() -> f64 {
    quest3d_plateforme::time::SystemTime::now()
        .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn n(v: impl Into<f64>) -> Champ {
    Champ::Nombre(v.into())
}

fn oui_ou_nil(b: bool) -> Champ {
    if b { Champ::Booleen(true) } else { Champ::Nil }
}

/// Traduit un evenement du reseau. `nom` resout un GUID en nom affichable.
/// `None` pour ce que le journal du client ne montre pas (debut/fin d'attaque,
/// debut d'incantation, echec d'incantation, qui part en erreur d'interface).
#[cfg(test)]
pub fn depuis(evenement: &CombatEvent, joueur: u64, nom: &dyn Fn(u64) -> String) -> Option<EvenementDeCombat> {
    tous(evenement, joueur, nom).into_iter().next()
}

/// TSK-937 -- toutes les lignes de journal qu'un evenement reseau produit (un `SMSG_SPELL_GO`
/// avec trois rates en fait quatre : `SPELL_CAST_SUCCESS` puis trois `SPELL_MISSED`).
pub fn tous(evenement: &CombatEvent, joueur: u64, nom: &dyn Fn(u64) -> String) -> Vec<EvenementDeCombat> {
    let partie = |guid: u64, autre: u64| Partie {
        guid,
        nom: (guid != 0).then(|| nom(guid)),
        drapeaux: if guid == 0 { 0 } else { drapeaux(guid, joueur, autre == joueur) },
    };
    let sort = |id: u32, ecole: u8| {
        let (libelle, _, _, _) = crate::spell_ui::spell_info(id);
        [n(id), Champ::Texte(libelle.to_string()), n(ecole)]
    };
    let fabriquer = |sous_evenement: &str, source: u64, cible: u64, champs: Vec<Champ>| EvenementDeCombat {
        horodatage: horodatage(),
        sous_evenement: sous_evenement.to_string(),
        source: partie(source, cible),
        cible: partie(cible, source),
        champs,
    };
    let texte = |s: &str| Champ::Texte(s.to_string());
    // Evenements a plusieurs lignes (TSK-937).
    match evenement {
        CombatEvent::SpellGo { caster_guid, spell_id, hits, misses, .. } => {
            let cible = hits.first().copied().or_else(|| misses.first().map(|m| m.target)).unwrap_or(0);
            let mut lignes = vec![fabriquer("SPELL_CAST_SUCCESS", *caster_guid, cible, sort(*spell_id, 0).to_vec())];
            for rate in misses {
                let mut champs = sort(*spell_id, 0).to_vec();
                champs.push(texte(quest3d_net::world::combat::libelle_de_rate(rate.reason)));
                lignes.push(fabriquer("SPELL_MISSED", *caster_guid, rate.target, champs));
            }
            return lignes;
        }
        // TSK-984 lot C : auras rompues et dissipations manquees, une ligne par aura.
        CombatEvent::AuraRompue { caster_guid, victim_guid, spell_id, sorts } | CombatEvent::DispelFailed { caster_guid, victim_guid, spell_id, sorts } => {
            let nom = if matches!(evenement, CombatEvent::AuraRompue { .. }) { "SPELL_AURA_BROKEN_SPELL" } else { "SPELL_DISPEL_FAILED" };
            return sorts
                .iter()
                .map(|aura| {
                    let mut champs = sort(*spell_id, 0).to_vec();
                    champs.extend(sort(*aura, 0));
                    if nom == "SPELL_AURA_BROKEN_SPELL" {
                        champs.push(texte("DEBUFF"));
                    }
                    fabriquer(nom, *caster_guid, *victim_guid, champs)
                })
                .collect();
        }
        CombatEvent::SpellMissLog { caster_guid, spell_id, misses } => {
            return misses
                .iter()
                .map(|rate| {
                    let mut champs = sort(*spell_id, 0).to_vec();
                    champs.push(texte(quest3d_net::world::combat::libelle_de_rate(rate.reason)));
                    fabriquer("SPELL_MISSED", *caster_guid, rate.target, champs)
                })
                .collect();
        }
        CombatEvent::Dispel { caster_guid, victim_guid, spell_id, stolen, dispelled } => {
            let nom = if *stolen { "SPELL_STOLEN" } else { "SPELL_DISPEL" };
            return dispelled
                .iter()
                .map(|aura| {
                    let mut champs = sort(*spell_id, 0).to_vec();
                    champs.extend(sort(*aura, 0));
                    // Un ennemi vole ou dissipe un avantage ; un allie retire un desavantage.
                    champs.push(texte(if *stolen { "BUFF" } else { "DEBUFF" }));
                    fabriquer(nom, *caster_guid, *victim_guid, champs)
                })
                .collect();
        }
        CombatEvent::LogExecute { caster_guid, spell_id, effets } => {
            use quest3d_net::world::combat::EffetExecute;
            return effets
                .iter()
                .filter_map(|effet| {
                    let base = sort(*spell_id, 0).to_vec();
                    Some(match effet {
                        EffetExecute::Interruption { cible, sort: interrompu } => {
                            let mut champs = base;
                            champs.extend(sort(*interrompu, 0));
                            fabriquer("SPELL_INTERRUPT", *caster_guid, *cible, champs)
                        }
                        EffetExecute::Drain { cible, montant, pouvoir } => {
                            let mut champs = base;
                            champs.extend([n(*montant), n(*pouvoir), n(0)]);
                            fabriquer("SPELL_DRAIN", *caster_guid, *cible, champs)
                        }
                        EffetExecute::AttaquesSupplementaires { cible, nombre } => {
                            let mut champs = base;
                            champs.push(n(*nombre));
                            fabriquer("SPELL_EXTRA_ATTACKS", *caster_guid, *cible, champs)
                        }
                        EffetExecute::Durabilite { cible, .. } => fabriquer("SPELL_DURABILITY_DAMAGE", *caster_guid, *cible, base),
                        EffetExecute::Invocation { cible } => fabriquer("SPELL_SUMMON", *caster_guid, *cible, base),
                        EffetExecute::Resurrection { cible } => fabriquer("SPELL_RESURRECT", *caster_guid, *cible, base),
                        EffetExecute::Objet { .. } => fabriquer("SPELL_CREATE", *caster_guid, 0, base),
                        EffetExecute::Verrou { .. } => return None,
                    })
                })
                .collect();
        }
        _ => {}
    }
    let (sous_evenement, source, cible, champs): (&str, u64, u64, Vec<Champ>) = match evenement {
        CombatEvent::Damage { attacker_guid, victim_guid, total_damage, crit, miss } => {
            if *miss {
                ("SWING_MISSED", *attacker_guid, *victim_guid, vec![Champ::Texte("MISS".into())])
            } else {
                // amount, overkill, school, resisted, blocked, absorbed, critical, glancing, crushing
                let champs = vec![
                    n(*total_damage), n(0), n(1), Champ::Nil, Champ::Nil, Champ::Nil,
                    oui_ou_nil(*crit), Champ::Nil, Champ::Nil,
                ];
                ("SWING_DAMAGE", *attacker_guid, *victim_guid, champs)
            }
        }
        CombatEvent::SpellDamage { attacker_guid, victim_guid, spell_id, damage, absorbed, resisted, school_mask, crit }
        | CombatEvent::PeriodicDamage {
            caster_guid: attacker_guid, victim_guid, spell_id, damage, absorbed, resisted, school_mask, crit,
        } => {
            let periodique = matches!(evenement, CombatEvent::PeriodicDamage { .. });
            let mut champs = sort(*spell_id, *school_mask).to_vec();
            champs.extend([
                n(*damage), n(0), n(*school_mask),
                if *resisted > 0 { n(*resisted) } else { Champ::Nil },
                Champ::Nil,
                if *absorbed > 0 { n(*absorbed) } else { Champ::Nil },
                oui_ou_nil(*crit), Champ::Nil, Champ::Nil,
            ]);
            let nom = if periodique { "SPELL_PERIODIC_DAMAGE" } else { "SPELL_DAMAGE" };
            (nom, *attacker_guid, *victim_guid, champs)
        }
        CombatEvent::EnvironmentalDamage { victim_guid, kind, damage, absorbed, resisted } => {
            // environmentalType, amount, overkill, school, resisted, blocked, absorbed, critical…
            // Pas de source : le dégât vient du décor (0, comme le client d'origine).
            let champs = vec![
                Champ::Texte(kind.nom_du_journal().to_string()), n(*damage), n(0), n(1),
                if *resisted > 0 { n(*resisted) } else { Champ::Nil },
                Champ::Nil,
                if *absorbed > 0 { n(*absorbed) } else { Champ::Nil },
                Champ::Nil, Champ::Nil, Champ::Nil,
            ];
            ("ENVIRONMENTAL_DAMAGE", 0, *victim_guid, champs)
        }
        CombatEvent::PeriodicHeal { caster_guid, victim_guid, spell_id, heal, absorbed, crit } => {
            // amount, overhealing, absorbed, critical
            let mut champs = sort(*spell_id, 2).to_vec();
            champs.extend([n(*heal), n(0), n(*absorbed), oui_ou_nil(*crit)]);
            ("SPELL_PERIODIC_HEAL", *caster_guid, *victim_guid, champs)
        }
        // TSK-937 : le reste du journal 3.3.5.
        CombatEvent::SpellHeal { caster_guid, victim_guid, spell_id, heal, overheal, absorbed, crit } => {
            let mut champs = sort(*spell_id, 2).to_vec();
            champs.extend([n(*heal), n(*overheal), n(*absorbed), oui_ou_nil(*crit)]);
            ("SPELL_HEAL", *caster_guid, *victim_guid, champs)
        }
        CombatEvent::SpellStart { caster_guid, spell_id, targets, .. } => {
            ("SPELL_CAST_START", *caster_guid, targets.object.unwrap_or(0), sort(*spell_id, 0).to_vec())
        }
        CombatEvent::CastFailed { spell_id, result, .. } => {
            let mut champs = sort(*spell_id, 0).to_vec();
            champs.push(texte(crate::echecs_de_sort::nom_du_texte(*result).unwrap_or("SPELL_FAILED_ERROR")));
            ("SPELL_CAST_FAILED", joueur, 0, champs)
        }
        CombatEvent::Energize { caster_guid, victim_guid, spell_id, power_type, amount } => {
            let mut champs = sort(*spell_id, 0).to_vec();
            champs.extend([n(*amount), n(*power_type)]);
            ("SPELL_ENERGIZE", *caster_guid, *victim_guid, champs)
        }
        CombatEvent::Instakill { caster_guid, victim_guid, spell_id } => {
            ("SPELL_INSTAKILL", *caster_guid, *victim_guid, sort(*spell_id, 0).to_vec())
        }
        CombatEvent::DamageShield { caster_guid, victim_guid, spell_id, damage, overkill, school_mask } => {
            let mut champs = sort(*spell_id, *school_mask as u8).to_vec();
            champs.extend([n(*damage), n(*overkill), n(*school_mask), Champ::Nil, Champ::Nil, Champ::Nil, Champ::Nil, Champ::Nil, Champ::Nil]);
            ("DAMAGE_SHIELD", *caster_guid, *victim_guid, champs)
        }
        CombatEvent::AuraChangee { lanceur, cible, spell_id, debuff, charges, genre } => {
            use quest3d_net::world::combat::GenreAura;
            let mut champs = sort(*spell_id, 0).to_vec();
            champs.push(texte(if *debuff { "DEBUFF" } else { "BUFF" }));
            let nom = match genre {
                GenreAura::Appliquee => "SPELL_AURA_APPLIED",
                GenreAura::Retiree => "SPELL_AURA_REMOVED",
                GenreAura::Rafraichie => "SPELL_AURA_REFRESH",
                GenreAura::DoseAjoutee => {
                    champs.push(n(*charges));
                    "SPELL_AURA_APPLIED_DOSE"
                }
                GenreAura::DoseRetiree => {
                    champs.push(n(*charges));
                    "SPELL_AURA_REMOVED_DOSE"
                }
            };
            (nom, *lanceur, *cible, champs)
        }
        CombatEvent::UniteMorte { guid } => ("UNIT_DIED", 0, *guid, Vec::new()),
        // TSK-984 lot C.
        CombatEvent::SpellFailure { caster_guid, spell_id, result, .. } if *caster_guid != joueur => {
            let mut champs = sort(*spell_id, 0).to_vec();
            champs.push(texte(crate::echecs_de_sort::nom_du_texte(*result).unwrap_or("SPELL_FAILED_INTERRUPTED")));
            ("SPELL_CAST_FAILED", *caster_guid, 0, champs)
        }
        CombatEvent::Immune { caster_guid, victim_guid, spell_id, .. } => {
            let mut champs = sort(*spell_id, 0).to_vec();
            champs.push(texte("IMMUNE"));
            ("SPELL_MISSED", *caster_guid, *victim_guid, champs)
        }
        CombatEvent::Resiste { caster_guid, victim_guid, spell_id, .. } => {
            let mut champs = sort(*spell_id, 0).to_vec();
            champs.push(texte("RESIST"));
            ("SPELL_MISSED", *caster_guid, *victim_guid, champs)
        }
        CombatEvent::PartyKill { tueur, victime } => ("PARTY_KILL", *tueur, *victime, Vec::new()),
        _ => return Vec::new(),
    };
    vec![fabriquer(sous_evenement, source, cible, champs)]
}

/// TSK-937 -- ce qu'une case d'aura a change entre `avant` et `apres`, pour le journal.
pub fn changements_d_aura(
    cible: u64,
    avant: Option<&quest3d_net::world::auras::AuraInfo>,
    apres: Option<&quest3d_net::world::auras::AuraInfo>,
) -> Vec<CombatEvent> {
    use quest3d_net::world::combat::GenreAura;
    let ligne = |a: &quest3d_net::world::auras::AuraInfo, genre: GenreAura| CombatEvent::AuraChangee {
        lanceur: a.caster_guid,
        cible,
        spell_id: a.spell_id,
        debuff: a.is_debuff,
        charges: a.stacks,
        genre,
    };
    match (avant, apres) {
        (None, Some(a)) => vec![ligne(a, GenreAura::Appliquee)],
        (Some(a), None) => vec![ligne(a, GenreAura::Retiree)],
        (Some(a), Some(b)) if a.spell_id != b.spell_id => vec![ligne(a, GenreAura::Retiree), ligne(b, GenreAura::Appliquee)],
        (Some(a), Some(b)) if b.stacks > a.stacks => vec![ligne(b, GenreAura::DoseAjoutee)],
        (Some(a), Some(b)) if b.stacks < a.stacks => vec![ligne(b, GenreAura::DoseRetiree)],
        (Some(_), Some(b)) => vec![ligne(b, GenreAura::Rafraichie)],
        (None, None) => Vec::new(),
    }
}

/// Porte les evenements en attente jusqu'au journal du FrameXML : historique
/// (pour le refiltrage), puis `COMBAT_LOG_EVENT_UNFILTERED` et, s'il passe
/// les filtres choisis, `COMBAT_LOG_EVENT`.
pub fn sync_lua_combat_log_system(
    mut journal: ResMut<JournalDeCombatStructure>,
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    windows: Query<&Window>,
    mut gui_state: ResMut<quest3d_gui::GuiState>,
) {
    if journal.a_emettre.is_empty() {
        return;
    }
    if !registry.as_ref().is_some_and(|r| r.is_lua(UiFamily::Chat)) {
        journal.a_emettre.clear();
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    let mut emis = false;
    for evenement in journal.a_emettre.drain(..) {
        match quest3d_lua::api::combat_log::ajouter(&engine.lua, &evenement) {
            Ok((visible, valeurs)) => {
                let _ = engine.fire_event_with_values("COMBAT_LOG_EVENT_UNFILTERED", valeurs.clone());
                if visible {
                    if let Err(e) = engine.fire_event_with_values("COMBAT_LOG_EVENT", valeurs) {
                        warn!("[journal_de_combat] COMBAT_LOG_EVENT en echec : {e}");
                    }
                    emis = true;
                }
            }
            Err(e) => warn!("[journal_de_combat] entree refusee : {e:?}"),
        }
    }

    if emis {
        if let Ok(window) = windows.single() {
            let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
            let roots = UiFamily::Chat.root_frames();
            let sub_arena = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &roots);
            crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub_arena, &roots, screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOI: u64 = 0x0000_0000_0000_0007;
    const LOUP: u64 = 0xF130_0000_1234_0001;

    fn nom(guid: u64) -> String {
        if guid == MOI { "Moi".into() } else { "Loup".into() }
    }

    fn texte_de(c: &Champ) -> &str {
        match c {
            Champ::Texte(t) => t,
            _ => "",
        }
    }

    #[test]
    fn tsk937_soin_debut_rate_aura_et_mort() {
        use quest3d_net::world::auras::AuraInfo;
        use quest3d_net::world::combat::{SpellCastTargets, SpellMiss};
        let soin = CombatEvent::SpellHeal { caster_guid: MOI, victim_guid: LOUP, spell_id: 2050, heal: 120, overheal: 20, absorbed: 0, crit: true };
        let e = depuis(&soin, MOI, &nom).unwrap();
        assert_eq!(e.sous_evenement, "SPELL_HEAL");
        assert!(matches!(e.champs[3], Champ::Nombre(v) if v == 120.0));
        let debut = CombatEvent::SpellStart { caster_guid: LOUP, spell_id: 100, cast_time: 2000, cast_count: 0, targets: SpellCastTargets { object: Some(MOI), ..Default::default() } };
        let e = depuis(&debut, MOI, &nom).unwrap();
        assert_eq!((e.sous_evenement.as_str(), e.cible.guid), ("SPELL_CAST_START", MOI));
        let go = CombatEvent::SpellGo { caster_guid: MOI, spell_id: 100, cast_count: 0, timestamp: 0, targets: SpellCastTargets::default(), hits: vec![], misses: vec![SpellMiss { target: LOUP, reason: 3, reflect_result: None }] };
        let lignes = tous(&go, MOI, &nom);
        assert_eq!(lignes.len(), 2);
        assert_eq!(lignes[1].sous_evenement, "SPELL_MISSED");
        assert_eq!(texte_de(&lignes[1].champs[3]), "DODGE");
        let aura = AuraInfo { slot: 0, spell_id: 5, flags: 0, level: 80, stacks: 1, duration_ms: 0, remaining_ms: 0, is_debuff: true, caster_guid: LOUP };
        let mut deux = aura.clone();
        deux.stacks = 2;
        let c = changements_d_aura(MOI, None, Some(&aura));
        let e = depuis(&c[0], MOI, &nom).unwrap();
        assert_eq!((e.sous_evenement.as_str(), texte_de(&e.champs[3])), ("SPELL_AURA_APPLIED", "DEBUFF"));
        let c = changements_d_aura(MOI, Some(&aura), Some(&deux));
        let e = depuis(&c[0], MOI, &nom).unwrap();
        assert_eq!(e.sous_evenement, "SPELL_AURA_APPLIED_DOSE");
        assert!(matches!(e.champs[4], Champ::Nombre(v) if v == 2.0));
        assert_eq!(depuis(&changements_d_aura(MOI, Some(&aura), None)[0], MOI, &nom).unwrap().sous_evenement, "SPELL_AURA_REMOVED");
        // TSK-984 lot C.
        let immunite = depuis(&CombatEvent::Immune { caster_guid: MOI, victim_guid: LOUP, spell_id: 116, physique: false }, MOI, &nom).unwrap();
        assert_eq!(immunite.sous_evenement, "SPELL_MISSED");
        assert!(matches!(immunite.champs.last(), Some(Champ::Texte(t)) if t == "IMMUNE"));
        let rompues = tous(&CombatEvent::AuraRompue { caster_guid: MOI, victim_guid: LOUP, spell_id: 116, sorts: vec![118, 122] }, MOI, &nom);
        assert_eq!(rompues.len(), 2);
        assert_eq!(rompues[1].sous_evenement, "SPELL_AURA_BROKEN_SPELL");
        assert!(depuis(&CombatEvent::SpellFailure { caster_guid: MOI, cast_count: 0, spell_id: 116, result: 28, autres: false }, MOI, &nom).is_none(), "le joueur a deja SPELL_CAST_FAILED par CastFailed");
        assert_eq!(depuis(&CombatEvent::SpellFailure { caster_guid: LOUP, cast_count: 0, spell_id: 116, result: 28, autres: true }, MOI, &nom).unwrap().sous_evenement, "SPELL_CAST_FAILED");
        assert_eq!(depuis(&CombatEvent::PartyKill { tueur: MOI, victime: LOUP }, MOI, &nom).unwrap().sous_evenement, "PARTY_KILL");
        let mort = depuis(&CombatEvent::UniteMorte { guid: LOUP }, MOI, &nom).unwrap();
        assert_eq!((mort.sous_evenement.as_str(), mort.source.guid, mort.cible.nom.as_deref()), ("UNIT_DIED", 0, Some("Loup")));
    }

    #[test]
    fn un_coup_de_melee_devient_swing_damage() {
        let e = depuis(
            &CombatEvent::Damage { attacker_guid: MOI, victim_guid: LOUP, total_damage: 12, crit: true, miss: false },
            MOI,
            &nom,
        )
        .expect("un coup se journalise");
        assert_eq!(e.sous_evenement, "SWING_DAMAGE");
        assert_eq!(e.source.drapeaux & AFFILIATION_MINE, AFFILIATION_MINE, "la source est le joueur");
        assert_eq!(e.cible.drapeaux & (TYPE_NPC | REACTION_HOSTILE), TYPE_NPC | REACTION_HOSTILE);
        assert_eq!(e.champs[0], Champ::Nombre(12.0), "le montant vient en premier");
        assert_eq!(e.champs[6], Champ::Booleen(true), "le critique est le septieme champ");
    }

    #[test]
    fn des_degats_de_sort_portent_le_sort_puis_le_montant() {
        let e = depuis(
            &CombatEvent::SpellDamage {
                attacker_guid: LOUP, victim_guid: MOI, spell_id: 133, damage: 30,
                absorbed: 5, resisted: 0, school_mask: 4, crit: false,
            },
            MOI,
            &nom,
        )
        .unwrap();
        assert_eq!(e.sous_evenement, "SPELL_DAMAGE");
        assert_eq!(e.champs[0], Champ::Nombre(133.0));
        assert_eq!(e.champs[3], Champ::Nombre(30.0), "montant apres id, nom et ecole du sort");
        assert_eq!(e.champs[8], Champ::Nombre(5.0), "absorbe");
        assert_eq!(e.source.nom.as_deref(), Some("Loup"));
    }

    #[test]
    fn tsk746_une_chute_devient_environmental_damage_sans_source() {
        use quest3d_net::world::combat::EnvironmentalDamageKind;
        let e = depuis(
            &CombatEvent::EnvironmentalDamage {
                victim_guid: MOI, kind: EnvironmentalDamageKind::Fall, damage: 137, absorbed: 11, resisted: 5,
            },
            MOI,
            &nom,
        )
        .expect("un dégât d'environnement se journalise");
        assert_eq!(e.sous_evenement, "ENVIRONMENTAL_DAMAGE");
        assert_eq!(e.champs[0], Champ::Texte("Falling".into()), "le type vient en premier");
        assert_eq!(e.champs[1], Champ::Nombre(137.0), "montant");
        assert_eq!(e.champs[4], Champ::Nombre(5.0), "résisté");
        assert_eq!(e.champs[6], Champ::Nombre(11.0), "absorbé");
        assert_eq!(e.cible.nom.as_deref(), Some("Moi"));
    }

    #[test]
    fn ce_que_le_client_ne_journalise_pas_est_ignore() {
        assert!(depuis(&CombatEvent::AttackStart { attacker_guid: MOI, victim_guid: LOUP }, MOI, &nom).is_none());
    }

    /// Le chemin entier cote Lua : l'evenement atteint la fenetre du journal.
    #[test]
    fn un_coup_atteint_la_fenetre_du_journal() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        crate::gui_host::init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");
        engine.lua.load("COMBATLOG:Show()").exec().expect("affiche le journal");
        let avant: i64 = engine.lua.load("return COMBATLOG:GetNumMessages()").eval().unwrap();

        let e = depuis(
            &CombatEvent::Damage { attacker_guid: MOI, victim_guid: LOUP, total_damage: 12, crit: false, miss: false },
            MOI,
            &nom,
        )
        .unwrap();
        let (visible, valeurs) = quest3d_lua::api::combat_log::ajouter(&engine.lua, &e).unwrap();
        assert!(visible, "le filtre par defaut garde mes coups");
        engine.fire_event_with_values("COMBAT_LOG_EVENT", valeurs).expect("COMBAT_LOG_EVENT");

        let apres: i64 = engine.lua.load("return COMBATLOG:GetNumMessages()").eval().unwrap();
        assert_eq!(apres, avant + 1, "une ligne de plus dans le journal");
        let ligne: String = engine
            .lua
            .load("local m = COMBATLOG.__messages; return m[#m].texte")
            .eval()
            .unwrap_or_default();
        assert!(ligne.contains("12"), "la ligne dit le montant : {ligne:?}");
    }
}
