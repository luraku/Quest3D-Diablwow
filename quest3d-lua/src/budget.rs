//! TSK-1419 : budgets memoire et d'execution des scripts Lua.
//!
//! - Plafond memoire global de la machine Lua. Par defaut il est verifie par le crochet (toutes
//!   les [`PAS_DU_CROCHET`] instructions) : au-dela, ramassage complet, puis erreur Lua ordinaire
//!   si la memoire reste au-dessus. En mode strict (`QUEST3D_LUA_MEMOIRE_STRICTE=1`), c'est
//!   `Lua::set_memory_limit` : toute allocation au-dela echoue (« not enough memory »), mais
//!   mlua protege alors chacun de ses appels (pcall interne) : +54 % mesure sur `update()` du
//!   FrameXML reel (build de test), contre +0,7 % pour le plafond verifie par le crochet.
//! - Budget d'instructions par point d'entree : un crochet de comptage (`lua_sethook`, toutes les
//!   [`PAS_DU_CROCHET`] instructions) compte les instructions executees depuis l'ouverture de
//!   l'entree ([`Entree::ouvrir`]) ; au-dela du budget, il leve une erreur Lua (chaine, avec la
//!   position du script) que le point d'entree traite comme toute autre erreur de script.
//!
//! Politique des entrees imbriquees : une entree ouverte dans une autre partage son compteur
//! (un `OnEvent` diffuse par un script compte dans le budget de ce script), sauf si son budget est
//! plus grand (un `LoadAddOn` depuis un clic) : elle compte alors a part, et l'entree exterieure
//! reprend son propre compte a la fin. Une fois le budget epuise, le crochet passe a chaque
//! instruction et leve une erreur a chacune jusqu'a la fin de l'entree : un `pcall` dans la
//! boucle ne la prolonge pas. La boucle des `OnUpdate` appelle chaque script par
//! `appel_budgete` (un `pcall` en C qui remet le compteur a zero avant et apres).
//!
//! Hors entree ouverte (appels directs de l'hote a `lua.load(..)`), rien n'est compte. Ce n'est
//! pas un bac a sable de securite : une fonction hote bloquante n'est pas bornee, et le comptage
//! s'arrete aux instructions de la machine virtuelle (pas a l'interieur des fonctions C).

use std::ffi::{c_int, c_void, CStr};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::Arc;

use mlua::{ffi, Lua};

/// Nombre d'instructions entre deux appels du crochet : la precision du budget, et son cout
/// (un appel du crochet par `PAS_DU_CROCHET` instructions).
pub const PAS_DU_CROCHET: u32 = 1_000;

/// Plafond memoire par defaut, en Mio (`QUEST3D_LUA_MEMOIRE_MO`, 0 : aucun).
pub const MEMOIRE_PAR_DEFAUT_MO: usize = 2_048;
/// Budget par defaut d'un script (OnUpdate, OnEvent, clic, `/run`), en millions d'instructions
/// (`QUEST3D_LUA_BUDGET_SCRIPT`, 0 : aucun).
pub const SCRIPT_PAR_DEFAUT_MI: u64 = 100;
/// Budget par defaut d'un chargement (famille FrameXML, GlueXML, addon), en millions
/// d'instructions (`QUEST3D_LUA_BUDGET_CHARGEMENT`, 0 : aucun).
pub const CHARGEMENT_PAR_DEFAUT_MI: u64 = 1_000;

const CLE_DU_REGISTRE: &CStr = c"__QUEST3D_BUDGET__";
const CLE_DE_L_APPEL: &str = "__QUEST3D_APPEL_BUDGETE__";

/// Genre d'un point d'entree, qui fixe son budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenreEntree {
    /// `OnUpdate`, `OnEvent`, scripts de clic et de touche, `/run`, `execute`/`eval` de l'hote.
    Script = 0,
    /// Famille FrameXML, GlueXML, addon (fichiers puis `ADDON_LOADED`).
    Chargement = 1,
}

impl GenreEntree {
    fn nom(self) -> &'static str {
        match self {
            GenreEntree::Script => "script",
            GenreEntree::Chargement => "chargement",
        }
    }
}

