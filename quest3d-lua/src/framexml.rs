//! TSK-930 -- compilateur FrameXML -> Lua, portage Rust de `wow_framexml_compiler.py`.
//!
//! Le Lua produit n'emploie que l'API publique du moteur (`CreateFrame`, `CreateTexture`,
//! `CreateFontString`, `CreateFont`, `SetPoint`, `SetScript`...) et les conventions que le
//! moteur et le pack compile partagent deja :
//! - `__WOW_TEMPLATES__[nom] = function(frame, parentName, frameName) ... end` pour chaque
//!   element `virtual="true"` (cadres, textures, chaines de police) ; `CreateFrame` applique
//!   lui-meme les gabarits d'un cadre, le code produit applique ceux des regions ;
//! - `__WOW_LOAD_FILE__("chemin")` pour `<Include file>` et `<Script file>` ;
//! - `CreateFrame(type, nom, parent, gabarits, true)` : le cinquieme argument differe l'`OnLoad`,
//!   que le code produit appelle lui-meme une fois le cadre entierement construit (regions,
//!   enfants, scripts), comme le client ; aucun `OnShow` au chargement (TSK-1122) ;
//! - les noms et cibles d'ancre gardent `$parent` : le moteur le resout a l'execution.
//!
//! Les methodes que le moteur n'a pas encore passent par `__wow_m(objet, "Methode", ...)`,
//! qui ne fait rien si la methode manque, pour qu'un fichier se charge en entier.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::fmt::Write as _;

use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

/// Un element XML lu tel quel.
#[derive(Debug, Clone, Default)]
pub struct Element {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    pub fn attr(&self, nom: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(nom)).map(|(_, v)| v.as_str())
    }
    fn attr_f32(&self, nom: &str) -> Option<f32> {
        self.attr(nom).and_then(|v| v.trim().parse().ok())
    }
    fn attr_bool(&self, nom: &str) -> Option<bool> {
        self.attr(nom).map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1"))
    }
    pub fn enfant(&self, tag: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.tag.eq_ignore_ascii_case(tag))
    }
    fn enfants<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.tag.eq_ignore_ascii_case(tag))
    }
}

/// Lit un document XML en arbre d'`Element` (le texte des `<Script>` et des gestionnaires est
/// conserve brut, CDATA compris).
pub fn lire_xml(xml: &str) -> Result<Element, String> {
    lire_le_document(xml)?
        .children
        .into_iter()
        .find(|c| c.tag.eq_ignore_ascii_case("Ui"))
        .ok_or_else(|| "aucun element <Ui>".to_string())
}

/// Lit un document XML quelconque : la racine synthetique `#racine` dont les enfants sont les
/// elements de premier niveau (`<Ui>`, `<Bindings>`...).
pub fn lire_le_document(xml: &str) -> Result<Element, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut pile: Vec<Element> = vec![Element { tag: "#racine".into(), ..Default::default() }];
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => pile.push(element_depuis(&e)),
            Ok(Event::Empty(e)) => {
                let el = element_depuis(&e);
                pile.last_mut().unwrap().children.push(el);
            }
            Ok(Event::End(_)) => {
                let el = pile.pop().unwrap();
                pile.last_mut().unwrap().children.push(el);
            }
            Ok(Event::Text(t)) => {
                let texte = t.unescape().map(|c| c.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(&t).into_owned());
                pile.last_mut().unwrap().text.push_str(&texte);
            }
            Ok(Event::CData(c)) => {
                pile.last_mut().unwrap().text.push_str(&String::from_utf8_lossy(&c));
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("XML illisible a la position {} : {e}", reader.buffer_position())),
        }
        buf.clear();
    }
    let mut racine = pile.pop().ok_or("document vide")?;
    while pile.len() > 1 {
        let el = pile.pop().unwrap();
        pile.last_mut().unwrap().children.push(el);
    }
    if pile.len() == 1 {
        let mut r = pile.pop().unwrap();
        r.children.push(racine);
        racine = r;
    }
    Ok(racine)
}

fn element_depuis(e: &BytesStart) -> Element {
    let tag = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
    let attrs = e
        .attributes()
        .flatten()
        .map(|a| {
            let k = String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned();
            let v = a.unescape_value().map(|c| c.into_owned()).unwrap_or_default();
            (k, v)
        })
        .collect();
    Element { tag, attrs, ..Default::default() }
}

/// Types d'elements qui deviennent un `CreateFrame`.
const TYPES_DE_CADRE: &[&str] = &[
    "Frame", "Button", "CheckButton", "EditBox", "ScrollFrame", "Slider", "StatusBar", "Model", "PlayerModel",
    "DressUpModel", "TabardModel", "Cooldown", "ColorSelect", "MessageFrame", "ScrollingMessageFrame",
    "GameTooltip", "Minimap", "MovieFrame", "SimpleHTML", "TaxiRouteFrame", "WorldFrame", "ModelFFX", "Browser",
    // TSK-1122 : `WorldMapBlobFrame` (carte du monde) ; absent, VARIABLES_LOADED echouait sur lui.
    "QuestPOIFrame",
];

/// Methodes dont le moteur dispose : appelees directement. Les autres passent par `__wow_m`.
const METHODES_CONNUES: &[&str] = &[
    "SetSize", "SetWidth", "SetHeight", "SetPoint", "SetAllPoints", "ClearAllPoints", "SetFrameStrata",
    "SetFrameLevel", "SetToplevel", "SetMovable", "SetResizable", "EnableMouse", "EnableKeyboard",
    "EnableMouseWheel", "SetID", "Hide", "Show", "SetAlpha", "SetScale", "SetHitRectInsets", "SetAttribute",
    "SetBackdrop", "SetBackdropColor", "SetBackdropBorderColor", "SetScript", "GetScript", "HookScript",
    "CreateTexture", "CreateFontString", "SetTexture", "SetTexCoord", "SetVertexColor", "SetBlendMode",
    "SetDesaturated", "SetText", "SetFont", "SetFontObject", "SetTextColor", "SetJustifyH", "SetJustifyV",
    "SetShadowColor", "SetShadowOffset", "SetFontString", "SetNormalTexture", "SetPushedTexture",
    "SetHighlightTexture", "SetDisabledTexture", "SetCheckedTexture", "SetDisabledCheckedTexture",
    "SetScrollChild", "SetThumbTexture", "SetStatusBarTexture", "SetStatusBarColor", "SetMinMaxValues",
    "SetValue", "SetValueStep", "SetMaxLetters", "SetMaxBytes", "SetAutoFocus", "SetTextInsets",
    "SetHistoryLines", "RegisterForClicks", "RegisterForDrag", "SetMinResize", "SetMaxResize", "SetModel",
    "SetModelScale", "SetDrawLayer", "IsShown", "SetParent", "SetUserPlaced",
];

/// TSK-1009 : un `<Script file>` / `<Include file>` relatif d'un fichier de l'interface du client
/// (`Interface\FrameXML`, `Interface\GlueXML`, `Interface\AddOns\Blizzard_*`) devient le chemin
/// complet `Interface/<dossier du XML>/<fichier>`, comme le faisait le compilateur Python : le
/// chargeur du client (`__WOW_LOAD_FILE__`) ne cherche un nom nu que dans `FrameXML` et `GlueXML`,
/// et `Blizzard_Calendar.lua` restait introuvable. Les autres chemins (addons tiers) sont rendus
/// tels quels, leur chargeur les resout depuis le dossier de l'addon.
pub fn chemin_dans_l_interface(source: &str, fichier: &str) -> String {
    let source = source.replace('\\', "/");
    let bas = source.to_ascii_lowercase();
    let fichier_net = fichier.replace('\\', "/");
    if fichier_net.to_ascii_lowercase().starts_with("interface/") {
        return fichier_net;
    }
    // Le dernier composant `Interface/` du chemin source (chemin d'archive ou de disque).
    let Some(i) = bas.rfind("interface/").filter(|&i| i == 0 || bas.as_bytes()[i - 1] == b'/') else { return fichier.to_string() };
    let interne = &source[i..];
    let interne_bas = &bas[i..];
    let blizzard = interne_bas.starts_with("interface/framexml/") || interne_bas.starts_with("interface/gluexml/") || interne_bas.starts_with("interface/addons/blizzard_");
    if !blizzard {
        return fichier.to_string();
    }
    let dossier = interne.rsplit_once('/').map_or(interne, |(d, _)| d);
    format!("{dossier}/{fichier_net}")
}

