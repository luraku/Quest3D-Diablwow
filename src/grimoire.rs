//! TSK-444 -- donnees du grimoire du FrameXML.
//!
//! `SpellBookFrame.lua` range les sorts en onglets (General, puis une ligne de
//! competence de classe par specialisation) et ne montre que le rang le plus
//! haut de chacun. Le serveur n'envoie que des identifiants de sorts
//! (`SMSG_INITIAL_SPELLS`, `SMSG_LEARNED_SPELL`) : l'onglet, le nom, le rang,
//! l'icone et le caractere passif viennent des tables du client.
//!
//! Dispositions mesurees sur le client monte (« Wotlk - 3 / WoW HD », dont
//! les patchs remplacent plusieurs tables) : `Spell.dbc` 239 colonnes, nom en
//! 142, rang en 159, attributs en 4 (0x40 = passif) ; `SkillLine.dbc` 56
//! colonnes, categorie en 1, nom en 3, icone en 37 ; `SkillLineAbility.dbc`
//! 14 colonnes, ligne en 1, sort en 2.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use quest3d_lua::state::{OngletGrimoire, SortDuGrimoire};
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// Categorie `SkillLine` des specialisations de classe.
const CATEGORIE_CLASSE: u32 = 7;
/// Attribut 0 de `Spell.dbc` : le sort est passif.
const ATTRIBUT_PASSIF: u32 = 0x40;
/// Attribut 0 : cache cote client. Maitrises d'armes et d'armures (Cloth,
/// Daggers), Defense, etats internes (« Defensive State (DND) », Attacking,
/// Closing, Detect) : le serveur les envoie comme sorts connus, le client ne
/// les range pas au grimoire. Mesure : tous les portent, Attack, Block et
/// Diplomacy non.
const ATTRIBUT_CACHE: u32 = 0x80;
const ICONE_GENERAL: &str = "Interface\\Icons\\INV_Misc_Book_09";
/// `Spell.dbc` 3.3.5a : ID, Category, Dispel, Mechanic, Attributes.
const COLONNE_DISSIPATION: usize = 2;

/// Les tables du client utiles au grimoire, lues une fois au lancement.
#[derive(Resource, Default)]
pub struct TablesDuGrimoire {
    ligne_du_sort: HashMap<u32, u32>,
    /// ligne -> (categorie, nom, icone `SpellIcon`)
    lignes: HashMap<u32, (u32, String, u32)>,
    rangs: HashMap<u32, String>,
    passifs: HashSet<u32>,
    caches: HashSet<u32>,
    /// TSK-541 : type de dissipation (`Spell.dbc` colonne 2) des auras.
    dissipations: HashMap<u32, u32>,
}

impl TablesDuGrimoire {
    /// TSK-952 : la ligne de competence d'un sort (777 compagnons, 778 montures).
    pub fn ligne_de(&self, sort: u32) -> Option<u32> {
        self.ligne_du_sort.get(&sort).copied()
    }

    /// TSK-547 : nom d'une ligne de competence (le metier).
    pub fn nom_de_ligne(&self, ligne: u32) -> Option<&str> {
        self.lignes.get(&ligne).map(|(_, nom, _)| nom.as_str())
    }

    pub fn rang(&self, sort: u32) -> Option<&str> {
        self.rangs.get(&sort).map(String::as_str)
    }

