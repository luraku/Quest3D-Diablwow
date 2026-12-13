//! TSK-1157 : archetypes du mode survie (fiche § 4 : « un modele de classe »). Chacun a une classe,
//! une race, un sexe et une apparence : celle d'un maitre de classe du jeu (PNJ habille de sa
//! classe), dont l'affichage (`CreatureDisplayInfo`) est pose sur le joueur pendant la partie, comme
//! une forme de druide. Affichages verifies dans le client 3.3.5a d'origine (race, sexe,
//! equipement de `CreatureDisplayInfoExtra`), PNJ releves dans la base AzerothCore.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Archetype {
    pub id: u32,
    pub nom: &'static str,
    /// `ChrClasses` (1 guerrier ... 11 druide).
    pub classe: u8,
    /// `ChrRaces` et sexe (0 homme, 1 femme), pour l'affichage.
    pub race: u8,
    pub sexe: u8,
    /// `CreatureDisplayInfo` du PNJ modele.
    pub affichage: u32,
    pub description: &'static str,
    /// TSK-1188 : armes du PNJ modele (`creature_equip_template` : main droite, main gauche, distance).
    pub armes: [u32; 3],
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
const fn a(id: u32, nom: &'static str, classe: u8, race: u8, sexe: u8, affichage: u32, description: &'static str, armes: [u32; 3]) -> Archetype {
    Archetype { id, nom, classe, race, sexe, affichage, description, armes }
}

/// Dans l'ordre de l'ecran de choix.
pub const ARCHETYPES: &[Archetype] = &[
    // Tarshaw Jaggedscar (3169).
    a(1, "Guerrier orc", 1, 2, 0, 3743, "Tank au contact, encaisse beaucoup.", [1899, 1957, 0]),
    // Bromos Grummner (926).
    a(2, "Paladin nain", 2, 3, 0, 3393, "Mêlée en plaques, sorts sacrés.", [1903, 0, 0]),
    // Thorgas Grimson (895).
    a(3, "Chasseur nain", 3, 3, 0, 3395, "Tirs à distance, longue portée.", [0, 0, 2552]),
    // Jorik Kerridan (915).
    a(4, "Voleur humain", 4, 1, 0, 3351, "Mêlée rapide, peu de vie.", [2184, 0, 0]),
    // Ken'jai (3707).
    a(5, "Prêtre troll", 5, 8, 0, 4068, "Distance, sorts d'ombre et de lumière.", [2558, 0, 0]),
    // Initie chevalier de la mort (28406).
    a(6, "Chevalier de la mort humain", 6, 1, 0, 25375, "Mêlée en plaques, givre et maladies.", [38707, 0, 0]),
    // Meela Dawnstrider (3062).
    a(7, "Chamane taurène", 7, 6, 1, 10180, "Distance, foudre et feu.", [2809, 0, 0]),
    // Khelden Bremen (198).
    a(8, "Mage humain", 8, 1, 0, 5001, "Distance, gros dégâts, fragile.", [1907, 0, 0]),
    // Drusilla La Salle (459).
    a(9, "Démoniste humaine", 9, 1, 1, 3345, "Distance, dégâts sur la durée.", [1907, 0, 0]),
    // Gart Mistrunner (3060).
    a(10, "Druide tauren", 11, 6, 0, 3819, "Distance, nature et lune.", [12329, 0, 0]),
];

pub fn archetype(id: u32) -> Option<&'static Archetype> {
    ARCHETYPES.iter().find(|a| a.id == id)
}

/// Nom francais (client frFR 3.3.5a) des sorts des modeles de classe, pour l'interface.
pub fn nom_de_sort(sort: u32) -> Option<&'static str> {
    Some(match sort {
        78 => "Frappe héroïque",
        772 => "Pourfendre",
        6343 => "Coup de tonnerre",
        845 => "Enchaînement",
        20271 => "Jugement de lumière",
        26573 => "Consécration",
        879 => "Exorcisme",
        35395 => "Frappe du croise",
        3044 => "Tir des arcanes",
        1978 => "Morsure de serpent",
        2643 => "Flèches multiples",
        19434 => "Visée",
        1752 => "Attaque pernicieuse",
        2098 => "Éviscération",
        1776 => "Suriner",
        1329 => "Mutilation",
        585 => "Châtiment",
        589 => "Mot de l'ombre : Douleur",
        8092 => "Attaque mentale",
        15407 => "Fouet mental",
        45477 => "Toucher de glace",
        45462 => "Frappe de peste",
        49998 => "Frappe de mort",
        43265 => "Mort et décomposition",
        403 => "Éclair",
        8042 => "Horion de terre",
        421 => "Chaîne d'éclairs",
        8050 => "Horion de flammes",
        686 => "Trait de l'ombre",
        172 => "Corruption",
        348 => "Immolation",
        5740 => "Pluie de feu",
        5176 => "Colère",
        8921 => "Éclat lunaire",
        2912 => "Feu stellaire",
        16914 => "Ouragan",
        133 => "Boule de feu",
        116 => "Éclair de givre",
        2136 => "Trait de feu",
        120 => "Cône de froid",
        10 => "Blizzard",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_classe_jouable_a_son_archetype_et_les_identifiants_sont_uniques() {
        let mut classes: Vec<u8> = ARCHETYPES.iter().map(|a| a.classe).collect();
        classes.sort();
        assert_eq!(classes, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 11]);
        let mut ids: Vec<u32> = ARCHETYPES.iter().map(|a| a.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), ARCHETYPES.len());
        assert_eq!(archetype(8).map(|a| a.classe), Some(8));
        assert!(archetype(99).is_none());
        // Chaque sort d'un modele de classe a un nom pour l'interface.
        for a in ARCHETYPES {
            let m = crate::survie::session::modele_de_classe(a.classe);
            for s in std::iter::once(m.sort_de_depart).chain(m.sorts) {
                assert!(nom_de_sort(s).is_some(), "{} : sort {s} sans nom", a.nom);
            }
        }
    }
}
