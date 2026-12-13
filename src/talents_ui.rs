//! TSK-204 : Interface de l'Arbre de Talents (Touche Dédiée Configurable 'N')
//! Affiche les 3 arbres de spécialisation par classe, les paliers de talents,
//! les points d'expérience de talents et la synchronisation réseau (CMSG_LEARN_TALENT).

use std::collections::HashMap;

use bevy::prelude::*;

use crate::keybindings::{action_just_pressed, Action, KeyBindings};

/// Nœud de talent dans un arbre de spécialisation
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct TalentNode {
    pub id: u32,
    pub name: &'static str,
    pub icon: &'static str,
    pub tier: u32,       // 0..6 (chaque palier nécessite tier * 5 points dans la branche)
    pub col: u32,        // 0..3 (colonne dans la grille)
    pub max_rank: u32,   // 1..5
    pub ranks_desc: &'static [&'static str],
    pub spell_ids: &'static [u32],
    pub prereq_id: Option<u32>,
}

/// Spécialisation / Branche de talents d'une classe
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ClassSpec {
    pub name: &'static str,
    pub icon: &'static str,
    pub description: &'static str,
    pub talents: &'static [TalentNode],
}

// -----------------------------------------------------------------------------
// Arbres de Talents par Classe (WotLK 3.3.5a)
// -----------------------------------------------------------------------------

// --- GUERRIER ---
pub static WARRIOR_ARMS_TALENTS: [TalentNode; 8] = [
    TalentNode {
        id: 121,
        name: "Spécialisation Déchirure",
        icon: "🩸",
        tier: 0,
        col: 0,
        max_rank: 2,
        ranks_desc: &["Augmente les dégâts de Déchirure de 10%.", "Augmente les dégâts de Déchirure de 20%."],
        spell_ids: &[12285, 12286],
        prereq_id: None,
    },
    TalentNode {
        id: 122,
        name: "Déviation",
        icon: "🛡️",
        tier: 0,
        col: 1,
        max_rank: 3,
        ranks_desc: &[
            "Augmente vos chances de parer de 1%.",
            "Augmente vos chances de parer de 2%.",
            "Augmente vos chances de parer de 3%.",
        ],
        spell_ids: &[16462, 16463, 16464],
        prereq_id: None,
    },
    TalentNode {
        id: 123,
        name: "Pourfendre tactique",
        icon: "⚔️",
        tier: 1,
        col: 1,
        max_rank: 3,
        ranks_desc: &[
            "Vous conservez jusqu'à 5 points de rage lors d'un changement de posture.",
            "Vous conservez jusqu'à 10 points de rage lors d'un changement de posture.",
            "Vous conservez jusqu'à 15 points de rage lors d'un changement de posture.",
        ],
        spell_ids: &[12295, 12676, 12677],
        prereq_id: None,
    },
    TalentNode {
        id: 124,
        name: "Charge améliorée",
        icon: "💨",
        tier: 1,
        col: 2,
        max_rank: 2,
        ranks_desc: &[
            "Augmente la rage générée par Charge de 5 points.",
            "Augmente la rage générée par Charge de 10 points.",
        ],
        spell_ids: &[12289, 12697],
        prereq_id: None,
    },
    TalentNode {
        id: 125,
        name: "Blessures profondes",
        icon: "🗡️",
        tier: 2,
        col: 1,
        max_rank: 3,
        ranks_desc: &[
            "Vos coups critiques font saigner la cible pour 16% des dégâts moyens.",
            "Vos coups critiques font saigner la cible pour 32% des dégâts moyens.",
            "Vos coups critiques font saigner la cible pour 48% des dégâts moyens.",
        ],
        spell_ids: &[12834, 12849, 12867],
        prereq_id: None,
    },
    TalentNode {
        id: 126,
        name: "Fulgurance améliorée",
        icon: "⚡",
        tier: 2,
        col: 2,
        max_rank: 2,
        ranks_desc: &[
            "Augmente les chances de critique de Fulgurance de 25%.",
            "Augmente les chances de critique de Fulgurance de 50%.",
        ],
        spell_ids: &[12290, 12699],
        prereq_id: None,
    },
    TalentNode {
        id: 127,
        name: "Empaler",
        icon: "🎯",
        tier: 3,
        col: 1,
        max_rank: 2,
        ranks_desc: &[
            "Augmente les dégâts des coups critiques de vos techniques de 10%.",
            "Augmente les dégâts des coups critiques de vos techniques de 20%.",
        ],
        spell_ids: &[16493, 16494],
        prereq_id: Some(125),
    },
    TalentNode {
        id: 128,
        name: "Frappe mortelle",
        icon: "💀",
        tier: 6,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Une frappe vicieuse qui inflige les dégâts de l'arme +85 et réduit les soins reçus par la cible de 50%."],
        spell_ids: &[12294],
        prereq_id: Some(127),
    },
];