    /// Nom de dissipation que le FrameXML attend (`DebuffTypeColor`).
    pub fn dissipation(&self, sort: u32) -> Option<&'static str> {
        Some(match self.dissipations.get(&sort)? {
            1 => "Magic",
            2 => "Curse",
            3 => "Disease",
            4 => "Poison",
            _ => return None,
        })
    }

    pub fn load(mpq: &MpqSet) -> Self {
        let mut t = Self::default();
        let lire = |nom: &str| mpq.read(&format!("DBFilesClient\\{nom}")).and_then(|o| DbcTable::parse(&o).ok());

        match lire("Spell.dbc") {
            Some(sorts) if sorts.field_count >= 200 => {
                for i in 0..sorts.record_count {
                    let Some(r) = sorts.get_row_by_index(i) else { continue };
                    let id = r.get_u32(0);
                    // TSK-678 : rang enUS en 153 (3.3.5a, 234 colonnes), 159
                    // dans la table 3.0 (239).
                    let rang = r.get_string(if sorts.field_count == 234 { 153 } else { 159 });
                    if !rang.is_empty() {
                        t.rangs.insert(id, rang.to_string());
                    }
                    if r.get_u32(4) & ATTRIBUT_PASSIF != 0 {
                        t.passifs.insert(id);
                    }
                    if r.get_u32(4) & ATTRIBUT_CACHE != 0 {
                        t.caches.insert(id);
                    }
                    if r.get_u32(COLONNE_DISSIPATION) != 0 {
                        t.dissipations.insert(id, r.get_u32(COLONNE_DISSIPATION));
                    }
                }
            }
            Some(sorts) => warn!("[grimoire] Spell.dbc a {} colonnes : rangs et passifs non lus", sorts.field_count),
            None => warn!("[grimoire] Spell.dbc illisible"),
        }
        match lire("SkillLine.dbc") {
            Some(l) if l.field_count == 56 => {
                for i in 0..l.record_count {
                    let Some(r) = l.get_row_by_index(i) else { continue };
                    t.lignes.insert(r.get_u32(0), (r.get_u32(1), r.get_string(3).to_string(), r.get_u32(37)));
                }
            }
            Some(l) => warn!("[grimoire] SkillLine.dbc a {} colonnes, disposition inconnue", l.field_count),
            None => warn!("[grimoire] SkillLine.dbc illisible"),
        }
        match lire("SkillLineAbility.dbc") {
            Some(a) if a.field_count >= 3 => {
                for i in 0..a.record_count {
                    let Some(r) = a.get_row_by_index(i) else { continue };
                    t.ligne_du_sort.entry(r.get_u32(2)).or_insert(r.get_u32(1));
                }
            }
            _ => warn!("[grimoire] SkillLineAbility.dbc illisible"),
        }
        info!(
            "[grimoire] {} sorts rattaches a une ligne, {} lignes, {} rangs, {} passifs",
            t.ligne_du_sort.len(),
            t.lignes.len(),
            t.rangs.len(),
            t.passifs.len()
        );
        t
    }
}