/// Reglages des budgets. `u64::MAX` : compter sans jamais interrompre (mesure).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReglagesBudget {
    /// Plafond memoire en octets (0 : aucun).
    pub memoire_octets: usize,
    /// Instructions par entree `Script` (0 : pas de budget).
    pub instructions_script: u64,
    /// Instructions par entree `Chargement` (0 : pas de budget).
    pub instructions_chargement: u64,
    /// Plafond strict (allocateur de mlua) plutot que verifie par le crochet.
    pub memoire_stricte: bool,
}

impl Default for ReglagesBudget {
    fn default() -> Self {
        Self {
            memoire_octets: MEMOIRE_PAR_DEFAUT_MO * 1024 * 1024,
            instructions_script: SCRIPT_PAR_DEFAUT_MI * 1_000_000,
            instructions_chargement: CHARGEMENT_PAR_DEFAUT_MI * 1_000_000,
            memoire_stricte: false,
        }
    }
}

impl ReglagesBudget {
    /// Aucun plafond, aucun crochet.
    pub fn aucun() -> Self {
        Self { memoire_octets: 0, instructions_script: 0, instructions_chargement: 0, memoire_stricte: false }
    }

    /// Les valeurs par defaut, remplacees par `QUEST3D_LUA_MEMOIRE_MO`,
    /// `QUEST3D_LUA_BUDGET_SCRIPT` et `QUEST3D_LUA_BUDGET_CHARGEMENT` (millions d'instructions),
    /// `QUEST3D_LUA_MEMOIRE_STRICTE=1`.
    pub fn depuis_l_environnement() -> Self {
        let lire = |nom: &str| -> Option<u64> {
            let v = quest3d_plateforme::env::var(nom).ok()?;
            match v.trim().parse::<u64>() {
                Ok(n) => Some(n),
                Err(_) => {
                    log::warn!("[lua] {nom}={v} illisible : valeur par defaut");
                    None
                }
            }
        };
        let mut r = Self::default();
        if let Some(mo) = lire("QUEST3D_LUA_MEMOIRE_MO") {
            r.memoire_octets = (mo as usize).saturating_mul(1024 * 1024);
        }
        if let Some(mi) = lire("QUEST3D_LUA_BUDGET_SCRIPT") {
            r.instructions_script = mi.saturating_mul(1_000_000);
        }
        if let Some(mi) = lire("QUEST3D_LUA_BUDGET_CHARGEMENT") {
            r.instructions_chargement = mi.saturating_mul(1_000_000);
        }
        r.memoire_stricte = quest3d_plateforme::env::var("QUEST3D_LUA_MEMOIRE_STRICTE").is_ok_and(|v| v.trim() == "1");
        r
    }
}

/// Etat partage entre l'hote et le crochet. Une machine Lua ne s'execute que sur un fil a la
/// fois : les atomiques (relachees) ne servent qu'a rendre la structure `Send + Sync`.
#[derive(Debug, Default)]
pub struct Budget {
    /// Instructions comptees dans l'entree en cours (par pas de `PAS_DU_CROCHET`).
    consommees: AtomicU64,
    /// Budget de l'entree en cours ; 0 : aucune entree armee, rien n'est compte.
    limite: AtomicU64,
    profondeur: AtomicU32,
    genre: AtomicU8,
    instructions_script: AtomicU64,
    instructions_chargement: AtomicU64,
    /// Plafond memoire en octets (0 : aucun).
    memoire: AtomicU64,
    /// Plafond verifie par le crochet (0 : aucun ; le plafond strict n'en a pas besoin).
    memoire_souple: AtomicU64,
    /// Nombre d'interruptions (premier depassement d'un budget par un fil Lua).
    interruptions: AtomicU64,
    /// Plus grand compte observe a la fin d'une entree, par genre (mesure des marges).
    pics: [AtomicU64; 2],
}

impl Budget {
    fn budget_de(&self, genre: GenreEntree) -> u64 {
        match genre {
            GenreEntree::Script => self.instructions_script.load(Relaxed),
            GenreEntree::Chargement => self.instructions_chargement.load(Relaxed),
        }
    }

    /// Plus grand nombre d'instructions observe pour une entree de ce genre (a `PAS_DU_CROCHET` pres).
    pub fn pic(&self, genre: GenreEntree) -> u64 {
        self.pics[genre as usize].load(Relaxed)
    }