pub static WARRIOR_FURY_TALENTS: [TalentNode; 5] = [
    TalentNode {
        id: 131,
        name: "Cruauté",
        icon: "🩸",
        tier: 0,
        col: 1,
        max_rank: 5,
        ranks_desc: &[
            "Augmente vos chances de coup critique de 1%.",
            "Augmente vos chances de coup critique de 2%.",
            "Augmente vos chances de coup critique de 3%.",
            "Augmente vos chances de coup critique de 4%.",
            "Augmente vos chances de coup critique de 5%.",
        ],
        spell_ids: &[12852, 12853, 12855, 12856, 12861],
        prereq_id: None,
    },
    TalentNode {
        id: 132,
        name: "Cri de guerre amélioré",
        icon: "🗣️",
        tier: 0,
        col: 2,
        max_rank: 2,
        ranks_desc: &[
            "Augmente le bonus de puissance d'attaque de Cri de guerre de 25%.",
            "Augmente le bonus de puissance d'attaque de Cri de guerre de 50%.",
        ],
        spell_ids: &[12861, 12862],
        prereq_id: None,
    },
    TalentNode {
        id: 133,
        name: "Folie sanguinaire",
        icon: "🐺",
        tier: 1,
        col: 1,
        max_rank: 3,
        ranks_desc: &[
            "Régénère 1% de votre total de points de vie après un coup critique.",
            "Régénère 2% de votre total de points de vie après un coup critique.",
            "Régénère 3% de votre total de points de vie après un coup critique.",
        ],
        spell_ids: &[16487, 16489, 16492],
        prereq_id: None,
    },
    TalentNode {
        id: 134,
        name: "Enrager",
        icon: "🔥",
        tier: 2,
        col: 2,
        max_rank: 5,
        ranks_desc: &[
            "Vous confère un bonus de 5% aux dégâts en mêlée après avoir subi un coup.",
            "Vous confère un bonus de 10% aux dégâts en mêlée.",
            "Vous confère un bonus de 15% aux dégâts en mêlée.",
            "Vous confère un bonus de 20% aux dégâts en mêlée.",
            "Vous confère un bonus de 25% aux dégâts en mêlée.",
        ],
        spell_ids: &[12317, 13045, 13046, 13047, 13048],
        prereq_id: None,
    },
    TalentNode {
        id: 135,
        name: "Sanguinaire",
        icon: "🪓",
        tier: 6,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Attaque instantanément la cible pour 50% de la puissance d'attaque et rend 1% de vie par coup réussi."],
        spell_ids: &[23881],
        prereq_id: None,
    },
];

