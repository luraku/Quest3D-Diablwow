//! TSK-236 / TSK-459 — Auras & Buffs/Débuffs du joueur : état, timers et
//! métadonnées de sorts. L'affichage est le panneau FrameXML natif
//! `buff_native::buff_native_ui_system` (TSK-459 phase 1) ; ce module ne
//! garde que l'état (`PlayerAuras`, `AurasVisible`), le tick des timers et
//! les tables de métadonnées (`spell_aura_meta`, `is_self_buff_spell`...).

use std::collections::HashMap;

use bevy::prelude::*;
pub use quest3d_net::world::auras::*;
use crate::camera_follow::Avatar;
use quest3d_vfx::{spawn_spell_vfx_instance, HanabiVfxAssets, SpellVfxCatalog, SpellVisualInstance, VfxPhase};
use crate::keybindings::{action_just_pressed, Action, KeyBindings};

/// Visibilité du bandeau HUD des auras (configurable via raccourci clavier)
#[derive(Resource)]
pub struct AurasVisible(pub bool);

impl Default for AurasVisible {
    fn default() -> Self {
        Self(true)
    }
}

/// Auras actives du joueur local
#[derive(Resource, Default)]
pub struct PlayerAuras {
    pub auras: Vec<AuraInfo>,
}

/// TSK-541 : auras des autres unites (cible, groupe, PNJ), par GUID. Le
/// serveur les envoie pour toute unite visible ; elles allaient toutes dans
/// `PlayerAuras`, et le bandeau du joueur montrait les auras des monstres.
#[derive(Resource, Default)]
pub struct AurasDesUnites(pub std::collections::HashMap<u64, Vec<AuraInfo>>);

/// Une case d'aura changee ou videe.
pub fn appliquer_aura(auras: &mut Vec<AuraInfo>, update: AuraUpdate) {
    if let Some(aura) = update.aura {
        if let Some(pos) = auras.iter().position(|a| a.slot == update.slot || a.spell_id == aura.spell_id) {
            auras[pos] = aura;
        } else {
            auras.push(aura);
        }
    } else {
        auras.retain(|a| a.slot != update.slot);
    }
}

fn decompter(auras: &mut Vec<AuraInfo>, delta_ms: u32) {
    for aura in auras.iter_mut() {
        if aura.duration_ms > 0 && aura.remaining_ms > 0 {
            aura.remaining_ms = aura.remaining_ms.saturating_sub(delta_ms);
        }
    }
    // Retire les auras expirées (sauf si duration_ms == 0, qui signifie permanent/passif)
    auras.retain(|a| a.duration_ms == 0 || a.remaining_ms > 0);
}

impl PlayerAuras {
    pub fn apply_update(&mut self, update: AuraUpdate) {
        appliquer_aura(&mut self.auras, update);
    }

    #[cfg(test)]
    /// Ajoute ou actualise une aura avec sa durée (TSK-420)
    pub fn add_or_refresh_aura(&mut self, spell_id: u32, duration_ms: u32, is_debuff: bool) {
        if let Some(pos) = self.auras.iter().position(|a| a.spell_id == spell_id) {
            self.auras[pos].duration_ms = duration_ms;
            self.auras[pos].remaining_ms = duration_ms;
            self.auras[pos].is_debuff = is_debuff;
        } else {
            let next_slot = self.auras.len() as u8;
            self.auras.push(AuraInfo {
                slot: next_slot,
                spell_id,
                flags: 0x20,
                level: 1,
                stacks: 1,
                duration_ms,
                remaining_ms: duration_ms,
                is_debuff,
                caster_guid: 0,
            });
        }
    }
}

#[cfg(test)]
/// Détermine si un sort correspond à un enchantement / buff d'arme temporaire (TSK-420)
pub fn is_weapon_buff_spell(spell_id: u32) -> bool {
    matches!(
        spell_id,
        // Arme croque-roc
        8017 | 8018 | 8019 | 10399 | 16314 | 16315 | 16316 | 25479
        // Arme langue de feu
        | 8024 | 8027 | 8030 | 16339 | 16341 | 16342 | 25487
        // Arme furie-des-vents
        | 8232 | 8235 | 11500 | 11501 | 25505
        // Arme de givre
        | 8071 | 8075 | 8154 | 10406 | 10407 | 10408 | 25508
        // Arme viveterre
        | 51730 | 51988 | 51991 | 51992 | 51993 | 51994
        // Poisons Voleur
        | 2823 | 2824 | 2835 | 2837 | 3408 | 8679 | 8680 | 13219 | 13220
        // Pierres à aiguiser & Huiles
        | 16622 | 16623 | 28017 | 28018
    )
}