    /// Remet les pics a zero (mesures par phase).
    pub fn remettre_les_pics_a_zero(&self) {
        for p in &self.pics {
            p.store(0, Relaxed);
        }
    }

    /// Nombre d'interruptions (premier depassement d'un budget par un fil Lua) depuis la creation.
    pub fn interruptions(&self) -> u64 {
        self.interruptions.load(Relaxed)
    }
}

/// Crochet de comptage : appele par la machine virtuelle toutes les `PAS_DU_CROCHET` instructions,
/// sur le fil principal et sur les coroutines (qui heritent du crochet a leur creation).
unsafe extern "C-unwind" fn crochet(l: *mut ffi::lua_State, _ar: *mut ffi::lua_Debug) {
    ffi::lua_getfield(l, ffi::LUA_REGISTRYINDEX, CLE_DU_REGISTRE.as_ptr());
    let p = ffi::lua_touserdata(l, -1) as *const Budget;
    ffi::lua_pop(l, 1);
    if p.is_null() {
        return;
    }
    let b = &*p;
    let souple = b.memoire_souple.load(Relaxed);
    if souple != 0 && memoire_du_fil(l) > souple {
        // Les dechets d'abord ; l'erreur seulement si la memoire vive depasse encore.
        ffi::lua_gc(l, ffi::LUA_GCCOLLECT, 0);
        let vive = memoire_du_fil(l);
        if vive > souple {
            b.interruptions.fetch_add(1, Relaxed);
            ffi::luaL_where(l, 0);
            {
                let message = format!(
                    "script interrompu : memoire Lua epuisee ({} Mio pour un plafond de {} Mio, TSK-1419)",
                    vive >> 20,
                    souple >> 20
                );
                ffi::lua_pushlstring(l, message.as_ptr() as *const _, message.len());
            }
            ffi::lua_concat(l, 2);
            ffi::lua_error(l);
        }
    }
    let limite = b.limite.load(Relaxed);
    let compte = if limite == 0 { 0 } else { b.consommees.fetch_add(PAS_DU_CROCHET as u64, Relaxed) + PAS_DU_CROCHET as u64 };
    if compte <= limite {
        // Pas accelere par une interruption precedente : retour au pas normal.
        if ffi::lua_gethookcount(l) != PAS_DU_CROCHET as c_int {
            ffi::lua_sethook(l, Some(crochet), ffi::LUA_MASKCOUNT, PAS_DU_CROCHET as c_int);
        }
        return;
    }
    // Budget epuise : le crochet passe a chaque instruction, pour que l'erreur atteigne aussi le
    // code qui a rattrape la precedente par `pcall` (sinon l'erreur tombe presque toujours dans
    // la fonction protegee, et `while true do pcall(f) end` ne s'arrete jamais).
    if ffi::lua_gethookcount(l) != 1 {
        b.interruptions.fetch_add(1, Relaxed);
        ffi::lua_sethook(l, Some(crochet), ffi::LUA_MASKCOUNT, 1);
    }
    let genre = if b.genre.load(Relaxed) == GenreEntree::Chargement as u8 { GenreEntree::Chargement } else { GenreEntree::Script };
    // Position du script en cours (« fichier:ligne: »), puis le message ; la chaine Rust est
    // liberee avant `lua_error`, qui ne rend pas la main.
    ffi::luaL_where(l, 0);
    {
        let message = format!(
            "script interrompu : plus de {limite} instructions sans rendre la main (budget d'un {}, TSK-1419)",
            genre.nom()
        );
        ffi::lua_pushlstring(l, message.as_ptr() as *const _, message.len());
    }
    ffi::lua_concat(l, 2);
    ffi::lua_error(l);
}

/// Memoire de la machine (tous fils), en octets.
unsafe fn memoire_du_fil(l: *mut ffi::lua_State) -> u64 {
    (ffi::lua_gc(l, ffi::LUA_GCCOUNT, 0) as u64) * 1024 + ffi::lua_gc(l, ffi::LUA_GCCOUNTB, 0) as u64
}