pub fn chaine_lua(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn nombre(v: f32) -> String {
    if v.fract() == 0.0 && v.abs() < 1.0e9 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Arguments des gestionnaires de script de 3.3.5a (`self` compris).
fn parametres_du_script(nom: &str) -> &'static str {
    match nom {
        "OnEvent" => "self, event, ...",
        "OnClick" | "OnDoubleClick" | "OnMouseDown" | "OnMouseUp" | "OnDragStart" => "self, button, down",
        "OnUpdate" => "self, elapsed",
        "OnEnter" | "OnLeave" => "self, motion",
        "OnValueChanged" => "self, value",
        "OnChar" => "self, text",
        "OnKeyDown" | "OnKeyUp" => "self, key",
        "OnMouseWheel" => "self, delta",
        "OnTextChanged" => "self, userInput",
        "OnHyperlinkClick" | "OnHyperlinkEnter" | "OnHyperlinkLeave" => "self, link, text, button",
        "OnSizeChanged" => "self, width, height",
        "OnScrollRangeChanged" | "OnVerticalScroll" | "OnHorizontalScroll" => "self, offset",
        "OnColorSelect" => "self, r, g, b",
        "OnTooltipSetItem" | "OnTooltipSetUnit" | "OnTooltipSetSpell" | "OnTooltipAddMoney" | "OnTooltipCleared" => "self, ...",
        "OnAttributeChanged" => "self, name, value",
        "OnMovieFinished" | "OnMovieShowSubtitle" | "OnMovieHideSubtitle" => "self, ...",
        _ => "self, ...",
    }
}

/// Le compilateur d'un fichier : accumule le Lua, numerote les variables locales.
pub struct Compilateur {
    sortie: String,
    chemin: String,
    compteur: usize,
    /// Les gabarits declares dans ce fichier (pour `inherits` des regions : on sait qu'ils
    /// existent, mais le code teste quand meme a l'execution).
    pub gabarits: Vec<String>,
    /// TSK-1281 : interface d'un client moderne (4.4) : `mixin`, `parentArray`, `intrinsic`, `atlas`, nouveaux
    /// types. Faux pour le FrameXML 3.3.5, dont la sortie reste identique.
    moderne: bool,
    /// TSK-1281 : on compile le corps d'un intrinseque (ses scripts propres sont des scripts d'intrinseque).
    intrinseque: bool,
}

/// TSK-1281 : types de cadre du client moderne, rattaches a un type de l'hote (repli si le XML ne les declare pas
/// `intrinsic`).
const TYPES_MODERNES: &[(&str, &str)] = &[("EventFrame", "Frame"), ("EventButton", "Button"), ("DropdownButton", "Button"), ("ModelScene", "Frame"), ("EventEditBox", "EditBox")];

/// TSK-936 suite : version du compilateur, ecrite en tete des `.xml.lua` produits ; un fichier
/// voisin produit par une version anterieure est recompile (un fichier retouche a la main ou
/// produit autrement n'a pas cet en-tete et reste tel quel).
pub const VERSION_DU_COMPILATEUR: &str = "v10";
pub const EN_TETE_DU_COMPILATEUR: &str = "-- Compile par quest3d-lua (framexml.rs, TSK-930";

impl Compilateur {
    /// Compile un document FrameXML/GlueXML ; `chemin` ne sert qu'aux commentaires.
    pub fn compiler(xml: &str, chemin: &str) -> Result<String, String> {
        Self::compiler_avec(xml, chemin, false)
    }

    /// TSK-1281 : compile un document de l'interface d'un client moderne (Cata 4.4).
    pub fn compiler_moderne(xml: &str, chemin: &str) -> Result<String, String> {
        Self::compiler_avec(xml, chemin, true)
    }

    fn compiler_avec(xml: &str, chemin: &str, moderne: bool) -> Result<String, String> {
        let ui = lire_xml(xml)?;
        let mut c = Compilateur { sortie: String::new(), chemin: chemin.to_string(), compteur: 0, gabarits: Vec::new(), moderne, intrinseque: false };
        c.prelude();
        for el in &ui.children {
            c.element_racine(el);
        }
        if moderne {
            // Fin de fichier : toujours au niveau le plus externe (une erreur dans un gabarit ne fausse pas la suite).
            c.sortie.push_str("_G.__WOW_PROFONDEUR__ = 0\n__wow_resoudre_ancres()\n");
        }
        Ok(c.sortie)
    }

    fn prelude(&mut self) {
        let _ = writeln!(self.sortie, "{EN_TETE_DU_COMPILATEUR}, {VERSION_DU_COMPILATEUR}) depuis {}", self.chemin);
        self.sortie.push_str(
            r#"_G.__WOW_TEMPLATES__ = _G.__WOW_TEMPLATES__ or {}
local __wow_t = _G.__WOW_TEMPLATES__
local function __wow_m(o, nom, ...) local f = o[nom]; if type(f) == "function" then return f(o, ...) end end
local function __wow_texte(t) local g = _G[t]; if type(g) == "string" then return g end; return t end
local function __wow_gabarits(o, liste, parentName, frameName)
    if not liste then return end
    for nom in string.gmatch(liste, "[^,%s]+") do
        local g = __wow_t[nom]
        if g then g(o, parentName, frameName) end
    end
end
local function __wow_police_depuis(o, nom)
    local p = _G[nom]
    if type(p) ~= "table" then return end
    if p.GetFont and o.SetFont then local f, h, d = p:GetFont(); if f then o:SetFont(f, h or 12, d) end end
    if p.GetTextColor and o.SetTextColor then local r, g, b, a = p:GetTextColor(); if r then o:SetTextColor(r, g, b, a) end end
    if p.GetShadowColor and o.SetShadowColor then local r, g, b, a = p:GetShadowColor(); if r then o:SetShadowColor(r, g, b, a) end end
    if p.GetShadowOffset and o.SetShadowOffset then local x, y = p:GetShadowOffset(); if x then o:SetShadowOffset(x, y) end end
    if p.GetJustifyH and o.SetJustifyH then local j = p:GetJustifyH(); if j then o:SetJustifyH(j) end end
    if p.GetJustifyV and o.SetJustifyV then local j = p:GetJustifyV(); if j then o:SetJustifyV(j) end end
end
"#,
        );
        if self.moderne {
            // Mixins copies dans l'objet (comme `Mixin`, qui peut ne pas etre encore defini) ; un mixin absent est
            // note, pas une erreur. `__wow_type` : type de l'hote d'un intrinseque ou d'un type moderne.
            let types: String = TYPES_MODERNES.iter().map(|(t, b)| format!("{t} = \"{b}\", ")).collect();
            let _ = writeln!(
                self.sortie,
                r#"local function __wow_mixins(o, liste)
    for nom in string.gmatch(liste, "[^,%s]+") do
        local m = _G[nom]
        if type(m) == "table" then for k, v in pairs(m) do o[k] = v end
        else _G.__framexml_mixins_absents = _G.__framexml_mixins_absents or {{}}; table.insert(_G.__framexml_mixins_absents, nom) end
    end
end
_G.__WOW_INTRINSIQUES__ = _G.__WOW_INTRINSIQUES__ or {{}}
local __wow_types_modernes = {{ {types}}}
local function __wow_type(t) return _G.__WOW_INTRINSIQUES__[t] or __wow_types_modernes[t] or t end
local function __wow_parent_herite(liste, vus)
    vus = vus or {{}}
    for nom in string.gmatch(liste or "", "[^,%s]+") do
        local i = _G.__WOW_TEMPLATE_INFOS__ and _G.__WOW_TEMPLATE_INFOS__[nom]
        if i and not vus[nom] then
            vus[nom] = true
            if i.parent then return i.parent end
            local p = __wow_parent_herite(i.inherits, vus)
            if p then return p end
        end
    end
end
local function __wow_note_intrinseque(o, n, f, ordre) local t = rawget(o, "__wow_intr") or {{}}; rawset(o, "__wow_intr", t); t[n] = {{ f, ordre }}; o:SetScript(n, f) end
local function __wow_avec_intrinseque(o, n, f)
    local t = rawget(o, "__wow_intr"); local i = t and t[n]
    if not i or i[1] == f then return f end
    local g = i[1]
    if i[2] == "postcall" then return function(...) f(...); return g(...) end end
    return function(...) g(...); return f(...) end
end
local function __wow_tableau(p, k, v) if type(p) == "table" then local t = p[k] or {{}}; p[k] = t; t[#t + 1] = v end end"#
            );
            // TSK-1343 : `relativeKey` est un chemin depuis la region elle-meme (`$parent.Level` : la cle `Level` de son
            // parent ; `$parent.$parent.X`...). Il etait compile en `parent["$parent.Level"]`, toujours nil : les colonnes
            // du registre des Communautes, ancrees de proche en proche, partaient hors du cadre. Une cible pas encore
            // creee (declaree plus loin) est reessayee a la fin du gabarit et du fichier.
            self.sortie.push_str(
                r#"local function __wow_cle(o, chemin)
    local c = o
    for part in string.gmatch(chemin, "[^%.]+") do
        if type(c) ~= "table" then return nil end
        if part == "$parent" then c = c.GetParent and c:GetParent() or nil else c = c[part] end
    end
    return c
end
local function __wow_ancre_cle(o, p, chemin, rp, x, y)
    local c = __wow_cle(o, chemin)
    if c then o:SetPoint(p, c, rp, x, y); return end
    o:SetPoint(p, o.GetParent and o:GetParent() or nil, rp, x, y)
    local l = _G.__WOW_ANCRES_DIFFEREES__ or {}; _G.__WOW_ANCRES_DIFFEREES__ = l
    l[#l + 1] = { o, p, chemin, rp, x, y, 0 }
end
-- TSK-1356 : un essai n'est compte qu'au niveau le plus externe. Les sous-gabarits d'un enfant (pieces de
-- `SmallMoneyFrameTemplate`) relancent la reprise avant que la cle de cet enfant (`Money`) soit posee chez son parent :
-- comptes, ils epuisaient les essais et l'ancre restait sur le parent (nom des recompenses de guilde).
local function __wow_resoudre_ancres()
    local l = _G.__WOW_ANCRES_DIFFEREES__
    if not l or #l == 0 then return end
    local interne = (_G.__WOW_PROFONDEUR__ or 0) > 0
    local reste = {}
    for _, a in ipairs(l) do
        local c = __wow_cle(a[1], a[3])
        if c then a[1]:SetPoint(a[2], c, a[4], a[5], a[6])
        elseif interne then reste[#reste + 1] = a
        elseif a[7] < 3 then a[7] = a[7] + 1; reste[#reste + 1] = a end
    end
    _G.__WOW_ANCRES_DIFFEREES__ = reste
end
"#,
            );
        }
    }

    /// TSK-1281 : `mixin` et `secureMixin` (mode moderne).
    fn mixins(&mut self, el: &Element, indent: usize, v: &str) {
        if !self.moderne {
            return;
        }
        let liste: Vec<&str> = [el.attr("mixin"), el.attr("secureMixin")].into_iter().flatten().collect();
        if !liste.is_empty() {
            self.ligne(indent, &format!("__wow_mixins({v}, {})", chaine_lua(&liste.join(", "))));
        }
    }

    /// TSK-1281 : `parentArray` (mode moderne) : `v` ajoute au tableau `parent[cle]`.
    fn tableau_parent(&mut self, el: &Element, indent: usize, parent: &str, v: &str) {
        if let (true, Some(k)) = (self.moderne, el.attr("parentArray")) {
            self.ligne(indent, &format!("__wow_tableau({parent}, {}, {v})", chaine_lua(k)));
        }
    }

    /// Un element qui devient un cadre : type de l'hote ; en mode moderne, aussi les types modernes, et sous
    /// `<Frames>` (`partout`) tout element (intrinseques definis dans un autre fichier).
    fn est_un_cadre(&self, tag: &str, partout: bool) -> bool {
        TYPES_DE_CADRE.iter().any(|t| t.eq_ignore_ascii_case(tag)) || self.moderne && (partout || TYPES_MODERNES.iter().any(|(t, _)| t.eq_ignore_ascii_case(tag)))
    }

    fn var(&mut self, base: &str) -> String {
        self.compteur += 1;
        format!("{base}{}", self.compteur)
    }

    fn ligne(&mut self, indent: usize, texte: &str) {
        for _ in 0..indent {
            self.sortie.push_str("    ");
        }
        self.sortie.push_str(texte);
        self.sortie.push('\n');
    }

    fn appel(&mut self, indent: usize, objet: &str, methode: &str, args: &[String]) {
        let args_joints = args.join(", ");
        if METHODES_CONNUES.contains(&methode) {
            self.ligne(indent, &format!("{objet}:{methode}({args_joints})"));
        } else if args.is_empty() {
            self.ligne(indent, &format!("__wow_m({objet}, \"{methode}\")"));
        } else {
            self.ligne(indent, &format!("__wow_m({objet}, \"{methode}\", {args_joints})"));
        }
    }

    fn element_racine(&mut self, el: &Element) {
        let tag = el.tag.as_str();
        if tag.eq_ignore_ascii_case("Include") || tag.eq_ignore_ascii_case("Script") && el.attr("file").is_some() {
            if let Some(f) = el.attr("file") {
                // TSK-1117 : garde du compilateur Python ; un hote qui charge fichier par fichier (tests)
                // n'a pas de chargeur, le jeu en a toujours un.
                self.ligne(0, &format!("if __WOW_LOAD_FILE__ then __WOW_LOAD_FILE__({}) end", chaine_lua(&chemin_dans_l_interface(&self.chemin, f))));
            }
            return;
        }
        if tag.eq_ignore_ascii_case("Script") {
            self.ligne(0, "do");
            self.sortie.push_str(el.text.trim_end());
            self.sortie.push('\n');
            self.ligne(0, "end");
            return;
        }
        if tag.eq_ignore_ascii_case("Font") {
            self.police(el);
            return;
        }
        if self.moderne && tag.eq_ignore_ascii_case("ScopedModifier") {
            // TSK-1283 : enveloppe d'environnement securise (`GlueParent`) : son contenu est a la racine.
            for enfant in &el.children {
                self.element_racine(enfant);
            }
            return;
        }
        if self.moderne && el.attr_bool("intrinsic") == Some(true) {
            // TSK-1281 : un intrinseque est un gabarit qui devient un type de cadre (`<DropdownButton>`).
            if let Some(nom) = el.attr("name") {
                self.intrinseque = true;
                self.gabarit(el);
                self.intrinseque = false;
                self.ligne(0, &format!("_G.__WOW_INTRINSIQUES__[{}] = __wow_type({})", chaine_lua(nom), chaine_lua(tag)));
            }
            return;
        }
        if el.attr_bool("virtual") == Some(true) {
            self.gabarit(el);
            return;
        }
        if self.est_un_cadre(tag, false) {
            self.ligne(0, "do");
            // TSK-1030 : sans `parent`, pas de parent (le client ; WorldMapFrame en depend).
            self.cadre(el, 1, "nil", true);
            self.ligne(0, "end");
            return;
        }
        if tag.eq_ignore_ascii_case("Texture") || tag.eq_ignore_ascii_case("FontString") {
            // Une region orpheline a la racine (rare) : rattachee a UIParent.
            self.ligne(0, "do");
            self.region(el, 1, "UIParent", None);
            self.ligne(0, "end");
            return;
        }
        self.ligne(0, &format!("-- element racine ignore : <{tag}>"));
    }

    /// `<Font name=... virtual="true">` : un objet de police global.
    fn police(&mut self, el: &Element) {
        let Some(nom) = el.attr("name") else { return };
        let v = self.var("police");
        self.ligne(0, "do");
        self.ligne(1, &format!("local {v} = _G[{n}] or CreateFont({n})", n = chaine_lua(nom)));
        if let Some(parent) = el.attr("inherits") {
            self.ligne(1, &format!("__wow_police_depuis({v}, {})", chaine_lua(parent.trim())));
        }
        self.attributs_de_police(el, 1, &v);
        self.ligne(0, "end");
    }

    /// `font=`, `<FontHeight>`, `outline=`, `monochrome=`, `<Color>`, `<Shadow>`, `justifyH/V`, `spacing`.
    fn attributs_de_police(&mut self, el: &Element, indent: usize, v: &str) {
        let hauteur = el
            .enfant("FontHeight")
            .and_then(|h| h.enfant("AbsValue").and_then(|a| a.attr_f32("val")).or_else(|| h.attr_f32("val")));
        let mut drapeaux: Vec<&str> = Vec::new();
        match el.attr("outline").map(|o| o.to_ascii_uppercase()) {
            Some(o) if o == "NORMAL" => drapeaux.push("OUTLINE"),
            Some(o) if o == "THICK" => drapeaux.push("THICKOUTLINE"),
            _ => {}
        }
        if el.attr_bool("monochrome") == Some(true) {
            drapeaux.push("MONOCHROME");
        }
        if let Some(fichier) = el.attr("font") {
            let h = hauteur.unwrap_or(12.0);
            let d = drapeaux.join(", ");
            self.appel(indent, v, "SetFont", &[chaine_lua(fichier), nombre(h), chaine_lua(&d)]);
        } else if let Some(h) = hauteur {
            self.ligne(indent, &format!("if {v}.GetFont then local f, _, d = {v}:GetFont(); if f then {v}:SetFont(f, {}, d) end end", nombre(h)));
        }
        if let Some(c) = el.enfant("Color") {
            let args = couleur(c);
            self.appel(indent, v, "SetTextColor", &args);
        }
        if let Some(s) = el.enfant("Shadow") {
            if let Some(c) = s.enfant("Color") {
                let args = couleur(c);
                self.appel(indent, v, "SetShadowColor", &args);
            }
            if let Some(o) = s.enfant("Offset") {
                let (x, y) = dimension(o);
                self.appel(indent, v, "SetShadowOffset", &[nombre(x), nombre(y)]);
            }
        }
        if let Some(j) = el.attr("justifyH") {
            self.appel(indent, v, "SetJustifyH", &[chaine_lua(&j.to_ascii_uppercase())]);
        }
        if let Some(j) = el.attr("justifyV") {
            self.appel(indent, v, "SetJustifyV", &[chaine_lua(&j.to_ascii_uppercase())]);
        }
        if let Some(s) = el.attr_f32("spacing") {
            self.appel(indent, v, "SetSpacing", &[nombre(s)]);
        }
    }

    /// Un element `virtual="true"` devient une fonction de gabarit.
    fn gabarit(&mut self, el: &Element) {
        let Some(nom) = el.attr("name") else { return };
        self.gabarits.push(nom.to_string());
        let est_region = el.tag.eq_ignore_ascii_case("Texture") || el.tag.eq_ignore_ascii_case("FontString");
        if self.moderne {
            // TSK-1282 : `C_XMLUtil.GetTemplateInfo` (type, taille, gabarits herites).
            let (l, h) = el.enfant("Size").map(dimension_optionnelle).unwrap_or((None, None));
            let mut inh = el.attr("inherits").map(|i| format!(", inherits = {}", chaine_lua(i.trim()))).unwrap_or_default();
            // TSK-1295 : le parent declare par un gabarit (`TargetFrameTemplate parent="UIParent"`) vaut pour le cadre.
            if let Some(p) = el.attr("parent").filter(|p| !p.is_empty()) {
                inh += &format!(", parent = {}", chaine_lua(p));
            }
            self.ligne(
                0,
                &format!(
                    "_G.__WOW_TEMPLATE_INFOS__ = _G.__WOW_TEMPLATE_INFOS__ or {{}} ; _G.__WOW_TEMPLATE_INFOS__[{}] = {{ type = {}, width = {}, height = {}{inh} }}",
                    chaine_lua(nom),
                    chaine_lua(&el.tag),
                    nombre(l.unwrap_or(0.0)),
                    nombre(h.unwrap_or(0.0))
                ),
            );
        }
        self.ligne(0, &format!("__wow_t[{}] = function(frame, parentName, frameName)", chaine_lua(nom)));
        if self.moderne {
            // TSK-1356 : profondeur des gabarits en cours (voir `__wow_resoudre_ancres`).
            self.ligne(1, "_G.__WOW_PROFONDEUR__ = (_G.__WOW_PROFONDEUR__ or 0) + 1");
        }
        // TSK-1298 : un gabarit peut porter son `parentKey` (`HybridScrollBarBackgroundTemplate parentKey="scrollBar"`) :
        // il vaut pour chaque cadre qui en herite, sans ecraser une cle deja posee.
        if let Some(k) = el.attr("parentKey") {
            self.ligne(1, &format!("do local p = frame.GetParent and frame:GetParent() if type(p) == \"table\" and p[{0}] == nil then p[{0}] = frame end end", chaine_lua(k)));
        }
        // TSK-1299 : de meme pour `parentArray` (`PanelTabButtonTemplate parentArray="Tabs"` : onglets du journal des
        // rencontres), dans l'ordre de creation.
        if let (true, Some(k)) = (self.moderne, el.attr("parentArray")) {
            self.ligne(1, &format!("do local p = frame.GetParent and frame:GetParent() if type(p) == \"table\" then __wow_tableau(p, {}, frame) end end", chaine_lua(k)));
        }
        if est_region {
            // Les gabarits de region s'appliquent a la region elle-meme ; `inherits` d'un gabarit
            // de region est repris par la fonction (un cadre l'obtient de CreateFrame).
            if let Some(h) = el.attr("inherits") {
                self.ligne(1, &format!("__wow_gabarits(frame, {}, parentName, frameName)", chaine_lua(h)));
            }
            self.mixins(el, 1, "frame");
            self.corps_de_region(el, 1, "frame", "frame:GetParent()");
        } else {
            if let Some(h) = el.attr("inherits") {
                self.ligne(1, &format!("__wow_gabarits(frame, {}, parentName, frameName)", chaine_lua(h)));
            }
            // shortcut: le mixin d'un gabarit est pose apres les enfants de ses gabarits de base (un OnLoad d'enfant de
            // base qui appelle une methode du mixin derive echoue) ; a revoir si le rapport TSK-1281 en montre.
            self.mixins(el, 1, "frame");
            self.corps_de_cadre(el, 1, "frame", "frame:GetParent()");
        }
        if self.moderne {
            self.ligne(1, "_G.__WOW_PROFONDEUR__ = math.max(0, (_G.__WOW_PROFONDEUR__ or 1) - 1)");
            self.ligne(1, "__wow_resoudre_ancres()");
        }
        self.ligne(0, "end");
    }

    /// Cree un cadre dans `parent` (expression Lua) et le construit entierement.
    fn cadre(&mut self, el: &Element, indent: usize, parent: &str, racine: bool) {
        let v = self.var("cadre");
        let nom = el.attr("name").map(|n| if racine { n.replace("$parent", "") } else { n.to_string() });
        let parent_expr = match el.attr("parent") {
            Some(p) if !p.is_empty() => chaine_lua(p),
            // TSK-1295 : cadre racine sans parent, mais dont un gabarit en declare un (mode moderne).
            _ if self.moderne && racine && parent == "nil" && el.attr("inherits").is_some() => {
                format!("__wow_parent_herite({})", chaine_lua(el.attr("inherits").unwrap_or("").trim()))
            }
            _ => parent.to_string(),
        };
        let mut gabarits = el.attr("inherits").map(|h| chaine_lua(h.trim())).unwrap_or_else(|| "nil".into());
        let nom_lua = nom.as_deref().map(chaine_lua).unwrap_or_else(|| "nil".into());
        let mut type_lua = chaine_lua(&el.tag);
        if self.moderne && !TYPES_DE_CADRE.iter().any(|t| t.eq_ignore_ascii_case(&el.tag)) {
            // TSK-1281 : type moderne ou intrinseque : le type de l'hote, et le gabarit du meme nom en tete.
            type_lua = format!("__wow_type({type_lua})");
            gabarits = chaine_lua(&match el.attr("inherits") {
                Some(h) => format!("{}, {}", el.tag, h.trim()),
                None => el.tag.clone(),
            });
        }
        // TSK-1011 : l'`id` part avec la creation, pour etre pose avant les enfants du gabarit (comme le
        // client : les attributs avant les enfants) ; `SetID` du corps le repose ensuite, sans effet.
        let id = el.attr_f32("id").map(|i| format!(", {}", nombre(i))).unwrap_or_default();
        self.ligne(indent, &format!("local {v} = CreateFrame({type_lua}, {nom_lua}, {parent_expr}, {gabarits}, true{id})"));
        if let Some(k) = el.attr("parentKey") {
            self.ligne(indent, &format!("if type({parent_expr}) == \"table\" then {parent_expr}[{}] = {v} end", chaine_lua(k)));
        }
        self.tableau_parent(el, indent, &parent_expr, &v);
        self.mixins(el, indent, &v);
        self.corps_de_cadre(el, indent, &v, &parent_expr);
        let etiquette = nom_lua.clone();
        // TSK-1122 : par le moteur, comme le pack Python : un OnLoad en echec au chargement (barre des formes :
        // `FCF_DockUpdate` pas encore defini) est rejoue apres le montage, donc ses `RegisterEvent` aboutissent.
        self.ligne(indent, &format!("__framexml_fire_onload({v}, {etiquette})"));
        // TSK-1122 : pas d'OnShow au chargement (compilateur Python, WoWee) : il tournait pour les
        // enfants de cadres caches (SpellButton*), avant que les fichiers suivants soient charges.
    }

    /// Tout ce qui s'applique a un cadre deja cree : attributs, taille, ancres, regions,
    /// enfants, scripts (sans l'`OnLoad`, que l'appelant declenche).
    fn corps_de_cadre(&mut self, el: &Element, indent: usize, v: &str, parent: &str) {
        let tag = el.tag.as_str();
        // TSK-1122 : un cadre `hidden` l'est des sa creation, avant ses scripts (comme le client et le
        // compilateur Python) : cache a la fin, il declenchait son OnHide au chargement.
        if el.attr_bool("hidden") == Some(true) {
            self.appel(indent, v, "Hide", &[]);
        }
        if let Some(id) = el.attr_f32("id") {
            self.appel(indent, v, "SetID", &[nombre(id)]);
        }
        if el.attr("protected").is_some_and(|p| p.eq_ignore_ascii_case("true")) {
            // Cadre protege (gabarits securises) : `IsProtected()` rend (true, true).
            self.ligne(indent, &format!("{v}.__protected = true"));
        }
        if let Some(s) = el.attr("frameStrata") {
            self.appel(indent, v, "SetFrameStrata", &[chaine_lua(&s.to_ascii_uppercase())]);
        }
        // TSK-1290 : `useParentLevel` l'emporte sur `frameLevel` (comme le client) : le fond NineSlice des champs de
        // connexion 4.4 (`NineSlicePanelTemplate`, `frameLevel="500"`) passait au-dessus du texte saisi.
        if el.attr_bool("useParentLevel") == Some(true) {
            self.appel(indent, v, "SetFrameLevel", &[format!("({v}:GetParent() and {v}:GetParent():GetFrameLevel() or 0)")]);
        } else if let Some(l) = el.attr_f32("frameLevel") {
            self.appel(indent, v, "SetFrameLevel", &[nombre(l)]);
        }
        if let Some(b) = el.attr_bool("toplevel") {
            self.appel(indent, v, "SetToplevel", &[b.to_string()]);
        }
        if let Some(b) = el.attr_bool("movable") {
            self.appel(indent, v, "SetMovable", &[b.to_string()]);
        }
        if let Some(b) = el.attr_bool("resizable") {
            self.appel(indent, v, "SetResizable", &[b.to_string()]);
        }
        if let Some(b) = el.attr_bool("enableMouse") {
            self.appel(indent, v, "EnableMouse", &[b.to_string()]);
        }
        // TSK-1408 : `clipChildren` (toutes les ScrollBox 4.4, `ScrollBoxBaseTemplate`) : enfants decoupes au cadre.
        if let Some(b) = el.attr_bool("clipChildren") {
            self.appel(indent, v, "SetClipsChildren", &[b.to_string()]);
        }
        if let Some(b) = el.attr_bool("enableKeyboard") {
            self.appel(indent, v, "EnableKeyboard", &[b.to_string()]);
        }
        if let Some(b) = el.attr_bool("clampedToScreen") {
            self.appel(indent, v, "SetClampedToScreen", &[b.to_string()]);
        }
        if let Some(b) = el.attr_bool("dontSavePosition") {
            self.appel(indent, v, "SetDontSavePosition", &[b.to_string()]);
        }
        if let Some(a) = el.attr_f32("alpha") {
            self.appel(indent, v, "SetAlpha", &[nombre(a)]);
        }
        if let Some(s) = el.attr_f32("scale") {
            self.appel(indent, v, "SetScale", &[nombre(s)]);
        }
        self.taille(el, indent, v);
        self.ancres(el, indent, v, parent);
        if let Some(h) = el.enfant("HitRectInsets") {
            let (l, r, t, b) = insets(h);
            self.appel(indent, v, "SetHitRectInsets", &[nombre(l), nombre(r), nombre(t), nombre(b)]);
        }
        if let Some(rb) = el.enfant("ResizeBounds") {
            if let Some(m) = rb.enfant("minResize") {
                let (x, y) = dimension(m);
                self.appel(indent, v, "SetMinResize", &[nombre(x), nombre(y)]);
            }
            if let Some(m) = rb.enfant("maxResize") {
                let (x, y) = dimension(m);
                self.appel(indent, v, "SetMaxResize", &[nombre(x), nombre(y)]);
            }
        }
        if let Some(bd) = el.enfant("Backdrop") {
            self.backdrop(bd, indent, v);
        }
        if let Some(attrs) = el.enfant("Attributes") {
            for a in attrs.enfants("Attribute") {
                if let Some(nom) = a.attr("name") {
                    let valeur = valeur_typee(a.attr("type"), a.attr("value").unwrap_or(""));
                    self.appel(indent, v, "SetAttribute", &[chaine_lua(nom), valeur]);
                }
            }
        }
        if let Some(kvs) = el.enfant("KeyValues") {
            for kv in kvs.enfants("KeyValue") {
                if let Some(k) = kv.attr("key") {
                    let valeur = valeur_typee(kv.attr("type"), kv.attr("value").unwrap_or(""));
                    self.ligne(indent, &format!("{v}[{}] = {valeur}", chaine_lua(k)));
                }
            }
        }

        // Specifiques par type.
        if tag.eq_ignore_ascii_case("Button") || tag.eq_ignore_ascii_case("CheckButton") {
            if let Some(t) = el.attr("text") {
                self.appel(indent, v, "SetText", &[format!("__wow_texte({})", chaine_lua(t))]);
            }
            if let Some(c) = el.attr("registerForClicks") {
                let args: Vec<String> = c.split(',').map(|s| chaine_lua(s.trim())).collect();
                self.appel(indent, v, "RegisterForClicks", &args);
            }
            // Les textures du bouton et son texte sont emis avec les regions, dans l'ordre du
            // document (voir plus bas) : `GetRegions()` doit les rendre dans cet ordre.
            for (balise, setter) in [("NormalFont", "SetNormalFontObject"), ("HighlightFont", "SetHighlightFontObject"), ("DisabledFont", "SetDisabledFontObject")] {
                if let Some(f) = el.enfant(balise) {
                    if let Some(style) = f.attr("style").or_else(|| f.attr("inherits")) {
                        self.appel(indent, v, setter, &[chaine_lua(style)]);
                    }
                }
            }
        }
        if tag.eq_ignore_ascii_case("EditBox") {
            if let Some(n) = el.attr_f32("letters") {
                self.appel(indent, v, "SetMaxLetters", &[nombre(n)]);
            }
            if let Some(n) = el.attr_f32("bytes") {
                self.appel(indent, v, "SetMaxBytes", &[nombre(n)]);
            }
            if let Some(n) = el.attr_f32("historyLines") {
                self.appel(indent, v, "SetHistoryLines", &[nombre(n)]);
            }
            if let Some(b) = el.attr_bool("autoFocus") {
                self.appel(indent, v, "SetAutoFocus", &[b.to_string()]);
            }
            if let Some(b) = el.attr_bool("multiLine") {
                self.appel(indent, v, "SetMultiLine", &[b.to_string()]);
            }
            if let Some(b) = el.attr_bool("numeric") {
                self.appel(indent, v, "SetNumeric", &[b.to_string()]);
            }
            if let Some(b) = el.attr_bool("password") {
                self.appel(indent, v, "SetPassword", &[b.to_string()]);
            }
            if let Some(b) = el.attr_bool("ignoreArrows") {
                self.appel(indent, v, "SetAltArrowKeyMode", &[b.to_string()]);
            }
            if let Some(t) = el.enfant("TextInsets") {
                let (l, r, t2, b) = insets(t);
                self.appel(indent, v, "SetTextInsets", &[nombre(l), nombre(r), nombre(t2), nombre(b)]);
            }
            if let Some(f) = el.enfant("FontString") {
                if let Some(h) = f.attr("inherits") {
                    self.appel(indent, v, "SetFontObject", &[chaine_lua(h)]);
                }
                self.attributs_de_police(f, indent, v);
            }
            if let Some(f) = el.attr("font") {
                self.appel(indent, v, "SetFontObject", &[chaine_lua(f)]);
            }
        }
        if tag.eq_ignore_ascii_case("Slider") || tag.eq_ignore_ascii_case("StatusBar") {
            let min = el.attr_f32("minValue");
            let max = el.attr_f32("maxValue");
            if min.is_some() || max.is_some() {
                self.appel(indent, v, "SetMinMaxValues", &[nombre(min.unwrap_or(0.0)), nombre(max.unwrap_or(1.0))]);
            }
            if let Some(d) = el.attr_f32("defaultValue") {
                self.appel(indent, v, "SetValue", &[nombre(d)]);
            }
            if let Some(s) = el.attr_f32("valueStep") {
                self.appel(indent, v, "SetValueStep", &[nombre(s)]);
            }
            if let Some(o) = el.attr("orientation") {
                self.appel(indent, v, "SetOrientation", &[chaine_lua(&o.to_ascii_uppercase())]);
            }
            if let Some(t) = el.enfant("ThumbTexture") {
                let r = self.region(t, indent, v, Some("ARTWORK"));
                self.appel(indent, v, "SetThumbTexture", &[r]);
            }
            if let Some(t) = el.enfant("BarTexture") {
                let r = self.region(t, indent, v, Some("ARTWORK"));
                self.appel(indent, v, "SetStatusBarTexture", &[r]);
            }
            if let Some(c) = el.enfant("BarColor") {
                let args = couleur(c);
                self.appel(indent, v, "SetStatusBarColor", &args);
            }
        }
        if tag.eq_ignore_ascii_case("Cooldown") {
            if let Some(b) = el.attr_bool("reverse") {
                self.appel(indent, v, "SetReverse", &[b.to_string()]);
            }
            if let Some(b) = el.attr_bool("drawEdge") {
                self.appel(indent, v, "SetDrawEdge", &[b.to_string()]);
            }
        }
        if tag.to_ascii_lowercase().ends_with("model") {
            if let Some(f) = el.attr("file") {
                self.appel(indent, v, "SetModel", &[chaine_lua(f)]);
            }
            if let Some(s) = el.attr_f32("scale") {
                self.appel(indent, v, "SetModelScale", &[nombre(s)]);
            }
            if let Some(c) = el.enfant("FogColor") {
                let args = couleur(c);
                self.appel(indent, v, "SetFogColor", &args);
            }
        }
        if tag.eq_ignore_ascii_case("ScrollingMessageFrame") || tag.eq_ignore_ascii_case("MessageFrame") {
            if let Some(n) = el.attr_f32("maxLines") {
                self.appel(indent, v, "SetMaxLines", &[nombre(n)]);
            }
            if let Some(f) = el.attr("font") {
                self.appel(indent, v, "SetFontObject", &[chaine_lua(f)]);
            }
            if let Some(f) = el.enfant("FontString") {
                if let Some(h) = f.attr("inherits") {
                    self.appel(indent, v, "SetFontObject", &[chaine_lua(h)]);
                }
            }
            if let Some(m) = el.attr("insertMode") {
                self.appel(indent, v, "SetInsertMode", &[chaine_lua(&m.to_ascii_uppercase())]);
            }
            // TSK-1055 : duree d'affichage, fondu et alignement des lignes
            // (`UIErrorsFrame` : `displayDuration="5"`, `<FontString justifyH="CENTER"/>`).
            if let Some(d) = el.attr_f32("displayDuration") {
                self.appel(indent, v, "SetTimeVisible", &[nombre(d)]);
            }
            if let Some(d) = el.attr_f32("fadeDuration") {
                self.appel(indent, v, "SetFadeDuration", &[nombre(d)]);
            }
            if let Some(j) = el.enfant("FontString").and_then(|f| f.attr("justifyH")) {
                self.appel(indent, v, "SetJustifyH", &[chaine_lua(&j.to_ascii_uppercase())]);
            }
        }
        if tag.eq_ignore_ascii_case("SimpleHTML") {
            if let Some(f) = el.attr("font") {
                self.appel(indent, v, "SetFontObject", &[chaine_lua(f)]);
            }
            for f in el.enfants("FontString") {
                if let Some(h) = f.attr("inherits") {
                    let element = f.attr("name").map(chaine_lua).unwrap_or_else(|| "nil".into());
                    self.appel(indent, v, "SetFontObject", &[element, chaine_lua(h)]);
                }
            }
        }

        // Regions, dans l'ordre du document : `<Layers>`, textures du bouton et `<ButtonText>`
        // se suivent comme dans le XML, car les addons indexent `GetRegions()` par position
        // (TSK-936 : ElvUI prend la troisieme region d'un `QuestTitleButtonTemplate` pour son texte).
        const TEXTURES_DE_BOUTON: [(&str, &str); 6] = [
            ("NormalTexture", "SetNormalTexture"),
            ("PushedTexture", "SetPushedTexture"),
            ("HighlightTexture", "SetHighlightTexture"),
            ("DisabledTexture", "SetDisabledTexture"),
            ("CheckedTexture", "SetCheckedTexture"),
            ("DisabledCheckedTexture", "SetDisabledCheckedTexture"),
        ];
        for enfant in &el.children {
            if enfant.tag.eq_ignore_ascii_case("Layers") {
                for layer in enfant.enfants("Layer") {
                    let niveau = layer.attr("level").map(|l| l.to_ascii_uppercase()).unwrap_or_else(|| "ARTWORK".into());
                    for r in &layer.children {
                        if r.tag.eq_ignore_ascii_case("Texture") || r.tag.eq_ignore_ascii_case("FontString") || self.moderne && r.tag.eq_ignore_ascii_case("MaskTexture") {
                            self.region(r, indent, v, Some(&niveau));
                        }
                    }
                }
            } else if let Some((_, setter)) = TEXTURES_DE_BOUTON.iter().find(|(b, _)| enfant.tag.eq_ignore_ascii_case(b)) {
                let r = self.region(enfant, indent, v, Some("ARTWORK"));
                self.appel(indent, v, setter, &[r]);
            } else if enfant.tag.eq_ignore_ascii_case("ButtonText") {
                let r = self.region(enfant, indent, v, Some("OVERLAY"));
                self.appel(indent, v, "SetFontString", &[r]);
            }
        }
        // Enfants. TSK-1284 : un element peut avoir plusieurs blocs `<Frames>` (`SettingsCategoryListButtonTemplate`
        // en a deux : le second, qui porte `NewFeature`, etait ignore).
        for frames in el.enfants("Frames") {
            for f in &frames.children {
                if self.est_un_cadre(&f.tag, true) {
                    self.ligne(indent, "do");
                    self.cadre(f, indent + 1, v, false);
                    self.ligne(indent, "end");
                }
            }
        }
        if let Some(sc) = el.enfant("ScrollChild") {
            for f in &sc.children {
                if self.est_un_cadre(&f.tag, true) {
                    let enfant = self.var("enfant");
                    self.ligne(indent, "do");
                    // Le cadre defilant est construit comme un enfant, puis declare tel.
                    // TSK-1030 : `cadre` prend d'abord sa variable ; le dernier cadre cree serait un
                    // petit-enfant (hors de portee : SetScrollChild(nil), l'arbre des talents debordait).
                    let propre = format!("cadre{}", self.compteur + 1);
                    self.cadre(f, indent + 1, v, false);
                    self.ligne(indent + 1, &format!("local {enfant} = {propre}"));
                    self.appel(indent + 1, v, "SetScrollChild", std::slice::from_ref(&enfant));
                    self.ligne(indent, "end");
                }
            }
        }
        // TSK-936 suite : <Animations><AnimationGroup parentKey=".."><Alpha .../></AnimationGroup></Animations>.
        if let Some(animations) = el.enfant("Animations") {
            for groupe in animations.enfants("AnimationGroup") {
                self.groupe_d_animation(groupe, indent, v);
            }
        }
        // Scripts.
        if let Some(scripts) = el.enfant("Scripts") {
            let etiquette = el.attr("name").map(chaine_lua).unwrap_or_else(|| chaine_lua(&el.tag));
            for s in &scripts.children {
                self.script(s, indent, v, &etiquette);
            }
        }
    }

    /// Un `<AnimationGroup>` : cree sur le cadre `v`, ses animations (`Alpha`, `Translation`,
    /// `Scale`, `Rotation`, `Path`) avec leurs attributs, `targetKey` / `childKey` resolus
    /// depuis le cadre, puis ses scripts.
    fn groupe_d_animation(&mut self, el: &Element, indent: usize, v: &str) {
        let g = self.var("anim");
        let nom = el.attr("name").map(chaine_lua).unwrap_or_else(|| "nil".into());
        self.ligne(indent, "do");
        self.ligne(indent + 1, &format!("local {g} = {v}:CreateAnimationGroup({nom})"));
        if let Some(k) = el.attr("parentKey") {
            self.ligne(indent + 1, &format!("{v}[{}] = {g}", chaine_lua(k)));
        }
        if let Some(l) = el.attr("looping") {
            self.ligne(indent + 1, &format!("{g}:SetLooping({})", chaine_lua(&l.to_ascii_uppercase())));
        }
        if el.attr_bool("setToFinalAlpha") == Some(true) {
            self.ligne(indent + 1, &format!("{g}:SetToFinalAlpha(true)"));
        }
        const REGLAGES: &[(&str, &str)] = &[
            ("duration", "SetDuration"),
            ("startDelay", "SetStartDelay"),
            ("endDelay", "SetEndDelay"),
            ("order", "SetOrder"),
            ("change", "SetChange"),
            ("fromAlpha", "SetFromAlpha"),
            ("toAlpha", "SetToAlpha"),
            ("degrees", "SetDegrees"),
            ("radians", "SetRadians"),
            ("curve", "SetCurve"),
        ];
        for a in &el.children {
            let genre = a.tag.as_str();
            if !["Alpha", "Translation", "Scale", "Rotation", "Path", "Animation"].iter().any(|t| t.eq_ignore_ascii_case(genre)) {
                continue;
            }
            let anim = self.var("animation");
            let nom = a.attr("name").map(chaine_lua).unwrap_or_else(|| "nil".into());
            self.ligne(indent + 1, &format!("local {anim} = {g}:CreateAnimation({}, {nom})", chaine_lua(genre)));
            if let Some(k) = a.attr("parentKey") {
                self.ligne(indent + 1, &format!("{g}[{}] = {anim}", chaine_lua(k)));
            }
            for (attribut, methode) in REGLAGES {
                if let Some(val) = a.attr(attribut) {
                    let arg = if *attribut == "curve" { chaine_lua(&val.to_ascii_uppercase()) } else { val.trim().to_string() };
                    self.ligne(indent + 1, &format!("{anim}:{methode}({arg})"));
                }
            }
            if let Some(l) = a.attr("smoothing") {
                self.ligne(indent + 1, &format!("{anim}:SetSmoothing({})", chaine_lua(&l.to_ascii_uppercase())));
            }
            if let (Some(x), Some(y)) = (a.attr("offsetX"), a.attr("offsetY")) {
                self.ligne(indent + 1, &format!("{anim}:SetOffset({}, {})", x.trim(), y.trim()));
            }
            if let (Some(x), Some(y)) = (a.attr("scaleX"), a.attr("scaleY")) {
                self.ligne(indent + 1, &format!("{anim}:SetScale({}, {})", x.trim(), y.trim()));
            }
            if let Some(origine) = a.enfant("Origin") {
                let point = origine.attr("point").map(|p| chaine_lua(&p.to_ascii_uppercase())).unwrap_or_else(|| "\"CENTER\"".into());
                let (x, y) = origine.enfant("Offset").map_or(("0".to_string(), "0".to_string()), |o| {
                    (o.attr("x").unwrap_or("0").trim().to_string(), o.attr("y").unwrap_or("0").trim().to_string())
                });
                self.ligne(indent + 1, &format!("{anim}:SetOrigin({point}, {x}, {y})"));
            }
            // `targetKey="$parent.$parent.Star"` : chemin de cles depuis l'animation (son parent est
            // le groupe, celui du groupe le cadre) ; `childKey` part du cadre.
            if let Some((cible, depuis)) = a.attr("targetKey").map(|c| (c, anim.clone())).or_else(|| a.attr("childKey").map(|c| (c, v.to_string()))) {
                self.ligne(indent + 1, &format!("local cible = {depuis}"));
                for segment in cible.split('.') {
                    if segment.eq_ignore_ascii_case("$parent") {
                        self.ligne(indent + 1, "if cible and cible.GetParent then cible = cible:GetParent() else cible = nil end");
                    } else {
                        self.ligne(indent + 1, &format!("if type(cible) == \"table\" then cible = cible[{}] else cible = nil end", chaine_lua(segment)));
                    }
                }
                self.ligne(indent + 1, &format!("if cible then {anim}:SetTarget(cible) end"));
            }
            if let Some(scripts) = a.enfant("Scripts") {
                for s in &scripts.children {
                    self.script(s, indent + 1, &anim, &nom);
                }
            }
        }
        if let Some(scripts) = el.enfant("Scripts") {
            for s in &scripts.children {
                self.script(s, indent + 1, &g, &nom);
            }
        }
        self.ligne(indent, "end");
    }

    fn script(&mut self, s: &Element, indent: usize, v: &str, etiquette: &str) {
        let nom = s.tag.clone();
        let mode = s.attr("inherit").map(|m| m.to_ascii_lowercase());
        // TSK-1122 : `function="X"` lie la globale au chargement (client, compilateur Python, WoWee) ; une
        // fermeture l'appelait plus tard, une fois definie (OnHide de PetFrame -> TotemFrame_Update).
        let liee = s.attr("function").map(|f| format!("_G[{}]", chaine_lua(f)));
        let corps: String = if let Some(g) = &liee {
            g.clone()
        } else if let Some(m) = s.attr("method") {
            format!("function(self, ...) return self[{}](self, ...) end", chaine_lua(m))
        } else {
            let texte = s.text.trim();
            if texte.is_empty() {
                return;
            }
            let mut c = format!("function({})\n", parametres_du_script(&nom));
            for l in texte.lines() {
                for _ in 0..indent + 1 {
                    c.push_str("    ");
                }
                c.push_str(l.trim_end());
                c.push('\n');
            }
            for _ in 0..indent {
                c.push_str("    ");
            }
            c.push_str("end");
            c
        };
        let _ = etiquette;
        // Fonction absente au chargement : aucun gestionnaire, l'herite reste.
        let indent = match &liee {
            Some(g) => {
                self.ligne(indent, &format!("if {g} ~= nil then"));
                indent + 1
            }
            None => indent,
        };
        match mode.as_deref() {
            Some("append") => self.ligne(indent, &format!("if {v}:GetScript({n}) then {v}:HookScript({n}, {corps}) else {v}:SetScript({n}, {corps}) end", n = chaine_lua(&nom))),
            Some("prepend") => {
                let prev = self.var("precedent");
                self.ligne(indent, &format!("local {prev} = {v}:GetScript({})", chaine_lua(&nom)));
                self.ligne(indent, &format!("local {prev}_nouveau = {corps}"));
                self.ligne(
                    indent,
                    &format!(
                        "{v}:SetScript({n}, function(...) {prev}_nouveau(...); if {prev} then {prev}(...) end end)",
                        n = chaine_lua(&nom)
                    ),
                );
            }
            // TSK-1281 : script d'un intrinseque (`intrinsicOrder`) : garde a part, il encadre ensuite le script
            // propre du cadre, qui ne le remplace pas.
            // Dans un intrinseque, un script sans `intrinsicOrder` est `precall` (`OnLoad_Intrinsic` d'EventFrame) ;
            // `frame` est la variable du gabarit lui-meme, pas d'un enfant.
            _ if self.moderne && (s.attr("intrinsicOrder").is_some() || self.intrinseque && v == "frame") => {
                let ordre = s.attr("intrinsicOrder").unwrap_or("precall").to_ascii_lowercase();
                self.ligne(indent, &format!("__wow_note_intrinseque({v}, {n}, {corps}, {o})", n = chaine_lua(&nom), o = chaine_lua(&ordre)));
            }
            _ if self.moderne => self.ligne(indent, &format!("{v}:SetScript({n}, __wow_avec_intrinseque({v}, {n}, {corps}))", n = chaine_lua(&nom))),
            _ => self.ligne(indent, &format!("{v}:SetScript({}, {corps})", chaine_lua(&nom))),
        }
        if liee.is_some() {
            self.ligne(indent - 1, "end");
        }
    }

    fn taille(&mut self, el: &Element, indent: usize, v: &str) {
        let Some(size) = el.enfant("Size") else { return };
        let (x, y) = dimension_optionnelle(size);
        match (x, y) {
            (Some(x), Some(y)) => self.appel(indent, v, "SetSize", &[nombre(x), nombre(y)]),
            (Some(x), None) => self.appel(indent, v, "SetWidth", &[nombre(x)]),
            (None, Some(y)) => self.appel(indent, v, "SetHeight", &[nombre(y)]),
            (None, None) => {}
        }
    }

    fn ancres(&mut self, el: &Element, indent: usize, v: &str, parent: &str) {
        if el.attr_bool("setAllPoints") == Some(true) {
            self.appel(indent, v, "SetAllPoints", &[parent.to_string()]);
        }
        let Some(anchors) = el.enfant("Anchors") else { return };
        for a in anchors.enfants("Anchor") {
            let point = a.attr("point").map(|p| p.to_ascii_uppercase()).unwrap_or_else(|| "TOPLEFT".into());
            let relative_point = a.attr("relativePoint").map(|p| p.to_ascii_uppercase()).unwrap_or_else(|| point.clone());
            let (mut x, mut y) = (a.attr_f32("x").unwrap_or(0.0), a.attr_f32("y").unwrap_or(0.0));
            if let Some(o) = a.enfant("Offset") {
                let (ox, oy) = dimension(o);
                x = ox;
                y = oy;
            }
            if let (true, None | Some(""), Some(k)) = (self.moderne, a.attr("relativeTo"), a.attr("relativeKey")) {
                self.ligne(indent, &format!("__wow_ancre_cle({v}, {}, {}, {}, {}, {})", chaine_lua(&point), chaine_lua(k), chaine_lua(&relative_point), nombre(x), nombre(y)));
                continue;
            }
            let cible = match a.attr("relativeTo") {
                Some(r) if !r.is_empty() => chaine_lua(r),
                _ => match a.attr("relativeKey") {
                    Some(k) => format!("{parent}[{}]", chaine_lua(k)),
                    None => parent.to_string(),
                },
            };
            self.appel(indent, v, "SetPoint", &[chaine_lua(&point), cible, chaine_lua(&relative_point), nombre(x), nombre(y)]);
        }
    }

    fn backdrop(&mut self, bd: &Element, indent: usize, v: &str) {
        let mut champs: Vec<String> = Vec::new();
        if let Some(f) = bd.attr("bgFile") {
            champs.push(format!("bgFile = {}", chaine_lua(f)));
        }
        if let Some(f) = bd.attr("edgeFile") {
            champs.push(format!("edgeFile = {}", chaine_lua(f)));
        }
        if let Some(t) = bd.attr_bool("tile") {
            champs.push(format!("tile = {t}"));
        }
        if let Some(ts) = bd.enfant("TileSize").and_then(valeur_abs) {
            champs.push(format!("tileSize = {}", nombre(ts)));
        }
        if let Some(es) = bd.enfant("EdgeSize").and_then(valeur_abs) {
            champs.push(format!("edgeSize = {}", nombre(es)));
        }
        if let Some(bi) = bd.enfant("BackgroundInsets") {
            let (l, r, t, b) = insets(bi);
            champs.push(format!("insets = {{ left = {}, right = {}, top = {}, bottom = {} }}", nombre(l), nombre(r), nombre(t), nombre(b)));
        }
        self.appel(indent, v, "SetBackdrop", &[format!("{{ {} }}", champs.join(", "))]);
        if let Some(c) = bd.enfant("Color") {
            let args = couleur(c);
            self.appel(indent, v, "SetBackdropColor", &args);
        }
        if let Some(c) = bd.enfant("BorderColor") {
            let args = couleur(c);
            self.appel(indent, v, "SetBackdropBorderColor", &args);
        }
    }

    /// Cree une region (texture ou chaine de police) dans le cadre `v` ; rend sa variable.
    fn region(&mut self, el: &Element, indent: usize, v: &str, niveau: Option<&str>) -> String {
        let est_texte = el.tag.eq_ignore_ascii_case("FontString") || el.tag.eq_ignore_ascii_case("ButtonText");
        let r = self.var(if est_texte { "texte" } else { "texture" });
        let nom = el.attr("name").map(chaine_lua).unwrap_or_else(|| "nil".into());
        let niveau = niveau.map(chaine_lua).unwrap_or_else(|| "nil".into());
        let gabarits = el.attr("inherits").map(|h| h.trim().to_string());
        if est_texte {
            let g = gabarits.as_deref().map(chaine_lua).unwrap_or_else(|| "nil".into());
            self.ligne(indent, &format!("local {r} = {v}:CreateFontString({nom}, {niveau}, {g})"));
        } else if el.tag.eq_ignore_ascii_case("MaskTexture") {
            self.ligne(indent, &format!("local {r} = __wow_m({v}, \"CreateMaskTexture\", {nom}, {niveau}) or {v}:CreateTexture({nom}, {niveau})"));
        } else {
            self.ligne(indent, &format!("local {r} = {v}:CreateTexture({nom}, {niveau})"));
        }
        if let Some(g) = &gabarits {
            self.ligne(indent, &format!("__wow_gabarits({r}, {}, {v}:GetName(), {r}:GetName())", chaine_lua(g)));
        }
        if let Some(k) = el.attr("parentKey") {
            self.ligne(indent, &format!("{v}[{}] = {r}", chaine_lua(k)));
        }
        self.tableau_parent(el, indent, v, &r);
        self.mixins(el, indent, &r);
        self.corps_de_region(el, indent, &r, v);
        // TSK-1199 : une texture porte ses propres animations (lueur et reflet de l'alerte de haut fait,
        // `frame.glow.animIn:Play()`) ; sans elles, chaque haut fait levait une erreur Lua.
        if let Some(animations) = el.enfant("Animations") {
            for groupe in animations.enfants("AnimationGroup") {
                self.groupe_d_animation(groupe, indent, &r);
            }
        }
        r
    }

    /// Attributs d'une region deja creee (sert aussi aux gabarits de region).
    fn corps_de_region(&mut self, el: &Element, indent: usize, r: &str, parent: &str) {
        let est_texte = el.tag.eq_ignore_ascii_case("FontString") || el.tag.eq_ignore_ascii_case("ButtonText");
        self.taille(el, indent, r);
        self.ancres(el, indent, r, parent);
        if est_texte {
            if let Some(t) = el.attr("text") {
                self.appel(indent, r, "SetText", &[format!("__wow_texte({})", chaine_lua(t))]);
            }
            self.attributs_de_police(el, indent, r);
            if let Some(b) = el.attr_bool("nonspacewrap") {
                self.appel(indent, r, "SetNonSpaceWrap", &[b.to_string()]);
            }
            if let Some(b) = el.attr_bool("wordwrap") {
                self.appel(indent, r, "SetWordWrap", &[b.to_string()]);
            }
            if let Some(n) = el.attr_f32("maxLines") {
                self.appel(indent, r, "SetMaxLines", &[nombre(n)]);
            }
            if let Some(b) = el.attr_bool("indented") {
                self.appel(indent, r, "SetIndentedWordWrap", &[b.to_string()]);
            }
        } else {
            if let Some(f) = el.attr("file") {
                self.appel(indent, r, "SetTexture", &[chaine_lua(f)]);
            }
            if let (true, Some(a)) = (self.moderne, el.attr("atlas")) {
                let taille = el.attr_bool("useAtlasSize").unwrap_or(false);
                self.appel(indent, r, "SetAtlas", &[chaine_lua(a), taille.to_string()]);
            }
            if let Some(m) = el.attr("alphaMode") {
                self.appel(indent, r, "SetBlendMode", &[chaine_lua(&m.to_ascii_uppercase())]);
            }
            if let Some(tc) = el.enfant("TexCoords") {
                let l = tc.attr_f32("left").unwrap_or(0.0);
                let rr = tc.attr_f32("right").unwrap_or(1.0);
                let t = tc.attr_f32("top").unwrap_or(0.0);
                let b = tc.attr_f32("bottom").unwrap_or(1.0);
                self.appel(indent, r, "SetTexCoord", &[nombre(l), nombre(rr), nombre(t), nombre(b)]);
            }
            if let Some(c) = el.enfant("Color") {
                let args = couleur(c);
                if el.attr("file").is_none() {
                    // Une texture sans fichier mais avec une couleur est un aplat.
                    self.appel(indent, r, "SetTexture", &args);
                }
                self.appel(indent, r, "SetVertexColor", &args);
            }
            if let Some(g) = el.enfant("Gradient") {
                let orientation = g.attr("orientation").map(|o| o.to_ascii_uppercase()).unwrap_or_else(|| "HORIZONTAL".into());
                let min = g.enfant("MinColor").map(couleur).unwrap_or_else(|| vec!["1".into(), "1".into(), "1".into(), "1".into()]);
                let max = g.enfant("MaxColor").map(couleur).unwrap_or_else(|| vec!["1".into(), "1".into(), "1".into(), "1".into()]);
                let mut args = vec![chaine_lua(&orientation)];
                args.extend(min.iter().take(3).cloned());
                args.extend(max.iter().take(3).cloned());
                self.appel(indent, r, "SetGradient", &args);
            }
            if let Some(b) = el.attr_bool("desaturated") {
                self.appel(indent, r, "SetDesaturated", &[b.to_string()]);
            }
        }
        if let Some(a) = el.attr_f32("alpha") {
            self.appel(indent, r, "SetAlpha", &[nombre(a)]);
        }
        if el.attr_bool("hidden") == Some(true) {
            self.appel(indent, r, "Hide", &[]);
        }
    }
}

fn valeur_abs(el: &Element) -> Option<f32> {
    el.enfant("AbsValue").and_then(|a| a.attr_f32("val")).or_else(|| el.attr_f32("val"))
}

/// `<Size x= y=/>`, `<Size><AbsDimension x y/></Size>`, `<Offset>` idem.
fn dimension_optionnelle(el: &Element) -> (Option<f32>, Option<f32>) {
    if let Some(a) = el.enfant("AbsDimension") {
        return (a.attr_f32("x"), a.attr_f32("y"));
    }
    (el.attr_f32("x"), el.attr_f32("y"))
}

fn dimension(el: &Element) -> (f32, f32) {
    let (x, y) = dimension_optionnelle(el);
    (x.unwrap_or(0.0), y.unwrap_or(0.0))
}

/// `<AbsInset left right top bottom/>` ou attributs directs.
fn insets(el: &Element) -> (f32, f32, f32, f32) {
    let src = el.enfant("AbsInset").unwrap_or(el);
    (
        src.attr_f32("left").unwrap_or(0.0),
        src.attr_f32("right").unwrap_or(0.0),
        src.attr_f32("top").unwrap_or(0.0),
        src.attr_f32("bottom").unwrap_or(0.0),
    )
}

fn couleur(el: &Element) -> Vec<String> {
    vec![
        nombre(el.attr_f32("r").unwrap_or(1.0)),
        nombre(el.attr_f32("g").unwrap_or(1.0)),
        nombre(el.attr_f32("b").unwrap_or(1.0)),
        nombre(el.attr_f32("a").unwrap_or(1.0)),
    ]
}

/// `type="number|boolean|string|global|nil"` des `KeyValue` / `Attribute`.
fn valeur_typee(t: Option<&str>, v: &str) -> String {
    match t.map(|t| t.to_ascii_lowercase()).as_deref() {
        Some("number") => v.trim().parse::<f32>().map(nombre).unwrap_or_else(|_| "0".into()),
        Some("boolean") => matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1").to_string(),
        // TSK-1300 : un chemin pointe (`Enum.TransmogType.Appearance`) se lit champ par champ.
        Some("global") => v.trim().split('.').fold(String::from("_G"), |acc, k| format!("(({acc}) or {{}})[{}]", chaine_lua(k))),
        Some("nil") => "nil".into(),
        _ => chaine_lua(v),
    }
}

/// Compile un fichier XML en `.xml.lua` a cote, ou dans `sortie` si donne ; rend le chemin ecrit.
pub fn compiler_le_fichier(xml: &std::path::Path, sortie: Option<&std::path::Path>) -> Result<std::path::PathBuf, String> {
    let texte = quest3d_plateforme::fs::read_to_string(xml).map_err(|e| format!("{} : {e}", xml.display()))?;
    let lua = Compilateur::compiler(&texte, &xml.display().to_string())?;
    let cible = match sortie {
        Some(s) => s.to_path_buf(),
        None => std::path::PathBuf::from(format!("{}.lua", xml.display())),
    };
    if let Some(d) = cible.parent() {
        quest3d_plateforme::fs::create_dir_all(d).map_err(|e| format!("{} : {e}", d.display()))?;
    }
    quest3d_plateforme::fs::write(&cible, lua).map_err(|e| format!("{} : {e}", cible.display()))?;
    Ok(cible)
}

/// Compile recursivement tous les `.xml` d'un dossier (sauf `Bindings.xml`, qui a son propre
/// compilateur) dans `sortie` en conservant l'arborescence ; avec `copier_lua`, les `.lua` et
/// `.toc` sont copies a cote, pour obtenir un pack `compiled_lua` complet. Rend
/// (fichiers compiles, erreurs).
pub fn compiler_le_dossier(entree: &std::path::Path, sortie: &std::path::Path, copier_lua: bool) -> (usize, Vec<String>) {
    let mut compiles = 0;
    let mut erreurs = Vec::new();
    let mut pile = vec![entree.to_path_buf()];
    while let Some(dossier) = pile.pop() {
        let Ok(entrees) = quest3d_plateforme::fs::read_dir(&dossier) else { continue };
        for e in entrees.flatten() {
            let chemin = e.path();
            if chemin.est_dossier() {
                pile.push(chemin);
                continue;
            }
            let nom = chemin.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let relatif = chemin.strip_prefix(entree).unwrap_or(&chemin).to_path_buf();
            let minuscule = nom.to_ascii_lowercase();
            if minuscule.ends_with(".xml") && !minuscule.eq("bindings.xml") {
                let cible = sortie.join(format!("{}.lua", relatif.display()));
                match compiler_le_fichier(&chemin, Some(&cible)) {
                    Ok(_) => compiles += 1,
                    Err(err) => erreurs.push(err),
                }
            } else if copier_lua && (minuscule.ends_with(".lua") || minuscule.ends_with(".toc")) {
                let cible = sortie.join(&relatif);
                if let Some(d) = cible.parent() {
                    let _ = quest3d_plateforme::fs::create_dir_all(d);
                }
                if let Err(err) = quest3d_plateforme::fs::copy(&chemin, &cible) {
                    erreurs.push(format!("{} : {err}", chemin.display()));
                }
            }
        }
    }
    (compiles, erreurs)
}

/// Liste les gabarits et cadres nommes d'un document (inventaire, tests).
pub fn inventaire(xml: &str) -> Result<HashMap<String, String>, String> {
    let ui = lire_xml(xml)?;
    let mut out = HashMap::new();
    fn visiter(el: &Element, out: &mut HashMap<String, String>) {
        if let Some(n) = el.attr("name") {
            out.insert(n.to_string(), el.tag.clone());
        }
        for c in &el.children {
            visiter(c, out);
        }
    }
    for c in &ui.children {
        visiter(c, &mut out);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LuaEngine;

    /// TSK-1055 : le `MessageFrame` des erreurs garde sa duree, son mode d'insertion, son alignement.
    /// TSK-1290 : `useParentLevel` l'emporte sur le `frameLevel` herite (fond NineSlice des champs de connexion 4.4).
    #[test]
    fn use_parent_level_l_emporte_sur_frame_level() {
        let xml = r#"<Ui><Frame name="Fond" frameLevel="500" virtual="true"/><EditBox name="Champ" parent="UIParent"><Frames><Frame parentKey="NineSlice" inherits="Fond" useParentLevel="true"/></Frames></EditBox></Ui>"#;
        let lua = Compilateur::compiler(xml, "champ.xml").unwrap();
        assert!(lua.contains(":GetParent():GetFrameLevel()"), "{lua}");
    }

    #[test]
    fn un_message_frame_garde_duree_insertion_et_alignement() {
        let xml = r#"<Ui><MessageFrame name="UIErrorsFrame" displayDuration="5" insertMode="TOP" parent="UIParent"><Size><AbsDimension x="512" y="60"/></Size><FontString inherits="ErrorFont" justifyH="CENTER"/></MessageFrame></Ui>"#;
        let lua = Compilateur::compiler(xml, "erreurs.xml").unwrap();
        for appel in [r#""SetTimeVisible", 5"#, r#""SetInsertMode", "TOP""#, r#"SetJustifyH("CENTER")"#, r#"SetFontObject("ErrorFont")"#] {
            assert!(lua.contains(appel), "{appel} absent :\n{lua}");
        }
    }

    /// TSK-936 suite : `<Animations>` compile en groupes et animations, cibles par `targetKey`.
    #[test]
    fn les_animations_sont_compilees() {
        let xml = r#"<Ui><Frame name="Bouton"><Layers><Layer><Texture parentKey="Star"/></Layer></Layers>
            <Animations><AnimationGroup parentKey="StarAnim" looping="REPEAT">
                <Rotation targetKey="$parent.$parent.Star" degrees="-90" duration="0.9" order="1"/>
                <Alpha targetKey="$parent.$parent.Star" change="0.5" duration="0.3" order="1"/>
                <Scripts><OnFinished>self.fini = true</OnFinished></Scripts>
            </AnimationGroup></Animations></Frame></Ui>"#;
        let lua = Compilateur::compiler(xml, "anim.xml").unwrap();
        assert!(lua.contains(":CreateAnimationGroup(nil)"), "{lua}");
        assert!(lua.contains("[\"StarAnim\"] = "), "{lua}");
        assert!(lua.contains(":SetLooping(\"REPEAT\")"), "{lua}");
        assert!(lua.contains(":CreateAnimation(\"Rotation\", nil)") && lua.contains(":SetDegrees(-90)") && lua.contains(":SetChange(0.5)"), "{lua}");
        assert!(lua.contains("cible = cible:GetParent()") && lua.contains("cible[\"Star\"]") && lua.contains(":SetTarget(cible)"), "{lua}");
        assert!(lua.contains(":SetScript(\"OnFinished\""), "{lua}");
        assert!(lua.starts_with(&format!("{EN_TETE_DU_COMPILATEUR}, {VERSION_DU_COMPILATEUR})")), "{lua}");
        // Le groupe est bien attache et sa cible resolue a l'execution.
        let engine = LuaEngine::new().unwrap();
        engine.lua.load(&lua).set_name("anim.xml").exec().unwrap();
        let (groupe, cible): (bool, bool) = engine
            .eval("local g = Bouton.StarAnim local a = g:GetAnimations() return g:GetObjectType() == 'AnimationGroup', a:GetTarget() == Bouton.Star")
            .unwrap();
        assert!(groupe && cible);
    }

    /// TSK-1199 : les animations d'un gabarit virtuel (`AchievementAlertFrameTemplate`, `parentKey="animIn"`) sont
    /// posees sur le cadre que `CreateFrame` cree avec ce gabarit, et aussi via un gabarit herite.
    #[test]
    fn les_animations_d_un_gabarit_suivent_create_frame() {
        let xml = r#"<Ui><Button name="ZzAlerteBase" virtual="true"><Size x="10" y="10"/></Button>
            <Button name="ZzAlerte" parent="UIParent" hidden="true" virtual="true" inherits="ZzAlerteBase">
            <Layers><Layer level="OVERLAY"><Texture name="$parentGlow" parentKey="glow" alpha="0">
                <Animations><AnimationGroup name="$parentAnimIn" parentKey="animIn"><Alpha change="1" duration="0.2" order="1"/></AnimationGroup></Animations>
            </Texture></Layer></Layers>
            <Animations><AnimationGroup name="$parentAnimIn" parentKey="animIn">
                <Alpha change="-1" duration="0" order="1"/><Alpha change="1" duration="0.2" order="2"/>
            </AnimationGroup></Animations></Button></Ui>"#;
        let lua = Compilateur::compiler(xml, "alerte.xml").unwrap();
        let engine = LuaEngine::new().unwrap();
        engine.lua.load(&lua).set_name("alerte.xml").exec().unwrap();
        let ok: bool = engine.eval("local f = CreateFrame('Button', 'ZzAlerte1', UIParent, 'ZzAlerte') return f.animIn ~= nil and f.animIn:GetObjectType() == 'AnimationGroup' and f.glow.animIn ~= nil").unwrap();
        assert!(ok, "animIn absent du cadre cree par CreateFrame :\n{lua}");
    }

    const XML: &str = r#"<Ui xmlns="http://www.blizzard.com/wow/ui/">
  <Script file="Exemple.lua"/>
  <Font name="ExempleFont" font="Fonts\FRIZQT__.TTF" virtual="true" outline="NORMAL">
    <FontHeight><AbsValue val="14"/></FontHeight>
    <Color r="1" g="0.82" b="0"/>
    <Shadow><Color r="0" g="0" b="0"/><Offset><AbsDimension x="1" y="-1"/></Offset></Shadow>
  </Font>
  <Texture name="ExempleIconeTemplate" virtual="true" file="Interface\Icons\INV_Misc_QuestionMark">
    <Size x="16" y="16"/>
    <TexCoords left="0.1" right="0.9" top="0.1" bottom="0.9"/>
  </Texture>
  <Button name="ExempleBoutonTemplate" virtual="true">
    <Size><AbsDimension x="100" y="22"/></Size>
    <Layers>
      <Layer level="ARTWORK">
        <Texture name="$parentIcone" inherits="ExempleIconeTemplate" parentKey="icone">
          <Anchors><Anchor point="LEFT"/></Anchors>
        </Texture>
      </Layer>
    </Layers>
    <NormalTexture name="$parentNormalTexture" file="Interface\Buttons\UI-Panel-Button-Up">
      <TexCoords left="0" right="0.625" top="0" bottom="0.6875"/>
    </NormalTexture>
    <ButtonText name="$parentText" inherits="ExempleFont" text="OKAY"/>
    <Scripts>
      <OnLoad>self.charge = (self.charge or 0) + 1</OnLoad>
      <OnClick>self.clics = (self.clics or 0) + 1; self.dernier = button</OnClick>
    </Scripts>
  </Button>
  <Frame name="ExempleCadre" parent="UIParent" frameStrata="HIGH" toplevel="true" hidden="true" movable="true" enableMouse="true">
    <Size x="300" y="200"/>
    <Anchors><Anchor point="CENTER" relativeTo="UIParent" relativePoint="CENTER"><Offset><AbsDimension x="0" y="20"/></Offset></Anchor></Anchors>
    <Backdrop bgFile="Interface\DialogFrame\UI-DialogBox-Background" edgeFile="Interface\DialogFrame\UI-DialogBox-Border" tile="true">
      <BackgroundInsets><AbsInset left="11" right="12" top="12" bottom="11"/></BackgroundInsets>
      <TileSize><AbsValue val="32"/></TileSize>
      <EdgeSize><AbsValue val="32"/></EdgeSize>
    </Backdrop>
    <KeyValues><KeyValue key="rayon" value="42" type="number"/><KeyValue key="etiquette" value="bonjour"/></KeyValues>
    <Layers>
      <Layer level="OVERLAY">
        <FontString name="$parentTitre" inherits="ExempleFont" text="Titre du cadre" justifyH="LEFT">
          <Anchors><Anchor point="TOP" x="0" y="-12"/></Anchors>
        </FontString>
      </Layer>
    </Layers>
    <Frames>
      <Button name="$parentOk" inherits="ExempleBoutonTemplate" id="7">
        <Anchors><Anchor point="BOTTOM" relativeTo="$parent" relativePoint="BOTTOM" x="0" y="16"/></Anchors>
        <Scripts><OnLoad inherit="append">self.appende = true</OnLoad></Scripts>
      </Button>
      <EditBox name="$parentSaisie" letters="32" autoFocus="false">
        <Size x="120" y="20"/>
        <Anchors><Anchor point="TOPLEFT" x="20" y="-40"/></Anchors>
        <FontString inherits="ExempleFont"/>
      </EditBox>
      <ScrollFrame name="$parentDefilement">
        <Size x="100" y="100"/>
        <ScrollChild><Frame name="$parentEnfant"><Size x="100" y="400"/></Frame></ScrollChild>
      </ScrollFrame>
    </Frames>
    <Scripts>
      <OnLoad>EXEMPLE_CHARGE = self:GetName()</OnLoad>
      <OnShow>EXEMPLE_MONTRE = true</OnShow>
      <OnEvent>EXEMPLE_EVENEMENT = event</OnEvent>
    </Scripts>
  </Frame>
</Ui>"#;

    fn moteur_avec_le_fichier() -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        engine.execute("CHARGES = {}; function __WOW_LOAD_FILE__(f) table.insert(CHARGES, f) end").unwrap();
        let lua = Compilateur::compiler(XML, "Exemple.xml").expect("compilation");
        engine.lua.load(&lua).set_name("Exemple.xml.lua").exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        engine
    }

    #[test]
    fn le_lua_produit_construit_cadres_regions_gabarits_et_polices() {
        let engine = moteur_avec_le_fichier();
        let charges: Vec<String> = engine.eval("CHARGES").unwrap();
        assert_eq!(charges, vec!["Exemple.lua".to_string()]);
        let rapport: String = engine
            .eval(
                r#"(function()
                local f = ExempleCadre
                if not f then return "cadre absent" end
                if f:IsShown() then return "le cadre devrait etre cache" end
                if EXEMPLE_CHARGE ~= "ExempleCadre" then return "OnLoad non appele : " .. tostring(EXEMPLE_CHARGE) end
                if EXEMPLE_MONTRE then return "OnShow appele sur un cadre cache" end
                if f:GetFrameStrata() ~= "HIGH" then return "strata " .. tostring(f:GetFrameStrata()) end
                if f.rayon ~= 42 or f.etiquette ~= "bonjour" then return "KeyValues" end
                local w, h = f:GetWidth(), f:GetHeight()
                if w ~= 300 or h ~= 200 then return "taille " .. w .. "x" .. h end
                if not ExempleCadreTitre or ExempleCadreTitre:GetText() ~= "Titre du cadre" then return "titre" end
                local fichier, taille = ExempleCadreTitre:GetFont()
                if taille ~= 14 then return "police du titre : " .. tostring(taille) end
                local ok = ExempleCadreOk
                if not ok then return "bouton absent" end
                if ok:GetID() ~= 7 then return "id " .. tostring(ok:GetID()) end
                if ok:GetWidth() ~= 100 then return "largeur du gabarit " .. ok:GetWidth() end
                if not ok.icone or ok.icone:GetWidth() ~= 16 then return "icone du gabarit (parentKey + gabarit de texture)" end
                if not ExempleCadreOkIcone then return "nom $parent de la texture" end
                if ok.charge ~= 1 then return "OnLoad du gabarit appele " .. tostring(ok.charge) .. " fois" end
                if not ok.appende then return "OnLoad inherit=append" end
                if not ExempleCadreOkNormalTexture then return "NormalTexture nommee" end
                if ok:GetFontString() == nil then return "ButtonText" end
                if ok:GetFontString():GetText() ~= "OKAY" then return "texte du bouton : " .. tostring(ok:GetFontString():GetText()) end
                if not ExempleCadreSaisie then return "EditBox" end
                if not ExempleCadreDefilement or ExempleCadreDefilement:GetScrollChild() ~= ExempleCadreDefilementEnfant then return "ScrollChild" end
                local p = ExempleFont
                if not p then return "objet de police" end
                local pf, ph, pd = p:GetFont()
                if ph ~= 14 or pd ~= "OUTLINE" then return "police " .. tostring(ph) .. " " .. tostring(pd) end
                f:Show()
                if not EXEMPLE_MONTRE and f:GetScript("OnShow") then f:GetScript("OnShow")(f) end
                if not EXEMPLE_MONTRE then return "OnShow" end
                f:GetScript("OnEvent")(f, "PLAYER_LOGIN")
                if EXEMPLE_EVENEMENT ~= "PLAYER_LOGIN" then return "OnEvent" end
                return "ok"
            end)()"#,
            )
            .unwrap();
        assert_eq!(rapport, "ok");
    }

    #[test]
    fn un_gabarit_compile_sert_a_un_cadre_cree_plus_tard_en_lua() {
        let engine = moteur_avec_le_fichier();
        let rapport: String = engine
            .eval(
                r#"(function()
                local b = CreateFrame("Button", "Tardif", UIParent, "ExempleBoutonTemplate")
                if b:GetWidth() ~= 100 then return "taille" end
                if b.charge ~= 1 then return "OnLoad du gabarit : " .. tostring(b.charge) end
                if not TardifIcone then return "region $parent du gabarit" end
                return "ok"
            end)()"#,
            )
            .unwrap();
        assert_eq!(rapport, "ok");
    }

    /// TSK-1122 : un cadre `hidden="true"` ne declenche pas son OnHide au chargement (GameMenuFrame,
    /// StaticPopup... : leur OnHide appelait des fonctions pas encore definies).
    #[test]
    fn tsk1122_un_questpoiframe_devient_un_cadre() {
        let lua = Compilateur::compiler(r#"<Ui><Frame name="M"><Frames><QuestPOIFrame name="$parentBlob"/></Frames></Frame></Ui>"#, "t.xml").unwrap();
        assert!(lua.contains(r#"CreateFrame("QuestPOIFrame", "$parentBlob""#), "{lua}");
    }

    #[test]
    fn tsk1122_un_cadre_cache_ne_declenche_pas_son_onhide_au_chargement() {
        let xml = r#"<Ui><Frame name="Cache" hidden="true"><Scripts><OnHide>CACHES = (CACHES or 0) + 1</OnHide></Scripts>
          <Frames><Frame name="$parentFils" hidden="true"><Scripts><OnHide>CACHES = (CACHES or 0) + 10</OnHide></Scripts></Frame></Frames>
          </Frame></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let (caches, visible): (i64, bool) = engine.eval("CACHES or 0, Cache:IsShown()").unwrap();
        assert_eq!((caches, visible), (0, false), "{lua}");
    }

    /// TSK-1122 : l'OnShow d'un enfant visible d'un cadre cache (SpellButton1 du grimoire) tournait
    /// au chargement, avant les fichiers qui definissent ses fonctions.
    #[test]
    fn tsk1122_aucun_onshow_au_chargement() {
        let xml = r#"<Ui><Frame name="Livre" hidden="true"><Frames><Frame name="$parentBouton"><Scripts><OnShow>MONTRES = (MONTRES or 0) + 1</OnShow></Scripts></Frame></Frames></Frame>
          <Frame name="Visible"><Scripts><OnShow>MONTRES = (MONTRES or 0) + 10</OnShow></Scripts></Frame></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let montres: i64 = engine.eval("MONTRES or 0").unwrap();
        assert_eq!(montres, 0, "{lua}");
    }

    /// TSK-1122 : un OnLoad en echec au chargement (ShapeshiftBar_OnLoad : `FCF_DockUpdate` defini plus tard)
    /// est rejoue par l'hote ; sans cela ses `RegisterEvent` ne passaient jamais (discussion jamais remontee).
    /// TSK-1011 : l'`id` du cadre est pose avant son gabarit, comme dans le client : l'OnLoad d'un
    /// enfant du gabarit lit deja `GetParent():GetID()` (familier de `PartyMemberFrameN`, qui visait
    /// `PartyMemberFrame0PetFrameName` et echouait).
    #[test]
    fn tsk1011_l_id_est_pose_avant_les_enfants_du_gabarit() {
        let xml = r#"<Ui><Button name="Membre" virtual="true"><Frames><Button name="$parentFamilier">
            <Scripts><OnLoad>VU = self:GetParent():GetID()</OnLoad></Scripts></Button></Frames></Button>
          <Button name="Groupe2" inherits="Membre" id="2"/></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let vu: i64 = engine.eval("VU or -1").unwrap();
        assert_eq!(vu, 2, "{lua}");
    }

    /// TSK-1030 : un cadre racine sans `parent` n'a pas de parent, comme dans le client. Rattachee a
    /// UIParent, la carte du monde (panneau plein ecran qui cache UIParent) se croyait cachee : son
    /// OnUpdate ne tournait pas et « BLAH! » restait affiche.
    #[test]
    fn tsk1030_un_cadre_racine_sans_parent_n_en_a_pas() {
        let xml = r#"<Ui><Frame name="Carte"/><Frame name="Barre" parent="UIParent"/></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let r: String = engine.eval("tostring(Carte:GetParent()) .. ' ' .. tostring(Barre:GetParent() == UIParent)").unwrap();
        assert_eq!(r, "nil true", "{lua}");
    }

    /// TSK-1030 : l'enfant de defilement est le cadre de <ScrollChild>, pas le dernier cadre cree sous lui
    /// (arbre des talents : PlayerTalentFrameArrowFrame devenait l'enfant, l'arbre debordait du cadre).
    #[test]
    fn tsk1030_l_enfant_de_defilement_est_le_cadre_declare() {
        let xml = r#"<Ui><ScrollFrame name="Defil"><ScrollChild><Frame name="$parentEnfant">
            <Frames><Frame name="$parentFleches"/></Frames></Frame></ScrollChild></ScrollFrame></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let r: String = engine.eval("(function() local c = Defil:GetScrollChild() return c and (c:GetName() or \"?\") or \"nil\" end)()").unwrap();
        assert_eq!(r, "DefilEnfant", "{lua}");
    }

    /// TSK-1117 : un <Include> sans chargeur ne fait pas echouer le fichier (tests qui chargent fichier
    /// par fichier) ; avec chargeur, il est appele.
    #[test]
    fn tsk1117_un_include_sans_chargeur_est_saute() {
        let xml = r#"<Ui><Include file="Autre.xml"/><Frame name="Apres"/></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "Interface\\FrameXML\\t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        assert!(engine.eval::<bool>("Apres ~= nil").unwrap(), "{lua}");
    }

    /// TSK-1030 : une police herite l'alignement de sa police mere (GameFontNormalLeftBottom de
    /// GameFontNormalLeft : les categories des hauts faits etaient centrees).
    #[test]
    fn tsk1030_une_police_herite_l_alignement() {
        let xml = r#"<Ui><Font name="Mere" font="Fonts\\FRIZQT__.TTF" justifyH="LEFT"><FontHeight><AbsValue val="12"/></FontHeight></Font>
            <Font name="Fille" inherits="Mere" justifyV="BOTTOM"/></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let r: String = engine.eval("tostring(Fille:GetJustifyH()) .. ' ' .. tostring(Fille:GetJustifyV())").unwrap();
        assert_eq!(r, "LEFT BOTTOM", "{lua}");
    }

    #[test]
    fn tsk1122_un_onload_en_echec_est_rejoue() {
        let xml = r#"<Ui><Frame name="Barre"><Scripts><OnLoad>PasEncoreLa() INSCRIT = true</OnLoad></Scripts></Frame></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        engine.execute("function PasEncoreLa() end").unwrap();
        let rejoues: i64 = engine.eval("__framexml_rejouer_les_onload()").unwrap();
        let inscrit: bool = engine.eval("INSCRIT == true").unwrap();
        assert_eq!((rejoues, inscrit), (1, true), "{lua}");
    }

    /// TSK-1122 : `function="X"` lie la globale au chargement : definie plus tard (TotemFrame_Update pour
    /// l'OnHide de PetFrame), elle n'est pas appelee ; definie avant, elle l'est.
    #[test]
    fn tsk1122_function_est_liee_au_chargement() {
        let xml = r#"<Ui><Frame name="Avant"><Scripts><OnHide function="DejaLa"/></Scripts></Frame>
          <Frame name="Apres"><Scripts><OnHide function="PlusTard"/><OnShow function="PlusTard" inherit="append"/></Scripts></Frame></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        engine.execute("function DejaLa() APPELS = (APPELS or 0) + 1 end").unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        engine.execute("function PlusTard() APPELS = (APPELS or 0) + 10 end; Avant:Hide(); Apres:Hide(); Apres:Show()").unwrap();
        let appels: i64 = engine.eval("APPELS or 0").unwrap();
        assert_eq!(appels, 1, "{lua}");
    }

    #[test]
    fn les_inclusions_les_scripts_et_les_valeurs_typees_sont_rendus() {
        let xml = r#"<Ui><Include file="Autre.xml"/><Script>INLINE = 1</Script>
          <Frame name="F"><Attributes><Attribute name="type" value="spell"/><Attribute name="n" type="number" value="3"/></Attributes>
          <Frames><Frame name="$parentG" parentKey="g" setAllPoints="true"/></Frames></Frame></Ui>"#;
        let engine = LuaEngine::new().unwrap();
        engine.execute("CHARGES = {}; function __WOW_LOAD_FILE__(f) table.insert(CHARGES, f) end").unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let (inline, n, g): (i64, i64, bool) = engine.eval("INLINE, F:GetAttribute('n'), F.g == FG").unwrap();
        assert_eq!((inline, n, g), (1, 3, true));
        let charges: Vec<String> = engine.eval("CHARGES").unwrap();
        assert_eq!(charges, vec!["Autre.xml".to_string()]);
        assert!(Compilateur::compiler("<pas du xml", "x").is_err());
        assert_eq!(inventaire(xml).unwrap().get("$parentG").map(String::as_str), Some("Frame"));
    }
}

#[cfg(test)]
mod tsk1009_chemins_des_scripts {
    use super::*;

    #[test]
    fn un_script_relatif_de_l_interface_garde_son_dossier() {
        assert_eq!(chemin_dans_l_interface("Interface\\AddOns\\Blizzard_Calendar\\Blizzard_Calendar.xml", "Blizzard_Calendar.lua"), "Interface/AddOns/Blizzard_Calendar/Blizzard_Calendar.lua");
        assert_eq!(chemin_dans_l_interface("Interface\\FrameXML\\UIParent.xml", "UIParent.lua"), "Interface/FrameXML/UIParent.lua");
        assert_eq!(chemin_dans_l_interface("E:/x/Interface/GlueXML/GlueParent.xml", "Sub\\A.xml"), "Interface/GlueXML/Sub/A.xml");
        assert_eq!(chemin_dans_l_interface("Interface\\FrameXML\\A.xml", "Interface\\FrameXML\\B.lua"), "Interface/FrameXML/B.lua", "deja complet");
        assert_eq!(chemin_dans_l_interface("C:/jeu/Interface/AddOns/MonAddon/MonAddon.xml", "MonAddon.lua"), "MonAddon.lua", "addon tiers : inchange");
        assert_eq!(chemin_dans_l_interface("ailleurs/A.xml", "A.lua"), "A.lua");
        let lua = Compilateur::compiler(r#"<Ui><Script file="Blizzard_Calendar.lua"/></Ui>"#, "Interface\\AddOns\\Blizzard_Calendar\\Blizzard_Calendar.xml").unwrap();
        assert!(lua.contains("__WOW_LOAD_FILE__(\"Interface/AddOns/Blizzard_Calendar/Blizzard_Calendar.lua\")"), "{lua}");
    }

    /// TSK-1281 : le compilateur 3.3.5 ignore les attributs modernes : sortie identique avec ou sans eux.
    #[test]
    fn tsk1281_le_compilateur_3_3_5_ignore_les_attributs_modernes() {
        let moderne = r#"<Ui><Frame name="A" mixin="M" parentArray="T"><Layers><Layer><Texture parentKey="x" atlas="a" useAtlasSize="true" parentArray="T"/><MaskTexture parentKey="m"/></Layer></Layers><Frames><EventFrame parentKey="e"/></Frames></Frame><Button name="I" intrinsic="true"/></Ui>"#;
        let nu = r#"<Ui><Frame name="A"><Layers><Layer><Texture parentKey="x"/></Layer></Layers></Frame><Button name="I"/></Ui>"#;
        let sans_entete = |l: String| l.split_once('\n').unwrap().1.to_string();
        let a = sans_entete(Compilateur::compiler(moderne, "x.xml").unwrap());
        let b = sans_entete(Compilateur::compiler(nu, "x.xml").unwrap());
        assert_eq!(a, b);
        assert!(!a.contains("__wow_mixins") && !a.contains("SetAtlas") && !a.contains("EventFrame"));
    }

    /// Diagnostic : `QUEST3D_COMPILER_XML=<xml>;<sortie>` ecrit le Lua compile (mode moderne).
    #[test]
    fn compiler_un_xml_pour_lecture() {
        let Ok(v) = std::env::var("QUEST3D_COMPILER_XML") else { return };
        let (e, s) = v.split_once(';').unwrap();
        std::fs::write(s, Compilateur::compiler_moderne(&std::fs::read_to_string(e).unwrap(), e).unwrap()).unwrap();
    }

    /// TSK-1284 : deux blocs `<Frames>` dans le meme element donnent tous leurs enfants.
    #[test]
    fn deux_blocs_frames_donnent_tous_leurs_enfants() {
        let xml = r#"<Ui><Frame name="Double" parent="UIParent"><Frames><Frame parentKey="A"/></Frames><Frames><Frame parentKey="B"/></Frames></Frame></Ui>"#;
        let moteur = crate::LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        moteur.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let ok: bool = moteur.lua.load("return Double.A ~= nil and Double.B ~= nil").eval().unwrap();
        assert!(ok);
    }

    /// TSK-1300 : une `KeyValue` globale a chemin pointe (`Enum.TransmogType.Appearance`) donne la valeur, pas nil.
    #[test]
    fn une_keyvalue_globale_suit_un_chemin_pointe() {
        let xml = r#"<Ui><Frame name="Case" parent="UIParent"><KeyValues><KeyValue key="genre" value="Enum.Essai.Valeur" type="global"/><KeyValue key="simple" value="ESSAI_SIMPLE" type="global"/></KeyValues></Frame></Ui>"#;
        let moteur = crate::LuaEngine::new().unwrap();
        moteur.lua.load("Enum = Enum or {} Enum.Essai = { Valeur = 7 } ESSAI_SIMPLE = 3").exec().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        moteur.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let (g, s): (i64, i64) = moteur.lua.load("return Case.genre, Case.simple").eval().unwrap();
        assert_eq!((g, s), (7, 3));
    }

    /// TSK-1298 : le `parentKey` d'un gabarit virtuel est pose sur le parent de chaque cadre qui en herite.
    #[test]
    fn le_parentkey_d_un_gabarit_vaut_pour_ses_instances() {
        let xml = r#"<Ui><Slider name="Barre" parentKey="scrollBar" virtual="true"/>
            <ScrollFrame name="Defil" parent="UIParent"><Frames><Slider name="$parentScrollBar" inherits="Barre"/></Frames></ScrollFrame></Ui>"#;
        let moteur = crate::LuaEngine::new().unwrap();
        let lua = Compilateur::compiler(xml, "t.xml").unwrap();
        moteur.lua.load(&lua).exec().unwrap_or_else(|e| panic!("{e}\n{lua}"));
        let ok: bool = moteur.lua.load("return Defil.scrollBar ~= nil and Defil.scrollBar == DefilScrollBar").eval().unwrap();
        assert!(ok, "Defil.scrollBar doit etre la barre heritee du gabarit");
    }

    /// TSK-1281 : mixins (herites, cumules, avant les KeyValues et l'OnLoad), parentArray, atlas, intrinseques,
    /// types modernes ; prototype des types non pollue par un mixin.
    #[cfg(feature = "cata")]
    #[test]
    fn tsk1281_mixins_parentarray_intrinseques_en_mode_moderne() {
        let engine = crate::LuaEngine::new().unwrap();
        crate::interface_moderne::preparer(&engine.lua).unwrap();
        engine.lua.load(r#"
            BaseMixin = { Nom = function() return "base" end, Commun = function() return "base" end, x = 1 }
            DeriveMixin = { Commun = function() return "derive" end, OnLoad = function(self) self.charge = self:Nom() .. "+" .. self:Commun() end }
            BoutonMixin = { OnLoad = function(self) self.bouton = true end }
        "#).exec().unwrap();
        let gabarits = r#"<Ui>
          <Frame name="BaseTemplate" mixin="BaseMixin" virtual="true"/>
          <Frame name="DeriveTemplate" inherits="BaseTemplate" mixin="DeriveMixin" virtual="true">
            <Scripts><OnLoad method="OnLoad"/></Scripts>
          </Frame>
          <Button name="MonBouton" mixin="BoutonMixin" intrinsic="true"><Scripts><OnLoad method="OnLoad"/></Scripts></Button>
        </Ui>"#;
        let cadres = r#"<Ui>
          <Frame name="Cadre" inherits="DeriveTemplate">
            <KeyValues><KeyValue key="x" value="2" type="number"/></KeyValues>
            <Layers><Layer>
              <Texture parentArray="Liste" atlas="ui-atlas" useAtlasSize="true"/>
              <FontString parentArray="Liste"/>
            </Layer></Layers>
            <Frames>
              <Frame parentArray="Liste"/>
              <MonBouton parentKey="b"><Scripts><OnLoad>self.propre = self.bouton</OnLoad></Scripts></MonBouton>
              <EventFrame parentKey="ev"/>
            </Frames>
          </Frame>
        </Ui>"#;
        for (xml, nom) in [(gabarits, "g.xml"), (cadres, "c.xml")] {
            let lua = Compilateur::compiler_moderne(xml, nom).unwrap();
            engine.lua.load(&lua).set_name(nom).exec().unwrap();
        }
        let (charge, x, n, bouton, type_b, ev, global, echecs): (String, i64, i64, bool, String, String, bool, i64) = engine
            .eval(r#"return Cadre.charge, Cadre.x, #Cadre.Liste, Cadre.b.bouton == true and Cadre.b.propre == true, Cadre.b:GetObjectType(), Cadre.ev:GetObjectType(), _G.MonBouton ~= nil, #__framexml_onload_echecs"#)
            .unwrap();
        assert_eq!(charge, "base+derive", "mixin herite puis derive, avant l'OnLoad");
        assert_eq!(x, 2, "les KeyValues passent apres le mixin");
        assert_eq!(n, 3, "parentArray : texture, texte, cadre");
        assert!(bouton && type_b == "Button" && ev == "Frame" && !global, "intrinseque : {type_b} {ev} {global}");
        assert_eq!(echecs, 0);
        // CreateFrame du Lua avec un type intrinseque, et prototype non pollue.
        let (lua_b, pollue): (bool, bool) = engine.eval(r#"local b = CreateFrame("MonBouton") ; return b.bouton == true, CreateFrame("Frame").Commun ~= nil"#).unwrap();
        assert!(lua_b && !pollue);
        // TSK-1295 : le parent declare par un gabarit vaut pour le cadre racine qui en herite (TargetFrame).
        let lua = Compilateur::compiler_moderne(r#"<Ui><Frame name="AvecParentTemplate" parent="UIParent" virtual="true"/><Frame name="Herite" inherits="AvecParentTemplate"/></Ui>"#, "p.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap();
        let bon: bool = engine.eval("return Herite:GetParent() == UIParent").unwrap();
        assert!(bon, "parent herite du gabarit");
        // TSK-1283 : un cadre anonyme se retrouve par son nom (focus clavier de l'hote).
        let retrouve: bool = engine.eval(r#"local f = CreateFrame("EditBox") ; return _G[f:GetName()] == f and rawget(_G, f:GetName()) == nil"#).unwrap();
        assert!(retrouve);
        // Un mixin absent est note, pas une erreur.
        let lua = Compilateur::compiler_moderne(r#"<Ui><Frame name="Seul" mixin="AbsentMixin"/></Ui>"#, "a.xml").unwrap();
        engine.lua.load(&lua).exec().unwrap();
        let absent: String = engine.eval("return __framexml_mixins_absents[1]").unwrap();
        assert_eq!(absent, "AbsentMixin");
    }
}

#[cfg(test)]
mod tsk1343_cle_relative {
    /// `relativeKey="$parent.Level"` ancre sur la cle `Level` du parent, meme declaree apres.
    #[test]
    fn une_cle_relative_suit_le_chemin_depuis_la_region() {
        let lua = super::Compilateur::compiler_moderne(r#"<Ui><Button name="LigneT" virtual="true"><Size x="140" y="20"/><Layers><Layer level="ARTWORK"><Texture parentKey="Avant"><Size x="8" y="8"/><Anchors><Anchor point="LEFT" relativeKey="$parent.Level" relativePoint="RIGHT"/></Anchors></Texture><FontString parentKey="Level"><Size x="40" y="0"/><Anchors><Anchor point="LEFT" x="4"/></Anchors></FontString><Texture parentKey="Class"><Size x="16" y="16"/><Anchors><Anchor point="LEFT" relativeKey="$parent.Level" relativePoint="RIGHT" x="8"/></Anchors></Texture></Layer></Layers></Button></Ui>"#, "p.xml").unwrap();
        assert!(lua.contains(r#"__wow_ancre_cle(texture3, "LEFT", "$parent.Level", "RIGHT", 8, 0)"#) || lua.contains("__wow_ancre_cle("), "{lua}");
        let e = crate::LuaEngine::new().unwrap();
        e.lua.load(&lua).exec().unwrap();
        let (classe, avant): (bool, bool) = e.lua.load(r#"local f = CreateFrame("Button", "LigneEssai", UIParent, "LigneT")
            local function rel(r) local _, c = r:GetPoint(1) return c end
            local cible = f.Level.__name
            return cible ~= nil and rel(f.Class) == cible, cible ~= nil and rel(f.Avant) == cible"#).eval().unwrap();
        assert!(classe, "Class ancre sur Level");
        assert!(avant, "une cible declaree plus loin est resolue a la fin du gabarit");
    }

    /// TSK-1356 : `CommunitiesGuildRewardsButtonTemplate` : le nom s'ancre a gauche du cadre d'argent enfant
    /// (`$parentMoneyFrame`, `parentKey="Money"`), dans une ligne anonyme creee par `CreateFrame`.
    #[test]
    fn tsk1356_le_nom_s_arrete_au_cadre_d_argent() {
        let lua = super::Compilateur::compiler_moderne(r#"<Ui><Button name="PieceT" virtual="true"><Size x="32" y="13"/></Button><Frame name="ArgentT" virtual="true"><Size><AbsDimension x="128" y="13"/></Size><Frames><Button name="$parentGoldButton" inherits="PieceT"/><Button name="$parentSilverButton" inherits="PieceT"/><Button name="$parentCopperButton" inherits="PieceT"/><Frame name="$parentErreur" inherits="PieceT"/></Frames></Frame><Button name="LigneRecompenseT" virtual="true"><Size x="289" y="47"/><Frames><Frame name="$parentMoneyFrame" parentKey="Money" inherits="ArgentT"><Anchors><Anchor point="TOPRIGHT" x="5" y="-7"/></Anchors></Frame></Frames><Layers><Layer level="ARTWORK"><Texture parentKey="Icon"><Size x="36" y="36"/><Anchors><Anchor point="TOPLEFT" x="6" y="-6"/></Anchors></Texture><FontString parentKey="Name" inherits="GameFontNormal" justifyH="LEFT"><Size x="0" y="12"/><Anchors><Anchor point="TOPLEFT" x="48" y="-7"/><Anchor point="RIGHT" relativeKey="$parent.Money" relativePoint="LEFT" x="-2" y="0"/></Anchors></FontString></Layer></Layers></Button></Ui>"#, "r.xml").unwrap();
        let e = crate::LuaEngine::new().unwrap();
        e.lua.load(&lua).exec().unwrap();
        let (cible, argent, droite, gauche_argent): (String, String, f32, f32) = e.lua.load(r#"
            local h = CreateFrame("Frame", "HoteRecompense", UIParent) h:SetSize(400, 300) h:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 100, -100)
            local b = CreateFrame("Button", nil, h, "LigneRecompenseT") b:SetPoint("TOPLEFT", h, "TOPLEFT", 0, 0)
            b.Money:SetWidth(61)
            local _, r = b.Name:GetPoint(2)
            return tostring(type(r) == "table" and r.__name or r), tostring(b.Money.__name), b.Name:GetRight(), b.Money:GetLeft()"#).eval().unwrap();
        assert_eq!(cible, argent, "ancre RIGHT du nom : {cible}, cadre d'argent : {argent}");
        assert!((droite - (gauche_argent - 2.0)).abs() < 0.5, "nom {droite}, argent {gauche_argent}");
    }

    /// TSK-1388 : deux ancres opposees l'emportent sur la taille declaree (`MinimalScrollBar` : 560 declares, 325 par
    /// ses ancres) ; sinon le curseur de la barre debordait sous le cadre.
    #[test]
    fn tsk1388_deux_ancres_opposees_imposent_la_hauteur() {
        let e = crate::LuaEngine::new().unwrap();
        let (h, l, h_seule): (f32, f32, f32) = e.lua.load(r#"
            local p = CreateFrame("Frame", "Parent1388", UIParent) p:SetSize(270, 333) p:SetPoint("BOTTOMLEFT", UIParent, "BOTTOMLEFT", 200, 250)
            local b = CreateFrame("Frame", nil, p) b:SetSize(8, 560)
            b:SetPoint("TOPLEFT", p, "TOPRIGHT", -2, -7) b:SetPoint("BOTTOMLEFT", p, "BOTTOMRIGHT", -8, 1)
            local seule = CreateFrame("Frame", nil, p) seule:SetSize(8, 560) seule:SetPoint("TOPLEFT", p, "TOPRIGHT")
            return b:GetHeight(), b:GetWidth(), seule:GetHeight()"#).eval().unwrap();
        assert!((h - 325.0).abs() < 0.5, "hauteur {h}");
        assert!((l - 8.0).abs() < 0.5, "largeur declaree gardee (une seule ancre horizontale) : {l}");
        assert!((h_seule - 560.0).abs() < 0.5, "une seule ancre : taille declaree {h_seule}");
    }

    /// TSK-1354 : `WowStyle1DropdownTemplate` (`Blizzard_Menu`) : le texte ancre `TOPRIGHT` sur la fleche soeur.
    #[test]
    fn tsk1354_le_texte_du_menu_s_ancre_sur_la_fleche() {
        let lua = super::Compilateur::compiler_moderne(r#"<Ui><DropdownButton name="MenuT" virtual="true"><Size x="60" y="24"/><Layers><Layer level="BACKGROUND"><Texture parentKey="Background" atlas="common-dropdown-classic-textholder" useAtlasSize="true"><Anchors><Anchor point="TOPLEFT" x="-9" y="8"/><Anchor point="BOTTOMRIGHT" x="8" y="-9"/></Anchors></Texture></Layer><Layer level="OVERLAY"><Texture parentKey="Arrow" atlas="common-dropdown-classic-a-buttonDown" useAtlasSize="true"><Anchors><Anchor point="RIGHT" relativePoint="RIGHT" x="-1" y="0"/></Anchors></Texture><FontString parentKey="Text" inherits="GameFontHighlight" wordwrap="false" justifyH="LEFT"><Size x="0" y="10"/><Anchors><Anchor point="TOPRIGHT" relativeKey="$parent.Arrow" relativePoint="LEFT"/><Anchor point="TOPLEFT" x="9" y="-7"/></Anchors></FontString></Layer></Layers></DropdownButton><Frame name="HoteMenu"><Frames><DropdownButton parentKey="Menu" inherits="MenuT"><Size x="150" y="24"/></DropdownButton></Frames></Frame></Ui>"#, "m.xml").unwrap();
        let e = crate::LuaEngine::new().unwrap();
        e.lua.load(&lua).exec().unwrap();
        let (a, b, c): (String, String, String) = e.lua.load(r#"
            local function cible(d)
                local t = {}
                for i = 1, d.Text:GetNumPoints() do local p, r, rp = d.Text:GetPoint(i) local n = type(r) == "table" and r.__name or r
                    t[#t + 1] = p .. ">" .. ((n == d.Arrow.__name and "Arrow") or (n == d.__name and "parent") or tostring(n)) .. ":" .. tostring(rp) end
                return table.concat(t, " ")
            end
            local d = CreateFrame("DropdownButton", nil, UIParent, "MenuT")
            return cible(d), cible(HoteMenu.Menu), tostring(d.Arrow and (d.Arrow.__name or "sans nom"))"#).eval().unwrap();
        assert!(a.contains("TOPRIGHT>Arrow:LEFT"), "CreateFrame : {a} (fleche {c})");
        assert!(b.contains("TOPRIGHT>Arrow:LEFT"), "cadre du XML : {b}");
        // `GetRight` sans mise en page de l'hote : estimation depuis les ancres, la fleche anonyme comprise (elle se
        // rabattait sur le parent : largeur negative, diagnostic trompeur de TSK-1348).
        let (droite_texte, gauche_fleche): (f32, f32) = e.lua.load(r#"
            local h = CreateFrame("Frame", "Hote1354b", UIParent) h:SetSize(400, 100) h:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 100, -100)
            local d = CreateFrame("DropdownButton", nil, h, "MenuT") d:SetSize(200, 24) d:SetPoint("TOPLEFT", h, "TOPLEFT", 0, 0)
            d.Arrow:SetSize(23, 22)
            return d.Text:GetRight(), d.Arrow:GetLeft()"#).eval().unwrap();
        assert!((droite_texte - gauche_fleche).abs() < 0.5, "texte {droite_texte}, fleche {gauche_fleche}");
    }
}
