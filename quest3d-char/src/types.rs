use serde::{Deserialize, Serialize};

/// Description de l'apparence physique d'un personnage joueur
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CharacterAppearance {
    pub name: String,
    pub race: u8,
    pub gender: u8,
    pub skin: u8,
    pub face: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial_hair: u8,
    pub class: u8,
    pub initial_equipment: [(u32, u8); 23],
}

/// TSK-1418 : les sept choix de personnalisation qui désignent les textures de `CharSections.dbc`
/// (et les colonnes 1 à 7 de `CreatureDisplayInfoExtra.dbc` pour un PNJ). Champs nommés : aucun
/// appelant ne passe plus sept octets à la suite dont l'ordre se confond.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Personnalisation {
    /// `ChrRaces` : 1 humain, 2 orc, 3 nain, 4 elfe de la nuit, 5 mort-vivant, 6 tauren, 7 gnome,
    /// 8 troll, 10 elfe de sang, 11 draeneï.
    pub race: u8,
    /// 0 masculin, 1 féminin.
    pub sexe: u8,
    /// Couleur de peau (`ColorIndex` des sections 0, 1 et 4).
    pub peau: u8,
    /// Visage (`VariationIndex` de la section 1).
    pub visage: u8,
    /// Coiffure (`VariationIndex` de la section 3).
    pub coiffure: u8,
    /// Couleur de cheveux (`ColorIndex` des sections 2 et 3).
    pub couleur_cheveux: u8,
    /// Pilosité faciale, ou tatouages / boucles selon la race (`VariationIndex` de la section 2).
    pub pilosite: u8,
}

impl Personnalisation {
    /// Choix 0 partout : apparence par défaut d'une race et d'un sexe (PNJ sans
    /// `CreatureDisplayInfoExtra`, TSK-366).
    pub fn par_defaut(race: u8, sexe: u8) -> Self {
        Self { race, sexe, ..Self::default() }
    }
}

impl CharacterAppearance {
    /// Les sept choix de personnalisation de l'apparence.
    pub fn personnalisation(&self) -> Personnalisation {
        Personnalisation {
            race: self.race,
            sexe: self.gender,
            peau: self.skin,
            visage: self.face,
            coiffure: self.hair_style,
            couleur_cheveux: self.hair_color,
            pilosite: self.facial_hair,
        }
    }
}

/// Tableau des 19 slots d'armure / objets équipés (Display IDs)
pub type EquipmentDisplays = [Option<u32>; 19];