/// Numero de rang lisible (« Rank 3 » -> 3), 0 sinon.
fn numero_de_rang(rang: &str) -> u32 {
    rang.split_whitespace().last().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Les onglets et les fiches, pour les sorts connus. Pure : testable sans ECS.
pub fn batir(
    connus: &[u32],
    tables: &TablesDuGrimoire,
    nom: &dyn Fn(u32) -> Option<String>,
    icone_du_sort: &dyn Fn(u32) -> String,
    icone_de_ligne: &dyn Fn(u32) -> Option<String>,
) -> (Vec<OngletGrimoire>, HashMap<u32, SortDuGrimoire>) {
    let mut fiches = HashMap::new();
    // onglet -> nom du sort -> (rang, id) : un seul rang par sort, le plus haut.
    let mut par_onglet: HashMap<Option<u32>, HashMap<String, (u32, u32)>> = HashMap::new();
    for &id in connus {
        if tables.caches.contains(&id) {
            continue;
        }
        let Some(libelle) = nom(id) else { continue };
        let ligne = tables
            .ligne_du_sort
            .get(&id)
            .copied()
            .filter(|l| tables.lignes.get(l).is_some_and(|(c, _, _)| *c == CATEGORIE_CLASSE));
        let rang = tables.rangs.get(&id).cloned().unwrap_or_default();
        let n = numero_de_rang(&rang);
        let groupe = par_onglet.entry(ligne).or_default();
        match groupe.get(&libelle) {
            Some(&(ancien, _)) if ancien >= n => {}
            _ => {
                groupe.insert(libelle.clone(), (n, id));
            }
        }
        fiches.insert(
            id,
            SortDuGrimoire { nom: libelle, rang, icone: icone_du_sort(id), passif: tables.passifs.contains(&id), ..Default::default() },
        );
    }

    let trier = |g: &HashMap<String, (u32, u32)>| {
        let mut v: Vec<(&String, u32)> = g.iter().map(|(n, &(_, id))| (n, id)).collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        v.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    };
    let mut onglets = vec![OngletGrimoire {
        nom: "General".into(),
        icone: ICONE_GENERAL.into(),
        sorts: par_onglet.get(&None).map(trier).unwrap_or_default(),
    }];
    let mut lignes: Vec<u32> = par_onglet.keys().filter_map(|k| *k).collect();
    lignes.sort();
    for ligne in lignes {
        let (_, libelle, icone) = tables.lignes.get(&ligne).cloned().unwrap_or_default();
        onglets.push(OngletGrimoire {
            nom: libelle,
            icone: icone_de_ligne(icone).unwrap_or_else(|| ICONE_GENERAL.into()),
            sorts: trier(&par_onglet[&Some(ligne)]),
        });
    }
    // Seuls les sorts retenus (rang le plus haut) gardent leur fiche.
    let retenus: HashSet<u32> = onglets.iter().flat_map(|o| o.sorts.iter().copied()).collect();
    fiches.retain(|id, _| retenus.contains(id));
    (onglets, fiches)
}

/// Ajoute à chaque fiche ce que `Spell.dbc` sait du sort : coût, ressource,
/// temps d'incantation et portée (TSK-791). Un sort absent des tables garde 0.
fn completer_les_fiches(fiches: &mut HashMap<u32, SortDuGrimoire>, icones: &crate::icon_cache::IconCache) {
    for (&id, fiche) in fiches.iter_mut() {
        if let Some((cout, ressource)) = icones.get_spell_cost_raw(id) {
            fiche.cout = cout;
            fiche.ressource = ressource;
        }
        fiche.cout_pourcent = icones.get_spell_cost_pct(id).unwrap_or(0);
        if let Some(traits) = icones.get_spell_cout_traits(id) {
            fiche.ecole = traits.ecole;
            fiche.famille = traits.famille;
            fiche.tout_le_mana = traits.tout_le_mana;
            fiche.vitesse_d_arme = traits.vitesse_d_arme;
            fiche.famille_nom = traits.famille_nom;
        }
        fiche.incantation_ms = icones.get_spell_cast_time_ms(id).unwrap_or(0);
        let (min, max) = icones.get_spell_range(id).unwrap_or((0.0, 0.0));
        fiche.portee_min = min;
        fiche.portee_max = max;
    }
}

/// TSK-513 : empreinte des modificateurs de talents (triee), pour savoir quand redecrire les sorts.
fn signature_des_talents(ctx: &quest3d_lua::state::ContexteDeCout) -> Vec<(bool, u8, u8, i32)> {
    let mut v: Vec<(bool, u8, u8, i32)> = ctx
        .talents_plat
        .iter()
        .map(|(&(op, bit), &val)| (true, op, bit, val))
        .chain(ctx.talents_pct.iter().map(|(&(op, bit), &val)| (false, op, bit, val)))
        .collect();
    v.sort_unstable();
    v
}

/// TSK-513 : description de chaque sort du grimoire, jetons remplaces et talents du joueur appliques.
fn decrire_les_sorts(st: &mut quest3d_lua::LuaGameState, icones: &crate::icon_cache::IconCache) {
    let descriptions: Vec<(u32, String)> = st
        .grimoire_sorts
        .iter()
        .filter_map(|(&id, fiche)| {
            let etat: &quest3d_lua::LuaGameState = st;
            icones
                .get_spell_description_modifiee(id, |op| quest3d_lua::api::spell::modificateur_de_talent(etat, fiche, op))
                .map(|d| (id, d))
        })
        .collect();
    for (id, d) in descriptions {
        if let Some(f) = st.grimoire_sorts.get_mut(&id) {
            f.description = d;
        }
    }
}

/// Rebatit le grimoire du Lua quand les sorts connus changent, et previent
/// le FrameXML (`SPELLS_CHANGED`, que `SpellBookFrame` ecoute).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn sync_lua_grimoire_system(
    spellbook: Res<crate::spell_ui::Spellbook>,
    tables: Option<Res<TablesDuGrimoire>>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    windows: Query<&Window>,
    mut gui_state: ResMut<quest3d_gui::GuiState>,
    mut signature: Local<Vec<u32>>,
    mut signature_talents: Local<Option<Vec<(bool, u8, u8, i32)>>>,
) {
    // TSK-1297 : en Cata, le grimoire est celui de l'interface 4.4, monte hors du registre des familles.
    if !registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::Spellbook)) && !crate::hud_cata::cata_actif() {
        return;
    }
    let Some(tables) = tables else { return };
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let a_rafraichir = std::mem::take(&mut engine.state.write().grimoire_a_rafraichir);
    // TSK-513 : les talents changent les nombres des descriptions (`SMSG_SET_FLAT/PCT_SPELL_MODIFIER`).
    let talents = signature_des_talents(&engine.state.read().contexte_de_cout);
    if *signature == spellbook.known_spells && signature_talents.as_ref() != Some(&talents) {
        decrire_les_sorts(&mut engine.state.write(), &icon_cache);
        *signature_talents = Some(talents.clone());
    }
    if *signature == spellbook.known_spells {
        if a_rafraichir {
            if let Err(e) = engine.fire_event("SPELLS_CHANGED", &[]) {
                warn!("[grimoire] SPELLS_CHANGED en echec : {e}");
            }
            reexporter(&engine, &windows, &mut gui_state);
        }
        return;
    }
    *signature = spellbook.known_spells.clone();

    let (onglets, mut fiches) = batir(
        &spellbook.known_spells,
        &tables,
        &|id| icon_cache.get_spell_name(id).map(str::to_string),
        &|id| {
            icon_cache
                .get_spell_icon_name(id)
                // TSK-1297 : une icone 4.4 est un FileDataID (`fdid:N`), deja un chemin lisible.
                .map(|n| if n.starts_with("fdid:") { n.to_string() } else { format!("Interface\\Icons\\{n}") })
                .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into())
        },
        &|icone| icon_cache.get_icon_path_by_icon_id(icone).map(str::to_string),
    );
    completer_les_fiches(&mut fiches, &icon_cache);
    info!("[grimoire] {} onglets, {} sorts", onglets.len(), fiches.len());
    {
        let mut st = engine.state.write();
        // TSK-952 : compagnons (ligne 777) et montures (ligne 778) parmi les sorts connus.
        let compagnon = |id: &u32| {
            let fiche = fiches.get(id);
            quest3d_lua::state::CompagnonLua {
                sort: *id,
                nom: fiche.map(|f| f.nom.clone()).or_else(|| icon_cache.get_spell_name(*id).map(str::to_string)).unwrap_or_else(|| format!("Sort {id}")),
                icone: fiche.map(|f| f.icone.clone()).unwrap_or_default(),
            }
        };
        st.compagnons = spellbook.known_spells.iter().filter(|id| tables.ligne_de(**id) == Some(777)).map(compagnon).collect();
        st.montures = spellbook.known_spells.iter().filter(|id| tables.ligne_de(**id) == Some(778)).map(compagnon).collect();
        st.formes_connues = onglets
            .iter()
            .flat_map(|o| o.sorts.iter().copied())
            .filter_map(|id| {
                // Forme du serveur, ou 0 pour une présence / aura de la liste (TSK-814).
                let forme = icon_cache
                    .get_spell_shapeshift_form(id)
                    .or_else(|| crate::spell_mechanics::POSTURES.iter().any(|g| g.contains(&id)).then_some(0))?;
                let fiche = fiches.get(&id)?;
                Some(quest3d_lua::state::FormeConnue { sort: id, forme, nom: fiche.nom.clone(), icone: fiche.icone.clone() })
            })
            .collect();
        // TSK-1067 : de quoi quitter la forme avant un sort qu'elle interdit (`autoUnshift`).
        st.sorts_hors_forme = spellbook.known_spells.iter().filter_map(|id| icon_cache.sort_hors_forme(*id).map(|m| (*id, m))).collect();
        // TSK-813 C08 : de quoi griser un sort que la forme interdit ou qui en exige une.
        st.exigences_de_forme = spellbook.known_spells.iter().filter_map(|id| icon_cache.exigence_de_forme(*id).map(|e| (*id, e))).collect();
        st.formes_postures = icon_cache.formes_postures();
        st.grimoire = onglets;
        st.grimoire_sorts = fiches;
        decrire_les_sorts(&mut st, &icon_cache);
        st.vitesses_de_forme = icon_cache.shapeshift_attack_speeds();
        st.barres_de_forme = icon_cache.shapeshift_bonus_bars();
    }
    if let Err(e) = engine.fire_event("SPELLS_CHANGED", &[]) {
        warn!("[grimoire] SPELLS_CHANGED en echec : {e}");
    }
    // TSK-1067 : la barre des formes ne se refait que sur cet evenement (ou a l'entree en jeu,
    // avant que les formes soient connues) : jamais tire, elle restait cachee.
    if let Err(e) = engine.fire_event("UPDATE_SHAPESHIFT_FORMS", &[]) {
        warn!("[grimoire] UPDATE_SHAPESHIFT_FORMS en echec : {e}");
    }
    reexporter(&engine, &windows, &mut gui_state);
}

