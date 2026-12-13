//! TSK-645 -- Les arbres de talents, lus du client.
//!
//! `Talent.dbc` donne la grille (onglet, rangee, colonne, sorts de chaque rang,
//! prerequis) et `TalentTab.dbc` les trois onglets de chaque classe (nom, masque
//! de classe, ordre, fond). Decalages de champs d'apres AzerothCore (`TalentEntry`, `TalentTabEntry`,
//! `DBCStructure.h`) et WoWDBDefs.
//!
//! Deux dispositions coexistent sur cette machine et se lisent **aux memes
//! decalages** pour `Talent.dbc` (WotLK 3.3.5a : 23 champs, 892 lignes ;
//! vanilla/Turtle : 21 champs, 432 lignes -- seuls les deux `CategoryMask` de
//! fin manquent). `TalentTab.dbc`, lui, differe : son bloc de noms localises
//! passe de 8 a 16 langues, ce qui decale tout ce qui suit.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::Resource;

use quest3d_lua::state::{TalentData, TalentTabData};
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

use crate::icon_cache::IconCache;

/// Un onglet d'arbre (`TalentTab.dbc`) : « Armes », « Fureur », « Protection ».
#[derive(Debug, Clone)]
pub struct TalentTabEntry {
    pub id: u32,
    pub name: String,
    /// Bit `1 << (class_id - 1)` des classes qui voient cet onglet.
    pub class_mask: u32,
    pub order_index: u32,
    /// `SpellIcon.dbc` : l'icone de l'onglet, celle que le client pose sur ses
    /// trois boutons lateraux.
    pub spell_icon_id: u32,
    /// Nom de la texture de fond, sans chemin (`WarriorArms`).
    pub background: String,
    /// TSK-807 : `PetTalentMask`, bit n = famille de talent n (0 Ferocite, 1 Tenacite, 2 Ruse).
    pub pet_talent_mask: u32,
}

/// Un talent (`Talent.dbc`), a sa place dans la grille de son onglet.
#[derive(Debug, Clone)]
pub struct TalentEntry {
    pub id: u32,
    pub tab_id: u32,
    /// Rangee, 0-based. Chaque rangee demande `row * 5` points dans l'arbre.
    pub row: u32,
    pub column: u32,
    /// Sort appris a chaque rang, dans l'ordre. Sa longueur **est** le rang
    /// maximum : le DBC reserve neuf cases et laisse a zero celles qui ne
    /// servent pas.
    pub rank_spells: Vec<u32>,
    /// Talents a avoir appris avant celui-ci, et a quel rang. `0` = pas de
    /// prerequis.
    pub prereq_talent: [u32; 3],
    pub prereq_rank: [u32; 3],
}

impl TalentEntry {
    pub fn max_rank(&self) -> u32 {
        self.rank_spells.len() as u32
    }
}

#[derive(Debug, Clone, Default)]
pub struct TalentCatalog {
    pub tabs: Vec<TalentTabEntry>,
    pub talents: Vec<TalentEntry>,
    pub glyph_properties: HashMap<u32, GlyphPropertyEntry>,
}

/// Propriétés d'un glyphe (`GlyphProperties.dbc`) -- TSK-647.
#[derive(Debug, Clone)]
pub struct GlyphPropertyEntry {
    pub id: u32,
    pub spell_id: u32,
    /// 0 = Major, 1 = Minor
    pub type_flags: u32,
    pub spell_icon_id: u32,
}

/// Decalages de `TalentTab.dbc` : `(nom, masque de classe, ordre, fond)`.
///
/// Le nom occupe un bloc de chaines localisees suivi d'un masque de langues :
/// 8 langues + 1 en vanilla (champs 1..9), 16 + 1 en WotLK (champs 1..17).
/// Tout ce qui suit glisse d'autant. Le nombre de champs suffit a trancher --
/// meme methode que `icon_cache::spell_dbc_field_offsets`.
fn talent_tab_field_offsets(field_count: usize) -> (usize, usize, usize, usize) {
    if field_count >= 20 {
        (1, 20, 22, 23)
    } else {
        (1, 12, 13, 14)
    }
}

