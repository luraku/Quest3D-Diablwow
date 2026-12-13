//! TSK-547 -- recettes des metiers, lues dans les tables du client.
//!
//! Le serveur n'envoie que des identifiants de sorts connus : ce qu'une
//! recette consomme et produit, et a quel rang elle devient facile, vient de
//! `Spell.dbc` et `SkillLineAbility.dbc`.
//!
//! Deux dispositions de `Spell.dbc` coexistent, mesurees : 234 colonnes (3.3.5a
//! d'origine) et 239 (le client HD que le jeu charge), qui garde les deux
//! colonnes de des de TBC (`BaseDice` 77..79, `DicePerLevel` 80..82) et decale
//! tout ce qui suit de 6 (nom en 142 au lieu de 136, objet cree en 113 au lieu
//! de 107). Communs : composants 52..59, quantites 60..67, effets 71..73, des
//! 74..76. Verifie au chargement sur Linen Bandage (3275 : 1 Linen Cloth 2589
//! -> objet 1251). `SkillLineAbility.dbc` : ligne en 1, sort en 2, trivial
//! haut en 10, bas en 11.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

const COL_COMPOSANT: usize = 52;
const COL_QUANTITE: usize = 60;
const COL_EFFET: usize = 71;
const COL_DES: usize = 74;
/// Colonnes apres les des, en disposition 234 ; +6 en disposition 239.
const COL_BASE: usize = 80;
const COL_OBJET_CREE: usize = 107;
/// `BaseDice` (disposition 239 seulement).
const COL_DE_DE_BASE: usize = 77;
/// `RequiresSpellFocus` (`SpellFocusObject.dbc` : 1 enclume, 3 forge, 4 feu de camp...), `Totem`
/// (deux objets requis), `TotemCategory` (deux categories d'outil, 222 en disposition 234 ; +6
/// en 239). Mesure sur Smelt Copper (2657 : forge 3) et Copper Chain Belt (2661 : enclume 1,
/// marteau 162).
const COL_FOCUS: usize = 18;
const COL_OUTIL_OBJET: usize = 50;
const COL_CATEGORIE_OUTIL: usize = 222;
/// TSK-1091 : `Stances` (masque `1 << (forme - 1)`), `EquippedItemClass` et
/// `EquippedItemSubClassMask`, disposition 234. Mesure : Overpower (7384) 0x10000 = Battle
/// Stance, Shield Wall (871) classe 4 masque 0x40 = Shield, Backstab (53) classe 2 masque
/// 0x8000 = Dagger.
const COL_POSTURES: usize = 12;
/// TSK-1097 : `SpellFamilyName` (table 3.3.5a, 234 colonnes) ; 7 = druide.
const COL_FAMILLE: usize = 208;
const FAMILLE_DRUIDE: u32 = 7;
/// Formes 1 (chat), 5 (ours), 8 (ours redoutable) de `SpellShapeshiftForm.dbc`.
const FORMES_FELINES: u32 = 1 | 1 << 4 | 1 << 7;
const COL_CLASSE_D_ARME: usize = 68;
const COL_SOUS_CLASSES_D_ARME: usize = 69;
/// `SPELL_EFFECT_CREATE_ITEM`.
const EFFET_CREER_OBJET: u32 = 24;
/// `SPELL_EFFECT_TRADE_SKILL` : le sort ouvre la fenetre d'un metier.
const EFFET_METIER: u32 = 47;

/// Une recette, telle que les tables la decrivent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recette {
    pub sort: u32,
    pub ligne: u32,
    pub objet: u32,
    pub nombre_min: u32,
    pub nombre_max: u32,
    pub composants: Vec<(u32, u32)>,
    /// Rangs ou la recette devient verte (bas) puis grise (haut).
    pub trivial_bas: u32,
    pub trivial_haut: u32,
    /// Lieu requis (`SpellFocusObject.dbc`), 0 sinon.
    pub focus: u32,
    /// Objets requis (`Totem`) et categories d'outil requises (`TotemCategory`).
    pub outils_objets: Vec<u32>,
    pub outils_categories: Vec<u32>,
}

/// Une categorie d'outil (`TotemCategory.dbc`) : nom, type, masque. Un outil convient a une
/// categorie requise de meme type quand son masque couvre le sien (le marteau-pioche vaut une
/// pioche et un marteau ; AzerothCore `IsTotemCategoryCompatibleWith`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CategorieOutil {
    pub nom: String,
    pub genre: u32,
    pub masque: u32,
}

