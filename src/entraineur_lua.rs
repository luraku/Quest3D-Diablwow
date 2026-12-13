//! TSK-1421 -- entraineur sous le FrameXML (`Blizzard_TrainerUI`, `ClassTrainerFrame`).
//!
//! `SMSG_TRAINER_LIST` (liste entiere, `TrainerWindowState::complete`) devient la liste de services de
//! `LuaGameState::entraineur` : nom, rang, icone et description de `Spell.dbc`, competence et sorts requis, etat
//! (disponible, indisponible, deja appris d'apres le grimoire). `TRAINER_SHOW` ouvre la fenetre du client,
//! `TRAINER_UPDATE` la rafraichit quand la liste change (un sort appris passe en gris), `TRAINER_CLOSED` la ferme.
//! `BuyTrainerService` part en `CMSG_TRAINER_BUY_SPELL` ; l'argent et la liste ne bougent qu'a la reponse du serveur.
//! La fenetre native (`trainer_native`) ne sert plus qu'en `--ui-legacy`.

use std::collections::HashSet;

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::api::entraineur::{EntraineurLua, IntentionEntraineur, ServiceDEntraineur};
use quest3d_lua::state::SkillLineData;
use quest3d_net::world::{TrainerList, WorldCommand};

use crate::gui_host::{UiFamily, UiFamilyRegistry};

/// Ce que l'hote sait d'un sort (`Spell.dbc`, `SkillLine.dbc`).
pub struct FicheDeSort {
    pub nom: Option<String>,
    pub rang: String,
    pub icone: Option<String>,
    pub description: String,
    pub ligne: Option<String>,
}

/// Les services de la liste du serveur, dans son ordre.
pub fn services(
    liste: &TrainerList,
    connus: &HashSet<u32>,
    competences: &[SkillLineData],
    fiche: &dyn Fn(u32) -> FicheDeSort,
    nom_de_ligne: &dyn Fn(u32) -> Option<String>,
) -> Vec<ServiceDEntraineur> {
    let nom_du_sort = |id: u32| fiche(id).nom.unwrap_or_else(|| format!("Spell {id}"));
    liste
        .spells
        .iter()
        .map(|s| {
            let f = fiche(s.spell_id);
            let competence = (s.req_skill_id != 0).then(|| {
                let nom = nom_de_ligne(s.req_skill_id).unwrap_or_else(|| format!("Skill {}", s.req_skill_id));
                let atteinte = competences.iter().any(|c| !c.is_header && c.name == nom && c.rank >= s.req_skill_val);
                (nom, s.req_skill_val, atteinte)
            });
            ServiceDEntraineur {
                sort: s.spell_id,
                nom: f.nom.unwrap_or_else(|| format!("Spell {}", s.spell_id)),
                rang: f.rang,
                icone: f.icone.map_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into(), |n| format!("Interface\\Icons\\{n}")),
                description: f.description,
                // Un sort appris depuis la liste (`SMSG_LEARNED_SPELL`) passe en gris sans attendre une nouvelle liste.
                etat: if connus.contains(&s.spell_id) {
                    2
                } else {
                    match s.usable_state {
                        0 => 0,
                        2 => 2,
                        _ => 1,
                    }
                },
                cout: s.cost_copper,
                points_de_metier: s.point_cost,
                niveau: s.req_level,
                competence,
                prerequis: [s.req_ability_1, s.req_ability_2, s.req_ability_3]
                    .into_iter()
                    .filter(|&a| a != 0)
                    .map(|a| (nom_du_sort(a), connus.contains(&a)))
                    .collect(),
                ligne: f.ligne.unwrap_or_default(),
            }
        })
        .collect()
}

