//! TSK-628 -- l'onglet « Réputation » de la fiche de personnage.
//!
//! Le serveur n'envoie que des standings indexés par `ReputationListID`
//! (`quest3d_net::world::factions`). Tout le reste -- le nom d'une faction, sa
//! description, et surtout l'arbre de groupes que dessine `ReputationFrame` --
//! vit dans `Faction.dbc`, côté client.
//!
//! Les lignes de l'onglet sont construites par `lignes_de_reputation` (règles et provenance dans sa
//! documentation).

use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_lua::FactionData;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use quest3d_net::world::factions::{
    standing_for, FactionStanding, FACTION_FLAG_AT_WAR, FACTION_FLAG_HIDDEN,
    FACTION_FLAG_INACTIVE, FACTION_FLAG_PEACE_FORCED, FACTION_FLAG_VISIBLE,
};

/// Disposition de `Faction.dbc` (AzerothCore `FactionEntry`, `DBCStructure.h`) :
/// 0 `ID`, 1 `ReputationListID` (-1 quand la faction n'a pas de
/// réputation), 18 `ParentFactionID`. Ces trois-là ne bougent pas d'une
/// version du client à l'autre.
const ID_FIELD: usize = 0;
const REP_LIST_FIELD: usize = 1;
const PARENT_FIELD: usize = 18;

/// Où commencent le nom et la description, selon le nombre de colonnes.
///
/// TSK-628, mesuré sur le client monté (« Wotlk - 3 ») : 53 colonnes, nom au
/// champ 19. Le 3.3.5a de référence en a 57 et le nom au 23 — lire le 23 dans
/// un fichier à 53 colonnes tombait au milieu de la description, sur un
/// décalage qui ne pointait aucune chaîne : les 396 factions se chargeaient,
/// **toutes sans nom**, et l'onglet montrait sept lignes vides. Le nombre de
/// colonnes dit quelle disposition on a sous la main ; l'imposer ferait
/// dépendre l'affichage d'un pari sur le client installé.
///
/// Après `ParentFactionID` viennent deux `ParentFactionMod` et deux
/// `ParentFactionCap` en 3.3.5a (d'où 23), pas avant ; et les chaînes valent
/// 8 langues + drapeaux avant TBC, 16 + drapeaux ensuite.
fn champs_de_texte(field_count: usize) -> Option<(usize, usize)> {
    match field_count {
        57.. => Some((23, 40)), // 3.3.5a
        53..=56 => Some((19, 36)), // TBC : 16 langues, sans les bornes parentes
        37..=52 => Some((19, 28)), // vanilla : 8 langues
        _ => None,
    }
}

/// `Faction.dbc` est une donnée : un cycle dans la chaîne de parents y
/// tournerait en rond. Le vrai arbre fait trois niveaux, un plafond court ne
/// coûte rien (même précaution que `zone_music::MAX_PARENT_DEPTH`).
const MAX_PARENT_DEPTH: usize = 8;

/// Index en mémoire de `Faction.dbc`, chargé une fois au lancement en mode
/// `--data-source mpq`. Absent de l'ECS si le fichier n'a pas pu être lu :
/// l'onglet reste alors vide, et le journal dit pourquoi.
#[derive(Resource, Default)]
pub struct FactionIndex {
    names: HashMap<u32, String>,
    descriptions: HashMap<u32, String>,
    parents: HashMap<u32, u32>,
    rep_list_to_id: HashMap<u32, u32>,
    id_to_rep_list: HashMap<u32, u32>,
}

