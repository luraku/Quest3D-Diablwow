//! Moteur d'exécution Lua 5.1 pour l'interface utilisateur de World of Warcraft

use std::path::Path;
use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;

use crate::state::LuaGameState;
use crate::events::EventDispatcher;
use crate::addon_loader::AddonLoader;
use crate::api::register_all;
use crate::budget::{Entree, GenreEntree};

/// Moteur Lua principal (0% Bevy) encapsulant la VM mlua 5.1 et l'état du jeu
pub struct LuaEngine {
    pub lua: Lua,
    pub state: Arc<RwLock<LuaGameState>>,
    pub dispatcher: Arc<RwLock<EventDispatcher>>,
    /// TSK-930 : catalogue des addons, partage avec l'API Lua (`LoadAddOn`, `GetAddOnInfo`...).
    pub addon_loader: Arc<RwLock<AddonLoader>>,
}

impl LuaEngine {
    /// Initialise une nouvelle instance du moteur Lua avec toutes les bibliothèques et bindings WoW
    pub fn new() -> LuaResult<Self> {
        // TSK-936 : la bibliotheque `debug` est chargee pour `debugstack` (la pile d'une erreur
        // attrapee par `pcall`, que le gestionnaire d'erreur du client et des addons Ace lisent),
        // puis retiree des globales comme dans le client, qui n'expose que `debugstack`,
        // `debuglocals` et `debugprofile*`.
        let lua = unsafe { Lua::unsafe_new_with(LuaStdLib::ALL_SAFE | LuaStdLib::DEBUG, LuaOptions::default()) };
        // TSK-1419 : plafond memoire et budget d'instructions par point d'entree.
        crate::budget::installer(&lua, &crate::budget::ReglagesBudget::depuis_l_environnement())?;
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        let dispatcher = Arc::new(RwLock::new(EventDispatcher::new()));

        // Enregistre les APIs Blizzard (Unit*, Spell*, Action*, Chat*, Item*, System*, Frame*)
        register_all(&lua, state.clone(), dispatcher.clone())?;
        let addon_loader = Arc::new(RwLock::new(AddonLoader::new()));
        crate::api::addons::register(&lua, addon_loader.clone(), dispatcher.clone())?;
        crate::api::compat_addons::register(&lua, state.clone())?;

        Ok(Self {
            lua,
            state,
            dispatcher,
            addon_loader,
        })
    }

    /// TSK-930 : decouvre les addons tiers de `dossier`, restaure leurs SavedVariables depuis
    /// `sauvegardes`, charge ceux qui ne sont pas a la demande (`ADDON_LOADED` pour chacun) ;
    /// rend les noms charges.
    pub fn charger_les_addons_tiers(&self, dossier: &Path, sauvegardes: &Path) -> Vec<String> {
        let decouverts = match self.addon_loader.write().decouvrir_les_addons_tiers(dossier) {
            Ok(n) => n,
            Err(e) => {
                log::warn!("[addons] {} : {e}", dossier.display());
                return Vec::new();
            }
        };
        if decouverts == 0 {
            return Vec::new();
        }
        // TSK-1151 : dossier de chaque addon, pour `PlaySoundFile("Interface\\AddOns\\<addon>\\...")`.
        {
            let loader = self.addon_loader.read();
            let mut st = self.state.write();
            for (nom, info) in &loader.addons {
                st.dossiers_des_addons.insert(nom.to_ascii_lowercase(), info.directory.clone());
            }
        }
        let deja_charges: std::collections::HashSet<String> = self.addon_loader.read().addons_charges().into_iter().collect();
        let noms: Vec<String> = self.addon_loader.read().load_order.clone();
        // TSK-981 : un addon qui vise l'API recente installe la couche de compatibilite (additive).
        {
            let loader = self.addon_loader.read();
            let recent = loader.addons.values().any(|i| crate::api::compat_retail::demande_l_api_recente(i.metadata.get("interface").map(String::as_str), i.metadata.get("x-quest3d-api").map(String::as_str)));
            if recent {
                if let Err(e) = crate::api::compat_retail::installer(&self.lua) {
                    log::warn!("[addons] couche API recente : {e}");
                } else {
                    log::info!("[addons] couche de compatibilite API recente installee (TSK-981)");
                }
            }
        }
        // TSK-979 : `## X-Quest3D-Permissions: weather, time, record, replay, packets` (ou `*`).
        {
            let loader = self.addon_loader.read();
            let mut st = self.state.write();
            for (nom, info) in &loader.addons {
                if let Some(p) = info.metadata.get("x-quest3d-permissions") {
                    let liste: Vec<String> = p.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
                    st.permissions_quest3d.insert(nom.to_lowercase(), liste);
                }
            }
        }
        for nom in noms {
            let (a_la_demande, charge) = {
                let l = self.addon_loader.read();
                let Some(info) = l.addons.get(&nom) else { continue };
                (info.load_on_demand, info.is_loaded)
            };
            if a_la_demande || charge {
                continue;
            }
            match self.addon_loader.read().restore_saved_variables(&self.lua, &nom, sauvegardes) {
                Ok(n) if n > 0 => log::info!("[addons] {nom} : {n} SavedVariables restaurees"),
                Ok(_) => {}
                Err(e) => log::warn!("[addons] {nom} : SavedVariables illisibles : {e}"),
            }
            let (ok, raison) = crate::api::addons::charger_un_addon(&self.lua, &self.addon_loader, &self.dispatcher, &nom);
            if !ok {
                log::warn!("[addons] {nom} non charge : {}", raison.unwrap_or_default());
            }
        }
        // Les dependances chargees au passage comptent aussi (LibStub par un addon qui en depend).
        self.addon_loader.read().addons_charges().into_iter().filter(|n| !deja_charges.contains(n)).collect()
    }