pub fn outil_convient(requise: &CategorieOutil, outil: &CategorieOutil) -> bool {
    requise.genre == outil.genre && outil.masque & requise.masque == requise.masque
}

/// Sorts du joueur arrives a terme (`SMSG_SPELL_GO`), vides a chaque image.
#[derive(Resource, Default)]
pub struct SortsAboutis(pub Vec<u32>);

/// Sorts du joueur refuses (`SMSG_CAST_FAILED`) ou interrompus (`SMSG_SPELL_FAILURE`), vides a
/// chaque image : une fabrication repetee s'arrete comme dans le client.
#[derive(Resource, Default)]
pub struct SortsEchoues(pub Vec<u32>);

#[derive(Resource, Default)]
pub struct TablesDesMetiers {
    pub recettes: HashMap<u32, Recette>,
    /// Sort de metier (effet 47) -> ligne de competence qu'il ouvre.
    pub sorts_de_metier: HashMap<u32, u32>,
    /// `SpellFocusObject.dbc` : lieu -> nom (« Forge », « Anvil »).
    pub lieux: HashMap<u32, String>,
    pub categories_outil: HashMap<u32, CategorieOutil>,
    /// TSK-1091 : sort -> masque des formes exigees (« Must be in %s »).
    pub postures: HashMap<u32, u32>,
    /// TSK-1091 : sort -> (classe, masque des sous-classes) de l'objet a equiper.
    pub armes_requises: HashMap<u32, (u32, u32)>,
    /// `SpellShapeshiftForm.dbc` : forme -> nom (« Battle Stance »).
    pub formes: HashMap<u32, String>,
    /// `ItemSubClass.dbc` : (classe, sous-classe) -> nom au singulier (« Shield »).
    pub sous_classes: HashMap<(u32, u32), String>,
}

