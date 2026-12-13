//! TSK-180 / TSK-203 -- Système de Sorts, Grimoire (touche P), Barres d'actions modulaires
//! avec Glisser-Déposer (Drag & Drop) de sorts et consommables/objets, incantation réseau et entraîneurs.

use bevy::prelude::*;

use quest3d_net::world::WorldCommand;

use crate::camera_follow::{Avatar, AvatarAnimState, AvatarAnimations};
use crate::combat_target::CurrentTarget;
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_entities::NameCache;
use crate::net_movement::{WorldConnection, WorldStatusRes};

/// Action contenue dans un slot de barre d'action
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionSlot {
    Spell(u32),
    Item { bag: u8, slot: u8, guid: u64, entry: u32 },
}

impl ActionSlot {
    /// TSK-591 : un objet de barre (gardé par son entrée) prend sa position du moment dans les sacs.
    pub fn placee(self, stats: &crate::net_entities::PlayerStats, noms: &NameCache) -> Self {
        match self {
            ActionSlot::Item { entry, .. } => {
                let (bag, slot, guid) = crate::gui_bridge::position_de_l_objet(stats, noms, entry).unwrap_or((0, 0, 0));
                ActionSlot::Item { bag, slot, guid, entry }
            }
            autre => autre,
        }
    }
}

/// Action actuellement en cours de glisser-déposer (Drag & Drop)
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq)]
pub struct DraggedAction(pub Option<ActionSlot>);

/// TSK-271 : État d'une ruée / charge tactique en cours
#[derive(Resource, Default, Clone)]
pub struct ActiveSpellRush {
    pub is_active: bool,
    pub target_guid: Option<u64>,
    pub target_pos: Vec3,
    pub speed: f32,
    pub spell_id: u32,
    pub elapsed: f32,
}

///// TSK-384 : Métadonnées exhaustives pour l'affichage, tooltips, cooldowns et portées des sorts
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct SpellDetailedInfo {
    pub name: &'static str,
    pub icon: &'static str,
    pub desc: &'static str,
    pub cost: u32,
    pub power_type: &'static str,
    pub cast_time: f32, // 0.0 pour instantané, en secondes
    pub cooldown: f32,  // 0.0 pour aucun cooldown propre (hors GCD), en secondes
    pub range: f32,     // 0.0 pour self/buff/aoe local, 5.0 pour mêlée, 30.0/40.0 pour distance
    pub school: crate::spell_mechanics::SpellSchool,
}