    /// TSK-930 : ecrit les SavedVariables de chaque addon charge dans `sauvegardes`.
    pub fn sauvegarder_les_saved_variables(&self, sauvegardes: &Path) -> usize {
        let loader = self.addon_loader.read();
        let mut total = 0;
        for nom in loader.addons_charges() {
            match loader.save_saved_variables(&self.lua, &nom, sauvegardes) {
                Ok(n) => total += n,
                Err(e) => log::warn!("[addons] {nom} : sauvegarde des SavedVariables en echec : {e}"),
            }
        }
        total
    }

    /// Exécute un snippet de code Lua sans valeur de retour attendue
    pub fn execute(&self, script: &str) -> LuaResult<()> {
        let _entree = Entree::ouvrir(&self.lua, GenreEntree::Script);
        self.lua.load(script).exec()
    }

    /// Évalue une expression Lua et convertit le résultat vers le type Rust demandé
    pub fn eval<T: FromLuaMulti>(&self, expr: &str) -> LuaResult<T> {
        let _entree = Entree::ouvrir(&self.lua, GenreEntree::Script);
        self.lua.load(expr).eval()
    }

    /// Exécute un fichier de script Lua depuis le système de fichiers
    pub fn execute_file(&self, path: &Path) -> LuaResult<()> {
        let content = quest3d_plateforme::fs::read_to_string(path)
            .map_err(|e| LuaError::RuntimeError(format!("Impossible de lire le fichier {:?}: {}", path, e)))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("script.lua");
        let _entree = Entree::ouvrir(&self.lua, GenreEntree::Chargement);
        self.lua.load(&content).set_name(name).exec()
    }

    /// Déclenche un événement WoW et notifie tous les cadres enregistrés avec arguments textuels
    pub fn fire_event(&self, event_name: &str, args: &[&str]) -> LuaResult<usize> {
        let mut call_args = Vec::new();
        for &arg in args {
            call_args.push(LuaValue::String(self.lua.create_string(arg)?));
        }
        self.fire_event_with_values(event_name, LuaMultiValue::from_vec(call_args))
    }

