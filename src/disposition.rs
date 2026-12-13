//! Position des cadres deplaces par le joueur (TSK-573).
//!
//! Le deplacement a la souris (`quest3d_gui`, cadres `movable`) ne touche que
//! l'arene : le prochain export depuis le Lua remettait le cadre a sa place.
//! A la fin du deplacement, la position est donc ecrite dans le cadre Lua
//! (`ClearAllPoints`, `SetPoint`, `SetUserPlaced(true)`), comme `StopMovingOrSizing`
//! dans le client -- `UIParent_ManageFramePositions` laisse alors en paix un
//! cadre place par le joueur (`WatchFrame:IsUserPlaced()`). Elle est gardee par
//! personnage, comme le `layout-cache.txt` du client, et reposee au chargement.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use bevy::prelude::*;
use quest3d_gui::{GuiInputEvent, GuiState, SCRIPT_CADRE_DEPLACE};
use quest3d_lua::mlua::prelude::*;

/// Coin haut-gauche du cadre, en unites d'interface, depuis le coin bas-gauche
/// de l'ecran.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Position {
    pub x: f32,
    pub y: f32,
}

fn chemin(perso: &str) -> Option<PathBuf> {
    let nom: String = perso.chars().filter(|c| c.is_alphanumeric()).collect();
    (!nom.is_empty()).then(|| dirs::config_dir().map(|d| d.join("quest3d").join("personnages").join(nom).join("disposition.json")))?
}