/// `appel_budgete(f, ...)` : comme `pcall(f, ...)`, avec un budget neuf pour `f` (un `OnUpdate`
/// par cadre dans la boucle de `LuaEngine::update`). Le compteur est remis a zero avant et apres
/// l'appel, sans instruction Lua entre les deux : la boucle appelante ne subit pas l'epuisement
/// du budget de `f`. Fonction C, sans passage par mlua.
unsafe extern "C-unwind" fn appel_budgete(l: *mut ffi::lua_State) -> c_int {
    let p = ffi::lua_touserdata(l, ffi::lua_upvalueindex(1)) as *const Budget;
    let remettre = || {
        if !p.is_null() {
            (*p).consommees.store(0, Relaxed);
        }
    };
    let n = ffi::lua_gettop(l);
    if n == 0 {
        ffi::lua_pushnil(l);
    }
    remettre();
    let statut = ffi::lua_pcall(l, (n - 1).max(0), ffi::LUA_MULTRET, 0);
    if !p.is_null() {
        (*p).pics[GenreEntree::Script as usize].fetch_max((*p).consommees.load(Relaxed), Relaxed);
    }
    remettre();
    ffi::lua_pushboolean(l, (statut == 0) as c_int);
    ffi::lua_insert(l, 1);
    ffi::lua_gettop(l)
}

/// Le budget de cette machine Lua, s'il est installe.
pub fn budget(lua: &Lua) -> Option<Arc<Budget>> {
    lua.app_data_ref::<Arc<Budget>>().map(|b| Arc::clone(&b))
}

/// Installe (ou regle a nouveau) le plafond memoire et le crochet d'instructions. Le crochet
/// n'est pose que si un budget (instructions ou memoire souple) est non nul.
pub fn installer(lua: &Lua, reglages: &ReglagesBudget) -> mlua::Result<()> {
    let b = match budget(lua) {
        Some(b) => b,
        None => {
            // `app_data` vit jusqu'apres `lua_close` : le pointeur du registre reste valide tant
            // que la machine peut executer du code.
            let b = Arc::new(Budget::default());
            lua.set_app_data(Arc::clone(&b));
            let ptr = Arc::as_ptr(&b) as *mut c_void;
            let f: mlua::Function = unsafe {
                lua.exec_raw((), |l| {
                    ffi::lua_pushlightuserdata(l, ptr);
                    ffi::lua_setfield(l, ffi::LUA_REGISTRYINDEX, CLE_DU_REGISTRE.as_ptr());
                    ffi::lua_pushlightuserdata(l, ptr);
                    ffi::lua_pushcclosure(l, appel_budgete, 1);
                })?
            };
            lua.set_named_registry_value(CLE_DE_L_APPEL, f)?;
            b
        }
    };
    b.instructions_script.store(reglages.instructions_script, Relaxed);
    b.instructions_chargement.store(reglages.instructions_chargement, Relaxed);
    let strict = reglages.memoire_stricte && reglages.memoire_octets != 0;
    b.memoire.store(if strict { reglages.memoire_octets as u64 } else { 0 }, Relaxed);
    b.memoire_souple.store(if strict { 0 } else { reglages.memoire_octets as u64 }, Relaxed);
    let crochet_utile = reglages.instructions_script != 0 || reglages.instructions_chargement != 0 || reglages.memoire_octets != 0;
    unsafe {
        lua.exec_raw::<()>((), |l| {
            if crochet_utile {
                ffi::lua_sethook(l, Some(crochet), ffi::LUA_MASKCOUNT, PAS_DU_CROCHET as c_int);
            } else {
                ffi::lua_sethook(l, None, 0, 0);
            }
        })?;
    }
    match lua.set_memory_limit(if strict { reglages.memoire_octets } else { 0 }) {
        Ok(_) => {}
        // Machine geree hors de mlua (mode module) : pas de plafond possible, le reste tient.
        Err(mlua::Error::MemoryControlNotAvailable) => log::warn!("[lua] plafond memoire indisponible"),
        Err(e) => return Err(e),
    }
    Ok(())
}

/// La fonction `appel_budgete` (`pcall` avec un budget neuf), si le budget est installe.
pub fn fonction_d_appel_budgete(lua: &Lua) -> Option<mlua::Function> {
    lua.named_registry_value::<Option<mlua::Function>>(CLE_DE_L_APPEL).ok().flatten()
}

