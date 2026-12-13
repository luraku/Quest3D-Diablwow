//! Chargeur d'AddOns WoW (Parser de fichiers .TOC et exécution séquentielle Lua)

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use mlua::prelude::*;

/// Métadonnées d'un AddOn issues de son fichier .toc
#[derive(Debug, Clone, Default)]
pub struct AddonInfo {
    pub name: String,
    pub title: String,
    pub notes: String,
    pub version: String,
    pub author: String,
    pub saved_variables: Vec<String>,
    pub dependencies: Vec<String>,
    pub files: Vec<String>,
    pub directory: PathBuf,
    pub is_loaded: bool,
    pub is_enabled: bool,
    /// TSK-930 : `## LoadOnDemand: 1` -- pas charge au demarrage, seulement par `LoadAddOn`.
    pub load_on_demand: bool,
    /// TSK-930 : `## OptionalDeps` -- chargees avant si presentes, sans echec sinon.
    pub optional_deps: Vec<String>,
    /// TSK-930 : toutes les cles `## Cle: valeur` en minuscules (dont `x-...`), pour `GetAddOnMetadata`.
    pub metadata: HashMap<String, String>,
}

/// Gestionnaire de découverte et de chargement d'AddOns
#[derive(Debug, Default)]
pub struct AddonLoader {
    pub addons: HashMap<String, AddonInfo>,
    pub load_order: Vec<String>,
    /// TSK-936 : avertissements du dernier chargement (fichier absent, include introuvable),
    /// `"<addon> : <message>"`, pour que l'hote ou un test les montre.
    pub avertissements: Vec<String>,
}