pub static WARRIOR_PROT_TALENTS: [TalentNode; 4] = [
    TalentNode {
        id: 141,
        name: "Spécialisation Bouclier",
        icon: "🛡️",
        tier: 0,
        col: 1,
        max_rank: 5,
        ranks_desc: &[
            "Augmente vos chances de bloquer de 1% et génère 1 point de rage lors d'un blocage.",
            "Augmente vos chances de bloquer de 2% et génère 1 point de rage.",
            "Augmente vos chances de bloquer de 3% et génère 1 point de rage.",
            "Augmente vos chances de bloquer de 4% et génère 1 point de rage.",
            "Augmente vos chances de bloquer de 5% et génère 1 point de rage.",
        ],
        spell_ids: &[12298, 12724, 12725, 12726, 12727],
        prereq_id: None,
    },
    TalentNode {
        id: 142,
        name: "Anticipation",
        icon: "👀",
        tier: 0,
        col: 2,
        max_rank: 5,
        ranks_desc: &[
            "Augmente votre compétence de défense de 4.",
            "Augmente votre compétence de défense de 8.",
            "Augmente votre compétence de défense de 12.",
            "Augmente votre compétence de défense de 16.",
            "Augmente votre compétence de défense de 20.",
        ],
        spell_ids: &[12297, 12758, 12759, 12760, 12761],
        prereq_id: None,
    },
    TalentNode {
        id: 143,
        name: "Maîtrise du blocage",
        icon: "🏰",
        tier: 1,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Augmente le blocage de 100% et ajoute 1 blocage supplémentaire."],
        spell_ids: &[12975],
        prereq_id: Some(141),
    },
    TalentNode {
        id: 144,
        name: "Heurt de bouclier",
        icon: "💥",
        tier: 6,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Frappe la cible avec votre bouclier, infligeant des dégâts accrus par votre valeur de blocage."],
        spell_ids: &[23922],
        prereq_id: None,
    },
];

// --- MAGE ---
pub static MAGE_ARCANE_TALENTS: [TalentNode; 4] = [
    TalentNode {
        id: 201,
        name: "Subtilité des arcanes",
        icon: "🔮",
        tier: 0,
        col: 0,
        max_rank: 2,
        ranks_desc: &["Réduit la menace de 20% et la résistance de la cible de 5.", "Réduit la menace de 40% et la résistance de 10."],
        spell_ids: &[11252, 12592],
        prereq_id: None,
    },
    TalentNode {
        id: 202,
        name: "Focalisation des arcanes",
        icon: "🎯",
        tier: 0,
        col: 1,
        max_rank: 3,
        ranks_desc: &["Augmente vos chances de toucher de 1%.", "Augmente vos chances de toucher de 2%.", "Augmente vos chances de toucher de 3%."],
        spell_ids: &[12842, 12843, 12844],
        prereq_id: None,
    },
    TalentNode {
        id: 203,
        name: "Méditation des arcanes",
        icon: "🧘",
        tier: 2,
        col: 2,
        max_rank: 3,
        ranks_desc: &["Permet à 17% de votre régénération de mana de continuer en incantation.", "Permet à 33% de régénérer.", "Permet à 50% de régénérer."],
        spell_ids: &[18462, 18463, 18464],
        prereq_id: None,
    },
    TalentNode {
        id: 204,
        name: "Pouvoir des arcanes",
        icon: "⚡",
        tier: 4,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Lorsqu'il est actif, vos sorts infligent 20% de dégâts supplémentaires mais coûtent 20% de mana en plus pendant 15 sec."],
        spell_ids: &[12042],
        prereq_id: None,
    },
];

pub static MAGE_FIRE_TALENTS: [TalentNode; 4] = [
    TalentNode {
        id: 211,
        name: "Impact",
        icon: "💥",
        tier: 0,
        col: 1,
        max_rank: 3,
        ranks_desc: &["Confère à vos sorts de feu 4% de chances d'étourdir la cible.", "8% de chances d'étourdir.", "10% de chances d'étourdir."],
        spell_ids: &[11103, 12357, 12358],
        prereq_id: None,
    },
    TalentNode {
        id: 212,
        name: "Enflammer",
        icon: "🔥",
        tier: 0,
        col: 2,
        max_rank: 3,
        ranks_desc: &["Vos coups critiques de feu brûlent la cible pour 13% de dégâts supplémentaires.", "26% de dégâts.", "40% de dégâts."],
        spell_ids: &[11119, 11120, 12846],
        prereq_id: None,
    },
    TalentNode {
        id: 213,
        name: "Explosion pyrotechnique",
        icon: "☄️",
        tier: 2,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Projette un immense rocher enflammé infligeant de lourds dégâts de feu initiaux et des dégâts périodiques pendant 12 sec."],
        spell_ids: &[11366],
        prereq_id: None,
    },
    TalentNode {
        id: 214,
        name: "Combustion",
        icon: "🌟",
        tier: 4,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Augmente les chances de critique des sorts de feu de 10% par sort jusqu'à réussir 3 coups critiques."],
        spell_ids: &[11129],
        prereq_id: None,
    },
];