    /// Déclenche un événement WoW avec arguments déjà typés
    pub fn fire_event_with_values(&self, event_name: &str, extra_args: LuaMultiValue) -> LuaResult<usize> {
        let n = diffuser_un_evenement(&self.lua, &self.dispatcher, event_name, extra_args)?;
        // TSK-1297 : l'interface 4.4 ouvre marchand, banque, formateur... sur `PLAYER_INTERACTION_MANAGER_FRAME_SHOW`
        // (type d'interaction) ; le socle Cata seul definit la table (evenement 3.3.5 -> {type, ouverture}).
        if let Ok(t) = self.lua.globals().get::<LuaTable>("__QUEST3D_INTERACTIONS__") {
            if let Ok(v) = t.get::<LuaTable>(event_name) {
                // `LuaInteger` : i64 sur le bureau, i32 en wasm32 (Lua 5.1, `ptrdiff_t`) ; i64 cassait le build web.
                let (genre, ouvre): (LuaInteger, bool) = (v.get(1)?, v.get(2)?);
                let nom = if ouvre { "PLAYER_INTERACTION_MANAGER_FRAME_SHOW" } else { "PLAYER_INTERACTION_MANAGER_FRAME_HIDE" };
                return Ok(n + diffuser_un_evenement(&self.lua, &self.dispatcher, nom, LuaMultiValue::from_vec(vec![LuaValue::Integer(genre)]))?);
            }
        }
        Ok(n)
    }

}

/// TSK-935 : `this`, `event`, `arg1..arg9` avant un gestionnaire, comme le client 3.3.5a le
/// faisait encore pour les addons de l'epoque Vanilla.
pub fn poser_les_globales_de_gestionnaire(lua: &Lua, cadre: &LuaTable, evenement: Option<&str>, args: &LuaMultiValue) {
    let g = lua.globals();
    let _ = g.set("this", cadre.clone());
    if let Some(e) = evenement {
        let _ = g.set("event", e);
    }
    let mut it = args.iter();
    for i in 1..=9 {
        let v = it.next().cloned().unwrap_or(LuaValue::Nil);
        let _ = g.set(format!("arg{i}"), v);
    }
}

/// Diffuse un evenement WoW a tous les cadres abonnes (TSK-930 : partage entre le moteur et
/// `LoadAddOn`, qui diffuse `ADDON_LOADED` depuis une fonction Lua).
///
/// TSK-542 palier C : chaque `OnEvent` est independant dans le client.
/// Ici le `?` sur l'appel interrompait toute la diffusion au premier
/// abonne en echec : `UNIT_LEVEL` mourait sur un `SpellBookFrame` absent
/// et `PaperDollFrame` ne recevait jamais l'evenement, donc l'entete de
/// la fiche gardait le texte de secours du XML. On continue la tournee
/// et on rend la premiere erreur a la fin, pour que l'appelant la
/// journalise sans qu'elle prive les autres cadres de l'evenement.
/// TSK-936 : le texte complet d'une erreur Lua, cause et pile comprises, quelle que soit la
/// couche mlua qui l'enveloppe (`CallbackError`, `BadArgument`, `WithContext`).
pub fn texte_d_erreur(e: &LuaError) -> String {
    match e {
        LuaError::CallbackError { traceback, cause } => format!("{}\n{traceback}", texte_d_erreur(cause)),
        LuaError::BadArgument { pos, name, cause, .. } => match name {
            Some(n) => format!("bad argument #{pos} to '{n}': {}", texte_d_erreur(cause)),
            None => format!("bad argument #{pos}: {}", texte_d_erreur(cause)),
        },
        LuaError::WithContext { context, cause } => format!("{context} : {}", texte_d_erreur(cause)),
        autre => autre.to_string(),
    }
}

/// Vrai quand un script a pose un gestionnaire d'erreur (`seterrorhandler`).
fn gestionnaire_d_erreur_pose(lua: &Lua) -> bool {
    matches!(lua.globals().get::<LuaValue>("__QUEST3D_ERRORHANDLER__"), Ok(LuaValue::Function(_)))
}

