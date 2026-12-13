//! Frappe clavier appliquée à un `EditBox` du FrameXML (TSK-672).
//!
//! Le texte d'un `EditBox` venu de l'arène Lua vit sur la table Lua, pas dans
//! `WidgetNode::text` : c'est là que `ChatEdit_SendText` le relit par
//! `editBox:GetText()` (TSK-671). La mutation du texte et le tir des scripts
//! sont donc du ressort du Lua, sans rien emprunter à bevy.
//!
//! Ce module existe pour qu'il n'y ait **qu'une** implémentation : le client
//! (`clavier_lua_system`) et le harnais scripté (`gui_preview`) sont deux
//! binaires qui ne peuvent pas s'importer l'un l'autre, et chacun aurait
//! autrement reproduit la règle de son côté. Un harnais qui rejoue sa propre
//! copie de la logique ne prouve rien du code livré.

use mlua::prelude::*;

/// Une touche telle que la frappe l'apporte, déjà résolue par la disposition
/// clavier du système pour `Caractere`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Touche {
    Caractere(String),
    Espace,
    RetourArriere,
    Entree,
    Echap,
}

impl Touche {
    /// Lit un nom de touche de scénario (`"Enter"`, `"Escape"`, `"a"`...).
    ///
    /// Les noms sont ceux qu'écrit un scénario JSON, pas ceux de bevy : le
    /// harnais ne doit pas avoir à connaître `bevy::input::keyboard::Key`.
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        match nom {
            "Enter" | "Return" => Some(Touche::Entree),
            "Escape" | "Esc" => Some(Touche::Echap),
            "Backspace" => Some(Touche::RetourArriere),
            "Space" => Some(Touche::Espace),
            autre if autre.chars().count() == 1 => Some(Touche::Caractere(autre.to_string())),
            _ => None,
        }
    }
}

/// Ce qu'une touche a changé, pour que l'appelant sache s'il doit redessiner.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EffetDeLaTouche {
    pub texte_change: bool,
}

/// Applique une touche au cadre nommé et tire les scripts que le client
/// tirerait.
///
/// Rend `Err` si le cadre n'existe pas côté Lua : c'est le signe qu'on a visé
/// un `EditBox` natif, ou un nom faux.
pub fn appliquer_touche(lua: &Lua, nom: &str, touche: &Touche) -> LuaResult<EffetDeLaTouche> {
    // TSK-1419 : `OnEnterPressed` (dont `/run`), `OnChar`... : budget d'un script.
    let _entree = crate::budget::Entree::ouvrir(lua, crate::budget::GenreEntree::Script);
    let cadre: LuaTable = lua.globals().get(nom)?;
    let mut effet = EffetDeLaTouche::default();

    match touche {
        Touche::Echap => tirer(lua, nom, "OnEscapePressed", LuaMultiValue::new())?,
        Touche::Entree => tirer(lua, nom, "OnEnterPressed", LuaMultiValue::new())?,
        Touche::RetourArriere => {
            let mut texte = lire_texte(&cadre);
            texte.pop();
            cadre.set("text", texte)?;
            effet.texte_change = true;
        }
        Touche::Espace => {
            let mut texte = lire_texte(&cadre);
            texte.push(' ');
            cadre.set("text", texte)?;
            effet.texte_change = true;
        }
        Touche::Caractere(saisi) => {
            let mut texte = lire_texte(&cadre);
            texte.push_str(saisi);
            cadre.set("text", texte)?;
            effet.texte_change = true;
            // Dans le client, `OnChar` part après l'insertion du caractère.
            let arg = LuaValue::String(lua.create_string(saisi)?);
            tirer(lua, nom, "OnChar", LuaMultiValue::from_vec(vec![arg]))?;
        }
    }

    if effet.texte_change {
        // `isUserInput` : la frappe vient du joueur.
        tirer(lua, nom, "OnTextChanged", LuaMultiValue::from_vec(vec![LuaValue::Boolean(true)]))?;
    }
    Ok(effet)
}

/// Le texte courant du cadre, tel que `GetText` le rendrait.
pub fn lire_texte(cadre: &LuaTable) -> String {
    cadre.get::<Option<String>>("text").ok().flatten().unwrap_or_default()
}

/// Le focus clavier passe d'un champ a un autre : comme le client, l'ancien recoit
/// `OnEditFocusLost`, le nouveau `OnEditFocusGained` (le champ de recherche des metiers y
/// efface son « Search » et selectionne son texte). Un nom absent des globales est ignore.
pub fn changement_de_focus(lua: &Lua, ancien: Option<&str>, nouveau: Option<&str>) -> LuaResult<()> {
    if ancien == nouveau {
        return Ok(());
    }
    if let Some(nom) = ancien {
        if let Ok(cadre) = lua.globals().get::<LuaTable>(nom) {
            cadre.set("__focus", false)?;
            tirer(lua, nom, "OnEditFocusLost", LuaMultiValue::new())?;
        }
    }
    if let Some(nom) = nouveau {
        if let Ok(cadre) = lua.globals().get::<LuaTable>(nom) {
            cadre.set("__focus", true)?;
            tirer(lua, nom, "OnEditFocusGained", LuaMultiValue::new())?;
        }
    }
    Ok(())
}

/// Tire un script s'il existe. Un cadre sans le script visé n'est pas une
/// erreur : la plupart des `EditBox` n'ont pas d'`OnChar`.
fn tirer(lua: &Lua, nom: &str, script: &str, args: LuaMultiValue) -> LuaResult<()> {
    let cadre: LuaTable = lua.globals().get(nom)?;
    let Ok(get_script) = cadre.get::<LuaFunction>("GetScript") else {
        return Ok(());
    };
    let handler: Option<LuaFunction> = get_script.call((cadre.clone(), script))?;
    let Some(handler) = handler else { return Ok(()) };

    let mut tous = vec![LuaValue::Table(cadre)];
    tous.extend(args);
    handler.call::<()>(LuaMultiValue::from_vec(tous))?;
    let _ = lua;
    Ok(())
}

#[cfg(test)]
mod tests_focus {
    use super::*;

    /// Le gestionnaire du champ de recherche des metiers (`Blizzard_TradeSkillUI.xml`) :
    /// prendre le focus efface « Search », le perdre a vide le remet.
    #[test]
    fn prendre_le_focus_tire_on_edit_focus_gained() {
        let e = crate::LuaEngine::new().unwrap();
        e.lua
            .load(r#"
                SEARCH = "Search"
                local b = CreateFrame("EditBox", "Recherche", UIParent)
                b:SetScript("OnEditFocusGained", function(self) if self:GetText() == SEARCH then self:SetText("") end end)
                b:SetScript("OnEditFocusLost", function(self) if self:GetText() == "" then self:SetText(SEARCH) end end)
                b:SetText(SEARCH)
            "#)
            .exec()
            .unwrap();
        let texte = || e.lua.load("return Recherche:GetText(), Recherche:HasFocus()").eval::<(String, bool)>().unwrap();
        changement_de_focus(&e.lua, None, Some("Recherche")).unwrap();
        assert_eq!(texte(), (String::new(), true));
        changement_de_focus(&e.lua, Some("Recherche"), None).unwrap();
        assert_eq!(texte(), ("Search".to_string(), false));
        changement_de_focus(&e.lua, Some("Absent"), Some("Absent2")).unwrap();
    }
}