impl AddonLoader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Analyse le contenu textuel d'un fichier .TOC et extrait les métadonnées et fichiers à charger
    pub fn parse_toc(name: &str, dir: PathBuf, toc_content: &str) -> AddonInfo {
        let mut info = AddonInfo {
            name: name.to_string(),
            title: name.to_string(),
            directory: dir,
            is_enabled: true,
            ..Default::default()
        };

        for line in toc_content.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }

            if let Some(meta) = line.strip_prefix("##") {
                let meta = meta.trim();
                if let Some((key, val)) = meta.split_once(':') {
                    let key = key.trim().to_lowercase();
                    let val = val.trim().to_string();
                    info.metadata.insert(key.clone(), val.clone());
                    match key.as_str() {
                        "loadondemand" => info.load_on_demand = val == "1",
                        "defaultstate" => info.is_enabled = !val.eq_ignore_ascii_case("disabled"),
                        "optionaldeps" | "optionaldependencies" => {
                            for dep in val.split(',') {
                                let d = dep.trim();
                                if !d.is_empty() {
                                    info.optional_deps.push(d.to_string());
                                }
                            }
                        }
                        "title" => info.title = val,
                        "notes" => info.notes = val,
                        "version" => info.version = val,
                        "author" => info.author = val,
                        "savedvariables" | "savedvariablespercharacter" => {
                            for var in val.split(',') {
                                let v = var.trim();
                                if !v.is_empty() {
                                    info.saved_variables.push(v.to_string());
                                }
                            }
                        }
                        "dependencies" | "requiredep" | "requireddeps" | "requireddependencies" | "dependency" => {
                            for dep in val.split(',') {
                                let d = dep.trim();
                                if !d.is_empty() {
                                    info.dependencies.push(d.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            } else if !line.starts_with('#') {
                // Fichier de code (.lua ou .xml)
                let clean_path = line.replace('\\', "/");
                info.files.push(clean_path);
            }
        }

        info
    }

    /// Découvre les AddOns dans un dossier racine (ex: "Interface/AddOns")
    pub fn discover_addons(&mut self, addons_dir: &Path) -> Result<usize, std::io::Error> {
        if !addons_dir.existe() || !addons_dir.est_dossier() {
            return Ok(0);
        }

        let mut count = 0;
        for entry in quest3d_plateforme::fs::read_dir(addons_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.est_dossier() {
                let addon_name = match path.file_name().and_then(|n| n.to_str()) {
                    Some(n) => n.to_string(),
                    None => continue,
                };

                // Cherche le fichier {addon_name}.toc (TSK-930 : casse indifferente, comme le client)
                let mut toc_path = path.join(format!("{}.toc", addon_name));
                if !toc_path.existe() {
                    if let Ok(entrees) = quest3d_plateforme::fs::read_dir(&path) {
                        let attendu = format!("{}.toc", addon_name).to_lowercase();
                        if let Some(e) = entrees.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == attendu) {
                            toc_path = e.path();
                        }
                    }
                }
                if toc_path.existe() {
                    if let Ok(toc_content) = quest3d_plateforme::fs::read_to_string(&toc_path) {
                        let info = Self::parse_toc(&addon_name, path.clone(), &toc_content);
                        self.addons.insert(addon_name.clone(), info);
                        self.load_order.push(addon_name);
                        count += 1;
                    }
                }
            }
        }

        Ok(count)
    }

    /// Charge un AddOn en exécutant séquentiellement ses fichiers Lua dans la VM
    pub fn load_addon(&mut self, lua: &Lua, addon_name: &str) -> LuaResult<bool> {
        let (_files, deps, dir, is_enabled, is_loaded) = match self.addons.get(addon_name) {
            Some(i) => (
                i.files.clone(),
                i.dependencies.clone(),
                i.directory.clone(),
                i.is_enabled,
                i.is_loaded,
            ),
            None => {
                return Err(LuaError::RuntimeError(format!(
                    "AddOn '{}' introuvable dans le catalogue",
                    addon_name
                )))
            }
        };

        if is_loaded || !is_enabled {
            return Ok(is_loaded);
        }

        // Vérification et chargement ordonné des dépendances (ordre topologique)
        for dep in &deps {
            if !self.addons.contains_key(dep) {
                return Err(LuaError::RuntimeError(format!(
                    "AddOn '{}' requiert la dépendance manquante '{}'",
                    addon_name, dep
                )));
            }
            self.load_addon(lua, dep)?;
        }

        let _ = dir;
        let info = self.addons.get(addon_name).cloned().expect("addon present");
        for avertissement in executer_les_fichiers(lua, &info)? {
            log::warn!("[addons] {addon_name} : {avertissement}");
        }

        if let Some(info) = self.addons.get_mut(addon_name) {
            info.is_loaded = true;
        }
        Ok(true)
    }

    /// TSK-930 : decouvre les addons tiers d'un dossier `Interface/AddOns` en ignorant les
    /// `Blizzard_*` (ceux-la viennent precompiles avec le FrameXML et sont montes par l'hote).
    pub fn decouvrir_les_addons_tiers(&mut self, addons_dir: &Path) -> Result<usize, std::io::Error> {
        let avant = self.load_order.len();
        let mut tous = AddonLoader::new();
        tous.discover_addons(addons_dir)?;
        let mut ordre = tous.load_order;
        // Ordre stable (alphabetique, casse ignoree) : `read_dir` n'en garantit aucun, et le client
        // charge les addons dans l'ordre de ses dossiers ; les dependances passent devant de toute
        // facon par le plan de chargement.
        ordre.sort_by_key(|n| n.to_lowercase());
        for nom in ordre {
            if nom.to_lowercase().starts_with("blizzard_") || self.addons.contains_key(&nom) {
                continue;
            }
            if let Some(info) = tous.addons.remove(&nom) {
                self.addons.insert(nom.clone(), info);
                self.load_order.push(nom);
            }
        }
        Ok(self.load_order.len() - avant)
    }

    /// TSK-930 : l'ordre de chargement de `nom` -- dependances obligatoires (manquante =
    /// `MISSING_DEPENDENCY`), dependances optionnelles presentes, puis `nom` -- sans ceux deja
    /// charges ou desactives (`DISABLED` pour `nom` lui-meme). Un cycle est une erreur.
    pub fn plan_de_chargement(&self, nom: &str) -> Result<Vec<String>, String> {
        let mut plan = Vec::new();
        let mut en_cours = Vec::new();
        self.planifier(nom, true, &mut plan, &mut en_cours)?;
        Ok(plan)
    }

    fn planifier(&self, nom: &str, obligatoire: bool, plan: &mut Vec<String>, en_cours: &mut Vec<String>) -> Result<(), String> {
        let Some(info) = self.addons.get(nom) else {
            return if obligatoire { Err("MISSING".to_string()) } else { Ok(()) };
        };
        if info.is_loaded || plan.iter().any(|p| p == nom) {
            return Ok(());
        }
        if !info.is_enabled {
            return if obligatoire { Err("DISABLED".to_string()) } else { Ok(()) };
        }
        if en_cours.iter().any(|p| p == nom) {
            return Err(format!("dependances circulaires autour de {nom}"));
        }
        en_cours.push(nom.to_string());
        for dep in &info.dependencies {
            self.planifier(dep, true, plan, en_cours).map_err(|e| if e == "MISSING" || e == "DISABLED" { "MISSING_DEPENDENCY".to_string() } else { e })?;
        }
        for dep in &info.optional_deps {
            self.planifier(dep, false, plan, en_cours)?;
        }
        en_cours.pop();
        plan.push(nom.to_string());
        Ok(())
    }

    pub fn marquer_charge(&mut self, nom: &str, charge: bool) {
        if let Some(info) = self.addons.get_mut(nom) {
            info.is_loaded = charge;
        }
    }

    /// Les addons charges, dans l'ordre du catalogue.
    pub fn addons_charges(&self) -> Vec<String> {
        self.load_order.iter().filter(|n| self.addons.get(*n).is_some_and(|a| a.is_loaded)).cloned().collect()
    }
}

/// TSK-936 suite : vrai si le `.xml.lua` voisin vient du compilateur Rust dans une version
/// anterieure (en-tete sans la version courante) : il est alors recompile.
fn compile_par_une_version_anterieure(compile: &Path) -> bool {
    let Ok(f) = quest3d_plateforme::fs::File::open(compile) else { return false };
    let mut premiere = String::new();
    let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(f), &mut premiere);
    premiere.starts_with(crate::framexml::EN_TETE_DU_COMPILATEUR)
        && !premiere.contains(&format!(", {})", crate::framexml::VERSION_DU_COMPILATEUR))
}

/// TSK-930 : le `.lua` qui tient lieu d'un `.xml` d'addon : le `X.xml.lua` voisin (compile
/// d'avance, convention du depot ; il prime, car un pack peut avoir ete retouche a la main),
/// sinon compile sur place par `framexml::compiler_le_fichier` (portage Rust), sinon par le
/// script designe par `QUEST3D_FRAMEXML_COMPILER` (`python3 -I <script> <xml> <sortie>`),
/// sinon `Err` avec la marche a suivre. `QUEST3D_FRAMEXML_RUST=0` desactive le portage Rust.
pub fn fichier_lua_pour_le_xml(xml: &Path) -> Result<PathBuf, String> {
    let compile = PathBuf::from(format!("{}.lua", xml.display()));
    if compile.existe() && !compile_par_une_version_anterieure(&compile) {
        return Ok(compile);
    }
    if quest3d_plateforme::env::var("QUEST3D_FRAMEXML_RUST").map(|v| v != "0").unwrap_or(true) {
        match crate::framexml::compiler_le_fichier(xml, None) {
            Ok(c) => return Ok(c),
            Err(e) => log::warn!("[addons] compilation Rust de {} en echec : {e}", xml.display()),
        }
    }
    if let Ok(script) = quest3d_plateforme::env::var("QUEST3D_FRAMEXML_COMPILER") {
        let script = PathBuf::from(script);
        if script.existe() {
            let sortie = std::process::Command::new("python3").arg("-I").arg(&script).arg(xml).arg(&compile).output();
            return match sortie {
                Ok(s) if s.status.success() && compile.existe() => Ok(compile),
                Ok(s) => Err(format!("{} : le compilateur FrameXML a echoue : {}", xml.display(), String::from_utf8_lossy(&s.stderr).trim())),
                Err(e) => Err(format!("{} : impossible de lancer le compilateur FrameXML : {e}", xml.display())),
            };
        }
    }
    Err(format!(
        "{} : aucun `{}` precompile ; definir QUEST3D_FRAMEXML_COMPILER (script wow_framexml_compiler.py) ou compiler le XML d'avance",
        xml.display(),
        compile.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
    ))
}

/// TSK-930 : execute les fichiers d'un addon dans l'ordre du TOC. Un `.lua` absent ou en
/// erreur arrete le chargement (`Err`) ; un `.xml` sans compilation possible est saute et
/// rapporte dans les avertissements rendus.
pub fn executer_les_fichiers(lua: &Lua, info: &AddonInfo) -> LuaResult<Vec<String>> {
    let mut avertissements = Vec::new();
    // TSK-934 : comme le client, chaque fichier recoit `(nomDeLAddon, tablePrivee)` en arguments
    // (`local ADDON, ns = ...`), la table etant la meme pour tous les fichiers de l'addon.
    let table_privee = lua.create_table()?;
    // TSK-935 : pendant le chargement, `__WOW_LOAD_FILE__` (ce qu'emettent `<Script file>` et
    // `<Include file>` compiles) resout d'abord dans le dossier du fichier en cours ; le chargeur
    // precedent (celui du pack FrameXML, pose par l'hote) reprend ensuite.
    let precedent: LuaValue = lua.globals().get("__WOW_LOAD_FILE__")?;
    // TSK-936 : comme le client, l'erreur d'un fichier va au gestionnaire d'erreur et le
    // fichier suivant s'execute ; `LoadAddOn` rend `true` (l'addon est charge, avec ses erreurs).
    for file_rel in &info.files {
        let chemin = resoudre_sans_casse(&info.directory, &file_rel.replace('\\', "/"));
        if let Err(e) = executer_un_fichier_d_addon(lua, info, &chemin, &table_privee, precedent.clone(), &mut avertissements) {
            log::error!("[addons] {e}");
            crate::api::system::remettre_au_gestionnaire_d_erreur(lua, &e.to_string());
        }
    }
    lua.globals().set("__WOW_LOAD_FILE__", precedent)?;
    Ok(avertissements)
}

/// TSK-936 : `base/relatif` tel quel, sinon le meme chemin a la casse pres, composant par
/// composant (le client tourne sur un systeme de fichiers insensible a la casse : ElvUI ecrit
/// `sharedmedia.lua` pour `SharedMedia.lua`).
pub fn resoudre_sans_casse(base: &Path, relatif: &str) -> PathBuf {
    let direct = base.join(relatif);
    if direct.existe() {
        return direct;
    }
    let mut courant = base.to_path_buf();
    for composant in relatif.split('/').filter(|c| !c.is_empty()) {
        let exact = courant.join(composant);
        if exact.existe() {
            courant = exact;
            continue;
        }
        let Ok(entrees) = quest3d_plateforme::fs::read_dir(&courant) else { return direct };
        match entrees.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(composant)) {
            Some(e) => courant = e.path(),
            None => return direct,
        }
    }
    courant
}

