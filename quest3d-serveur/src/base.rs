//! TSK-984 : acces a la base SQLite extraite d'AzerothCore par `scripts/importer_acore.py`
//! (`tests_data/acore/<zone>.sqlite`) : gabarits de creatures et d'objets (`CMSG_CREATURE_QUERY`,
//! `CMSG_GAMEOBJECT_QUERY`), apparitions d'une carte et chemins (etape 2, `peuplement.rs`).

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};

pub struct Base {
    connexion: Mutex<Connection>,
}

/// Gabarit d'une creature, les champs de `SMSG_CREATURE_QUERY_RESPONSE`.
#[derive(Debug, Clone, PartialEq)]
pub struct Gabarit {
    pub entree: u32,
    pub nom: String,
    pub sous_nom: String,
    pub icone: String,
    pub type_flags: u32,
    pub genre: u32,
    pub famille: u32,
    pub rang: u32,
    pub credits: [u32; 2],
    pub modeles: [u32; 4],
    pub modif_vie: f32,
    pub modif_mana: f32,
    pub chef_racial: u8,
    pub mouvement: u32,
}

/// Gabarit d'un objet du monde, les champs de `SMSG_GAMEOBJECT_QUERY_RESPONSE`.
#[derive(Debug, Clone, PartialEq)]
pub struct GabaritDObjet {
    pub entree: u32,
    pub genre: u32,
    pub modele: u32,
    pub nom: String,
    pub icone: String,
    pub legende: String,
    pub donnees: [u32; 24],
    pub taille: f32,
}

/// Une creature posee sur la carte (ligne de `creature` jointe a son gabarit).
#[derive(Debug, Clone, PartialEq)]
pub struct CreaturePosee {
    pub guid_bas: u32,
    pub entree: u32,
    pub carte: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
    /// 0 immobile, 1 errance dans `rayon_d_errance`, 2 chemin `chemin`.
    pub type_de_mouvement: u8,
    pub rayon_d_errance: f32,
    pub chemin: Option<u32>,
    pub niveau_min: u8,
    pub niveau_max: u8,
    pub faction: u32,
    pub drapeaux_pnj: u32,
    pub drapeaux_d_unite: u32,
    pub vitesse_de_marche: f32,
    pub vitesse_de_course: f32,
    pub modif_vie: f32,
    pub classe: u8,
    pub modele: u32,
    pub echelle: f32,
    /// `gossip_menu_id` du gabarit, 0 sans dialogue.
    pub menu: u32,
    pub argent_min: u32,
    pub argent_max: u32,
    pub type_de_creature: u32,
    /// TSK-984 suite 3 : objets tenus (`creature_equip_template`, `UNIT_VIRTUAL_ITEM_SLOT_ID`).
    pub equipement: [u32; 3],
    /// `lootid` du gabarit, 0 sans table.
    pub butin: u32,
}

/// TSK-984 suite 3 : une ligne de `creature_loot_template` ou `reference_loot_template`.
#[derive(Debug, Clone, PartialEq)]
pub struct EntreeDeButin {
    pub objet: u32,
    pub reference: u32,
    pub chance: f32,
    pub quete: bool,
    pub groupe: u32,
    pub min: u32,
    pub max: u32,
}

/// TSK-984 suite 3 : les champs d'`item_template` que le serveur envoie.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GabaritDItem {
    pub entree: u32,
    pub classe: u32,
    pub sous_classe: u32,
    pub nom: String,
    pub modele: u32,
    pub qualite: u32,
    pub drapeaux: u32,
    pub prix_d_achat: u32,
    pub prix_de_vente: u32,
    pub type_d_inventaire: u32,
    pub niveau_d_objet: u32,
    pub niveau_requis: u32,
    pub maximum: u32,
    pub empilable: u32,
    pub statistiques: Vec<(u32, i32)>,
    pub degats_min: f32,
    pub degats_max: f32,
    pub ecole_de_degats: u32,
    pub armure: u32,
    pub delai_ms: u32,
    pub liaison: u32,
    pub description: String,
    pub materiau: u32,
    pub fourreau: u32,
    pub durabilite: u32,
}

/// Un objet pose sur la carte (ligne de `gameobject` jointe a son gabarit).
#[derive(Debug, Clone, PartialEq)]
pub struct ObjetPose {
    pub guid_bas: u32,
    pub entree: u32,
    pub carte: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
    pub rotation: [f32; 4],
    pub etat: u8,
    pub genre: u32,
    pub modele: u32,
    pub taille: f32,
}

/// Point d'un chemin de `waypoint_data`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointDeChemin {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub delai_ms: u32,
    pub court: bool,
}

/// Une quete de `quest_template`, les champs que le serveur envoie.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quete {
    pub id: u32,
    pub genre: u32,
    pub niveau: i32,
    pub niveau_min: u32,
    pub tri: i32,
    pub joueurs_suggeres: u32,
    pub suivante: u32,
    pub difficulte_xp: u32,
    pub argent: u32,
    pub sort: u32,
    pub objet_de_depart: u32,
    pub drapeaux: u32,
    pub recompenses: [(u32, u32); 4],
    pub choix: [(u32, u32); 6],
    pub titre: String,
    pub objectifs: String,
    pub description: String,
    pub zone: String,
    pub fin: String,
    pub cibles: [(u32, u32); 4],
    pub objets_requis: [(u32, u32); 6],
    pub textes_d_objectif: [String; 4],
}

