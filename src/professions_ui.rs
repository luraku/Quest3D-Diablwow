//! TSK-272 : Fenêtre des Métiers & Recettes d'Artisanat (Trade Skill / Professions UI)
//! Permet de consulter les métiers connus, recettes, réactifs requis, couleurs de difficulté
//! et lancer la fabrication d'objets (CMSG_CAST_SPELL).

use bevy::prelude::*;

/// Recette d'artisanat d'un métier
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct CraftRecipe {
    pub spell_id: u32,
    pub name: &'static str,
    pub icon: &'static str,
    pub category: &'static str,
    pub product_entry: u32,
    pub product_count: u32,
    pub min_skill: u32,
    pub reagents: &'static [(u32, u32, &'static str)], // (item_entry, count, fallback_name)
    pub tools: Option<&'static str>,
}

/// Métier / compétence d'artisanat
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum ProfessionType {
    Blacksmithing,
    Alchemy,
    Engineering,
    Tailoring,
    Leatherworking,
    Enchanting,
    Jewelcrafting,
    Cooking,
    FirstAid,
    Mining,
}

impl ProfessionType {
    pub fn name(self) -> &'static str {
        match self {
            ProfessionType::Blacksmithing => "Forge",
            ProfessionType::Alchemy => "Alchimie",
            ProfessionType::Engineering => "Ingénierie",
            ProfessionType::Tailoring => "Couture",
            ProfessionType::Leatherworking => "Travail du cuir",
            ProfessionType::Enchanting => "Enchantement",
            ProfessionType::Jewelcrafting => "Joaillerie",
            ProfessionType::Cooking => "Cuisine",
            ProfessionType::FirstAid => "Secourisme",
            ProfessionType::Mining => "Minage & Fonderie",
        }
    }


    pub fn recipes(self) -> &'static [CraftRecipe] {
        match self {
            ProfessionType::Blacksmithing => &BLACKSMITHING_RECIPES,
            ProfessionType::Alchemy => &ALCHEMY_RECIPES,
            ProfessionType::Engineering => &ENGINEERING_RECIPES,
            ProfessionType::Tailoring => &TAILORING_RECIPES,
            ProfessionType::Leatherworking => &LEATHERWORKING_RECIPES,
            ProfessionType::Enchanting => &ENCHANTING_RECIPES,
            ProfessionType::Jewelcrafting => &JEWELCRAFTING_RECIPES,
            ProfessionType::Cooking => &COOKING_RECIPES,
            ProfessionType::FirstAid => &FIRST_AID_RECIPES,
            ProfessionType::Mining => &MINING_RECIPES,
        }
    }

    /// TSK-299 -- `skill_id` (`SkillLine.dbc`, cf. `quest3d_net::world::skills::skill_meta`)
    /// associé à ce métier, pour retrouver sa progression réelle dans `PlayerSkills`.
    pub fn skill_id(self) -> u32 {
        match self {
            ProfessionType::Blacksmithing => 164,
            ProfessionType::Leatherworking => 165,
            ProfessionType::Alchemy => 171,
            ProfessionType::Mining => 186,
            ProfessionType::Tailoring => 197,
            ProfessionType::Engineering => 202,
            ProfessionType::Enchanting => 333,
            ProfessionType::Jewelcrafting => 755,
            ProfessionType::FirstAid => 129,
            ProfessionType::Cooking => 185,
        }
    }

}

// -----------------------------------------------------------------------------
// Base de données des Recettes par Métier
// -----------------------------------------------------------------------------

