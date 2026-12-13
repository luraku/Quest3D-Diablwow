//! Bindings de l'API Blizzard Spell* (GetSpellInfo, GetSpellCooldown, CastSpellByName, etc.)

use std::borrow::Cow;
use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::{LuaGameState, SpellData};

/// Numero de rang d'une fiche du grimoire (« Rank 3 » -> 3), 0 sans rang.
fn numero_de_rang(rang: &str) -> u32 {
    rang.rsplit(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Identifiant du sort connu portant ce nom (sans tenir compte de la casse,
/// comme le client). Plusieurs rangs portent le meme nom : le plus haut gagne,
/// `CastSpellByName('Fireball')` lance le meilleur rang. Un sort passif ne se
/// lance pas, il n'est retenu que si `lancable` est faux.
fn id_du_sort_par_nom(state: &LuaGameState, nom: &str, lancable: bool) -> Option<u32> {
    state
        .grimoire_sorts
        .iter()
        .filter(|(_, f)| f.nom.eq_ignore_ascii_case(nom) && !(lancable && f.passif))
        .max_by_key(|(id, f)| (numero_de_rang(&f.rang), **id))
        .map(|(id, _)| *id)
}

/// Indice d'école (0 physique … 6 arcane) d'un masque : la première école du masque, comme
/// `GetFirstSchoolInMask` d'AC ; un masque vide ou physique donne 0.
fn indice_d_ecole(masque: u8) -> usize {
    if masque == 0 || masque & 1 != 0 {
        0
    } else {
        (masque.trailing_zeros() as usize).min(6)
    }
}

/// Famille de sorts (`SpellFamilyName`) de la classe d'un joueur (AC `SharedDefines.h`,
/// `SPELLFAMILY_*`). 0 si la classe n'est pas connue : le filtre est alors désactivé.
pub fn famille_de_classe(classe: u8) -> u32 {
    match classe {
        1 => 4,   // guerrier
        2 => 10,  // paladin
        3 => 9,   // chasseur
        4 => 8,   // voleur
        5 => 6,   // prêtre
        6 => 15,  // chevalier de la mort
        7 => 11,  // chaman
        8 => 3,   // mage
        9 => 5,   // démoniste
        11 => 7,  // druide
        _ => 0,
    }
}

/// Encadrement du total d'un modificateur de talent pour un sort, `(plancher, plafond)`.
///
/// Le serveur additionne chaque modificateur dont le masque recoupe celui du sort, **une fois**
/// (AC `Player::ApplySpellMod` + `SpellInfo::IsAffected`). Le paquet, lui, donne pour chaque
/// bit la somme des modificateurs qui le couvrent (`Player::AddSpellMod`, `Player.cpp:10015`).
/// Pour un sort à un seul bit, ou quand tous ses bits portent le même total, le total du paquet
/// est exact. Sinon le vrai total est entre le total de plus grande amplitude (plancher : un
/// modificateur couvrant ce bit est forcément compté) et la somme des totaux par bit (plafond :
/// un modificateur couvrant plusieurs bits y serait compté plusieurs fois). Les deux bornes
/// coïncident dans le cas courant ; sinon on garde le plancher.
fn total_de_talent(table: &std::collections::HashMap<(u8, u8), i32>, op: u8, famille: [u32; 3]) -> i32 {
    encadrement_de_talent(table, op, famille).0
}

fn encadrement_de_talent(
    table: &std::collections::HashMap<(u8, u8), i32>,
    op: u8,
    famille: [u32; 3],
) -> (i32, i32) {
    let totaux: Vec<i32> = (0u8..96)
        .filter(|&b| famille[(b / 32) as usize] & (1u32 << (b % 32)) != 0)
        .filter_map(|b| table.get(&(op, b)).copied())
        .collect();
    let plancher = totaux.iter().copied().max_by_key(|v| v.abs()).unwrap_or(0);
    (plancher, totaux.iter().sum())
}

/// TSK-513 : (plat, pourcentage) des talents du joueur pour l'opération `op` sur ce sort, avec le
/// même filtre de famille que le coût et l'incantation (somme des bits de famille du sort).
pub fn modificateur_de_talent(state: &LuaGameState, fiche: &crate::state::SortDuGrimoire, op: u8) -> (i32, i32) {
    if !touche_par_les_talents(state, fiche) {
        return (0, 0);
    }
    let ctx = &state.contexte_de_cout;
    (
        encadrement_de_talent(&ctx.talents_plat, op, fiche.famille).1,
        encadrement_de_talent(&ctx.talents_pct, op, fiche.famille).1,
    )
}

/// Le sort est-il touché par les talents du joueur ? Même famille que sa classe, comme
/// `IsAffected(affectSpell->SpellFamilyName, mask)`. Une classe inconnue laisse tout passer.
fn touche_par_les_talents(state: &LuaGameState, fiche: &crate::state::SortDuGrimoire) -> bool {
    let attendue = famille_de_classe(state.player.class_id);
    attendue == 0 || fiche.famille_nom == 0 || fiche.famille_nom == attendue
}

/// `SPELLMOD_RANGE` et `SPELLMOD_CASTING_TIME` (AC `SpellDefines.h:81,86`).
const SPELLMOD_RANGE: u8 = 5;
const SPELLMOD_CASTING_TIME: u8 = 10;

/// Temps d'incantation en ms après talents (AC `Player::ApplySpellMod`, `Player.cpp:9990`) :
/// `(base + plat) × (1 + pourcentage)`, 0 si la somme n'est pas positive. Un sort instantané
/// le reste.
fn temps_d_incantation(state: &LuaGameState, fiche: &crate::state::SortDuGrimoire) -> u32 {
    let ctx = &state.contexte_de_cout;
    let (plat, pct) = if touche_par_les_talents(state, fiche) {
        (
            total_de_talent(&ctx.talents_plat, SPELLMOD_CASTING_TIME, fiche.famille),
            total_de_talent(&ctx.talents_pct, SPELLMOD_CASTING_TIME, fiche.famille),
        )
    } else {
        (0, 0)
    };
    let base = fiche.incantation_ms as i64 + i64::from(plat);
    if fiche.incantation_ms == 0 || base <= 0 {
        return 0;
    }
    (base as f32 * (1.0f32 + pct as f32 / 100.0f32)).max(0.0) as u32
}

/// Portée maximale en mètres après talents : `base × (1 + pourcentage) + plat`. La portée
/// minimale n'est pas modifiée par les talents. Un sort sans portée (0) n'en gagne pas.
fn portee_maximale(state: &LuaGameState, fiche: &crate::state::SortDuGrimoire) -> f32 {
    if fiche.portee_max <= 0.0 {
        return fiche.portee_max;
    }
    let ctx = &state.contexte_de_cout;
    let (plat, pct) = if touche_par_les_talents(state, fiche) {
        (
            total_de_talent(&ctx.talents_plat, SPELLMOD_RANGE, fiche.famille),
            total_de_talent(&ctx.talents_pct, SPELLMOD_RANGE, fiche.famille),
        )
    } else {
        (0, 0)
    };
    (fiche.portee_max * (1.0 + pct as f32 / 100.0) + plat as f32).max(0.0)
}

/// Coût réel d'un sort pour le joueur, dans l'unité affichée. Reprend `SpellInfo::CalcPowerCost`
/// d'AzerothCore (`SpellInfo.cpp:2863`), en unités du fil : la rage et la puissance runique y
/// sont ×10 et ne reviennent à l'unité affichée qu'à la fin.
///
/// Reste approximatif sur un point : un sort à plusieurs bits de famille dont les modificateurs
/// se recoupent (voir `encadrement_de_talent`).
fn cout_du_sort(state: &LuaGameState, fiche: &crate::state::SortDuGrimoire) -> u32 {
    let joueur = &state.player;
    let echelle: i64 = if matches!(fiche.ressource, 1 | 6) { 10 } else { 1 };
    // Ressource courante et maximum du joueur, en unités du fil.
    let (courant, maximum) = if fiche.ressource == crate::state::RESSOURCE_VIE {
        (i64::from(joueur.health), i64::from(joueur.max_health))
    } else if joueur.power_type == fiche.ressource {
        (i64::from(joueur.power) * echelle, i64::from(joueur.max_power) * echelle)
    } else {
        (0, 0)
    };
    // « Tout le mana » : le coût fixe ne vaut rien, tout ce qu'il y a part.
    if fiche.tout_le_mana {
        return (courant / echelle).max(0) as u32;
    }
    let mut cout = i64::from(fiche.cout) * echelle;
    if fiche.cout_pourcent != 0 {
        let base = match fiche.ressource {
            crate::state::RESSOURCE_VIE => i64::from(joueur.base_health),
            0 => i64::from(joueur.base_mana),
            1..=4 => maximum,
            // Runes et puissance runique : AC ne les implémente pas ("Not implemented yet!").
            _ => 0,
        };
        cout += base * i64::from(fiche.cout_pourcent) / 100;
    }
    let ctx = &state.contexte_de_cout;
    let ecole = indice_d_ecole(fiche.ecole);
    cout += i64::from(ctx.plat_par_ecole[ecole]);
    if fiche.vitesse_d_arme {
        // AC `SpellInfo.cpp:2918` : si le joueur est dans une forme connue de la table, sa
        // vitesse remplace celle de l'arme, même nulle (chat 1000, ours 2500, voyage 0).
        let vitesse = match state.vitesses_de_forme.get(&ctx.forme) {
            Some(&v) if ctx.forme != 0 => v,
            _ => ctx.vitesse_arme_ms,
        };
        cout += i64::from(vitesse) / 100;
    }
    // Modificateurs de talents : pourcentage d'abord (additif), puis plat.
    let (plat, pct) = if touche_par_les_talents(state, fiche) {
        (
            total_de_talent(&ctx.talents_plat, crate::state::SPELLMOD_COUT, fiche.famille),
            total_de_talent(&ctx.talents_pct, crate::state::SPELLMOD_COUT, fiche.famille),
        )
    } else {
        (0, 0)
    };
    // En flottants 32 bits, comme le serveur : `0,8` n'y est pas exactement `0,8`, et la
    // troncature qui suit tombe une unité plus bas qu'en 64 bits.
    if cout != 0 {
        cout = (cout as f32 * (1.0f32 + pct as f32 / 100.0f32)) as i64;
    }
    cout += i64::from(plat);
    // Multiplicateur d'aura par école, puis plancher à 0.
    cout = (cout as f32 * (1.0f32 + ctx.pct_par_ecole[ecole])) as i64;
    (cout.max(0) / echelle) as u32
}

/// Un sort connu, tel que le grimoire le montre : les tables `spells_by_*` ne
/// sont remplies que par des tests, la source reelle est `grimoire_sorts`
/// (TSK-791). Cout, portee et temps d'incantation viennent de `Spell.dbc` (`grimoire.rs`).
fn sort_du_grimoire(state: &LuaGameState, id: u32) -> Option<SpellData> {
    let fiche = state.grimoire_sorts.get(&id)?;
    Some(SpellData {
        id,
        name: fiche.nom.clone(),
        rank: fiche.rang.clone(),
        icon: fiche.icone.clone(),
        cost: cout_du_sort(state, fiche),
        power_type: fiche.ressource,
        cast_time_ms: temps_d_incantation(state, fiche),
        min_range: fiche.portee_min,
        max_range: portee_maximale(state, fiche),
        is_usable: !fiche.passif,
        ..SpellData::default()
    })
}

fn resolve_spell<'a>(state: &'a LuaGameState, id_or_name: &LuaValue) -> Option<Cow<'a, SpellData>> {
    let par_id = |id: u32| {
        state
            .spells_by_id
            .get(&id)
            .map(Cow::Borrowed)
            .or_else(|| sort_du_grimoire(state, id).map(Cow::Owned))
    };
    match id_or_name {
        LuaValue::Integer(id) => par_id(*id as u32),
        LuaValue::Number(num) => par_id(*num as u32),
        LuaValue::String(s) => {
            let nom = s.to_str().ok()?;
            let nom: &str = &nom;
            if let Some(id) = state.spells_by_name.get(nom) {
                par_id(*id)
            } else if let Ok(id) = nom.parse::<u32>() {
                par_id(id)
            } else {
                id_du_sort_par_nom(state, nom, false).and_then(par_id)
            }
        }
        _ => None,
    }
}

/// Le sort est-il connu et lancable ? Les tables historiques d'abord, puis le grimoire.
fn id_lancable(state: &LuaGameState, id: u32) -> bool {
    state.spells_by_id.contains_key(&id) || state.grimoire_sorts.get(&id).is_some_and(|f| !f.passif)
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // GetSpellInfo(spellIdOrName) -> name, rank, icon, cost, isFunnel, powerType, castTime, minRange, maxRange
    let st = state.clone();
    globals.set(
        "GetSpellInfo",
        lua.create_function(move |_, val: LuaValue| {
            let s = st.read();
            if let Some(spell) = resolve_spell(&s, &val) {
                Ok((
                    Some(spell.name.clone()),
                    Some(spell.rank.clone()),
                    Some(spell.icon.clone()),
                    Some(spell.cost),
                    Some(false),
                    Some(spell.power_type),
                    Some(spell.cast_time_ms),
                    Some(spell.min_range),
                    Some(spell.max_range),
                ))
            } else {
                Ok((None, None, None, None, None, None, None, None, None))
            }
        })?,
    )?;

    // GetSpellCooldown(spellIdOrName) -> startTime, duration, enabled
    let st = state.clone();
    globals.set(
        "GetSpellCooldown",
        lua.create_function(move |_, val: LuaValue| {
            let s = st.read();
            let id = match &val {
                LuaValue::Integer(i) => Some(*i as u32),
                LuaValue::Number(n) => Some(*n as u32),
                _ => resolve_spell(&s, &val).map(|sp| sp.id),
            };
            // TSK-781 : les recharges annoncees par le serveur priment sur le reste.
            if let Some((debut, duree)) = id.and_then(|i| s.recharges.get(&i).copied()) {
                return Ok((debut as f32, duree as f32, 1));
            }
            // Recharge globale : le client d'origine la calcule localement (TSK-802 : seuls les
            // sorts a `StartRecoveryTime` la montrent, des que la table est connue).
            if let (Some((debut, duree)), Some(i)) = (s.recharge_globale, id) {
                if i != 6603 && s.sorts_a_recharge_globale.as_ref().is_none_or(|t| t.contains(&i)) {
                    return Ok((debut as f32, duree as f32, 1));
                }
            }
            if let Some(spell) = resolve_spell(&s, &val) {
                Ok((
                    spell.cooldown_start_time,
                    spell.cooldown_duration,
                    1,
                ))
            } else {
                Ok((0.0, 0.0, 1))
            }
        })?,
    )?;

    // CastSpellByName(name, [target])
    let st = state.clone();
    globals.set(
        "CastSpellByName",
        lua.create_function(move |_, (name, target): (String, Option<String>)| {
            let mut s = st.write();
            let id = s.spells_by_name.get(&name).copied().or_else(|| id_du_sort_par_nom(&s, &name, true));
            if let Some(spell_id) = id {
                s.pending_casts.push((spell_id, target));
                Ok(true)
            } else {
                Ok(false)
            }
        })?,
    )?;

    // CastSpellByID(id, [target])
    let st = state.clone();
    globals.set(
        "CastSpellByID",
        lua.create_function(move |_, (id, target): (u32, Option<String>)| {
            let mut s = st.write();
            if id_lancable(&s, id) {
                s.pending_casts.push((id, target));
                Ok(true)
            } else {
                Ok(false)
            }
        })?,
    )?;

    // IsCurrentSpell(spellIdOrName) -> boolean
    let st = state.clone();
    globals.set(
        "IsCurrentSpell",
        lua.create_function(move |_, val: LuaValue| {
            let s = st.read();
            Ok(resolve_spell(&s, &val).map(|sp| sp.is_current).unwrap_or(false))
        })?,
    )?;

    // IsUsableSpell(spellIdOrName) -> isUsable, notEnoughMana
    let st = state.clone();
    globals.set(
        "IsUsableSpell",
        lua.create_function(move |_, val: LuaValue| {
            let s = st.read();
            if let Some(sp) = resolve_spell(&s, &val) {
                let not_enough_mana = sp.cost > s.player.power;
                // TSK-813 C08 : un sort que la forme actuelle interdit (ou qui exige une autre forme)
                // est grise, comme `SpellInfo::CheckShapeshift` le refuserait.
                let forme_ok = s.refus_de_forme(sp.id).is_none();
                Ok((sp.is_usable && !not_enough_mana && forme_ok, not_enough_mana))
            } else {
                Ok((false, false))
            }
        })?,
    )?;

    // SpellCanTargetItem() -> boolean
    //
    // TSK-590 : première question que pose le vrai `ContainerFrameItemButton_OnClick`
    // du FrameXML, avant toute prise d'objet. Son absence interrompait le
    // gestionnaire dès le clic : le curseur n'était jamais chargé, et aucun
    // déplacement d'objet ne pouvait plus aboutir, ni dans un sac ni entre sacs.
    //
    // Le client ne modélise pas de sort en attente d'une cible-objet
    // (enchantement, crochetage) : la réponse est constamment fausse — ce qui est
    // aussi celle du client d'origine hors de ce cas.
    // TSK-807 : vrai pendant « Nourrir le familier », qui attend un objet (`state.nourrissage_attendu`).
    let st = state.clone();
    globals.set(
        "SpellCanTargetItem",
        lua.create_function(move |_, ()| Ok(st.read().nourrissage_attendu))?,
    )?;
    let st = state.clone();
    globals.set(
        "SpellIsTargeting",
        lua.create_function(move |_, ()| Ok(st.read().nourrissage_attendu))?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::SortDuGrimoire;
    use crate::LuaEngine;

    /// Le grimoire de Toile (TSK-791) : deux rangs d'un meme sort, un passif.
    fn moteur_avec_grimoire() -> LuaEngine {
        let engine = LuaEngine::new().expect("LuaEngine");
        {
            let mut s = engine.state.write();
            for (id, nom, rang, passif) in [
                (3561, "Teleport: Stormwind", "", false),
                (133, "Fireball", "Rank 1", false),
                (143, "Fireball", "Rank 2", false),
                (12294, "Mortal Strike", "Passive", true),
            ] {
                s.grimoire_sorts.insert(id, SortDuGrimoire { nom: nom.into(), rang: rang.into(), icone: format!("i{id}"), passif, ..Default::default() });
            }
        }
        engine
    }

    /// TSK-813 C08 : `SpellInfo::CheckShapeshift` cote client, et le grisage qui en decoule.
    #[test]
    fn tsk813_les_sorts_interdits_en_forme_sont_grises() {
        use crate::state::{ExigenceDeForme, RefusDeForme};
        let ours = (1 << 4) | (1 << 7);
        let mutiler = ExigenceDeForme { formes: ours, ..Default::default() };
        let toucher = ExigenceDeForme { hors_forme: true, ..Default::default() };
        let griffe = ExigenceDeForme { formes: 1, ..Default::default() };
        let pas_en_felin = ExigenceDeForme { formes_interdites: 1, ..Default::default() };
        assert_eq!(mutiler.verifier(0, false), Some(RefusDeForme::FormeRequise), "Mutiler hors forme");
        assert_eq!(mutiler.verifier(5, false), None, "Mutiler en ours");
        assert_eq!(mutiler.verifier(8, false), None, "Mutiler en ours redoutable");
        assert_eq!(mutiler.verifier(1, false), Some(RefusDeForme::FormeRequise), "Mutiler en felin");
        assert_eq!(griffe.verifier(1, false), None);
        assert_eq!(toucher.verifier(0, false), None);
        assert_eq!(toucher.verifier(1, false), None, "le client quitte la forme avant (autoUnshift)");
        assert_eq!(pas_en_felin.verifier(1, false), Some(RefusDeForme::InterditEnForme));
        assert_eq!(pas_en_felin.verifier(0, false), None);
        // Posture du guerrier : les sorts y sont traites comme hors forme.
        let charge = ExigenceDeForme { formes: 1 << 16, ..Default::default() };
        assert_eq!(charge.verifier(17, true), None);
        assert_eq!(charge.verifier(18, true), Some(RefusDeForme::FormeRequise));
        let facultatif = ExigenceDeForme { formes: 1 << 16, forme_facultative: true, ..Default::default() };
        assert_eq!(facultatif.verifier(0, false), None, "SPELL_ATTR2_NOT_NEED_SHAPESHIFT");

        let engine = moteur_avec_grimoire();
        engine.state.write().exigences_de_forme.insert(133, pas_en_felin);
        let utilisable = |e: &LuaEngine| e.lua.load("return (IsUsableSpell(133))").eval::<bool>().unwrap();
        assert!(utilisable(&engine), "hors forme : Fireball utilisable");
        engine.state.write().contexte_de_cout.forme = 1;
        assert!(!utilisable(&engine), "en felin : grise");
    }

    #[test]
    fn get_spell_info_connait_un_sort_du_grimoire() {
        let engine = moteur_avec_grimoire();
        let (nom, icone): (String, String) = engine.eval("local n, _, i = GetSpellInfo(3561) return n, i").unwrap();
        assert_eq!(nom, "Teleport: Stormwind");
        assert_eq!(icone, "i3561");
    }

    #[test]
    fn get_spell_info_rend_cout_ressource_incantation_et_portee_de_la_fiche() {
        let engine = moteur_avec_grimoire();
        engine.state.write().grimoire_sorts.insert(
            133,
            SortDuGrimoire {
                nom: "Fireball".into(),
                rang: "Rank 1".into(),
                icone: "i133".into(),
                cout: 30,
                ressource: 0,
                incantation_ms: 3500,
                portee_min: 0.0,
                portee_max: 35.0,
                ..Default::default()
            },
        );
        let (cout, ressource, incantation, min, max): (u32, u8, u32, f32, f32) = engine
            .eval("local _, _, _, c, _, r, t, mn, mx = GetSpellInfo(133) return c, r, t, mn, mx")
            .unwrap();
        assert_eq!((cout, ressource, incantation, min, max), (30, 0, 3500, 0.0, 35.0));
    }

    #[test]
    fn tsk791_un_sort_en_pourcentage_de_mana_coute_sa_part_de_la_mana_de_base() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            // Boule de feu : 8 % de la mana de base. Base 1000 -> 80.
            s.grimoire_sorts.insert(
                133,
                SortDuGrimoire { nom: "Fireball".into(), rang: "Rank 1".into(), cout_pourcent: 8, ..Default::default() },
            );
            // Sort mixte : 20 fixes + 2 % -> 20 + 20.
            s.grimoire_sorts.insert(
                134,
                SortDuGrimoire { nom: "Mixte".into(), cout: 20, cout_pourcent: 2, ..Default::default() },
            );
            s.player.base_mana = 1000;
        }
        let cout = |id: u32| -> u32 {
            engine.eval(&format!("local _, _, _, c = GetSpellInfo({id}) return c")).unwrap()
        };
        assert_eq!(cout(133), 80);
        assert_eq!(cout(134), 40);
        // Sans mana de base annoncée, la part en pourcentage reste nulle (rien n'est deviné).
        engine.state.write().player.base_mana = 0;
        assert_eq!(cout(133), 0);
        assert_eq!(cout(134), 20);
    }

    #[test]
    fn tsk791_le_pourcentage_d_une_autre_ressource_suit_son_maximum() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            // Ressource 3 (énergie) à 10 % du maximum.
            s.grimoire_sorts.insert(
                200,
                SortDuGrimoire { nom: "Sprint".into(), ressource: 3, cout_pourcent: 10, ..Default::default() },
            );
            s.player.power_type = 3;
            s.player.max_power = 100;
        }
        let c: u32 = engine.eval("local _, _, _, c = GetSpellInfo(200) return c").unwrap();
        assert_eq!(c, 10);
        // Ressource différente de celle du joueur : pas de base fiable, 0.
        engine.state.write().player.power_type = 1;
        let c: u32 = engine.eval("local _, _, _, c = GetSpellInfo(200) return c").unwrap();
        assert_eq!(c, 0);
    }

    /// Cadre de test de la formule : un sort inséré dans le grimoire, le coût lu par
    /// `GetSpellInfo` (le quatrième retour).
    fn cout_de(engine: &LuaEngine, id: u32, fiche: SortDuGrimoire) -> u32 {
        engine.state.write().grimoire_sorts.insert(id, fiche);
        engine.eval(&format!("local _, _, _, c = GetSpellInfo({id}) return c")).unwrap()
    }

    #[test]
    fn tsk811_cout_en_vie_se_calcule_sur_la_vie_de_base() {
        use crate::state::RESSOURCE_VIE;
        let engine = moteur_avec_grimoire();
        engine.state.write().player.base_health = 5000;
        // Ira sangrienta : 16 % de la vie de base, aucun coût fixe -> 800.
        let ira = SortDuGrimoire { ressource: RESSOURCE_VIE, cout_pourcent: 16, ..Default::default() };
        assert_eq!(cout_de(&engine, 2687, ira), 800);
        // Cauce de salud : coût fixe de 11 vie, sans pourcentage.
        let cauce = SortDuGrimoire { ressource: RESSOURCE_VIE, cout: 11, ..Default::default() };
        assert_eq!(cout_de(&engine, 755, cauce), 11);
        // Vie de base inconnue : la part en pourcentage reste nulle.
        engine.state.write().player.base_health = 0;
        let ira = SortDuGrimoire { ressource: RESSOURCE_VIE, cout_pourcent: 16, ..Default::default() };
        assert_eq!(cout_de(&engine, 2687, ira), 0);
    }

    #[test]
    fn tsk811_modificateurs_par_ecole_plat_puis_pourcentage() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            s.player.power_type = 0;
            s.contexte_de_cout.plat_par_ecole[2] = 10; // feu (masque 4 -> indice 2)
            s.contexte_de_cout.pct_par_ecole[2] = -0.20;
        }
        // 100 + 10 plat = 110, puis x(1 - 0,20) = 88.
        let boule = SortDuGrimoire { cout: 100, ecole: 4, ..Default::default() };
        assert_eq!(cout_de(&engine, 133, boule), 88);
        // Une autre école n'est pas touchée.
        let givre = SortDuGrimoire { cout: 100, ecole: 16, ..Default::default() };
        assert_eq!(cout_de(&engine, 116, givre), 100);
        // Un multiplicateur qui ferait passer sous 0 plafonne à 0, jamais négatif.
        engine.state.write().contexte_de_cout.pct_par_ecole[2] = -5.0;
        let boule = SortDuGrimoire { cout: 100, ecole: 4, ..Default::default() };
        assert_eq!(cout_de(&engine, 133, boule), 0);
    }

    #[test]
    fn tsk811_talents_pourcentage_avant_plat_sur_le_bit_de_famille() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            // Talent : -10 % sur le bit 0 de la famille, -5 plat sur le bit 0 aussi.
            s.contexte_de_cout.enregistrer_talent(false, crate::state::SPELLMOD_COUT, 0, -10);
            s.contexte_de_cout.enregistrer_talent(true, crate::state::SPELLMOD_COUT, 0, -5);
        }
        // Famille mage bit 0 (Boule de feu) : 200 x 0,9 = 180, - 5 = 175.
        let boule = SortDuGrimoire { cout: 200, famille: [1, 0, 8], ..Default::default() };
        assert_eq!(cout_de(&engine, 133, boule), 175);
        // Un sort d'une autre famille n'est pas touché.
        let autre = SortDuGrimoire { cout: 200, famille: [2, 0, 0], ..Default::default() };
        assert_eq!(cout_de(&engine, 134, autre), 200);
        // Le serveur envoie 0 pour retirer le talent.
        {
            let mut s = engine.state.write();
            s.contexte_de_cout.enregistrer_talent(false, crate::state::SPELLMOD_COUT, 0, 0);
            s.contexte_de_cout.enregistrer_talent(true, crate::state::SPELLMOD_COUT, 0, 0);
        }
        let boule = SortDuGrimoire { cout: 200, famille: [1, 0, 8], ..Default::default() };
        assert_eq!(cout_de(&engine, 133, boule), 200);
        // Un talent qui dépasserait le coût plafonne à 0.
        engine.state.write().contexte_de_cout.enregistrer_talent(true, crate::state::SPELLMOD_COUT, 0, -500);
        let boule = SortDuGrimoire { cout: 200, famille: [1, 0, 8], ..Default::default() };
        assert_eq!(cout_de(&engine, 133, boule), 0);
    }

    #[test]
    fn tsk811_talent_d_incantation_retire_du_temps_et_garde_l_instantane() {
        let engine = moteur_avec_grimoire();
        let incantation = |id: u32, fiche: SortDuGrimoire| -> u32 {
            engine.state.write().grimoire_sorts.insert(id, fiche);
            engine.eval(&format!("local _, _, _, _, _, _, t = GetSpellInfo({id}) return t")).unwrap()
        };
        {
            let mut s = engine.state.write();
            // Plat -500 ms et -10 % sur le bit 0 (Boule de feu améliorée).
            s.contexte_de_cout.enregistrer_talent(true, 10, 0, -500);
            s.contexte_de_cout.enregistrer_talent(false, 10, 0, -10);
        }
        // (3500 - 500) x 0,9 = 2700.
        let boule = SortDuGrimoire { incantation_ms: 3500, famille: [1, 0, 8], ..Default::default() };
        assert_eq!(incantation(133, boule), 2700);
        // Un sort instantané le reste, jamais d'incantation négative ni inventée.
        let instantane = SortDuGrimoire { incantation_ms: 0, famille: [1, 0, 8], ..Default::default() };
        assert_eq!(incantation(134, instantane), 0);
        // Un talent plus fort que le temps plafonne à 0.
        let court = SortDuGrimoire { incantation_ms: 400, famille: [1, 0, 8], ..Default::default() };
        assert_eq!(incantation(135, court), 0);
        // Les talents de coût ne touchent pas l'incantation.
        engine.state.write().contexte_de_cout.talents_plat.clear();
        engine.state.write().contexte_de_cout.talents_pct.clear();
        engine.state.write().contexte_de_cout.enregistrer_talent(false, 14, 0, -50);
        let boule = SortDuGrimoire { incantation_ms: 3500, famille: [1, 0, 8], ..Default::default() };
        assert_eq!(incantation(133, boule), 3500);
    }

    #[test]
    fn tsk811_talent_de_portee_allonge_le_maximum_seulement() {
        let engine = moteur_avec_grimoire();
        engine.state.write().contexte_de_cout.enregistrer_talent(false, 5, 0, 10);
        engine.state.write().contexte_de_cout.enregistrer_talent(true, 5, 0, 2);
        let fiche = SortDuGrimoire { portee_min: 5.0, portee_max: 30.0, famille: [1, 0, 0], ..Default::default() };
        engine.state.write().grimoire_sorts.insert(133, fiche);
        let (min, max): (f32, f32) = engine.eval("local _, _, _, _, _, _, _, mn, mx = GetSpellInfo(133) return mn, mx").unwrap();
        assert_eq!(min, 5.0, "la portée minimale n'est pas modifiée");
        assert_eq!(max, 35.0, "30 x 1,1 + 2");
        // Sans portée, rien à allonger.
        let melee = SortDuGrimoire { portee_max: 0.0, famille: [1, 0, 0], ..Default::default() };
        engine.state.write().grimoire_sorts.insert(134, melee);
        let max: f32 = engine.eval("local _, _, _, _, _, _, _, _, mx = GetSpellInfo(134) return mx").unwrap();
        assert_eq!(max, 0.0);
    }

    #[test]
    fn tsk812_la_vitesse_de_la_forme_remplace_celle_de_l_arme_meme_nulle() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            s.player.power_type = 3;
            s.contexte_de_cout.vitesse_arme_ms = 1800;
            s.vitesses_de_forme = [(1u8, 1000u32), (3, 0), (5, 2500)].into_iter().collect();
        }
        let puyazo = SortDuGrimoire { cout: 20, ressource: 3, vitesse_d_arme: true, ..Default::default() };
        engine.state.write().grimoire_sorts.insert(5938, puyazo);
        let cout = |forme: u8| -> u32 {
            engine.state.write().contexte_de_cout.forme = forme;
            engine.eval("local _, _, _, c = GetSpellInfo(5938) return c").unwrap()
        };
        assert_eq!(cout(0), 38, "sans forme : l'arme, 1800 / 100");
        assert_eq!(cout(1), 30, "chat : 1000 / 100");
        assert_eq!(cout(5), 45, "ours : 2500 / 100");
        assert_eq!(cout(3), 20, "forme de voyage : vitesse nulle, pas celle de l'arme");
        assert_eq!(cout(99), 38, "forme absente de la table : l'arme");
    }

    #[test]
    fn tsk812_un_talent_d_une_autre_famille_ne_touche_pas_le_sort() {
        let engine = moteur_avec_grimoire();
        engine.state.write().player.class_id = 8; // mage -> famille 3
        engine.state.write().contexte_de_cout.enregistrer_talent(false, crate::state::SPELLMOD_COUT, 0, -50);
        let mage = SortDuGrimoire { cout: 100, famille: [1, 0, 0], famille_nom: 3, ..Default::default() };
        let voleur = SortDuGrimoire { cout: 100, famille: [1, 0, 0], famille_nom: 8, ..Default::default() };
        assert_eq!(cout_de(&engine, 133, mage), 50);
        assert_eq!(cout_de(&engine, 5938, voleur), 100, "même bit, autre famille : pas touché");
        // Classe inconnue : le filtre est désactivé plutôt que de tout couper.
        engine.state.write().player.class_id = 0;
        let voleur = SortDuGrimoire { cout: 100, famille: [1, 0, 0], famille_nom: 8, ..Default::default() };
        assert_eq!(cout_de(&engine, 5938, voleur), 50);
    }

    #[test]
    fn tsk812_bits_multiples_plancher_et_plafond() {
        use std::collections::HashMap;
        let mut table: HashMap<(u8, u8), i32> = HashMap::new();
        // Un seul modificateur de -10 couvrant les bits 3 et 4 : le paquet donne -10 sur chacun.
        table.insert((14, 3), -10);
        table.insert((14, 4), -10);
        assert_eq!(super::encadrement_de_talent(&table, 14, [0b11000, 0, 0]), (-10, -20));
        // Cas courant : un seul bit au sort, exact.
        assert_eq!(super::encadrement_de_talent(&table, 14, [0b01000, 0, 0]), (-10, -10));
        // Deux modificateurs disjoints (-10 sur 3, -5 sur 4) : somme vraie -15, entre les deux.
        table.insert((14, 4), -5);
        assert_eq!(super::encadrement_de_talent(&table, 14, [0b11000, 0, 0]), (-10, -15));
        // Aucun bit renseigné.
        assert_eq!(super::encadrement_de_talent(&table, 14, [0b100000, 0, 0]), (0, 0));
    }

    #[test]
    fn tsk811_le_bit_haut_de_la_famille_est_trouve() {
        let engine = moteur_avec_grimoire();
        // Bit 67 = troisième mot, bit 3 : le cas que WoWee écarterait.
        engine.state.write().contexte_de_cout.enregistrer_talent(false, crate::state::SPELLMOD_COUT, 67, -50);
        let sort = SortDuGrimoire { cout: 100, famille: [0, 0, 8], ..Default::default() };
        assert_eq!(cout_de(&engine, 300, sort), 50);
    }

    #[test]
    fn tsk811_tout_le_mana_prend_la_ressource_courante() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            s.player.power_type = 0;
            s.player.power = 2345;
            s.player.max_power = 4000;
        }
        // Imposition des mains : le coût fixe (ici 77) est ignoré.
        let imposition = SortDuGrimoire { cout: 77, tout_le_mana: true, ..Default::default() };
        assert_eq!(cout_de(&engine, 17233, imposition), 2345);
    }

    #[test]
    fn tsk811_vitesse_d_arme_ajoute_un_centieme_de_la_vitesse() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            s.player.power_type = 3;
            s.contexte_de_cout.vitesse_arme_ms = 1800;
        }
        // Puyazo : 20 d'énergie + 1800/100 = 38.
        let puyazo = SortDuGrimoire { cout: 20, ressource: 3, vitesse_d_arme: true, ..Default::default() };
        assert_eq!(cout_de(&engine, 5938, puyazo), 38);
        // Sans l'attribut, la vitesse ne compte pas.
        let autre = SortDuGrimoire { cout: 20, ressource: 3, ..Default::default() };
        assert_eq!(cout_de(&engine, 5939, autre), 20);
    }

    #[test]
    fn tsk811_la_rage_se_calcule_au_fil_puis_revient_a_l_unite_affichee() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            s.player.power_type = 1;
            s.player.power = 40;
            s.player.max_power = 100; // 100 affiches = 1000 sur le fil
        }
        // Frappe héroïque : 15 de rage affichés.
        let frappe = SortDuGrimoire { cout: 15, ressource: 1, ..Default::default() };
        assert_eq!(cout_de(&engine, 78, frappe), 15);
        // 10 % du maximum de rage du fil (1000) = 100 -> 10 affichés ; sans la bonne échelle,
        // on obtiendrait 1 (10 % de 100) ou 100.
        let pourcent = SortDuGrimoire { ressource: 1, cout_pourcent: 10, ..Default::default() };
        assert_eq!(cout_de(&engine, 79, pourcent), 10);
        // Tout le mana sur la rage : 40 affichés.
        let tout = SortDuGrimoire { ressource: 1, tout_le_mana: true, ..Default::default() };
        assert_eq!(cout_de(&engine, 80, tout), 40);
    }

    #[test]
    fn tsk811_runes_et_puissance_runique_en_pourcentage_valent_zero_comme_ac() {
        let engine = moteur_avec_grimoire();
        {
            let mut s = engine.state.write();
            s.player.power_type = 6;
            s.player.max_power = 100;
        }
        let rune = SortDuGrimoire { cout: 40, ressource: 6, cout_pourcent: 50, ..Default::default() };
        assert_eq!(cout_de(&engine, 47541, rune), 40);
    }

    #[test]
    fn get_spell_info_par_nom_rend_le_meilleur_rang_sans_tenir_compte_de_la_casse() {
        let engine = moteur_avec_grimoire();
        let rang: String = engine.eval("local _, r = GetSpellInfo('fireball') return r").unwrap();
        assert_eq!(rang, "Rank 2");
    }

    #[test]
    fn cast_spell_by_name_et_by_id_lancent_un_sort_connu() {
        let engine = moteur_avec_grimoire();
        assert!(engine.eval::<bool>("CastSpellByName('Teleport: Stormwind')").unwrap());
        assert!(engine.eval::<bool>("CastSpellByID(143, 'target')").unwrap());
        assert_eq!(
            engine.state.read().pending_casts,
            vec![(3561, None), (143, Some("target".into()))]
        );
    }

    #[test]
    fn cast_spell_by_name_lance_le_meilleur_rang() {
        let engine = moteur_avec_grimoire();
        assert!(engine.eval::<bool>("CastSpellByName('Fireball')").unwrap());
        assert_eq!(engine.state.read().pending_casts, vec![(143, None)]);
    }

    #[test]
    fn un_sort_inconnu_ou_passif_ne_se_lance_pas() {
        let engine = moteur_avec_grimoire();
        assert!(!engine.eval::<bool>("CastSpellByName('Frostbolt')").unwrap());
        assert!(!engine.eval::<bool>("CastSpellByID(999999)").unwrap());
        assert!(!engine.eval::<bool>("CastSpellByName('Mortal Strike')").unwrap());
        assert!(!engine.eval::<bool>("CastSpellByID(12294)").unwrap());
        assert!(engine.state.read().pending_casts.is_empty());
        assert!(engine.eval::<bool>("GetSpellInfo(999999) == nil").unwrap());
    }

    /// TSK-802 : la recharge globale publiee (duree reduite par la hate) n'apparait que sur les
    /// sorts qui la subissent ; avant que la table soit connue, sur tous sauf Attaque (6603).
    #[test]
    fn tsk802_la_recharge_globale_ne_touche_que_ses_sorts() {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().recharge_globale = Some((10.0, 1.25));
        let cd = |id: u32| engine.lua.load(format!("return GetSpellCooldown({id})")).eval::<(f64, f64, u32)>().unwrap();
        assert_eq!((cd(75).0, cd(75).1), (10.0, 1.25), "table inconnue : ancien comportement");
        assert_eq!(cd(6603).1, 0.0);
        engine.state.write().sorts_a_recharge_globale = Some(std::sync::Arc::new([133u32].into_iter().collect()));
        assert_eq!((cd(133).0, cd(133).1), (10.0, 1.25), "Boule de feu : 1,25 s de recharge globale");
        assert_eq!(cd(75).1, 0.0, "Tir automatique : pas de recharge globale");
    }
}