#[cfg(test)]
/// Détermine si un sort lancé est un auto-buff ou buff d'arme et renvoie `Some((durée_ms, is_debuff))` (TSK-420)
pub fn is_self_buff_spell(spell_id: u32) -> Option<(u32, bool)> {
    if is_weapon_buff_spell(spell_id) {
        return Some((300_000, false)); // 5 minutes
    }
    match spell_id {
        // Boucliers Chaman (10 min)
        324 | 325 | 905 | 945 | 8134 | 10431 | 10432 | 25469 | 49281 // Foudre
        | 52127 | 52128 | 52129 | 52131 | 52134 | 52136 | 52138      // Eau
        | 974 | 32593 | 32594 | 49283 | 49284                          // Terre
        => Some((600_000, false)),

        // Cris Guerrier (2 min)
        6673 | 5242 | 6192 | 11549 | 11550 | 11551 | 25289 | 47436 | 469 => Some((120_000, false)),
        // Maîtrise du blocage (5s)
        2565 => Some((5_000, false)),
        // Rage berserker (10s)
        18499 => Some((10_000, false)),

        // Buffs Paladin (10 min)
        19740 | 20217 => Some((600_000, false)),

        // Buffs Prêtre (30 min)
        1243 | 1244 | 1245 | 2791 | 10937 | 10938 | 25389 | 48161 => Some((1_800_000, false)),
        // Mot de pouvoir : Bouclier (30s)
        17 | 592 | 600 | 3747 | 6065 | 6066 | 10898 | 10899 | 10900 | 10901 | 25217 | 48065 | 48066 => Some((30_000, false)),

        // Buffs Mage (30 min)
        1459 | 1460 | 1461 | 10156 | 10157 | 27126 | 42995 => Some((1_800_000, false)),

        // Buffs Druide (Marque du fauve - 30 min)
        1126 | 5232 | 6756 | 5234 | 8907 | 9884 | 9885 | 26990 | 48469 => Some((1_800_000, false)),
        // Épines (10 min)
        467 | 782 | 1075 | 8914 | 9756 | 9910 | 26992 | 48470 => Some((600_000, false)),

        // Buffs Démoniste (Armure démoniaque - 30 min)
        706 | 1086 | 11733 | 11734 | 11735 | 27260 | 47889 => Some((1_800_000, false)),

        _ => None,
    }
}

/// Formate la durée restante de manière compacte pour les badges UI (ex: "4:58", "12s", "14m") (TSK-420)
pub fn format_aura_time_compact(remaining_ms: u32) -> String {
    if remaining_ms == 0 {
        return String::new();
    }
    let total_secs = remaining_ms / 1000;
    if total_secs >= 600 {
        format!("{}m", total_secs / 60)
    } else if total_secs >= 60 {
        let m = total_secs / 60;
        let s = total_secs % 60;
        format!("{m}:{s:02}")
    } else {
        format!("{total_secs}s")
    }
}

/// Système de bascule de visibilité des auras via la touche dédiée
pub fn auras_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut visible: ResMut<AurasVisible>,
) {
    if action_just_pressed(&bindings, &keys, Action::ToggleAuras) {
        visible.0 = !visible.0;
    }
}

/// Tick dégressif des timers d'auras
pub fn player_auras_tick_system(
    time: Res<Time>,
    mut player_auras: ResMut<PlayerAuras>,
    unites: Option<ResMut<AurasDesUnites>>,
) {
    let delta_ms = (time.delta_secs() * 1000.0) as u32;
    if delta_ms == 0 {
        return;
    }
    decompter(&mut player_auras.auras, delta_ms);
    if let Some(mut unites) = unites {
        for auras in unites.0.values_mut() {
            decompter(auras, delta_ms);
        }
    }
}