#[derive(Default)]
pub struct EtatEntraineurLua {
    ouvert: bool,
    services: Vec<ServiceDEntraineur>,
    signature: String,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_entraineur_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut entraineur: ResMut<crate::spell_ui::TrainerWindowState>,
    spellbook: Res<crate::spell_ui::Spellbook>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    tables: Option<Res<crate::grimoire::TablesDuGrimoire>>,
    stats: Res<crate::net_entities::PlayerStats>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatEntraineurLua>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Trainer)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let guid = entraineur.complete.as_ref().or(entraineur.data.as_ref()).map_or(0, |d| d.trainer_guid);

    // Gestes du joueur.
    let gestes = std::mem::take(&mut engine.state.write().intentions_entraineur);
    for geste in gestes {
        match geste {
            IntentionEntraineur::Acheter(sort) if guid != 0 => {
                info!("[entraineur] achat du sort {sort} (entraineur {guid:#X})");
                world_conn.send(WorldCommand::TrainerBuySpell { trainer_guid: guid, spell_id: sort });
            }
            IntentionEntraineur::Acheter(_) => {}
            IntentionEntraineur::Fermer => entraineur.open = false,
        }
    }

    let ouvert = entraineur.open && (entraineur.complete.is_some() || entraineur.data.is_some());
    let connus: HashSet<u32> = spellbook.known_spells.iter().copied().collect();
    let liste = entraineur.complete.as_ref().or(entraineur.data.as_ref());
    let nouveaux = match (ouvert, liste) {
        (true, Some(liste)) => {
            let competences = engine.state.read().skills.clone();
            let fiche = |id: u32| FicheDeSort {
                nom: icones.as_deref().and_then(|c| c.get_spell_name(id)).map(str::to_string),
                rang: tables.as_deref().and_then(|t| t.rang(id)).unwrap_or_default().to_string(),
                icone: icones.as_deref().and_then(|c| c.get_spell_icon_name(id)).map(str::to_string),
                description: icones.as_deref().and_then(|c| c.get_spell_description(id)).unwrap_or_default(),
                ligne: tables.as_deref().and_then(|t| t.ligne_de(id).and_then(|l| t.nom_de_ligne(l))).map(str::to_string),
            };
            let nom_de_ligne = |l: u32| tables.as_deref().and_then(|t| t.nom_de_ligne(l)).map(str::to_string);
            services(liste, &connus, &competences, &fiche, &nom_de_ligne)
        }
        _ => Vec::new(),
    };
    let change = nouveaux != etat.services;
    if change {
        etat.services = nouveaux.clone();
    }
    if ouvert != etat.ouvert || change {
        let mut st = engine.state.write();
        let filtres = st.entraineur.filtres;
        let selection = if ouvert && st.entraineur.guid == guid { st.entraineur.selection } else { None };
        st.entraineur = EntraineurLua {
            ouvert,
            guid,
            metier: liste.is_some_and(|l| l.trainer_type == 2),
            salutation: liste.map(|l| l.greeting.clone()).unwrap_or_default(),
            services: nouveaux,
            filtres,
            selection,
        };
    }
    if ouvert != etat.ouvert {
        etat.ouvert = ouvert;
        let ev = if ouvert { "TRAINER_SHOW" } else { "TRAINER_CLOSED" };
        info!("[entraineur] {ev} ({} services)", etat.services.len());
        if let Err(err) = engine.fire_event(ev, &[]) {
            warn!("[entraineur] {ev} en echec : {err}");
        }
        // `UIParent` montre ou cache la fenetre sur ces evenements ; un ecran isole sans `UIParent_OnEvent` y supplee.
        let suite = if ouvert {
            "if ClassTrainerFrame and not ClassTrainerFrame:IsShown() and ClassTrainerFrame_Show then ClassTrainerFrame_Show() end"
        } else {
            "if ClassTrainerFrame and ClassTrainerFrame:IsShown() then HideUIPanel(ClassTrainerFrame) end"
        };
        if let Err(err) = engine.lua.load(suite).exec() {
            warn!("[entraineur] {ev} : {err}");
        }
    } else if ouvert && change {
        if let Err(err) = engine.fire_event("TRAINER_UPDATE", &[]) {
            warn!("[entraineur] TRAINER_UPDATE en echec : {err}");
        }
    }

    // Reexport quand ce qui se voit change pendant l'ouverture.
    let signature = if ouvert {
        format!(
            "{:?}|{}|{}",
            etat.services.iter().map(|s| (s.sort, s.etat)).collect::<Vec<_>>(),
            stats.coinage.unwrap_or(0),
            engine
                .lua
                .load("return tostring(GetTrainerSelectionIndex()) .. ':' .. FauxScrollFrame_GetOffset(ClassTrainerListScrollFrame) .. ':' .. (__generation_affichage or 0)")
                .eval::<String>()
                .unwrap_or_default()
        )
    } else {
        String::new()
    };
    if signature == etat.signature {
        return;
    }
    etat.signature = signature;
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Trainer.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::TrainerSpell;

    fn liste() -> TrainerList {
        TrainerList {
            trainer_guid: 0xF130_0000_0000_0042,
            trainer_type: 2,
            greeting: "Bonjour".into(),
            spells: vec![
                // First Aid (Apprentice), premier rang d'un metier : disponible.
                TrainerSpell { spell_id: 3273, usable_state: 0, cost_copper: 100, point_cost: 0, req_level: 1, ..Default::default() },
                // Journeyman : rang de competence 50 requis, et le rang precedent.
                TrainerSpell { spell_id: 3274, usable_state: 1, cost_copper: 500, req_level: 10, req_skill_id: 129, req_skill_val: 50, req_ability_1: 3273, ..Default::default() },
                // Deja appris au serveur.
                TrainerSpell { spell_id: 7934, usable_state: 2, ..Default::default() },
            ],
        }
    }

    fn fiche(id: u32) -> FicheDeSort {
        let nom = match id {
            3273 | 3274 => "First Aid",
            7934 => "Anti-Venom",
            _ => return FicheDeSort { nom: None, rang: String::new(), icone: None, description: String::new(), ligne: None },
        };
        FicheDeSort { nom: Some(nom.into()), rang: if id == 3274 { "Journeyman".into() } else { "Apprentice".into() }, icone: Some("Spell_Holy_SealOfSacrifice".into()), description: "Soins.".into(), ligne: Some("First Aid".into()) }
    }

    #[test]
    fn la_liste_du_serveur_devient_des_services() {
        let competences = vec![SkillLineData { name: "First Aid".into(), rank: 40, max_rank: 75, ..Default::default() }];
        let ligne = |l: u32| (l == 129).then(|| "First Aid".to_string());
        let s = services(&liste(), &HashSet::new(), &competences, &fiche, &ligne);
        assert_eq!(s.iter().map(|s| s.etat).collect::<Vec<_>>(), vec![0, 1, 2]);
        assert_eq!(s[0].icone, "Interface\\Icons\\Spell_Holy_SealOfSacrifice");
        assert_eq!(s[1].competence, Some(("First Aid".into(), 50, false)), "40 sur 50 : competence insuffisante");
        assert_eq!(s[1].prerequis, vec![("First Aid".into(), false)]);
        assert_eq!((s[1].rang.as_str(), s[1].cout, s[1].niveau), ("Journeyman", 500, 10));

        // Apres l'achat du premier rang (`SMSG_LEARNED_SPELL`), il passe en gris et le prerequis est rempli.
        let connus: HashSet<u32> = [3273].into();
        let s = services(&liste(), &connus, &competences, &fiche, &ligne);
        assert_eq!(s[0].etat, 2);
        assert_eq!(s[1].prerequis, vec![("First Aid".into(), true)]);
    }

    /// Le vrai `Blizzard_TrainerUI` du client, monte sans fenetre : `TRAINER_SHOW` ouvre `ClassTrainerFrame`, la
    /// liste s'affiche avec ses couleurs, un clic choisit, « Apprendre » depose l'achat, fermer previent l'hote.
    #[test]
    fn la_fenetre_du_client_s_ouvre_et_achete() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        crate::gui_host::init_ui_family(&engine, UiFamily::Trainer, "wotlk-stock").expect("famille Trainer");
        let present: bool = engine.lua.load("return ClassTrainerFrame ~= nil and ClassTrainerFrame_Show ~= nil").eval().unwrap();
        if !present {
            eprintln!("Blizzard_TrainerUI absent (QUEST3D_MPQ_CLIENT ?) : test saute");
            return;
        }
        let competences = vec![SkillLineData { name: "First Aid".into(), rank: 40, max_rank: 75, ..Default::default() }];
        let ligne = |l: u32| (l == 129).then(|| "First Aid".to_string());
        {
            let mut s = engine.state.write();
            s.money = 10_000;
            s.entraineur = EntraineurLua {
                ouvert: true,
                guid: 0x42,
                metier: true,
                salutation: "Bonjour".into(),
                services: services(&liste(), &HashSet::new(), &competences, &fiche, &ligne),
                ..Default::default()
            };
        }
        let essai = |code: &str| -> String {
            match engine.lua.load(code).exec() {
                Ok(()) => String::new(),
                Err(e) => e.to_string(),
            }
        };
        engine.fire_event("TRAINER_SHOW", &[]).expect("TRAINER_SHOW");
        assert_eq!(essai("if not ClassTrainerFrame:IsShown() then ClassTrainerFrame_Show() end"), "");
        assert!(engine.lua.load("return ClassTrainerFrame:IsShown()").eval::<bool>().unwrap(), "la fenetre de l'entraineur s'affiche");
        assert_eq!(essai("ClassTrainerFrame_Update()"), "", "liste");
        let texte = |nom: &str| -> String { engine.lua.load(format!("local f = _G['{nom}'] return f and f:GetText() or '<absent>'")).eval().unwrap() };
        assert_eq!(texte("ClassTrainerGreetingText"), "Bonjour");
        assert!(texte("ClassTrainerSkill1").contains("First Aid"), "premiere ligne : {}", texte("ClassTrainerSkill1"));
        assert!(engine.lua.load("return not ClassTrainerSkill3:IsShown()").eval::<bool>().unwrap(), "le sort deja appris est filtre");
        // Le premier (disponible) est choisi : « Apprendre » actif ; le deuxieme (rouge) : inactif.
        assert_eq!(essai("ClassTrainerSkillButton_OnClick(ClassTrainerSkill1, 'LeftButton')"), "");
        assert!(engine.lua.load("return ClassTrainerTrainButton:IsEnabled() == 1 or ClassTrainerTrainButton:IsEnabled() == true").eval::<bool>().unwrap());
        assert_eq!(essai("ClassTrainerTrainButton_OnClick(ClassTrainerTrainButton, 'LeftButton')"), "", "apprendre");
        assert_eq!(std::mem::take(&mut engine.state.write().intentions_entraineur), vec![IntentionEntraineur::Acheter(3273)]);
        assert_eq!(essai("ClassTrainerSkillButton_OnClick(ClassTrainerSkill2, 'LeftButton')"), "");
        assert!(!engine.lua.load("return ClassTrainerTrainButton:IsEnabled() == 1 or ClassTrainerTrainButton:IsEnabled() == true").eval::<bool>().unwrap(), "un sort indisponible ne s'apprend pas");
        assert!(texte("ClassTrainerSkillRequirements").contains("50"), "exigences : {}", texte("ClassTrainerSkillRequirements"));
        // Filtre « deja appris » coche : trois lignes.
        assert_eq!(essai("SetTrainerServiceTypeFilter('used', 1)"), "");
        assert!(engine.lua.load("return ClassTrainerSkill3:IsShown()").eval::<bool>().unwrap());
        // Fermer : l'hote est prevenu.
        assert_eq!(essai("HideUIPanel(ClassTrainerFrame)"), "");
        let s = engine.state.read();
        assert!(!s.entraineur.ouvert && s.intentions_entraineur.contains(&IntentionEntraineur::Fermer), "{:?}", s.intentions_entraineur);
    }
}