impl TablesDesMetiers {
    pub fn load(mpq: &MpqSet) -> Self {
        let mut t = Self::default();
        let lire = |nom: &str| mpq.read(&format!("DBFilesClient\\{nom}")).and_then(|o| DbcTable::parse(&o).ok());
        let Some(sorts) = lire("Spell.dbc") else {
            warn!("[metiers] Spell.dbc illisible");
            return t;
        };
        if sorts.field_count < 110 {
            warn!("[metiers] Spell.dbc a {} colonnes, disposition inconnue", sorts.field_count);
            return t;
        }
        let decalage = if sorts.field_count >= 239 { 6 } else { 0 };
        #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
        let mut fiches: HashMap<u32, (u32, u32, u32, Vec<(u32, u32)>)> = HashMap::new();
        let mut exigences: HashMap<u32, (u32, Vec<u32>, Vec<u32>)> = HashMap::new();
        let mut ouvrent_un_metier = std::collections::HashSet::new();
        for i in 0..sorts.record_count {
            let Some(r) = sorts.get_row_by_index(i) else { continue };
            let id = r.get_u32(0);
            if sorts.field_count == 234 {
                if r.get_u32(COL_POSTURES) != 0 {
                    t.postures.insert(id, r.get_u32(COL_POSTURES));
                } else if r.get_u32(COL_FAMILLE) == FAMILLE_DRUIDE {
                    // TSK-1097 : sort de druide sans masque (Instincts de survie 61336) : le serveur
                    // le refuse hors forme feline (AzerothCore `IsInFeralForm`) : chat, ours, ours redoutable.
                    t.postures.insert(id, FORMES_FELINES);
                }
                let classe = r.get_u32(COL_CLASSE_D_ARME);
                if classe != u32::MAX && r.get_u32(COL_SOUS_CLASSES_D_ARME) != 0 {
                    t.armes_requises.insert(id, (classe, r.get_u32(COL_SOUS_CLASSES_D_ARME)));
                }
            }
            for e in 0..3 {
                match r.get_u32(COL_EFFET + e) {
                    EFFET_CREER_OBJET => {
                        let objet = r.get_u32(COL_OBJET_CREE + decalage + e);
                        if objet == 0 {
                            continue;
                        }
                        let base = r.get_i32(COL_BASE + decalage + e);
                        let des = r.get_i32(COL_DES + e).max(1);
                        let de_de_base = if decalage > 0 { r.get_i32(COL_DE_DE_BASE + e).max(1) } else { 1 };
                        let composants = (0..8)
                            .map(|k| (r.get_u32(COL_COMPOSANT + k), r.get_u32(COL_QUANTITE + k)))
                            .filter(|&(c, n)| c != 0 && n != 0)
                            .collect();
                        fiches.insert(id, (objet, (base + de_de_base).max(1) as u32, (base + des).max(1) as u32, composants));
                        let non_nuls = |c: usize| (c..c + 2).map(|k| r.get_u32(k)).filter(|&v| v != 0).collect::<Vec<_>>();
                        exigences.insert(id, (r.get_u32(COL_FOCUS), non_nuls(COL_OUTIL_OBJET), non_nuls(COL_CATEGORIE_OUTIL + decalage)));
                        break;
                    }
                    // La ligne du metier ne vient pas de cet effet (valeur nulle
                    // pour First Aid, 3273) mais de `SkillLineAbility`.
                    EFFET_METIER => {
                        ouvrent_un_metier.insert(id);
                    }
                    _ => {}
                }
            }
        }
        // Verification de la disposition sur une recette connue : une erreur
        // de colonne ferait lire des composants absurdes sans rien signaler.
        if fiches.get(&3275).map(|f| (f.0, f.3.clone())) != Some((1251, vec![(2589, 1)])) {
            warn!("[metiers] Linen Bandage (3275) ne se lit pas comme attendu : disposition de Spell.dbc a revoir, recettes ignorees");
            return Self::default();
        }
        match lire("SkillLineAbility.dbc") {
            Some(a) if a.field_count >= 12 => {
                for i in 0..a.record_count {
                    let Some(r) = a.get_row_by_index(i) else { continue };
                    let sort = r.get_u32(2);
                    if ouvrent_un_metier.contains(&sort) {
                        t.sorts_de_metier.insert(sort, r.get_u32(1));
                    }
                    let Some((objet, min, max, composants)) = fiches.get(&sort).cloned() else { continue };
                    let (focus, outils_objets, outils_categories) = exigences.get(&sort).cloned().unwrap_or_default();
                    t.recettes.entry(sort).or_insert(Recette {
                        focus,
                        outils_objets,
                        outils_categories,
                        sort,
                        ligne: r.get_u32(1),
                        objet,
                        nombre_min: min,
                        nombre_max: max,
                        composants,
                        trivial_haut: r.get_u32(10),
                        trivial_bas: r.get_u32(11),
                    });
                }
            }
            _ => warn!("[metiers] SkillLineAbility.dbc illisible"),
        }
        if let Some(d) = lire("SpellFocusObject.dbc") {
            for i in 0..d.record_count {
                if let Some(r) = d.get_row_by_index(i) {
                    t.lieux.insert(r.get_u32(0), r.get_string(1).to_string());
                }
            }
        }
        // ID, nom (17 colonnes localisees), type en 18, masque en 19.
        if let Some(d) = lire("TotemCategory.dbc").filter(|d| d.field_count >= 20) {
            for i in 0..d.record_count {
                if let Some(r) = d.get_row_by_index(i) {
                    t.categories_outil.insert(r.get_u32(0), CategorieOutil { nom: r.get_string(1).to_string(), genre: r.get_u32(18), masque: r.get_u32(19) });
                }
            }
        }
        if let Some(d) = lire("SpellShapeshiftForm.dbc") {
            for i in 0..d.record_count {
                if let Some(r) = d.get_row_by_index(i) {
                    t.formes.insert(r.get_u32(0), r.get_string(2).to_string());
                }
            }
        }
        // Classe 0, sous-classe 1, nom d'affichage au singulier en 10 (« Shield », « Dagger »).
        if let Some(d) = lire("ItemSubClass.dbc").filter(|d| d.field_count >= 27) {
            for i in 0..d.record_count {
                if let Some(r) = d.get_row_by_index(i) {
                    t.sous_classes.insert((r.get_u32(0), r.get_u32(1)), r.get_string(10).to_string());
                }
            }
        }
        info!("[metiers] {} recettes, {} sorts de metier, {} lieux, {} categories d'outil", t.recettes.len(), t.sorts_de_metier.len(), t.lieux.len(), t.categories_outil.len());
        t
    }
}