impl TalentCatalog {
    /// Lit les deux tables deja ouvertes. Separe de la lecture MPQ pour rester
    /// mesurable sur des fichiers poses a cote.
    pub fn from_dbc(talent: &DbcTable, talent_tab: &DbcTable) -> Self {
        let (f_name, f_class, f_order, f_background) =
            talent_tab_field_offsets(talent_tab.field_count);

        let mut tabs = Vec::new();
        for i in 0..talent_tab.record_count {
            let Some(row) = talent_tab.get_row_by_index(i) else {
                continue;
            };
            let id = row.get_u32(0);
            if id == 0 {
                continue;
            }
            tabs.push(TalentTabEntry {
                id,
                name: row.get_string(f_name).to_string(),
                class_mask: row.get_u32(f_class),
                order_index: row.get_u32(f_order),
                // L'icone precede de deux champs le masque de classe dans les
                // deux dispositions (`SpellIconID`, `RaceMask`, `ClassMask`).
                spell_icon_id: row.get_u32(f_class - 2),
                background: row.get_string(f_background).to_string(),
                pet_talent_mask: row.get_u32(f_class + 1),
            });
        }

        let mut talents = Vec::new();
        for i in 0..talent.record_count {
            let Some(row) = talent.get_row_by_index(i) else {
                continue;
            };
            let id = row.get_u32(0);
            if id == 0 {
                continue;
            }
            // Neuf cases de rang (champs 4..12), puis trois prerequis et leurs
            // rangs. On s'arrete au dernier sort non nul : c'est le rang max.
            let mut rank_spells: Vec<u32> = (0..9).map(|r| row.get_u32(4 + r)).collect();
            while rank_spells.last() == Some(&0) {
                rank_spells.pop();
            }
            talents.push(TalentEntry {
                id,
                tab_id: row.get_u32(1),
                row: row.get_u32(2),
                column: row.get_u32(3),
                rank_spells,
                prereq_talent: [row.get_u32(13), row.get_u32(14), row.get_u32(15)],
                prereq_rank: [row.get_u32(16), row.get_u32(17), row.get_u32(18)],
            });
        }

        Self {
            tabs,
            talents,
            glyph_properties: HashMap::new(),
        }
    }

    /// Charge `GlyphProperties.dbc`.
    pub fn load_glyph_properties(&mut self, table: &DbcTable) {
        for i in 0..table.record_count {
            let Some(row) = table.get_row_by_index(i) else {
                continue;
            };
            let id = row.get_u32(0);
            if id == 0 {
                continue;
            }
            self.glyph_properties.insert(
                id,
                GlyphPropertyEntry {
                    id,
                    spell_id: row.get_u32(1),
                    type_flags: row.get_u32(2),
                    spell_icon_id: row.get_u32(3),
                },
            );
        }
    }

    /// Lit les tables du client monte. `None` si l'une manque : un demi
    /// catalogue afficherait des arbres vides sans dire pourquoi.
    pub fn from_mpq(mpq: &Arc<MpqSet>) -> Option<Self> {
        let talent = DbcTable::parse(&mpq.read(r"DBFilesClient\Talent.dbc")?).ok()?;
        let talent_tab = DbcTable::parse(&mpq.read(r"DBFilesClient\TalentTab.dbc")?).ok()?;
        let mut cat = Self::from_dbc(&talent, &talent_tab);
        if let Some(data) = mpq.read(r"DBFilesClient\GlyphProperties.dbc") {
            if let Ok(table) = DbcTable::parse(&data) {
                cat.load_glyph_properties(&table);
            }
        }
        Some(cat)
    }