pub fn diffuser_un_evenement(lua: &Lua, dispatcher: &Arc<RwLock<EventDispatcher>>, event_name: &str, extra_args: LuaMultiValue) -> LuaResult<usize> {
    let subscribers = dispatcher.read().get_subscribers(event_name);
    let mut dispatched_count = 0;
    let mut premiere_erreur: Option<LuaError> = None;

    for frame_name in subscribers {
        // Le cadre par son nom : `_G`, puis le registre des cadres anonymes (TSK-934).
        if let Some(frame) = crate::api::frame::cadre_par_nom(lua, frame_name.as_str()) {
            if let Ok(scripts) = frame.get::<LuaTable>("__scripts") {
                if let Ok(on_event) = scripts.get::<LuaFunction>("OnEvent") {
                    // Prépare les arguments : (self, event, arg1, arg2, ...)
                    let mut call_args = Vec::new();
                    call_args.push(LuaValue::Table(frame.clone()));
                    call_args.push(LuaValue::String(lua.create_string(event_name)?));
                    for val in extra_args.clone() {
                        call_args.push(val);
                    }
                    // TSK-935 : les globales `this`, `event`, `arg1..arg9` de l'ancienne
                    // convention (Vanilla / TBC), que 3.3.5a posait encore pour les vieux addons.
                    poser_les_globales_de_gestionnaire(lua, &frame, Some(event_name), &extra_args);

                    let multi_args = LuaMultiValue::from_vec(call_args);
                    // TSK-1419 : chaque `OnEvent` a son budget (partage s'il est diffuse par un script).
                    let entree = Entree::ouvrir(lua, GenreEntree::Script);
                    let resultat = on_event.call::<()>(multi_args);
                    drop(entree);
                    match resultat {
                        Ok(()) => dispatched_count += 1,
                        Err(erreur) => {
                            // TSK-936 : comme le client, chaque erreur d'`OnEvent` va au
                            // gestionnaire pose par `seterrorhandler` et la diffusion continue ;
                            // sans gestionnaire, la premiere erreur remonte a l'hote qui la journalise.
                            if gestionnaire_d_erreur_pose(lua) {
                                let texte = texte_d_erreur(&erreur);
                                log::error!("[lua] {event_name} sur {frame_name} : {texte}");
                                crate::releve::noter(format!("{event_name} sur {frame_name} : {texte}"));
                                crate::api::system::remettre_au_gestionnaire_d_erreur(lua, &format!("{event_name} ({frame_name}) : {texte}"));
                            } else if premiere_erreur.is_none() {
                                premiere_erreur = Some(erreur);
                            }
                        }
                    }
                }
            }
        }
    }

    match premiere_erreur {
        Some(erreur) => Err(erreur),
        None => Ok(dispatched_count),
    }
}

impl LuaEngine {

    /// Déclenche un script sur un cadre particulier avec propagation des erreurs (OnClick, OnEnter, etc.)
    pub fn fire_frame_script(&self, frame_name: &str, script_name: &str, inline_code: Option<&str>) -> LuaResult<bool> {
        let empty_args = LuaMultiValue::new();
        self.fire_frame_script_with_args(frame_name, script_name, empty_args, inline_code)
    }

    /// Déclenche un script sur un cadre particulier avec arguments typés et propagation stricte d'erreur
    pub fn fire_frame_script_with_args(
        &self,
        frame_name: &str,
        script_name: &str,
        extra_args: LuaMultiValue,
        inline_code: Option<&str>,
    ) -> LuaResult<bool> {
        // TSK-1419 : clic, touche, saisie (`/run` passe par `OnEnterPressed`) : budget d'un script.
        let _entree = Entree::ouvrir(&self.lua, GenreEntree::Script);
        let frame = if !frame_name.is_empty() {
            crate::api::frame::cadre_par_nom(&self.lua, frame_name)
        } else {
            None
        };
        if let Some(f) = frame.as_ref() {
            poser_les_globales_de_gestionnaire(&self.lua, f, None, &extra_args);
        }

        // TSK-548 : une case a cocher change d'etat d'elle-meme au clic, avant
        // son `OnClick`, comme dans le client. `InboxFrame_OnClick` ouvre le
        // courrier seulement si `self:GetChecked()` est vrai : sans bascule,
        // chaque clic le refermait.
        if script_name == "OnClick" {
            if let Some(ref f) = frame {
                let est_case = f
                    .get::<Option<String>>("frameType")
                    .ok()
                    .flatten()
                    .is_some_and(|t| t.eq_ignore_ascii_case("CheckButton"));
                let actif = f.get::<Option<bool>>("enabled").ok().flatten() != Some(false);
                if est_case && actif {
                    let coche = f.get::<Option<bool>>("checked").ok().flatten().unwrap_or(false);
                    f.set("checked", !coche)?;
                    // TSK-1126 : sans cela l'hote ne reexportait pas la famille : coche jamais dessinee.
                    crate::api::frame::marquer_affichage_change(&self.lua, f)?;
                }
            }
        }

        // 1. Si un script a été attaché via Frame:SetScript
        if let Some(ref f) = frame {
            if let Ok(scripts) = f.get::<LuaTable>("__scripts") {
                if let Ok(func) = scripts.get::<LuaFunction>(script_name) {
                    let mut call_args = vec![LuaValue::Table(f.clone())];
                    for val in extra_args {
                        call_args.push(val);
                    }
                    func.call::<()>(LuaMultiValue::from_vec(call_args))?;
                    return Ok(true);
                }
            }
        }

        // 2. Sinon, si un code inline FrameXML est fourni
        if let Some(code) = inline_code {
            if !code.trim().is_empty() {
                if let Some(ref f) = frame {
                    let wrapped = format!("local self, arg1, arg2, arg3 = ...\n{}", code);
                    let func = self.lua.load(&wrapped).into_function()?;
                    let mut call_args = vec![LuaValue::Table(f.clone())];
                    for val in extra_args {
                        call_args.push(val);
                    }
                    func.call::<()>(LuaMultiValue::from_vec(call_args))?;
                    return Ok(true);
                } else {
                    self.lua.load(code).exec()?;
                    return Ok(true);
                }
            }
        }

        Ok(false)
    }