/// Difficulte d'une recette pour un rang, comme le client la colore :
/// `optimal` (orange), `medium` (jaune), `easy` (vert), `trivial` (gris).
pub fn difficulte(r: &Recette, rang: u32) -> &'static str {
    if r.trivial_haut == 0 {
        return "trivial";
    }
    if rang >= r.trivial_haut {
        "trivial"
    } else if rang >= (r.trivial_bas + r.trivial_haut) / 2 {
        "easy"
    } else if rang >= r.trivial_bas {
        "medium"
    } else {
        "optimal"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linen Bandage : orange sous 30, jaune de 30 a 44, vert de 45 a 59,
    /// gris a partir de 60 (SkillLineAbility : bas 30, haut 60).
    #[test]
    fn difficulte_selon_le_rang() {
        let r = Recette { trivial_bas: 30, trivial_haut: 60, ..Default::default() };
        assert_eq!(difficulte(&r, 1), "optimal");
        assert_eq!(difficulte(&r, 30), "medium");
        assert_eq!(difficulte(&r, 45), "easy");
        assert_eq!(difficulte(&r, 60), "trivial");
    }

    /// TotemCategory.dbc 3.3.5a mesure : Blacksmith Hammer 162 (type 24, masque 4), Mining Pick
    /// 165 (24, 8), Hammer Pick 167 (24, 12) ; Runed Copper Rod 6 (3, 1), Runed Silver Rod 7 (3, 3).
    #[test]
    fn le_marteau_pioche_vaut_un_marteau_et_une_pioche() {
        let c = |genre, masque| CategorieOutil { nom: String::new(), genre, masque };
        let (marteau, pioche, marteau_pioche) = (c(24, 4), c(24, 8), c(24, 12));
        assert!(outil_convient(&marteau, &marteau_pioche) && outil_convient(&pioche, &marteau_pioche));
        assert!(!outil_convient(&marteau, &pioche));
        assert!(!outil_convient(&marteau_pioche, &marteau));
        assert!(outil_convient(&c(3, 1), &c(3, 3)), "une baguette d'argent vaut une baguette de cuivre");
        assert!(!outil_convient(&c(3, 3), &c(3, 1)));
    }

    /// Tables du client reel : Smelt Copper (2657) demande une forge, Copper Chain Belt (2661)
    /// une enclume et un marteau, Linen Bandage (3275) rien.
    #[test]
    fn les_outils_des_recettes_se_lisent_dans_les_tables_du_client() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let principal = std::path::Path::new(&dir);
        let enus = principal.join("enUS");
        let extra: Vec<&std::path::Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let Ok(mpq) = MpqSet::open(principal, &extra) else { return };
        let t = TablesDesMetiers::load(&mpq);
        let r = |s: u32| t.recettes.get(&s).cloned().unwrap_or_else(|| panic!("recette {s}"));
        assert_eq!((r(2657).focus, t.lieux.get(&3).map(String::as_str)), (3, Some("Forge")));
        assert_eq!((r(2661).focus, r(2661).outils_categories.clone()), (1, vec![162]));
        assert_eq!(t.categories_outil.get(&162), Some(&CategorieOutil { nom: "Blacksmith Hammer".into(), genre: 24, masque: 4 }));
        assert_eq!((r(3275).focus, r(3275).outils_objets.len(), r(3275).outils_categories.len()), (0, 0, 0));
    }

    /// TSK-1091 : « Must be in %s » et « Must have a %s equipped » se completent depuis les
    /// tables du client reel (campagne de nuit TSK-1071 : 35 messages restes avec leur `%s`).
    #[test]
    fn tsk1091_posture_et_objet_requis_se_nomment() {
        use crate::net_entities::{NameCache, PlayerStats};
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let principal = std::path::Path::new(&dir);
        let enus = principal.join("enUS");
        let extra: Vec<&std::path::Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let Ok(mpq) = MpqSet::open(principal, &extra) else { return };
        let t = TablesDesMetiers::load(&mpq);
        let (noms, stats) = (NameCache::default(), PlayerStats::default());
        let arg = |code, sort, args| argument_d_echec(code, sort, args, Some(&t), &noms, &stats);
        assert_eq!(arg(94, 7384, [0, 0]).as_deref(), Some("Battle Stance"), "Overpower");
        assert_eq!(arg(94, 72, [0, 0]).as_deref(), Some("Battle Stance, Defensive Stance"), "Shield Bash");
        assert_eq!(arg(29, 871, [4, 0x40]).as_deref(), Some("Shield"), "Shield Wall, du paquet");
        assert_eq!(arg(29, 53, [0, 0]).as_deref(), Some("Dagger"), "Backstab, du sort");
        // TSK-1096 : Frappe de sang (arme de melee) : chaque nom une seule fois.
        assert_eq!(arg(29, 49928, [0, 0]).as_deref(), Some("Axe, Mace, Polearm, Sword, Staff, Fist Weapon, Dagger, Spear"));
        assert_eq!(arg(94, 133, [0, 0]), None, "Fireball n'exige aucune forme");
        // TSK-1097 : Instincts de survie, sans masque dans la table : les formes felines.
        assert_eq!(arg(94, 61336, [0, 0]).as_deref(), Some("Cat Form, Bear Form, Dire Bear Form"));
    }

    /// Refus : le composant manquant se deduit des sacs quand le serveur ne le nomme pas ; le
    /// lieu vient du paquet ou de la recette.
    #[test]
    fn un_refus_nomme_le_composant_ou_le_lieu() {
        use crate::net_entities::{ItemInfo, NameCache, PlayerStats};
        let mut t = TablesDesMetiers::default();
        t.recettes.insert(3275, Recette { sort: 3275, composants: vec![(2589, 1)], ..Default::default() });
        t.recettes.insert(2657, Recette { sort: 2657, focus: 3, composants: vec![(2770, 1)], ..Default::default() });
        t.lieux.insert(3, "Forge".into());
        let mut noms = NameCache::default();
        noms.items.insert(2589, ItemInfo { name: "Linen Cloth".into(), ..Default::default() });
        let stats = PlayerStats::default();
        assert_eq!(argument_d_echec(100, 3275, [0, 0], Some(&t), &noms, &stats).as_deref(), Some("Linen Cloth"));
        assert_eq!(argument_d_echec(102, 2657, [3, 0], Some(&t), &noms, &stats).as_deref(), Some("Forge"));
        assert_eq!(argument_d_echec(102, 2657, [0, 0], Some(&t), &noms, &stats).as_deref(), Some("Forge"));
        assert_eq!(argument_d_echec(40, 3275, [0, 0], Some(&t), &noms, &stats), None);
    }

    /// Repetition : la suivante part sur `SPELL_GO`, un refus ou une interruption l'arrete.
    #[test]
    fn une_fabrication_repetee_s_arrete_sur_un_refus() {
        assert_eq!(suite_de_la_repetition(Some((3275, 2)), &[3275], &[]), (Some((3275, 1)), true));
        assert_eq!(suite_de_la_repetition(Some((3275, 0)), &[3275], &[]), (None, false));
        assert_eq!(suite_de_la_repetition(Some((3275, 2)), &[], &[3275]), (None, false));
        assert_eq!(suite_de_la_repetition(Some((3275, 2)), &[], &[133]), (Some((3275, 2)), false), "un autre sort refuse ne touche pas a la fabrication");
        assert_eq!(suite_de_la_repetition(None, &[3275], &[]), (None, false));
    }
}