pub static BLACKSMITHING_RECIPES: [CraftRecipe; 6] = [
    CraftRecipe {
        spell_id: 2660,
        name: "Pierre à aiguiser brute",
        icon: "🪨",
        category: "Consommables",
        product_entry: 2862,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2840, 1, "Pierre brute")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2661,
        name: "Cotte de mailles en cuivre leste",
        icon: "🛡️",
        category: "Armures en mailles",
        product_entry: 2844,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2840, 4, "Barre de cuivre")],
        tools: Some("Enclume requise"),
    },
    CraftRecipe {
        spell_id: 2662,
        name: "Dague en cuivre massif",
        icon: "🗡️",
        category: "Armes",
        product_entry: 2845,
        product_count: 1,
        min_skill: 15,
        reagents: &[(2840, 6, "Barre de cuivre"), (2841, 1, "Pierre brute")],
        tools: Some("Enclume requise"),
    },
    CraftRecipe {
        spell_id: 2663,
        name: "Hache de guerre en cuivre",
        icon: "🪓",
        category: "Armes",
        product_entry: 2847,
        product_count: 1,
        min_skill: 25,
        reagents: &[(2840, 8, "Barre de cuivre"), (2841, 2, "Pierre brute")],
        tools: Some("Enclume requise"),
    },
    CraftRecipe {
        spell_id: 2664,
        name: "Ceinture en cuivre ouvragé",
        icon: "🥋",
        category: "Armures en mailles",
        product_entry: 2851,
        product_count: 1,
        min_skill: 35,
        reagents: &[(2840, 6, "Barre de cuivre")],
        tools: Some("Enclume requise"),
    },
    CraftRecipe {
        spell_id: 2665,
        name: "Bottes en bronze lourd",
        icon: "🥾",
        category: "Armures en plaques",
        product_entry: 3480,
        product_count: 1,
        min_skill: 65,
        reagents: &[(2841, 6, "Barre de bronze"), (2842, 2, "Pierre grossière")],
        tools: Some("Enclume requise"),
    },
];