impl Quete {
    /// Sans cible ni objet a rapporter : la quete est terminee des son acceptation.
    pub fn sans_objectif(&self) -> bool {
        self.cibles.iter().all(|(id, _)| *id == 0) && self.objets_requis.iter().all(|(id, _)| *id == 0)
    }
}

/// Une option d'un menu de dialogue.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionDeMenu {
    pub id: u32,
    pub icone: u8,
    pub texte: String,
    pub sous_menu: u32,
    pub code: bool,
    pub prix: u32,
    pub texte_de_boite: String,
    /// TSK-995 suite 3 : `ActionPoiID`, point d'interet montre quand l'option est choisie.
    pub poi: u32,
}

/// Une variante d'un texte de PNJ (`npc_text`).
#[derive(Debug, Clone, PartialEq)]
pub struct VarianteDeTexte {
    pub probabilite: f32,
    pub masculin: String,
    pub feminin: String,
    pub langue: u32,
    pub emotes: [(u32, u32); 3],
}

impl Base {
    pub fn quete(&self, id: u32) -> Option<Quete> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let texte = |r: &rusqlite::Row, i: usize| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default()) };
        let entier = |r: &rusqlite::Row, i: usize| -> rusqlite::Result<u32> { Ok(r.get::<_, Option<i64>>(i)?.unwrap_or(0) as u32) };
        connexion
            .query_row(
                "SELECT QuestType, QuestLevel, MinLevel, QuestSortID, SuggestedGroupNum, RewardNextQuest, RewardXPDifficulty, \
                 RewardMoney, RewardSpell, StartItem, Flags, \
                 RewardItem1, RewardAmount1, RewardItem2, RewardAmount2, RewardItem3, RewardAmount3, RewardItem4, RewardAmount4, \
                 RewardChoiceItemID1, RewardChoiceItemQuantity1, RewardChoiceItemID2, RewardChoiceItemQuantity2, \
                 RewardChoiceItemID3, RewardChoiceItemQuantity3, RewardChoiceItemID4, RewardChoiceItemQuantity4, \
                 RewardChoiceItemID5, RewardChoiceItemQuantity5, RewardChoiceItemID6, RewardChoiceItemQuantity6, \
                 LogTitle, LogDescription, QuestDescription, AreaDescription, QuestCompletionLog, \
                 RequiredNpcOrGo1, RequiredNpcOrGoCount1, RequiredNpcOrGo2, RequiredNpcOrGoCount2, \
                 RequiredNpcOrGo3, RequiredNpcOrGoCount3, RequiredNpcOrGo4, RequiredNpcOrGoCount4, \
                 RequiredItemId1, RequiredItemCount1, RequiredItemId2, RequiredItemCount2, RequiredItemId3, RequiredItemCount3, \
                 RequiredItemId4, RequiredItemCount4, RequiredItemId5, RequiredItemCount5, RequiredItemId6, RequiredItemCount6, \
                 ObjectiveText1, ObjectiveText2, ObjectiveText3, ObjectiveText4 FROM quest_template WHERE ID = ?1",
                [id],
                |r| {
                    let mut q = Quete {
                        id,
                        genre: entier(r, 0)?,
                        niveau: r.get::<_, Option<i64>>(1)?.unwrap_or(0) as i32,
                        niveau_min: entier(r, 2)?,
                        tri: r.get::<_, Option<i64>>(3)?.unwrap_or(0) as i32,
                        joueurs_suggeres: entier(r, 4)?,
                        suivante: entier(r, 5)?,
                        difficulte_xp: entier(r, 6)?,
                        argent: entier(r, 7)?,
                        sort: entier(r, 8)?,
                        objet_de_depart: entier(r, 9)?,
                        drapeaux: entier(r, 10)?,
                        titre: texte(r, 31)?,
                        objectifs: texte(r, 32)?,
                        description: texte(r, 33)?,
                        zone: texte(r, 34)?,
                        fin: texte(r, 35)?,
                        ..Quete::default()
                    };
                    for i in 0..4 {
                        q.recompenses[i] = (entier(r, 11 + 2 * i)?, entier(r, 12 + 2 * i)?);
                        q.cibles[i] = (entier(r, 36 + 2 * i)?, entier(r, 37 + 2 * i)?);
                        q.textes_d_objectif[i] = texte(r, 56 + i)?;
                    }
                    for i in 0..6 {
                        q.choix[i] = (entier(r, 19 + 2 * i)?, entier(r, 20 + 2 * i)?);
                        q.objets_requis[i] = (entier(r, 44 + 2 * i)?, entier(r, 45 + 2 * i)?);
                    }
                    Ok(q)
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    fn quetes_de(&self, table: &str, entree: u32) -> Vec<u32> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut requete) = connexion.prepare(&format!("SELECT quest FROM {table} WHERE id = ?1 ORDER BY quest")) else {
            return Vec::new();
        };
        requete.query_map([entree], |r| Ok(r.get::<_, i64>(0)? as u32)).map(|l| l.flatten().collect()).unwrap_or_default()
    }

    /// Quetes qu'une creature (gabarit) propose.
    pub fn quetes_proposees_par(&self, entree: u32) -> Vec<u32> {
        self.quetes_de("creature_queststarter", entree)
    }

    /// Quetes qu'une creature (gabarit) recoit.
    pub fn quetes_rendues_a(&self, entree: u32) -> Vec<u32> {
        self.quetes_de("creature_questender", entree)
    }

    /// Quetes dont la precedente (`RewardNextQuest`) doit etre terminee : id -> precedente.
    pub fn quete_precedente(&self, id: u32) -> Option<u32> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        connexion
            .query_row("SELECT ID FROM quest_template WHERE RewardNextQuest = ?1 LIMIT 1", [id], |r| Ok(r.get::<_, i64>(0)? as u32))
            .optional()
            .ok()
            .flatten()
    }

    /// Un menu de dialogue : texte d'accueil et options.
    pub fn menu(&self, menu: u32) -> Option<(u32, Vec<OptionDeMenu>)> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let texte = connexion
            .query_row("SELECT TextID FROM gossip_menu WHERE MenuID = ?1 LIMIT 1", [menu], |r| Ok(r.get::<_, i64>(0)? as u32))
            .optional()
            .ok()
            .flatten()?;
        let mut requete = connexion
            .prepare("SELECT OptionID, OptionIcon, OptionText, ActionMenuID, BoxCoded, BoxMoney, BoxText, ActionPoiID FROM gossip_menu_option WHERE MenuID = ?1 ORDER BY OptionID")
            .ok()?;
        let options = requete
            .query_map([menu], |r| {
                Ok(OptionDeMenu {
                    id: r.get::<_, i64>(0)? as u32,
                    icone: r.get::<_, i64>(1)? as u8,
                    texte: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    sous_menu: r.get::<_, i64>(3)? as u32,
                    code: r.get::<_, i64>(4)? != 0,
                    prix: r.get::<_, i64>(5)? as u32,
                    texte_de_boite: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    poi: r.get::<_, Option<i64>>(7)?.unwrap_or(0) as u32,
                })
            })
            .map(|l| l.flatten().collect())
            .unwrap_or_default();
        Some((texte, options))
    }

    /// Les huit variantes d'un texte de PNJ (vides comprises).
    pub fn texte_de_pnj(&self, id: u32) -> Option<Vec<VarianteDeTexte>> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let mut colonnes = Vec::new();
        for i in 0..8 {
            colonnes.push(format!("text{i}_0, text{i}_1, lang{i}, Probability{i}, em{i}_0, em{i}_1, em{i}_2, em{i}_3, em{i}_4, em{i}_5"));
        }
        connexion
            .query_row(&format!("SELECT {} FROM npc_text WHERE ID = ?1", colonnes.join(", ")), [id], |r| {
                let mut variantes = Vec::with_capacity(8);
                for i in 0..8 {
                    let b = i * 10;
                    let mut emotes = [(0u32, 0u32); 3];
                    for (k, e) in emotes.iter_mut().enumerate() {
                        *e = (
                            r.get::<_, Option<i64>>(b + 4 + k)?.unwrap_or(0) as u32,
                            r.get::<_, Option<i64>>(b + 7 + k)?.unwrap_or(0) as u32,
                        );
                    }
                    variantes.push(VarianteDeTexte {
                        masculin: r.get::<_, Option<String>>(b)?.unwrap_or_default(),
                        feminin: r.get::<_, Option<String>>(b + 1)?.unwrap_or_default(),
                        langue: r.get::<_, Option<i64>>(b + 2)?.unwrap_or(0) as u32,
                        probabilite: r.get::<_, Option<f64>>(b + 3)?.unwrap_or(0.0) as f32,
                        emotes,
                    });
                }
                Ok(variantes)
            })
            .optional()
            .ok()
            .flatten()
    }

    /// Toutes les creatures d'une carte, avec le premier modele de leur gabarit.
    /// TSK-1064 : guids (bas) des apparitions d'un evenement (fete, invasion...) de `table`
    /// (`game_event_creature` ou `game_event_gameobject`), hors des evenements `actifs`. Une base
    /// importee avant ces tables n'en a pas : rien n'est ecarte.
    pub fn apparitions_d_evenement(&self, table: &str, actifs: &[u32]) -> std::collections::HashSet<u32> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut requete) = connexion.prepare(&format!("SELECT eventEntry, guid FROM {table} WHERE eventEntry > 0")) else {
            return Default::default();
        };
        let lignes = requete.query_map([], |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as u32)));
        let paires: Vec<(u32, u32)> = lignes.map(|l| l.flatten().collect()).unwrap_or_default();
        // Une apparition liee a un evenement actif reste, meme si un autre evenement la cite aussi.
        let gardees: std::collections::HashSet<u32> = paires.iter().filter(|(e, _)| actifs.contains(e)).map(|(_, g)| *g).collect();
        paires.into_iter().map(|(_, g)| g).filter(|g| !gardees.contains(g)).collect()
    }

    pub fn creatures_de_la_carte(&self, carte: u32) -> Vec<CreaturePosee> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut requete) = connexion.prepare(
            "SELECT c.guid, c.id1, c.position_x, c.position_y, c.position_z, c.orientation, c.MovementType, \
             c.wander_distance, a.path_id, t.minlevel, t.maxlevel, t.faction, t.npcflag, t.unit_flags, \
             t.speed_walk, t.speed_run, t.HealthModifier, t.unit_class, t.gossip_menu_id, \
             (SELECT CreatureDisplayID FROM creature_template_model m WHERE m.CreatureID = c.id1 ORDER BY Idx LIMIT 1), \
             (SELECT DisplayScale FROM creature_template_model m WHERE m.CreatureID = c.id1 ORDER BY Idx LIMIT 1), \
             t.mingold, t.maxgold, t.type, \
             (SELECT ItemID1 FROM creature_equip_template e WHERE e.CreatureID = c.id1 ORDER BY ID LIMIT 1), \
             (SELECT ItemID2 FROM creature_equip_template e WHERE e.CreatureID = c.id1 ORDER BY ID LIMIT 1), \
             (SELECT ItemID3 FROM creature_equip_template e WHERE e.CreatureID = c.id1 ORDER BY ID LIMIT 1), \
             t.lootid \
             FROM creature c JOIN creature_template t ON t.entry = c.id1 \
             LEFT JOIN creature_addon a ON a.guid = c.guid WHERE c.map = ?1",
        ) else {
            return Vec::new();
        };
        let lignes = requete.query_map([carte], |r| {
            let chemin = r.get::<_, Option<i64>>(8)?.filter(|c| *c > 0).map(|c| c as u32);
            Ok(CreaturePosee {
                guid_bas: r.get::<_, i64>(0)? as u32,
                entree: r.get::<_, i64>(1)? as u32,
                carte,
                x: r.get::<_, f64>(2)? as f32,
                y: r.get::<_, f64>(3)? as f32,
                z: r.get::<_, f64>(4)? as f32,
                orientation: r.get::<_, f64>(5)? as f32,
                type_de_mouvement: r.get::<_, i64>(6)? as u8,
                rayon_d_errance: r.get::<_, f64>(7)? as f32,
                chemin,
                niveau_min: r.get::<_, i64>(9)? as u8,
                niveau_max: r.get::<_, i64>(10)? as u8,
                faction: r.get::<_, i64>(11)? as u32,
                drapeaux_pnj: r.get::<_, i64>(12)? as u32,
                drapeaux_d_unite: r.get::<_, i64>(13)? as u32,
                vitesse_de_marche: r.get::<_, f64>(14)? as f32,
                vitesse_de_course: r.get::<_, f64>(15)? as f32,
                modif_vie: r.get::<_, f64>(16)? as f32,
                classe: r.get::<_, i64>(17)? as u8,
                menu: r.get::<_, Option<i64>>(18)?.unwrap_or(0) as u32,
                modele: r.get::<_, Option<i64>>(19)?.unwrap_or(0) as u32,
                echelle: r.get::<_, Option<f64>>(20)?.unwrap_or(1.0) as f32,
                argent_min: r.get::<_, Option<i64>>(21)?.unwrap_or(0) as u32,
                argent_max: r.get::<_, Option<i64>>(22)?.unwrap_or(0) as u32,
                type_de_creature: r.get::<_, Option<i64>>(23)?.unwrap_or(0) as u32,
                equipement: [
                    r.get::<_, Option<i64>>(24)?.unwrap_or(0) as u32,
                    r.get::<_, Option<i64>>(25)?.unwrap_or(0) as u32,
                    r.get::<_, Option<i64>>(26)?.unwrap_or(0) as u32,
                ],
                butin: r.get::<_, Option<i64>>(27)?.unwrap_or(0) as u32,
            })
        });
        lignes.map(|l| l.flatten().collect()).unwrap_or_default()
    }

    /// TSK-984 suite 3 : la table de butin d'une creature (`creature_loot_template`).
    pub fn table_de_butin(&self, id: u32) -> Vec<EntreeDeButin> {
        self.lignes_de_butin("creature_loot_template", id)
    }

    /// Une table de reference (`reference_loot_template`) ; vide si la table n'est pas exportee.
    pub fn table_de_reference(&self, id: u32) -> Vec<EntreeDeButin> {
        self.lignes_de_butin("reference_loot_template", id)
    }

    fn lignes_de_butin(&self, table: &str, id: u32) -> Vec<EntreeDeButin> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut requete) = connexion.prepare(&format!(
            "SELECT Item, Reference, Chance, QuestRequired, GroupId, MinCount, MaxCount FROM {table} WHERE Entry = ?1"
        )) else {
            return Vec::new();
        };
        let lignes = requete.query_map([id], |r| {
            Ok(EntreeDeButin {
                objet: r.get::<_, Option<i64>>(0)?.unwrap_or(0) as u32,
                reference: r.get::<_, Option<i64>>(1)?.unwrap_or(0) as u32,
                chance: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0) as f32,
                quete: r.get::<_, Option<i64>>(3)?.unwrap_or(0) != 0,
                groupe: r.get::<_, Option<i64>>(4)?.unwrap_or(0) as u32,
                min: r.get::<_, Option<i64>>(5)?.unwrap_or(1) as u32,
                max: r.get::<_, Option<i64>>(6)?.unwrap_or(1) as u32,
            })
        });
        lignes.map(|l| l.flatten().collect()).unwrap_or_default()
    }

    /// Le gabarit d'un objet (`item_template`) ; `None` si la table n'est pas exportee.
    pub fn gabarit_d_item(&self, entree: u32) -> Option<GabaritDItem> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        connexion
            .query_row(
                "SELECT entry, class, subclass, name, displayid, Quality, Flags, BuyPrice, SellPrice, InventoryType, \
                 ItemLevel, RequiredLevel, maxcount, stackable, StatsCount, stat_type1, stat_value1, stat_type2, stat_value2, \
                 stat_type3, stat_value3, dmg_min1, dmg_max1, dmg_type1, armor, delay, bonding, description, Material, sheath, \
                 MaxDurability FROM item_template WHERE entry = ?1",
                [entree],
                |r| {
                    let u = |i: usize| -> rusqlite::Result<u32> { Ok(r.get::<_, Option<i64>>(i)?.unwrap_or(0) as u32) };
                    let f = |i: usize| -> rusqlite::Result<f32> { Ok(r.get::<_, Option<f64>>(i)?.unwrap_or(0.0) as f32) };
                    let n = u(14)?.min(3) as usize;
                    let mut statistiques = Vec::new();
                    for k in 0..n {
                        let (genre, valeur) = (u(15 + 2 * k)?, r.get::<_, Option<i64>>(16 + 2 * k)?.unwrap_or(0) as i32);
                        if valeur != 0 {
                            statistiques.push((genre, valeur));
                        }
                    }
                    Ok(GabaritDItem {
                        entree: u(0)?,
                        classe: u(1)?,
                        sous_classe: u(2)?,
                        nom: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        modele: u(4)?,
                        qualite: u(5)?,
                        drapeaux: u(6)?,
                        prix_d_achat: u(7)?,
                        prix_de_vente: u(8)?,
                        type_d_inventaire: u(9)?,
                        niveau_d_objet: u(10)?,
                        niveau_requis: u(11)?,
                        maximum: u(12)?,
                        empilable: u(13)?.max(1),
                        statistiques,
                        degats_min: f(21)?,
                        degats_max: f(22)?,
                        ecole_de_degats: u(23)?,
                        armure: u(24)?,
                        delai_ms: u(25)?,
                        liaison: u(26)?,
                        description: r.get::<_, Option<String>>(27)?.unwrap_or_default(),
                        materiau: u(28)?,
                        fourreau: u(29)?,
                        durabilite: u(30)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Tous les objets d'une carte, avec le modele et la taille de leur gabarit.
    pub fn objets_de_la_carte(&self, carte: u32) -> Vec<ObjetPose> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut requete) = connexion.prepare(
            "SELECT g.guid, g.id, g.position_x, g.position_y, g.position_z, g.orientation, g.rotation0, g.rotation1, \
             g.rotation2, g.rotation3, g.state, t.type, t.displayId, t.size \
             FROM gameobject g JOIN gameobject_template t ON t.entry = g.id WHERE g.map = ?1",
        ) else {
            return Vec::new();
        };
        let lignes = requete.query_map([carte], |r| {
            Ok(ObjetPose {
                guid_bas: r.get::<_, i64>(0)? as u32,
                entree: r.get::<_, i64>(1)? as u32,
                carte,
                x: r.get::<_, f64>(2)? as f32,
                y: r.get::<_, f64>(3)? as f32,
                z: r.get::<_, f64>(4)? as f32,
                orientation: r.get::<_, f64>(5)? as f32,
                rotation: [
                    r.get::<_, f64>(6)? as f32,
                    r.get::<_, f64>(7)? as f32,
                    r.get::<_, f64>(8)? as f32,
                    r.get::<_, f64>(9)? as f32,
                ],
                etat: r.get::<_, i64>(10)? as u8,
                genre: r.get::<_, i64>(11)? as u32,
                modele: r.get::<_, i64>(12)? as u32,
                taille: r.get::<_, f64>(13)? as f32,
            })
        });
        lignes.map(|l| l.flatten().collect()).unwrap_or_default()
    }

    /// Les points d'un chemin, dans l'ordre.
    pub fn chemin(&self, id: u32) -> Vec<PointDeChemin> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut requete) = connexion.prepare(
            "SELECT position_x, position_y, position_z, delay, move_type FROM waypoint_data WHERE id = ?1 ORDER BY point",
        ) else {
            return Vec::new();
        };
        let lignes = requete.query_map([id], |r| {
            Ok(PointDeChemin {
                x: r.get::<_, f64>(0)? as f32,
                y: r.get::<_, f64>(1)? as f32,
                z: r.get::<_, f64>(2)? as f32,
                delai_ms: r.get::<_, i64>(3)? as u32,
                court: r.get::<_, i64>(4)? == 1,
            })
        });
        lignes.map(|l| l.flatten().collect()).unwrap_or_default()
    }

    pub fn gabarit_d_objet(&self, entree: u32) -> Option<GabaritDObjet> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let colonnes: String = (0..24).map(|i| format!("Data{i}")).collect::<Vec<_>>().join(", ");
        connexion
            .query_row(
                &format!("SELECT type, displayId, name, IconName, castBarCaption, size, {colonnes} FROM gameobject_template WHERE entry = ?1"),
                [entree],
                |r| {
                    let mut donnees = [0u32; 24];
                    for (i, d) in donnees.iter_mut().enumerate() {
                        *d = r.get::<_, i64>(6 + i)? as u32;
                    }
                    Ok(GabaritDObjet {
                        entree,
                        genre: r.get::<_, i64>(0)? as u32,
                        modele: r.get::<_, i64>(1)? as u32,
                        nom: r.get(2)?,
                        icone: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        legende: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                        donnees,
                        taille: r.get::<_, f64>(5)? as f32,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn ouvrir(chemin: &Path) -> rusqlite::Result<Self> {
        let connexion = Connection::open_with_flags(chemin, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Ok(Self { connexion: Mutex::new(connexion) })
    }

    /// Zone et carte notees par l'import (`quest3d_import`).
    pub fn zone_et_carte(&self) -> (u32, u32) {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let lire = |cle: &str| -> u32 {
            connexion
                .query_row("SELECT valeur FROM quest3d_import WHERE cle = ?1", [cle], |r| r.get::<_, String>(0))
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        };
        (lire("zone"), lire("carte"))
    }

    /// TSK-1427 suite : la base porte les index d'`importer_acore.py` (au moins celui des creatures par
    /// carte). Une petite base de zone s'en passe ; une base complete sans eux charge en minutes.
    pub fn indexee(&self) -> bool {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let index: i64 = connexion.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'q3d_creature_map'", [], |r| r.get(0)).unwrap_or(0);
        index > 0 || connexion.query_row("SELECT COUNT(*) FROM creature", [], |r| r.get::<_, i64>(0)).unwrap_or(0) < 20_000
    }

    /// TSK-1427 suite : base complete (importee sans `--zone` ni `--carte`) : toutes les cartes.
    pub fn complete(&self) -> bool {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let lire = |cle: &str| connexion.query_row("SELECT valeur FROM quest3d_import WHERE cle = ?1", [cle], |r| r.get::<_, String>(0)).ok();
        lire("zone").as_deref() == Some("None") && lire("carte").as_deref() == Some("None")
    }

    pub fn nombre_de_creatures(&self) -> u64 {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        connexion.query_row("SELECT COUNT(*) FROM creature", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as u64
    }

    /// TSK-1190 C04 : sorts d'une creature (`creature_template_spell`, dans l'ordre) ; vide si la base
    /// n'a pas la table.
    pub fn sorts_de_creature(&self, entree: u32) -> Vec<u32> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut q) = connexion.prepare("SELECT Spell FROM creature_template_spell WHERE CreatureID = ?1 AND Spell > 0 ORDER BY \"Index\"") else { return Vec::new() };
        q.query_map([entree], |r| r.get::<_, u32>(0)).map(|l| l.flatten().collect()).unwrap_or_default()
    }

    pub fn gabarit(&self, entree: u32) -> Option<Gabarit> {
        let connexion = self.connexion.lock().unwrap_or_else(|e| e.into_inner());
        let mut gabarit = connexion
            .query_row(
                "SELECT name, subname, IconName, type_flags, type, family, rank, KillCredit1, KillCredit2, \
                 HealthModifier, ManaModifier, RacialLeader, movementId FROM creature_template WHERE entry = ?1",
                [entree],
                |r| {
                    Ok(Gabarit {
                        entree,
                        nom: r.get(0)?,
                        sous_nom: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        icone: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        type_flags: r.get::<_, i64>(3)? as u32,
                        genre: r.get::<_, i64>(4)? as u32,
                        famille: r.get::<_, i64>(5)? as u32,
                        rang: r.get::<_, i64>(6)? as u32,
                        credits: [r.get::<_, i64>(7)? as u32, r.get::<_, i64>(8)? as u32],
                        modeles: [0; 4],
                        modif_vie: r.get::<_, f64>(9)? as f32,
                        modif_mana: r.get::<_, f64>(10)? as f32,
                        chef_racial: r.get::<_, i64>(11)? as u8,
                        mouvement: r.get::<_, i64>(12)? as u32,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()?;
        let mut requete = connexion
            .prepare("SELECT Idx, CreatureDisplayID FROM creature_template_model WHERE CreatureID = ?1 ORDER BY Idx")
            .ok()?;
        let lignes = requete.query_map([entree], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).ok()?;
        for (idx, modele) in lignes.flatten() {
            if (0..4).contains(&idx) {
                gabarit.modeles[idx as usize] = modele as u32;
            }
        }
        Some(gabarit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-984 suite 3 : gabarits et tables de butin lus dans une base synthetique qui a les
    /// tables exportees par l'importateur.
    #[test]
    fn gabarits_d_items_et_tables_de_butin() {
        let chemin = std::env::temp_dir().join(format!("quest3d-objets-{}.sqlite", std::process::id()));
        {
            let c = Connection::open(&chemin).unwrap();
            c.execute_batch(
                "CREATE TABLE item_template (entry INT, class INT, subclass INT, name TEXT, displayid INT, Quality INT, Flags INT, \
                 BuyPrice INT, SellPrice INT, InventoryType INT, ItemLevel INT, RequiredLevel INT, maxcount INT, stackable INT, \
                 StatsCount INT, stat_type1 INT, stat_value1 INT, stat_type2 INT, stat_value2 INT, stat_type3 INT, stat_value3 INT, \
                 dmg_min1 REAL, dmg_max1 REAL, dmg_type1 INT, armor INT, delay INT, bonding INT, description TEXT, Material INT, \
                 sheath INT, MaxDurability INT);\
                 INSERT INTO item_template VALUES (25, 2, 7, 'Worn Shortsword', 1542, 1, 0, 35, 7, 21, 2, 1, 0, 1, 1, 7, 1, 0, 0, 0, 0, \
                 1.0, 3.0, 0, 0, 1900, 1, '', 1, 3, 20);\
                 INSERT INTO item_template VALUES (2589, 7, 5, 'Linen Cloth', 7324, 1, 0, 65, 13, 0, 5, 1, 0, 20, 0, 0, 0, 0, 0, 0, 0, \
                 0, 0, 0, 0, 0, 0, '', 0, 0, 0);\
                 CREATE TABLE creature_loot_template (Entry INT, Item INT, Reference INT, Chance REAL, QuestRequired INT, LootMode INT, \
                 GroupId INT, MinCount INT, MaxCount INT, Comment TEXT);\
                 INSERT INTO creature_loot_template VALUES (6, 0, 20014, 30, 0, 1, 0, 1, 1, ''), (6, 25, 0, 100, 0, 1, 0, 1, 1, '');\
                 CREATE TABLE reference_loot_template (Entry INT, Item INT, Reference INT, Chance REAL, QuestRequired INT, LootMode INT, \
                 GroupId INT, MinCount INT, MaxCount INT, Comment TEXT);\
                 INSERT INTO reference_loot_template VALUES (20014, 2589, 0, 0, 0, 1, 1, 1, 3, '');",
            )
            .unwrap();
        }
        let base = Base::ouvrir(&chemin).unwrap();
        let g = base.gabarit_d_item(25).expect("gabarit");
        assert_eq!((g.nom.as_str(), g.modele, g.degats_min, g.degats_max, g.delai_ms, g.durabilite), ("Worn Shortsword", 1542, 1.0, 3.0, 1900, 20));
        assert_eq!(g.statistiques, vec![(7, 1)]);
        assert_eq!(base.gabarit_d_item(2589).map(|g| g.empilable), Some(20));
        assert!(base.gabarit_d_item(4242).is_none());
        let table = base.table_de_butin(6);
        assert_eq!(table.len(), 2);
        assert_eq!((table[0].reference, table[0].chance), (20014, 30.0));
        let reference = base.table_de_reference(20014);
        assert_eq!((reference[0].objet, reference[0].groupe, reference[0].max), (2589, 1, 3));
        // Chargement complet : les deux gabarits et la reference sont resolus.
        let butins = crate::objets::Butins::charger(&base, [6, 6, 0].into_iter());
        assert_eq!((butins.tables.len(), butins.references.len(), butins.gabarits.len()), (1, 1, 2));
        let _ = std::fs::remove_file(&chemin);
    }

    /// Sans les tables exportees, rien n'est lu et rien ne casse.
    #[test]
    fn la_base_de_test_n_a_pas_d_item_template() {
        let base = Base::ouvrir(&elwynn()).unwrap();
        assert!(base.gabarit_d_item(25).is_none());
        assert!(base.table_de_reference(20014).is_empty());
        assert!(!base.table_de_butin(6).is_empty(), "creature_loot_template est exportee");
        let kobolds: Vec<_> = base.creatures_de_la_carte(0).into_iter().filter(|c| c.entree == 6).collect();
        assert!(kobolds.iter().all(|c| c.butin == 6 && c.equipement[0] == 5276), "{:?}", kobolds.first());
    }

    /// TSK-1190 C04 : les sorts de Hogger (448) se lisent dans l'ordre ; une creature sans sort rend vide.
    #[test]
    fn les_sorts_de_hogger_se_lisent() {
        let base = Base::ouvrir(&elwynn()).unwrap();
        assert_eq!(base.sorts_de_creature(448), vec![6730, 6016, 6268]);
        assert!(base.sorts_de_creature(299).is_empty());
    }

    fn elwynn() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests_data/acore/elwynn.sqlite")
    }

    #[test]
    fn la_base_d_elwynn_se_lit() {
        let base = Base::ouvrir(&elwynn()).expect("base Elwynn");
        assert_eq!(base.zone_et_carte(), (12, 0));
        assert!(base.nombre_de_creatures() > 4000);
        let marechal = base.gabarit(197).expect("Marechal McBride");
        assert_eq!(marechal.nom, "Marshal McBride");
        assert_ne!(marechal.modeles[0], 0);
        assert!(base.gabarit(999_999).is_none());
    }

    #[test]
    fn les_apparitions_et_les_chemins_d_elwynn_se_lisent() {
        let base = Base::ouvrir(&elwynn()).expect("base Elwynn");
        let creatures = base.creatures_de_la_carte(0);
        assert!(creatures.len() > 4000);
        let avec_chemin = creatures.iter().find(|c| c.chemin.is_some()).expect("une creature avec chemin");
        let chemin = base.chemin(avec_chemin.chemin.unwrap());
        assert!(chemin.len() >= 2);
        assert!(creatures.iter().all(|c| c.modele != 0));
        let objets = base.objets_de_la_carte(0);
        assert!(objets.len() > 3000);
        let gabarit = base.gabarit_d_objet(objets[0].entree).expect("gabarit d'objet");
        assert_eq!(gabarit.modele, objets[0].modele);
        assert!(base.creatures_de_la_carte(571).is_empty());
        // TSK-1064 : les apparitions de fetes sont connues ; un evenement actif les garde.
        let fetes = base.apparitions_d_evenement("game_event_gameobject", &[]);
        assert!(fetes.len() > 1000, "{}", fetes.len());
        assert!(base.apparitions_d_evenement("table_absente", &[]).is_empty());
    }

    /// TSK-1427 suite : la base complete (`QUEST3D_SERVEUR_BASE`, `importer_acore.py` sans `--zone`) est
    /// reconnue, indexee, et le peuplement d'un continent entier (creatures, objets, chemins, butins) se
    /// charge en quelques secondes ; une instance en quelques millisecondes. Une base de zone n'est ni
    /// complete ni sans index.
    #[test]
    fn la_base_complete_se_charge_vite() {
        let base = Base::ouvrir(&elwynn()).expect("base Elwynn");
        assert!(!base.complete() && base.indexee(), "petite base de zone : pas d'index exige");
        let Some(chemin) = std::env::var_os("QUEST3D_SERVEUR_BASE") else { return };
        let base = Base::ouvrir(Path::new(&chemin)).expect("base complete");
        assert!(base.complete() && base.indexee());
        assert_eq!(base.zone_et_carte(), (0, 0), "aucune zone ni carte notee");
        for carte in [0u32, 1, 36, 409] {
            let t = std::time::Instant::now();
            let p = crate::peuplement::Peuplement::charger(&base, carte);
            let duree = t.elapsed();
            println!("[base complete] carte {carte} : {} creatures, {} objets, {} chemins en {duree:?}", p.creatures.len(), p.objets.len(), p.chemins.len());
            assert!(!p.creatures.is_empty());
            assert!(duree.as_secs_f32() < 15.0, "carte {carte} : {duree:?}");
        }
        let t = std::time::Instant::now();
        let mines = base.creatures_de_la_carte(36);
        assert!(mines.len() > 100 && t.elapsed().as_millis() < 500, "{} en {:?}", mines.len(), t.elapsed());
        assert!(mines.iter().any(|c| c.entree == 639), "Edwin VanCleef");
    }

    #[test]
    fn les_quetes_et_dialogues_d_elwynn_se_lisent() {
        let base = Base::ouvrir(&elwynn()).expect("base Elwynn");
        let menace = base.quete(783).expect("A Threat Within");
        assert_eq!(menace.titre, "A Threat Within");
        assert_eq!(menace.suivante, 7);
        assert!(menace.sans_objectif());
        let kobolds = base.quete(7).expect("Kobold Camp Cleanup");
        assert_eq!(kobolds.cibles[0], (6, 8));
        assert!(!kobolds.sans_objectif());
        assert_eq!(kobolds.argent, 25);
        assert_eq!(base.quete_precedente(7), Some(783));
        assert!(base.quetes_proposees_par(823).contains(&783));
        assert!(base.quetes_rendues_a(197).contains(&783));
        let (texte, options) = base.menu(4048).expect("menu de McBride");
        assert_eq!(texte, 4938);
        assert!(options.is_empty());
        let variantes = base.texte_de_pnj(4938).expect("texte");
        assert_eq!(variantes.len(), 8);
        assert!(variantes[0].masculin.starts_with("Hey, citizen!"));
    }
}