/// La repetition apres les sorts aboutis et refuses de l'image : nouvel etat, et s'il faut
/// relancer le sort.
pub fn suite_de_la_repetition(en_cours: Option<(u32, u32)>, aboutis: &[u32], echoues: &[u32]) -> (Option<(u32, u32)>, bool) {
    let Some((sort, restantes)) = en_cours else { return (None, false) };
    if echoues.contains(&sort) {
        return (None, false);
    }
    if !aboutis.contains(&sort) {
        return (en_cours, false);
    }
    if restantes > 0 {
        (Some((sort, restantes - 1)), true)
    } else {
        (None, false)
    }
}

/// TSK-547 : ce qui complete le `%s` d'un refus de sort : composant manquant (100), lieu requis
/// (102), categories d'outil (130), objets requis (131). Sans argument du serveur, la recette le
/// dit : premier composant en defaut d'apres les sacs, lieu ou outils de la recette.
pub fn argument_d_echec(
    code: u8,
    sort: u32,
    args: [u32; 2],
    tables: Option<&TablesDesMetiers>,
    noms: &crate::net_entities::NameCache,
    stats: &crate::net_entities::PlayerStats,
) -> Option<String> {
    let recette = tables.and_then(|t| t.recettes.get(&sort));
    let nom_objet = |id: u32| noms.items.get(&id).map_or_else(|| format!("Item {id}"), |i| i.name.clone());
    let non_nuls = |v: Vec<u32>| v.into_iter().filter(|&x| x != 0).collect::<Vec<_>>();
    match code {
        100 => {
            let objet = if args[0] != 0 { Some(args[0]) } else { recette?.composants.iter().find(|&&(c, n)| nombre_porte(stats, noms, c) < n).map(|&(c, _)| c) };
            objet.map(nom_objet)
        }
        102 => {
            let lieu = if args[0] != 0 { args[0] } else { recette?.focus };
            tables?.lieux.get(&lieu).cloned()
        }
        130 => {
            let ids = non_nuls(if args != [0, 0] { args.to_vec() } else { recette?.outils_categories.clone() });
            let n: Vec<String> = ids.iter().filter_map(|c| tables?.categories_outil.get(c).map(|c| c.nom.clone())).collect();
            (!n.is_empty()).then(|| n.join(", "))
        }
        131 => {
            let ids = non_nuls(if args != [0, 0] { args.to_vec() } else { recette?.outils_objets.clone() });
            (!ids.is_empty()).then(|| ids.into_iter().map(nom_objet).collect::<Vec<_>>().join(", "))
        }
        // TSK-1091 : « Must be in %s » : les formes du masque `Stances` du sort.
        94 => {
            let t = tables?;
            let masque = *t.postures.get(&sort)?;
            let n: Vec<&str> = (1..=32).filter(|f| masque & (1 << (f - 1)) != 0).filter_map(|f| t.formes.get(&f).map(String::as_str)).filter(|n| !n.is_empty()).collect();
            (!n.is_empty()).then(|| n.join(", "))
        }
        // « Must have a %s equipped » : classe et masque du paquet, sinon ceux du sort.
        29..=31 => {
            let t = tables?;
            let (classe, masque) = if args[1] != 0 { (args[0], args[1]) } else { *t.armes_requises.get(&sort)? };
            // TSK-1096 : armes a une et a deux mains portent le meme nom (« Axe ») : une fois chacun.
            let mut n: Vec<&str> = Vec::new();
            for nom in (0..32).filter(|s| masque & (1 << s) != 0).filter_map(|s| t.sous_classes.get(&(classe, s)).map(String::as_str)) {
                if !nom.is_empty() && !n.contains(&nom) {
                    n.push(nom);
                }
            }
            (!n.is_empty()).then(|| n.join(", "))
        }
        _ => None,
    }
}