/// Ramassage complet, plafond leve le temps du ramassage : en Lua 5.1, le ramassage lui-meme
/// alloue (table des chaines retaillee) et echouerait au plafond.
pub fn ramasser_au_dela_du_plafond(lua: &Lua, plafond: usize) {
    let _ = lua.set_memory_limit(0);
    let _ = lua.gc_collect();
    let _ = lua.set_memory_limit(plafond);
}

/// Point d'entree ouvert : le budget court tant que la valeur vit.
#[must_use = "le budget se referme quand l'entree est liberee"]
pub struct Entree {
    budget: Option<Arc<Budget>>,
    lua: Option<Lua>,
    limite_precedente: u64,
    /// Compte de l'entree exterieure, mis de cote quand celle-ci compte a part.
    compte_exterieur: Option<u64>,
    genre_precedent: u8,
}

impl Entree {
    /// Ouvre une entree de ce genre (sans effet si le budget n'est pas installe).
    pub fn ouvrir(lua: &Lua, genre: GenreEntree) -> Self {
        let Some(b) = budget(lua) else {
            return Self { budget: None, lua: None, limite_precedente: 0, compte_exterieur: None, genre_precedent: 0 };
        };
        let propre = b.budget_de(genre);
        let profondeur = b.profondeur.fetch_add(1, Relaxed);
        let limite_precedente = b.limite.load(Relaxed);
        let genre_precedent = b.genre.load(Relaxed);
        let mut compte_exterieur = None;
        if profondeur == 0 {
            b.consommees.store(0, Relaxed);
            b.limite.store(propre, Relaxed);
            b.genre.store(genre as u8, Relaxed);
        } else if propre > limite_precedente {
            // Budget plus grand (chargement d'addon depuis un script) : compte a part.
            compte_exterieur = Some(b.consommees.swap(0, Relaxed));
            b.limite.store(propre, Relaxed);
            b.genre.store(genre as u8, Relaxed);
        }
        let lua = (profondeur == 0 && b.memoire.load(Relaxed) != 0).then(|| lua.clone());
        Self { budget: Some(b), lua, limite_precedente, compte_exterieur, genre_precedent }
    }
}