/// Durée de repli pour une aura permanente/passive (`duration_ms == 0`) --
/// aucune vraie durée réseau n'existe pour ces auras, le VFX doit néanmoins
/// avoir un filet de despawn ; il est resynchronisé en continu tant que
/// l'aura reste présente dans `PlayerAuras` (cf. [`aura_vfx_lifecycle_system`]).
const PERMANENT_AURA_VFX_LIFETIME_SECS: f32 = 3600.0;

/// Instances de VFX GPU persistant (TSK-503) suivant l'avatar local pour
/// chaque aura active -- indexées par `spell_id` (miroir de `PlayerAuras`).
#[derive(Resource, Default)]
pub struct AuraVfxInstances(pub HashMap<u32, Entity>);

/// Fait apparaître, resynchronise et retire le VFX GPU persistant (via le
/// `SpellVfxCatalog`, `VfxPhase::Sustained`) associé à chaque aura active du
/// joueur local (TSK-503 partie 2) : jusqu'ici les auras n'avaient aucune
/// représentation visuelle 3D sur l'avatar.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn aura_vfx_lifecycle_system(
    mut commands: Commands,
    player_auras: Res<PlayerAuras>,
    mut instances: ResMut<AuraVfxInstances>,
    avatar_q: Query<Entity, With<Avatar>>,
    vfx_catalog: Res<SpellVfxCatalog>,
    hanabi_assets: Res<HanabiVfxAssets>,
    status: Res<crate::net_movement::WorldStatusRes>,
    mut visual_instance_q: Query<&mut SpellVisualInstance>,
) {
    let Ok(avatar) = avatar_q.single() else { return };
    let local_guid = match status.0 {
        crate::net_movement::WorldStatus::InWorld { player_guid, .. } => Some(player_guid),
        _ => None,
    };

    // Spawn/resynchronisation des auras actives
    for aura in &player_auras.auras {
        let lifetime_secs = if aura.duration_ms == 0 {
            PERMANENT_AURA_VFX_LIFETIME_SECS
        } else {
            (aura.remaining_ms as f32 / 1000.0).max(0.05)
        };

        if let Some(&entity) = instances.0.get(&aura.spell_id) {
            // Aura déjà représentée -- resynchronise son timer de despawn sur
            // `remaining_ms` (rafraîchi à chaque renouvellement du buff/debuff côté serveur).
            if let Ok(mut instance) = visual_instance_q.get_mut(entity) {
                instance.timer = Timer::from_seconds(lifetime_secs, TimerMode::Once);
            }
        } else if let Some(entity) = spawn_spell_vfx_instance(
            &mut commands, &vfx_catalog, &hanabi_assets, aura.spell_id,
            Vec3::ZERO, VfxPhase::Sustained, Some(avatar), Vec3::ZERO, lifetime_secs, local_guid,
        ) {
            instances.0.insert(aura.spell_id, entity);
        }
    }

    // Despawn immédiat des VFX dont l'aura correspondante a disparu de `PlayerAuras`
    instances.0.retain(|spell_id, &mut entity| {
        let still_active = player_auras.auras.iter().any(|a| a.spell_id == *spell_id);
        if !still_active {
            commands.entity(entity).try_despawn();
        }
        still_active
    });
}