/// Etat du systeme entre deux images.
#[derive(Default)]
pub struct EtatMetiersLua {
    /// Ligne du metier ouvert.
    ligne: Option<u32>,
    dernier: Option<quest3d_lua::state::MetierLua>,
    /// Fabrication en cours : sort, fabrications restantes apres celle en vol.
    en_cours: Option<(u32, u32)>,
    demandes: std::collections::HashSet<u32>,
    signature: String,
}

/// Nombre d'exemplaires d'un objet dans le sac a dos et les sacs equipes.
fn nombre_porte(stats: &crate::net_entities::PlayerStats, noms: &crate::net_entities::NameCache, entree: u32) -> u32 {
    let sacs = stats.bag_items.iter().flatten().filter_map(|b| noms.container_slots.get(b)).flat_map(|s| s.iter().flatten());
    stats
        .backpack_items
        .iter()
        .flatten()
        .chain(sacs)
        .filter(|g| noms.item_guid_to_entry.get(g) == Some(&entree))
        .map(|g| noms.item_guid_to_count.get(g).copied().unwrap_or(1))
        .sum()
}

/// Ouvre la fenetre d'un metier quand le joueur lance son sort (le client le
/// fait sans le serveur), compose ses recettes, lance les fabrications.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn sync_lua_metiers_system(
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    tables: Option<Res<TablesDesMetiers>>,
    grimoire: Option<Res<crate::grimoire::TablesDuGrimoire>>,
    spellbook: Res<crate::spell_ui::Spellbook>,
    competences: Res<crate::skills::PlayerSkills>,
    noms: Res<crate::net_entities::NameCache>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    stats: Res<crate::net_entities::PlayerStats>,
    joueur: Res<crate::net_shared::LocalPlayerGuid>,
    (mut aboutis, mut echoues): (ResMut<SortsAboutis>, ResMut<SortsEchoues>),
    lieux_proches: (
        Option<Res<crate::noeuds_recolte::GabaritsObjets>>,
        Query<(&crate::net_entities::RemoteEntity, &Transform)>,
        Query<&Transform, With<crate::camera_follow::Avatar>>,
    ),
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    mut gui_state: ResMut<quest3d_gui::GuiState>,
    mut etat: Local<EtatMetiersLua>,
) {
    use crate::gui_host::UiFamily;
    use quest3d_lua::state::{IntentionMetier, MetierLua, RecetteLua};
    use quest3d_net::world::WorldCommand;

    let aboutis_cette_image = std::mem::take(&mut aboutis.0);
    let echoues_cette_image = std::mem::take(&mut echoues.0);
    if !registry.is_some_and(|r| r.is_lua(UiFamily::TradeSkill)) {
        return;
    }
    let (Some(runtime), Some(tables)) = (lua_runtime, tables) else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // Un sort de metier lance depuis le grimoire ouvre sa fenetre, sans
    // passer par le serveur (le client 3.3.5 ne lui envoie rien).
    {
        let mut st = engine.state.write();
        let mut ouvrir = None;
        st.pending_casts.retain(|(sort, _)| match tables.sorts_de_metier.get(sort) {
            Some(&ligne) => {
                ouvrir = Some(ligne);
                false
            }
            None => true,
        });
        if let Some(ligne) = ouvrir {
            etat.ligne = Some(ligne);
            st.metier_selection = 0;
        }
    }

    // Gestes.
    let gestes = std::mem::take(&mut engine.state.write().intentions_metier);
    for geste in gestes {
        match geste {
            IntentionMetier::Fabriquer { sort, nombre } => {
                info!("[metiers] fabrication de {sort} x{nombre}");
                world_conn.send(WorldCommand::CastSpell { spell_id: sort, target_guid: joueur.0 });
                etat.en_cours = Some((sort, nombre.saturating_sub(1)));
            }
            IntentionMetier::Arreter => etat.en_cours = None,
            IntentionMetier::Fermer => {
                etat.ligne = None;
                etat.en_cours = None;
            }
        }
    }
    // Repetition : la fabrication suivante part quand la precedente a abouti ; un refus ou une
    // interruption (composants manquants, deplacement, forge absente) l'arrete.
    let (suite, relancer) = suite_de_la_repetition(etat.en_cours, &aboutis_cette_image, &echoues_cette_image);
    if let Some((sort, _)) = etat.en_cours.filter(|(sort, _)| echoues_cette_image.contains(sort)) {
        info!("[metiers] fabrication de {sort} arretee (refus ou interruption)");
    }
    if let (true, Some((sort, restantes))) = (relancer, suite) {
        info!("[metiers] fabrication suivante de {sort} ({} restante(s))", restantes + 1);
        world_conn.send(WorldCommand::CastSpell { spell_id: sort, target_guid: joueur.0 });
    }
    etat.en_cours = suite;
    // Le compteur du cadre (`TradeSkillInputBox`) suit les fabrications restantes.
    let repetitions = etat.en_cours.map_or(0, |(_, r)| r + 1);
    let recompte = {
        let mut st = engine.state.write();
        let change = st.metier_repetitions != repetitions;
        st.metier_repetitions = repetitions;
        change
    };
    if recompte && etat.dernier.is_some() {
        let _ = engine.fire_event("UPDATE_TRADESKILL_RECAST", &[]);
    }

    // Outils requis : lieu a portee (objet du monde de type 8, `SPELL_FOCUS`, de ce lieu, dans
    // son rayon), objet ou outil de la bonne categorie porte ou equipe.
    let (gabarits, objets_q, avatar_q) = lieux_proches;
    let position = avatar_q.single().ok().map(|t| t.translation);
    let lieu_a_portee = |focus: u32| -> bool {
        let (Some(g), Some(p)) = (gabarits.as_deref(), position) else { return false };
        objets_q.iter().any(|(r, t)| {
            noms.gameobject_guid_to_entry
                .get(&r.guid)
                .and_then(|e| g.par_entree.get(e))
                .is_some_and(|i| i.go_type == 8 && i.data[0] == focus && t.translation.distance(p) <= (i.data[1].max(1) as f32).max(5.0))
        })
    };
    let portes: Vec<u32> = {
        let sacs = stats.bag_items.iter().flatten().filter_map(|b| noms.container_slots.get(b)).flat_map(|s| s.iter().flatten());
        stats.backpack_items.iter().flatten().chain(stats.equipped_items.iter().flatten()).chain(sacs).filter_map(|g| noms.item_guid_to_entry.get(g).copied()).collect()
    };
    let outils_de = |r: &Recette| -> Vec<(String, bool)> {
        let mut v = Vec::new();
        if r.focus != 0 {
            v.push((tables.lieux.get(&r.focus).cloned().unwrap_or_else(|| format!("Focus {}", r.focus)), lieu_a_portee(r.focus)));
        }
        for &o in &r.outils_objets {
            v.push((noms.items.get(&o).map_or_else(|| format!("Item {o}"), |i| i.name.clone()), portes.contains(&o)));
        }
        for &c in &r.outils_categories {
            let Some(requise) = tables.categories_outil.get(&c) else { continue };
            let a = portes.iter().any(|e| noms.item_totem_category.get(e).and_then(|k| tables.categories_outil.get(k)).is_some_and(|outil| outil_convient(requise, outil)));
            v.push((requise.nom.clone(), a));
        }
        v
    };

    // Le metier ouvert, compose depuis les sorts connus et les sacs.
    let metier = etat.ligne.map(|ligne| {
        let (rang, rang_max) = competences
            .skills
            .get(&ligne)
            .map_or((0, 0), |c| (c.current_value as u32, c.max_value as u32));
        let mut recettes: Vec<RecetteLua> = spellbook
            .known_spells
            .iter()
            .filter_map(|s| tables.recettes.get(s))
            .filter(|r| r.ligne == ligne)
            .map(|r| {
                let mut nom_objet = |id: u32| -> (String, String) {
                    let info = noms.items.get(&id).filter(|i| i.du_serveur);
                    if info.is_none() && etat.demandes.insert(id) {
                        world_conn.send(WorldCommand::QueryItem { entry: id, guid: 0 });
                    }
                    let icone = info
                        .and_then(|i| icones.as_deref().and_then(|c| c.get_item_icon_name(i.display_id)))
                        .map(|n| format!("Interface\\Icons\\{n}"))
                        .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
                    (info.map_or_else(|| format!("Item {id}"), |i| i.name.clone()), icone)
                };
                let (nom, icone) = nom_objet(r.objet);
                let composants: Vec<(String, String, u32, u32)> = r
                    .composants
                    .iter()
                    .map(|&(id, requis)| {
                        let (n, i) = nom_objet(id);
                        (n, i, requis, nombre_porte(&stats, &noms, id))
                    })
                    .collect();
                let fabricables = composants.iter().map(|c| c.3 / c.2.max(1)).min().unwrap_or(0);
                let niveau = noms.items.get(&r.objet).and_then(|i| i.required_level).unwrap_or(0);
                RecetteLua {
                    outils: outils_de(r),
                    niveau,
                    sort: r.sort,
                    objet: r.objet,
                    nom,
                    icone,
                    difficulte: difficulte(r, rang).into(),
                    nombre_min: r.nombre_min,
                    nombre_max: r.nombre_max,
                    composants,
                    fabricables,
                }
            })
            .collect();
        // Plus difficiles d'abord, comme le client, puis par nom.
        let ordre = |d: &str| ["optimal", "medium", "easy", "trivial"].iter().position(|x| *x == d).unwrap_or(4);
        recettes.sort_by(|a, b| ordre(&a.difficulte).cmp(&ordre(&b.difficulte)).then(a.nom.cmp(&b.nom)));
        let nom = grimoire.as_deref().and_then(|g| g.nom_de_ligne(ligne)).unwrap_or_default().to_string();
        MetierLua { nom, rang, rang_max, recettes }
    });

    // Un filtre change (`TradeSkillOnlyShowMakeable`, recherche) : la liste se refait.
    if std::mem::take(&mut engine.state.write().metier_filtre_change) && etat.dernier.is_some() {
        info!("[metiers] TRADE_SKILL_FILTER_UPDATE");
        if let Err(e) = engine.fire_event("TRADE_SKILL_FILTER_UPDATE", &[]) {
            warn!("[metiers] TRADE_SKILL_FILTER_UPDATE en echec : {e}");
        }
    }
    if metier != etat.dernier {
        let ouvre = etat.dernier.is_none() && metier.is_some();
        let ferme = etat.dernier.is_some() && metier.is_none();
        etat.dernier = metier.clone();
        {
            let mut st = engine.state.write();
            if ouvre && st.metier_selection == 0 && metier.as_ref().is_some_and(|m| !m.recettes.is_empty()) {
                st.metier_selection = 1;
            }
            st.metier = metier;
        }
        let ev = if ouvre { "TRADE_SKILL_SHOW" } else if ferme { "TRADE_SKILL_CLOSE" } else { "TRADE_SKILL_UPDATE" };
        info!("[metiers] {ev}");
        if let Err(e) = engine.fire_event(ev, &[]) {
            warn!("[metiers] {ev} en echec : {e}");
        }
    }

    // Reexport pendant que la fenetre est ouverte.
    let signature: String = engine
        .lua
        .load("if not (TradeSkillFrame and TradeSkillFrame:IsShown()) then return 'ferme' end return GetTradeSkillSelectionIndex() .. ':' .. (__generation_affichage or 0)")
        .eval()
        .unwrap_or_default();
    let signature = format!("{signature}|{:?}", etat.dernier.as_ref().map(|m| (m.rang, m.recettes.iter().map(|r| (&r.nom, r.fabricables)).collect::<Vec<_>>())));
    if signature == etat.signature {
        return;
    }
    etat.signature = signature;
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::TradeSkill.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}
