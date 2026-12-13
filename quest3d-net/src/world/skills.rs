//! TSK-241 — Système de Compétences d'Armes, Défense, Métiers et Langues (WotLK 3.3.5a).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillCategory {
    Weapon,
    Armor,
    PrimaryProfession,
    SecondaryProfession,
    Language,
    General,
}

#[derive(Debug, Clone, Copy)]
pub struct SkillInfo {
    pub skill_id: u32,
    pub current_value: u16,
    pub max_value: u16,
    pub bonus: u16,
}

/// Résout le nom et l'icône associée d'une compétence d'après SkillLine.dbc
pub fn skill_meta(skill_id: u32) -> (&'static str, &'static str, SkillCategory) {
    match skill_id {
        // Armes
        43 => ("Épées à une main", "inv_sword_04", SkillCategory::Weapon),
        55 => ("Épées à deux mains", "inv_sword_39", SkillCategory::Weapon),
        44 => ("Haches à une main", "inv_axe_01", SkillCategory::Weapon),
        172 => ("Haches à deux mains", "inv_axe_09", SkillCategory::Weapon),
        54 => ("Masses à une main", "inv_mace_01", SkillCategory::Weapon),
        160 => ("Masses à deux mains", "inv_mace_04", SkillCategory::Weapon),
        173 => ("Dagues", "inv_weapon_shortblade_01", SkillCategory::Weapon),
        45 => ("Arcs", "inv_weapon_bow_05", SkillCategory::Weapon),
        46 => ("Fusils", "inv_weapon_rifle_01", SkillCategory::Weapon),
        226 => ("Arbalètes", "inv_weapon_crossbow_01", SkillCategory::Weapon),
        229 => ("Armes d'hast", "inv_spear_05", SkillCategory::Weapon),
        136 => ("Bâtons", "inv_staff_08", SkillCategory::Weapon),
        473 => ("Armes de pugilat", "inv_gauntlets_04", SkillCategory::Weapon),
        228 => ("Baguettes", "inv_wand_01", SkillCategory::Weapon),
        162 => ("Mains nues", "ability_gouge", SkillCategory::Weapon),
        227 => ("Armes de jet", "inv_throwingknife_04", SkillCategory::Weapon),

        // Armures & Défense
        95 => ("Défense", "ability_defend", SkillCategory::Armor),
        415 => ("Tissu", "inv_chest_cloth_17", SkillCategory::Armor),
        414 => ("Cuir", "inv_chest_leather_09", SkillCategory::Armor),
        413 => ("Mailles", "inv_chest_chain_05", SkillCategory::Armor),
        293 => ("Plaques", "inv_chest_plate03", SkillCategory::Armor),
        433 => ("Boucliers", "inv_shield_04", SkillCategory::Armor),

        // Métiers Primaires
        164 => ("Forge", "trade_blacksmithing", SkillCategory::PrimaryProfession),
        165 => ("Travail du cuir", "trade_leatherworking", SkillCategory::PrimaryProfession),
        171 => ("Alchimie", "trade_alchemy", SkillCategory::PrimaryProfession),
        182 => ("Herboristerie", "trade_herbalism", SkillCategory::PrimaryProfession),
        186 => ("Minage", "trade_mining", SkillCategory::PrimaryProfession),
        197 => ("Couture", "trade_tailoring", SkillCategory::PrimaryProfession),
        202 => ("Ingénierie", "trade_engineering", SkillCategory::PrimaryProfession),
        333 => ("Enchantement", "trade_engraving", SkillCategory::PrimaryProfession),
        393 => ("Dépeçage", "inv_misc_pelt_wolf_01", SkillCategory::PrimaryProfession),
        755 => ("Joaillerie", "inv_misc_gem_01", SkillCategory::PrimaryProfession),
        773 => ("Calligraphie", "inv_inscription_tradeskill01", SkillCategory::PrimaryProfession),

        // Métiers Secondaires
        129 => ("Secourisme", "spell_holy_sealofsacrifice", SkillCategory::SecondaryProfession),
        185 => ("Cuisine", "inv_misc_food_15", SkillCategory::SecondaryProfession),
        356 => ("Pêche", "trade_fishing", SkillCategory::SecondaryProfession),
        762 => ("Monte", "spell_nature_swiftness", SkillCategory::SecondaryProfession),

        // Langues
        98 => ("Commun", "spell_holy_devotionaura", SkillCategory::Language),
        109 => ("Orc", "spell_shadow_summonfelhunter", SkillCategory::Language),
        111 => ("Tauron", "ability_bullrush", SkillCategory::Language),
        113 => ("Gnomique", "inv_misc_gear_01", SkillCategory::Language),
        115 => ("Nain", "inv_misc_rune_01", SkillCategory::Language),
        137 => ("Darnassien", "spell_nature_wispsplode", SkillCategory::Language),
        313 => ("Thalassien", "spell_holy_arcaneintellect", SkillCategory::Language),
        315 => ("Zandali", "spell_shadow_charm", SkillCategory::Language),
        669 => ("Bas-parler", "spell_shadow_antimagicshell", SkillCategory::Language),
        759 => ("Draeneï", "spell_holy_blessingofprotection", SkillCategory::Language),

        _ => ("Compétence", "inv_misc_questionmark", SkillCategory::General),
    }
}