/// Helper pour obtenir les métadonnées lisibles d'un sort / aura
pub fn spell_aura_meta(spell_id: u32) -> (&'static str, &'static str, &'static str) {
    match spell_id {
        // Buffs d'Arme Chaman (TSK-420)
        8017 | 8018 | 8019 | 10399 | 16314 | 16315 | 16316 | 25479 => (
            "Arme croque-roc",
            "Spell_Nature_RockBiter",
            "Imprègne l'arme du chaman, augmentant la puissance d'attaque en mêlée.",
        ),
        8024 | 8027 | 8030 | 16339 | 16341 | 16342 | 25487 => (
            "Arme langue de feu",
            "Spell_Fire_FlameTounge",
            "Imprègne l'arme de feu. Chaque coup inflige des dégâts de feu supplémentaires.",
        ),
        8232 | 8235 | 11500 | 11501 | 25505 => (
            "Arme furie-des-vents",
            "Spell_Nature_Cyclone",
            "Imprègne l'arme avec le vent. Chaque coup a une chance d'ajouter 2 attaques supplémentaires.",
        ),
        8071 | 8075 | 8154 | 10406 | 10407 | 10408 | 25508 => (
            "Arme de givre",
            "Spell_Frost_FrostBrand",
            "Imprègne l'arme de givre. Chaque coup a une chance d'infliger des dégâts de givre et de ralentir.",
        ),
        51730 | 51988 | 51991 | 51992 | 51993 | 51994 => (
            "Arme viveterre",
            "Spell_Nature_RipCurrent",
            "Imprègne l'arme de soins viveterre, augmentant les soins périodiques prodigués.",
        ),

        // Boucliers Chaman (TSK-420)
        324 | 325 | 905 | 945 | 8134 | 10431 | 10432 | 25469 | 49281 => (
            "Bouclier de foudre",
            "Spell_Nature_LightningShield",
            "Entoure le lanceur de 3 orbes de foudre qui frappent les attaquants au corps à corps.",
        ),
        52127 | 52128 | 52129 | 52131 | 52134 | 52136 | 52138 => (
            "Bouclier d'eau",
            "Ability_Shaman_WaterShield",
            "Entoure le lanceur de globes d'eau régénérant le mana et octroyant du mana lorsqu'il est frappé.",
        ),
        974 | 32593 | 32594 | 49283 | 49284 => (
            "Bouclier de terre",
            "Spell_Nature_SkinOfEarth",
            "Protège la cible avec un bouclier de terre qui soigne le porteur lorsqu'il subit des dégâts.",
        ),

        // Buffs Guerrier
        6673 | 5242 | 6192 | 11549 | 11550 | 11551 | 25289 | 47436 => (
            "Cri de guerre",
            "Ability_Warrior_BattleShout",
            "Augmente la puissance d'attaque en mêlée de tous les membres du groupe.",
        ),
        469 => (
            "Cri de commandement",
            "Ability_Warrior_RallyingCry",
            "Augmente les points de vie totaux de tous les membres du groupe.",
        ),
        2565 => (
            "Maîtrise du blocage",
            "Ability_Defend",
            "Augmente vos chances de bloquer et le montant des dégâts bloqués.",
        ),
        12292 => (
            "Balayage",
            "Ability_Rogue_Sprint",
            "Vos 5 prochaines attaques de mêlée touchent un ennemi proche supplémentaire.",
        ),
        18499 => (
            "Rage berserker",
            "Spell_Nature_AncestralGuardian",
            "Rend insensible à la Peur, l'Assommoir et l'Incapacitation.",
        ),
        // Débuffs Guerrier
        772 | 6546 | 6547 | 6548 | 11572 | 11573 | 11574 | 25208 | 47465 => (
            "Pourfendre",
            "Ability_Gouge",
            "Fait saigner la cible, infligeant des dégâts physiques réguliers.",
        ),
        1715 | 7372 | 7373 | 25212 | 47437 => (
            "Brise-genou",
            "Ability_ShockWave",
            "Ralentit la vitesse de déplacement de la cible de 50%.",
        ),
        1160 | 6190 | 11554 | 11555 | 11556 | 25202 | 47438 => (
            "Cri démoralisant",
            "Ability_Warrior_WarCry",
            "Réduit la puissance d'attaque en mêlée des ennemis proches.",
        ),
        7386 | 7405 | 8380 | 11596 | 11597 | 25225 | 47467 => (
            "Fracasser armure",
            "Ability_Warrior_Sunder",
            "Réduit l'armure de la cible. Cumulable jusqu'à 5 fois.",
        ),
        // Buffs Paladin
        19740 => (
            "Bénédiction de puissance",
            "Spell_Holy_FistOfJustice",
            "Augmente la puissance d'attaque de la cible.",
        ),
        20217 => (
            "Bénédiction des rois",
            "Spell_Magic_MageArmor",
            "Augmente toutes les caractéristiques de 10%.",
        ),
        // Buffs Prêtre
        1243 | 1244 | 1245 | 2791 | 10937 | 10938 | 25389 | 48161 => (
            "Mot de pouvoir : Robustesse",
            "Spell_Holy_WordFortitude",
            "Augmente l'Endurance de la cible.",
        ),
        17 | 592 | 600 | 3747 | 6065 | 6066 | 10898 | 10899 | 10900 | 10901 | 25217 | 48065 | 48066 => (
            "Mot de pouvoir : Bouclier",
            "Spell_Holy_PowerWordShield",
            "Absorbe un montant fixe de dégâts.",
        ),
        // Débuffs Prêtre
        589 | 594 | 970 | 992 | 2767 | 10892 | 10893 | 10894 | 25367 | 25368 | 48299 | 48300 => (
            "Mot de l'ombre : Douleur",
            "Spell_Shadow_ShadowWordPain",
            "Inflige des dégâts d'Ombre périodiques à la cible.",
        ),
        // Buffs Mage
        1459 | 1460 | 1461 | 10156 | 10157 | 27126 | 42995 => (
            "Intelligence des arcanes",
            "Spell_Holy_MagicalSentry",
            "Augmente l'Intelligence de la cible.",
        ),
        // Buffs Druide
        1126 | 5232 | 6756 | 5234 | 8907 | 9884 | 9885 | 26990 | 48469 => (
            "Marque du fauve",
            "Spell_Nature_Regeneration",
            "Augmente l'armure, toutes les caractéristiques et les résistances magiques.",
        ),
        467 | 782 | 1075 | 8914 | 9756 | 9910 | 26992 | 48470 => (
            "Épines",
            "Spell_Nature_Thorns",
            "Les attaquants au corps à corps subissent des dégâts de nature à chaque coup.",
        ),
        // Buffs Démoniste
        706 | 1086 | 11733 | 11734 | 11735 | 27260 | 47889 => (
            "Armure démoniaque",
            "Spell_Shadow_RagingScream",
            "Augmente l'armure et les soins reçus.",
        ),
        // Poisons Voleur
        2823 | 2824 | 2835 | 2837 | 3408 | 8679 | 8680 | 13219 | 13220 => (
            "Poison appliqué",
            "Ability_Poison",
            "Imprègne l'arme d'un poison létal ou neutralisant.",
        ),
        // Nourriture / Boisson
        430 => (
            "Boisson",
            "INV_Drink_07",
            "Régénère le mana sur 30 secondes en restant assis.",
        ),
        433 => (
            "Nourriture",
            "INV_Misc_Food_03",
            "Régénère les points de vie sur 30 secondes en restant assis.",
        ),
        // Fallback générique
        _ => (
            "Aura magique",
            "Spell_Holy_AuraMastery",
            "Effet magique ou physique actif.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_weapon_buff_detection() {
        assert!(is_weapon_buff_spell(8017)); // Arme croque-roc
        assert!(is_weapon_buff_spell(8024)); // Arme langue de feu
        assert!(is_weapon_buff_spell(8232)); // Arme furie-des-vents
        assert!(is_weapon_buff_spell(8071)); // Arme de givre
        assert!(!is_weapon_buff_spell(403));  // Éclair (sort direct)
        assert!(!is_weapon_buff_spell(331));  // Vague de soins
    }

    #[test]
    fn test_self_buff_spell_meta_and_durations() {
        assert_eq!(is_self_buff_spell(8017), Some((300_000, false))); // 5 min
        assert_eq!(is_self_buff_spell(324), Some((600_000, false)));  // 10 min
        assert_eq!(is_self_buff_spell(6673), Some((120_000, false))); // 2 min
        assert_eq!(is_self_buff_spell(1459), Some((1_800_000, false))); // 30 min
        assert_eq!(is_self_buff_spell(999999), None);
    }

    #[test]
    fn test_compact_aura_timer_formatting() {
        assert_eq!(format_aura_time_compact(0), "");
        assert_eq!(format_aura_time_compact(15_000), "15s");
        assert_eq!(format_aura_time_compact(298_000), "4:58");
        assert_eq!(format_aura_time_compact(1_800_000), "30m");
    }

    #[test]
    fn test_player_auras_add_and_refresh() {
        let mut auras = PlayerAuras::default();
        auras.add_or_refresh_aura(8017, 300_000, false);
        assert_eq!(auras.auras.len(), 1);
        assert_eq!(auras.auras[0].spell_id, 8017);
        assert_eq!(auras.auras[0].duration_ms, 300_000);

        // Refresh existing aura
        auras.add_or_refresh_aura(8017, 300_000, false);
        assert_eq!(auras.auras.len(), 1);
        assert_eq!(auras.auras[0].remaining_ms, 300_000);

        // Add second aura
        auras.add_or_refresh_aura(324, 600_000, false);
        assert_eq!(auras.auras.len(), 2);
    }
}