pub static ALCHEMY_RECIPES: [CraftRecipe; 5] = [
    CraftRecipe {
        spell_id: 2329,
        name: "Potion de soins mineure",
        icon: "🧪",
        category: "Potions de soin",
        product_entry: 118,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2447, 1, "Feuillargent"), (765, 1, "Pacifique"), (3371, 1, "Fiole vide")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2330,
        name: "Élixir de force de lion",
        icon: "🦁",
        category: "Élixirs",
        product_entry: 2454,
        product_count: 1,
        min_skill: 1,
        reagents: &[(765, 1, "Pacifique"), (2449, 1, "Terrestrine"), (3371, 1, "Fiole vide")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2331,
        name: "Potion de mana mineure",
        icon: "💧",
        category: "Potions de mana",
        product_entry: 2455,
        product_count: 1,
        min_skill: 25,
        reagents: &[(2447, 1, "Feuillargent"), (2449, 1, "Mage-royal"), (3371, 1, "Fiole vide")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2332,
        name: "Potion de soins inférieure",
        icon: "🧪",
        category: "Potions de soin",
        product_entry: 858,
        product_count: 1,
        min_skill: 55,
        reagents: &[(118, 1, "Potion de soins mineure"), (785, 1, "Doulourante")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2333,
        name: "Élixir d'agilité mineure",
        icon: "🐆",
        category: "Élixirs",
        product_entry: 2457,
        product_count: 1,
        min_skill: 50,
        reagents: &[(785, 1, "Doulourante"), (2447, 1, "Feuillargent"), (3371, 1, "Fiole vide")],
        tools: None,
    },
];

pub static ENGINEERING_RECIPES: [CraftRecipe; 4] = [
    CraftRecipe {
        spell_id: 3918,
        name: "Poudre noire brute",
        icon: "💣",
        category: "Explosifs",
        product_entry: 4357,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2840, 1, "Pierre brute")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 3919,
        name: "Petite bombe en cuivre",
        icon: "🧨",
        category: "Explosifs",
        product_entry: 4360,
        product_count: 2,
        min_skill: 30,
        reagents: &[(2840, 1, "Barre de cuivre"), (4357, 1, "Poudre noire brute"), (2592, 1, "Étoffe de lin")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 3920,
        name: "Détonateur en cuivre",
        icon: "⚙️",
        category: "Composants",
        product_entry: 4363,
        product_count: 1,
        min_skill: 15,
        reagents: &[(2840, 1, "Barre de cuivre"), (2592, 1, "Étoffe de lin")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 3921,
        name: "Lunettes d'ingénieur volantes",
        icon: "🥽",
        category: "Équipement",
        product_entry: 4368,
        product_count: 1,
        min_skill: 100,
        reagents: &[(2841, 4, "Barre de bronze"), (4363, 2, "Détonateur en cuivre"), (4371, 2, "Malachite")],
        tools: None,
    },
];

pub static TAILORING_RECIPES: [CraftRecipe; 4] = [
    CraftRecipe {
        spell_id: 2963,
        name: "Rouleau d'étoffe de lin",
        icon: "🧵",
        category: "Matériaux",
        product_entry: 2996,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2592, 2, "Étoffe de lin")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2964,
        name: "Sacoche en lin",
        icon: "🎒",
        category: "Conteneurs (6 slots)",
        product_entry: 4238,
        product_count: 1,
        min_skill: 45,
        reagents: &[(2996, 3, "Rouleau de lin"), (2320, 3, "Fil grossier")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2965,
        name: "Robe en lin brodé",
        icon: "👘",
        category: "Armures en tissu",
        product_entry: 2577,
        product_count: 1,
        min_skill: 35,
        reagents: &[(2996, 3, "Rouleau de lin"), (2320, 2, "Fil grossier")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2966,
        name: "Gants en laine lourde",
        icon: "🧤",
        category: "Armures en tissu",
        product_entry: 4242,
        product_count: 1,
        min_skill: 80,
        reagents: &[(2997, 2, "Rouleau de laine"), (2321, 1, "Fil fin")],
        tools: None,
    },
];

pub static LEATHERWORKING_RECIPES: [CraftRecipe; 3] = [
    CraftRecipe {
        spell_id: 2149,
        name: "Kit d'armure légère",
        icon: "🛡️",
        category: "Renforts d'armure",
        product_entry: 2304,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2318, 1, "Cuir léger")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2150,
        name: "Tunique en cuir de loup cousu",
        icon: "🥋",
        category: "Armures en cuir",
        product_entry: 2307,
        product_count: 1,
        min_skill: 20,
        reagents: &[(2318, 4, "Cuir léger"), (2320, 2, "Fil grossier")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 2151,
        name: "Bottes légères en cuir robuste",
        icon: "🥾",
        category: "Armures en cuir",
        product_entry: 2309,
        product_count: 1,
        min_skill: 40,
        reagents: &[(2318, 6, "Cuir léger"), (2320, 2, "Fil grossier")],
        tools: None,
    },
];

pub static ENCHANTING_RECIPES: [CraftRecipe; 3] = [
    CraftRecipe {
        spell_id: 7418,
        name: "Enchantement de brassards : Santé mineure",
        icon: "✨",
        category: "Brassards",
        product_entry: 0,
        product_count: 1,
        min_skill: 1,
        reagents: &[(10940, 1, "Poussière étrange")],
        tools: Some("Bâtonnet d'enchantement"),
    },
    CraftRecipe {
        spell_id: 7420,
        name: "Enchantement d'arme : Dégâts mineurs",
        icon: "🗡️",
        category: "Armes",
        product_entry: 0,
        product_count: 1,
        min_skill: 20,
        reagents: &[(10940, 2, "Poussière étrange"), (10938, 1, "Essence magique inférieure")],
        tools: Some("Bâtonnet d'enchantement"),
    },
    CraftRecipe {
        spell_id: 7426,
        name: "Enchantement de torse : Santé supérieure",
        icon: "🛡️",
        category: "Torse",
        product_entry: 0,
        product_count: 1,
        min_skill: 50,
        reagents: &[(10940, 4, "Poussière étrange"), (10939, 1, "Essence magique supérieure")],
        tools: Some("Bâtonnet d'enchantement"),
    },
];

pub static JEWELCRAFTING_RECIPES: [CraftRecipe; 3] = [
    CraftRecipe {
        spell_id: 25255,
        name: "Filigrané en cuivre délicat",
        icon: "💍",
        category: "Matériaux",
        product_entry: 20816,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2840, 2, "Barre de cuivre")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 25256,
        name: "Bague en malachite tressée",
        icon: "💍",
        category: "Anneaux",
        product_entry: 20817,
        product_count: 1,
        min_skill: 20,
        reagents: &[(20816, 1, "Filigrané en cuivre"), (4371, 2, "Malachite")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 25257,
        name: "Pendentif en bronze et tigre",
        icon: "📿",
        category: "Colliers",
        product_entry: 20820,
        product_count: 1,
        min_skill: 50,
        reagents: &[(2841, 2, "Barre de bronze"), (774, 1, "Oeil de tigre")],
        tools: None,
    },
];

pub static COOKING_RECIPES: [CraftRecipe; 4] = [
    CraftRecipe {
        spell_id: 2538,
        name: "Morceau de sanglier rôti",
        icon: "🍖",
        category: "Viandes cuites",
        product_entry: 2680,
        product_count: 1,
        min_skill: 1,
        reagents: &[(769, 1, "Viande de sanglier crue")],
        tools: Some("Feu de camp requis"),
    },
    CraftRecipe {
        spell_id: 2539,
        name: "Chair de loup assaisonnée",
        icon: "🥩",
        category: "Viandes cuites",
        product_entry: 2681,
        product_count: 1,
        min_skill: 10,
        reagents: &[(2672, 1, "Flanc de loup"), (2678, 1, "Épices douces")],
        tools: Some("Feu de camp requis"),
    },
    CraftRecipe {
        spell_id: 2540,
        name: "Filet de truite dorée",
        icon: "🐟",
        category: "Poissons",
        product_entry: 6887,
        product_count: 1,
        min_skill: 50,
        reagents: &[(6887, 1, "Truite dorée crue")],
        tools: Some("Feu de camp requis"),
    },
    CraftRecipe {
        spell_id: 2541,
        name: "Ragoût de marcheur des steppes",
        icon: "🍲",
        category: "Plats cuisinés",
        product_entry: 5472,
        product_count: 1,
        min_skill: 75,
        reagents: &[(5465, 1, "Cuisse de marcheur"), (2678, 1, "Épices douces")],
        tools: Some("Feu de camp requis"),
    },
];

pub static FIRST_AID_RECIPES: [CraftRecipe; 3] = [
    CraftRecipe {
        spell_id: 3275,
        name: "Bandage en lin",
        icon: "🩹",
        category: "Bandages",
        product_entry: 1251,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2592, 1, "Étoffe de lin")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 3276,
        name: "Bandage épais en lin",
        icon: "🩹",
        category: "Bandages",
        product_entry: 2581,
        product_count: 1,
        min_skill: 40,
        reagents: &[(2592, 2, "Étoffe de lin")],
        tools: None,
    },
    CraftRecipe {
        spell_id: 3277,
        name: "Bandage en laine",
        icon: "🩹",
        category: "Bandages",
        product_entry: 3530,
        product_count: 1,
        min_skill: 80,
        reagents: &[(2592, 1, "Étoffe de laine")],
        tools: None,
    },
];

pub static MINING_RECIPES: [CraftRecipe; 3] = [
    CraftRecipe {
        spell_id: 2656,
        name: "Fondre le cuivre",
        icon: "⛏️",
        category: "Fonderie",
        product_entry: 2840,
        product_count: 1,
        min_skill: 1,
        reagents: &[(2770, 1, "Minerai de cuivre")],
        tools: Some("Forge requise"),
    },
    CraftRecipe {
        spell_id: 2657,
        name: "Fondre l'étain",
        icon: "⛏️",
        category: "Fonderie",
        product_entry: 3576,
        product_count: 1,
        min_skill: 65,
        reagents: &[(2771, 1, "Minerai d'étain")],
        tools: Some("Forge requise"),
    },
    CraftRecipe {
        spell_id: 2658,
        name: "Fondre le bronze",
        icon: "⛏️",
        category: "Fonderie",
        product_entry: 2841,
        product_count: 2,
        min_skill: 65,
        reagents: &[(2840, 1, "Barre de cuivre"), (3576, 1, "Barre d'étain")],
        tools: Some("Forge requise"),
    },
];

// -----------------------------------------------------------------------------
// État & Ressource UI
// -----------------------------------------------------------------------------

#[derive(Resource)]
#[allow(dead_code)]
pub struct ProfessionsWindowState {
    pub open: bool,
    pub active_profession: ProfessionType,
    pub search_query: String,
    pub selected_recipe_id: Option<u32>,
    pub craft_quantity: u32,
    pub known_professions: Vec<(ProfessionType, u32, u32)>, // (Profession, CurrentSkill, MaxSkill)
}

impl Default for ProfessionsWindowState {
    fn default() -> Self {
        Self {
            open: false,
            active_profession: ProfessionType::Blacksmithing,
            search_query: String::new(),
            selected_recipe_id: Some(2660),
            craft_quantity: 1,
            // TSK-299 -- rempli à partir de `PlayerSkills` par `professions_ui_system`
            // (métiers réellement appris uniquement, plus de données de démo).
            known_professions: Vec::new(),
        }
    }
}