fn reexporter(engine: &quest3d_lua::LuaEngine, windows: &Query<&Window>, gui_state: &mut quest3d_gui::GuiState) {
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        // TSK-1067 : `UPDATE_SHAPESHIFT_FORMS` montre la barre des formes, fille de `MainMenuBar` :
        // sans re-export des barres, l'arene gardait la barre cachee.
        for famille in [crate::gui_host::UiFamily::Spellbook, crate::gui_host::UiFamily::ActionBars] {
            let roots = famille.root_frames();
            let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &roots);
            crate::gui_host::merge_lua_sub_arena_into_gui_state(gui_state, sub, &roots, screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables_du_client() -> Option<(TablesDuGrimoire, crate::icon_cache::IconCache)> {
        let dir = crate::world_source::resolve_mpq_client_dir()?;
        let sans: [std::path::PathBuf; 0] = [];
        let mpq = MpqSet::open(&dir, &sans).ok()?;
        let tables = TablesDuGrimoire::load(&mpq);
        Some((tables, crate::icon_cache::IconCache::new()))
    }

    /// Guerrier : Heroic Strike rangs 1 et 2 et Battle Shout rangs 1 et 2
    /// (Armes, Fureur), Parade (General, passif), Attaque. Un seul rang par
    /// sort, le plus haut ; les onglets de classe portent leur nom.
    #[test]
    fn le_grimoire_d_un_guerrier_se_range_par_specialisation() {
        let Some((tables, icones)) = tables_du_client() else {
            eprintln!("aucun client monte : test neutre");
            return;
        };
        let connus = [6603, 78, 284, 6673, 5242, 3127, 9078, 5301];
        let (onglets, fiches) = batir(
            &connus,
            &tables,
            &|id| icones.get_spell_name(id).map(str::to_string),
            &|_| String::new(),
            &|_| None,
        );
        let noms: Vec<&str> = onglets.iter().map(|o| o.nom.as_str()).collect();
        assert_eq!(noms, vec!["General", "Arms", "Fury"], "onglets : {noms:?}");
        assert!(onglets[1].sorts.contains(&284), "Heroic Strike rang 2 dans Armes");
        assert!(!onglets[1].sorts.contains(&78), "le rang 1 est masque");
        assert!(onglets[2].sorts.contains(&5242), "Battle Shout rang 2 dans Fureur");
        assert!(fiches[&3127].passif, "Parade est passive");
        assert!(!fiches.contains_key(&9078) && !fiches.contains_key(&5301), "Cloth et les etats internes sont caches");
        assert_eq!(fiches[&284].rang, "Rank 2");
    }

    /// Le chemin entier cote interface : la famille se charge, le grimoire du
    /// guerrier est pose, l'ecran s'ouvre et ses boutons portent les sorts.
    #[test]
    fn le_grimoire_du_framexml_montre_les_sorts_du_joueur() {
        let Some((tables, icones)) = tables_du_client() else { return };
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::Spellbook, "wotlk-stock")
            .expect("famille du grimoire");
        let (onglets, fiches) = batir(
            &[6603, 78, 284, 6673, 3127],
            &tables,
            &|id| icones.get_spell_name(id).map(str::to_string),
            &|_| "Interface\\Icons\\INV_Misc_QuestionMark".into(),
            &|_| None,
        );
        {
            let mut st = engine.state.write();
            st.grimoire = onglets;
            st.grimoire_sorts = fiches;
        }
        engine.fire_event("SPELLS_CHANGED", &[]).expect("SPELLS_CHANGED");
        let (ouvert, premier, onglet2): (bool, String, String) = engine
            .lua
            .load(
                r#"
                ToggleSpellBook(BOOKTYPE_SPELL)
                return SpellBookFrame:IsShown(), tostring(SpellButton1SpellName:GetText()),
                       tostring(SpellBookSkillLineTab2 and SpellBookSkillLineTab2.tooltip)
            "#,
            )
            .eval()
            .expect("ouverture du grimoire");
        assert!(ouvert, "ToggleSpellBook doit ouvrir le grimoire");
        assert_eq!(premier, "Auto Attack", "premier sort de l'onglet General (nom 3.3.5a du sort 6603, TSK-678)");
        assert_eq!(onglet2, "Arms", "le deuxieme onglet est la specialisation Armes");

        // Changer d'onglet : `UpdateSpells` leve le drapeau, l'hote tire
        // `SPELLS_CHANGED`, les boutons montrent l'onglet Armes.
        engine.lua.load("SpellBookSkillLineTab_OnClick(nil, 2)").exec().expect("onglet 2");
        assert!(std::mem::take(&mut engine.state.write().grimoire_a_rafraichir), "UpdateSpells leve le drapeau");
        engine.fire_event("SPELLS_CHANGED", &[]).expect("SPELLS_CHANGED");
        let premier: String = engine.lua.load("return tostring(SpellButton1SpellName:GetText())").eval().unwrap();
        assert_eq!(premier, "Heroic Strike", "premier sort de l'onglet Armes");
    }
}