    /// Les onglets d'une classe, dans l'ordre ou le client les affiche.
    pub fn tabs_for_class(&self, class_id: u8) -> Vec<&TalentTabEntry> {
        if class_id == 0 {
            return Vec::new();
        }
        let masque = 1u32 << (class_id - 1);
        let mut onglets: Vec<&TalentTabEntry> = self
            .tabs
            .iter()
            // TSK-1347 : la table 4.4 garde des onglets perimes ou d'apercu (« [Vieux LK] Armes », « [Aperçu CC] … »,
            // talents de guilde) au rang d'affichage negatif ; seuls les rangs 0 a 2 sont les arbres de la classe.
            .filter(|t| t.class_mask & masque != 0 && (t.order_index as i32) >= 0)
            .collect();
        onglets.sort_by_key(|t| (t.order_index, t.id));
        onglets
    }

    /// TSK-807 : les onglets d'un familier, selon le `PetTalentType` de sa famille.
    pub fn tabs_for_pet(&self, talent_type: i32) -> Vec<&TalentTabEntry> {
        if !(0..32).contains(&talent_type) {
            return Vec::new();
        }
        let mut onglets: Vec<&TalentTabEntry> =
            self.tabs.iter().filter(|t| t.class_mask == 0 && t.pet_talent_mask & (1 << talent_type) != 0).collect();
        onglets.sort_by_key(|t| (t.order_index, t.id));
        onglets
    }

    /// Les talents d'un onglet, dans l'ordre de lecture de la grille. C'est
    /// cet ordre qui donne l'index attendu par `GetTalentInfo`.
    pub fn talents_of_tab(&self, tab_id: u32) -> Vec<&TalentEntry> {
        let mut liste: Vec<&TalentEntry> =
            self.talents.iter().filter(|t| t.tab_id == tab_id).collect();
        liste.sort_by_key(|t| (t.row, t.column, t.id));
        liste
    }
}

/// TSK-645 / TSK-647 -- Ce que le serveur dit des talents et glyphes du personnage
/// (`SMSG_TALENTS_INFO`). Rien ici ne vient du client : ni nom, ni icone, ni
/// grille -- seulement des identifiants de `Talent.dbc` / `GlyphProperties.dbc` et leur rang.
#[derive(Debug, Clone, Default, Resource)]
pub struct PlayerTalents {
    /// `id de talent -> rang` du groupe actif, 1-based comme `GetTalentInfo`.
    pub learned_ranks: HashMap<u32, u32>,
    pub unspent_points: u32,
    pub num_groups: u32,
    /// Groupe actif, 1-based comme `GetActiveTalentGroup`.
    pub active_group: u32,
    /// Identifiants de glyphes pour chaque groupe (index 0-based).
    pub group_glyphs: Vec<Vec<u16>>,
    /// TSK-1347 : arbre principal de chaque groupe (Cata, `TalentTab.ID`, 0 si aucun ; index 0-based).
    pub arbres_principaux: Vec<u32>,
    /// TSK-1362 : rangs de chaque groupe (`id -> rang`, 1-based ; index 0-based), pour afficher la specialisation inactive.
    pub rangs_des_groupes: Vec<HashMap<u32, u32>>,
    /// TSK-807 : talents du familier actif (`id -> rang`, 1-based) et points libres.
    pub familier_rangs: HashMap<u32, u32>,
    pub familier_points: u32,
}

impl PlayerTalents {
    /// Retient le groupe actif et les glyphes du paquet.
    pub fn appliquer(&mut self, info: &quest3d_net::world::talents::TalentsInfo) {
        self.unspent_points = info.unspent_points;
        self.num_groups = info.group_count.max(1);
        self.active_group = info.active_group.max(1);
        self.learned_ranks.clear();
        self.group_glyphs = info.groups.iter().map(|g| g.glyphs.clone()).collect();
        self.arbres_principaux = info.groups.iter().map(|g| g.primary_tree).collect();
        self.rangs_des_groupes = info.groups.iter().map(|g| g.talents.iter().copied().collect()).collect();
        if let Some(groupe) = info.groups.get(self.active_group as usize - 1) {
            for &(id, rang) in &groupe.talents {
                self.learned_ranks.insert(id, rang);
            }
        }
    }
}

