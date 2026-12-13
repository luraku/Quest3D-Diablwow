//! Auras du FrameXML (TSK-541) : `BuffFrame.xml` pour le joueur,
//! `TargetFrame` pour la cible.
//!
//! L'hote traduit les auras du serveur en `AuraLua` (nom, rang, icone et
//! dissipation lus dans les tables du client), tire `UNIT_AURA` a chaque
//! changement, et pilote le decompte des durees : aucun `OnUpdate` du
//! FrameXML ne tourne ici, `AuraButton_OnUpdate` est donc appele d'ici.

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::AuraLua;
use quest3d_net::world::{AuraInfo, WorldCommand};

use crate::gui_host::{UiFamily, UiFamilyRegistry};

/// Intervalle du decompte des durees affichees.
const PAS_DU_DECOMPTE: f32 = 0.5;

/// Le decompte : `BuffFrame_OnUpdate` (clignotement), les enchantements
/// temporaires (c'est leur `OnUpdate` qui masque les cases vides), puis
/// chaque bouton d'aura affiche qui a une duree.
const DECOMPTE: &str = r#"
local dt = ...
if BuffFrame and BuffFrame_OnUpdate then BuffFrame_OnUpdate(BuffFrame, dt) end
if TemporaryEnchantFrame and TemporaryEnchantFrame_OnUpdate then
    TemporaryEnchantFrame_OnUpdate(TemporaryEnchantFrame, dt)
end
local n = 0
for _, base in ipairs({ "BuffButton", "DebuffButton" }) do
    for i = 1, 40 do
        local b = _G[base .. i]
        if b and b:IsShown() and b.timeLeft then
            AuraButton_OnUpdate(b, dt)
            n = n + 1
        end
    end
end
return n
"#;

fn traduire(
    a: &AuraInfo,
    maintenant: f64,
    joueur: u64,
    icones: Option<&crate::icon_cache::IconCache>,
    tables: Option<&crate::grimoire::TablesDuGrimoire>,
) -> AuraLua {
    let icone = icones
        .and_then(|i| i.get_spell_icon_name(a.spell_id))
        .map(|n| format!("Interface\\Icons\\{n}"))
        .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
    AuraLua {
        spell_id: a.spell_id,
        nom: icones.and_then(|i| i.get_spell_name(a.spell_id)).unwrap_or_default().to_string(),
        rang: tables.and_then(|t| t.rang(a.spell_id)).unwrap_or_default().to_string(),
        icone,
        empilement: a.stacks as u32,
        dissipation: tables.and_then(|t| t.dissipation(a.spell_id)).map(Into::into),
        duree: a.duration_ms as f64 / 1000.0,
        expiration: if a.duration_ms > 0 { maintenant + a.remaining_ms as f64 / 1000.0 } else { 0.0 },
        lanceur: (a.caster_guid != 0 && a.caster_guid == joueur).then(|| "player".into()),
        nefaste: a.is_debuff,
    }
}

/// Deux listes decrivent les memes auras si seul le temps a passe : meme
/// sort, pile, genre, lanceur, et une expiration qui n'a pas saute (une
/// aura rafraichie repart de sa duree pleine).
fn memes_auras(a: &[AuraLua], b: &[AuraLua]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.spell_id == y.spell_id
                && x.empilement == y.empilement
                && x.nefaste == y.nefaste
                && x.lanceur == y.lanceur
                && (x.expiration - y.expiration).abs() < 1.5
        })
}