/// TSK-1128 : boutons (case, ancien sort) a remplacer par `nouveau` : meme nom, rang inferieur.
fn boutons_a_monter(barres: &[(u32, u32)], nouveau: u32, nom: &dyn Fn(u32) -> Option<String>, rang: &dyn Fn(u32) -> u32) -> Vec<(u32, u32)> {
    let (Some(nom_nouveau), r_nouveau) = (nom(nouveau), rang(nouveau)) else { return Vec::new() };
    barres
        .iter()
        .copied()
        .filter(|&(_, ancien)| ancien != nouveau && rang(ancien) < r_nouveau && nom(ancien).as_deref() == Some(nom_nouveau.as_str()))
        .collect()
}

/// TSK-1128 : un rang superieur appris en cours de partie remplace l'ancien sur les barres (le client le fait :
/// AzerothCore n'envoie pas `SMSG_SUPERCEDED_SPELL` pour `.learn`), et le serveur garde le nouveau bouton.
/// La premiere liste (connexion) ne change rien : la barre du serveur fait foi.
pub fn monter_les_rangs_sur_les_barres_system(
    mut spellbook: ResMut<crate::spell_ui::Spellbook>,
    tables: Option<Res<TablesDuGrimoire>>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    world_conn: Option<Res<crate::net_shared::WorldConnection>>,
    mut connus: Local<Option<std::collections::HashSet<u32>>>,
) {
    let Some(tables) = tables else { return };
    let actuels: std::collections::HashSet<u32> = spellbook.known_spells.iter().copied().collect();
    let Some(avant) = connus.replace(actuels.clone()) else { return };
    // Une liste entierement nouvelle (connexion, autre personnage) n'est pas un apprentissage.
    if avant.is_empty() || actuels.len() > avant.len() + 300 || avant.intersection(&actuels).next().is_none() {
        return;
    }
    let nouveaux: Vec<u32> = actuels.difference(&avant).copied().collect();
    if nouveaux.is_empty() {
        return;
    }
    let nom = |id: u32| icon_cache.get_spell_name(id).map(str::to_string);
    let rang = |id: u32| tables.rang(id).map(numero_de_rang).unwrap_or(0);
    let mut barres: Vec<(u32, u32)> = Vec::new();
    for (i, slot) in spellbook.bars.first().map(|b| b.slots.as_slice()).unwrap_or(&[]).iter().enumerate() {
        if let Some(crate::spell_ui::ActionSlot::Spell(id)) = slot {
            barres.push((i as u32, *id));
        }
    }
    for (&case, slot) in &spellbook.cases_hautes {
        if let crate::spell_ui::ActionSlot::Spell(id) = slot {
            barres.push((case - 1, *id));
        }
    }
    // Plusieurs rangs appris d'un coup (`.learn`, entraineur) : le plus haut l'emporte sur chaque bouton.
    let mut choix: std::collections::HashMap<u32, (u32, u32)> = std::collections::HashMap::new();
    for nouveau in nouveaux {
        for (bouton, ancien) in boutons_a_monter(&barres, nouveau, &nom, &rang) {
            let garde = choix.get(&bouton).is_some_and(|&(_, deja)| rang(deja) >= rang(nouveau));
            if !garde {
                choix.insert(bouton, (ancien, nouveau));
            }
        }
    }
    for (bouton, (ancien, nouveau)) in choix {
        {
            info!("[sorts] bouton {bouton} : rang {ancien} -> {nouveau}");
            let slot = crate::spell_ui::ActionSlot::Spell(nouveau);
            if let Some(s) = spellbook.bars.first_mut().and_then(|b| b.slots.get_mut(bouton as usize)) {
                *s = Some(slot);
            } else {
                spellbook.cases_hautes.insert(bouton + 1, slot);
            }
            if let Some(c) = world_conn.as_ref() {
                c.send(quest3d_net::world::WorldCommand::SetActionButton { button: bouton as u8, action: nouveau, action_type: 0 });
            }
        }
    }
}

#[cfg(test)]
mod tests_tsk1128 {
    use super::*;

    /// Eclat lunaire rang 1 sur le bouton 1 : le rang 12 appris le remplace ; un autre sort et un rang inferieur, non.
    #[test]
    fn un_rang_superieur_remplace_l_ancien_sur_la_barre() {
        let noms = |id: u32| Some(if matches!(id, 8921 | 26988 | 8924) { "Moonfire" } else { "Wrath" }.to_string());
        let rangs = |id: u32| match id { 8921 => 1, 8924 => 2, 26988 => 12, 5176 => 1, _ => 0 };
        let barres = [(0, 5176), (1, 8921)];
        assert_eq!(boutons_a_monter(&barres, 26988, &noms, &rangs), vec![(1, 8921)]);
        assert_eq!(boutons_a_monter(&[(1, 26988)], 8924, &noms, &rangs), vec![], "un rang inferieur ne remplace rien");
    }
}