pub static MAGE_FROST_TALENTS: [TalentNode; 4] = [
    TalentNode {
        id: 221,
        name: "Morsure du givre",
        icon: "❄️",
        tier: 0,
        col: 1,
        max_rank: 3,
        ranks_desc: &["Donne à vos effets de froid 5% de chances de geler la cible.", "10% de chances de geler.", "15% de chances de geler."],
        spell_ids: &[11071, 12496, 12497],
        prereq_id: None,
    },
    TalentNode {
        id: 222,
        name: "Fracasser",
        icon: "🧊",
        tier: 1,
        col: 2,
        max_rank: 3,
        ranks_desc: &["Augmente vos chances de critique contre les cibles gelées de 17%.", "34% de chances.", "50% de chances."],
        spell_ids: &[11170, 12982, 12983],
        prereq_id: None,
    },
    TalentNode {
        id: 223,
        name: "Barrière de glace",
        icon: "🛡️",
        tier: 4,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Place un bouclier protecteur qui absorbe les dégâts pendant 1 min. Les sorts ne sont pas interrompus."],
        spell_ids: &[11426],
        prereq_id: None,
    },
    TalentNode {
        id: 224,
        name: "Veines glaciales",
        icon: "⚡",
        tier: 2,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Accélère l'incantation de vos sorts de 20% et évite le recul d'incantation pendant 20 sec."],
        spell_ids: &[12472],
        prereq_id: None,
    },
];

// --- AUTRES CLASSES (GÉNÉRIQUE CLASS-DEFAULT) ---
pub static DEFAULT_SPEC_A: [TalentNode; 3] = [
    TalentNode {
        id: 301,
        name: "Acuité Mentale",
        icon: "🧠",
        tier: 0,
        col: 1,
        max_rank: 3,
        ranks_desc: &["Augmente l'intelligence de 2%.", "Augmente l'intelligence de 4%.", "Augmente l'intelligence de 6%."],
        spell_ids: &[10001, 10002, 10003],
        prereq_id: None,
    },
    TalentNode {
        id: 302,
        name: "Impact Puissant",
        icon: "⚡",
        tier: 1,
        col: 2,
        max_rank: 2,
        ranks_desc: &["Augmente les dégâts de 5%.", "Augmente les dégâts de 10%."],
        spell_ids: &[10004, 10005],
        prereq_id: None,
    },
    TalentNode {
        id: 303,
        name: "Ultime de Spécialisation",
        icon: "🌟",
        tier: 4,
        col: 1,
        max_rank: 1,
        ranks_desc: &["Déclenche une puissante compétence légendaire propre à votre spécialisation."],
        spell_ids: &[10006],
        prereq_id: None,
    },
];

