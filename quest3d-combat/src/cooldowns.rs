use std::collections::HashMap;
use serde::{Deserialize, Serialize};

/// TSK-384 / DEC-022 : Gestionnaire universel de temps de recharge des sorts et Global Cooldown (GCD)
/// 100% agnosticisme moteur (tickable avec un delta temps pur en f32)
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SpellCooldownTracker {
    /// Map de spell_id vers (temps_restant, durée_totale)
    pub cooldowns: HashMap<u32, (f32, f32)>,
    /// Global Cooldown restant (sec)
    pub gcd: f32,
    /// Durée totale du GCD (généralement 1.5s)
    pub gcd_total: f32,
    /// Dernier slot cliqué/activé pour le flash visuel au clic : (bar_idx, slot_idx, temps_restant)
    pub flash_slot: Option<(usize, usize, f32)>,
}

impl SpellCooldownTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn trigger_cooldown(&mut self, spell_id: u32, duration_sec: f32, trigger_gcd: bool) {
        if duration_sec > 0.05 {
            self.cooldowns.insert(spell_id, (duration_sec, duration_sec));
        }
        if trigger_gcd && spell_id != 6603 {
            self.gcd = 1.5;
            self.gcd_total = 1.5;
        }
    }

    pub fn get_remaining(&self, spell_id: u32) -> Option<(f32, f32)> {
        if let Some(&(rem, tot)) = self.cooldowns.get(&spell_id) {
            if rem > 0.05 {
                return Some((rem, tot));
            }
        }
        // Si pas de cooldown propre actif mais GCD actif
        if self.gcd > 0.05 && spell_id != 6603 {
            return Some((self.gcd, self.gcd_total));
        }
        None
    }

    pub fn is_on_cooldown(&self, spell_id: u32) -> bool {
        self.get_remaining(spell_id).is_some()
    }

    pub fn trigger_flash(&mut self, bar_idx: usize, slot_idx: usize) {
        self.flash_slot = Some((bar_idx, slot_idx, 0.22));
    }

    /// Avance le temps de tous les cooldowns d'un delta temps `dt` en secondes
    pub fn tick(&mut self, dt: f32) {
        if self.gcd > 0.0 {
            self.gcd = (self.gcd - dt).max(0.0);
        }
        self.cooldowns.retain(|_, (rem, _)| {
            *rem -= dt;
            *rem > 0.0
        });
        if let Some((_, _, ref mut rem)) = self.flash_slot {
            *rem -= dt;
            if *rem <= 0.0 {
                self.flash_slot = None;
            }
        }
    }
}