/// TSK-647 -- Construit les 6 etats d'emplacements de glyphes pour un groupe et
/// un niveau donnes.
///
/// L'ouverture d'un emplacement est decidee **ici**, et c'est definitif : le
/// serveur ne la dit jamais. `Player::BuildPlayerTalentsInfoData` n'ecrit que
/// le nombre d'emplacements puis six `u16` d'identifiants de glyphe -- rien sur
/// leur deverrouillage. Le client 3.3.5a le deduit lui aussi, des paliers de
/// niveau de WotLK : 15/30/80 pour les majeurs (1, 3, 5), 15/50/70 pour les
/// mineurs (2, 4, 6).
pub fn glyphes_du_groupe(
    catalogue: &TalentCatalog,
    glyph_ids: &[u16],
    player_level: u32,
    icones: &IconCache,
) -> Vec<quest3d_lua::state::GlyphSocketData> {
    let mut sockets = quest3d_lua::state::glyphes_wotlk_par_defaut();
    for (i, socket) in sockets.iter_mut().enumerate() {
        let socket_id = (i + 1) as u32;
        socket.enabled = match socket_id {
            1 | 2 => player_level >= 15,
            3 => player_level >= 30,
            4 => player_level >= 50,
            5 => player_level >= 80,
            6 => player_level >= 70,
            _ => false,
        };
        let glyph_id = glyph_ids.get(i).copied().unwrap_or(0) as u32;
        if glyph_id > 0 {
            if let Some(prop) = catalogue.glyph_properties.get(&glyph_id) {
                socket.spell_id = Some(prop.spell_id);
                socket.glyph_type = if prop.type_flags == 1 { 2 } else { 1 };
                socket.icon = icones
                    .get_icon_path_by_icon_id(prop.spell_icon_id)
                    .map(|s| s.to_string())
                    .or_else(|| {
                        icones
                            .get_spell_icon_name(prop.spell_id)
                            .map(|n| format!("Interface\\Icons\\{n}"))
                    });
                socket.name = icones.get_spell_name(prop.spell_id).map(|s| s.to_string());
                socket.tooltip = icones.get_spell_description(prop.spell_id).map(|s| s.to_string());
            }
        }
    }
    sockets
}

/// TSK-645 -- Le pont entre le catalogue DBC et l'etat que lit le FrameXML.
///
/// `rangs_appris` porte ce que le serveur a confirme (`SMSG_TALENTS_INFO`) :
/// `id de talent -> rang`. Les rangs inconnus valent zero, et l'apercu part du
/// rang appris.
pub fn arbres_de_la_classe(
    catalogue: &TalentCatalog,
    class_id: u8,
    icones: &IconCache,
    rangs_appris: &HashMap<u32, u32>,
) -> Vec<TalentTabData> {
    arbres_des_onglets(catalogue, catalogue.tabs_for_class(class_id), icones, rangs_appris)
}

/// TSK-807 : les arbres du familier d'une famille (`PetTalentType`).
pub fn arbres_du_familier(
    catalogue: &TalentCatalog,
    talent_type: i32,
    icones: &IconCache,
    rangs_appris: &HashMap<u32, u32>,
) -> Vec<TalentTabData> {
    arbres_des_onglets(catalogue, catalogue.tabs_for_pet(talent_type), icones, rangs_appris)
}