impl Drop for Entree {
    fn drop(&mut self) {
        let Some(b) = self.budget.take() else { return };
        let profondeur = b.profondeur.fetch_sub(1, Relaxed);
        let a_part = profondeur == 1 || self.compte_exterieur.is_some();
        if a_part {
            let genre = b.genre.load(Relaxed) as usize;
            b.pics[genre.min(1)].fetch_max(b.consommees.load(Relaxed), Relaxed);
        }
        if let Some(c) = self.compte_exterieur {
            b.consommees.store(c, Relaxed);
        }
        b.limite.store(if profondeur == 1 { 0 } else { self.limite_precedente }, Relaxed);
        b.genre.store(self.genre_precedent, Relaxed);
        // Lua 5.1 n'a pas de ramassage d'urgence : apres un refus d'allocation, les dechets du
        // script interrompu restent comptes et les scripts suivants echoueraient a leur tour.
        // En sortie d'entree, au-dela des trois quarts du plafond strict, un ramassage complet.
        if let Some(lua) = self.lua.take() {
            let plafond = b.memoire.load(Relaxed);
            if plafond != 0 && lua.used_memory() as u64 > plafond / 4 * 3 {
                ramasser_au_dela_du_plafond(&lua, plafond as usize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LuaEngine;

    fn moteur(script: u64, chargement: u64, memoire: usize) -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        installer(&engine.lua, &ReglagesBudget { memoire_octets: memoire, instructions_script: script, instructions_chargement: chargement, memoire_stricte: false }).unwrap();
        engine
    }

    fn texte(e: &mlua::Error) -> String {
        crate::engine::texte_d_erreur(e)
    }

    /// Execute `n` iterations (2 instructions chacune) dans l'entree ouverte.
    fn tourner(engine: &LuaEngine, n: u64) -> mlua::Result<()> {
        engine.lua.load(format!("local x = 0 for i = 1, {n} do x = x + i end")).exec()
    }

    /// C01 : une boucle sans fin est interrompue par une erreur Lua ordinaire ; C02 : la machine
    /// reste utilisable.
    #[test]
    fn une_boucle_sans_fin_est_interrompue_et_la_machine_reste_utilisable() {
        let engine = moteur(1_000_000, 10_000_000, 0);
        let e = engine.execute("local x = 0 while true do x = x + 1 end").unwrap_err();
        let t = texte(&e);
        assert!(t.contains("script interrompu") && t.contains("1000000 instructions") && t.contains("budget d'un script"), "{t}");
        assert_eq!(engine.eval::<i64>("local s = 0 for i = 1, 1000 do s = s + i end return s").unwrap(), 500_500);
        assert!(budget(&engine.lua).unwrap().interruptions() >= 1);
    }

    /// Un `pcall` dans la boucle ne prolonge pas le budget : l'erreur revient a chaque pas.
    #[test]
    fn un_pcall_ne_contourne_pas_le_budget() {
        let engine = moteur(1_000_000, 10_000_000, 0);
        let e = engine.execute("while true do pcall(function() while true do end end) end").unwrap_err();
        assert!(texte(&e).contains("script interrompu"), "{}", texte(&e));
        engine.execute("OK = 1").unwrap();
    }

    /// Une coroutine herite du crochet.
    #[test]
    fn une_boucle_dans_une_coroutine_est_interrompue() {
        let engine = moteur(1_000_000, 10_000_000, 0);
        let (ok, m): (bool, String) = engine
            .eval("local co = coroutine.create(function() while true do end end) local ok, m = coroutine.resume(co) return ok, tostring(m)")
            .unwrap();
        assert!(!ok && m.contains("script interrompu"), "{m}");
    }

    /// Un `OnUpdate` sans fin est interrompu, les autres cadres tournent, le jeu continue.
    #[test]
    fn un_onupdate_sans_fin_ne_bloque_ni_le_jeu_ni_les_autres() {
        let mut engine = moteur(1_000_000, 10_000_000, 0);
        engine
            .execute(
                r#"
                TOURS = 0
                for i = 1, 3 do
                    CreateFrame("Frame", "Boucle" .. i):SetScript("OnUpdate", function() while true do end end)
                end
                CreateFrame("Frame", "Temoin"):SetScript("OnUpdate", function() local s = 0 for i = 1, 10000 do s = s + i end TOURS = TOURS + 1 end)
            "#,
            )
            .unwrap();
        crate::releve::commencer();
        for _ in 0..3 {
            engine.update(0.016).unwrap();
        }
        let releve = crate::releve::terminer();
        assert_eq!(engine.eval::<i64>("return TOURS").unwrap(), 3);
        assert_eq!(releve.iter().filter(|l| l.contains("Boucle") && l.contains("script interrompu")).count(), 3, "{releve:?}");
    }

    /// Un `OnEvent` sans fin : l'erreur va au gestionnaire (`seterrorhandler`) sous forme de
    /// chaine, les autres abonnes recoivent l'evenement.
    #[test]
    fn un_onevent_sans_fin_va_au_gestionnaire_d_erreur() {
        let engine = moteur(1_000_000, 10_000_000, 0);
        engine
            .execute(
                r#"
                ERREURS, RECUS = {}, 0
                seterrorhandler(function(m) ERREURS[#ERREURS + 1] = type(m) .. " " .. m end)
                local a = CreateFrame("Frame", "BoucleEv") a:RegisterEvent("PLAYER_LOGIN")
                a:SetScript("OnEvent", function() while true do end end)
                local b = CreateFrame("Frame", "TemoinEv") b:RegisterEvent("PLAYER_LOGIN")
                b:SetScript("OnEvent", function() RECUS = RECUS + 1 end)
            "#,
            )
            .unwrap();
        engine.fire_event("PLAYER_LOGIN", &[]).unwrap();
        let (recus, erreur): (i64, String) = engine.eval("return RECUS, ERREURS[1] or ''").unwrap();
        assert_eq!(recus, 1);
        assert!(erreur.starts_with("string ") && erreur.contains("script interrompu"), "{erreur}");
    }

    /// Clic : `fire_frame_script` rend l'erreur ; le clic suivant marche.
    #[test]
    fn un_clic_sans_fin_est_interrompu() {
        let engine = moteur(1_000_000, 10_000_000, 0);
        engine
            .execute(r#"N = 0 local b = CreateFrame("Button", "BoutonBoucle") b:SetScript("OnClick", function() N = N + 1 if N == 1 then while true do end end end)"#)
            .unwrap();
        let e = engine.fire_frame_script("BoutonBoucle", "OnClick", None).unwrap_err();
        assert!(texte(&e).contains("script interrompu"));
        assert!(engine.fire_frame_script("BoutonBoucle", "OnClick", None).unwrap());
        assert_eq!(engine.eval::<i64>("return N").unwrap(), 2);
    }

    /// Script normal non affecte : le budget est par entree, pas cumule d'une entree a l'autre.
    #[test]
    fn le_budget_se_reinitialise_a_chaque_entree() {
        let engine = moteur(1_000_000, 10_000_000, 0);
        for _ in 0..20 {
            // 800 000 instructions par entree, 16 millions au total.
            engine.execute("local x = 0 for i = 1, 400000 do x = x + i end").unwrap();
        }
    }

    /// Politique d'imbrication : une entree de meme genre partage le compte ; un chargement
    /// ouvert dans un script compte a part et le script reprend son compte ensuite.
    #[test]
    fn les_entrees_imbriquees_suivent_la_politique() {
        let engine = moteur(1_000_000, 50_000_000, 0);
        {
            let _script = Entree::ouvrir(&engine.lua, GenreEntree::Script);
            tourner(&engine, 300_000).unwrap(); // ~600 000
            {
                let _chargement = Entree::ouvrir(&engine.lua, GenreEntree::Chargement);
                tourner(&engine, 2_000_000).unwrap(); // ~4 000 000 : au-dela du budget d'un script
            }
            tourner(&engine, 100_000).unwrap(); // ~800 000 : le script a garde son compte
            let e = {
                let _imbrique = Entree::ouvrir(&engine.lua, GenreEntree::Script);
                tourner(&engine, 200_000).unwrap_err() // ~1 200 000 : partage, depasse
            };
            assert!(texte(&e).contains("budget d'un script"), "{}", texte(&e));
        }
        let b = budget(&engine.lua).unwrap();
        assert!(b.pic(GenreEntree::Chargement) >= 3_900_000, "{}", b.pic(GenreEntree::Chargement));
        // Hors entree, rien n'est compte.
        tourner(&engine, 2_000_000).unwrap();
    }

    /// C01/C02 (plafond souple, par defaut) : un script qui accumule au-dela du plafond est
    /// interrompu par une erreur Lua ; des dechets au-dela du plafond sont ramasses sans erreur ;
    /// la machine traite ensuite un script sain.
    #[test]
    fn le_plafond_souple_interrompt_l_accumulation() {
        let engine = LuaEngine::new().unwrap();
        let base = engine.lua.used_memory();
        let plafond = base + 16 * 1024 * 1024;
        installer(&engine.lua, &ReglagesBudget { memoire_octets: plafond, instructions_script: 0, instructions_chargement: 0, memoire_stricte: false }).unwrap();
        // Des dechets (chaines jetees) : 64 Mio alloues au total, jamais plus de quelques Kio vivants.
        engine.execute("for i = 1, 1000000 do local s = string.rep('x', 64) .. i end").unwrap();
        let e = engine.execute("T = {} for i = 1, 1e8 do T[i] = string.rep('x', 64) .. i end").unwrap_err();
        assert!(texte(&e).contains("memoire Lua epuisee"), "{}", texte(&e));
        engine.execute("T = nil").unwrap();
        engine.lua.gc_collect().unwrap();
        assert_eq!(engine.eval::<i64>("local t = {} for i = 1, 1000 do t[i] = i end return #t").unwrap(), 1000);
        assert!(engine.lua.used_memory() < plafond);
    }

    /// C01/C02 (plafond strict) : une allocation au-dela du plafond est refusee par une erreur Lua ;
    /// la machine traite ensuite un script sain (ramassage en sortie d'entree).
    #[test]
    fn le_depassement_memoire_est_refuse_proprement() {
        let engine = LuaEngine::new().unwrap();
        let base = engine.lua.used_memory();
        installer(&engine.lua, &ReglagesBudget { memoire_octets: base + 16 * 1024 * 1024, instructions_script: 0, instructions_chargement: 0, memoire_stricte: true }).unwrap();
        let e = engine.execute("local t = {} for i = 1, 1e8 do t[i] = string.rep('x', 64) .. i end").unwrap_err();
        assert!(matches!(e, mlua::Error::MemoryError(_)) || texte(&e).contains("memory"), "{e:?}");
        // Dans un `pcall` : le script voit l'echec et continue.
        let (ok, m): (bool, String) = engine
            .eval("local ok, m = pcall(function() local t = {} for i = 1, 1e8 do t[i] = i end end) return ok, tostring(m)")
            .unwrap();
        assert!(!ok && m.contains("memory"), "{m}");
        assert_eq!(engine.eval::<i64>("local t = {} for i = 1, 1000 do t[i] = i end return #t").unwrap(), 1000);
        assert!(engine.lua.used_memory() < base + 16 * 1024 * 1024);
    }

    /// Les reglages par defaut sont poses par `LuaEngine::new`.
    #[test]
    fn le_moteur_pose_les_budgets_par_defaut() {
        let engine = LuaEngine::new().unwrap();
        let b = budget(&engine.lua).unwrap();
        if quest3d_plateforme::env::var("QUEST3D_LUA_BUDGET_SCRIPT").is_err() {
            assert_eq!(b.budget_de(GenreEntree::Script), SCRIPT_PAR_DEFAUT_MI * 1_000_000);
        }
        if quest3d_plateforme::env::var("QUEST3D_LUA_MEMOIRE_MO").is_err() && quest3d_plateforme::env::var("QUEST3D_LUA_MEMOIRE_STRICTE").is_err() {
            assert_eq!(b.memoire_souple.load(Relaxed), (MEMOIRE_PAR_DEFAUT_MO * 1024 * 1024) as u64);
            // Pas de plafond strict par defaut (cout des appels proteges de mlua).
            assert_eq!(engine.lua.set_memory_limit(0).unwrap(), 0);
        }
    }

    /// Surcout du crochet sur des `OnUpdate` typiques (40 cadres, ~200 instructions chacun) :
    /// imprime les temps avec et sans budget.
    #[test]
    fn surcout_du_crochet_sur_onupdate() {
        let preparer = |reglages: &ReglagesBudget| {
            let engine = LuaEngine::new().unwrap();
            installer(&engine.lua, reglages).unwrap();
            engine
                .execute(
                    r#"
                    for i = 1, 40 do
                        local f = CreateFrame("Frame", "Mesure" .. i)
                        f.t = 0
                        f:SetScript("OnUpdate", function(self, dt)
                            self.t = self.t + dt
                            local s = 0
                            for k = 1, 60 do s = s + k * dt end
                            if self.t > 1 then self.t = 0 end
                        end)
                    end
                "#,
                )
                .unwrap();
            engine
        };
        let mesurer = |engine: &mut LuaEngine| {
            for _ in 0..50 {
                engine.update(0.016).unwrap();
            }
            let debut = std::time::Instant::now();
            for _ in 0..2000 {
                engine.update(0.016).unwrap();
            }
            debut.elapsed().as_secs_f64() * 1e6 / 2000.0
        };
        let mut sans = preparer(&ReglagesBudget::aucun());
        let mut avec = preparer(&ReglagesBudget::default());
        let mut strict = preparer(&ReglagesBudget { memoire_stricte: true, ..ReglagesBudget::default() });
        let (mut t_sans, mut t_avec, mut t_strict) = (f64::MAX, f64::MAX, f64::MAX);
        for _ in 0..3 {
            t_sans = t_sans.min(mesurer(&mut sans));
            t_avec = t_avec.min(mesurer(&mut avec));
            t_strict = t_strict.min(mesurer(&mut strict));
        }
        println!(
            "TSK-1419 surcout : update() 40 OnUpdate : sans budget {t_sans:.1} us, par defaut {t_avec:.1} us ({:+.1} %), plafond strict {t_strict:.1} us ({:+.1} %)",
            (t_avec / t_sans - 1.0) * 100.0,
            (t_strict / t_sans - 1.0) * 100.0
        );
        // Garde large (machines de CI chargees) : la mesure fine est dans le ticket.
        assert!(t_avec < t_sans * 1.5 + 50.0);
    }
}