impl FactionIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        let chemin = r"DBFilesClient\Faction.dbc";
        let mut index = Self::default();
        let Some(bytes) = mpq_set.read(chemin) else {
            warn!("factions: {chemin} introuvable dans les MPQ montés");
            return index;
        };
        let table = match DbcTable::parse(&bytes) {
            Ok(table) => table,
            Err(err) => {
                warn!("factions: échec du parsing de {chemin} : {err}");
                return index;
            }
        };
        let Some((champ_nom, champ_description)) = champs_de_texte(table.field_count as usize)
        else {
            warn!(
                "factions: {chemin} porte {} champs, disposition inconnue",
                table.field_count
            );
            return index;
        };
        let a_description = table.field_count as usize > champ_description;

        for i in 0..table.record_count {
            let Some(row) = table.get_row_by_index(i) else { continue };
            let faction_id = row.get_u32(ID_FIELD);
            if faction_id == 0 {
                continue;
            }
            let nom = row.get_string(champ_nom);
            if !nom.is_empty() {
                index.names.insert(faction_id, nom.to_string());
            }
            if a_description {
                let description = row.get_string(champ_description);
                if !description.is_empty() {
                    index.descriptions.insert(faction_id, description.to_string());
                }
            }
            let parent = row.get_u32(PARENT_FIELD);
            if parent != 0 && parent != faction_id {
                index.parents.insert(faction_id, parent);
            }
            let rep_list_id = row.get_u32(REP_LIST_FIELD);
            if rep_list_id != u32::MAX {
                index.rep_list_to_id.insert(rep_list_id, faction_id);
                index.id_to_rep_list.insert(faction_id, rep_list_id);
            }
        }
        info!(
            "factions: {} noms lus depuis {chemin}, dont {} avec une réputation suivie",
            index.names.len(),
            index.rep_list_to_id.len()
        );
        index
    }

    pub fn faction_id(&self, rep_list_id: u32) -> Option<u32> {
        self.rep_list_to_id.get(&rep_list_id).copied()
    }

    pub fn rep_list_id(&self, faction_id: u32) -> Option<u32> {
        self.id_to_rep_list.get(&faction_id).copied()
    }

    pub fn name(&self, faction_id: u32) -> &str {
        self.names.get(&faction_id).map(String::as_str).unwrap_or("")
    }

    pub fn description(&self, faction_id: u32) -> &str {
        self.descriptions.get(&faction_id).map(String::as_str).unwrap_or("")
    }

    pub fn parent(&self, faction_id: u32) -> Option<u32> {
        self.parents.get(&faction_id).copied()
    }
}

/// Les standings du personnage, rangés comme le serveur les envoie : la place
/// dans le tableau **est** le `ReputationListID`.
#[derive(Resource, Default)]
pub struct PlayerReputations {
    pub standings: Vec<FactionStanding>,
    /// TSK-1297 : liste 4.4 par identifiant de faction, en attente de `FactionIndex` (charge apres l'entree en jeu).
    pub en_attente_4_4: Vec<(u32, u16, i32)>,
}

impl PlayerReputations {
    /// TSK-1297 : range la liste 4.4 par `ReputationListID` ; faux tant que rien n'attend.
    pub fn ranger_par_identifiant(&mut self, index: &FactionIndex) -> bool {
        if self.en_attente_4_4.is_empty() {
            return false;
        }
        let mut standings = Vec::new();
        for &(id, drapeaux, valeur) in &self.en_attente_4_4 {
            let Some(rang) = index.rep_list_id(id).map(|r| r as usize) else { continue };
            if rang >= standings.len() {
                standings.resize(rang + 1, FactionStanding::default());
            }
            standings[rang] = FactionStanding { flags: drapeaux as u8, standing: valeur };
        }
        self.en_attente_4_4.clear();
        self.standings = standings;
        true
    }

    /// SMSG_SET_FACTION_STANDING arrive pour une faction déjà connue à
    /// l'entrée en jeu : écrire dans la même case que
    /// SMSG_INITIALIZE_FACTIONS est ce qui garde une seule vérité par faction.
    pub fn set_standing(&mut self, rep_list_id: u32, standing: i32) {
        if let Some(entree) = self.standings.get_mut(rep_list_id as usize) {
            entree.standing = standing;
        }
    }

    pub fn set_flag(&mut self, rep_list_id: u32, flag: u8, actif: bool) {
        if let Some(entree) = self.standings.get_mut(rep_list_id as usize) {
            if actif {
                entree.flags |= flag;
            } else {
                entree.flags &= !flag;
            }
        }
    }
}