pub fn get_class_specs(class_id: u8) -> [ClassSpec; 3] {
    match class_id {
        1 => [ // Warrior
            ClassSpec { name: "Armes", icon: "⚔️", description: "Maître du combat martial à deux mains et frappes dévastatrices.", talents: &WARRIOR_ARMS_TALENTS },
            ClassSpec { name: "Fureur", icon: "⚡", description: "Berzerker déchaîné combattant avec deux armes enragées.", talents: &WARRIOR_FURY_TALENTS },
            ClassSpec { name: "Protection", icon: "🛡️", description: "Rempart impénétrable protégeant ses alliés au bouclier.", talents: &WARRIOR_PROT_TALENTS },
        ],
        8 => [ // Mage
            ClassSpec { name: "Arcanes", icon: "🔮", description: "Manipulation de l'énergie brute et du flux temporel.", talents: &MAGE_ARCANE_TALENTS },
            ClassSpec { name: "Feu", icon: "🔥", description: "Invocations destructrices consumant les ennemis en cendres.", talents: &MAGE_FIRE_TALENTS },
            ClassSpec { name: "Givre", icon: "❄️", description: "Contrôle du champ de bataille et glaces protectrices.", talents: &MAGE_FROST_TALENTS },
        ],
        2 => [ // Paladin
            ClassSpec { name: "Sacré", icon: "✨", description: "Soins lumineux et bénédictions sacrées.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Protection", icon: "🛡️", description: "Défense divine inébranlable.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Vindicte", icon: "⚔️", description: "Châtiment juste et frappes célestes.", talents: &DEFAULT_SPEC_A },
        ],
        3 => [ // Hunter
            ClassSpec { name: "Maîtrise des bêtes", icon: "🐺", description: "Lien fraternel avec de redoutables familiers.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Précision", icon: "🏹", description: "Tirs à distance mortels et embuscades.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Survie", icon: "🏕️", description: "Pièges et adaptation extrême au terrain.", talents: &DEFAULT_SPEC_A },
        ],
        4 => [ // Rogue
            ClassSpec { name: "Assassinat", icon: "🗡️", description: "Poisons mortels et coups précis.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Combat", icon: "⚔️", description: "Duels au corps à corps et maîtrise des lames.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Finesse", icon: "👤", description: "Ombres trompeuses et furtivité absolue.", talents: &DEFAULT_SPEC_A },
        ],
        5 => [ // Priest
            ClassSpec { name: "Discipline", icon: "🛡️", description: "Boucliers d'âme et foi inébranlable.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Sacré", icon: "✨", description: "Miracles et régénération de groupe.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Ombre", icon: "🌑", description: "Terreur psychique et magie du vide.", talents: &DEFAULT_SPEC_A },
        ],
        6 => [ // Death Knight
            ClassSpec { name: "Sang", icon: "🩸", description: "Drain de vie et robustesse vampirique.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Givre", icon: "❄️", description: "Froid glacial et frappes d'oblitération.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Impie", icon: "💀", description: "Maladies putrides et armée des morts.", talents: &DEFAULT_SPEC_A },
        ],
        7 => [ // Shaman
            ClassSpec { name: "Élémentaire", icon: "⚡", description: "Éclairs furieux et flammes de la terre.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Amélioration", icon: "🔨", description: "Armes imprégnées et furie des vents.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Restauration", icon: "🌊", description: "Pluies guérisseuses et totems de vie.", talents: &DEFAULT_SPEC_A },
        ],
        9 => [ // Warlock
            ClassSpec { name: "Affliction", icon: "☠️", description: "Malédictions lentes et agonie continue.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Démonologie", icon: "😈", description: "Invocation et fusion avec les démons.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Destruction", icon: "🔥", description: "Feu gangrené et météores du chaos.", talents: &DEFAULT_SPEC_A },
        ],
        11 => [ // Druid
            ClassSpec { name: "Équilibre", icon: "🌙", description: "Magie astrale lunaire et solaire.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Farouche", icon: "🐾", description: "Formes de félin et d'ours prédateurs.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Restauration", icon: "🌿", description: "Soins sur la durée et dons de la nature.", talents: &DEFAULT_SPEC_A },
        ],
        _ => [
            ClassSpec { name: "Branche I", icon: "🌟", description: "Première spécialisation.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Branche II", icon: "✨", description: "Deuxième spécialisation.", talents: &DEFAULT_SPEC_A },
            ClassSpec { name: "Branche III", icon: "💫", description: "Troisième spécialisation.", talents: &DEFAULT_SPEC_A },
        ],
    }
}

// -----------------------------------------------------------------------------
// État & Ressource UI
// -----------------------------------------------------------------------------

#[derive(Resource, Default)]
pub struct TalentsWindowState {
    pub open: bool,
    pub active_spec_index: usize,
    pub learned_ranks: HashMap<u32, u32>,
    pub pending_ranks: HashMap<u32, u32>,
}


/// Raccourci pour ouvrir/fermer la fenêtre de talents (Touche N configurable)
pub fn talents_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut state: ResMut<TalentsWindowState>,
) {
    if action_just_pressed(&bindings, &keys, Action::ToggleTalentsMenu) {
        state.open = !state.open;
    }
}