/// Base de données détaillée des sorts pour le moteur graphique, combat et tooltips
pub fn spell_detailed_info(spell_id: u32) -> SpellDetailedInfo {
    use crate::spell_mechanics::SpellSchool::*;
    match spell_id {
        // --- Guerrier ---
        6603 => SpellDetailedInfo { name: "Attaque automatique", icon: "⚔️", desc: "Attaque de base au corps à corps avec les armes équipées.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        78 => SpellDetailedInfo { name: "Frappe héroïque (Rang 1)", icon: "💥", desc: "Frappe puissante au corps à corps qui augmente les dégâts d'arme.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        284 => SpellDetailedInfo { name: "Frappe héroïque (Rang 2)", icon: "💥", desc: "Frappe puissante au corps à corps qui augmente les dégâts d'arme.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        285 => SpellDetailedInfo { name: "Frappe héroïque (Rang 3)", icon: "💥", desc: "Frappe puissante au corps à corps qui augmente les dégâts d'arme.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        1608 => SpellDetailedInfo { name: "Frappe héroïque (Rang 4)", icon: "💥", desc: "Frappe puissante au corps à corps qui augmente les dégâts d'arme.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        100 => SpellDetailedInfo { name: "Charge (Rang 1)", icon: "🏃", desc: "Fonce sur un ennemi, l'étourdit pendant 1 sec et génère de la rage.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 15.0, range: 25.0, school: Physical },
        6178 => SpellDetailedInfo { name: "Charge (Rang 2)", icon: "🏃", desc: "Fonce sur un ennemi, l'étourdit pendant 1 sec et génère de la rage.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 15.0, range: 25.0, school: Physical },
        11578 => SpellDetailedInfo { name: "Charge (Rang 3)", icon: "🏃", desc: "Fonce sur un ennemi, l'étourdit pendant 1 sec et génère de la rage.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 15.0, range: 25.0, school: Physical },
        772 => SpellDetailedInfo { name: "Pourfendre (Rang 1)", icon: "🩸", desc: "Fait saigner la cible, infligeant des dégâts périodiques.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        6546 => SpellDetailedInfo { name: "Pourfendre (Rang 2)", icon: "🩸", desc: "Fait saigner la cible, infligeant des dégâts périodiques.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        6547 => SpellDetailedInfo { name: "Pourfendre (Rang 3)", icon: "🩸", desc: "Fait saigner la cible, infligeant des dégâts périodiques.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        6673 => SpellDetailedInfo { name: "Cri de guerre (Rang 1)", icon: "📢", desc: "Augmente la puissance d'attaque des alliés proches.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        5242 => SpellDetailedInfo { name: "Cri de guerre (Rang 2)", icon: "📢", desc: "Augmente la puissance d'attaque des alliés proches.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        6192 => SpellDetailedInfo { name: "Cri de guerre (Rang 3)", icon: "📢", desc: "Augmente la puissance d'attaque des alliés proches.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        2565 => SpellDetailedInfo { name: "Blocage au bouclier", icon: "🛡️", desc: "Augmente les chances et valeur de blocage.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 5.0, range: 0.0, school: Physical },
        676 => SpellDetailedInfo { name: "Désarmement", icon: "✋", desc: "Désarme l'arme principale de l'ennemi pendant 10 sec.", cost: 20, power_type: "Rage", cast_time: 0.0, cooldown: 60.0, range: 5.0, school: Physical },
        7384 => SpellDetailedInfo { name: "Fulgurance (Rang 1)", icon: "⚡", desc: "Frappe instantanée imparable après qu'un ennemi a esquivé.", cost: 5, power_type: "Rage", cast_time: 0.0, cooldown: 5.0, range: 5.0, school: Physical },
        7887 => SpellDetailedInfo { name: "Fulgurance (Rang 2)", icon: "⚡", desc: "Frappe instantanée imparable après qu'un ennemi a esquivé.", cost: 5, power_type: "Rage", cast_time: 0.0, cooldown: 5.0, range: 5.0, school: Physical },
        1715 => SpellDetailedInfo { name: "Brise-genou (Rang 1)", icon: "🦵", desc: "Ralentit la vitesse de déplacement de la cible de 50%.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        7372 => SpellDetailedInfo { name: "Brise-genou (Rang 2)", icon: "🦵", desc: "Ralentit la vitesse de déplacement de la cible de 50%.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        7373 => SpellDetailedInfo { name: "Brise-genou (Rang 3)", icon: "🦵", desc: "Ralentit la vitesse de déplacement de la cible de 50%.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        7386 => SpellDetailedInfo { name: "Fracasser armure (Rang 1)", icon: "🛡️", desc: "Réduit l'armure de la cible et génère de la menace.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        7405 => SpellDetailedInfo { name: "Fracasser armure (Rang 2)", icon: "🛡️", desc: "Réduit l'armure de la cible et génère de la menace.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        8380 => SpellDetailedInfo { name: "Fracasser armure (Rang 3)", icon: "🛡️", desc: "Réduit l'armure de la cible et génère de la menace.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        355 => SpellDetailedInfo { name: "Provocation", icon: "🗣️", desc: "Force la cible à vous attaquer.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 8.0, range: 30.0, school: Physical },
        1161 => SpellDetailedInfo { name: "Cri démoralisant (Rang 1)", icon: "😨", desc: "Réduit la puissance d'attaque des ennemis proches.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 10.0, school: Physical },
        6190 => SpellDetailedInfo { name: "Cri démoralisant (Rang 2)", icon: "😨", desc: "Réduit la puissance d'attaque des ennemis proches.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 10.0, school: Physical },
        6552 => SpellDetailedInfo { name: "Volée de coups (Rang 1)", icon: "🥊", desc: "Interrompt l'incantation du sort ennemi.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 10.0, range: 5.0, school: Physical },
        2457 => SpellDetailedInfo { name: "Posture de combat", icon: "⚔️", desc: "Posture de combat équilibrée.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 1.0, range: 0.0, school: Physical },
        71 => SpellDetailedInfo { name: "Posture défensive", icon: "🛡️", desc: "Posture réduisant les dégâts subis et augmentant la menace.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 1.0, range: 0.0, school: Physical },
        2458 => SpellDetailedInfo { name: "Posture berserker", icon: "🔥", desc: "Posture offensive augmentant les chances de critique.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 1.0, range: 0.0, school: Physical },
        6572 => SpellDetailedInfo { name: "Revanche (Rang 1)", icon: "💥", desc: "Frappe puissante après un blocage, parade ou esquive.", cost: 5, power_type: "Rage", cast_time: 0.0, cooldown: 5.0, range: 5.0, school: Physical },
        6574 => SpellDetailedInfo { name: "Revanche (Rang 2)", icon: "💥", desc: "Frappe puissante après un blocage, parade ou esquive.", cost: 5, power_type: "Rage", cast_time: 0.0, cooldown: 5.0, range: 5.0, school: Physical },
        845 => SpellDetailedInfo { name: "Enchaînement (Rang 1)", icon: "🪓", desc: "Attaque au corps à corps qui touche la cible et un allié adjacent.", cost: 20, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        7369 => SpellDetailedInfo { name: "Enchaînement (Rang 2)", icon: "🪓", desc: "Attaque au corps à corps qui touche la cible et un allié adjacent.", cost: 20, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        1680 => SpellDetailedInfo { name: "Tourbillon", icon: "🌪️", desc: "Frappe jusqu'à 4 ennemis proches avec les deux armes.", cost: 25, power_type: "Rage", cast_time: 0.0, cooldown: 10.0, range: 8.0, school: Physical },
        23881 => SpellDetailedInfo { name: "Sanguinaire (Rang 1)", icon: "🩸", desc: "Frappe instantanée et régénère de la vie.", cost: 30, power_type: "Rage", cast_time: 0.0, cooldown: 6.0, range: 5.0, school: Physical },
        12294 => SpellDetailedInfo { name: "Frappe mortelle (Rang 1)", icon: "⚔️", desc: "Inflige de lourds dégâts et réduit les soins reçus de 50%.", cost: 30, power_type: "Rage", cast_time: 0.0, cooldown: 6.0, range: 5.0, school: Physical },
        12328 => SpellDetailedInfo { name: "Balayage", icon: "🗡️", desc: "Vos 5 prochaines attaques touchent un ennemi supplémentaire.", cost: 30, power_type: "Rage", cast_time: 0.0, cooldown: 30.0, range: 0.0, school: Physical },
        871 => SpellDetailedInfo { name: "Mur protecteur", icon: "🏰", desc: "Réduit tous les dégâts subis de 60% pendant 12 sec.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 300.0, range: 0.0, school: Physical },
        12975 => SpellDetailedInfo { name: "Dernier rempart", icon: "❤️", desc: "Augmente les PV max de 30% temporairement pendant 20 sec.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 180.0, range: 0.0, school: Physical },
        18499 => SpellDetailedInfo { name: "Rage berserker", icon: "😡", desc: "Immunise contre la peur et l'étourdissement et génère de la rage.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 30.0, range: 0.0, school: Physical },
        2687 => SpellDetailedInfo { name: "Rage sanguinaire", icon: "💉", desc: "Génère 20 points de rage instantanément au prix de vie.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 60.0, range: 0.0, school: Physical },
        5308 => SpellDetailedInfo { name: "Exécution (Rang 1)", icon: "☠️", desc: "Tente d'achever un ennemi ayant moins de 20% de PV.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        20658 => SpellDetailedInfo { name: "Exécution (Rang 2)", icon: "☠️", desc: "Tente d'achever un ennemi ayant moins de 20% de PV.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        20662 => SpellDetailedInfo { name: "Exécution (Rang 3)", icon: "☠️", desc: "Tente d'achever un ennemi ayant moins de 20% de PV.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        34428 => SpellDetailedInfo { name: "Ivresse de la victoire", icon: "✨", desc: "Attaque immédiate utilisable après avoir tué un ennemi.", cost: 0, power_type: "Rage", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        469 => SpellDetailedInfo { name: "Cri d'intimidation", icon: "😱", desc: "Fait fuir les ennemis proches dans la panique.", cost: 25, power_type: "Rage", cast_time: 0.0, cooldown: 180.0, range: 10.0, school: Physical },
        12809 => SpellDetailedInfo { name: "Coup de bouclier (Rang 1)", icon: "🛡️", desc: "Étourdit la cible pendant 5 sec avec le bouclier.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 45.0, range: 5.0, school: Physical },
        23920 => SpellDetailedInfo { name: "Renvoi de sort", icon: "🔮", desc: "Renvoie le prochain sort lancé contre vous.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 10.0, range: 0.0, school: Physical },
        20252 => SpellDetailedInfo { name: "Interception (Rang 1)", icon: "💨", desc: "Charge un ennemi en posture berserker et l'étourdit.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 30.0, range: 25.0, school: Physical },
        3411 => SpellDetailedInfo { name: "Intervention", icon: "🛡️", desc: "Fonce sur un allié pour intercepter la prochaine attaque physique.", cost: 10, power_type: "Rage", cast_time: 0.0, cooldown: 30.0, range: 25.0, school: Physical },
        46968 => SpellDetailedInfo { name: "Onde de choc", icon: "⚡", desc: "Émet une vague d'énergie conique étourdissant tous les ennemis.", cost: 15, power_type: "Rage", cast_time: 0.0, cooldown: 20.0, range: 10.0, school: Physical },
        46924 => SpellDetailedInfo { name: "Tempête de lames", icon: "🌀", desc: "Tourbillonne sans discontinuer pendant 6 sec.", cost: 25, power_type: "Rage", cast_time: 0.0, cooldown: 90.0, range: 0.0, school: Physical },

        // --- Paladin ---
        635 => SpellDetailedInfo { name: "Lumière sacrée (Rang 1)", icon: "✨", desc: "Invoque la lumière pour soigner un allié.", cost: 35, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Holy },
        639 => SpellDetailedInfo { name: "Lumière sacrée (Rang 2)", icon: "✨", desc: "Invoque la lumière pour soigner un allié.", cost: 60, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Holy },
        647 => SpellDetailedInfo { name: "Lumière sacrée (Rang 3)", icon: "✨", desc: "Invoque la lumière pour soigner un allié.", cost: 110, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Holy },
        19750 => SpellDetailedInfo { name: "Éclair lumineux (Rang 1)", icon: "💫", desc: "Soin rapide et économe en mana.", cost: 35, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 40.0, school: Holy },
        20271 => SpellDetailedInfo { name: "Jugement de lumière", icon: "⚖️", desc: "Juge la cible avec la puissance sacrée.", cost: 20, power_type: "Mana", cast_time: 0.0, cooldown: 10.0, range: 30.0, school: Holy },
        20154 => SpellDetailedInfo { name: "Sceau de piété (Rang 1)", icon: "🌟", desc: "Confère des dégâts sacrés supplémentaires aux attaques.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Holy },
        20287 => SpellDetailedInfo { name: "Sceau de piété (Rang 2)", icon: "🌟", desc: "Confère des dégâts sacrés supplémentaires aux attaques.", cost: 40, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Holy },
        20164 => SpellDetailedInfo { name: "Sceau de justice", icon: "⚖️", desc: "Empêche les cibles en fuite de s'échapper rapidement.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Holy },
        20165 => SpellDetailedInfo { name: "Sceau d'autorité", icon: "⚔️", desc: "Chaque attaque a une chance d'infliger des dégâts sacrés.", cost: 35, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Holy },
        19740 => SpellDetailedInfo { name: "Bénédiction de puissance", icon: "👑", desc: "Augmente la puissance d'attaque pendant 10 min.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Holy },
        19742 => SpellDetailedInfo { name: "Bénédiction de sagesse", icon: "💧", desc: "Régénère le mana périodiquement pendant 10 min.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Holy },
        20217 => SpellDetailedInfo { name: "Bénédiction des rois", icon: "👑", desc: "Augmente toutes les caractéristiques de 10%.", cost: 20, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Holy },
        853 => SpellDetailedInfo { name: "Marteau de la justice (Rang 1)", icon: "🔨", desc: "Étourdit la cible pendant 6 secondes.", cost: 20, power_type: "Mana", cast_time: 0.0, cooldown: 60.0, range: 10.0, school: Holy },
        5588 => SpellDetailedInfo { name: "Marteau de la justice (Rang 2)", icon: "🔨", desc: "Étourdit la cible pendant 6 secondes.", cost: 20, power_type: "Mana", cast_time: 0.0, cooldown: 60.0, range: 10.0, school: Holy },
        633 => SpellDetailedInfo { name: "Imposition des mains", icon: "🙌", desc: "Soigne un allié à hauteur de vos PV max.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 1200.0, range: 40.0, school: Holy },
        498 => SpellDetailedInfo { name: "Protection divine", icon: "🛡️", desc: "Réduit tous les dégâts subis de 50% pendant 12 sec.", cost: 10, power_type: "Mana", cast_time: 0.0, cooldown: 300.0, range: 0.0, school: Holy },
        642 => SpellDetailedInfo { name: "Bouclier divin", icon: "🌟", desc: "Immunité absolue à tous les sorts et attaques physiques.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 300.0, range: 0.0, school: Holy },
        24275 => SpellDetailedInfo { name: "Marteau de courroux (Rang 1)", icon: "⚡", desc: "Projette un marteau divin achevant les cibles < 20% PV.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 6.0, range: 30.0, school: Holy },
        31935 => SpellDetailedInfo { name: "Bouclier du vengeur", icon: "🛡️", desc: "Projette un bouclier sacré ricochant sur 3 cibles.", cost: 45, power_type: "Mana", cast_time: 0.0, cooldown: 30.0, range: 30.0, school: Holy },
        53385 => SpellDetailedInfo { name: "Tempête divine", icon: "⚔️", desc: "Frappe instantanée touchant 4 ennemis et soignant les alliés.", cost: 40, power_type: "Mana", cast_time: 0.0, cooldown: 10.0, range: 8.0, school: Holy },

        // --- Chasseur ---
        75 => SpellDetailedInfo { name: "Tir automatique", icon: "🏹", desc: "Tir continu à distance avec l'arme équipée.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 35.0, school: Physical },
        2973 => SpellDetailedInfo { name: "Attaque du raptor (Rang 1)", icon: "🦅", desc: "Frappe brutale au corps à corps.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 6.0, range: 5.0, school: Physical },
        14260 => SpellDetailedInfo { name: "Attaque du raptor (Rang 2)", icon: "🦅", desc: "Frappe brutale au corps à corps.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 6.0, range: 5.0, school: Physical },
        1978 => SpellDetailedInfo { name: "Morsure de serpent (Rang 1)", icon: "🐍", desc: "Empoisonne la cible, infligeant des dégâts de nature.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 35.0, school: Nature },
        13549 => SpellDetailedInfo { name: "Morsure de serpent (Rang 2)", icon: "🐍", desc: "Empoisonne la cible, infligeant des dégâts de nature.", cost: 40, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 35.0, school: Nature },
        5116 => SpellDetailedInfo { name: "Trait de choc", icon: "🎯", desc: "Étourdit ou ralentit la cible à distance.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 12.0, range: 35.0, school: Physical },
        1130 => SpellDetailedInfo { name: "Marque du chasseur", icon: "🎯", desc: "Marque la cible et augmente la puissance d'attaque à distance.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 100.0, school: Physical },
        883 => SpellDetailedInfo { name: "Appel du familier", icon: "🐺", desc: "Invoque votre familier apprivoisé.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        2641 => SpellDetailedInfo { name: "Renvoyer le familier", icon: "👋", desc: "Renvoie temporairement votre familier.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        982 => SpellDetailedInfo { name: "Guérison du familier", icon: "❤️", desc: "Soigne et nourrit votre familier.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 20.0, school: Nature },
        1515 => SpellDetailedInfo { name: "Apprivoiser une bête", icon: "🐾", desc: "Tente d'apprivoiser une bête sauvage.", cost: 0, power_type: "Mana", cast_time: 20.0, cooldown: 0.0, range: 30.0, school: Nature },
        3044 => SpellDetailedInfo { name: "Tir des arcanes (Rang 1)", icon: "✨", desc: "Tir instantané infligeant des dégâts des arcanes.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 6.0, range: 35.0, school: Arcane },
        14281 => SpellDetailedInfo { name: "Tir des arcanes (Rang 2)", icon: "✨", desc: "Tir instantané infligeant des dégâts des arcanes.", cost: 35, power_type: "Mana", cast_time: 0.0, cooldown: 6.0, range: 35.0, school: Arcane },
        19434 => SpellDetailedInfo { name: "Visée (Rang 1)", icon: "🎯", desc: "Tir précis infligeant de lourds dégâts et réduisant les soins.", cost: 50, power_type: "Mana", cast_time: 3.0, cooldown: 6.0, range: 35.0, school: Physical },
        53209 => SpellDetailedInfo { name: "Tir de la chimère", icon: "🐉", desc: "Frappe élémentaire renouvelant les morsures actives.", cost: 45, power_type: "Mana", cast_time: 0.0, cooldown: 10.0, range: 35.0, school: Nature },
        53301 => SpellDetailedInfo { name: "Tir explosif (Rang 1)", icon: "💥", desc: "Projette une charge explosive sur la cible.", cost: 40, power_type: "Mana", cast_time: 0.0, cooldown: 6.0, range: 35.0, school: Fire },
        19883 => SpellDetailedInfo { name: "Pistage des humanoïdes", icon: "👁️", desc: "Affiche les humanoïdes sur la mini-carte.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        19884 => SpellDetailedInfo { name: "Pistage des morts-vivants", icon: "👁️", desc: "Affiche les morts-vivants sur la mini-carte.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        19885 => SpellDetailedInfo { name: "Pistage des bêtes", icon: "👁️", desc: "Affiche les bêtes sur la mini-carte.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        13165 => SpellDetailedInfo { name: "Aspect du singe", icon: "🐒", desc: "Augmente les chances d'esquive de 18%.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Nature },
        13163 => SpellDetailedInfo { name: "Aspect du faucon", icon: "🦅", desc: "Augmente la puissance d'attaque à distance.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Nature },
        5118 => SpellDetailedInfo { name: "Aspect du guépard", icon: "🐆", desc: "Augmente la vitesse de course de 30%.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Nature },
        13809 => SpellDetailedInfo { name: "Piège de givre", icon: "❄️", desc: "Pose un piège ralentissant les ennemis proches.", cost: 20, power_type: "Mana", cast_time: 0.0, cooldown: 15.0, range: 0.0, school: Frost },
        1499 => SpellDetailedInfo { name: "Piège d'immolation (Rang 1)", icon: "🔥", desc: "Pose un piège enflammant l'ennemi qui marche dessus.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 15.0, range: 0.0, school: Fire },
        781 => SpellDetailedInfo { name: "Désengagement", icon: "🤸", desc: "Bondit en arrière pour distancer les attaquants.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 25.0, range: 0.0, school: Physical },
        5384 => SpellDetailedInfo { name: "Feindre la mort", icon: "💀", desc: "Feint la mort pour réinitialiser la menace.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 30.0, range: 0.0, school: Physical },

        // --- Voleur ---
        1752 => SpellDetailedInfo { name: "Attaque pernicieuse (Rang 1)", icon: "🗡️", desc: "Frappe vicieuse générant 1 point de combo.", cost: 45, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        1757 => SpellDetailedInfo { name: "Attaque pernicieuse (Rang 2)", icon: "🗡️", desc: "Frappe vicieuse générant 1 point de combo.", cost: 45, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        1758 => SpellDetailedInfo { name: "Attaque pernicieuse (Rang 3)", icon: "🗡️", desc: "Frappe vicieuse générant 1 point de combo.", cost: 45, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        2098 => SpellDetailedInfo { name: "Éviscération (Rang 1)", icon: "🩸", desc: "Coup de grâce infligeant des dégâts selon les points de combo.", cost: 35, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        6715 => SpellDetailedInfo { name: "Éviscération (Rang 2)", icon: "🩸", desc: "Coup de grâce infligeant des dégâts selon les points de combo.", cost: 35, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        6716 => SpellDetailedInfo { name: "Éviscération (Rang 3)", icon: "🩸", desc: "Coup de grâce infligeant des dégâts selon les points de combo.", cost: 35, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        1784 => SpellDetailedInfo { name: "Camouflage", icon: "👤", desc: "Vous fond dans les ombres pour passer inaperçu.", cost: 0, power_type: "Énergie", cast_time: 0.0, cooldown: 10.0, range: 0.0, school: Shadow },
        1776 => SpellDetailedInfo { name: "Suriner", icon: "😵", desc: "Incapacite la cible pendant quelques secondes.", cost: 45, power_type: "Énergie", cast_time: 0.0, cooldown: 10.0, range: 5.0, school: Physical },
        2983 => SpellDetailedInfo { name: "Sprint", icon: "💨", desc: "Augmente la vitesse de course de 70% pendant 15 sec.", cost: 0, power_type: "Énergie", cast_time: 0.0, cooldown: 300.0, range: 0.0, school: Physical },
        1766 => SpellDetailedInfo { name: "Coup de pied", icon: "🦶", desc: "Interrompt l'incantation du sort ennemi.", cost: 25, power_type: "Énergie", cast_time: 0.0, cooldown: 10.0, range: 5.0, school: Physical },
        1856 => SpellDetailedInfo { name: "Disparition", icon: "💨", desc: "Permet de disparaître et d'entrer en camouflage en combat.", cost: 0, power_type: "Énergie", cast_time: 0.0, cooldown: 300.0, range: 0.0, school: Shadow },
        5277 => SpellDetailedInfo { name: "Évasion", icon: "🥋", desc: "Augmente les chances d'esquive de 50%.", cost: 0, power_type: "Énergie", cast_time: 0.0, cooldown: 300.0, range: 0.0, school: Physical },
        8676 => SpellDetailedInfo { name: "Embuscade (Rang 1)", icon: "🗡️", desc: "Frappe dévastatrice depuis le camouflage.", cost: 60, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        53 => SpellDetailedInfo { name: "Attaque sournoise (Rang 1)", icon: "🗡️", desc: "Frappe par derrière nécessitant une dague.", cost: 60, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        703 => SpellDetailedInfo { name: "Garrot (Rang 1)", icon: "🩸", desc: "Étrangle la cible depuis le camouflage.", cost: 50, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        6770 => SpellDetailedInfo { name: "Assommer (Rang 1)", icon: "💤", desc: "Endort une cible humanoïde hors-combat.", cost: 35, power_type: "Énergie", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Physical },
        13877 => SpellDetailedInfo { name: "Pique de lame", icon: "⚔️", desc: "Augmente la vitesse d'attaque de 20%.", cost: 25, power_type: "Énergie", cast_time: 0.0, cooldown: 120.0, range: 0.0, school: Physical },
        51722 => SpellDetailedInfo { name: "Danse de l'ombre", icon: "👤", desc: "Permet d'utiliser les compétences de camouflage en combat.", cost: 0, power_type: "Énergie", cast_time: 0.0, cooldown: 60.0, range: 0.0, school: Shadow },
        51690 => SpellDetailedInfo { name: "Série meurtrière", icon: "⚡", desc: "Téléporte autour des ennemis proches en frappant 5 fois.", cost: 0, power_type: "Énergie", cast_time: 0.0, cooldown: 120.0, range: 10.0, school: Physical },

        // --- Prêtre ---
        585 => SpellDetailedInfo { name: "Châtiment (Rang 1)", icon: "☀️", desc: "Châtie l'ennemi avec des dégâts sacrés.", cost: 30, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Holy },
        591 => SpellDetailedInfo { name: "Châtiment (Rang 2)", icon: "☀️", desc: "Châtie l'ennemi avec des dégâts sacrés.", cost: 50, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Holy },
        598 => SpellDetailedInfo { name: "Châtiment (Rang 3)", icon: "☀️", desc: "Châtie l'ennemi avec des dégâts sacrés.", cost: 85, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Holy },
        2050 => SpellDetailedInfo { name: "Soins inférieurs (Rang 1)", icon: "💚", desc: "Soigne les blessures d'un allié ciblé.", cost: 25, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Heal },
        2054 => SpellDetailedInfo { name: "Soins inférieurs (Rang 2)", icon: "💚", desc: "Soigne les blessures d'un allié ciblé.", cost: 45, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Heal },
        2055 => SpellDetailedInfo { name: "Soins inférieurs (Rang 3)", icon: "💚", desc: "Soigne les blessures d'un allié ciblé.", cost: 75, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Heal },
        2060 => SpellDetailedInfo { name: "Soins rapides (Rang 1)", icon: "✨", desc: "Soin rapide sur un allié blessé.", cost: 50, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 40.0, school: Heal },
        2061 => SpellDetailedInfo { name: "Soins rapides (Rang 2)", icon: "✨", desc: "Soin rapide sur un allié blessé.", cost: 80, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 40.0, school: Heal },
        589 => SpellDetailedInfo { name: "Mot de l'ombre: Douleur (Rang 1)", icon: "🟣", desc: "Inflige des dégâts d'ombre périodiques.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Shadow },
        594 => SpellDetailedInfo { name: "Mot de l'ombre: Douleur (Rang 2)", icon: "🟣", desc: "Inflige des dégâts d'ombre périodiques.", cost: 55, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Shadow },
        17 => SpellDetailedInfo { name: "Mot de pouvoir: Bouclier (Rang 1)", icon: "🛡️", desc: "Absorbe les dégâts infligés à la cible.", cost: 45, power_type: "Mana", cast_time: 0.0, cooldown: 4.0, range: 40.0, school: Holy },
        592 => SpellDetailedInfo { name: "Mot de pouvoir: Bouclier (Rang 2)", icon: "🛡️", desc: "Absorbe les dégâts infligés à la cible.", cost: 80, power_type: "Mana", cast_time: 0.0, cooldown: 4.0, range: 40.0, school: Holy },
        1243 => SpellDetailedInfo { name: "Mot de pouvoir: Robustesse (Rang 1)", icon: "✨", desc: "Augmente l'endurance de la cible de manière durable.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Holy },
        1244 => SpellDetailedInfo { name: "Mot de pouvoir: Robustesse (Rang 2)", icon: "✨", desc: "Augmente l'endurance de la cible de manière durable.", cost: 50, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Holy },
        8092 => SpellDetailedInfo { name: "Attaque mentale (Rang 1)", icon: "🧠", desc: "Frappe télépathique infligeant de lourds dégâts d'ombre.", cost: 45, power_type: "Mana", cast_time: 1.5, cooldown: 8.0, range: 30.0, school: Shadow },
        15407 => SpellDetailedInfo { name: "Fouet mental (Rang 1)", icon: "🟣", desc: "Canalise des vrilles d'ombre ralentissant et blessant la cible.", cost: 40, power_type: "Mana", cast_time: 3.0, cooldown: 0.0, range: 20.0, school: Shadow },
        34433 => SpellDetailedInfo { name: "Ombrefiel", icon: "👾", desc: "Invoque une entité d'ombre régénérant le mana.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 300.0, range: 30.0, school: Shadow },
        47540 => SpellDetailedInfo { name: "Pénitence (Rang 1)", icon: "☀️", desc: "Canalise des salves de lumière soignant un allié ou blessant un ennemi.", cost: 40, power_type: "Mana", cast_time: 2.0, cooldown: 8.0, range: 30.0, school: Holy },

        // --- Mage ---
        133 => SpellDetailedInfo { name: "Boule de feu (Rang 1)", icon: "🔥", desc: "Lance une boule de feu enflammée sur la cible.", cost: 40, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 35.0, school: Fire },
        143 => SpellDetailedInfo { name: "Boule de feu (Rang 2)", icon: "🔥", desc: "Lance une boule de feu enflammée sur la cible.", cost: 65, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 35.0, school: Fire },
        145 => SpellDetailedInfo { name: "Boule de feu (Rang 3)", icon: "🔥", desc: "Lance une boule de feu enflammée sur la cible.", cost: 110, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 35.0, school: Fire },
        116 => SpellDetailedInfo { name: "Éclair de givre (Rang 1)", icon: "❄️", desc: "Projette un éclat de glace qui ralentit la cible.", cost: 35, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Frost },
        205 => SpellDetailedInfo { name: "Éclair de givre (Rang 2)", icon: "❄️", desc: "Projette un éclat de glace qui ralentit la cible.", cost: 55, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Frost },
        837 => SpellDetailedInfo { name: "Éclair de givre (Rang 3)", icon: "❄️", desc: "Projette un éclat de glace qui ralentit la cible.", cost: 90, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Frost },
        1459 => SpellDetailedInfo { name: "Intelligence des arcanes (Rang 1)", icon: "🧠", desc: "Augmente l'intelligence de la cible pendant 30 min.", cost: 45, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Arcane },
        1460 => SpellDetailedInfo { name: "Intelligence des arcanes (Rang 2)", icon: "🧠", desc: "Augmente l'intelligence de la cible pendant 30 min.", cost: 90, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Arcane },
        2136 => SpellDetailedInfo { name: "Explosion pyrotechnique (Rang 1)", icon: "💥", desc: "Frappe instantanée de feu infligeant de lourds dégâts.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 35.0, school: Fire },
        122 => SpellDetailedInfo { name: "Nova de givre (Rang 1)", icon: "❄️", desc: "Gèle sur place tous les ennemis proches.", cost: 45, power_type: "Mana", cast_time: 0.0, cooldown: 25.0, range: 10.0, school: Frost },
        865 => SpellDetailedInfo { name: "Nova de givre (Rang 2)", icon: "❄️", desc: "Gèle sur place tous les ennemis proches.", cost: 70, power_type: "Mana", cast_time: 0.0, cooldown: 25.0, range: 10.0, school: Frost },
        1953 => SpellDetailedInfo { name: "Transfert", icon: "✨", desc: "Téléporte le mage 20 mètres en avant.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 15.0, range: 0.0, school: Arcane },
        5504 => SpellDetailedInfo { name: "Invocation d'eau (Rang 1)", icon: "💧", desc: "Invoque de l'eau fraîche régénérant le mana.", cost: 20, power_type: "Mana", cast_time: 3.0, cooldown: 0.0, range: 0.0, school: Arcane },
        5505 => SpellDetailedInfo { name: "Invocation d'eau (Rang 2)", icon: "💧", desc: "Invoque de l'eau fraîche régénérant le mana.", cost: 40, power_type: "Mana", cast_time: 3.0, cooldown: 0.0, range: 0.0, school: Arcane },
        587 => SpellDetailedInfo { name: "Invocation de nourriture (Rang 1)", icon: "🍞", desc: "Invoque du pain frais régénérant les PV.", cost: 20, power_type: "Mana", cast_time: 3.0, cooldown: 0.0, range: 0.0, school: Arcane },
        597 => SpellDetailedInfo { name: "Invocation de nourriture (Rang 2)", icon: "🍞", desc: "Invoque du pain frais régénérant les PV.", cost: 40, power_type: "Mana", cast_time: 3.0, cooldown: 0.0, range: 0.0, school: Arcane },
        118 => SpellDetailedInfo { name: "Polymorphisme (Rang 1)", icon: "🐑", desc: "Transforme la cible en mouton inoffensif.", cost: 45, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Arcane },
        120 => SpellDetailedInfo { name: "Cône de froid (Rang 1)", icon: "❄️", desc: "Projette un souffle glacial ralentissant les ennemis.", cost: 50, power_type: "Mana", cast_time: 0.0, cooldown: 10.0, range: 10.0, school: Frost },
        2120 => SpellDetailedInfo { name: "Choc de flammes (Rang 1)", icon: "🔥", desc: "Fait surgir une nappe de flammes au sol.", cost: 60, power_type: "Mana", cast_time: 2.0, cooldown: 0.0, range: 30.0, school: Fire },
        44425 => SpellDetailedInfo { name: "Barrage des arcanes (Rang 1)", icon: "✨", desc: "Projette plusieurs missiles arcaniques instantanés.", cost: 45, power_type: "Mana", cast_time: 0.0, cooldown: 3.0, range: 30.0, school: Arcane },

        // --- Démoniste ---
        686 => SpellDetailedInfo { name: "Trait de l'ombre (Rang 1)", icon: "🔮", desc: "Projette une décharge d'énergie ténébreuse.", cost: 35, power_type: "Mana", cast_time: 2.2, cooldown: 0.0, range: 30.0, school: Shadow },
        695 => SpellDetailedInfo { name: "Trait de l'ombre (Rang 2)", icon: "🔮", desc: "Projette une décharge d'énergie ténébreuse.", cost: 60, power_type: "Mana", cast_time: 2.2, cooldown: 0.0, range: 30.0, school: Shadow },
        172 => SpellDetailedInfo { name: "Corruption (Rang 1)", icon: "☣️", desc: "Corrompt la cible, infligeant des dégâts d'ombre dans la durée.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Shadow },
        6222 => SpellDetailedInfo { name: "Corruption (Rang 2)", icon: "☣️", desc: "Corrompt la cible, infligeant des dégâts d'ombre dans la durée.", cost: 50, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Shadow },
        687 => SpellDetailedInfo { name: "Peau de démon (Rang 1)", icon: "🛡️", desc: "Augmente l'armure et la régénération de vie.", cost: 20, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Shadow },
        696 => SpellDetailedInfo { name: "Peau de démon (Rang 2)", icon: "🛡️", desc: "Augmente l'armure et la régénération de vie.", cost: 40, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Shadow },
        688 => SpellDetailedInfo { name: "Invocation de diablotin", icon: "😈", desc: "Invoque un diablotin loyal pour vous assister.", cost: 50, power_type: "Mana", cast_time: 6.0, cooldown: 0.0, range: 0.0, school: Shadow },
        697 => SpellDetailedInfo { name: "Invocation de marcheur du Vide", icon: "🌌", desc: "Invoque un Marcheur du Vide tank.", cost: 60, power_type: "Mana", cast_time: 6.0, cooldown: 0.0, range: 0.0, school: Shadow },
        712 => SpellDetailedInfo { name: "Invocation de succube", icon: "💃", desc: "Invoque une succube séductrice.", cost: 60, power_type: "Mana", cast_time: 6.0, cooldown: 0.0, range: 0.0, school: Shadow },
        691 => SpellDetailedInfo { name: "Invocation de chasseur corrompu", icon: "🐕", desc: "Invoque un chasseur corrompu anti-magie.", cost: 60, power_type: "Mana", cast_time: 6.0, cooldown: 0.0, range: 0.0, school: Shadow },
        980 => SpellDetailedInfo { name: "Malédiction d'agonie (Rang 1)", icon: "💀", desc: "Maudit la cible, infligeant des tourments croissants.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Shadow },
        1014 => SpellDetailedInfo { name: "Malédiction d'agonie (Rang 2)", icon: "💀", desc: "Maudit la cible, infligeant des tourments croissants.", cost: 45, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Shadow },
        689 => SpellDetailedInfo { name: "Drain de vie (Rang 1)", icon: "🩸", desc: "Siphonne l'énergie vitale de la cible pour vous soigner.", cost: 40, power_type: "Mana", cast_time: 3.0, cooldown: 0.0, range: 30.0, school: Shadow },
        699 => SpellDetailedInfo { name: "Drain de vie (Rang 2)", icon: "🩸", desc: "Siphonne l'énergie vitale de la cible pour vous soigner.", cost: 70, power_type: "Mana", cast_time: 3.0, cooldown: 0.0, range: 30.0, school: Shadow },
        1454 => SpellDetailedInfo { name: "Connexion (Rang 1)", icon: "🩸", desc: "Convertit des points de vie en points de mana.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Shadow },

        // --- Chaman ---
        403 => SpellDetailedInfo { name: "Éclair (Rang 1)", icon: "⚡", desc: "Projette un éclair foudroyant sur l'ennemi.", cost: 30, power_type: "Mana", cast_time: 2.0, cooldown: 0.0, range: 30.0, school: Nature },
        529 => SpellDetailedInfo { name: "Éclair (Rang 2)", icon: "⚡", desc: "Projette un éclair foudroyant sur l'ennemi.", cost: 50, power_type: "Mana", cast_time: 2.0, cooldown: 0.0, range: 30.0, school: Nature },
        421 => SpellDetailedInfo { name: "Chaîne d'éclairs (Rang 1)", icon: "🌩️", desc: "Projette un éclair qui saute sur jusqu'à 3 cibles proches.", cost: 65, power_type: "Mana", cast_time: 2.5, cooldown: 6.0, range: 30.0, school: Nature },
        930 => SpellDetailedInfo { name: "Chaîne d'éclairs (Rang 2)", icon: "🌩️", desc: "Projette un éclair qui saute sur jusqu'à 3 cibles proches.", cost: 95, power_type: "Mana", cast_time: 2.5, cooldown: 6.0, range: 30.0, school: Nature },
        331 => SpellDetailedInfo { name: "Vague de soins (Rang 1)", icon: "🌊", desc: "Invoque les eaux régénératrices pour soigner.", cost: 35, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Heal },
        332 => SpellDetailedInfo { name: "Vague de soins (Rang 2)", icon: "🌊", desc: "Invoque les eaux régénératrices pour soigner.", cost: 60, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Heal },
        8042 => SpellDetailedInfo { name: "Horion de terre (Rang 1)", icon: "🌍", desc: "Choc tellurique instantané qui interrompt les sorts.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 6.0, range: 20.0, school: Nature },
        8017 => SpellDetailedInfo { name: "Arme croque-roc (Rang 1)", icon: "🪨", desc: "Imprègne votre arme pour augmenter la puissance d'attaque.", cost: 15, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Nature },
        8071 => SpellDetailedInfo { name: "Totem de peau de pierre (Rang 1)", icon: "🗿", desc: "Plante un totem réduisant les dégâts reçus.", cost: 20, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Nature },
        3599 => SpellDetailedInfo { name: "Totem incendiaire (Rang 1)", icon: "🔥", desc: "Plante un totem crachant des boules de feu sur l'ennemi.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Fire },


        // --- Druide ---
        5176 => SpellDetailedInfo { name: "Colère (Rang 1)", icon: "🍃", desc: "Projette l'énergie de la nature sur la cible.", cost: 25, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Nature },
        5177 => SpellDetailedInfo { name: "Colère (Rang 2)", icon: "🍃", desc: "Projette l'énergie de la nature sur la cible.", cost: 45, power_type: "Mana", cast_time: 1.5, cooldown: 0.0, range: 30.0, school: Nature },
        774 => SpellDetailedInfo { name: "Récupération (Rang 1)", icon: "🌱", desc: "Soigne la cible périodiquement avec la nature.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 40.0, school: Heal },
        1058 => SpellDetailedInfo { name: "Récupération (Rang 2)", icon: "🌱", desc: "Soigne la cible périodiquement avec la nature.", cost: 55, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 40.0, school: Heal },
        5185 => SpellDetailedInfo { name: "Toucher guérisseur (Rang 1)", icon: "💚", desc: "Grand soin direct restaurant les points de vie.", cost: 25, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Heal },
        5186 => SpellDetailedInfo { name: "Toucher guérisseur (Rang 2)", icon: "💚", desc: "Grand soin direct restaurant les points de vie.", cost: 45, power_type: "Mana", cast_time: 2.5, cooldown: 0.0, range: 40.0, school: Heal },
        8921 => SpellDetailedInfo { name: "Éclat lunaire (Rang 1)", icon: "🌙", desc: "Frappe la cible avec un faisceau de lumière lunaire.", cost: 35, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Arcane },
        8924 => SpellDetailedInfo { name: "Éclat lunaire (Rang 2)", icon: "🌙", desc: "Frappe la cible avec un faisceau de lumière lunaire.", cost: 60, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Arcane },
        1126 => SpellDetailedInfo { name: "Marque du fauve (Rang 1)", icon: "🐾", desc: "Augmente l'armure, les caractéristiques et les résistances.", cost: 30, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Nature },
        467 => SpellDetailedInfo { name: "Épines (Rang 1)", icon: "🌵", desc: "Renvoie des dégâts de nature à chaque coup reçu.", cost: 25, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Nature },
        5487 => SpellDetailedInfo { name: "Forme d'ours", icon: "🐻", desc: "Transforme en ours, augmentant l'armure et l'endurance.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 1.0, range: 0.0, school: Physical },
        768 => SpellDetailedInfo { name: "Forme de félin", icon: "🐱", desc: "Transforme en félin agile pour attaquer furtivement.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 1.0, range: 0.0, school: Physical },

        // --- Chevalier de la mort ---
        45477 => SpellDetailedInfo { name: "Toucher de glace (Rang 1)", icon: "❄️", desc: "Projette un souffle glacial et applique la fièvre de givre.", cost: 1, power_type: "Rune", cast_time: 0.0, cooldown: 0.0, range: 30.0, school: Frost },
        45462 => SpellDetailedInfo { name: "Frappe de peste", icon: "☣️", desc: "Frappe vicieuse appliquant la peste de sang.", cost: 1, power_type: "Rune", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Shadow },
        49998 => SpellDetailedInfo { name: "Frappe de mort (Rang 1)", icon: "💀", desc: "Frappe mortelle soignant le chevalier de la mort.", cost: 2, power_type: "Rune", cast_time: 0.0, cooldown: 0.0, range: 5.0, school: Shadow },
        47528 => SpellDetailedInfo { name: "Gel de l'esprit", icon: "🧊", desc: "Interrompt l'incantation du sort ennemi.", cost: 20, power_type: "Puissance runique", cast_time: 0.0, cooldown: 10.0, range: 5.0, school: Frost },
        49576 => SpellDetailedInfo { name: "Poigne de la mort", icon: "⛓️", desc: "Attire violemment la cible vers vous.", cost: 0, power_type: "Puissance runique", cast_time: 0.0, cooldown: 35.0, range: 30.0, school: Shadow },

        // --- Objets & Téléportations ---
        8690 => SpellDetailedInfo { name: "Pierre de foyer", icon: "🏠", desc: "Vous téléporte vers l'auberge à laquelle vous êtes lié.", cost: 0, power_type: "Mana", cast_time: 10.0, cooldown: 900.0, range: 0.0, school: Arcane },
        3561 => SpellDetailedInfo { name: "Téléportation : Hurlevent", icon: "🌀", desc: "Téléporte le lanceur de sorts vers Hurlevent.", cost: 30, power_type: "Mana", cast_time: 10.0, cooldown: 0.0, range: 0.0, school: Arcane },
        3562 => SpellDetailedInfo { name: "Téléportation : Forgefer", icon: "🌀", desc: "Téléporte le lanceur de sorts vers Forgefer.", cost: 30, power_type: "Mana", cast_time: 10.0, cooldown: 0.0, range: 0.0, school: Arcane },
        3567 => SpellDetailedInfo { name: "Téléportation : Darnassus", icon: "🌀", desc: "Téléporte le lanceur de sorts vers Darnassus.", cost: 30, power_type: "Mana", cast_time: 10.0, cooldown: 0.0, range: 0.0, school: Arcane },
        3563 => SpellDetailedInfo { name: "Téléportation : Orgrimmar", icon: "🌀", desc: "Téléporte le lanceur de sorts vers Orgrimmar.", cost: 30, power_type: "Mana", cast_time: 10.0, cooldown: 0.0, range: 0.0, school: Arcane },
        3565 => SpellDetailedInfo { name: "Téléportation : Fossoyeuse", icon: "🌀", desc: "Téléporte le lanceur de sorts vers Fossoyeuse.", cost: 30, power_type: "Mana", cast_time: 10.0, cooldown: 0.0, range: 0.0, school: Arcane },
        3566 => SpellDetailedInfo { name: "Téléportation : Les Pitons-du-Tonnerre", icon: "🌀", desc: "Téléporte le lanceur de sorts vers Les Pitons-du-Tonnerre.", cost: 30, power_type: "Mana", cast_time: 10.0, cooldown: 0.0, range: 0.0, school: Arcane },

        // --- Métiers / Général ---
        2575 => SpellDetailedInfo { name: "Minage (Apprenti)", icon: "⛏️", desc: "Permet de prospecter et d'extraire les filons de minerai.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        2576 => SpellDetailedInfo { name: "Minage (Compagnon)", icon: "⛏️", desc: "Permet d'extraire les filons jusqu'au niveau 150.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        3564 => SpellDetailedInfo { name: "Minage (Expert)", icon: "⛏️", desc: "Permet d'extraire les filons jusqu'au niveau 225.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        10248 => SpellDetailedInfo { name: "Minage (Artisan)", icon: "⛏️", desc: "Permet d'extraire les filons jusqu'au niveau 300.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        29354 => SpellDetailedInfo { name: "Minage (Maître)", icon: "⛏️", desc: "Permet d'extraire les filons jusqu'au niveau 375.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        50310 => SpellDetailedInfo { name: "Minage (Grand maître)", icon: "⛏️", desc: "Permet d'extraire les filons jusqu'au niveau 450.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        2366 => SpellDetailedInfo { name: "Herboristerie (Apprenti)", icon: "🌿", desc: "Permet de cueillir des plantes et herbes médicinales.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        8613 => SpellDetailedInfo { name: "Dépeçage (Apprenti)", icon: "🔪", desc: "Permet de récupérer les peaux sur les bêtes mortes.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        2018 => SpellDetailedInfo { name: "Forge (Apprenti)", icon: "🔨", desc: "Permet de forger des armures et armes en plaques et mailles.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        2259 => SpellDetailedInfo { name: "Alchimie (Apprenti)", icon: "🧪", desc: "Permet de concocter des potions et élixirs puissants.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        7620 => SpellDetailedInfo { name: "Pêche (Apprenti)", icon: "🎣", desc: "Permet de pêcher dans les cours d'eau, lacs et mers.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        2550 => SpellDetailedInfo { name: "Cuisine (Apprenti)", icon: "🍲", desc: "Permet de préparer de délicieux repas fortifiants.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
        3273 => SpellDetailedInfo { name: "Premiers soins (Apprenti)", icon: "🩹", desc: "Permet de fabriquer et d'appliquer des bandages.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },

        _ => SpellDetailedInfo { name: "Sortilège", icon: "✨", desc: "Sortilège ou compétence de personnage.", cost: 0, power_type: "Mana", cast_time: 0.0, cooldown: 0.0, range: 0.0, school: Physical },
    }
}

/// Base de données des métadonnées des sorts pour l'affichage (nom, icône, description, coût mana)
pub fn spell_info(spell_id: u32) -> (&'static str, &'static str, &'static str, u32) {
    let d = spell_detailed_info(spell_id);
    (d.name, d.icon, d.desc, d.cost)
}


/// TSK-307 -- Nombre d'emplacements par barre d'action (comme le WoW d'origine).
pub const ACTION_BAR_SLOTS: usize = 12;

/// TSK-307 -- État d'une barre d'action modulaire : sa position et le
/// nombre de cases par ligne (largeur) sont réglables indépendamment pour
/// chaque barre, plusieurs barres pouvant être empilées comme dans le WoW
/// d'origine.
#[derive(Clone)]
pub struct ActionBarState {
    pub slots: [Option<ActionSlot>; ACTION_BAR_SLOTS],
    /// Cases par ligne (1..=ACTION_BAR_SLOTS) ; détermine la largeur de la
    /// barre et le nombre de lignes affichées (`ACTION_BAR_SLOTS / columns`).
    pub columns: usize,
}

impl Default for ActionBarState {
    fn default() -> Self {
        Self {
            slots: [None; ACTION_BAR_SLOTS],
            columns: ACTION_BAR_SLOTS,
        }
    }
}

/// Spécialisations par classe pour les onglets du Grimoire (WotLK 3.3.5a) (TSK-423)
pub fn class_specializations(class: u8) -> [&'static str; 3] {
    match class {
        1 => ["Armes", "Fureur", "Protection"],
        2 => ["Sacré", "Protection", "Vindicte"],
        3 => ["Maîtrise des bêtes", "Précision", "Survie"],
        4 => ["Assassinat", "Combat", "Finesse"],
        5 => ["Discipline", "Sacré", "Ombre"],
        6 => ["Sang", "Givre", "Impie"],
        7 => ["Éléments", "Amélioration", "Restauration"],
        8 => ["Arcanes", "Feu", "Givre"],
        9 => ["Affliction", "Démonologie", "Destruction"],
        11 => ["Équilibre", "Combat farouche", "Restauration"],
        _ => ["Spécialisation 1", "Spécialisation 2", "Spécialisation 3"],
    }
}

/// Résout l'index d'onglet du Grimoire pour un sort donné (0=Général, 1=Spé1, 2=Spé2, 3=Spé3) (TSK-423)
pub fn spell_spec_index(spell_id: u32, class: u8) -> usize {
    match (class, spell_id) {
        // Général
        (_, 6603) | (_, 75) | (_, 20580) | (_, 818) | (_, 2018) | (_, 20572) | (_, 20577) => 0,

        // Guerrier (1)
        (1, 78 | 284 | 285 | 1608 | 772 | 6546 | 6547 | 100 | 6178 | 11578 | 7384 | 7887 | 1715 | 7372 | 7373 | 845 | 7369 | 12294 | 12328 | 46924) => 1, // Armes
        (1, 6673 | 5242 | 6192 | 1161 | 6190 | 1680 | 23881 | 18499 | 2687 | 5308 | 20658 | 20662 | 34428 | 469 | 20252) => 2, // Fureur
        (1, 2565 | 676 | 7386 | 7405 | 8380 | 355 | 6552 | 71 | 2457 | 2458 | 6572 | 6574 | 871 | 12975 | 12809 | 23920 | 3411 | 46968) => 3, // Protection

        // Paladin (2)
        (2, 635 | 639 | 647 | 19750 | 19742 | 633 | 498 | 642 | 20164) => 1, // Sacré
        (2, 20154 | 20287 | 19740 | 20217 | 853 | 5588 | 31935) => 2, // Protection
        (2, 20271 | 20165 | 24275 | 53385) => 3, // Vindicte

        // Chasseur (3)
        (3, 13165 | 5118 | 13163 | 19574 | 982 | 883 | 1515) => 1, // Bêtes
        (3, 19434 | 2643 | 3044 | 19801 | 34490 | 53209) => 2, // Précision
        (3, 2973 | 14260 | 1978 | 13549 | 1499 | 13813 | 19263 | 53301) => 3, // Survie

        // Voleur (4)
        (4, 2098 | 8676 | 703 | 1329 | 14177 | 51662) => 1, // Assassinat
        (4, 1752 | 2983 | 1766 | 5277 | 13750 | 13877 | 51690) => 2, // Combat
        (4, 1784 | 1776 | 1833 | 8647 | 2094 | 1856 | 14185 | 36554) => 3, // Finesse

        // Prêtre (5)
        (5, 17 | 1243 | 14751 | 33206 | 47540) => 1, // Discipline
        (5, 2050 | 2054 | 139 | 596 | 724 | 47788) => 2, // Sacré
        (5, 585 | 589 | 8092 | 8122 | 15407 | 15286 | 15473 | 34914 | 47585) => 3, // Ombre

        // Chevalier de la Mort (6)
        (6, 49998 | 45902 | 49028 | 49016) => 1, // Sang
        (6, 45477 | 49143 | 49184 | 48792 | 51271) => 2, // Givre
        (6, 45462 | 49938 | 55090 | 49206 | 46584 | 49576) => 3, // Impie

        // Chaman (7)
        (7, 403 | 529 | 421 | 8042 | 8056 | 324 | 51490) => 1, // Éléments
        (7, 8017 | 8024 | 8033 | 8512 | 17364 | 60103 | 51533) => 2, // Amélioration
        (7, 331 | 8004 | 1064 | 974 | 16188 | 61295) => 3, // Restauration

        // Mage (8)
        (8, 1459 | 5143 | 1953 | 2139 | 12051 | 12042 | 30451 | 44425) => 1, // Arcanes
        (8, 133 | 2136 | 2120 | 11113 | 11366 | 11129 | 44457) => 2, // Feu
        (8, 116 | 122 | 120 | 11426 | 12472 | 31687 | 44572) => 3, // Givre

        // Démoniste (9)
        (9, 172 | 980 | 689 | 1454 | 18223 | 30108 | 48181) => 1, // Affliction
        (9, 687 | 697 | 688 | 712 | 691 | 18708 | 47241) => 2, // Démonologie
        (9, 686 | 348 | 17962 | 17877 | 50796) => 3, // Destruction

        // Druide (11)
        (11, 5176 | 8921 | 1126 | 467 | 339 | 24858 | 48505 | 53201) => 1, // Équilibre
        (11, 5487 | 768 | 1079 | 5221 | 6807 | 33878 | 50334) => 2, // Combat farouche
        (11, 5185 | 774 | 8936 | 740 | 18562 | 33891 | 48438) => 3, // Restauration

        _ => 0, // Les sorts non classés / raciaux / compétences vont par défaut dans l'onglet Général (0)
    }
}

/// État du Grimoire du joueur (sorts connus et barres de raccourcis)
#[derive(Resource)]
pub struct Spellbook {
    pub open: bool,
    pub known_spells: Vec<u32>,
    /// Barres d'action modulaires ; `bars[0]` reste liée aux raccourcis
    /// clavier `Action::ActionBar1..10` (compatibilité avec le binding
    /// existant, cf. `spell_input_system`).
    pub bars: Vec<ActionBarState>,
    pub class_initialized: Option<u8>,
    /// TSK-566 : vrai dès que `SMSG_ACTION_BUTTONS` a garni la barre. Les
    /// raccourcis de classe codés en dur ne doivent alors plus rien écraser.
    pub server_buttons_received: bool,
    /// TSK-794 : cases au-dela de la page 1 (numeros absolus 13..=120 : pages 2 a 6
    /// de la barre principale, puis barres laterales et basses). Une case = un
    /// numero de bouton serveur + 1.
    pub cases_hautes: std::collections::HashMap<u32, ActionSlot>,
    pub active_tab: usize,
    pub current_page: usize,
    pub search_query: String,
}

impl Default for Spellbook {
    fn default() -> Self {
        Self {
            open: false,
            known_spells: Vec::new(),
            bars: vec![ActionBarState::default()],
            class_initialized: None,
            server_buttons_received: false,
            cases_hautes: std::collections::HashMap::new(),
            active_tab: 0,
            current_page: 0,
            search_query: String::new(),
        }
    }
}

/// TSK-384 / TSK-403 : Initialisation réaliste et robuste des barres d'action selon la classe du personnage
pub fn init_default_class_spells(spellbook: &mut Spellbook, class: u8) {
    if class == 0 {
        return;
    }
    // TSK-566 : la barre du serveur fait autorité. Sans cette garde, ce repli
    // était réappliqué à chaque frame par `sync_native_hud_system` et replaçait
    // des sorts que le personnage ne connaît pas (p. ex. Éclat lunaire sur un
    // druide niveau 2), que le serveur refusait ensuite silencieusement.
    if spellbook.server_buttons_received {
        return;
    }
    if spellbook.bars.is_empty() {
        spellbook.bars.push(ActionBarState::default());
    }

    // Vérifier si les slots 1..4 sont vides
    let slots_1_to_3_empty = spellbook.bars[0].slots[1..4.min(ACTION_BAR_SLOTS)].iter().all(|s| s.is_none());

    // Si déjà initialisé et que les slots de classe ne sont pas tous vides, rien à faire
    if spellbook.class_initialized == Some(class) && !slots_1_to_3_empty {
        return;
    }

    let default_spells: Vec<u32> = match class {
        1 => vec![6603, 78, 772, 6673],         // Guerrier : Attaque auto, Frappe héroïque, Pourfendre, Cri de guerre
        2 => vec![6603, 20154, 635, 19740],      // Paladin : Attaque auto, Sceau de piété, Lumière sacrée, Bénédiction de puissance
        3 => vec![75, 2973, 1978, 13165],        // Chasseur : Tir auto, Attaque du raptor, Morsure de serpent, Aspect du singe
        4 => vec![6603, 1752, 2098, 1784],       // Voleur : Attaque auto, Attaque pernicieuse, Éviscération, Camouflage
        5 => vec![6603, 585, 2050, 17],          // Prêtre : Attaque auto, Châtiment, Soins inférieurs, Mot de pouvoir : Bouclier
        6 => vec![6603, 45477, 45462, 49998],    // Chevalier de la Mort : Attaque auto, Toucher de glace, Frappe de peste, Frappe de mort
        7 => vec![6603, 403, 331, 8017],         // Chaman : Attaque auto, Éclair, Vague de soins, Arme croque-roc
        8 => vec![6603, 133, 116, 1459],         // Mage : Attaque auto, Boule de feu, Éclair de givre, Intelligence des arcanes
        9 => vec![6603, 686, 172, 687],          // Démoniste : Attaque auto, Trait de l'ombre, Corruption, Peau de démon
        11 => vec![6603, 5176, 5185, 8921],      // Druide : Attaque auto, Colère, Toucher guérisseur, Éclat lunaire
        _ => vec![6603],
    };

    for (i, &spell_id) in default_spells.iter().enumerate().take(ACTION_BAR_SLOTS) {
        spellbook.bars[0].slots[i] = Some(ActionSlot::Spell(spell_id));
        if !spellbook.known_spells.contains(&spell_id) {
            spellbook.known_spells.push(spell_id);
        }
    }
    spellbook.class_initialized = Some(class);
}

impl Spellbook {
    pub fn add_spell(&mut self, spell_id: u32) {
        if !self.known_spells.contains(&spell_id) {
            self.known_spells.push(spell_id);
        }
    }

    /// TSK-566 : garnit la barre principale avec le contenu envoyé par le
    /// serveur (`SMSG_ACTION_BUTTONS`). Seuls les sorts sont posés : un bouton
    /// d'objet ne transporte que l'entrée d'objet, pas la position en sac dont
    /// `ActionSlot::Item` a besoin, et les macros n'ont pas d'équivalent client.
    ///
    /// Une liste vide est ignorée : elle est indiscernable d'un échec de
    /// lecture, et WoWee prend la même précaution de ne jamais effacer un repli
    /// existant sur un slot nul.
    pub fn apply_server_action_buttons(
        &mut self,
        buttons: &[(u8, quest3d_net::world::spell::ActionButton)],
    ) -> usize {
        if buttons.is_empty() {
            return 0;
        }
        if self.bars.is_empty() {
            self.bars.push(ActionBarState::default());
        }
        self.bars[0].slots.fill(None);
        self.cases_hautes.clear();
        let mut applied = 0;
        for &(slot, action) in buttons {
            let index = slot as usize;
            // Objets des cases hautes (pages 2 a 6, barres laterales) : ils n'etaient pas gardes, la case
            // gardait donc une icone d'un autre jour ou restait vide (TSK-831).
            if let quest3d_net::world::spell::ActionButton::Item(entry) = action {
                if index >= ACTION_BAR_SLOTS {
                    self.cases_hautes.insert(slot as u32 + 1, ActionSlot::Item { bag: 0, slot: 0, guid: 0, entry });
                    applied += 1;
                }
                continue;
            }
            if let quest3d_net::world::spell::ActionButton::Spell(spell_id) = action {
                if index < ACTION_BAR_SLOTS {
                    self.bars[0].slots[index] = Some(ActionSlot::Spell(spell_id));
                } else {
                    self.cases_hautes.insert(slot as u32 + 1, ActionSlot::Spell(spell_id));
                }
                self.add_spell(spell_id);
                applied += 1;
            }
        }
        self.server_buttons_received = true;
        applied
    }

    pub fn learn_spell(&mut self, spell_id: u32) {
        if !self.known_spells.contains(&spell_id) {
            self.known_spells.push(spell_id);
            self.add_to_first_free_slot(ActionSlot::Spell(spell_id));
        }
    }

    pub fn remove_spell(&mut self, spell_id: u32) {
        self.known_spells.retain(|&id| id != spell_id);
        for bar in &mut self.bars {
            for slot in &mut bar.slots {
                if *slot == Some(ActionSlot::Spell(spell_id)) {
                    *slot = None;
                }
            }
        }
    }

    pub fn add_to_first_free_slot(&mut self, action: ActionSlot) {
        for bar in &mut self.bars {
            for slot in &mut bar.slots {
                if slot.is_none() {
                    *slot = Some(action);
                    return;
                }
            }
        }
    }

    pub fn is_on_any_bar(&self, spell_id: u32) -> bool {
        self.bars
            .iter()
            .any(|bar| bar.slots.contains(&Some(ActionSlot::Spell(spell_id))))
    }
}

/// État de la fenêtre d'entraîneur de classe/métiers
#[derive(Resource, Default)]
pub struct TrainerWindowState {
    pub open: bool,
    pub data: Option<quest3d_net::world::TrainerList>,
    /// TSK-1421 : la liste entiere, sorts deja connus compris (filtre « deja appris » du FrameXML).
    pub complete: Option<quest3d_net::world::TrainerList>,
}

/// Exécute l'action d'un slot (lancement de sort ou utilisation d'objet)
#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
pub fn execute_action_slot(
    action: ActionSlot,
    target: &CurrentTarget,
    status: &WorldStatusRes,
    world_conn: &WorldConnection,
    auto_attacking: Option<&mut crate::combat_target::AutoAttacking>,
    combat_log: Option<&mut crate::net_entities::CombatLog>,
    name_cache: Option<&NameCache>,
    spell_rush: Option<&mut ActiveSpellRush>,
    avatar_tf: Option<&mut Transform>,
    ground: Option<&mut crate::spell_mechanics::GroundTargetingState>,
    casting: Option<&mut crate::spell_mechanics::PlayerCastingState>,
    shapeshift: Option<&mut crate::spell_mechanics::PlayerShapeshiftState>,
    mount: Option<&mut crate::spell_mechanics::PlayerMountState>,
    cc: Option<&mut crate::spell_mechanics::PlayerCrowdControlState>,
    cooldowns: Option<&mut crate::spell_mechanics::SpellCooldowns>,
    totems: Option<&mut crate::spell_mechanics::LocalTotemsState>,
    auras: Option<&mut crate::auras::PlayerAuras>,
) {
    match action {
        ActionSlot::Spell(spell_id) => cast_spell(
            spell_id,
            target,
            status,
            world_conn,
            auto_attacking,
            combat_log,
            name_cache,
            spell_rush,
            avatar_tf,
            ground,
            casting,
            shapeshift,
            mount,
            cc,
            cooldowns,
            totems,
            auras,
        ),
        ActionSlot::Item { bag, slot, guid, entry } => {
            if guid == 0 {
                // TSK-591 : position inconnue (`placee` n'a pas trouve l'objet) : (0, 0) serait refuse par le serveur.
                info!("TSK-591: objet {entry} de la barre absent des sacs, rien envoye");
                return;
            }
            let spell_id = name_cache.map_or(0, |n| n.sort_d_utilisation(entry));
            use_item(bag, slot, guid, spell_id, world_conn);
            if entry == 6948 {
                if let Some(c) = casting {
                    c.is_casting = true;
                    c.spell_id = 8690;
                    c.spell_name = "Pierre de foyer".to_string();
                    c.cast_time = 10.0;
                    c.elapsed = 0.0;
                    c.interruptible_on_move = true;
                    c.start_pos = avatar_tf.as_ref().map(|t| t.translation).unwrap_or(Vec3::ZERO);
                    c.is_hearthstone = true;
                    c.is_group_portal = false;
                    info!("TSK-382: Utilisation de la Pierre de foyer (barre d'action) -> Cast 10s");
                }
            }
        }
    }
}

/// Envoie la commande d'utilisation d'un objet au serveur
fn use_item(
    bag: u8,
    slot: u8,
    item_guid: u64,
    spell_id: u32,
    world_conn: &WorldConnection,
) {
    let Ok(guard) = world_conn.handle.lock() else { return };
    let Some(handle) = guard.as_ref() else { return };

    let _ = handle.commands_tx.send(WorldCommand::UseItem {
        bag,
        slot,
        item_guid,
        spell_id,
    });
    info!("TSK-203: Utilisation d'objet (CMSG_USE_ITEM) bag={bag} slot={slot} guid=0x{item_guid:X}");
}

/// Envoie la commande d'incantation de sort au serveur et enclenche l'archétype générique (TSK-280)
#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
pub fn cast_spell(
    spell_id: u32,
    target: &CurrentTarget,
    status: &WorldStatusRes,
    world_conn: &WorldConnection,
    auto_attacking: Option<&mut crate::combat_target::AutoAttacking>,
    combat_log: Option<&mut crate::net_entities::CombatLog>,
    name_cache: Option<&NameCache>,
    spell_rush: Option<&mut ActiveSpellRush>,
    avatar_tf: Option<&mut Transform>,
    ground: Option<&mut crate::spell_mechanics::GroundTargetingState>,
    casting: Option<&mut crate::spell_mechanics::PlayerCastingState>,
    shapeshift: Option<&mut crate::spell_mechanics::PlayerShapeshiftState>,
    mount: Option<&mut crate::spell_mechanics::PlayerMountState>,
    cc: Option<&mut crate::spell_mechanics::PlayerCrowdControlState>,
    cooldowns: Option<&mut crate::spell_mechanics::SpellCooldowns>,
    totems: Option<&mut crate::spell_mechanics::LocalTotemsState>,
    auras: Option<&mut crate::auras::PlayerAuras>,
) {
    crate::spell_mechanics::execute_spell_cast(
        spell_id,
        target,
        status,
        world_conn,
        auto_attacking,
        combat_log,
        name_cache,
        spell_rush,
        avatar_tf,
        ground,
        casting,
        shapeshift,
        mount,
        cc,
        cooldowns,
        totems,
        auras,
    );
}

/// TSK-280 / TSK-384 / TSK-411 : Contexte de ressources groupées pour l'incantation, barre d'actions et grimoire
#[derive(bevy::ecs::system::SystemParam)]
#[allow(dead_code)]
pub struct SpellCastContext<'w, 's> {
    pub target: Res<'w, CurrentTarget>,
    pub status: Res<'w, WorldStatusRes>,
    pub world_conn: Res<'w, WorldConnection>,
    pub auto_attacking: ResMut<'w, crate::combat_target::AutoAttacking>,
    pub combat_log: ResMut<'w, crate::net_entities::CombatLog>,
    pub name_cache: Res<'w, NameCache>,
    pub spell_rush: ResMut<'w, ActiveSpellRush>,
    pub avatar_q: Query<'w, 's, &'static mut Transform, With<Avatar>>,
    pub remote_q: Query<'w, 's, (&'static crate::net_entities::RemoteEntity, &'static Transform), Without<Avatar>>,
    pub ground_targeting: Option<ResMut<'w, crate::spell_mechanics::GroundTargetingState>>,
    pub player_casting: Option<ResMut<'w, crate::spell_mechanics::PlayerCastingState>>,
    pub shapeshift: Option<ResMut<'w, crate::spell_mechanics::PlayerShapeshiftState>>,
    pub mount: Option<ResMut<'w, crate::spell_mechanics::PlayerMountState>>,
    pub cc: Option<ResMut<'w, crate::spell_mechanics::PlayerCrowdControlState>>,
    pub cooldowns: ResMut<'w, crate::spell_mechanics::SpellCooldowns>,
    pub totems: Option<ResMut<'w, crate::spell_mechanics::LocalTotemsState>>,
    pub player_auras: Option<ResMut<'w, crate::auras::PlayerAuras>>,
    pub appearance: Res<'w, crate::net_movement::LocalPlayerAppearance>,
    pub stats: Res<'w, crate::net_entities::PlayerStats>,
    pub time: Res<'w, Time>,
}

/// Système de raccourcis pour ouvrir le grimoire et lancer les sorts de la barre d'action
pub fn spell_input_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut spellbook: ResMut<Spellbook>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    ui_registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    mut ctx: SpellCastContext,
) {
    if action_just_pressed(&bindings, &keys, Action::ToggleSpellbook) {
        // TSK-444 : en mode Lua, la touche passe par le client, qui choisit
        // l'onglet et referme les panneaux concurrents.
        let grimoire_lua = ui_registry
            .as_ref()
            .is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Spellbook));
        if grimoire_lua {
            if let Some(engine) = lua_runtime.as_ref().and_then(|r| r.0.read().ok()) {
                if let Err(e) = engine.lua.load("if ToggleSpellBook then ToggleSpellBook(BOOKTYPE_SPELL) end").exec() {
                    warn!("[spell_ui] ToggleSpellBook en echec : {e}");
                }
            }
        } else {
            spellbook.open = !spellbook.open;
        }
    }

    let mut avatar_tf = ctx.avatar_q.single_mut().ok();

    let action_keys = [
        Action::ActionBar1,
        Action::ActionBar2,
        Action::ActionBar3,
        Action::ActionBar4,
        Action::ActionBar5,
        Action::ActionBar6,
        Action::ActionBar7,
        Action::ActionBar8,
        Action::ActionBar9,
        Action::ActionBar10,
    ];

    for (i, action) in action_keys.iter().enumerate() {
        if action_just_pressed(&bindings, &keys, *action) {
            let act = spellbook.bars.first().and_then(|bar| bar.slots[i]);
            if let Some(act) = act {
                ctx.cooldowns.trigger_flash(0, i);
                execute_action_slot(
                    act.placee(&ctx.stats, &ctx.name_cache),
                    &ctx.target,
                    &ctx.status,
                    &ctx.world_conn,
                    Some(&mut *ctx.auto_attacking),
                    Some(&mut *ctx.combat_log),
                    Some(&*ctx.name_cache),
                    Some(&mut *ctx.spell_rush),
                    avatar_tf.as_deref_mut(),
                    ctx.ground_targeting.as_deref_mut(),
                    ctx.player_casting.as_deref_mut(),
                    ctx.shapeshift.as_deref_mut(),
                    ctx.mount.as_deref_mut(),
                    ctx.cc.as_deref_mut(),
                    Some(&mut *ctx.cooldowns),
                    ctx.totems.as_deref_mut(),
                    ctx.player_auras.as_deref_mut(),
                );
            }
        }
    }

    // Traitement des actions déclenchées via l'interface Lua / FrameXML (UseAction)
    let barres_en_lua = ui_registry
        .as_ref()
        .map(|r| r.is_lua(crate::gui_host::UiFamily::ActionBars))
        .unwrap_or(false);
    if let Some(lua_rt) = &lua_runtime {
        if let Ok(engine) = lua_rt.0.write() {
            // Synchronisation de l'état des slots vers Lua
            {
                let mut st = engine.state.write();
                if let Some(bar) = spellbook.bars.first() {
                    for (i, slot) in bar.slots.iter().enumerate() {
                        let slot_num = (i + 1) as u32;
                        if let Some(ActionSlot::Spell(spell_id)) = slot {
                            let (name, icon, _, _) = spell_info(*spell_id);
                            let entry = st.action_slots.entry(slot_num).or_default();
                            entry.slot = slot_num;
                            entry.action_type = "spell".into();
                            entry.id = *spell_id;
                            entry.name = name.to_string();
                            if !barres_en_lua {
                                // TSK-586 : sous --ui-lua, la texture et l'utilisabilite
                                // appartiennent au systeme qui lit l'icon_cache
                                // (`gui_host::sync_game_state_to_lua_action_bars`). L'icone
                                // decorative de `spell_info` ("🍃") ecraserait un chemin
                                // `Interface\Icons\...` une frame sur deux et l'icone
                                // disparaitrait a l'ecran.
                                entry.texture = icon.to_string();
                                entry.is_usable = true;
                            }
                        }
                    }
                }
            }

            let pending: Vec<u32> = {
                let mut st = engine.state.write();
                std::mem::take(&mut st.pending_actions)
            };
            for slot_num in pending {
                let i = (slot_num.saturating_sub(1)) as usize;
                if let Some(act) = spellbook.bars.first().and_then(|bar| bar.slots.get(i).copied().flatten()) {
                    ctx.cooldowns.trigger_flash(0, i);
                    execute_action_slot(
                        act.placee(&ctx.stats, &ctx.name_cache),
                        &ctx.target,
                        &ctx.status,
                        &ctx.world_conn,
                        Some(&mut *ctx.auto_attacking),
                        Some(&mut *ctx.combat_log),
                        Some(&*ctx.name_cache),
                        Some(&mut *ctx.spell_rush),
                        avatar_tf.as_deref_mut(),
                        ctx.ground_targeting.as_deref_mut(),
                        ctx.player_casting.as_deref_mut(),
                        ctx.shapeshift.as_deref_mut(),
                        ctx.mount.as_deref_mut(),
                        ctx.cc.as_deref_mut(),
                        Some(&mut *ctx.cooldowns),
                        ctx.totems.as_deref_mut(),
                        ctx.player_auras.as_deref_mut(),
                    );
                }
            }
        }
    }
}

/// TSK-271 : Mise à jour de la ruée tactique en combat (Charge Guerrier, Interception, etc.)
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn update_spell_rush_system(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    time: Res<Time>,
    mut rush: ResMut<ActiveSpellRush>,
    mut avatar_q: Query<&mut Transform, With<Avatar>>,
    remote_q: Query<(&crate::net_entities::RemoteEntity, &Transform), (Without<Avatar>, Without<Camera3d>)>,
    mut anims: ResMut<AvatarAnimations>,
    name_cache: Res<NameCache>,
    mut combat_log: ResMut<crate::net_entities::CombatLog>,
) {
    if !rush.is_active {
        return;
    }

    let Ok(mut avatar_tf) = avatar_q.single_mut() else {
        rush.is_active = false;
        return;
    };

    rush.elapsed += time.delta_secs();

    // Actualiser la position cible si l'entité existe
    if let Some(guid) = rush.target_guid {
        if let Some((_, target_tf)) = remote_q.iter().find(|(r, _)| r.guid == guid) {
            rush.target_pos = target_tf.translation;
        }
    }

    let current_pos = avatar_tf.translation;
    let diff = rush.target_pos - current_pos;
    let horizontal_diff = Vec3::new(diff.x, 0.0, diff.z);
    let dist = horizontal_diff.length();

    // Condition d'arrivée : distance <= 2.0m ou délai dépassé (2.5s)
    if dist <= 2.0 || rush.elapsed >= 2.5 {
        rush.is_active = false;
        anims.trigger_attack(0.7);

        let target_name = rush.target_guid.and_then(|guid| {
            let entry = ((guid >> 24) & 0x00FFFFFF) as u32;
            name_cache.creatures.get(&entry).cloned()
        }).unwrap_or_else(|| "Cible".to_string());

        combat_log.push(format!("Charge réussie sur {target_name} !"), crate::net_entities::CombatLogKind::Info);

        quest3d_vfx::spawn_spell_impact(
            &mut commands,
            &mut meshes,
            &mut materials,
            rush.target_pos + Vec3::Y * 1.0,
            quest3d_combat::SpellSchool::Physical,
        );
        return;
    }

    // Translation à grande vitesse (32 m/s)
    let move_dist = (rush.speed * time.delta_secs()).min(dist - 1.5);
    if horizontal_diff.length_squared() > 1e-4 {
        let move_dir = horizontal_diff.normalize();
        avatar_tf.translation += move_dir * move_dist;

        // Orientation immédiate vers la cible
        let yaw = f32::atan2(-move_dir.x, -move_dir.z);
        avatar_tf.rotation = Quat::from_rotation_y(yaw);
    }

    // Maintien de l'animation de course
    anims.current = AvatarAnimState::Run;
}

#[cfg(test)]
mod tests {
    use super::*;

    use quest3d_net::world::spell::ActionButton;

    /// TSK-566 C01 : la barre reçue du serveur remplace intégralement le repli
    /// de classe, sans décalage de slot.
    #[test]
    fn server_action_buttons_replace_the_hardcoded_class_bar() {
        let mut sb = Spellbook::default();
        init_default_class_spells(&mut sb, 11); // druide : place 8921 (Éclat lunaire)
        assert_eq!(sb.bars[0].slots[3], Some(ActionSlot::Spell(8921)));

        let applied = sb.apply_server_action_buttons(&[
            (0, ActionButton::Spell(6603)),
            (1, ActionButton::Spell(5176)),
            (4, ActionButton::Item(4540)),
        ]);

        assert_eq!(applied, 2, "seuls les deux sorts sont posables sur la barre");
        assert_eq!(sb.bars[0].slots[0], Some(ActionSlot::Spell(6603)));
        assert_eq!(sb.bars[0].slots[1], Some(ActionSlot::Spell(5176)));
        assert_eq!(sb.bars[0].slots[2], None);
        assert_eq!(
            sb.bars[0].slots[3], None,
            "l'Éclat lunaire du repli codé en dur doit avoir disparu : le druide ne le connaît pas"
        );
    }

    /// TSK-566 C02 : une fois le serveur reçu, le repli ne doit plus jamais
    /// réécrire la barre — il était réappliqué à chaque frame.
    #[test]
    fn hardcoded_fallback_never_overwrites_server_buttons() {
        let mut sb = Spellbook::default();
        sb.apply_server_action_buttons(&[(0, ActionButton::Spell(5176))]);

        init_default_class_spells(&mut sb, 11);

        assert_eq!(sb.bars[0].slots[0], Some(ActionSlot::Spell(5176)));
        for slot in &sb.bars[0].slots[1..] {
            assert_eq!(*slot, None, "aucun sort de repli ne doit réapparaître");
        }
    }

    /// Une liste vide est indiscernable d'un échec de lecture : ne rien écraser.
    #[test]
    fn empty_server_payload_leaves_the_bar_untouched() {
        let mut sb = Spellbook::default();
        init_default_class_spells(&mut sb, 8);
        let applied = sb.apply_server_action_buttons(&[]);
        assert_eq!(applied, 0);
        assert_eq!(sb.bars[0].slots[1], Some(ActionSlot::Spell(133)));
        assert!(!sb.server_buttons_received);
    }

    #[test]
    fn test_init_default_class_spells_all_classes() {
        // Guerrier
        let mut sb_warrior = Spellbook::default();
        init_default_class_spells(&mut sb_warrior, 1);
        assert_eq!(sb_warrior.bars[0].slots[0], Some(ActionSlot::Spell(6603))); // Auto attack
        assert_eq!(sb_warrior.bars[0].slots[1], Some(ActionSlot::Spell(78)));   // Heroic strike
        assert_eq!(sb_warrior.bars[0].slots[2], Some(ActionSlot::Spell(772)));  // Rend
        assert_eq!(sb_warrior.bars[0].slots[3], Some(ActionSlot::Spell(6673))); // Battle shout

        // Mage
        let mut sb_mage = Spellbook::default();
        init_default_class_spells(&mut sb_mage, 8);
        assert_eq!(sb_mage.bars[0].slots[0], Some(ActionSlot::Spell(6603)));
        assert_eq!(sb_mage.bars[0].slots[1], Some(ActionSlot::Spell(133))); // Fireball
        assert_eq!(sb_mage.bars[0].slots[2], Some(ActionSlot::Spell(116))); // Frostbolt
        assert_eq!(sb_mage.bars[0].slots[3], Some(ActionSlot::Spell(1459))); // Arcane Intellect

        // Prêtre
        let mut sb_priest = Spellbook::default();
        init_default_class_spells(&mut sb_priest, 5);
        assert_eq!(sb_priest.bars[0].slots[0], Some(ActionSlot::Spell(6603)));
        assert_eq!(sb_priest.bars[0].slots[1], Some(ActionSlot::Spell(585))); // Smite
        assert_eq!(sb_priest.bars[0].slots[2], Some(ActionSlot::Spell(2050))); // Lesser Heal
        assert_eq!(sb_priest.bars[0].slots[3], Some(ActionSlot::Spell(17))); // Power Word Shield

        // Chaman (TSK-403)
        let mut sb_shaman = Spellbook::default();
        init_default_class_spells(&mut sb_shaman, 7);
        assert_eq!(sb_shaman.bars[0].slots[0], Some(ActionSlot::Spell(6603))); // Auto attack
        assert_eq!(sb_shaman.bars[0].slots[1], Some(ActionSlot::Spell(403)));  // Éclair
        assert_eq!(sb_shaman.bars[0].slots[2], Some(ActionSlot::Spell(331)));  // Vague de soins
        assert_eq!(sb_shaman.bars[0].slots[3], Some(ActionSlot::Spell(8017))); // Arme croque-roc

        // Initialisation différée (ex: class initialement 0 puis 7)
        let mut sb_delayed = Spellbook::default();
        init_default_class_spells(&mut sb_delayed, 0);
        assert_eq!(sb_delayed.bars[0].slots[1], None);
        init_default_class_spells(&mut sb_delayed, 7);
        assert_eq!(sb_delayed.bars[0].slots[1], Some(ActionSlot::Spell(403)));
        assert_eq!(sb_delayed.bars[0].slots[2], Some(ActionSlot::Spell(331)));
        assert_eq!(sb_delayed.bars[0].slots[3], Some(ActionSlot::Spell(8017)));
    }

    #[test]
    fn test_spell_detailed_info_properties() {
        let fireball = spell_detailed_info(133);
        assert_eq!(fireball.name, "Boule de feu (Rang 1)");
        assert_eq!(fireball.cost, 40);
        assert_eq!(fireball.power_type, "Mana");
        assert_eq!(fireball.cast_time, 1.5);
        assert_eq!(fireball.range, 35.0);
        assert_eq!(fireball.school, crate::spell_mechanics::SpellSchool::Fire);

        let charge = spell_detailed_info(100);
        assert_eq!(charge.cooldown, 15.0);
        assert_eq!(charge.cast_time, 0.0);
        assert_eq!(charge.range, 25.0);
        assert_eq!(charge.school, crate::spell_mechanics::SpellSchool::Physical);

        let hearthstone = spell_detailed_info(8690);
        assert_eq!(hearthstone.cast_time, 10.0);
        assert_eq!(hearthstone.cooldown, 900.0);
    }

    #[test]
    fn test_spell_cooldowns_tracking() {
        let mut cds = crate::spell_mechanics::SpellCooldowns::default();
        assert!(!cds.is_on_cooldown(100));

        // Déclenchement de Charge (15s cd + GCD)
        cds.trigger_cooldown(100, 15.0, true);
        assert!(cds.is_on_cooldown(100));
        assert_eq!(cds.gcd, 1.5);

        let (rem, tot) = cds.get_remaining(100).expect("charge should have cooldown");
        assert_eq!(tot, 15.0);
        assert!(rem > 14.0);

        // Sort sans CD propre mais sous GCD
        let (gcd_rem, _) = cds.get_remaining(78).expect("heroic strike should be under GCD");
        assert!(gcd_rem > 1.0);

        // Attaque auto n'est pas bloquée visuellement par le GCD
        assert!(!cds.is_on_cooldown(6603));
    }
}