/// TSK-935 : execute un fichier d'addon (`.lua` directement, `.xml` compile) en installant un
/// `__WOW_LOAD_FILE__` relatif a son dossier pour les fichiers qu'il inclut.
fn executer_un_fichier_d_addon(
    lua: &Lua,
    info: &AddonInfo,
    chemin: &Path,
    table_privee: &LuaTable,
    precedent: LuaValue,
    avertissements: &mut Vec<String>,
) -> LuaResult<()> {
    let minuscule = chemin.to_string_lossy().to_lowercase();
    let a_charger = if minuscule.ends_with(".lua") {
        if !chemin.existe() {
            // Le client saute en silence un fichier du TOC absent du dossier (DBM 4.40 liste des
            // localisations qu'il ne livre pas) : avertissement, pas d'echec.
            avertissements.push(format!("fichier du TOC absent, ignore : {}", chemin.display()));
            return Ok(());
        }
        chemin.to_path_buf()
    } else if minuscule.ends_with(".xml") {
        match fichier_lua_pour_le_xml(chemin) {
            Ok(c) => c,
            Err(raison) => {
                avertissements.push(raison);
                return Ok(());
            }
        }
    } else {
        return Ok(());
    };
    let dossier = chemin.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| info.directory.clone());
    let nom_addon = info.name.clone();
    let table = table_privee.clone();
    let chargeur = {
        let info = info.clone();
        let precedent = precedent.clone();
        lua.create_function(move |lua, fichier: String| {
            let relatif = fichier.replace('\\', "/");
            // Chemin relatif au fichier englobant, ou chemin absolu du client
            // (`Interface/AddOns/<addon>/...`, Questie) ramene au dossier des addons.
            let mut cible = resoudre_sans_casse(&dossier, &relatif);
            if !cible.existe() {
                let minuscule = relatif.to_lowercase();
                if let Some(reste) = minuscule.strip_prefix("interface/") {
                    // Dossier `Interface` : l'ancetre de l'addon qui porte ce nom, sinon le
                    // parent du dossier des addons (`Interface/AddOns/<addon>`).
                    let interface = info
                        .directory
                        .ancestors()
                        .find(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Interface")))
                        .map(|a| a.to_path_buf())
                        .or_else(|| info.directory.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf()));
                    if let Some(interface) = interface {
                        cible = resoudre_sans_casse(&interface, &relatif[relatif.len() - reste.len()..]);
                    }
                }
            }
            if cible.existe() {
                let mut avert = Vec::new();
                // L'erreur d'un fichier inclus est rapportee, le fichier englobant continue.
                if let Err(e) = executer_un_fichier_d_addon(lua, &info, &cible, &table, precedent.clone(), &mut avert) {
                    log::error!("[addons] {e}");
                    crate::api::system::remettre_au_gestionnaire_d_erreur(lua, &e.to_string());
                }
                for a in avert {
                    log::warn!("[addons] {} : {a}", info.name);
                }
                return Ok(true);
            }
            match &precedent {
                LuaValue::Function(f) => f.call::<bool>(fichier),
                // Le client journalise un fichier inclus absent et continue (Questie 2.0.8
                // reference un `Database/hash.lua` qu'il ne livre pas).
                _ => {
                    log::warn!("[addons] {nom_addon} : fichier inclus introuvable, ignore : {relatif}");
                    Ok(false)
                }
            }
        })?
    };
    // Le chargeur du fichier englobant est remis en place a la sortie : un fichier inclus depuis
    // un sous-dossier ne doit pas changer la base de resolution de ses freres.
    let avant: LuaValue = lua.globals().get("__WOW_LOAD_FILE__")?;
    lua.globals().set("__WOW_LOAD_FILE__", chargeur)?;
    let nom_court = chemin.strip_prefix(&info.directory).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| chemin.display().to_string());
    let resultat = (|| {
        // Octets bruts : les addons melangent UTF-8 avec ou sans BOM et Latin-1 (localisations),
        // et le client les accepte tous ; le BOM, lui, serait une erreur de syntaxe pour Lua.
        let mut source = quest3d_plateforme::fs::read(&a_charger)
            .map_err(|e| LuaError::RuntimeError(format!("Erreur lecture '{}': {}", a_charger.display(), e)))?;
        if source.starts_with(&[0xEF, 0xBB, 0xBF]) {
            source.drain(..3);
        }
        lua.load(&source[..])
            .set_name(format!("{}/{}", info.name, nom_court))
            .call::<()>((info.name.as_str(), table_privee.clone()))
    })()
    .map_err(|e| match e {
        // Une erreur Lua porte deja le nom du fichier (nom du morceau) et sa pile.
        LuaError::RuntimeError(_) | LuaError::SyntaxError { .. } => e,
        // Une erreur venue d'une fonction Rust (argument nil pour une fonction attendue...) :
        // le fichier, la cause et la pile Lua (TSK-936, `texte_d_erreur`).
        autre => LuaError::RuntimeError(format!("{}/{} : {}", info.name, nom_court, crate::engine::texte_d_erreur(&autre))),
    });
    lua.globals().set("__WOW_LOAD_FILE__", avant)?;
    resultat
}