fn charger(perso: &str) -> BTreeMap<String, Position> {
    chemin(perso)
        .and_then(|p| quest3d_plateforme::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn sauver(perso: &str, positions: &BTreeMap<String, Position>) {
    let Some(p) = chemin(perso) else { return };
    if let Some(dossier) = p.parent() {
        let _ = quest3d_plateforme::fs::create_dir_all(dossier);
    }
    match serde_json::to_string_pretty(positions) {
        Ok(t) => {
            if let Err(e) = quest3d_plateforme::fs::write(&p, t) {
                warn!("[disposition] ecriture de {} en echec : {e}", p.display());
            }
        }
        Err(e) => warn!("[disposition] serialisation en echec : {e}"),
    }
}

/// Pose la position dans le cadre Lua. Rend faux si le cadre n'existe pas.
pub fn poser(lua: &Lua, nom: &str, pos: Position) -> bool {
    let Ok(cadre) = lua.globals().get::<LuaTable>(nom) else { return false };
    let script = lua.load(
        r#"
        local f, x, y = ...
        f:ClearAllPoints()
        f:SetPoint("TOPLEFT", UIParent, "BOTTOMLEFT", x, y)
        f:SetUserPlaced(true)
        __generation_affichage = (__generation_affichage or 0) + 1
    "#,
    );
    match script.call::<()>((cadre, pos.x, pos.y)) {
        Ok(()) => true,
        Err(e) => {
            warn!("[disposition] {nom} : {e}");
            false
        }
    }
}

#[derive(Default)]
pub struct EtatDisposition {
    perso: String,
    positions: BTreeMap<String, Position>,
    reposes: HashSet<String>,
}

pub fn disposition_system(
    mut evenements: MessageReader<GuiInputEvent>,
    gui_state: Res<GuiState>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    apparence: Res<crate::net_movement::LocalPlayerAppearance>,
    mut etat: Local<EtatDisposition>,
) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    if apparence.name.is_empty() {
        return;
    }
    if etat.perso != apparence.name {
        etat.perso = apparence.name.clone();
        etat.positions = charger(&etat.perso);
        etat.reposes.clear();
    }
    // Repose au chargement : des que le cadre existe cote Lua.
    let a_reposer: Vec<(String, Position)> = etat
        .positions
        .iter()
        .filter(|(nom, _)| !etat.reposes.contains(*nom))
        .map(|(n, p)| (n.clone(), *p))
        .collect();
    for (nom, pos) in a_reposer {
        if poser(&engine.lua, &nom, pos) {
            info!("[disposition] {nom} repose en ({:.0}, {:.0})", pos.x, pos.y);
            etat.reposes.insert(nom);
        }
    }

    for ev in evenements.read() {
        if ev.script != SCRIPT_CADRE_DEPLACE {
            continue;
        }
        let Some(r) = gui_state.rects.get(&ev.widget).copied() else { continue };
        let pos = Position { x: r.x, y: r.y + r.h };
        if poser(&engine.lua, &ev.widget_name, pos) {
            info!("[disposition] {} deplace en ({:.0}, {:.0})", ev.widget_name, pos.x, pos.y);
            etat.positions.insert(ev.widget_name.clone(), pos);
            etat.reposes.insert(ev.widget_name.clone());
            let perso = etat.perso.clone();
            sauver(&perso, &etat.positions);
        }
    }
}

/// TSK-706 (D) : le cadre tenu par `StartSizing` suit le curseur tant que le
/// bouton gauche est tenu. Le relachement passe d'ordinaire par l'`OnMouseUp`
/// du coin (`StopMovingOrSizing` puis `FCF_SavePositionAndDimensions`) ; si
/// l'appui se perd ailleurs, le cadre est relache ici.
pub fn redimension_souris_system(
    windows: Query<&Window>,
    boutons: Res<ButtonInput<MouseButton>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    entree: Option<Res<quest3d_gui::GuiInputState>>,
    mut dernier: Local<Option<Vec2>>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let tenu = engine.lua.globals().get::<Option<LuaTable>>("__redimension").ok().flatten().is_some();
    if !tenu {
        *dernier = None;
        return;
    }
    if !boutons.pressed(MouseButton::Left) {
        let _ = engine.lua.globals().set("__redimension", LuaValue::Nil);
        *dernier = None;
        return;
    }
    let Ok(fenetre) = windows.single() else { return };
    // TSK-991 : en ecran partage, rapporte a la moitie du joueur 1 (rien depuis la moitie droite).
    let Some(pos) = crate::souris_du_joueur_1::point_d_interface(fenetre, &moitie) else { return };
    // Premier pas : depuis l'appui, pas depuis ici. `StartSizing` part du
    // script d'`OnMouseDown`, une image apres l'appui ; le curseur a pu
    // bouger entre-temps, et ce deplacement serait perdu.
    let depart = dernier.or_else(|| entree.as_ref().and_then(|e| e.press_pos));
    if let Some(avant) = depart {
        let d = pos - avant;
        if d != Vec2::ZERO {
            let appel = engine
                .lua
                .globals()
                .get::<LuaFunction>("__quest3d_redimensionner")
                .and_then(|f| f.call::<bool>((d.x, d.y)));
            if let Err(e) = appel {
                warn!("[disposition] redimensionnement en echec : {e}");
            }
        }
    }
    *dernier = Some(pos);
}

/// TSK-706 (D) : dimensions et positions des fenetres de discussion, par
/// personnage (`personnages/<nom>/discussion.json`), comme le
/// `chat-cache.txt` du client. Chargees une fois le personnage connu et
/// reposees par `FCF_RestorePositionAndDimensions` ; sauvees a chaque
/// changement de `__fenetres_de_discussion_version`.
/// Ce que `SetChatWindowSaved*` retient pour une fenetre.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FenetreSauvee {
    // f64 comme les nombres Lua : la position est une fraction d'ecran, qu'un
    // f32 arrondirait a chaque aller-retour.
    pub l: Option<f64>,
    pub h: Option<f64>,
    pub point: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

fn lire_fenetres(lua: &Lua) -> BTreeMap<u32, FenetreSauvee> {
    let mut sortie = BTreeMap::new();
    let Ok(table) = lua.globals().get::<LuaTable>("__fenetres_de_discussion") else { return sortie };
    for (i, e) in table.pairs::<u32, LuaTable>().flatten() {
        sortie.insert(i, FenetreSauvee {
            l: e.get("l").ok().flatten(),
            h: e.get("h").ok().flatten(),
            point: e.get("point").ok().flatten(),
            x: e.get("x").ok().flatten(),
            y: e.get("y").ok().flatten(),
        });
    }
    sortie
}

fn ecrire_fenetres(lua: &Lua, fenetres: &BTreeMap<u32, FenetreSauvee>) -> LuaResult<()> {
    let table: LuaTable = lua.globals().get("__fenetres_de_discussion")?;
    for (i, f) in fenetres {
        let e = lua.create_table()?;
        e.set("l", f.l)?;
        e.set("h", f.h)?;
        e.set("point", f.point.clone())?;
        e.set("x", f.x)?;
        e.set("y", f.y)?;
        table.set(*i, e)?;
    }
    Ok(())
}

#[derive(Default)]
pub struct EtatDiscussion {
    perso: String,
    version: i64,
}

fn chemin_discussion(perso: &str) -> Option<PathBuf> {
    chemin(perso).map(|p| p.with_file_name("discussion.json"))
}

pub fn fenetres_de_discussion_system(
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    apparence: Res<crate::net_movement::LocalPlayerAppearance>,
    mut etat: Local<EtatDiscussion>,
) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    if apparence.name.is_empty() {
        return;
    }
    let lua = &engine.lua;
    if etat.perso != apparence.name {
        etat.perso = apparence.name.clone();
        let texte = chemin_discussion(&etat.perso).and_then(|p| quest3d_plateforme::fs::read_to_string(p).ok());
        let fenetres: Option<BTreeMap<u32, FenetreSauvee>> = texte.and_then(|t| serde_json::from_str(&t).ok());
        if let Some(fenetres) = fenetres {
            let reposer = || -> LuaResult<()> {
                ecrire_fenetres(lua, &fenetres)?;
                lua.load(
                    r#"
                    for i in pairs(__fenetres_de_discussion) do
                        local f = _G["ChatFrame" .. i]
                        if f and FCF_RestorePositionAndDimensions then
                            FCF_RestorePositionAndDimensions(f)
                        end
                    end
                    __generation_affichage = (__generation_affichage or 0) + 1
                "#,
                )
                .exec()
            };
            match reposer() {
                Ok(()) => info!("[disposition] fenetres de discussion reposees pour {}", etat.perso),
                Err(e) => warn!("[disposition] fenetres de discussion : {e}"),
            }
        }
        etat.version = lua.globals().get::<Option<i64>>("__fenetres_de_discussion_version").ok().flatten().unwrap_or(0);
        return;
    }
    let version = lua.globals().get::<Option<i64>>("__fenetres_de_discussion_version").ok().flatten().unwrap_or(0);
    if version == etat.version {
        return;
    }
    etat.version = version;
    let Some(p) = chemin_discussion(&etat.perso) else { return };
    let donnees = lire_fenetres(lua);
    if let Some(dossier) = p.parent() {
        let _ = quest3d_plateforme::fs::create_dir_all(dossier);
    }
    match serde_json::to_string_pretty(&donnees) {
        Ok(t) => {
            if let Err(e) = quest3d_plateforme::fs::write(&p, t) {
                warn!("[disposition] ecriture de {} en echec : {e}", p.display());
            }
        }
        Err(e) => warn!("[disposition] serialisation en echec : {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-706 (D) : ce que le FrameXML sauve se relit a l'identique apres un
    /// aller-retour JSON, et `GetChatWindowSaved*` le rend.
    #[test]
    fn les_fenetres_de_discussion_font_l_aller_retour() {
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        engine.lua.load(r#"SetChatWindowSavedDimensions(1, 500, 180) SetChatWindowSavedPosition(1, "BOTTOMLEFT", 0.03, 0.12)"#).exec().unwrap();
        let lu = lire_fenetres(&engine.lua);
        let json = serde_json::to_string(&lu).unwrap();
        let autre = quest3d_lua::LuaEngine::new().unwrap();
        ecrire_fenetres(&autre.lua, &serde_json::from_str(&json).unwrap()).unwrap();
        let r: String = autre.lua.load(r#"
            local l, h = GetChatWindowSavedDimensions(1)
            local p, x, y = GetChatWindowSavedPosition(1)
            return l .. "x" .. h .. " " .. p .. " " .. x .. " " .. y"#).eval().unwrap();
        assert_eq!(r, "500x180 BOTTOMLEFT 0.03 0.12");
    }

    /// Le cadre deplace garde sa position a l'export suivant : elle est dans
    /// ses ancres Lua, et il est marque place par le joueur.
    #[test]
    fn la_position_est_ecrite_dans_le_cadre_lua() {
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        engine.lua.load(r#"CreateFrame("Frame", "CadreSuivi", UIParent):SetPoint("TOPRIGHT", UIParent, "TOPRIGHT", -10, -10)"#).exec().unwrap();
        assert!(poser(&engine.lua, "CadreSuivi", Position { x: 120.0, y: 400.0 }));
        let (n, point, rel, x, y, place): (i32, String, String, f32, f32, bool) = engine
            .lua
            .load(r#"
                local f = CadreSuivi
                local p, r, rp, x, y = f:GetPoint(1)
                return f:GetNumPoints(), p, rp, x, y, f:IsUserPlaced()
            "#)
            .eval()
            .unwrap();
        assert_eq!((n, point.as_str(), rel.as_str(), x, y, place), (1, "TOPLEFT", "BOTTOMLEFT", 120.0, 400.0, true));
        assert!(!poser(&engine.lua, "CadreAbsent", Position { x: 0.0, y: 0.0 }));
    }
}
