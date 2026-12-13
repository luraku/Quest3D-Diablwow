use serde::{Deserialize, Serialize};
use crate::schools::SpellSchool;
use crate::totems::TotemElement;

/// Type d'altération d'état et contrôle de foule (Crowd Control)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CrowdControlKind {
    Stun,
    Fear,
    Polymorph,
    Root,
    Silence,
    Disarm,
    Sleep,
}

/// Type d'action et ordre de familier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PetActionType {
    TameBeast,
    Attack,
    Follow,
    Stay,
    Dismiss,
    SpecialAbility,
}

/// Archétype fondamental de comportement et rendu d'un sort
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SpellVisualArchetype {
    /// Sort direct à cible unique infligeant des dégâts (avec ou sans projectile 3D)
    DirectTargetDamage { projectile: bool, school: SpellSchool },
    /// Sort direct de soin ciblé ou personnel
    DirectTargetHeal { school: SpellSchool },
    /// Déplacement rapide vers la cible (Charge, Interception, Pas de l'ombre)
    RushMovement { speed: f32, max_dist: f32, school: SpellSchool },
    /// Téléportation instantanée dans la direction du regard (Blink)
    InstantBlink { distance: f32 },
    /// Sort de zone ciblé au sol avec réticule circulaire (Blizzard, Pluie de feu, Consécration)
    GroundAreaOfEffect { radius: f32, max_range: f32, school: SpellSchool },
    /// Sort canalisé nécessitant l'immobilité (Canalisation, Drain de vie, Évocation, Pierre de foyer)
    ChannelingSpell { duration_sec: f32, interrupt_on_move: bool },
    /// Changement de forme ou posture (Formes de druide, Postures guerrier, Forme d'ombre)
    ShapeshiftForm { form_id: u8, form_name: &'static str },
    /// Mode furtif / invisibilité (Camouflage voleur, Rôder félin, Invisibilité mage)
    StealthInvisibility { shader: bool, player_opacity: f32 },
    /// Invocation ou chevauchée de monture terrestre ou volante
    MountSummon { is_flying: bool, speed_bonus: f32 },
    /// Téléportation de monde ou portail de cité (Hearthstone, TP Mage, Portails)
    TeleportWorld { dest_map: u32, is_group_portal: bool, is_hearthstone: bool },
    /// Sort appliquant un contrôle de foule sur la cible
    CrowdControlEffect { kind: CrowdControlKind, duration_sec: f32 },
    /// Ordre ou interaction de familier
    PetCommandAction { action: PetActionType },
    /// Invocation d'un Totem Chaman (Terre, Feu, Eau, Air) (TSK-411)
    TotemSummon { element: TotemElement, duration_sec: f32 },
    /// Sort générique avec incantation standard
    GenericCast { school: SpellSchool },
}

impl SpellVisualArchetype {
    pub fn is_rush(&self) -> bool {
        matches!(self, SpellVisualArchetype::RushMovement { .. })
    }

    pub fn is_blink(&self) -> bool {
        matches!(self, SpellVisualArchetype::InstantBlink { .. })
    }

    pub fn is_ground_aoe(&self) -> bool {
        matches!(self, SpellVisualArchetype::GroundAreaOfEffect { .. })
    }

    pub fn is_stealth(&self) -> bool {
        matches!(self, SpellVisualArchetype::StealthInvisibility { .. })
    }

    pub fn is_mount(&self) -> bool {
        matches!(self, SpellVisualArchetype::MountSummon { .. })
    }

    pub fn is_teleport(&self) -> bool {
        matches!(self, SpellVisualArchetype::TeleportWorld { .. })
    }

    pub fn is_totem(&self) -> bool {
        matches!(self, SpellVisualArchetype::TotemSummon { .. })
    }

    pub fn school(&self) -> SpellSchool {
        match self {
            SpellVisualArchetype::DirectTargetDamage { school, .. } => *school,
            SpellVisualArchetype::DirectTargetHeal { school } => *school,
            SpellVisualArchetype::RushMovement { school, .. } => *school,
            SpellVisualArchetype::GroundAreaOfEffect { school, .. } => *school,
            SpellVisualArchetype::TotemSummon { element, .. } => element.school(),
            SpellVisualArchetype::GenericCast { school } => *school,
            _ => SpellSchool::Physical,
        }
    }
}

/// Déduit l'école de magie à partir de l'ID de sort
pub fn deduce_spell_school(spell_id: u32) -> SpellSchool {
    match spell_id {
        // Feu
        133 | 143 | 145 | 2120 | 2121 | 2974 | 8422 | 8423 | 11366 | 11129 | 5740 => SpellSchool::Fire,
        // Givre
        116 | 205 | 837 | 8406 | 8407 | 8408 | 122 | 10 | 6141 | 11426 | 45477 | 47528 => SpellSchool::Frost,
        // Ombre
        589 | 686 | 594 | 970 | 992 | 1004 | 5782 | 8122 | 15473 | 45462 | 49998 => SpellSchool::Shadow,
        // Sacré & Soins
        585 | 2050 | 2052 | 2053 | 2054 | 2055 | 19750 | 635 | 2061 | 139 | 26573 => SpellSchool::Holy,
        // Nature
        403 | 5176 | 5185 | 8004 | 8042 | 8017 | 774 | 1058 | 8921 | 8924 | 1126 | 467 | 339 | 16914 | 1515 => SpellSchool::Nature,
        // Arcanes
        5143 | 5144 | 5145 | 8416 | 8417 | 12042 | 1953 | 118 | 12824 | 3561 | 3562 | 3567 | 3563 | 3565 | 3566 | 32271 | 53140 => SpellSchool::Arcane,
        _ => SpellSchool::Physical,
    }
}

/// Classifier principal : résout l'archétype générique d'un sort donné
pub fn classify_spell_archetype(spell_id: u32) -> SpellVisualArchetype {
    match spell_id {
        // --- RUSH & CHARGES (TSK-271) ---
        100 | 6178 | 11578 => SpellVisualArchetype::RushMovement { speed: 32.0, max_dist: 25.0, school: SpellSchool::Physical }, // Guerrier: Charge
        20252 => SpellVisualArchetype::RushMovement { speed: 32.0, max_dist: 25.0, school: SpellSchool::Physical },              // Guerrier: Interception
        3411 => SpellVisualArchetype::RushMovement { speed: 32.0, max_dist: 25.0, school: SpellSchool::Physical },               // Guerrier: Intervention
        16979 | 49376 => SpellVisualArchetype::RushMovement { speed: 30.0, max_dist: 25.0, school: SpellSchool::Physical },      // Druide: Charge farouche
        36554 => SpellVisualArchetype::RushMovement { speed: 45.0, max_dist: 25.0, school: SpellSchool::Shadow },                // Voleur: Pas de l'ombre
        49576 => SpellVisualArchetype::RushMovement { speed: 35.0, max_dist: 30.0, school: SpellSchool::Shadow },                // DK: Poigne de la mort

        // --- BLINK / TÉLÉPORTATION INSTANTANÉE (TSK-271) ---
        1953 => SpellVisualArchetype::InstantBlink { distance: 20.0 }, // Mage: Transfert (Blink)

        // --- CAMOUFLAGE & INVISIBILITÉ (TSK-273) ---
        1784 => SpellVisualArchetype::StealthInvisibility { shader: true, player_opacity: 0.45 }, // Voleur: Camouflage
        5215 => SpellVisualArchetype::StealthInvisibility { shader: true, player_opacity: 0.45 }, // Druide: Rôder
        66 | 32612 => SpellVisualArchetype::StealthInvisibility { shader: true, player_opacity: 0.35 }, // Mage: Invisibilité
        1856 => SpellVisualArchetype::StealthInvisibility { shader: true, player_opacity: 0.45 }, // Voleur: Disparition

        // --- FAMILIERS & DOMPTAGE (TSK-274) ---
        1515 => SpellVisualArchetype::ChannelingSpell { duration_sec: 20.0, interrupt_on_move: true }, // Chasseur: Apprivoiser une bête

        // --- VISÉE AU SOL / AOE CIBLÉ (TSK-275) ---
        10 | 6141 => SpellVisualArchetype::GroundAreaOfEffect { radius: 8.0, max_range: 30.0, school: SpellSchool::Frost }, // Mage: Blizzard
        2120 | 2121 => SpellVisualArchetype::GroundAreaOfEffect { radius: 8.0, max_range: 30.0, school: SpellSchool::Fire }, // Mage: Choc de flammes
        5740 => SpellVisualArchetype::GroundAreaOfEffect { radius: 8.0, max_range: 30.0, school: SpellSchool::Fire },        // Démo: Pluie de feu
        26573 => SpellVisualArchetype::GroundAreaOfEffect { radius: 10.0, max_range: 0.0, school: SpellSchool::Holy },       // Paladin: Consécration
        43265 => SpellVisualArchetype::GroundAreaOfEffect { radius: 10.0, max_range: 30.0, school: SpellSchool::Shadow },    // DK: Mort et décomposition
        16914 => SpellVisualArchetype::GroundAreaOfEffect { radius: 10.0, max_range: 30.0, school: SpellSchool::Nature },    // Druide: Ouragan

        // --- PIERRE DE FOYER & TÉLÉPORTATIONS (TSK-276) ---
        8690 => SpellVisualArchetype::TeleportWorld { dest_map: 0, is_group_portal: false, is_hearthstone: true }, // Pierre de foyer
        3561 | 3562 | 3567 | 3563 | 3565 | 3566 | 32271 | 53140 => {
            SpellVisualArchetype::TeleportWorld { dest_map: 0, is_group_portal: false, is_hearthstone: false }
        }
        10059 | 11416 | 11417 | 11418 | 11419 | 11420 | 32266 | 53142 => {
            SpellVisualArchetype::TeleportWorld { dest_map: 0, is_group_portal: true, is_hearthstone: false }
        }

        // --- FORMES & POSTURES (TSK-277) ---
        // Numéros de `SpellShapeshiftForm.dbc` (TSK-813) : ceux du serveur, pas ceux d'un tableau écrit à la main.
        5487 => SpellVisualArchetype::ShapeshiftForm { form_id: 5, form_name: "Ours" },
        9634 => SpellVisualArchetype::ShapeshiftForm { form_id: 8, form_name: "Ours redoutable" },
        768 => SpellVisualArchetype::ShapeshiftForm { form_id: 1, form_name: "Félin" },
        783 => SpellVisualArchetype::ShapeshiftForm { form_id: 3, form_name: "Voyage" },
        1066 => SpellVisualArchetype::ShapeshiftForm { form_id: 4, form_name: "Aquatique" },
        33891 => SpellVisualArchetype::ShapeshiftForm { form_id: 2, form_name: "Arbre de vie" },
        24858 => SpellVisualArchetype::ShapeshiftForm { form_id: 31, form_name: "Sélénien" },
        33943 => SpellVisualArchetype::ShapeshiftForm { form_id: 29, form_name: "Vol" },
        40120 => SpellVisualArchetype::ShapeshiftForm { form_id: 27, form_name: "Vol rapide" },
        15473 => SpellVisualArchetype::ShapeshiftForm { form_id: 28, form_name: "Ombre" },
        2645 => SpellVisualArchetype::ShapeshiftForm { form_id: 16, form_name: "Loup fantôme" },
        2457 => SpellVisualArchetype::ShapeshiftForm { form_id: 17, form_name: "Posture de combat" },
        71 => SpellVisualArchetype::ShapeshiftForm { form_id: 18, form_name: "Posture défensive" },
        2458 => SpellVisualArchetype::ShapeshiftForm { form_id: 19, form_name: "Posture berzerker" },

        // --- MONTURES (TSK-278) ---
        458 | 470 | 472 | 580 | 581 | 6648 | 6653 | 6654 => {
            SpellVisualArchetype::MountSummon { is_flying: false, speed_bonus: 0.60 }
        }
        23214 | 23219 | 23221 | 23222 => {
            SpellVisualArchetype::MountSummon { is_flying: false, speed_bonus: 1.00 }
        }
        32235 | 32239 | 32240 | 32242 => {
            SpellVisualArchetype::MountSummon { is_flying: true, speed_bonus: 1.50 }
        }

        // --- CONTRÔLE DE FOULE (TSK-279) ---
        853 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Stun, duration_sec: 6.0 },   // Paladin: Marteau de la justice
        1833 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Stun, duration_sec: 4.0 },  // Voleur: Coup bas
        408 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Stun, duration_sec: 5.0 },   // Voleur: Aiguillon sournois
        5782 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Fear, duration_sec: 10.0 }, // Démo: Peur
        8122 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Fear, duration_sec: 8.0 },  // Prêtre: Cri psychique
        118 | 12824 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Polymorph, duration_sec: 20.0 }, // Mage: Métamorphose
        122 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Root, duration_sec: 8.0 },   // Mage: Nova de givre
        339 => SpellVisualArchetype::CrowdControlEffect { kind: CrowdControlKind::Root, duration_sec: 15.0 },  // Druide: Sarments

        // --- PROJECTILES & DÉGÂTS DIRECTS DISTANCE ---
        133 | 143 | 145 | 8422 => SpellVisualArchetype::DirectTargetDamage { projectile: true, school: SpellSchool::Fire },   // Mage: Boule de feu
        116 | 205 | 837 | 8406 => SpellVisualArchetype::DirectTargetDamage { projectile: true, school: SpellSchool::Frost },  // Mage: Éclair de givre
        686 | 695 | 705 => SpellVisualArchetype::DirectTargetDamage { projectile: true, school: SpellSchool::Shadow },         // Démo: Trait de l'ombre
        403 | 529 => SpellVisualArchetype::DirectTargetDamage { projectile: true, school: SpellSchool::Nature },               // Chaman: Éclair
        5143 | 5144 => SpellVisualArchetype::DirectTargetDamage { projectile: true, school: SpellSchool::Arcane },             // Mage: Projectiles des arcanes
        75 => SpellVisualArchetype::DirectTargetDamage { projectile: true, school: SpellSchool::Physical },                    // Chasseur: Tir automatique
        8921 | 8924 => SpellVisualArchetype::DirectTargetDamage { projectile: false, school: SpellSchool::Arcane },             // Druide: Éclat lunaire
        5176 => SpellVisualArchetype::DirectTargetDamage { projectile: true, school: SpellSchool::Nature },                    // Druide: Colère
        8042 => SpellVisualArchetype::DirectTargetDamage { projectile: false, school: SpellSchool::Nature },                   // Chaman: Horion de terre

        // --- SOINS DIRECTS ---
        2050 | 2052 | 2053 | 2054 => SpellVisualArchetype::DirectTargetHeal { school: SpellSchool::Holy }, // Prêtre: Soins inférieurs
        2061 | 2060 => SpellVisualArchetype::DirectTargetHeal { school: SpellSchool::Holy },               // Prêtre: Soins rapides / Soins supérieurs
        635 | 639 | 647 => SpellVisualArchetype::DirectTargetHeal { school: SpellSchool::Holy },           // Paladin: Lumière sacrée
        331 | 332 | 547 => SpellVisualArchetype::DirectTargetHeal { school: SpellSchool::Nature },         // Chaman: Vague de soins
        5185 | 5186 => SpellVisualArchetype::DirectTargetHeal { school: SpellSchool::Nature },             // Druide: Toucher guérisseur
        774 | 1058 => SpellVisualArchetype::DirectTargetHeal { school: SpellSchool::Nature },              // Druide: Récupération

        // --- MELEE DIRECT SANS PROJECTILE ---
        78 | 284 | 285 | 1608 | 11564 => SpellVisualArchetype::DirectTargetDamage { projectile: false, school: SpellSchool::Physical }, // Guerrier: Frappe héroïque
        1752 | 1757 | 1758 | 1759 => SpellVisualArchetype::DirectTargetDamage { projectile: false, school: SpellSchool::Physical },     // Voleur: Attaque pernicieuse
        12294 => SpellVisualArchetype::DirectTargetDamage { projectile: false, school: SpellSchool::Physical },                          // Guerrier: Frappe mortelle
        23881 => SpellVisualArchetype::DirectTargetDamage { projectile: false, school: SpellSchool::Physical },                          // Guerrier: Sanguinaire

        // --- TOTEMS CHAMAN (TSK-411) ---
        8071 | 8075 | 2484 | 8143 => SpellVisualArchetype::TotemSummon { element: TotemElement::Earth, duration_sec: 300.0 }, // Peau de pierre, Force de la terre, Lien terrestre, Trémoussement
        3599 | 1535 | 8190 | 8181 => SpellVisualArchetype::TotemSummon { element: TotemElement::Fire, duration_sec: 120.0 },  // Incendiaire, Nova de feu, Magma, Résistance givre
        5394 | 5675 | 8166 | 8170 | 8184 => SpellVisualArchetype::TotemSummon { element: TotemElement::Water, duration_sec: 300.0 }, // Guérisseur, Fontaine mana, Poison, Maladie, Résistance feu
        8177 | 8512 | 10595 | 6495 | 25908 => SpellVisualArchetype::TotemSummon { element: TotemElement::Air, duration_sec: 300.0 }, // Glèbe, Furie-des-vents, Résistance nature, Sentinelle, Courroux air

        // Par défaut : incantation générique
        _ => SpellVisualArchetype::GenericCast { school: deduce_spell_school(spell_id) },
    }
}

/// TSK-276 : Nom de la destination de téléportation selon l'ID du sort
pub fn teleport_destination_name(spell_id: u32) -> &'static str {
    match spell_id {
        8690 => "Auberge liée",
        3561 | 10059 => "Hurlevent",
        3562 | 11416 => "Forgefer",
        3567 | 11419 => "Darnassus",
        32271 | 32266 => "L'Exodar",
        3563 | 11417 => "Orgrimmar",
        3565 | 11418 => "Fossoyeuse",
        3566 | 11420 => "Les Pitons-du-Tonnerre",
        32272 | 32267 => "Lune-d'Argent",
        33690 | 35715 | 33691 => "Shattrath",
        53140 | 53142 => "Dalaran",
        _ => "Destination inconnue",
    }
}