impl AddonLoader {

    /// Charge tous les AddOns découverts dans l'ordre
    pub fn load_all_addons(&mut self, lua: &Lua) -> LuaResult<usize> {
        let mut loaded = 0;
        let names: Vec<String> = self.load_order.clone();
        for name in names {
            if self.load_addon(lua, &name)? {
                loaded += 1;
            }
        }
        Ok(loaded)
    }

    /// Restaure les SavedVariables d'un AddOn depuis un fichier JSON
    pub fn restore_saved_variables(&self, lua: &Lua, addon_name: &str, storage_dir: &Path) -> LuaResult<usize> {
        let info = match self.addons.get(addon_name) {
            Some(i) => i,
            None => return Ok(0),
        };
        let mut restored = 0;
        let sv_file = storage_dir.join(format!("{}.json", addon_name));
        if sv_file.existe() {
            let content = quest3d_plateforme::fs::read_to_string(&sv_file)
                .map_err(|e| LuaError::RuntimeError(format!("Erreur lecture SavedVariables {:?}: {}", sv_file, e)))?;
            let val: serde_json::Value = serde_json::from_str(&content)
                .map_err(|e| LuaError::RuntimeError(format!("Erreur décodage JSON SavedVariables {:?}: {}", sv_file, e)))?;
            if let Some(obj) = val.as_object() {
                for var_name in &info.saved_variables {
                    if let Some(json_val) = obj.get(var_name) {
                        let lua_val = json_value_to_lua(lua, json_val)?;
                        lua.globals().set(var_name.as_str(), lua_val)?;
                        restored += 1;
                    }
                }
            }
        }
        Ok(restored)
    }