/// Une faction que le joueur a rencontrée, telle que la liste du serveur la donne.
struct Rencontre {
    faction_id: u32,
    rep_list_id: u32,
    flags: u8,
}

/// Les lignes que l'onglet doit dessiner, dans l'ordre, en-têtes comprises.
///
/// Vide tant que les standings ne sont pas arrivés : ce n'est pas « aucune
/// réputation », c'est « on ne sait pas encore ».
///
/// Provenance (TSK-1451) : écrit pour Quest3D d'après ce qu'attend `ReputationFrame.lua` du FrameXML 3.3.5a (une
/// liste plate, lue dans l'ordre, où une en-tête est suivie de ses membres indentés) et l'arbre `ParentFactionID`
/// de `Faction.dbc`. Règles :
/// - une faction est dessinée si le joueur l'a rencontrée (drapeau visible, pas cachée) ou si une faction
///   rencontrée en descend (ses groupes) ;
/// - une faction dessinée dont une autre descend est une en-tête, qu'elle ait sa propre réputation ou non ;
/// - les frères se rangent selon la première place qu'occupe leur sous-arbre dans la liste du serveur, puis par
///   nom ; chaque en-tête est suivie de tout son sous-arbre (parcours en préordre).
pub fn lignes_de_reputation(index: &FactionIndex, reps: &PlayerReputations) -> Vec<FactionData> {
    let rencontres: Vec<Rencontre> = reps
        .standings
        .iter()
        .enumerate()
        .filter(|(_, s)| s.flags & FACTION_FLAG_VISIBLE != 0 && s.flags & FACTION_FLAG_HIDDEN == 0)
        .filter_map(|(rang, s)| {
            let rep_list_id = rang as u32;
            Some(Rencontre { faction_id: index.faction_id(rep_list_id)?, rep_list_id, flags: s.flags })
        })
        .collect();
    if rencontres.is_empty() {
        return Vec::new();
    }

    // Place de chaque faction dessinée : celle de la première rencontre de son sous-arbre. Une rencontre la donne
    // à elle-même et à ses groupes ; les rencontres arrivent dans l'ordre du serveur, la première posée reste.
    let mut place: HashMap<u32, usize> = HashMap::new();
    for (position, r) in rencontres.iter().enumerate() {
        let mut faction = Some(r.faction_id);
        for _ in 0..=MAX_PARENT_DEPTH {
            let Some(id) = faction else { break };
            place.entry(id).or_insert(position);
            faction = index.parent(id);
        }
    }

    // Sous-groupes de chaque faction dessinée ; 0 tient lieu de racine pour qui n'a pas de groupe dessiné.
    let mut membres: HashMap<u32, Vec<u32>> = HashMap::new();
    for &id in place.keys() {
        let groupe = index.parent(id).filter(|g| place.contains_key(g)).unwrap_or(0);
        membres.entry(groupe).or_default().push(id);
    }
    for liste in membres.values_mut() {
        liste.sort_by(|a, b| place[a].cmp(&place[b]).then_with(|| index.name(*a).cmp(index.name(*b))));
    }

    let rencontre: HashMap<u32, &Rencontre> = rencontres.iter().map(|r| (r.faction_id, r)).collect();
    let mut lignes = Vec::with_capacity(place.len());
    let mut ecrire = |id: u32, profondeur: u8, est_entete: bool| {
        let r = rencontre.get(&id);
        let rep_list_id = r.map_or(u32::MAX, |r| r.rep_list_id);
        let flags = r.map_or(0, |r| r.flags);
        let valeur = reps.standings.get(rep_list_id as usize).map_or(0, |s| s.standing);
        let rang = standing_for(valeur);
        lignes.push(FactionData {
            faction_id: id,
            rep_list_id,
            name: index.name(id).to_string(),
            description: index.description(id).to_string(),
            standing_id: rang.id,
            bar_min: rang.floor,
            // Haut de barre exclusif : une faction au plafond de son rang se lit pleine.
            bar_max: rang.ceiling + 1,
            bar_value: valeur,
            is_header: est_entete,
            // Pliage et faction suivie : repris par le pont à chaque reconstruction (TSK-627).
            is_collapsed: false,
            at_war: flags & FACTION_FLAG_AT_WAR != 0,
            can_toggle_at_war: r.is_some() && flags & FACTION_FLAG_PEACE_FORCED == 0,
            is_inactive: flags & FACTION_FLAG_INACTIVE != 0,
            has_rep: r.is_some(),
            // Le FrameXML n'a qu'un retrait : tout ce qui n'est pas à la racine est indenté.
            is_child: profondeur > 0,
            depth: profondeur,
            is_watched: false,
        });
    };
    // Préordre itératif : la pile garde, par niveau, les membres qui restent à écrire.
    let mut a_ecrire: Vec<(std::slice::Iter<u32>, u8)> = vec![(membres.get(&0).map(|l| l.iter()).unwrap_or_default(), 0)];
    while let Some((suivants, profondeur)) = a_ecrire.last_mut() {
        let profondeur = *profondeur;
        let Some(&id) = suivants.next() else {
            a_ecrire.pop();
            continue;
        };
        let sous = membres.get(&id).filter(|l| !l.is_empty());
        ecrire(id, profondeur, sous.is_some());
        if let Some(sous) = sous {
            a_ecrire.push((sous.iter(), profondeur.saturating_add(1)));
        }
    }
    lignes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_disposition_se_lit_dans_le_nombre_de_colonnes() {
        // Mesures : 3.3.5a en a 57, le client monte 53, vanilla 37.
        assert_eq!(champs_de_texte(57), Some((23, 40)));
        assert_eq!(champs_de_texte(53), Some((19, 36)));
        assert_eq!(champs_de_texte(37), Some((19, 28)));
        assert_eq!(champs_de_texte(12), None, "un fichier trop court n'a pas de nom a lire");
    }


    /// Un index de test : « Classique » porte « Alliance », qui porte deux
    /// factions suivies ; « Horde » n'a aucun membre rencontré.
    fn index_de_test() -> FactionIndex {
        let mut index = FactionIndex::default();
        for (id, nom) in [
            (1091u32, "Classique"),
            (469, "Alliance"),
            (67, "Horde"),
            (72, "Hurlevent"),
            (47, "Forgefer"),
            (76, "Orgrimmar"),
        ] {
            index.names.insert(id, nom.to_string());
        }
        for (enfant, parent) in [(469u32, 1091u32), (67, 1091), (72, 469), (47, 469), (76, 67)] {
            index.parents.insert(enfant, parent);
        }
        // Les index de reputation du serveur, volontairement dans un ordre qui
        // ne suit pas celui de l'arbre.
        for (rep, id) in [(0u32, 72u32), (1, 47), (2, 76), (11, 469), (96, 1091)] {
            index.rep_list_to_id.insert(rep, id);
            index.id_to_rep_list.insert(id, rep);
        }
        index
    }

    fn reputations(visibles: &[(u32, i32)]) -> PlayerReputations {
        let mut reps = PlayerReputations {
            standings: vec![FactionStanding::default(); 128],
            ..Default::default()
        };
        for (rep_list_id, standing) in visibles {
            reps.standings[*rep_list_id as usize] = FactionStanding {
                flags: FACTION_FLAG_VISIBLE,
                standing: *standing,
            };
        }
        reps
    }

    #[test]
    fn une_faction_rencontree_porte_son_nom_et_son_rang() {
        let lignes = lignes_de_reputation(&index_de_test(), &reputations(&[(0, 21000)]));

        let hurlevent = lignes.iter().find(|l| l.name == "Hurlevent").expect("Hurlevent dessinee");
        assert_eq!(hurlevent.standing_id, 7, "21000 points, c'est Revere");
        assert_eq!(hurlevent.bar_min, 21000);
        assert_eq!(hurlevent.bar_max, 42000);
        assert_eq!(hurlevent.bar_value, 21000);
        assert!(hurlevent.has_rep);
        assert!(!hurlevent.is_header);
    }

    #[test]
    fn un_groupe_sans_membre_rencontre_n_a_pas_d_en_tete() {
        let lignes = lignes_de_reputation(&index_de_test(), &reputations(&[(0, 0)]));
        let noms: Vec<&str> = lignes.iter().map(|l| l.name.as_str()).collect();

        assert_eq!(noms, vec!["Classique", "Alliance", "Hurlevent"]);
        assert!(!noms.contains(&"Horde"), "la Horde n'a aucun membre rencontre");
    }

    #[test]
    fn une_en_tete_suit_la_place_de_son_premier_membre_pas_son_propre_index() {
        // Orgrimmar (index 2) est rencontree avant l'Alliance (index 11) ne
        // l'est par ses membres 0 et 1 ? Non : Hurlevent est l'index 0. La
        // Horde doit donc venir apres l'Alliance, alors que son propre index
        // de reputation, s'il servait de rang, la mettrait ailleurs.
        let lignes = lignes_de_reputation(&index_de_test(), &reputations(&[(0, 0), (2, 0)]));
        let noms: Vec<&str> = lignes.iter().map(|l| l.name.as_str()).collect();

        assert_eq!(noms, vec!["Classique", "Alliance", "Hurlevent", "Horde", "Orgrimmar"]);
    }

    #[test]
    fn une_en_tete_peut_porter_sa_propre_reputation() {
        // L'Alliance est a la fois une en-tete et une faction suivie : c'est le
        // cas que la regle « un parent sans reputation propre » ratait.
        let lignes = lignes_de_reputation(&index_de_test(), &reputations(&[(0, 0), (11, 9000)]));

        let alliance = lignes.iter().find(|l| l.name == "Alliance").expect("Alliance dessinee");
        assert!(alliance.is_header);
        assert!(alliance.has_rep);
        assert_eq!(alliance.standing_id, 6);
        assert!(alliance.is_child, "l'Alliance est dessinee sous Classique");
    }

    #[test]
    fn une_faction_jamais_rencontree_ne_se_dessine_pas() {
        let mut reps = reputations(&[(0, 0)]);
        // Forgefer a un standing, mais le joueur ne l'a pas croisee.
        reps.standings[1] = FactionStanding { flags: 0, standing: 3000 };
        let lignes = lignes_de_reputation(&index_de_test(), &reps);

        assert!(lignes.iter().all(|l| l.name != "Forgefer"));
    }

    #[test]
    fn une_faction_cachee_reste_cachee_meme_visible() {
        let mut reps = reputations(&[(0, 0)]);
        reps.standings[1] = FactionStanding {
            flags: FACTION_FLAG_VISIBLE | FACTION_FLAG_HIDDEN,
            standing: 3000,
        };
        let lignes = lignes_de_reputation(&index_de_test(), &reps);

        assert!(lignes.iter().all(|l| l.name != "Forgefer"));
    }

    #[test]
    fn sans_standing_recu_la_liste_est_vide_et_non_fausse() {
        let lignes = lignes_de_reputation(&index_de_test(), &PlayerReputations::default());
        assert!(lignes.is_empty());
    }

    /// TSK-1297 : la liste 4.4 (par identifiant) se range par `ReputationListID` ; une faction inconnue est ignoree.
    #[test]
    fn la_liste_4_4_se_range_par_index_de_reputation() {
        let mut reps = PlayerReputations { en_attente_4_4: vec![(76, 2, -42000), (72, 17, 3100), (9999, 1, 5)], ..Default::default() };
        assert!(reps.ranger_par_identifiant(&index_de_test()));
        assert_eq!(reps.standings.len(), 3);
        assert_eq!(reps.standings[0], FactionStanding { flags: 17, standing: 3100 });
        assert_eq!(reps.standings[2], FactionStanding { flags: 2, standing: -42000 });
        assert!(!reps.ranger_par_identifiant(&index_de_test()));
    }

}
