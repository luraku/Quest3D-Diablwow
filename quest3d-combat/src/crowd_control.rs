use serde::{Deserialize, Serialize};
use crate::archetypes::CrowdControlKind;

/// TSK-279 / DEC-022 : État des contrôles de foule et altérations d'état
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CrowdControlTracker {
    pub is_stunned: bool,
    pub is_feared: bool,
    pub is_polymorphed: bool,
    pub is_rooted: bool,
    pub is_silenced: bool,
    pub is_disarmed: bool,
    pub active_cc_name: String,
    pub timer: f32,
    pub max_timer: f32,
}

impl CrowdControlTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply_cc(&mut self, kind: CrowdControlKind, duration_sec: f32, name: &str) {
        self.timer = duration_sec;
        self.max_timer = duration_sec;
        self.active_cc_name = name.to_string();
        match kind {
            CrowdControlKind::Stun => self.is_stunned = true,
            CrowdControlKind::Fear => self.is_feared = true,
            CrowdControlKind::Polymorph => self.is_polymorphed = true,
            CrowdControlKind::Root => self.is_rooted = true,
            CrowdControlKind::Silence => self.is_silenced = true,
            CrowdControlKind::Disarm => self.is_disarmed = true,
            CrowdControlKind::Sleep => self.is_stunned = true,
        }
    }

    pub fn clear(&mut self) {
        self.is_stunned = false;
        self.is_feared = false;
        self.is_polymorphed = false;
        self.is_rooted = false;
        self.is_silenced = false;
        self.is_disarmed = false;
        self.active_cc_name.clear();
        self.timer = 0.0;
        self.max_timer = 0.0;
    }

    pub fn is_movement_locked(&self) -> bool {
        self.is_stunned || self.is_rooted || self.is_polymorphed
    }

    pub fn is_action_locked(&self) -> bool {
        self.is_stunned || self.is_feared || self.is_polymorphed
    }

    pub fn tick(&mut self, dt: f32) {
        if self.timer > 0.0 {
            self.timer = (self.timer - dt).max(0.0);
            if self.timer == 0.0 {
                self.clear();
            }
        }
    }
}