    /// Sauvegarde les SavedVariables d'un AddOn vers le disque
    pub fn save_saved_variables(&self, lua: &Lua, addon_name: &str, storage_dir: &Path) -> LuaResult<usize> {
        let info = match self.addons.get(addon_name) {
            Some(i) => i,
            None => return Ok(0),
        };
        let mut saved = 0;
        let mut data = serde_json::Map::new();
        for var_name in &info.saved_variables {
            let val: LuaValue = lua.globals().get(var_name.as_str())?;
            if val != LuaValue::Nil {
                let json_val = lua_value_to_json(val)?;
                data.insert(var_name.clone(), json_val);
                saved += 1;
            }
        }

        if !data.is_empty() {
            quest3d_plateforme::fs::create_dir_all(storage_dir)
                .map_err(|e| LuaError::RuntimeError(format!("Erreur création dossier SavedVariables {:?}: {}", storage_dir, e)))?;
            let sv_file = storage_dir.join(format!("{}.json", addon_name));
            let json_str = serde_json::to_string_pretty(&data)
                .map_err(|e| LuaError::RuntimeError(format!("Erreur sérialisation SavedVariables: {}", e)))?;
            quest3d_plateforme::fs::write(&sv_file, json_str)
                .map_err(|e| LuaError::RuntimeError(format!("Erreur écriture SavedVariables {:?}: {}", sv_file, e)))?;
        }
        Ok(saved)
    }
}