#[derive(Default)]
pub struct EtatAurasLua {
    joueur: Vec<AuraLua>,
    cible: (Option<u64>, Vec<AuraLua>),
    /// Auras deja annoncees pour chaque membre du groupe (GUID -> liste).
    groupe: std::collections::HashMap<u64, Vec<AuraLua>>,
    depuis_decompte: f32,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_auras_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    time: Res<Time>,
    joueur: Res<crate::auras::PlayerAuras>,
    unites: Res<crate::auras::AurasDesUnites>,
    cible: Res<crate::combat_target::CurrentTarget>,
    guid_joueur: Res<crate::net_movement::LocalPlayerGuid>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    tables: Option<Res<crate::grimoire::TablesDuGrimoire>>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatAurasLua>,
) {
    let Some(registry) = registry else { return };
    if !registry.is_lua(UiFamily::Buffs) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let maintenant = time.elapsed_secs() as f64;
    let (icones, tables) = (icones.as_deref(), tables.as_deref());
    let traduire_tout = |auras: &[AuraInfo]| -> Vec<AuraLua> {
        // TSK-1344 : comme `UnitAura` du client, sans les auras passives ni masquees (bonus de guilde, passifs de race).
        let mut v: Vec<&AuraInfo> = auras.iter().filter(|a| !icones.is_some_and(|i| i.aura_masquee(a.spell_id))).collect();
        v.sort_by_key(|a| a.slot);
        v.into_iter().map(|a| traduire(a, maintenant, guid_joueur.0, icones, tables)).collect()
    };
    let mut familles: Vec<UiFamily> = Vec::new();

    let neuves = traduire_tout(&joueur.auras);
    if !memes_auras(&neuves, &etat.joueur) {
        etat.joueur = neuves.clone();
        engine.state.write().player.auras = neuves;
        if let Err(e) = engine.fire_event("UNIT_AURA", &["player"]) {
            warn!("[auras] UNIT_AURA player en echec : {e}");
        }
        familles.push(UiFamily::Buffs);
    }

    let neuves = cible.0.and_then(|g| unites.0.get(&g)).map(|a| traduire_tout(a)).unwrap_or_default();
    if etat.cible.0 != cible.0 {
        info!(
            "[auras] cible {:?} : {} aura(s) connue(s), {} unite(s) suivie(s)",
            cible.0.map(|g| format!("{g:#x}")),
            neuves.len(),
            unites.0.len()
        );
    }
    if etat.cible.0 != cible.0 || !memes_auras(&neuves, &etat.cible.1) {
        etat.cible = (cible.0, neuves.clone());
        let a_une_cible = {
            let mut st = engine.state.write();
            match st.target.as_mut() {
                Some(t) => {
                    t.auras = neuves;
                    true
                }
                None => false,
            }
        };
        if a_une_cible {
            if let Err(e) = engine.fire_event("UNIT_AURA", &["target"]) {
                warn!("[auras] UNIT_AURA target en echec : {e}");
            }
            if registry.is_lua(UiFamily::TargetFrame) {
                familles.push(UiFamily::TargetFrame);
            }
        }
    }

    // Auras des membres du groupe, lues du paquet de statistiques.
    let mut groupe_a_tirer: Vec<String> = Vec::new();
    {
        let mut st = engine.state.write();
        let presents: Vec<u64> = st.groupe.iter().map(|u| u.guid).collect();
        etat.groupe.retain(|g, _| presents.contains(g));
        for (i, membre) in st.groupe.iter_mut().enumerate() {
            let neuves = unites.0.get(&membre.guid).map(|a| traduire_tout(a)).unwrap_or_default();
            let anciennes = etat.groupe.get(&membre.guid).map(Vec::as_slice).unwrap_or(&[]);
            if !memes_auras(&neuves, anciennes) {
                etat.groupe.insert(membre.guid, neuves.clone());
                membre.auras = neuves;
                groupe_a_tirer.push(format!("party{}", i + 1));
            }
        }
    }
    for jeton in &groupe_a_tirer {
        if let Err(e) = engine.fire_event("UNIT_AURA", &[jeton.as_str()]) {
            warn!("[auras] UNIT_AURA {jeton} en echec : {e}");
        }
    }

    // Decompte des durees.
    etat.depuis_decompte += time.delta_secs();
    if etat.depuis_decompte >= PAS_DU_DECOMPTE {
        let dt = std::mem::take(&mut etat.depuis_decompte);
        match engine.lua.load(DECOMPTE).call::<i64>(dt) {
            Ok(n) if n > 0 && !familles.contains(&UiFamily::Buffs) => familles.push(UiFamily::Buffs),
            Ok(_) => {}
            Err(e) => warn!("[auras] decompte en echec : {e}"),
        }
    }

    // Clic droit sur une aura : le serveur la retire, puis renvoie la case vide.
    let (a_annuler, du_familier, familier) = {
        let mut st = engine.state.write();
        let familier = st.pet.as_ref().filter(|u| u.exists).map_or(0, |u| u.guid);
        (std::mem::take(&mut st.auras_a_annuler), std::mem::take(&mut st.auras_du_familier_a_annuler), familier)
    };
    if let Some(Ok(guard)) = world_conn.as_ref().map(|c| c.handle.lock()) {
        if let Some(handle) = guard.as_ref() {
            for sort in a_annuler {
                info!("[auras] retrait de l'aura {sort}");
                let _ = handle.commands_tx.send(WorldCommand::AnnulerAura(sort));
            }
            // TSK-1001 : une aura du familier se retire par `CMSG_PET_CANCEL_AURA`.
            for sort in du_familier {
                if familier != 0 {
                    info!("[auras] retrait de l'aura {sort} du familier");
                    let _ = handle.commands_tx.send(WorldCommand::PetCancelAura { familier, sort });
                }
            }
        }
    }

    if familles.is_empty() {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    for famille in familles {
        let racines = famille.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aura(id: u32, exp: f64) -> AuraLua {
        AuraLua { spell_id: id, expiration: exp, ..Default::default() }
    }

    /// Le temps qui passe ne change rien ; un rafraichissement, si.
    #[test]
    fn seul_un_vrai_changement_compte() {
        assert!(memes_auras(&[aura(1, 100.0)], &[aura(1, 100.4)]));
        assert!(!memes_auras(&[aura(1, 100.0)], &[aura(1, 130.0)]));
        assert!(!memes_auras(&[aura(1, 100.0)], &[aura(2, 100.0)]));
    }
}
