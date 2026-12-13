//! Gestionnaire et Dispatcher d'Événements WoW (RegisterEvent, UnregisterEvent, FireEvent)

use std::collections::HashMap;

/// Événement WoW typé pour dispatch interne ou externe
#[derive(Debug, Clone)]
pub struct WowEvent {
    pub name: String,
    pub args: Vec<String>,
}

impl WowEvent {
    pub fn new(name: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            name: name.into(),
            args,
        }
    }
}

/// Registre des souscriptions d'événements pour les cadres et scripts Lua
#[derive(Debug, Default, Clone)]
pub struct EventDispatcher {
    /// Nom d'evenement -> cadres inscrits, **dans l'ordre d'inscription** : le client
    /// appelle les `OnEvent` dans cet ordre (TSK-936 : `UIParent` charge `Blizzard_CombatLog` a
    /// `PLAYER_LOGIN` avant que les addons inscrits apres lui ne s'en servent).
    subscriptions: HashMap<String, Vec<String>>,
}

impl EventDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Enregistre un cadre pour recevoir un événement spécifique
    /// TSK-963 : les evenements auxquels un cadre est inscrit, tries.
    pub fn evenements_du_cadre(&self, frame_name: &str) -> Vec<String> {
        let mut v: Vec<String> = self.subscriptions.iter().filter(|(_, cadres)| cadres.iter().any(|f| f == frame_name)).map(|(e, _)| e.clone()).collect();
        v.sort();
        v
    }

    pub fn register_event(&mut self, frame_name: &str, event_name: &str) {
        let inscrits = self.subscriptions.entry(event_name.to_uppercase()).or_default();
        if !inscrits.iter().any(|f| f == frame_name) {
            inscrits.push(frame_name.to_string());
        }
    }

    /// Désenregistre un cadre d'un événement spécifique
    pub fn unregister_event(&mut self, frame_name: &str, event_name: &str) {
        if let Some(frames) = self.subscriptions.get_mut(&event_name.to_uppercase()) {
            frames.retain(|f| f != frame_name);
        }
    }

    /// Désenregistre un cadre de tous les événements
    pub fn unregister_all_events(&mut self, frame_name: &str) {
        for frames in self.subscriptions.values_mut() {
            frames.retain(|f| f != frame_name);
        }
    }

    /// Retourne la liste des cadres souscrits à un événement donné
    pub fn get_subscribers(&self, event_name: &str) -> Vec<String> {
        self.subscriptions
            .get(&event_name.to_uppercase())
            .cloned()
            .unwrap_or_default()
    }

    /// Indique si au moins un cadre écoute cet événement
    pub fn has_subscribers(&self, event_name: &str) -> bool {
        self.subscriptions
            .get(&event_name.to_uppercase())
            .map(|frames| !frames.is_empty())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_event_registration_and_dispatch() {
        let mut dispatcher = EventDispatcher::new();
        dispatcher.register_event("PlayerFrame", "UNIT_HEALTH");
        dispatcher.register_event("TargetFrame", "UNIT_HEALTH");
        dispatcher.register_event("PlayerFrame", "PLAYER_ENTERING_WORLD");

        assert_eq!(dispatcher.get_subscribers("UNIT_HEALTH").len(), 2);
        assert_eq!(dispatcher.get_subscribers("PLAYER_ENTERING_WORLD").len(), 1);
        assert_eq!(dispatcher.get_subscribers("UNKNOWN_EVENT").len(), 0);

        dispatcher.unregister_event("PlayerFrame", "UNIT_HEALTH");
        assert_eq!(dispatcher.get_subscribers("UNIT_HEALTH"), vec!["TargetFrame".to_string()]);

        dispatcher.unregister_all_events("TargetFrame");
        assert_eq!(dispatcher.get_subscribers("UNIT_HEALTH").len(), 0);
    }
}
