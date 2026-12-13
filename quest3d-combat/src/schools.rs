use serde::{Deserialize, Serialize};

/// Type d'école de magie pour les couleurs, FX et résistances
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpellSchool {
    Physical,
    Holy,
    Fire,
    Nature,
    Frost,
    Shadow,
    Arcane,
    Heal,
}

impl SpellSchool {
    /// Nom lisible en français
    pub fn name(&self) -> &'static str {
        match self {
            SpellSchool::Physical => "Physique",
            SpellSchool::Holy => "Sacré",
            SpellSchool::Fire => "Feu",
            SpellSchool::Nature => "Nature",
            SpellSchool::Frost => "Givre",
            SpellSchool::Shadow => "Ombre",
            SpellSchool::Arcane => "Arcanes",
            SpellSchool::Heal => "Soin",
        }
    }

    /// TSK-568 : école portée par le `schoolMask` des paquets de combat
    /// (`SMSG_SPELLNONMELEEDAMAGELOG`). Le masque est un champ de bits — un
    /// sort multi-école en allume plusieurs — mais l'affichage ne peut en
    /// montrer qu'une : on retient la plus significative, comme le client
    /// d'origine. Un masque vide ou inconnu retombe sur `Physical`.
    pub fn from_mask(mask: u8) -> Self {
        match mask {
            m if m & 0x40 != 0 => SpellSchool::Arcane,
            m if m & 0x20 != 0 => SpellSchool::Shadow,
            m if m & 0x10 != 0 => SpellSchool::Frost,
            m if m & 0x08 != 0 => SpellSchool::Nature,
            m if m & 0x04 != 0 => SpellSchool::Fire,
            m if m & 0x02 != 0 => SpellSchool::Holy,
            _ => SpellSchool::Physical,
        }
    }

    /// Composantes RVB normalisées (0.0 .. 1.0)
    pub fn color_rgb_f32(&self) -> [f32; 3] {
        match self {
            SpellSchool::Physical => [1.0, 0.85, 0.2],
            SpellSchool::Holy => [1.0, 0.95, 0.6],
            SpellSchool::Fire => [1.0, 0.4, 0.1],
            SpellSchool::Nature => [0.3, 0.9, 0.3],
            SpellSchool::Frost => [0.4, 0.8, 1.0],
            SpellSchool::Shadow => [0.7, 0.4, 1.0],
            SpellSchool::Arcane => [0.9, 0.5, 1.0],
            SpellSchool::Heal => [0.2, 1.0, 0.4],
        }
    }

    /// Composantes RVB entières (0 .. 255)
    pub fn color_rgb_u8(&self) -> [u8; 3] {
        match self {
            SpellSchool::Physical => [255, 220, 50],
            SpellSchool::Holy => [255, 235, 140],
            SpellSchool::Fire => [255, 100, 20],
            SpellSchool::Nature => [80, 220, 80],
            SpellSchool::Frost => [100, 200, 255],
            SpellSchool::Shadow => [180, 100, 255],
            SpellSchool::Arcane => [240, 140, 255],
            SpellSchool::Heal => [60, 240, 100],
        }
    }
}

/// Détermine si un ID de sort correspond à un sort d'éclair / foudre électrique
pub fn is_lightning_spell(spell_id: u32) -> bool {
    matches!(
        spell_id,
        // Chaman : Éclair (Lightning Bolt) tous rangs
        403 | 529 | 548 | 915 | 943 | 6041 | 10391 | 10392 | 15207 | 15208 | 25442 | 49237 | 49238
        // Chaman : Chaîne d'éclairs (Chain Lightning) tous rangs
        | 421 | 930 | 2860 | 10605 | 25439 | 25440 | 49270 | 49271
        // Chaman : Bouclier de foudre (Lightning Shield) tous rangs
        | 324 | 325 | 905 | 945 | 8134 | 10431 | 10432 | 25469 | 25472 | 49280 | 49281
        // Chaman : Orage (Thunderstorm)
        | 51490 | 59156 | 59158 | 59159
        // Sorts d'éclair génériques WoW
        | 8443 | 9544 | 12058 | 15497 | 16006 | 16588 | 19780 | 20294 | 28299 | 39028 | 39029
    )
}

/// Détermine si un ID de sort correspond à une Chaîne d'éclairs
pub fn is_chain_lightning_spell(spell_id: u32) -> bool {
    matches!(
        spell_id,
        // Chaman : Chaîne d'éclairs (Chain Lightning) tous rangs
        421 | 930 | 2860 | 10605 | 25439 | 25440 | 49270 | 49271
    )
}



#[cfg(test)]
mod school_mask_tests {
    use super::SpellSchool;

    #[test]
    fn maps_each_single_school_bit() {
        assert_eq!(SpellSchool::from_mask(0x01), SpellSchool::Physical);
        assert_eq!(SpellSchool::from_mask(0x02), SpellSchool::Holy);
        assert_eq!(SpellSchool::from_mask(0x04), SpellSchool::Fire);
        assert_eq!(SpellSchool::from_mask(0x08), SpellSchool::Nature);
        assert_eq!(SpellSchool::from_mask(0x10), SpellSchool::Frost);
        assert_eq!(SpellSchool::from_mask(0x20), SpellSchool::Shadow);
        assert_eq!(SpellSchool::from_mask(0x40), SpellSchool::Arcane);
    }

    /// Un masque vide ou inconnu ne doit pas faire paniquer l'affichage.
    #[test]
    fn falls_back_to_physical() {
        assert_eq!(SpellSchool::from_mask(0x00), SpellSchool::Physical);
        assert_eq!(SpellSchool::from_mask(0x80), SpellSchool::Physical);
    }

    /// Un sort multi-école retient la plus significative, sans arbitraire.
    #[test]
    fn picks_the_most_significant_school_of_a_combined_mask() {
        assert_eq!(SpellSchool::from_mask(0x04 | 0x40), SpellSchool::Arcane);
        assert_eq!(SpellSchool::from_mask(0x01 | 0x08), SpellSchool::Nature);
    }
}