fn arbres_des_onglets(
    catalogue: &TalentCatalog,
    onglets: Vec<&TalentTabEntry>,
    icones: &IconCache,
    rangs_appris: &HashMap<u32, u32>,
) -> Vec<TalentTabData> {
    onglets
        .into_iter()
        .map(|onglet| {
            let talents = catalogue.talents_of_tab(onglet.id);
            // Les prerequis se disent en coordonnees de grille, pas en
            // identifiants : le FrameXML y trace ses fleches. Il faut donc
            // pouvoir retrouver la case d'un talent par son id.
            let case: HashMap<u32, (u32, u32)> = talents
                .iter()
                .map(|t| (t.id, (t.row + 1, t.column + 1)))
                .collect();

            TalentTabData {
                id: onglet.id,
                name: onglet.name.clone(),
                description: String::new(),
                // TSK-1347 : en 4.4 le champ d'icone de `TalentTab` est un FileDataID (pas de `SpellIcon.dbc`).
                icon: match icones.get_icon_path_by_icon_id(onglet.spell_icon_id) {
                    Some(p) => p.to_string(),
                    None if onglet.spell_icon_id != 0 && crate::mode_cata::actif() => format!("Interface\\Icons\\fdid:{}", onglet.spell_icon_id),
                    None => "Interface\\Icons\\INV_Misc_QuestionMark".to_string(),
                },
                background: onglet.background.clone(),
                talents: talents
                    .iter()
                    .map(|t| {
                        let rang = rangs_appris.get(&t.id).copied().unwrap_or(0);
                        // Nom et icone viennent du sort du premier rang : un
                        // talent n'a ni l'un ni l'autre en propre.
                        let sort = t.rank_spells.first().copied().unwrap_or(0);
                        TalentData {
                            id: t.id,
                            name: icones.get_spell_name(sort).unwrap_or_default().to_string(),
                            icon: icones
                                .get_spell_icon_name(sort)
                                .map(|n| format!("Interface\\Icons\\{n}"))
                                .unwrap_or_else(|| {
                                    "Interface\\Icons\\INV_Misc_QuestionMark".to_string()
                                }),
                            tier: t.row + 1,
                            column: t.column + 1,
                            current_rank: rang,
                            max_rank: t.max_rank(),
                            // `Talent.dbc` ne porte aucune marque de talent
                            // d'exception : toujours faux.
                            is_exceptional: false,
                            prereqs: t
                                .prereq_talent
                                .iter()
                                .zip(t.prereq_rank.iter())
                                .filter(|(id, _)| **id != 0)
                                .filter_map(|(id, rang_requis)| {
                                    let (tier, colonne) = *case.get(id)?;
                                    // `PrereqRank` est 0-based dans le DBC :
                                    // zero veut dire « premier rang », pas
                                    // « aucun rang » -- sans ce decalage, tout
                                    // prerequis passerait pour satisfait.
                                    let atteint = rangs_appris.get(id).copied().unwrap_or(0) > *rang_requis;
                                    Some((tier, colonne, atteint))
                                })
                                .collect(),
                            preview_rank: rang,
                            // L'infobulle montre le texte du rang survole,
                            // puis celui du rang suivant : chaque rang a son
                            // propre sort, donc sa propre description.
                            rank_descriptions: t
                                .rank_spells
                                .iter()
                                .map(|sort| {
                                    icones.get_spell_description(*sort).unwrap_or_default().to_string()
                                })
                                .collect(),
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les deux dispositions rencontrees ici, lues sur les vrais fichiers du
    /// client. Le test se tait si le client n'est pas monte sur cette machine
    /// -- mais quand il l'est, il mesure le parsing, pas la forme du code.
    fn catalogue_depuis(dossier: &str) -> Option<TalentCatalog> {
        let talent = quest3d_plateforme::fs::read(format!("{dossier}/Talent.dbc"))
            .or_else(|_| quest3d_plateforme::fs::read(format!("{dossier}/talent.dbc")))
            .ok()?;
        let tab = quest3d_plateforme::fs::read(format!("{dossier}/TalentTab.dbc"))
            .or_else(|_| quest3d_plateforme::fs::read(format!("{dossier}/talenttab.dbc")))
            .ok()?;
        Some(TalentCatalog::from_dbc(
            &DbcTable::parse(&talent).ok()?,
            &DbcTable::parse(&tab).ok()?,
        ))
    }

    /// TSK-1451 : les DBC du client WotLK (`QUEST3D_MPQ_CLIENT`), lus dans ses MPQ.
    fn catalogue_du_client_wotlk() -> Option<TalentCatalog> {
        let data = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT")?;
        let client = quest3d_assets::detecter_le_client(std::path::Path::new(&data)).ok()?;
        let set = quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).ok()?;
        let talent = set.read(r"DBFilesClient\Talent.dbc")?;
        let tab = set.read(r"DBFilesClient\TalentTab.dbc")?;
        Some(TalentCatalog::from_dbc(&DbcTable::parse(&talent).ok()?, &DbcTable::parse(&tab).ok()?))
    }

    #[test]
    fn les_arbres_du_guerrier_wotlk_sortent_du_dbc() {
        let Some(catalogue) = catalogue_du_client_wotlk() else {
            eprintln!("client WotLK absent : mesure impossible, test neutre");
            return;
        };

        assert_eq!(catalogue.tabs.len(), 33, "3 onglets pour 11 classes");

        let noms: Vec<&str> = catalogue
            .tabs_for_class(1)
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(noms, ["Arms", "Fury", "Protection"]);

        let arms = catalogue.tabs_for_class(1)[0];
        assert_eq!(arms.background, "WarriorArms");
        let talents = catalogue.talents_of_tab(arms.id);
        assert_eq!(talents.len(), 31);
        assert_eq!(
            (talents[0].row, talents[0].column),
            (0, 0),
            "le premier talent de la grille est en haut a gauche"
        );

        // Un talent a cinq rangs, un autre a deux : le rang max se deduit des
        // sorts poses, pas d'un champ dedie.
        assert!(catalogue.talents.iter().any(|t| t.max_rank() == 5));
        assert!(catalogue.talents.iter().any(|t| t.max_rank() == 2));
        // Les prerequis existent vraiment dans l'arbre.
        assert!(catalogue
            .talents
            .iter()
            .any(|t| t.prereq_talent[0] != 0 && t.prereq_rank[0] != 0));
    }

    /// La disposition vanilla/Turtle : `TalentTab.dbc` n'a que 15 champs, et
    /// lire le masque de classe au decalage WotLK rendrait des onglets vides.
    #[test]
    fn les_arbres_vanilla_se_lisent_a_leurs_propres_decalages() {
        let Some(catalogue) = catalogue_depuis(&quest3d_mpq::wow("servers/TurtleWoW 1172/data/dbc"))
        else {
            eprintln!("client Turtle absent : mesure impossible, test neutre");
            return;
        };

        assert_eq!(catalogue.tabs.len(), 27, "3 onglets pour 9 classes");
        let noms: Vec<&str> = catalogue
            .tabs_for_class(1)
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(noms, ["Arms", "Fury", "Protection"]);
        assert!(!catalogue.talents_of_tab(catalogue.tabs_for_class(1)[0].id).is_empty());
    }
}

#[cfg(test)]
mod pont {
    use super::*;

    /// Le pont, sur le client reellement monte sur cette machine : les onglets
    /// du guerrier doivent sortir nommes, illustres, et leurs prerequis dits
    /// en coordonnees de grille. Un catalogue sans `IconCache` rendrait des
    /// noms vides -- c'est ce que ce test refuse.
    #[test]
    fn les_arbres_passent_du_dbc_a_l_etat_lua() {
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else {
            eprintln!("aucun client MPQ monte : mesure impossible, test neutre");
            return;
        };
        let sans_extra: [std::path::PathBuf; 0] = [];
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &sans_extra) else {
            eprintln!("archives illisibles : mesure impossible, test neutre");
            return;
        };
        let Some(catalogue) = TalentCatalog::from_mpq(&Arc::new(mpq)) else {
            eprintln!("Talent.dbc absent de ce client : test neutre");
            return;
        };
        let icones = IconCache::new();

        let arbres = arbres_de_la_classe(&catalogue, 1, &icones, &HashMap::new());
        assert_eq!(arbres.len(), 3, "le guerrier a trois arbres");
        assert!(!arbres[0].talents.is_empty());
        assert!(
            arbres[0].talents.iter().all(|t| !t.name.is_empty()),
            "des talents sortent sans nom : le sort de premier rang n'est pas resolu"
        );
        assert!(
            arbres[0].talents.iter().all(|t| t.tier >= 1 && t.column >= 1),
            "la grille doit etre 1-based comme celle du FrameXML"
        );
        // Les prerequis existent et pointent vers une case, pas un identifiant.
        let avec_prereq: Vec<_> = arbres
            .iter()
            .flat_map(|a| a.talents.iter())
            .filter(|t| !t.prereqs.is_empty())
            .collect();
        assert!(!avec_prereq.is_empty(), "aucun prerequis traduit");
        for t in &avec_prereq {
            for (tier, colonne, atteint) in &t.prereqs {
                assert!(*tier >= 1 && *colonne >= 1);
                assert!(!atteint, "rien n'est appris : aucun prerequis ne peut etre atteint");
            }
        }
    }
}

#[cfg(test)]
mod paquet_du_serveur {
    use super::*;
    use quest3d_net::world::talents::{TalentGroup, TalentsInfo};

    /// Le fil porte les deux specialisations ; l'ecran n'en montre qu'une.
    /// Les fondre donnerait des rangs appris dans la mauvaise, et un total de
    /// points depense qui ne correspondrait a aucun des deux arbres.
    #[test]
    fn seul_le_groupe_actif_alimente_la_grille() {
        let info = TalentsInfo {
            unspent_points: 12,
            group_count: 2,
            active_group: 2,
            groups: vec![
                TalentGroup { talents: vec![(1, 5)], glyphs: Vec::new(), primary_tree: 0 },
                TalentGroup { talents: vec![(2, 3)], glyphs: Vec::new(), primary_tree: 0 },
            ],
        };

        let mut etat = PlayerTalents::default();
        etat.appliquer(&info);

        assert_eq!(etat.unspent_points, 12);
        assert_eq!(etat.active_group, 2);
        assert_eq!(etat.learned_ranks.get(&2), Some(&3));
        assert_eq!(etat.learned_ranks.get(&1), None, "le groupe inactif ne doit pas deteindre");
    }

    /// Un second paquet remplace le premier : un talent desappris (reset de
    /// talents) doit disparaitre, pas rester au rang de la veille.
    #[test]
    fn un_second_paquet_remplace_le_premier() {
        let mut etat = PlayerTalents::default();
        etat.appliquer(&TalentsInfo {
            unspent_points: 0,
            group_count: 1,
            active_group: 1,
            groups: vec![TalentGroup { talents: vec![(1, 5), (2, 1)], glyphs: Vec::new(), primary_tree: 0 }],
        });
        etat.appliquer(&TalentsInfo {
            unspent_points: 51,
            group_count: 1,
            active_group: 1,
            groups: vec![TalentGroup { talents: Vec::new(), glyphs: Vec::new(), primary_tree: 0 }],
        });

        assert!(etat.learned_ranks.is_empty(), "le reset de talents n'a pas vide la grille");
        assert_eq!(etat.unspent_points, 51);
    }

    #[test]
    fn test_glyphes_du_groupe_unlock_and_properties() {
        let mut cat = TalentCatalog::default();
        cat.glyph_properties.insert(
            123,
            GlyphPropertyEntry {
                id: 123,
                spell_id: 58098,
                type_flags: 0, // Major
                spell_icon_id: 999,
            },
        );

        let icones = IconCache::new();

        // Level 10: all locked
        let sockets_lvl10 = glyphes_du_groupe(&cat, &[123, 0, 0, 0, 0, 0], 10, &icones);
        assert_eq!(sockets_lvl10.len(), 6);
        assert!(!sockets_lvl10[0].enabled);

        // Level 15: slot 1 (Major) and slot 2 (Minor) unlocked
        let sockets_lvl15 = glyphes_du_groupe(&cat, &[123, 0, 0, 0, 0, 0], 15, &icones);
        assert!(sockets_lvl15[0].enabled);
        assert!(sockets_lvl15[1].enabled);
        assert!(!sockets_lvl15[2].enabled);
        assert_eq!(sockets_lvl15[0].glyph_type, 1);
        assert_eq!(sockets_lvl15[0].spell_id, Some(58098));

        // Level 80: all 6 slots unlocked
        let sockets_lvl80 = glyphes_du_groupe(&cat, &[123, 0, 0, 0, 0, 0], 80, &icones);
        assert!(sockets_lvl80.iter().all(|s| s.enabled));
    }
}