    /// Met à jour le temps de simulation et appelle les scripts OnUpdate sur les frames visibles
    pub fn update(&mut self, dt: f32) -> LuaResult<()> {
        {
            let mut st = self.state.write();
            st.current_time += dt;
        }

        // TSK-544 : chaque script est isole, comme dans le client. Sans
        // `pcall`, le premier `OnUpdate` en erreur (il en reste plusieurs,
        // faute d'API) interrompait la boucle : les cadres suivants dans
        // l'ordre de `pairs` ne tournaient jamais, et cet ordre changeant avec
        // la table, un fondu (`UIFrameFade_OnUpdate`) finissait ou non selon
        // le chargement. Chaque erreur est rendue une seule fois par cadre.
        let onupdate_caller = r#"
            local dt, appel = ...
            appel = appel or pcall
            local nouvelles = {}
            if _G.__ONUPDATE_FRAMES__ then
                local deja = _G.__ONUPDATE_ERREURS__ or {}
                _G.__ONUPDATE_ERREURS__ = deja
                for f, active in pairs(_G.__ONUPDATE_FRAMES__) do
                    -- Comme le client : seuls les cadres visibles (eux et leurs
                    -- parents) recoivent OnUpdate. `IsShown` seul faisait
                    -- tourner la barre de l'hotel des ventes, les minuteurs de
                    -- butin de groupe... dans des parents caches (retour du 28/09).
                    local visible = f and ((f.IsVisible and f:IsVisible()) or (not f.IsVisible and f.IsShown and f:IsShown()))
                    if active and visible then
                        local scripts = f.__scripts
                        if scripts and scripts.OnUpdate then
                            -- TSK-1419 : chaque OnUpdate a son budget d'instructions.
                            local ok, err = appel(scripts.OnUpdate, f, dt)
                            if not ok and not deja[f] then
                                deja[f] = true
                                local nom = f.GetName and f:GetName() or "?"
                                nouvelles[#nouvelles + 1] = tostring(nom) .. " : " .. tostring(err)
                            end
                        end
                    end
                end
            end
            -- C_Timer, AceTimer et groupes d'animation (compat_addons) : jamais avances en jeu
            -- avant (seuls les tests les appelaient) ; Spoken attendait son chargement differe.
            if __QUEST3D_TICK_TIMERS__ then
                local ok, err = appel(__QUEST3D_TICK_TIMERS__)
                if not ok then nouvelles[#nouvelles + 1] = "C_Timer : " .. tostring(err) end
            end
            return nouvelles
        "#;
        let _entree = Entree::ouvrir(&self.lua, GenreEntree::Script);
        let appel = crate::budget::fonction_d_appel_budgete(&self.lua);
        let erreurs: Vec<String> = self.lua.load(onupdate_caller).call((dt, appel))?;
        for e in erreurs {
            log::warn!("[FrameXML] OnUpdate en echec pour {e}");
            crate::releve::noter(format!("OnUpdate {e}"));
        }
        Ok(())
    }
}

impl Default for LuaEngine {
    fn default() -> Self {
        Self::new().expect("Échec d'initialisation de la machine virtuelle Lua")
    }
}


#[cfg(test)]
mod tests {
    use crate::LuaEngine;

    /// TSK-548 : une case a cocher est cochee quand son `OnClick` s'execute.
    #[test]
    fn une_case_a_cocher_bascule_avant_son_onclick() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            VU = nil
            local c = CreateFrame("CheckButton", "CaseCourrier", UIParent)
            c:SetScript("OnClick", function(self) VU = self:GetChecked() end)
        "#).unwrap();
        engine.fire_frame_script_with_args("CaseCourrier", "OnClick", mlua::MultiValue::new(), None).unwrap();
        assert_eq!(engine.eval::<Option<u32>>("return VU").unwrap(), Some(1));
        engine.fire_frame_script_with_args("CaseCourrier", "OnClick", mlua::MultiValue::new(), None).unwrap();
        assert_eq!(engine.eval::<Option<u32>>("return VU").unwrap(), None);
    }

    /// TSK-1431 : la coche passe au-dessus de l'icone de la case, meme declaree avant elle (gabarit des cases de
    /// race et de classe de l'ecran de creation) ; un calque deja choisi plus haut est garde.
    #[test]
    fn la_coche_se_dessine_sur_l_icone() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            local c = CreateFrame("CheckButton", "CaseRace", UIParent)
            local coche = c:CreateTexture(nil, "ARTWORK")
            c:SetCheckedTexture(coche)
            c:SetNormalTexture(c:CreateTexture("$parentNormalTexture", "ARTWORK"))
            COUCHE = coche:GetDrawLayer()
            local d = CreateFrame("CheckButton", "CaseHaute", UIParent)
            local h = d:CreateTexture(nil, "HIGHLIGHT")
            d:SetCheckedTexture(h)
            HAUTE = h:GetDrawLayer()
        "#).unwrap();
        assert_eq!(engine.eval::<String>("return COUCHE").unwrap(), "OVERLAY");
        assert_eq!(engine.eval::<String>("return HAUTE").unwrap(), "HIGHLIGHT");
    }