/// Convertit récursivement une valeur Lua en valeur JSON serde
pub fn lua_value_to_json(val: LuaValue) -> LuaResult<serde_json::Value> {
    match val {
        LuaValue::Nil => Ok(serde_json::Value::Null),
        LuaValue::Boolean(b) => Ok(serde_json::Value::Bool(b)),
        LuaValue::Integer(i) => Ok(serde_json::Value::Number(i.into())),
        LuaValue::Number(n) => {
            if let Some(num) = serde_json::Number::from_f64(n) {
                Ok(serde_json::Value::Number(num))
            } else {
                Ok(serde_json::Value::Null)
            }
        }
        LuaValue::String(s) => {
            let st = s.to_str().map_err(|e| LuaError::RuntimeError(format!("Erreur encodage chaîne Lua: {}", e)))?;
            Ok(serde_json::Value::String(st.to_string()))
        }
        LuaValue::Table(tbl) => {
            let len = tbl.raw_len();
            let mut is_array = len > 0;
            if is_array {
                for (k, _) in tbl.clone().pairs::<LuaValue, LuaValue>().flatten() {
                    match k {
                        LuaValue::Integer(idx) if idx >= 1 && idx <= len as mlua::Integer => {}
                        _ => {
                            is_array = false;
                            break;
                        }
                    }
                }
            }

            if is_array {
                let mut arr = Vec::with_capacity(len);
                for i in 1..=len {
                    let elem: LuaValue = tbl.get(i)?;
                    arr.push(lua_value_to_json(elem)?);
                }
                Ok(serde_json::Value::Array(arr))
            } else {
                let mut map = serde_json::Map::new();
                for pair in tbl.pairs::<LuaValue, LuaValue>() {
                    let (k, v) = pair?;
                    let key_str = match k {
                        LuaValue::String(s) => s.to_str()?.to_string(),
                        LuaValue::Integer(i) => i.to_string(),
                        LuaValue::Number(n) => n.to_string(),
                        LuaValue::Boolean(b) => b.to_string(),
                        _ => continue,
                    };
                    map.insert(key_str, lua_value_to_json(v)?);
                }
                Ok(serde_json::Value::Object(map))
            }
        }
        _ => Ok(serde_json::Value::Null),
    }
}

/// Convertit récursivement une valeur JSON serde en valeur Lua typée
pub fn json_value_to_lua(lua: &Lua, val: &serde_json::Value) -> LuaResult<LuaValue> {
    match val {
        serde_json::Value::Null => Ok(LuaValue::Nil),
        serde_json::Value::Bool(b) => Ok(LuaValue::Boolean(*b)),
        serde_json::Value::Number(n) => {
            // TSK-1201 : l'entier Lua fait 32 bits sur wasm32 ; un entier JSON trop grand reste un nombre.
            if let Some(i) = n.as_i64().and_then(|i| mlua::Integer::try_from(i).ok()) {
                Ok(LuaValue::Integer(i))
            } else if let Some(f) = n.as_f64() {
                Ok(LuaValue::Number(f))
            } else {
                Ok(LuaValue::Nil)
            }
        }
        serde_json::Value::String(s) => Ok(LuaValue::String(lua.create_string(s)?)),
        serde_json::Value::Array(arr) => {
            let tbl = lua.create_table()?;
            for (idx, item) in arr.iter().enumerate() {
                tbl.set(idx + 1, json_value_to_lua(lua, item)?)?;
            }
            Ok(LuaValue::Table(tbl))
        }
        serde_json::Value::Object(obj) => {
            let tbl = lua.create_table()?;
            for (k, v) in obj {
                tbl.set(k.as_str(), json_value_to_lua(lua, v)?)?;
            }
            Ok(LuaValue::Table(tbl))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_toc() {
        let toc_text = r#"
## Interface: 30300
## Title: SimpleUnitFrames
## Notes: Clean unit frames for Quest3D
## Author: Antigravity
## Version: 1.0.0
## SavedVariables: SUF_DB, SUF_Settings

core.lua
config.lua
modules\player.lua
"#;
        let info = AddonLoader::parse_toc("SimpleUnitFrames", PathBuf::from("/mock/path"), toc_text);
        assert_eq!(info.name, "SimpleUnitFrames");
        assert_eq!(info.title, "SimpleUnitFrames");
        assert_eq!(info.version, "1.0.0");
        assert_eq!(info.author, "Antigravity");
        assert_eq!(info.saved_variables, vec!["SUF_DB", "SUF_Settings"]);
        assert_eq!(info.files, vec!["core.lua", "config.lua", "modules/player.lua"]);
    }

    /// TSK-930 : TOC complet (LoadOnDemand, OptionalDeps, X-...) et plan de chargement ordonne.
    #[test]
    fn le_plan_charge_les_dependances_d_abord_et_refuse_les_manquantes() {
        let mut loader = AddonLoader::new();
        let lib = AddonLoader::parse_toc("LibStub", PathBuf::from("/x"), "## Title: LibStub\nLibStub.lua");
        let ace = AddonLoader::parse_toc("Ace3", PathBuf::from("/x"), "## Dependencies: LibStub\n## LoadOnDemand: 1\nace.lua");
        let bars = AddonLoader::parse_toc("Bartender", PathBuf::from("/x"), "## Dependencies: Ace3\n## OptionalDeps: Absent, LibStub\n## X-Website: https://exemple\n## SavedVariables: BT_DB\nbars.xml\nbars.lua");
        assert!(ace.load_on_demand && !lib.load_on_demand);
        assert_eq!(bars.optional_deps, vec!["Absent", "LibStub"]);
        assert_eq!(bars.metadata.get("x-website").map(String::as_str), Some("https://exemple"));
        for a in [lib, ace, bars] {
            loader.load_order.push(a.name.clone());
            loader.addons.insert(a.name.clone(), a);
        }
        assert_eq!(loader.plan_de_chargement("Bartender").unwrap(), vec!["LibStub", "Ace3", "Bartender"]);
        loader.marquer_charge("LibStub", true);
        assert_eq!(loader.plan_de_chargement("Bartender").unwrap(), vec!["Ace3", "Bartender"]);
        let orphelin = AddonLoader::parse_toc("Orphelin", PathBuf::from("/x"), "## Dependencies: Inexistant\no.lua");
        loader.addons.insert("Orphelin".into(), orphelin);
        assert_eq!(loader.plan_de_chargement("Orphelin").unwrap_err(), "MISSING_DEPENDENCY");
        assert_eq!(loader.plan_de_chargement("Inconnu").unwrap_err(), "MISSING");
    }

    /// TSK-930 : un `.xml` sans `.xml.lua` voisin ni compilateur est saute et signale ; le `.lua`
    /// suivant est bien execute.
    #[test]
    fn un_xml_sans_compilation_est_signale_et_le_lua_s_execute() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_addon_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        quest3d_plateforme::fs::create_dir_all(dossier.join("Mini")).unwrap();
        quest3d_plateforme::fs::write(dossier.join("Mini/mini.toc"), "## Title: Mini\nMini.xml\nMini.lua\n").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Mini/Mini.xml"), "<Ui/>").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Mini/Mini.lua"), "MINI_CHARGE = 42").unwrap();
        quest3d_plateforme::env::remove_var("QUEST3D_FRAMEXML_COMPILER");
        let mut loader = AddonLoader::new();
        assert_eq!(loader.decouvrir_les_addons_tiers(&dossier).unwrap(), 1);
        let lua = Lua::new();
        let info = loader.addons["Mini"].clone();
        // Sans le portage Rust : le XML est signale et saute.
        quest3d_plateforme::env::set_var("QUEST3D_FRAMEXML_RUST", "0");
        let avertissements = executer_les_fichiers(&lua, &info).unwrap();
        quest3d_plateforme::env::remove_var("QUEST3D_FRAMEXML_RUST");
        assert_eq!(avertissements.len(), 1, "{avertissements:?}");
        assert!(avertissements[0].contains("Mini.xml.lua"));
        assert_eq!(lua.globals().get::<i64>("MINI_CHARGE").unwrap(), 42);
        // Avec : le XML est compile en `Mini.xml.lua` a cote et charge (il definit un gabarit).
        quest3d_plateforme::fs::write(dossier.join("Mini/Mini.xml"), "<Ui><Frame name=\"MiniTpl\" virtual=\"true\"/></Ui>").unwrap();
        let lua2 = crate::LuaEngine::new().unwrap();
        let avertissements = executer_les_fichiers(&lua2.lua, &info).unwrap();
        assert!(avertissements.is_empty(), "{avertissements:?}");
        assert!(dossier.join("Mini/Mini.xml.lua").existe());
        let g: bool = lua2.eval("__WOW_TEMPLATES__['MiniTpl'] ~= nil").unwrap();
        assert!(g);
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }

    #[test]
    fn test_saved_variables_roundtrip_all_types() {
        let lua = Lua::new();
        let mut loader = AddonLoader::new();
        let info = AddonInfo {
            name: "TestAddon".into(),
            saved_variables: vec![
                "AuditNumber".into(),
                "AuditString".into(),
                "AuditBool".into(),
                "AuditTable".into(),
                "AuditNullStr".into(),
            ],
            ..Default::default()
        };
        loader.addons.insert("TestAddon".into(), info);

        // Initialiser les variables dans la VM Lua
        lua.load(r#"
            AuditNumber = 42
            AuditString = "007"
            AuditBool = true
            AuditTable = {
                title = "My Playlist",
                volume = 0.85,
                tracks = { "song1.mp3", "song2.mp3" },
                config = { active = true, count = 10 }
            }
            AuditNullStr = "value containing null word and zeros"
        "#).exec().unwrap();

        let temp_dir = quest3d_plateforme::env::temp_dir().join("quest3d_test_sv");
        let _ = quest3d_plateforme::fs::remove_dir_all(&temp_dir);

        // Sauvegarder
        let saved_count = loader.save_saved_variables(&lua, "TestAddon", &temp_dir).unwrap();
        assert_eq!(saved_count, 5);

        // Réinitialiser la VM Lua
        let lua2 = Lua::new();
        let restored_count = loader.restore_saved_variables(&lua2, "TestAddon", &temp_dir).unwrap();
        assert_eq!(restored_count, 5);

        // Vérifier les types et valeurs exacts
        let num: i64 = lua2.globals().get("AuditNumber").unwrap();
        assert_eq!(num, 42);

        let s: String = lua2.globals().get("AuditString").unwrap();
        assert_eq!(s, "007");

        let b: bool = lua2.globals().get("AuditBool").unwrap();
        assert!(b);

        let null_str: String = lua2.globals().get("AuditNullStr").unwrap();
        assert_eq!(null_str, "value containing null word and zeros");

        let tbl: LuaTable = lua2.globals().get("AuditTable").unwrap();
        let title: String = tbl.get("title").unwrap();
        assert_eq!(title, "My Playlist");
        let vol: f64 = tbl.get("volume").unwrap();
        assert!((vol - 0.85).abs() < 1e-4);

        let tracks: LuaTable = tbl.get("tracks").unwrap();
        let t1: String = tracks.get(1).unwrap();
        let t2: String = tracks.get(2).unwrap();
        assert_eq!(t1, "song1.mp3");
        assert_eq!(t2, "song2.mp3");

        let cfg: LuaTable = tbl.get("config").unwrap();
        let act: bool = cfg.get("active").unwrap();
        let cnt: i64 = cfg.get("count").unwrap();
        assert!(act);
        assert_eq!(cnt, 10);

        let _ = quest3d_plateforme::fs::remove_dir_all(&temp_dir);
    }
}