    /// TSK-651 : `Click()` bascule la case comme un clic de souris ; les
    /// panneaux d'options en tirent la nouvelle valeur de leur CVar.
    #[test]
    fn click_bascule_la_case_avant_son_onclick() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            VU = nil
            local c = CreateFrame("CheckButton", "CaseOption", UIParent)
            c:SetChecked(true)
            c:SetScript("OnClick", function(self) VU = self:GetChecked() end)
            c:Click()
        "#).unwrap();
        assert_eq!(engine.eval::<Option<u32>>("return VU").unwrap(), None);
    }

    /// TSK-1173 : `update` (appele a chaque trame par l'hote) fait partir les rappels de `C_Timer`.
    #[test]
    fn update_fait_partir_c_timer() {
        let mut engine = LuaEngine::new().unwrap();
        engine.execute("PARTI = 0 C_Timer.After(0.2, function() PARTI = 1 end)").unwrap();
        engine.update(0.1).unwrap();
        assert_eq!(engine.eval::<u32>("return PARTI").unwrap(), 0, "trop tot");
        engine.update(0.2).unwrap();
        assert_eq!(engine.eval::<u32>("return PARTI").unwrap(), 1);
    }

    /// TSK-544 : un `OnUpdate` en echec ne doit pas priver les autres cadres
    /// de leur tour. Plusieurs cadres qui tombent entourent le temoin pour que
    /// l'ordre de `pairs` ne puisse pas le placer avant toutes les erreurs.
    #[test]
    fn un_onupdate_en_echec_ne_prive_pas_les_autres() {
        let mut engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            TEMOIN = 0
            for i = 1, 5 do
                CreateFrame("Frame", "OnUpdateQuiTombe"..i, UIParent)
                    :SetScript("OnUpdate", function() CadreAbsentEtNil.champ = 1 end)
            end
            CreateFrame("Frame", "OnUpdateTemoin", UIParent)
                :SetScript("OnUpdate", function(_, dt) TEMOIN = TEMOIN + dt end)
            for i = 6, 10 do
                CreateFrame("Frame", "OnUpdateQuiTombe"..i, UIParent)
                    :SetScript("OnUpdate", function() CadreAbsentEtNil.champ = 1 end)
            end
        "#).unwrap();
        engine.update(0.25).unwrap();
        engine.update(0.25).unwrap();
        assert_eq!(engine.eval::<f32>("return TEMOIN").unwrap(), 0.5);
    }

    /// TSK-542 palier C : un abonne en echec ne doit pas priver les suivants de
    /// l'evenement. En session, `UNIT_LEVEL` mourait sur un cadre absent et
    /// `PaperDollFrame` ne le recevait jamais -- l'entete de la fiche gardait
    /// donc le texte de secours du XML, sans qu'aucune erreur ne la designe.
    #[test]
    fn un_abonne_en_echec_ne_prive_pas_les_suivants_de_l_evenement() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            TEMOIN = {}
            local premier = CreateFrame("Frame", "CadreQuiTombe", UIParent)
            premier:RegisterEvent("UNIT_LEVEL")
            premier:SetScript("OnEvent", function() CadreAbsentEtNil.champ = 1 end)
            local second = CreateFrame("Frame", "CadreQuiSuit", UIParent)
            second:RegisterEvent("UNIT_LEVEL")
            second:SetScript("OnEvent", function() TEMOIN.recu = true end)
        "#).unwrap();

        // L'erreur du premier abonne reste rendue a l'appelant, qui la
        // journalise : l'isolation ne doit pas la faire disparaitre.
        assert!(engine.fire_event("UNIT_LEVEL", &["player"]).is_err());
        assert!(
            engine.eval::<bool>("return TEMOIN.recu == true").unwrap(),
            "le second abonne n'a pas recu l'evenement que le premier a fait tomber",
        );
    }
}

#[cfg(test)]
mod tests_tsk1297 {
    /// Avec la table du socle Cata, un evenement d'ouverture 3.3.5 est aussi diffuse comme interaction 4.4 ;
    /// sans elle (WotLK), rien de plus.
    #[test]
    fn tsk1297_les_ouvertures_sont_relayees_en_interactions() {
        let m = super::LuaEngine::new().unwrap();
        m.lua.load("vus = {} ; local f = CreateFrame('Frame') ; f:RegisterEvent('PLAYER_INTERACTION_MANAGER_FRAME_SHOW') ; f:SetScript('OnEvent', function(_, e, t) vus[#vus + 1] = e .. ':' .. tostring(t) end)").exec().unwrap();
        m.fire_event("MERCHANT_SHOW", &[]).unwrap();
        assert_eq!(m.lua.load("return #vus").eval::<i64>().unwrap(), 0);
        m.lua.load("__QUEST3D_INTERACTIONS__ = { MERCHANT_SHOW = { 5, true } }").exec().unwrap();
        m.fire_event("MERCHANT_SHOW", &[]).unwrap();
        assert_eq!(m.lua.load("return vus[1]").eval::<String>().unwrap(), "PLAYER_INTERACTION_MANAGER_FRAME_SHOW:5");
    }

    /// TSK-522 : le bouton Pause du lecteur MP3 suspend la musique (`PauseMusic`, plus `StopMusic`)
    /// et Lecture la reprend ensuite (`ResumeMusic`) ; le pont les relaie a `MusicPlaylist`.
    #[test]
    fn tsk522_pause_puis_lecture_du_lecteur_mp3() {
        let engine = crate::LuaEngine::new().unwrap();
        engine
            .execute(include_str!("../../Interface/AddOns/Quest3D_MP3Player/Quest3D_MP3Player.lua"))
            .unwrap();
        engine.state.write().pending_played_sounds.clear();
        engine.execute("Quest3D_MP3Player_Play() Quest3D_MP3Player_Pause() Quest3D_MP3Player_Play()").unwrap();
        let sons = engine.state.read().pending_played_sounds.clone();
        assert_eq!(
            sons,
            vec!["MUSIC:Custom/Music/LegendsOfAzeroth.mp3".to_string(), "MUSIC_PAUSE".into(), "MUSIC_RESUME".into()]
        );
    }
}
