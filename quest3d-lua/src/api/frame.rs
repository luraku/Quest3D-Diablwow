//! Bindings de l'API Blizzard Frame et UI Widget (CreateFrame, UIParent, SetScript, RegisterEvent, Texture, FontString)
//! Conforme aux spécifications WoW 3.3.5a pour DEC-028 / TSK-516.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::events::EventDispatcher;

/// Nom d'identite d'un widget (TSK-583).
///
/// Le FrameXML ecrit dans `frame.name` comme dans n'importe quel champ libre :
/// `UnitFrame_Initialize` y range le `FontString` du nom de l'unite. L'identite
/// du cadre vit donc dans `__name`, que rien de Lua ne touche ; `name` reste
/// lisible et inscriptible par les scripts, comme dans le client.
pub fn nom_de_widget(t: &LuaTable) -> Option<String> {
    t.get::<Option<String>>("__name")
        .ok()
        .flatten()
        .or_else(|| t.get::<Option<String>>("name").ok().flatten())
}

/// Appelle le script `nom` du cadre s'il en a un, avec un argument.
fn appeler_script(this: &LuaTable, nom: &str, valeur: f32) -> LuaResult<()> {
    if let Some(scripts) = this.get::<Option<LuaTable>>("__scripts")? {
        if let Some(f) = scripts.get::<Option<LuaFunction>>(nom)? {
            f.call::<()>((this.clone(), valeur))?;
        }
    }
    Ok(())
}

/// Rattache `this` a `parent` : il quitte la liste `liste` (`__children` pour
/// un cadre, `__regions` pour une texture ou un texte) de son ancien parent et
/// rejoint celle du nouveau. L'export vers l'arene ne parcourt que ces listes ;
/// un objet seulement marque d'un nouveau `parent` n'y apparait plus nulle part.
fn changer_de_parent(lua: &Lua, this: &LuaTable, parent: Option<LuaTable>, liste: &str) -> LuaResult<()> {
    if let Some(ancien) = this.get::<Option<LuaTable>>("__parent")? {
        if let Ok(membres) = ancien.get::<LuaTable>(liste) {
            let garder: Vec<LuaTable> = membres
                .sequence_values::<LuaTable>()
                .filter_map(Result::ok)
                .filter(|e| e.to_pointer() != this.to_pointer())
                .collect();
            let neuf = lua.create_table()?;
            for (i, e) in garder.into_iter().enumerate() {
                neuf.raw_set(i + 1, e)?;
            }
            ancien.set(liste, neuf)?;
        }
    }
    if let Some(ref p) = parent {
        if let Ok(membres) = p.get::<LuaTable>(liste) {
            let deja = membres
                .sequence_values::<LuaTable>()
                .filter_map(Result::ok)
                .any(|e| e.to_pointer() == this.to_pointer());
            if !deja {
                membres.raw_set(membres.raw_len() + 1, this.clone())?;
            }
        }
    }
    this.set("__parent", parent)
}

#[cfg(test)]
mod tsk656_set_parent {
    use crate::LuaEngine;

    /// Un cadre cree sans parent puis rattache doit figurer parmi les enfants
    /// de son nouveau parent, et plus parmi ceux de l'ancien.
    #[test]
    fn set_parent_deplace_le_cadre_dans_les_enfants() {
        let engine = LuaEngine::new().unwrap();
        let (dans_b, dans_a): (bool, bool) = engine
            .lua
            .load(
                r#"
                local a = CreateFrame("Frame", "ParentA")
                local c = CreateFrame("Frame", "Enfant", a)
                local b = CreateFrame("Frame", "ParentB")
                c:SetParent("ParentB")
                local function contient(p) for _, e in ipairs(p.__children) do if e == c then return true end end return false end
                return contient(b), contient(a)
            "#,
            )
            .eval()
            .unwrap();
        assert!(dans_b, "le nouveau parent doit connaitre l'enfant");
        assert!(!dans_a, "l'ancien parent doit l'oublier");
    }

    /// TSK-1344 : le second texte d'un meme cadre sous le meme nom global ne le prend pas au premier (gabarit) ;
    /// un texte d'un autre cadre, si.
    #[test]
    fn le_nom_global_d_un_texte_reste_au_premier_du_meme_cadre() {
        let engine = LuaEngine::new().unwrap();
        let (premier, autre): (bool, bool) = engine
            .lua
            .load(
                r#"
                local f = CreateFrame("Frame", "CadreTitre")
                local a = f:CreateFontString("$parentTitleText", "OVERLAY")
                f:CreateFontString("CadreTitreTitleText", "OVERLAY")
                local g = CreateFrame("Frame", "AutreCadre")
                local c = g:CreateFontString("CadreTitreTitleText2", "OVERLAY")
                g:CreateFontString("CadreTitreTitleText2", "OVERLAY")
                local h = CreateFrame("Frame", "TroisiemeCadre")
                local d = h:CreateFontString("CadreTitreTitleText2", "OVERLAY")
                return CadreTitreTitleText == a, CadreTitreTitleText2 == d
            "#,
            )
            .eval()
            .unwrap();
        assert!(premier, "le texte du gabarit garde le nom");
        assert!(autre, "un autre cadre peut reprendre le nom");
        let _ = autre;
    }

    /// TSK-544 : le degrade du texte de quete se termine a la fin du texte ;
    /// toujours vrai, il retenait les objectifs et le bouton « Accepter ».
    #[test]
    fn set_alpha_gradient_se_termine_a_la_fin_du_texte() {
        let engine = LuaEngine::new().unwrap();
        let (avant, apres): (bool, bool) = engine
            .lua
            .load(
                r#"
                local t = CreateFrame("Frame", "DegradeParent"):CreateFontString("DegradeTexte")
                t:SetText("Kobold")
                return t:SetAlphaGradient(5, 30), t:SetAlphaGradient(6, 30)
            "#,
            )
            .eval()
            .unwrap();
        assert!(avant, "encore un caractere a reveler");
        assert!(!apres, "texte entierement revele");
    }

    /// TSK-544 : la barre de defilement fait defiler sa fenetre, dans la
    /// plage posee par l'hote, et la fenetre annonce son defilement.
    #[test]
    fn la_barre_fait_defiler_sa_fenetre_dans_sa_plage() {
        let engine = LuaEngine::new().unwrap();
        let (defile, annonce, borne): (f32, f32, f32) = engine
            .lua
            .load(
                r#"
                local fenetre = CreateFrame("ScrollFrame", "DefilFenetre")
                fenetre.verticalScrollRange = 120
                local annonce = -1
                fenetre:SetScript("OnVerticalScroll", function(self, offset) annonce = offset end)
                local barre = CreateFrame("Slider", "DefilBarre", fenetre)
                barre:SetMinMaxValues(0, 120)
                barre:SetScript("OnValueChanged", function(self, value) self:GetParent():SetVerticalScroll(value) end)
                barre:SetValue(50)
                local defile = fenetre:GetVerticalScroll()
                fenetre:SetVerticalScroll(500)
                return defile, annonce, fenetre:GetVerticalScroll()
            "#,
            )
            .eval()
            .unwrap();
        assert_eq!(defile, 50.0);
        assert_eq!(annonce, 120.0, "OnVerticalScroll recoit le defilement borne");
        assert_eq!(borne, 120.0, "borne a la plage");
    }

    /// TSK-544 : un cadre rattache passe au-dessus de son nouveau parent,
    /// et sa descendance garde son ecart.
    #[test]
    fn set_parent_recale_le_niveau_du_sous_arbre() {
        let engine = LuaEngine::new().unwrap();
        let (cadre, enfant): (i32, i32) = engine
            .lua
            .load(
                r#"
                local haut = CreateFrame("Frame", "NiveauHaut")
                haut:SetFrameLevel(10)
                local bas = CreateFrame("Frame", "NiveauBas")
                local c = CreateFrame("Frame", "NiveauCadre", bas)
                local e = CreateFrame("Frame", "NiveauEnfant", c)
                c:SetParent(haut)
                return c:GetFrameLevel(), e:GetFrameLevel()
            "#,
            )
            .eval()
            .unwrap();
        assert_eq!(cadre, 11);
        assert_eq!(enfant, 12);
    }

    /// TSK-544 : `SetText` atteint la chaine designee par `SetFontString`,
    /// meme nommee autrement que `<bouton>Text`.
    #[test]
    fn le_texte_du_bouton_va_a_sa_chaine_designee() {
        let engine = LuaEngine::new().unwrap();
        let (lu, par_get): (String, bool) = engine
            .lua
            .load(
                r#"
                local b = CreateFrame("Button", "LigneJournal")
                local fs = b:CreateFontString("LigneJournalNormalText", "OVERLAY")
                b:SetFontString(fs)
                b:SetText("Kobold Camp Cleanup")
                return fs.text, b:GetFontString() == fs
            "#,
            )
            .eval()
            .unwrap();
        assert_eq!(lu, "Kobold Camp Cleanup");
        assert!(par_get);
    }

    /// TSK-544 : une region rattachee a un autre cadre (`QuestInfo_Display`)
    /// passe dans ses regions ; sinon l'export ne la dessine jamais.
    #[test]
    fn set_parent_deplace_la_region_dans_les_regions() {
        let engine = LuaEngine::new().unwrap();
        let (dans_b, dans_a, parent_b): (bool, bool, bool) = engine
            .lua
            .load(
                r#"
                local a = CreateFrame("Frame", "RegionParentA")
                local b = CreateFrame("Frame", "RegionParentB")
                local t = a:CreateFontString("RegionTexte", "BACKGROUND")
                local x = a:CreateTexture("RegionTexture", "ARTWORK")
                t:SetParent(b)
                x:SetParent(b)
                local function contient(p, r) for _, e in ipairs(p.__regions) do if e == r then return true end end return false end
                return contient(b, t) and contient(b, x), contient(a, t) or contient(a, x), t:GetParent() == b
            "#,
            )
            .eval()
            .unwrap();
        assert!(dans_b, "le nouveau parent doit porter les regions");
        assert!(!dans_a, "l'ancien parent doit les oublier");
        assert!(parent_b);
    }

    /// Un parent designe par son nom avant d'exister adopte l'enfant a sa
    /// naissance (ordre de chargement des fichiers JcJ).
    #[test]
    fn un_parent_ne_apres_l_enfant_l_adopte() {
        let engine = LuaEngine::new().unwrap();
        let ok: bool = engine
            .lua
            .load(
                r#"
                local c = CreateFrame("Frame", "EnfantPrecoce", "ParentTardif")
                local p = CreateFrame("Frame", "ParentTardif")
                local vu = false
                for _, e in ipairs(p.__children) do if e == c then vu = true end end
                return vu and c:GetParent() == p
            "#,
            )
            .eval()
            .unwrap();
        assert!(ok);
    }

    /// Le vrai cadre reprend les enfants rattaches a son bouche-trou : cas du
    /// `PVPParentFrame` pose par les barres d'action.
    #[test]
    fn le_vrai_cadre_reprend_les_enfants_du_bouche_trou() {
        let engine = LuaEngine::new().unwrap();
        let ok: bool = engine
            .lua
            .load(
                r#"
                local bt = CreateFrame("Frame", "Panneau")
                bt.__bouche_trou = true
                local c = CreateFrame("Frame", "Onglet", "Panneau")
                local vrai = CreateFrame("Frame", "Panneau")
                local vu = false
                for _, e in ipairs(vrai.__children) do if e == c then vu = true end end
                return vu and c:GetParent() == vrai
            "#,
            )
            .eval()
            .unwrap();
        assert!(ok);
    }
}

/// Nom de la globale incrementee a chaque `Show`/`Hide` effectif.
pub const GENERATION_AFFICHAGE: &str = "__generation_affichage";

/// TSK-656 : l'hote doit savoir qu'un cadre a change d'affichage pour le
/// redessiner. Surveiller les seules racines d'une famille manquait les
/// changements d'onglet (enfants montres ou caches) ; parcourir tous les
/// cadres a chaque image couterait des milliers de lectures. Un compteur
/// global suffit : l'hote compare, et ne reexporte que si ca a bouge.
pub(crate) fn marquer_affichage_change(lua: &Lua, cadre: &LuaTable) -> LuaResult<()> {
    let g = lua.globals();
    let n = g.get::<Option<i64>>(GENERATION_AFFICHAGE)?.unwrap_or(0);
    g.set(GENERATION_AFFICHAGE, n + 1)?;
    // TSK-1061 : les noms du cadre et de ses ancetres, pour que l'hote ne reexporte que les
    // familles touchees (avant, tout Show/Hide reexportait toutes les familles ouvertes).
    let changes = match g.get::<Option<LuaTable>>(RACINES_CHANGEES)? {
        Some(t) => t,
        None => {
            let t = lua.create_table()?;
            g.set(RACINES_CHANGEES, t.clone())?;
            t
        }
    };
    let mut courant = Some(cadre.clone());
    let mut profondeur = 0;
    while let Some(c) = courant {
        if let Some(nom) = nom_de_widget(&c) {
            changes.set(nom, true)?;
        }
        profondeur += 1;
        if profondeur > 64 {
            break;
        }
        courant = c.get::<Option<LuaTable>>("__parent")?;
    }
    Ok(())
}

/// TSK-1061 : table des noms de cadres (et de leurs ancetres) dont l'affichage a change depuis le
/// dernier passage de l'hote, qui la vide.
pub const RACINES_CHANGEES: &str = "__racines_affichage_changees";

/// TSK-1182 : prefixe du nom interne d'une region anonyme qui sert de cible d'ancre.
const REGION_ANONYME: &str = "AnonymousRegion_";

/// TSK-1182 : une region anonyme (`CreateFontString(nil, ...)`) visee par une ancre recoit un nom
/// interne : sans lui l'ancre perdait sa cible et retombait sur le parent (sous-titres de Spoken :
/// titre, point et libelle empiles au meme endroit).
fn resolve_target_name(val: &LuaValue) -> Option<String> {
    match val {
        LuaValue::String(s) => s.to_str().ok().map(|st| st.to_string()),
        LuaValue::Table(t) => match nom_de_widget(t) {
            Some(n) if n.is_empty() => {
                let nom = format!("{REGION_ANONYME}{:p}", t.to_pointer());
                t.set("__name", nom.as_str()).ok()?;
                Some(nom)
            }
            n => n,
        },
        _ => None,
    }
}

/// `GetName` d'une region : son nom interne d'ancrage reste invisible des scripts.
fn nom_public_de_region(t: &LuaTable) -> Option<String> {
    nom_de_widget(t).map(|n| if n.starts_with(REGION_ANONYME) { String::new() } else { n })
}


/// TSK-779 -- nom que `$parent` designe pour une region : celui du cadre
/// nomme le plus proche. Un cadre enfant anonyme du XML (`<Frame setAllPoints>`)
/// recoit un nom interne `AnonymousFrame_...` ; une texture `$parentMasterIcon`
/// posee dessus doit s'appeler `PartyMemberFrame1MasterIcon`, pas
/// `AnonymousFrame_0x...MasterIcon`.
/// TSK-936 suite : `$parent` dans un nom, quelle que soit sa casse (`$Parent` chez Details
/// Framework), remplace par le nom du parent.
pub fn remplacer_parent(nom: &str, parent: &str) -> String {
    let bas = nom.to_ascii_lowercase();
    let Some(i) = bas.find("$parent") else { return nom.to_string() };
    format!("{}{}{}", &nom[..i], parent, remplacer_parent(&nom[i + 7..], parent))
}

/// TSK-936 suite : le prototype d'un type de region (texture, texte) recoit les methodes du
/// premier objet cree, comme les cadres : Details Framework enumere
/// `getmetatable(objet).__index` pour envelopper chaque methode.
fn peupler_le_prototype(meta: &LuaTable, objet: &LuaTable) -> LuaResult<()> {
    if let Some(index) = meta.get::<Option<LuaTable>>("__index")? {
        if index.raw_get::<LuaValue>("__peuple")?.is_nil() {
            for paire in objet.clone().pairs::<LuaValue, LuaValue>() {
                let (cle, valeur) = paire?;
                if matches!(valeur, LuaValue::Function(_)) && index.raw_get::<LuaValue>(cle.clone())?.is_nil() {
                    index.raw_set(cle, valeur)?;
                }
            }
            index.raw_set("__peuple", true)?;
        }
    }
    Ok(())
}

/// TSK-936 suite : `CreateAnimationGroup` des cadres et des regions, tenu en Lua
/// (`__QUEST3D_CREATE_ANIMATION_GROUP__`, api/compat_addons.rs).
fn creer_un_groupe_d_animation(lua: &Lua) -> LuaResult<LuaFunction> {
    lua.create_function(|lua, (this, nom): (LuaTable, Option<String>)| {
        let creer: LuaFunction = lua.globals().get("__QUEST3D_CREATE_ANIMATION_GROUP__")?;
        creer.call::<LuaValue>((this, nom))
    })
}

/// TSK-936 suite : les drapeaux de `SetFont` ; Details passe `false` a la place d'une chaine.
fn drapeaux_de_police(valeur: Option<LuaValue>) -> String {
    match valeur {
        Some(LuaValue::String(s)) => s.to_str().map(|s| s.to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn nom_pour_parent(cadre: &LuaTable) -> String {
    let mut courant = cadre.clone();
    for _ in 0..16 {
        let nom = nom_de_widget(&courant).unwrap_or_default();
        if !nom.starts_with("AnonymousFrame_") {
            return nom;
        }
        match courant.get::<Option<LuaTable>>("__parent") {
            Ok(Some(p)) => courant = p,
            _ => return String::new(),
        }
    }
    String::new()
}

pub(crate) fn strip_color_codes_char_count(s: &str) -> usize {
    let mut count = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '|' {
            match chars.peek() {
                Some('c') | Some('C') => {
                    chars.next();
                    for _ in 0..8 {
                        if chars.peek().map(|ch| ch.is_ascii_hexdigit()).unwrap_or(false) {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                }
                Some('r') | Some('R') => {
                    chars.next();
                }
                // Meme regle que `quest3d_gui::strip_wow_escape_codes` (TSK-675) :
                // `|H` ouvre la cible d'un lien, `|h` seul ne retire que lui-meme.
                Some('H') => {
                    chars.next();
                    while let Some(inner) = chars.next() {
                        if inner == '|' && chars.peek() == Some(&'h') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('h') => {
                    chars.next();
                }
                Some('T') | Some('t') => {
                    chars.next();
                    while let Some(inner) = chars.next() {
                        if inner == '|' && chars.peek().map(|ch| *ch == 't' || *ch == 'T').unwrap_or(false) {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('|') => {
                    chars.next();
                    count += 1;
                }
                _ => {}
            }
        } else {
            count += 1;
        }
    }
    count
}


/// TSK-1354 : la cible d'une ancre donnee comme objet (`SetPoint(p, region, ...)`). `__points` garde son nom pour
/// l'arene ; la table sert a l'estimation de la geometrie (`GetLeft`...), une region anonyme n'etant pas dans `_G`.
fn cible_en_table(args: &LuaMultiValue) -> Option<LuaTable> {
    match args.iter().nth(2) {
        Some(LuaValue::Table(t)) => Some(t.clone()),
        _ => None,
    }
}

fn parse_set_point_args(args: LuaMultiValue) -> LuaResult<(LuaTable, String, Option<String>, String, f32, f32)> {
    let mut iter = args.into_iter();
    let this = match iter.next() {
        Some(LuaValue::Table(t)) => t,
        _ => return Err(LuaError::runtime("SetPoint: self must be a table")),
    };
    let point = match iter.next() {
        Some(LuaValue::String(s)) => s.to_str()?.to_string(),
        _ => return Err(LuaError::runtime("SetPoint: point must be a string")),
    };
    let a2 = iter.next();
    let a3 = iter.next();
    let a4 = iter.next();
    let a5 = iter.next();

    let (rel_to, rel_point, ox, oy) = match (a2, a3, a4, a5) {
        (Some(LuaValue::Number(x)), Some(LuaValue::Number(y)), _, _) => {
            (None, point.clone(), x as f32, y as f32)
        }
        (Some(LuaValue::Integer(x)), Some(LuaValue::Integer(y)), _, _) => {
            (None, point.clone(), x as f32, y as f32)
        }
        (Some(LuaValue::Integer(x)), Some(LuaValue::Number(y)), _, _) => {
            (None, point.clone(), x as f32, y as f32)
        }
        (Some(LuaValue::Number(x)), Some(LuaValue::Integer(y)), _, _) => {
            (None, point.clone(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::Number(x)), Some(LuaValue::Number(y)), _) => {
            let target_name = resolve_target_name(&target);
            (target_name, point.clone(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::Integer(x)), Some(LuaValue::Integer(y)), _) => {
            let target_name = resolve_target_name(&target);
            (target_name, point.clone(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::Number(x)), Some(LuaValue::Integer(y)), _) => {
            let target_name = resolve_target_name(&target);
            (target_name, point.clone(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::Integer(x)), Some(LuaValue::Number(y)), _) => {
            let target_name = resolve_target_name(&target);
            (target_name, point.clone(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::String(rp)), Some(LuaValue::Number(x)), Some(LuaValue::Number(y))) => {
            let target_name = resolve_target_name(&target);
            (target_name, rp.to_str()?.to_string(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::String(rp)), Some(LuaValue::Integer(x)), Some(LuaValue::Integer(y))) => {
            let target_name = resolve_target_name(&target);
            (target_name, rp.to_str()?.to_string(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::String(rp)), Some(LuaValue::Number(x)), Some(LuaValue::Integer(y))) => {
            let target_name = resolve_target_name(&target);
            (target_name, rp.to_str()?.to_string(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::String(rp)), Some(LuaValue::Integer(x)), Some(LuaValue::Number(y))) => {
            let target_name = resolve_target_name(&target);
            (target_name, rp.to_str()?.to_string(), x as f32, y as f32)
        }
        (Some(target), Some(LuaValue::String(rp)), None, None) => {
            let target_name = resolve_target_name(&target);
            (target_name, rp.to_str()?.to_string(), 0.0, 0.0)
        }
        (Some(target), None, None, None) => {
            let target_name = resolve_target_name(&target);
            (target_name, point.clone(), 0.0, 0.0)
        }
        _ => (None, point.clone(), 0.0, 0.0),
    };

    // Compiled FrameXML retains $parent references in region/frame anchors.
    // Resolve against the owner of this region (or parent of this frame).
    let rel_to = match rel_to {
        Some(target) if target.to_ascii_lowercase().contains("$parent") => {
            let parent: LuaTable = this.get("__parent")?;
            let parent_name = nom_de_widget(&parent).unwrap_or_default();
            Some(remplacer_parent(&target, &parent_name))
        }
        target => target,
    };

    Ok((this, point, rel_to, rel_point, ox, oy))
}

/// Initialise l'environnement de widgets de base (CreateFrame, UIParent, Texture, FontString)
/// TSK-620 -- proprietes qu'un objet de police transmet a ce qui en herite.
///
/// La liste est close : ce sont les seules que l'arene relit
/// (`gui_host::exporter`) ou que le FrameXML repose ensuite a la main. Y
/// ajouter une cle sans que l'arene la lise donnerait une chaine d'heritage
/// juste en Lua et sans effet a l'ecran.
const PROPRIETES_DE_POLICE: [&str; 10] = [
    "font",
    "fontHeight",
    "fontFlags",
    "justifyH",
    "justifyV",
    "textColorR",
    "textColorG",
    "textColorB",
    "shadowOffsetX",
    "shadowOffsetY",
];

/// Recopie les proprietes effectives de `source` vers `cible`.
///
/// C'est l'heritage du FrameXML : `inherits` sur un `<Font>`, le gabarit passe
/// a `CreateFontString`, et `SetFontObject`. Une cle absente de la source n'est
/// pas effacee chez la cible -- un `<Font>` qui ne precise que sa couleur garde
/// la taille dont il herite.
fn appliquer_police(cible: &LuaTable, source: &LuaTable) -> LuaResult<()> {
    for cle in PROPRIETES_DE_POLICE {
        if let Ok(valeur) = source.get::<LuaValue>(cle) {
            if !valeur.is_nil() {
                cible.set(cle, valeur)?;
            }
        }
    }
    Ok(())
}

/// Resout un objet de police donne par nom ou par table.
///
/// `SetFontObject("GameFontNormalSmall")` et `SetFontObject(GameFontNormalSmall)`
/// sont tous deux legaux dans le FrameXML.
fn resoudre_police(lua: &Lua, police: &LuaValue) -> Option<LuaTable> {
    match police {
        LuaValue::Table(t) => Some(t.clone()),
        LuaValue::String(nom) => {
            let nom = nom.to_str().ok()?.to_owned();
            lua.globals().get::<LuaTable>(nom.as_str()).ok()
        }
        _ => None,
    }
}

/// `CreateFont(nom)` -- cree un objet de police global, comme le client.
///
/// L'objet n'est pas un widget : il ne s'affiche pas, il se transmet. Les
/// `<Font>` de `Fonts.xml` et `FontStyles.xml` en produisent un chacun.
fn creer_objet_police(lua: &Lua, nom: &str) -> LuaResult<LuaTable> {
    let police = lua.create_table()?;
    police.set("type", "Font")?;
    police.set("frameType", "Font")?;
    police.set("name", nom)?;
    police.set("__name", nom)?;
    police.set("font", "Fonts\\FRIZQT__.TTF")?;
    police.set("fontHeight", 12.0f32)?;
    police.set("fontFlags", "")?;

    police.set("GetName", lua.create_function(|_, p: LuaTable| p.get::<String>("__name"))?)?;
    police.set(
        "SetFont",
        lua.create_function(|_, (p, fichier, taille, drapeaux): (LuaTable, String, f32, Option<String>)| {
            p.set("font", fichier)?;
            p.set("fontHeight", taille)?;
            p.set("fontFlags", drapeaux.unwrap_or_default())?;
            Ok(())
        })?,
    )?;
    police.set(
        "GetFont",
        lua.create_function(|_, p: LuaTable| {
            Ok((
                p.get::<String>("font")?,
                p.get::<f32>("fontHeight")?,
                p.get::<String>("fontFlags").unwrap_or_default(),
            ))
        })?,
    )?;
    police.set(
        "SetTextColor",
        lua.create_function(|_, (p, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
            p.set("textColorR", r)?;
            p.set("textColorG", g)?;
            p.set("textColorB", b)?;
            p.set("textColorA", a.unwrap_or(1.0))?;
            Ok(())
        })?,
    )?;
    police.set(
        "GetTextColor",
        lua.create_function(|_, p: LuaTable| {
            Ok((
                p.get::<f32>("textColorR").unwrap_or(1.0),
                p.get::<f32>("textColorG").unwrap_or(1.0),
                p.get::<f32>("textColorB").unwrap_or(1.0),
                p.get::<f32>("textColorA").unwrap_or(1.0),
            ))
        })?,
    )?;
    police.set(
        "SetJustifyH",
        lua.create_function(|_, (p, j): (LuaTable, String)| p.set("justifyH", j.to_uppercase()))?,
    )?;
    police.set(
        "GetJustifyH",
        lua.create_function(|_, p: LuaTable| p.get::<Option<String>>("justifyH"))?,
    )?;
    police.set(
        "GetJustifyV",
        lua.create_function(|_, p: LuaTable| p.get::<Option<String>>("justifyV"))?,
    )?;
    police.set(
        "SetJustifyV",
        lua.create_function(|_, (p, j): (LuaTable, String)| p.set("justifyV", j.to_uppercase()))?,
    )?;
    police.set(
        "GetShadowOffset",
        lua.create_function(|_, p: LuaTable| Ok((p.get::<Option<f32>>("shadowOffsetX")?.unwrap_or(0.0), p.get::<Option<f32>>("shadowOffsetY")?.unwrap_or(0.0))))?,
    )?;
    police.set(
        "SetShadowOffset",
        lua.create_function(|_, (p, x, y): (LuaTable, f32, f32)| {
            p.set("shadowOffsetX", x)?;
            p.set("shadowOffsetY", y)?;
            Ok(())
        })?,
    )?;
    police.set(
        "SetShadowColor",
        lua.create_function(|_, (p, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
            p.set("shadowColorR", r)?;
            p.set("shadowColorG", g)?;
            p.set("shadowColorB", b)?;
            p.set("shadowColorA", a.unwrap_or(1.0))?;
            Ok(())
        })?,
    )?;
    police.set(
        "CopyFontObject",
        lua.create_function(|lua, (p, source): (LuaTable, LuaValue)| {
            if let Some(source) = resoudre_police(lua, &source) {
                appliquer_police(&p, &source)?;
            }
            Ok(())
        })?,
    )?;
    police.set(
        "SetFontObject",
        lua.create_function(|lua, (p, source): (LuaTable, LuaValue)| {
            if let Some(source) = resoudre_police(lua, &source) {
                appliquer_police(&p, &source)?;
            }
            Ok(())
        })?,
    )?;

    if !nom.is_empty() {
        lua.globals().set(nom, police.clone())?;
    }
    // TSK-936 : metatable du type `Font`, pour qu'un addon puisse etendre ses methodes
    // (ElvUI pose `Size`, `Point`... sur `getmetatable(GameFontNormal).__index`).
    police.set_metatable(Some(metatable_du_type(lua, "Font")?));
    Ok(police)
}

/// TSK-633 -- bords resolus d'un widget, tels que `solve_layout` les a calcules
/// du cote de l'arene : `(gauche, bas, largeur, hauteur)` en unites d'interface.
///
/// `None` tant que le widget n'a pas ete resolu — un cadre jamais affiche n'a
/// pas de bords, et rendre zero se comparerait a tort a `GetScreenWidth() / 2`.
fn geometrie_resolue_de(
    state: &Arc<RwLock<crate::state::LuaGameState>>,
    widget: &LuaTable,
) -> Option<(f32, f32, f32, f32)> {
    let nom = nom_de_widget(widget)?;
    if let Some(g) = state.read().geometrie_resolue.get(&nom).copied() {
        return Some(g);
    }
    // TSK-936 : sans resolution de l'hote (pas encore d'image, ou test sans fenetre), une
    // estimation depuis les ancres, comme le client qui repond des la pose des points.
    geometrie_estimee(state, widget, 0)
}

/// TSK-1388 : le cadre a-t-il deux ancres opposees (haut et bas si `vertical`, sinon gauche et droite) ?
fn ancres_opposees(t: &LuaTable, vertical: bool) -> bool {
    let Ok(Some(points)) = t.get::<Option<LuaTable>>("__points") else { return false };
    let (a, b) = if vertical { ("TOP", "BOTTOM") } else { ("LEFT", "RIGHT") };
    let noms: Vec<String> = points.sequence_values::<LuaTable>().flatten().filter_map(|p| p.get::<String>("point").ok()).map(|p| p.to_ascii_uppercase()).collect();
    noms.iter().any(|p| p.contains(a)) && noms.iter().any(|p| p.contains(b))
}

/// Position d'un point d'ancrage (`TOPLEFT`, `CENTER`...) sur un rectangle (gauche, bas, l, h).
fn point_sur(rect: (f32, f32, f32, f32), point: &str) -> (f32, f32) {
    let (g, b, l, h) = rect;
    let p = point.to_ascii_uppercase();
    let x = if p.contains("LEFT") { g } else if p.contains("RIGHT") { g + l } else { g + l / 2.0 };
    let y = if p.contains("TOP") { b + h } else if p.contains("BOTTOM") { b } else { b + h / 2.0 };
    (x, y)
}

/// Estimation de (gauche, bas, largeur, hauteur) depuis `width`/`height` et `__points`, les
/// cadres relatifs etant estimes de meme ; `UIParent` couvre l'ecran. Sans ancre ni taille
/// complete, rien (le client non plus).
fn geometrie_estimee(
    state: &Arc<RwLock<crate::state::LuaGameState>>,
    widget: &LuaTable,
    profondeur: u32,
) -> Option<(f32, f32, f32, f32)> {
    if profondeur > 24 {
        return None;
    }
    let nom = nom_de_widget(widget);
    if let Some(n) = nom.as_deref() {
        if let Some(g) = state.read().geometrie_resolue.get(n).copied() {
            return Some(g);
        }
    }
    let largeur = widget.get::<Option<f32>>("width").ok().flatten().filter(|v| *v > 0.0);
    let hauteur = widget.get::<Option<f32>>("height").ok().flatten().filter(|v| *v > 0.0);
    if nom.as_deref() == Some("UIParent") {
        return Some((0.0, 0.0, largeur.unwrap_or(1024.0), hauteur.unwrap_or(768.0)));
    }
    let parent = widget.get::<Option<LuaTable>>("__parent").ok().flatten();
    let points = widget.get::<Option<LuaTable>>("__points").ok().flatten();
    let (mut gauche, mut droite, mut cx, mut bas, mut haut, mut cy) = (None, None, None, None, None, None);
    if let Some(points) = points {
        for entree in points.sequence_values::<LuaTable>().flatten() {
            let point: String = entree.get("point").unwrap_or_default();
            // TSK-1354 : la cible par son objet (une region anonyme n'est retrouvable que par lui), sinon le parent.
            let relatif = match (entree.get::<LuaValue>("relativeTable"), entree.get::<LuaValue>("relativeTo")) {
                (Ok(LuaValue::Table(t)), _) | (_, Ok(LuaValue::Table(t))) => Some(t),
                _ => parent.clone(),
            };
            // TSK-1030 : sans cible ni parent, l'ecran (le client fait de meme).
            let rect = match relatif {
                Some(relatif) => geometrie_estimee(state, &relatif, profondeur + 1),
                None => Some(state.read().geometrie_resolue.get("UIParent").copied().unwrap_or((0.0, 0.0, 1024.0, 768.0))),
            };
            let Some(rect) = rect else { continue };
            let point_relatif: String = entree.get::<Option<String>>("relativePoint").ok().flatten().unwrap_or_else(|| point.clone());
            let (mut x, mut y) = point_sur(rect, &point_relatif);
            x += entree.get::<Option<f32>>("offsetX").ok().flatten().unwrap_or(0.0);
            y += entree.get::<Option<f32>>("offsetY").ok().flatten().unwrap_or(0.0);
            let p = point.to_ascii_uppercase();
            if p.contains("LEFT") { gauche = Some(x) } else if p.contains("RIGHT") { droite = Some(x) } else { cx = Some(x) }
            if p.contains("TOP") { haut = Some(y) } else if p.contains("BOTTOM") { bas = Some(y) } else { cy = Some(y) }
        }
    }
    // TSK-1388 : deux ancres opposees imposent la dimension, meme si une taille est declaree (le client fait de meme :
    // `MinimalScrollBar` declare 560 de haut, ses deux ancres en donnent 325).
    let l = (|| Some(droite? - gauche?))().or(largeur).or_else(|| Some((cx? - gauche?) * 2.0)).or_else(|| Some((droite? - cx?) * 2.0))?;
    let h = (|| Some(haut? - bas?))().or(hauteur).or_else(|| Some((cy? - bas?) * 2.0)).or_else(|| Some((haut? - cy?) * 2.0))?;
    let g = gauche.or_else(|| Some(droite? - l)).or_else(|| Some(cx? - l / 2.0))?;
    let b = bas.or_else(|| Some(haut? - h)).or_else(|| Some(cy? - h / 2.0))?;
    Some((g, b, l, h))
}

/// La chaine de texte d'un bouton : celle de `SetFontString`, sinon
/// `_G[nom.."Text"]` (convention de `<ButtonText>` sans nom).
fn chaine_du_bouton(lua: &Lua, bouton: &LuaTable) -> LuaResult<Option<LuaTable>> {
    if let Some(fs) = bouton.get::<Option<LuaTable>>("__fontString")? {
        return Ok(Some(fs));
    }
    let Some(name) = nom_de_widget(bouton) else { return Ok(None) };
    lua.globals().get::<Option<LuaTable>>(format!("{name}Text"))
}

/// TSK-544 : bords resolus d'une region (texture, texte), comme pour les
/// cadres (TSK-633). `QuestLogTitleButton_Resize` retranche du texte d'une
/// ligne de journal ce qui deborde de son bouton (`GetRight`) : sans ces
/// accesseurs, `QuestLog_Update` s'interrompait et la liste restait vide.
fn poser_bords(lua: &Lua, region: &LuaTable, state: &Arc<RwLock<crate::state::LuaGameState>>) -> LuaResult<()> {
    let st = state.clone();
    region.set("GetLeft", lua.create_function(move |_, t: LuaTable| Ok(geometrie_resolue_de(&st, &t).map(|(g, _, _, _)| g)))?)?;
    let st = state.clone();
    region.set("GetRight", lua.create_function(move |_, t: LuaTable| Ok(geometrie_resolue_de(&st, &t).map(|(g, _, l, _)| g + l)))?)?;
    let st = state.clone();
    region.set("GetBottom", lua.create_function(move |_, t: LuaTable| Ok(geometrie_resolue_de(&st, &t).map(|(_, b, _, _)| b)))?)?;
    let st = state.clone();
    region.set("GetTop", lua.create_function(move |_, t: LuaTable| Ok(geometrie_resolue_de(&st, &t).map(|(_, b, _, h)| b + h)))?)?;
    let st = state.clone();
    region.set("GetCenter", lua.create_function(move |_, t: LuaTable| {
        Ok(match geometrie_resolue_de(&st, &t) {
            Some((g, b, l, h)) => (Some(g + l / 2.0), Some(b + h / 2.0)),
            None => (None, None),
        })
    })?)?;
    Ok(())
}

/// TSK-934 : la table `__QUEST3D_CADRES__` (nom interne -> cadre), pour atteindre les cadres
/// anonymes que `_G` ignore.
pub fn cadres_par_nom(lua: &Lua) -> LuaResult<LuaTable> {
    let globals = lua.globals();
    match globals.get::<Option<LuaTable>>("__QUEST3D_CADRES__")? {
        Some(t) => Ok(t),
        None => {
            let t = lua.create_table()?;
            globals.set("__QUEST3D_CADRES__", t.clone())?;
            Ok(t)
        }
    }
}

/// TSK-1107 : `CreateFrame` posait ~270 fonctions Rust neuves sur chaque cadre (une par methode) :
/// des milliers de cadres, ~1 Go sur le telephone (heapprofd). Une closure qui ne capture rien est
/// de taille nulle et toutes ses instances sont identiques : sa fonction Lua est creee une fois
/// par type de closure, puis partagee. Le cadre garde ses methodes en propre (`rawget`, `pairs` et
/// `hooksecurefunc` voient la meme table qu'avant) ; seule la fonction derriere est commune. Une
/// closure qui capture (nom du cadre, etat) reste creee a chaque fois.
pub fn creer_methode<F, A, R>(lua: &Lua, f: F) -> LuaResult<LuaFunction>
where
    F: Fn(&Lua, A) -> LuaResult<R> + mlua::MaybeSend + 'static,
    A: FromLuaMulti,
    R: IntoLuaMulti,
{
    if std::mem::size_of::<F>() != 0 {
        return lua.create_function(f);
    }
    let cle = std::any::TypeId::of::<F>();
    if let Some(cache) = lua.app_data_ref::<MethodesPartagees>() {
        if let Some(r) = cache.0.get(&cle) {
            return lua.registry_value(r);
        }
    }
    let fonction = lua.create_function(f)?;
    let r = lua.create_registry_value(fonction.clone())?;
    match lua.app_data_mut::<MethodesPartagees>() {
        Some(mut cache) => {
            cache.0.insert(cle, r);
        }
        None => {
            lua.set_app_data(MethodesPartagees(std::collections::HashMap::from([(cle, r)])));
        }
    }
    Ok(fonction)
}

/// Fonctions partagees de `creer_methode`, par type de closure.
pub struct MethodesPartagees(pub std::collections::HashMap<std::any::TypeId, mlua::RegistryKey>);

/// TSK-934 : un cadre par son nom : `_G` d'abord (le FrameXML y publie les cadres nommes), puis
/// le registre des cadres anonymes.
pub fn cadre_par_nom(lua: &Lua, nom: &str) -> Option<LuaTable> {
    if let Ok(Some(t)) = lua.globals().get::<Option<LuaTable>>(nom) {
        return Some(t);
    }
    cadres_par_nom(lua).ok()?.get::<Option<LuaTable>>(nom).ok().flatten()
}

/// TSK-930 : la metatable partagee d'un type de widget. Les methodes restent posees sur
/// chaque cadre (comportement inchange) ; `__index` est une table commune au type, si bien que
/// `getmetatable(cadre).__index.Fonction = ...` donne `Fonction` a tous les cadres du type --
/// la facon courante des addons d'etendre les widgets. Une methode deja presente sur le cadre
/// n'est pas interceptee par cette voie.
pub fn metatable_du_type(lua: &Lua, type_de_widget: &str) -> LuaResult<LuaTable> {
    let globals = lua.globals();
    let prototypes: LuaTable = match globals.get::<Option<LuaTable>>("__QUEST3D_PROTOTYPES__")? {
        Some(t) => t,
        None => {
            let t = lua.create_table()?;
            globals.set("__QUEST3D_PROTOTYPES__", t.clone())?;
            t
        }
    };
    match prototypes.get::<Option<LuaTable>>(type_de_widget)? {
        Some(m) => Ok(m),
        None => {
            let meta = lua.create_table()?;
            let index = lua.create_table()?;
            // TSK-935 : derriere les methodes du type, les methodes de secours communes
            // (`__QUEST3D_METHODES_DE_SECOURS__`, api/compat_addons.rs) : celles des clients
            // recents que les bibliotheques appellent et dont l'effet n'existe pas ici.
            // Resolution paresseuse : la table de secours peut n'exister qu'apres les premiers
            // cadres (UIParent nait pendant l'enregistrement de l'API).
            let meta_index = lua.create_table()?;
            let secours: LuaFunction = lua
                .load(format!(
                    "return function(_, cle) local t = rawget(_G, '__QUEST3D_METHODES_DE_SECOURS_PAR_TYPE__') local p = t and t[{}] if p and p[cle] then return p[cle] end local s = rawget(_G, '__QUEST3D_METHODES_DE_SECOURS__') return s and s[cle] end",
                    crate::framexml::chaine_lua(type_de_widget)
                ))
                .eval()?;
            meta_index.set("__index", secours)?;
            index.set_metatable(Some(meta_index));
            meta.set("__index", index)?;
            prototypes.set(type_de_widget, meta.clone())?;
            Ok(meta)
        }
    }
}

/// TSK-1182 : marque le `UIParent` complet (ne de `CreateFrame`), que les `CreateFrame` suivants rendent.
const UIPARENT_COMPLET: &str = "__quest3d_uiparent_complet";

/// TSK-1291 : `SetTexCoord` a huit valeurs (coins UL, LL, UR, LR) en (gauche, droite, haut, bas, quart de tour).
/// Decoupe droite : UL et LL ont le meme x. Decoupe transposee (bords haut et bas du backdrop 4.4) : UL et UR ont le
/// meme x ; l'image est alors dessinee tournee d'un quart de tour horaire. shortcut: les autres decoupes (rotation
/// quelconque) prennent la boite englobante, a faire si une texture tournee librement en a besoin.
pub fn decoupe_de_huit_valeurs(c: [f32; 8]) -> (f32, f32, f32, f32, bool) {
    let [ulx, uly, llx, lly, urx, ury, _lrx, _lry] = c;
    let proche = |a: f32, b: f32| (a - b).abs() < 1e-5;
    if proche(ulx, urx) && proche(uly, lly) && !proche(ulx, llx) {
        // L'ecran va de gauche a droite le long de v (de UL.y vers UR.y), de haut en bas le long de u.
        return (ulx, llx, ury, uly, true);
    }
    if proche(ulx, llx) && proche(uly, ury) {
        return (ulx, urx, uly, lly, false);
    }
    let xs = [c[0], c[2], c[4], c[6]];
    let ys = [c[1], c[3], c[5], c[7]];
    let min = |v: [f32; 4]| v.iter().copied().fold(f32::MAX, f32::min);
    let max = |v: [f32; 4]| v.iter().copied().fold(f32::MIN, f32::max);
    (min(xs), max(xs), min(ys), max(ys), false)
}

#[cfg(test)]
mod tests_tsk1291_decoupe {
    use super::decoupe_de_huit_valeurs as d;

    /// Coins du backdrop 4.4 (`Backdrop.lua`, `textureUVs`) : coin droit, bord gauche droit, bord haut transpose.
    #[test]
    fn decoupes_du_backdrop() {
        assert_eq!(d([0.5078125, 0.0625, 0.5078125, 0.9375, 0.6171875, 0.0625, 0.6171875, 0.9375]), (0.5078125, 0.6171875, 0.0625, 0.9375, false));
        assert_eq!(d([0.0078125, 0.0625, 0.0078125, 3.0, 0.1171875, 0.0625, 0.1171875, 3.0]), (0.0078125, 0.1171875, 0.0625, 3.0, false));
        assert_eq!(d([0.2578125, 3.0, 0.3671875, 3.0, 0.2578125, 0.0625, 0.3671875, 0.0625]), (0.2578125, 0.3671875, 0.0625, 3.0, true));
    }
}

#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub fn register(
    lua: &Lua,
    state: Arc<RwLock<crate::state::LuaGameState>>,
    dispatcher: Arc<RwLock<EventDispatcher>>,
) -> LuaResult<()> {
    let globals = lua.globals();

    // TSK-706 (D) : applique un deplacement du curseur (unites d'interface)
    // au cadre tenu par `StartSizing`. Le coin tenu decide quels bords
    // bougent ; les bornes `SetMinResize`/`SetMaxResize` (0 = sans borne)
    // arretent le cadre au lieu de le laisser glisser.
    lua.load(r#"
        function __quest3d_redimensionner(dx, dy)
            local r = __redimension
            if not r then return false end
            local f, p = r.cadre, r.point
            local gauche, bas = p:find("LEFT") ~= nil, p:find("BOTTOM") ~= nil
            local change_l = gauche or p:find("RIGHT") ~= nil
            local change_h = bas or p:find("TOP") ~= nil
            local l0, h0 = r.l, r.h
            local l, h = l0, h0
            if change_l then l = l + (gauche and -dx or dx) end
            if change_h then h = h + (bas and -dy or dy) end
            if (f.minResizeWidth or 0) > 0 then l = math.max(l, f.minResizeWidth) end
            if (f.minResizeHeight or 0) > 0 then h = math.max(h, f.minResizeHeight) end
            if (f.maxResizeWidth or 0) > 0 then l = math.min(l, f.maxResizeWidth) end
            if (f.maxResizeHeight or 0) > 0 then h = math.min(h, f.maxResizeHeight) end
            l, h = math.max(l, 1), math.max(h, 1)
            if gauche then r.x = r.x - (l - l0) end
            if bas then r.y = r.y - (h - h0) end
            r.l, r.h = l, h
            f:ClearAllPoints()
            f:SetPoint("BOTTOMLEFT", "UIParent", "BOTTOMLEFT", r.x, r.y)
            f:SetWidth(l)
            f:SetHeight(h)
            __generation_affichage = (__generation_affichage or 0) + 1
            return true
        end
    "#).set_name("redimensionnement.lua").exec()?;

    // TSK-620 -- `CreateFont(nom)`. Les `<Font>` de `Fonts.xml` et
    // `FontStyles.xml` passent par la : sans objets de police, tout gabarit
    // demande par `CreateFontString` tombait dans le vide et chaque libelle
    // naissait en 12 points centre.
    globals.set(
        "CreateFont",
        lua.create_function(|lua, nom: String| creer_objet_police(lua, &nom))?,
    )?;

    // Table globale UIParent
    let ui_parent = lua.create_table()?;
    ui_parent.set("GetName", lua.create_function(|_, this: LuaTable| {
        Ok(nom_de_widget(&this))
    })?)?;
    ui_parent.set("name", "UIParent")?;
    ui_parent.set("__name", "UIParent")?;
    ui_parent.set("isShown", true)?;
    ui_parent.set("width", 1024.0f32)?;
    ui_parent.set("height", 768.0f32)?;
    ui_parent.set("scale", 1.0f32)?;
    ui_parent.set("IsShown", lua.create_function(|_, this: LuaTable| {
        this.get::<bool>("isShown")
    })?)?;
    ui_parent.set("Show", lua.create_function(|_, this: LuaTable| {
        this.set("isShown", true)
    })?)?;
    ui_parent.set("Hide", lua.create_function(|_, this: LuaTable| {
        this.set("isShown", false)
    })?)?;
    ui_parent.set("GetWidth", lua.create_function(|_, this: LuaTable| {
        this.get::<f32>("width")
    })?)?;
    ui_parent.set("SetWidth", lua.create_function(|_, (this, w): (LuaTable, f32)| {
        this.set("width", w)
    })?)?;
    ui_parent.set("GetHeight", lua.create_function(|_, this: LuaTable| {
        this.get::<f32>("height")
    })?)?;
    ui_parent.set("SetHeight", lua.create_function(|_, (this, h): (LuaTable, f32)| {
        this.set("height", h)
    })?)?;
    ui_parent.set("SetSize", lua.create_function(|_, (this, w, h): (LuaTable, f32, f32)| {
        this.set("width", w)?;
        this.set("height", h)?;
        Ok(())
    })?)?;
    ui_parent.set("GetScale", lua.create_function(|_, this: LuaTable| {
        this.get::<f32>("scale")
    })?)?;
    ui_parent.set("GetEffectiveScale", lua.create_function(|_, this: LuaTable| {
        this.get::<f32>("scale")
    })?)?;
    ui_parent.set("GetCenter", lua.create_function(|_, this: LuaTable| {
        let w = this.get::<f32>("width").unwrap_or(1024.0);
        let h = this.get::<f32>("height").unwrap_or(768.0);
        Ok((w / 2.0, h / 2.0))
    })?)?;
    let ui_children = lua.create_table()?;
    ui_parent.set("__children", ui_children)?;
    let ui_regions = lua.create_table()?;
    ui_parent.set("__regions", ui_regions)?;
    globals.set("UIParent", ui_parent)?;

    // CreateFrame(frameType, [name], [parent], [inheritsFrame], [differer_onload])
    //
    // TSK-595 -- le cinquième paramètre n'existe pas chez Blizzard : il est posé
    // par le compilateur FrameXML, qui déclenche lui-même les `OnLoad` via
    // `__framexml_fire_onload`, une fois la frame et ses enfants construits.
    // Le code Lua d'origine, lui, appelle `CreateFrame` à quatre arguments et
    // attend que l'`OnLoad` du gabarit parte pendant l'appel — c'est ce que
    // fait le client. Sans cette distinction, soit les frames créées à
    // l'exécution restent inertes, soit les frames compilées voient leur
    // `OnLoad` partir deux fois, et trop tôt.
    let disp = dispatcher.clone();
    let state_cadres = state.clone();
    globals.set(
        "CreateFrame",
        lua.create_function(move |lua, (frame_type, name, parent, inherits, differer_onload, id_xml): (String, Option<String>, Option<LuaValue>, Option<String>, Option<bool>, Option<i32>)| {
            // TSK-1182 : `UIParent.xml` est rejoue a chaque famille montee (y compris a l'entree en jeu) ;
            // un nouveau `UIParent` laissait orphelins les cadres deja poses dessus (accueil de Spoken,
            // jamais exporte). Le client ne recree jamais `UIParent` : on rend le cadre racine existant.
            if name.as_deref() == Some("UIParent") {
                if let Some(existant) = lua.globals().get::<Option<LuaTable>>("UIParent")?.filter(|t| t.contains_key(UIPARENT_COMPLET).unwrap_or(false)) {
                    return Ok(existant);
                }
            }
            let frame = lua.create_table()?;
            // TSK-565 : conserver la casse d'origine. Le passage en majuscules ne
            // servait qu'à remplir `frameType`, mais l'hôte y lit le type du
            // widget : `"CHECKBUTTON"` ne correspondait à rien et retombait sur
            // `Frame`, rendant tout bouton créé depuis Lua non cliquable. Les
            // textures et chaînes de police y échappaient parce qu'elles
            // renseignent `frameType` en casse propre (cf. plus bas).
            let ftype = frame_type.clone();
            
            // Résolution du parent (Table ou nom string ou nil)
            //
            // TSK-656 : un parent nommé qui n'existe pas encore (fichier chargé
            // avant celui qui le crée, `PVPBattlegroundFrame` avant
            // `PVPParentFrame`) est retenu : le cadre sera rattaché à la
            // naissance du parent, au lieu de rester orphelin et hors de l'écran.
            let mut parent_attendu: Option<String> = None;
            let parent_tbl = match parent {
                Some(LuaValue::Table(t)) => Some(t),
                Some(LuaValue::String(s)) => {
                    let nom = s.to_str()?.to_string();
                    let trouve = lua.globals().get::<Option<LuaTable>>(nom.as_str()).ok().flatten();
                    if trouve.is_none() && !nom.is_empty() {
                        parent_attendu = Some(nom);
                    }
                    trouve
                }
                _ => None,
            };
            frame.set("__parent", parent_tbl.clone())?;

            let parent_name = parent_tbl.as_ref()
                .and_then(nom_de_widget)
                .unwrap_or_default();
            let frame_name = if let Some(ref raw_name) = name {
                if raw_name.to_ascii_lowercase().contains("$parent") {
                    remplacer_parent(raw_name, &parent_name)
                } else {
                    raw_name.clone()
                }
            } else {
                format!("AnonymousFrame_{:p}", frame.to_pointer())
            };
            
            frame.set("name", frame_name.clone())?;
            frame.set("__name", frame_name.clone())?;
            // TSK-936 : `cadre[0]` est un userdata dans le client ; `SecureHandlers.lua` en fait
            // le test d'un vrai cadre (`IsValidFrame`).
            let userdata = lua.create_any_userdata(0u8)?;
            frame.raw_set(0, userdata.clone())?;
            // `RestrictedFrames.lua` interroge `IsProtected()` sur un substitut `{ [0] = cadre[0] }` :
            // le userdata mene au cadre (table a cles faibles, les cadres oublies partent avec).
            let par_userdata: LuaTable = match lua.globals().get::<Option<LuaTable>>("__QUEST3D_CADRE_DU_USERDATA__")? {
                Some(t) => t,
                None => {
                    let t: LuaTable = lua.load("return setmetatable({}, { __mode = 'k' })").eval()?;
                    lua.globals().set("__QUEST3D_CADRE_DU_USERDATA__", t.clone())?;
                    t
                }
            };
            par_userdata.raw_set(userdata, frame.clone())?;
            // TSK-934 : tout cadre, nomme ou non, est retrouvable par son nom interne : la
            // diffusion des evenements passait par `_G` et n'atteignait jamais un cadre anonyme
            // (`CreateFrame("Frame")` puis `RegisterEvent`, la forme la plus courante des addons).
            cadres_par_nom(lua)?.set(frame_name.as_str(), frame.clone())?;
            // TSK-936 : ordre de creation, pour `EnumerateFrames` (ElvUI parcourt tous les cadres).
            {
                let ordonnes = match lua.globals().get::<Option<LuaTable>>("__QUEST3D_CADRES_ORDONNES__")? {
                    Some(t) => t,
                    None => {
                        let t = lua.create_table()?;
                        lua.globals().set("__QUEST3D_CADRES_ORDONNES__", t.clone())?;
                        t
                    }
                };
                let rang = ordonnes.raw_len() + 1;
                ordonnes.raw_set(rang, frame.clone())?;
                frame.set("__ordre", rang)?;
            }
            frame.set("frameType", ftype.clone())?;
            frame.set("isShown", true)?;
            frame.set("alpha", 1.0f32)?;
            frame.set("scale", 1.0f32)?;
            frame.set("width", 0.0f32)?;
            frame.set("height", 0.0f32)?;
            frame.set("id", 0i32)?;
            frame.set("movable", false)?;
            frame.set("enableMouse", false)?;
            frame.set("toplevel", false)?;
            // TSK-595 : la strate se transmet du parent, comme dans WoW. En
            // naissant tous `MEDIUM`, les enfants d'un panneau `HIGH` passaient
            // sous leur propre parent au hit-test, qui captait alors tous leurs
            // clics — aucun controle du panneau video n'etait utilisable.
            let parent_strata = parent_tbl
                .as_ref()
                .and_then(|p| p.get::<Option<String>>("frameStrata").ok().flatten())
                .unwrap_or_else(|| "MEDIUM".to_string());
            frame.set("frameStrata", parent_strata)?;
            // TSK-578 : comme dans WoW, un cadre naît un cran au-dessus de son
            // parent. Tout naissait au niveau 1, si bien que l'ordre de dessin
            // se décidait au hasard de l'insertion : les cases 5 et 6 du sac de
            // six, correctement posées en haut du cadre, passaient sous le fond
            // du sac, qui portait le même niveau — le sac n'en montrait que
            // quatre.
            let parent_level = parent_tbl
                .as_ref()
                .and_then(|p| p.get::<Option<i32>>("frameLevel").ok().flatten())
                .unwrap_or(0);
            frame.set("frameLevel", parent_level + 1)?;
            
            let scripts_tbl = lua.create_table()?;
            frame.set("__scripts", scripts_tbl)?;

            // TSK-565 : attributs sécurisés. Le client d'origine les tient dans
            // du code protégé, mais côté FrameXML ils ne sont qu'un stockage
            // clé/valeur par cadre. Sans lui, `ActionButton_OnLoad` échoue dès
            // `SetAttribute("type", "action")` et `SecureActionButton_OnClick`
            // repart sans rien faire, faute de trouver le type d'action.
            let attributes_tbl = lua.create_table()?;
            frame.set("__attributes", attributes_tbl)?;

            let points_tbl = lua.create_table()?;
            frame.set("__points", points_tbl)?;

            let children_tbl = lua.create_table()?;
            frame.set("__children", children_tbl)?;

            let regions_tbl = lua.create_table()?;
            frame.set("__regions", regions_tbl)?;

            // Le bouche-trou eventuel, lu avant d'etre remplace dans `_G`.
            let remplace: Option<LuaTable> = if name.is_some() && !frame_name.is_empty() {
                lua.globals()
                    .get::<Option<LuaTable>>(frame_name.as_str())?
                    .filter(|t| t.get::<Option<bool>>("__bouche_trou").ok().flatten().unwrap_or(false))
            } else {
                None
            };

            // Enregistrer dans globals si nommé
            if name.is_some()
                && !frame_name.is_empty() {
                    let _ = lua.globals().set(frame_name.as_str(), frame.clone());
                }

            // Enregistrer dans les enfants du parent si présent
            if let Some(ref p) = parent_tbl {
                if let Ok(ch) = p.get::<LuaTable>("__children") {
                    let _ = ch.set(ch.raw_len() + 1, frame.clone());
                }
            }
            let attente: LuaTable = match lua.globals().get::<Option<LuaTable>>("__enfants_en_attente")? {
                Some(t) => t,
                None => {
                    let t = lua.create_table()?;
                    lua.globals().set("__enfants_en_attente", t.clone())?;
                    t
                }
            };
            if let Some(nom) = parent_attendu {
                let liste: LuaTable = match attente.get::<Option<LuaTable>>(nom.as_str())? {
                    Some(l) => l,
                    None => {
                        let l = lua.create_table()?;
                        attente.set(nom.as_str(), l.clone())?;
                        l
                    }
                };
                liste.raw_set(liste.raw_len() + 1, frame.clone())?;
            }
            // Un bouche-trou du meme nom (pose pour que le FrameXML ne s'arrete
            // pas sur un cadre absent, cf. `init_action_bars_lua`) cede ses
            // enfants au vrai cadre qui le remplace.
            if !frame_name.is_empty() {
                if let Some(ancien) = remplace.as_ref() {
                    if let (Ok(vieux), Ok(ch)) = (ancien.get::<LuaTable>("__children"), frame.get::<LuaTable>("__children")) {
                        for enfant in vieux.sequence_values::<LuaTable>().filter_map(Result::ok) {
                            enfant.set("__parent", frame.clone())?;
                            ch.raw_set(ch.raw_len() + 1, enfant)?;
                        }
                        ancien.set("__children", lua.create_table()?)?;
                    }
                }
            }
            if !frame_name.is_empty() {
                if let Some(orphelins) = attente.get::<Option<LuaTable>>(frame_name.as_str())? {
                    attente.set(frame_name.as_str(), LuaValue::Nil)?;
                    if let Ok(ch) = frame.get::<LuaTable>("__children") {
                        for orphelin in orphelins.sequence_values::<LuaTable>().filter_map(Result::ok) {
                            orphelin.set("__parent", frame.clone())?;
                            ch.raw_set(ch.raw_len() + 1, orphelin)?;
                        }
                    }
                }
            }

            // 1. Méthodes d'identité & Hiérarchie
            frame.set("GetName", creer_methode(lua, |_, this: LuaTable| {
                Ok(nom_de_widget(&this))
            })?)?;

            frame.set("GetParent", creer_methode(lua, |_, this: LuaTable| {
                this.get::<Option<LuaTable>>("__parent")
            })?)?;

            // TSK-675 : le FrameXML passe aussi un **nom** de cadre
            // (`CombatLogQuickButtonFrame:SetParent(COMBATLOG:GetName() .. "Tab")`,
            // `Blizzard_CombatLog.lua:3473`). Refuser la chaine interrompait
            // l'`OnLoad` des boutons rapides du journal de combat.
            // TSK-656 : changer de parent deplace aussi le cadre dans les
            // `__children`, que l'hote parcourt pour batir l'arene. Sans ca,
            // un cadre cree avant son parent (`PVPBattlegroundFrame`, charge
            // avant `PVPFrame.xml`) puis rattache n'etait jamais exporte :
            // l'onglet « Champs de bataille » s'ouvrait en Lua sans rien afficher.
            frame.set("SetParent", creer_methode(lua, |lua, (this, new_parent): (LuaTable, LuaValue)| {
                let parent = match new_parent {
                    LuaValue::Table(t) => Some(t),
                    LuaValue::String(nom) => lua.globals().get::<Option<LuaTable>>(nom.to_str()?.to_string())?,
                    _ => None,
                };
                // TSK-544 : comme a sa creation, le cadre passe un cran
                // au-dessus de son nouveau parent, et ses enfants le suivent.
                // `QuestInfo_Display` rattache les objectifs et recompenses au
                // cadre defilant du panneau : restes au niveau de leur ancien
                // parent, ils passaient sous le parchemin.
                if let Some(ref p) = parent {
                    let niveau = p.get::<Option<i32>>("frameLevel")?.unwrap_or(0) + 1;
                    let ancien = this.get::<Option<i32>>("frameLevel")?.unwrap_or(0);
                    this.set("frameLevel", niveau)?;
                    decaler_niveau(&this, niveau - ancien);
                }
                changer_de_parent(lua, &this, parent, "__children")
            })?)?;

            frame.set("SetPlayerTextureHeight", creer_methode(lua, |_, (_this, _h): (LuaTable, f32)| {
                Ok(())
            })?)?;

            frame.set("SetPlayerTextureWidth", creer_methode(lua, |_, (_this, _w): (LuaTable, f32)| {
                Ok(())
            })?)?;

            frame.set("GetChildren", creer_methode(lua, |_, this: LuaTable| {
                let children: LuaTable = this.get("__children")?;
                let count = children.raw_len();
                let mut list = Vec::new();
                for i in 1..=count {
                    if let Ok(c) = children.get::<LuaValue>(i) {
                        list.push(c);
                    }
                }
                Ok(LuaMultiValue::from_vec(list))
            })?)?;

            frame.set("GetNumChildren", creer_methode(lua, |_, this: LuaTable| {
                let children: LuaTable = this.get("__children")?;
                Ok(children.raw_len())
            })?)?;

            frame.set("GetRegions", creer_methode(lua, |_, this: LuaTable| {
                let regions: LuaTable = this.get("__regions")?;
                let count = regions.raw_len();
                let mut list = Vec::new();
                for i in 1..=count {
                    if let Ok(r) = regions.get::<LuaValue>(i) {
                        list.push(r);
                    }
                }
                Ok(LuaMultiValue::from_vec(list))
            })?)?;

            frame.set("GetNumRegions", creer_methode(lua, |_, this: LuaTable| {
                let regions: LuaTable = this.get("__regions")?;
                Ok(regions.raw_len())
            })?)?;

            // 2. Méthodes de visibilité
            frame.set("Show", creer_methode(lua, |lua, this: LuaTable| {
                let was_hidden = !this.get::<bool>("isShown")?;
                this.set("isShown", true)?;
                if was_hidden {
                    marquer_affichage_change(lua, &this)?;
                    propager_visibilite(&this, "OnShow");
                }
                Ok(())
            })?)?;

            frame.set("Hide", creer_methode(lua, |lua, this: LuaTable| {
                let was_shown = this.get::<bool>("isShown")?;
                this.set("isShown", false)?;
                // TSK-675 : comme dans le client, une zone de saisie cachee perd
                // le focus. `ChatEdit_OnEscapePressed` s'en remet a ce `Hide`
                // apres chaque envoi : sans lui, la saisie gardait le focus et
                // toutes les touches restaient retenues comme pendant une frappe.
                if this.get::<Option<bool>>("__focus")?.unwrap_or(false) {
                    this.set("__focus", false)?;
                    lua.globals().set("__focus_demande", "")?;
                }
                if was_shown {
                    marquer_affichage_change(lua, &this)?;
                    // TSK-1296 : comme le client, `OnHide` suit la visibilite : un cadre montre sous un parent
                    // cache n'etait pas visible, le cacher ne declenche rien (Communautes, carte, equipement 4.4).
                    if parents_visibles(&this)? {
                        propager_visibilite(&this, "OnHide");
                    }
                }
                Ok(())
            })?)?;

            frame.set("IsShown", creer_methode(lua, |_, this: LuaTable| {
                this.get::<bool>("isShown")
            })?)?;

            // `IsMouseOver` : le survol n'est pas suivi côté Lua, c'est le pont
            // d'entrée qui route les événements. `CharacterMicroButton_OnMouseUp`
            // s'en sert pour n'agir que si le relâchement a lieu sur le bouton —
            // or le pont ne lui livre l'événement que dans ce cas précis.
            frame.set("IsMouseOver", creer_methode(lua, |_, _this: LuaTable| Ok(true))?)?;
            // TSK-1298 : `IsMouseMotionFocus` (4.4, info-bulles des listes) : pas de survol suivi ici, donc non.
            frame.set("IsMouseMotionFocus", creer_methode(lua, |_, _this: LuaTable| Ok(false))?)?;

            // Montre, et tous ses parents aussi (un seul niveau etait lu :
            // un cadre montre dans un grand-parent cache passait pour visible).
            frame.set("IsVisible", creer_methode(lua, |_, this: LuaTable| {
                let mut courant = Some(this);
                let mut garde = 0;
                while let Some(cadre) = courant {
                    if !cadre.get::<Option<bool>>("isShown")?.unwrap_or(true) {
                        return Ok(false);
                    }
                    garde += 1;
                    if garde > 64 {
                        break;
                    }
                    courant = cadre.get::<Option<LuaTable>>("__parent")?;
                }
                Ok(true)
            })?)?;

            // 3. Dimensions & Échelle
            frame.set("SetWidth", creer_methode(lua, |_, (this, w): (LuaTable, f32)| {
                this.set("width", w)
            })?)?;
            // TSK-544 : un cadre sans taille posee la tient de ses ancres ; le
            // client rend alors la taille resolue. La barre de defilement
            // (ancree en haut et en bas de sa fenetre) repondait 0, et la
            // molette la deplacait de `GetHeight() / 2` : de rien.
            let st_largeur = state_cadres.clone();
            frame.set("GetWidth", creer_methode(lua, move |_, this: LuaTable| {
                let posee = this.get::<Option<f32>>("width")?.unwrap_or(0.0);
                // TSK-1388 : ancres gauche et droite : la largeur qu'elles donnent, pas celle declaree.
                if posee > 0.0 && !ancres_opposees(&this, false) {
                    return Ok(posee);
                }
                Ok(geometrie_resolue_de(&st_largeur, &this).map_or(posee, |(_, _, l, _)| l))
            })?)?;
            frame.set("SetHeight", creer_methode(lua, |_, (this, h): (LuaTable, f32)| {
                this.set("height", h)
            })?)?;
            let st_hauteur = state_cadres.clone();
            frame.set("GetHeight", creer_methode(lua, move |_, this: LuaTable| {
                let posee = this.get::<Option<f32>>("height")?.unwrap_or(0.0);
                // TSK-1388 : ancres haute et basse : la hauteur qu'elles donnent, pas celle declaree.
                if posee > 0.0 && !ancres_opposees(&this, true) {
                    return Ok(posee);
                }
                Ok(geometrie_resolue_de(&st_hauteur, &this).map_or(posee, |(_, _, _, h)| h))
            })?)?;
            // TSK-1408 : decoupe des enfants (`clipChildren`) : l'hote coupe ce qui depasse du cadre.
            frame.set("SetClipsChildren", creer_methode(lua, |_, (this, oui): (LuaTable, Option<bool>)| {
                this.set("__decoupeEnfants", oui.unwrap_or(false))
            })?)?;
            frame.set("DoesClipChildren", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<bool>>("__decoupeEnfants")?.unwrap_or(false))
            })?)?;
            frame.set("SetSize", creer_methode(lua, |_, (this, w, h): (LuaTable, f32, f32)| {
                this.set("width", w)?;
                this.set("height", h)?;
                Ok(())
            })?)?;
            frame.set("SetScale", creer_methode(lua, |_, (this, s): (LuaTable, f32)| {
                this.set("scale", s)
            })?)?;

            // TSK-633 : les bords resolus. Voir `LuaGameState::geometrie_resolue`
            // pour ce que le Lua peut en attendre — et quand il n'attend rien.
            // `ContainerFrameItemButton_OnEnter` en depend des sa premiere ligne :
            // sans eux, aucun survol de case de sac ne produit d'infobulle.
            let st_gauche = state_cadres.clone();
            frame.set("GetLeft", creer_methode(lua, move |_, this: LuaTable| {
                Ok(geometrie_resolue_de(&st_gauche, &this).map(|(g, _, _, _)| g))
            })?)?;
            let st_droite = state_cadres.clone();
            frame.set("GetRight", creer_methode(lua, move |_, this: LuaTable| {
                Ok(geometrie_resolue_de(&st_droite, &this).map(|(g, _, l, _)| g + l))
            })?)?;
            let st_bas = state_cadres.clone();
            frame.set("GetBottom", creer_methode(lua, move |_, this: LuaTable| {
                Ok(geometrie_resolue_de(&st_bas, &this).map(|(_, b, _, _)| b))
            })?)?;
            let st_haut = state_cadres.clone();
            frame.set("GetTop", creer_methode(lua, move |_, this: LuaTable| {
                Ok(geometrie_resolue_de(&st_haut, &this).map(|(_, b, _, h)| b + h))
            })?)?;
            let st_centre = state_cadres.clone();
            frame.set("GetCenter", creer_methode(lua, move |_, this: LuaTable| {
                match geometrie_resolue_de(&st_centre, &this) {
                    Some((g, b, l, h)) => Ok((Some(g + l / 2.0), Some(b + h / 2.0))),
                    None => Ok((None, None)),
                }
            })?)?;
            let st_rect = state_cadres.clone();
            frame.set("GetRect", creer_methode(lua, move |_, this: LuaTable| {
                match geometrie_resolue_de(&st_rect, &this) {
                    Some((g, b, l, h)) => Ok((Some(g), Some(b), Some(l), Some(h))),
                    None => Ok((None, None, None, None)),
                }
            })?)?;
            // TSK-586 : methode des cadres `Cooldown`. Son absence faisait echouer
            // `CooldownFrame_SetTimer`, donc `ActionButton_Update` tout entier des
            // qu'une action etait en recharge : le bouton cessait de se mettre a jour.
            frame.set("SetCooldown", creer_methode(lua, |_, (this, start, duration): (LuaTable, f32, f32)| {
                this.set("cooldownStart", start)?;
                this.set("cooldownDuration", duration)
            })?)?;
            // TSK-542 : methodes de `ScrollFrame`. `SetScrollChild` manquait, et
            // c'est le gabarit lui-meme qui l'appelle : son absence interrompait
            // `HybridScrollFrameTemplate` avant que le cadre defilant ne parte,
            // d'ou `self.scrollChild` nil dans `HybridScrollFrame_CreateButtons`
            // et une liste de titres vide.
            frame.set("SetScrollChild", creer_methode(lua, |_, (this, enfant): (LuaTable, LuaValue)| {
                this.set("scrollChildFrame", enfant)
            })?)?;
            frame.set("GetScrollChild", creer_methode(lua, |_, this: LuaTable| {
                this.get::<LuaValue>("scrollChildFrame")
            })?)?;
            // TSK-541 : methodes du cadre `Minimap`. Le zoom (0 a 5, comme le
            // client) reste sur le cadre, ou l'hote le lit pour composer la
            // carte ; les textures de joueur et de masque sont celles de l'hote.
            if ftype.eq_ignore_ascii_case("Minimap") {
                frame.set("__zoom", 0)?;
                frame.set("GetZoomLevels", creer_methode(lua, |_, _: LuaTable| Ok(6))?)?;
                frame.set("GetZoom", creer_methode(lua, |_, this: LuaTable| this.get::<i64>("__zoom"))?)?;
                frame.set("SetZoom", creer_methode(lua, |lua, (this, zoom): (LuaTable, i64)| {
                    this.set("__zoom", zoom.clamp(0, 5))?;
                    marquer_affichage_change(lua, &this)
                })?)?;
                for nom in [
                    "SetMaskTexture", "SetIconTexture", "SetBlipTexture", "SetPlayerTexture",
                    "SetPlayerTextureWidth", "SetPlayerTextureHeight", "SetArrowModel",
                    "SetPlayerModel", "SetCorpsePOIArrowTexture", "SetPOIArrowTexture",
                    "SetStaticPOIArrowTexture", "PingLocation",
                ] {
                    frame.set(nom, creer_methode(lua, |_, _: LuaMultiValue| Ok(()))?)?;
                }
                frame.set("GetPingPosition", creer_methode(lua, |_, _: LuaTable| Ok((0.0f32, 0.0f32)))?)?;
            }
            // TSK-544 : borne par la plage que l'hote calcule apres mise en
            // page (`verticalScrollRange`), et annonce comme le client :
            // `OnVerticalScroll` recale la barre de defilement sur la fenetre.
            frame.set("SetVerticalScroll", creer_methode(lua, |_, (this, offset): (LuaTable, f32)| {
                let plage = this.get::<Option<f32>>("verticalScrollRange")?.unwrap_or(0.0).max(0.0);
                let borne = offset.clamp(0.0, plage);
                let avant = this.get::<Option<f32>>("verticalScroll")?.unwrap_or(0.0);
                this.set("verticalScroll", borne)?;
                if borne != avant {
                    appeler_script(&this, "OnVerticalScroll", borne)?;
                }
                Ok(())
            })?)?;
            frame.set("GetVerticalScroll", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<f32>>("verticalScroll")?.unwrap_or(0.0))
            })?)?;
            frame.set("GetVerticalScrollRange", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<f32>>("verticalScrollRange")?.unwrap_or(0.0))
            })?)?;
            frame.set("SetHorizontalScroll", creer_methode(lua, |_, (this, offset): (LuaTable, f32)| {
                this.set("horizontalScroll", offset)
            })?)?;
            frame.set("GetHorizontalScroll", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<f32>>("horizontalScroll")?.unwrap_or(0.0))
            })?)?;
            frame.set("UpdateScrollChildRect", creer_methode(lua, |_, _this: LuaTable| Ok(()))?)?;
            // TSK-936 : seuls les modeles 3D portent ces methodes ; sur tout cadre, oUF prenait
            // `cadre.SetPosition` pour un crochet de l'addon.
            let est_modele = ftype.eq_ignore_ascii_case("Model") || ftype.eq_ignore_ascii_case("PlayerModel")
                || ftype.eq_ignore_ascii_case("DressUpModel") || ftype.eq_ignore_ascii_case("TabardModel")
                || ftype.eq_ignore_ascii_case("ModelFFX");
            if est_modele {
            // TSK-542 : methodes du widget `Model` (l'apercu tournant de
            // `PaperDollFrame.xml`). Aucune n'existait : l'`OnLoad` de
            // `CharacterModelFrame` mourait des `SetRotation`, et la fiche de
            // personnage perdait tout ce qui suit dans son montage. Le rendu
            // reel vit cote Rust (`model_widget.rs`) ; ces methodes ne font que
            // porter l'etat que le FrameXML y depose.
            frame.set("SetRotation", creer_methode(lua, |_, (this, rotation): (LuaTable, f32)| {
                this.set("rotation", rotation)
            })?)?;
            frame.set("GetRotation", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<f32>>("rotation")?.unwrap_or(0.0))
            })?)?;
            frame.set("SetFacing", creer_methode(lua, |_, (this, facing): (LuaTable, f32)| {
                this.set("rotation", facing)
            })?)?;
            frame.set("SetUnit", creer_methode(lua, |_, (this, unit): (LuaTable, String)| {
                this.set("modelUnit", unit)
            })?)?;
            frame.set("RefreshUnit", creer_methode(lua, |_, _this: LuaTable| Ok(()))?)?;
            frame.set("SetModel", creer_methode(lua, |_, (this, chemin): (LuaTable, String)| {
                this.set("modelPath", chemin)
            })?)?;
            frame.set("ClearModel", creer_methode(lua, |_, this: LuaTable| {
                this.set("modelPath", LuaValue::Nil)
            })?)?;
            frame.set("SetModelScale", creer_methode(lua, |_, (this, s): (LuaTable, f32)| {
                this.set("modelScale", s)
            })?)?;
            frame.set("SetPosition", creer_methode(lua, |_, (this, x, y, z): (LuaTable, f32, f32, f32)| {
                this.set("modelPosition", vec![x, y, z])
            })?)?;
            frame.set("SetCamera", creer_methode(lua, |_, (this, index): (LuaTable, i32)| {
                this.set("modelCamera", index)
            })?)?;
            frame.set("SetSequence", creer_methode(lua, |_, (this, sequence): (LuaTable, i32)| {
                this.set("modelSequence", sequence)
            })?)?;
            frame.set("SetLight", creer_methode(lua, |_, _args: LuaMultiValue| Ok(()))?)?;
            // TSK-1420 : cabine d'essayage ; les essais vont dans `LuaGameState::cabines` (`api/cabine.rs`).
            frame.set("TryOn", creer_methode(lua, |lua, (this, objet): (LuaTable, LuaValue)| {
                let nom = this.call_method::<Option<String>>("GetName", ())?.unwrap_or_default();
                lua.globals().get::<LuaFunction>("__quest3d_cabine_essayer")?.call::<bool>((nom, objet))
            })?)?;
            for (methode, aide) in [("Undress", "__quest3d_cabine_deshabiller"), ("Dress", "__quest3d_cabine_rhabiller")] {
                frame.set(methode, creer_methode(lua, move |lua, this: LuaTable| {
                    let nom = this.call_method::<Option<String>>("GetName", ())?.unwrap_or_default();
                    lua.globals().get::<LuaFunction>(aide)?.call::<()>(nom)
                })?)?;
            }
            }
            // TSK-761 : `QuestPOIFrame` (`WorldMapBlobFrame`) : le moteur y peint les zones de
            // quete. Rien n'est trace ici, mais l'`OnLoad` du frame appelle ces methodes et
            // interrompait celui de la carte du monde. TSK-1038 : elles etaient posees dans le
            // bloc des `Model`, qu'un `QuestPOIFrame` ne traverse pas : l'`OnLoad` mourait encore.
            if ftype.eq_ignore_ascii_case("QuestPOIFrame") {
                for nom in [
                    "SetFillTexture", "SetBorderTexture", "SetFillAlpha", "SetBorderAlpha",
                    "SetBorderScalar", "SetNewBlob", "DrawQuestBlob", "DrawBlob", "ResetBlob",
                    "SetMapAreaID",
                ] {
                    frame.set(nom, creer_methode(lua, |_, _: LuaMultiValue| Ok(()))?)?;
                }
                frame.set("GetNumTooltips", creer_methode(lua, |_, _: LuaMultiValue| Ok(0u32))?)?;
                frame.set("GetTooltipIndex", creer_methode(lua, |_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
            }
            // TSK-519 : les decors 3D des ecrans Glue reglent leur brouillard et
            // leur eclairage des l'`OnShow`. Le rendu de l'hote ne les prend pas
            // encore en compte : on accepte les reglages sans les appliquer.
            for methode in [
                "ClearFog",
                "SetFogColor",
                "SetFogNear",
                "SetFogFar",
                "ResetLights",
                "SetGlow",
                "AdvanceTime",
                "SetSequenceTime",
            ] {
                frame.set(methode, creer_methode(lua, |_, _args: LuaMultiValue| Ok(()))?)?;
            }
            frame.set("GetCooldownDuration", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<f32>>("cooldownDuration")?.unwrap_or(0.0))
            })?)?;
            frame.set("GetScale", creer_methode(lua, |_, this: LuaTable| {
                this.get::<f32>("scale")
            })?)?;
            frame.set("GetEffectiveScale", creer_methode(lua, |_, this: LuaTable| {
                let s = this.get::<f32>("scale").unwrap_or(1.0);
                if let Ok(Some(p)) = this.get::<Option<LuaTable>>("__parent") {
                    let ps = p.get::<f32>("scale").unwrap_or(1.0);
                    return Ok(s * ps);
                }
                Ok(s)
            })?)?;

            // TSK-593 -- Polices nommees. Les gabarits d'options posent la
            // police d'un curseur ou d'un bouton par objet de police
            // (`GameFontNormalSmall`...) plutot que par nom de fichier. L'arene
            // ne resout pas encore ces objets : la valeur est retenue telle
            // quelle, ce qui suffit a laisser l'`OnLoad` aller au bout.
            for (methode, cle) in [
                ("SetFontObject", "fontObject"),
                ("SetDisabledFontObject", "disabledFontObject"),
                ("SetNormalFontObject", "normalFontObject"),
                ("SetHighlightFontObject", "highlightFontObject"),
            ] {
                // La valeur est rangee sous une cle distincte du nom de la
                // methode : l'y ranger sous son propre nom ecrasait la methode
                // elle-meme des le premier appel — et l'effacait purement quand
                // l'objet de police vaut nil, comme c'est le cas tant que
                // `Fonts.xml` n'est pas monte.
                let cle = cle.to_string();
                // TSK-706 (C) : la police du cadre lui-meme est resolue, comme
                // pour une FontString (TSK-620) : c'est elle que lisent
                // `GetFont` et les lignes du chat. Les polices d'etat des
                // boutons restent retenues seulement.
                let resoudre = methode == "SetFontObject";
                // TSK-547 : la police de l'etat normal habille le texte du bouton (alignement,
                // couleur), comme le widget C. `TradeSkillFrame_Update` colore et aligne a gauche
                // ses lignes par `SetNormalFontObject(GameFontNormalLeftOrange)` : sans cela,
                // les noms restaient blancs et centres.
                let habiller_le_texte = methode == "SetNormalFontObject";
                frame.set(methode, creer_methode(lua, move |lua, (this, police): (LuaTable, LuaValue)| {
                    if resoudre {
                        if let Some(source) = resoudre_police(lua, &police) {
                            appliquer_police(&this, &source)?;
                        }
                    }
                    if habiller_le_texte {
                        if let (Some(source), Some(texte)) = (resoudre_police(lua, &police), chaine_du_bouton(lua, &this)?) {
                            appliquer_police(&texte, &source)?;
                        }
                    }
                    this.set(cle.clone(), police)
                })?)?;
            }

            // TSK-593 -- Fond et bordure. Les gabarits d'options
            // (`OptionsFrameTemplates`, `OptionsBoxTemplate`) appellent ces
            // methodes des leur `OnLoad` ; leur absence interrompait le
            // chargement de tout le panneau video. Les valeurs sont retenues
            // dans la table du cadre ; l'arene ne dessine pas encore de fond.
            frame.set("SetBackdrop", creer_methode(lua, |_, (this, backdrop): (LuaTable, LuaValue)| {
                this.set("__backdrop", backdrop)
            })?)?;
            frame.set("GetBackdrop", creer_methode(lua, |_, this: LuaTable| {
                this.get::<LuaValue>("__backdrop")
            })?)?;
            frame.set("SetBackdropColor", creer_methode(lua, |_, (this, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                this.set("backdropColor", vec![r, g, b, a.unwrap_or(1.0)])
            })?)?;
            frame.set("SetBackdropBorderColor", creer_methode(lua, |_, (this, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                this.set("backdropBorderColor", vec![r, g, b, a.unwrap_or(1.0)])
            })?)?;
            // TSK-936 suite : lecture des couleurs du fond (Details Framework les releve).
            for (methode, cle) in [("GetBackdropColor", "backdropColor"), ("GetBackdropBorderColor", "backdropBorderColor")] {
                frame.set(methode, creer_methode(lua, move |_, this: LuaTable| {
                    let c = this.get::<Option<Vec<f32>>>(cle)?.unwrap_or_default();
                    let v = |i: usize| c.get(i).copied().unwrap_or(1.0);
                    Ok((v(0), v(1), v(2), v(3)))
                })?)?;
            }

            // TSK-650 -- Le widget `ScrollingMessageFrame` lui-meme.
            //
            // Dans le client officiel c'est un widget C : il garde sa propre
            // liste de messages et dessine ses lignes seul. L'arene n'a pas
            // d'equivalent, alors les lignes sont des `FontString` enfants,
            // creees a la demande et rechainees a chaque changement. Chacune
            // est ancree par son `BOTTOMLEFT` au `TOPLEFT` de la precedente :
            // c'est la mise en page qui absorbe l'enroulement d'un message
            // long, sans qu'on ait a le mesurer ici.
            if ftype == "ScrollingMessageFrame" || ftype == "MessageFrame" {
                frame.set("__messages", lua.create_table()?)?;
                frame.set("__lignes", lua.create_table()?)?;
                frame.set("scrollOffset", 0i64)?;

                frame.set("AddMessage", creer_methode(lua, 
                    |lua, (this, texte, r, g, b, id): (LuaTable, LuaValue, Option<f32>, Option<f32>, Option<f32>, Option<LuaValue>)| {
                        let texte = match texte {
                            LuaValue::String(s) => s.to_string_lossy().to_string(),
                            LuaValue::Integer(n) => n.to_string(),
                            LuaValue::Number(n) => n.to_string(),
                            _ => return Ok(()),
                        };
                        let messages: LuaTable = this.get("__messages")?;
                        let message = lua.create_table()?;
                        message.set("texte", texte)?;
                        message.set("r", r.unwrap_or(1.0))?;
                        message.set("g", g.unwrap_or(1.0))?;
                        message.set("b", b.unwrap_or(1.0))?;
                        message.set("id", id.unwrap_or(LuaValue::Nil))?;
                        // TSK-1055 : l'heure d'arrivee, pour l'effacement (`displayDuration`).
                        if let Ok(maintenant) = lua.globals().get::<LuaFunction>("GetTime").and_then(|f| f.call::<f64>(())) {
                            message.set("t", maintenant)?;
                        }
                        messages.raw_push(message)?;

                        // `SetMaxLines` borne l'historique, comme le widget C.
                        let max = this.get::<Option<f32>>("maxLines")?.unwrap_or(0.0) as usize;
                        let max = if max == 0 { 128 } else { max };
                        while messages.raw_len() > max {
                            messages.raw_remove(1)?;
                        }

                        // Un message qui arrive ramene la fenetre en bas, sauf
                        // si le joueur a remonte dans l'historique.
                        if this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0) == 0 {
                            redessiner_les_lignes(lua, &this)?;
                        }
                        Ok(())
                    })?)?;

                frame.set("Clear", creer_methode(lua, |lua, this: LuaTable| {
                    this.set("__messages", lua.create_table()?)?;
                    this.set("scrollOffset", 0i64)?;
                    redessiner_les_lignes(lua, &this)
                })?)?;

                // Reteinte les messages deja affiches d'un type donne :
                // `ChatFrame_ConfigEventHandler` (`ChatFrame.lua:2522`)
                // l'appelle quand le serveur change la couleur d'un canal, pour
                // que l'historique suive et pas seulement les lignes a venir.
                frame.set("UpdateColorByID", creer_methode(lua, 
                    |lua, (this, id, r, g, b): (LuaTable, LuaValue, f32, f32, f32)| {
                        let messages: LuaTable = this.get("__messages")?;
                        let cible = id.to_string()?;
                        for i in 1..=messages.raw_len() {
                            let message: LuaTable = messages.get(i)?;
                            let son_id = message.get::<LuaValue>("id")?;
                            if son_id.to_string()? == cible {
                                message.set("r", r)?;
                                message.set("g", g)?;
                                message.set("b", b)?;
                            }
                        }
                        redessiner_les_lignes(lua, &this)
                    })?)?;

                // TSK-1055 : efface les messages plus vieux que `timeVisible` + `fadeDuration`, en
                // fondu pendant `fadeDuration` (alpha par pas de 0,1 : une ligne ne se redessine
                // pas a chaque image). Rend vrai si l'affichage a change. Sans `timeVisible`, rien.
                frame.set("__Expirer", creer_methode(lua, |lua, (this, maintenant): (LuaTable, f64)| {
                    let visible = f64::from(this.get::<Option<f32>>("timeVisible")?.unwrap_or(0.0));
                    if visible <= 0.0 {
                        return Ok(false);
                    }
                    let fondu = f64::from(this.get::<Option<f32>>("fadeDuration")?.unwrap_or(3.0)).max(0.0);
                    let messages: LuaTable = this.get("__messages")?;
                    let mut change = false;
                    let mut i = 1;
                    while i <= messages.raw_len() {
                        let m: LuaTable = messages.get(i)?;
                        let age = maintenant - m.get::<Option<f64>>("t")?.unwrap_or(maintenant);
                        if age >= visible + fondu {
                            messages.raw_remove(i)?;
                            change = true;
                            continue;
                        }
                        let alpha = if age > visible && fondu > 0.0 { ((1.0 - (age - visible) / fondu) * 10.0).ceil() / 10.0 } else { 1.0 };
                        if m.get::<Option<f64>>("a")?.unwrap_or(1.0) != alpha {
                            m.set("a", alpha)?;
                            change = true;
                        }
                        i += 1;
                    }
                    if change {
                        redessiner_les_lignes(lua, &this)?;
                    }
                    Ok(change)
                })?)?;

                frame.set("GetNumMessages", creer_methode(lua, |_, this: LuaTable| {
                    Ok(this.get::<LuaTable>("__messages")?.raw_len())
                })?)?;
                frame.set("GetNumLinesDisplayed", creer_methode(lua, |_, this: LuaTable| {
                    lignes_dessinees(&this)
                })?)?;

                // Le decalage se compte en messages depuis le bas, comme
                // `GetScrollOffset` du client : 0 = colle en bas.
                frame.set("SetScrollOffset", creer_methode(lua, |lua, (this, decalage): (LuaTable, i64)| {
                    poser_le_decalage(lua, &this, decalage)
                })?)?;
                frame.set("GetScrollOffset", creer_methode(lua, |_, this: LuaTable| {
                    Ok(this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0))
                })?)?;
                frame.set("ScrollUp", creer_methode(lua, |lua, this: LuaTable| {
                    let d = this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0);
                    poser_le_decalage(lua, &this, d + 1)
                })?)?;
                frame.set("ScrollDown", creer_methode(lua, |lua, this: LuaTable| {
                    let d = this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0);
                    poser_le_decalage(lua, &this, d - 1)
                })?)?;
                frame.set("PageUp", creer_methode(lua, |lua, this: LuaTable| {
                    let d = this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0);
                    let page = lignes_dessinees(&this)? as i64;
                    poser_le_decalage(lua, &this, d + page)
                })?)?;
                frame.set("PageDown", creer_methode(lua, |lua, this: LuaTable| {
                    let d = this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0);
                    let page = lignes_dessinees(&this)? as i64;
                    poser_le_decalage(lua, &this, d - page)
                })?)?;
                frame.set("ScrollToTop", creer_methode(lua, |lua, this: LuaTable| {
                    let total = this.get::<LuaTable>("__messages")?.raw_len() as i64;
                    poser_le_decalage(lua, &this, total)
                })?)?;
                frame.set("ScrollToBottom", creer_methode(lua, |lua, this: LuaTable| {
                    poser_le_decalage(lua, &this, 0)
                })?)?;
                frame.set("AtBottom", creer_methode(lua, |_, this: LuaTable| {
                    Ok(this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0) <= 0)
                })?)?;
                frame.set("AtTop", creer_methode(lua, |_, this: LuaTable| {
                    let d = this.get::<Option<i64>>("scrollOffset")?.unwrap_or(0);
                    Ok(d >= decalage_maximal(&this)?)
                })?)?;
            }

            // TSK-650 -- Reglages d'un `ScrollingMessageFrame`. Le widget C du
            // client officiel dessine ses lignes lui-meme ; l'arene n'a pas
            // encore son equivalent, mais ces reglages-la sont deja poses par
            // `FCF_SetWindowAlpha` et compagnie, et leur absence interrompait
            // `UPDATE_CHAT_WINDOWS`. On les retient, la lecture viendra avec
            // l'affichage des lignes.
            for (nom, cle) in [
                ("SetHyperlinksEnabled", "hyperlinksEnabled"),
                ("SetFading", "fading"),
                ("SetIndentedWordWrap", "indentedWordWrap"),
                ("SetTextCopyable", "textCopyable"),
            ] {
                frame.set(nom, creer_methode(lua, move |_, (this, valeur): (LuaTable, Option<bool>)| {
                    this.set(cle, valeur.unwrap_or(false))
                })?)?;
            }
            for (nom, cle) in [
                ("SetMaxLines", "maxLines"),
                ("SetFadeDuration", "fadeDuration"),
                ("SetTimeVisible", "timeVisible"),
                ("SetSpacing", "spacing"),
            ] {
                frame.set(nom, creer_methode(lua, move |_, (this, valeur): (LuaTable, Option<f32>)| {
                    this.set(cle, valeur.unwrap_or(0.0))
                })?)?;
            }
            frame.set("SetInsertMode", creer_methode(lua, |_, (this, mode): (LuaTable, Option<String>)| {
                this.set("insertMode", mode.unwrap_or_default())
            })?)?;
            frame.set("SetMaxResize", creer_methode(lua, |_, (this, l, h): (LuaTable, f32, f32)| {
                this.set("maxResizeWidth", l)?;
                this.set("maxResizeHeight", h)?;
                Ok(())
            })?)?;
            frame.set("SetMinResize", creer_methode(lua, |_, (this, l, h): (LuaTable, f32, f32)| {
                this.set("minResizeWidth", l)?;
                this.set("minResizeHeight", h)?;
                Ok(())
            })?)?;
            frame.set("EnableMouseWheel", creer_methode(lua, |_, (this, actif): (LuaTable, Option<bool>)| {
                this.set("mouseWheelEnabled", actif.unwrap_or(false))
            })?)?;

            // TSK-650 -- Marges internes du texte d'une `EditBox`.
            // `ChatEdit_UpdateHeader` (`ChatFrame.lua:3627`) decale la saisie
            // vers la droite de la largeur de l'en-tete (« Dire : »), pour que
            // le texte ne s'ecrive pas dessus.
            frame.set("SetTextInsets", creer_methode(lua, 
                |_, (this, gauche, droite, haut, bas): (LuaTable, f32, f32, f32, f32)| {
                    this.set("textInsetLeft", gauche)?;
                    this.set("textInsetRight", droite)?;
                    this.set("textInsetTop", haut)?;
                    this.set("textInsetBottom", bas)?;
                    Ok(())
                })?)?;
            // Une `EditBox` porte sa couleur de texte elle-meme, comme une
            // `FontString` : la saisie prend la teinte du canal courant.
            frame.set("SetTextColor", creer_methode(lua, 
                |_, (this, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                    this.set("colorR", r)?;
                    this.set("colorG", g)?;
                    this.set("colorB", b)?;
                    this.set("colorA", a.unwrap_or(1.0))?;
                    Ok(())
                })?)?;
            frame.set("GetTextColor", creer_methode(lua, |_, this: LuaTable| {
                Ok((
                    this.get::<Option<f32>>("colorR")?.unwrap_or(1.0),
                    this.get::<Option<f32>>("colorG")?.unwrap_or(1.0),
                    this.get::<Option<f32>>("colorB")?.unwrap_or(1.0),
                    this.get::<Option<f32>>("colorA")?.unwrap_or(1.0),
                ))
            })?)?;

            frame.set("GetTextInsets", creer_methode(lua, |_, this: LuaTable| {
                Ok((
                    this.get::<Option<f32>>("textInsetLeft")?.unwrap_or(0.0),
                    this.get::<Option<f32>>("textInsetRight")?.unwrap_or(0.0),
                    this.get::<Option<f32>>("textInsetTop")?.unwrap_or(0.0),
                    this.get::<Option<f32>>("textInsetBottom")?.unwrap_or(0.0),
                ))
            })?)?;

            // TSK-650 -- Type d'objet. `FCF_SetWindowColor`
            // (`FloatingChatFrame.lua:835`) teinte chaque texture de la fenetre
            // en branchant sur le type : bouton, texture ou cadre.
            frame.set("GetObjectType", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<String>>("frameType")?.unwrap_or_else(|| "Frame".to_string()))
            })?)?;
            frame.set("IsObjectType", creer_methode(lua, |_, (this, attendu): (LuaTable, String)| {
                Ok(this.get::<Option<String>>("frameType")?.as_deref() == Some(attendu.as_str()))
            })?)?;

            // TSK-650 -- Police du cadre. Un `ScrollingMessageFrame` herite de
            // `FontInstance` : `ChatFrame_ConfigEventHandler`
            // (`ChatFrame.lua:2503`) lit `self:GetFont()` pour n'en changer que
            // la taille. Les valeurs sont celles de la police par defaut tant
            // que le gabarit n'en a pas pose d'autre.
            frame.set("SetFont", creer_methode(lua, |_, (this, fichier, taille, drapeaux): (LuaTable, String, f32, Option<LuaValue>)| {
                this.set("font", fichier)?;
                this.set("fontHeight", taille)?;
                this.set("fontFlags", drapeaux_de_police(drapeaux))?;
                Ok(())
            })?)?;
            // TSK-706 (C) : le cadrage fait partie de la police du cadre
            // (`<FontString justifyH="LEFT"/>` de `ChatFrameTemplate`).
            frame.set("SetJustifyH", creer_methode(lua, |_, (this, j): (LuaTable, String)| {
                this.set("justifyH", j.to_uppercase())
            })?)?;
            frame.set("GetJustifyH", creer_methode(lua, |_, this: LuaTable| {
                this.get::<Option<String>>("justifyH")
            })?)?;
            frame.set("SetJustifyV", creer_methode(lua, |_, (this, j): (LuaTable, String)| {
                this.set("justifyV", j.to_uppercase())
            })?)?;
            frame.set("GetJustifyV", creer_methode(lua, |_, this: LuaTable| {
                this.get::<Option<String>>("justifyV")
            })?)?;
            frame.set("GetFont", creer_methode(lua, |_, this: LuaTable| {
                Ok((
                    this.get::<Option<String>>("font")?.unwrap_or_else(|| "Fonts\\FRIZQT__.TTF".to_string()),
                    this.get::<Option<f32>>("fontHeight")?.unwrap_or(12.0),
                    this.get::<Option<String>>("fontFlags")?.unwrap_or_default(),
                ))
            })?)?;

            // 4. Alpha, ID, Movable, Mouse, Strata, Level
            frame.set("SetAlpha", creer_methode(lua, |_, (this, alpha): (LuaTable, f32)| {
                this.set("alpha", alpha)
            })?)?;
            frame.set("GetAlpha", creer_methode(lua, |_, this: LuaTable| {
                this.get::<f32>("alpha")
            })?)?;
            frame.set("SetID", creer_methode(lua, |_, (this, id): (LuaTable, i32)| {
                this.set("id", id)
            })?)?;
            frame.set("GetID", creer_methode(lua, |_, this: LuaTable| {
                this.get::<i32>("id")
            })?)?;
            frame.set("SetMovable", creer_methode(lua, |_, (this, m): (LuaTable, bool)| {
                this.set("movable", m)
            })?)?;
            frame.set("IsMovable", creer_methode(lua, |_, this: LuaTable| {
                this.get::<bool>("movable")
            })?)?;
            // TSK-650 : les fenetres de discussion se redimensionnent par leur
            // poignee. `FCF_SetWindowDocked` (`FloatingChatFrame.lua:2000`) fige
            // les fenetres ancrees par `SetResizable(false)` des l'`OnLoad`.
            // TSK-706 (D) -- `StartSizing` fige le cadre la ou il est dessine
            // (une ancre BOTTOMLEFT, une taille explicite) puis le designe a
            // l'hote, qui lui transmet le deplacement du curseur
            // (`__quest3d_redimensionner`). `StopMovingOrSizing` le relache.
            // Meme modele que WoWee (`lua_Frame_StartSizing`, `resizeBy`).
            let st_taille = state_cadres.clone();
            frame.set("StartSizing", creer_methode(lua, move |lua, (this, point): (LuaTable, Option<String>)| {
                if !this.get::<Option<bool>>("resizable")?.unwrap_or(false) {
                    return Ok(());
                }
                let Some((x, y, l, h)) = geometrie_resolue_de(&st_taille, &this) else { return Ok(()) };
                let prise = lua.create_table()?;
                prise.set("cadre", this.clone())?;
                prise.set("point", point.unwrap_or_else(|| "BOTTOMRIGHT".into()).to_uppercase())?;
                prise.set("x", x)?;
                prise.set("y", y)?;
                prise.set("l", l)?;
                prise.set("h", h)?;
                lua.globals().set("__redimension", prise)?;
                Ok(())
            })?)?;
            frame.set("StopMovingOrSizing", creer_methode(lua, |lua, _this: LuaTable| {
                lua.globals().set("__redimension", LuaValue::Nil)
            })?)?;
            frame.set("SetResizable", creer_methode(lua, |_, (this, r): (LuaTable, bool)| {
                this.set("resizable", r)
            })?)?;
            frame.set("IsResizable", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<bool>>("resizable")?.unwrap_or(false))
            })?)?;
            // Marges de la zone ou le cadre peut etre traine, et memorisation
            // de la position par le joueur. Quest3D ne deplace pas encore les
            // cadres a la souris : on retient les valeurs, l'important est que
            // l'`OnLoad` de chaque fenetre de discussion aille au bout (TSK-650).
            frame.set("SetClampRectInsets", creer_methode(lua, |_, (this, l, r, t, b): (LuaTable, f32, f32, f32, f32)| {
                this.set("clampRectInsets", vec![l, r, t, b])
            })?)?;
            frame.set("SetUserPlaced", creer_methode(lua, |_, (this, p): (LuaTable, bool)| {
                this.set("userPlaced", p)
            })?)?;
            frame.set("IsUserPlaced", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<bool>>("userPlaced")?.unwrap_or(false))
            })?)?;
            frame.set("EnableMouse", creer_methode(lua, |_, (this, e): (LuaTable, bool)| {
                this.set("enableMouse", e)?;
                this.set("__enableMouseExplicite", true)
            })?)?;
            frame.set("IsMouseEnabled", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<bool>>("enableMouse")?.unwrap_or(false))
            })?)?;
            // TSK-584 : `TargetFrame_OnLoad` retrecit sa zone cliquable des sa
            // premiere moitie. Sans ces accesseurs, l'`OnLoad` s'arretait la et
            // le cadre naissait sans sa cible de cible ni sa barre
            // d'incantation. Les marges sont rangees telles quelles ; le
            // test de survol ne les lit pas encore (TSK-600).
            frame.set("SetHitRectInsets", creer_methode(lua, |_, (this, gauche, droite, haut, bas): (LuaTable, f32, f32, f32, f32)| {
                this.set("hitRectInsets", vec![gauche, droite, haut, bas])
            })?)?;
            frame.set("GetHitRectInsets", creer_methode(lua, |_, this: LuaTable| {
                let marges = this.get::<Option<Vec<f32>>>("hitRectInsets").ok().flatten().unwrap_or_default();
                let lire = |i: usize| marges.get(i).copied().unwrap_or(0.0);
                Ok((lire(0), lire(1), lire(2), lire(3)))
            })?)?;
            frame.set("SetToplevel", creer_methode(lua, |_, (this, t): (LuaTable, bool)| {
                this.set("toplevel", t)
            })?)?;
            frame.set("IsToplevel", creer_methode(lua, |_, this: LuaTable| {
                this.get::<bool>("toplevel")
            })?)?;
            frame.set("SetFrameStrata", creer_methode(lua, |_, (this, s): (LuaTable, String)| {
                this.set("frameStrata", s.to_uppercase())
            })?)?;
            frame.set("GetFrameStrata", creer_methode(lua, |_, this: LuaTable| {
                this.get::<String>("frameStrata")
            })?)?;
            frame.set("SetFrameLevel", creer_methode(lua, |_, (this, l): (LuaTable, i32)| {
                let ancien = this.get::<Option<i32>>("frameLevel")?.unwrap_or(0);
                this.set("frameLevel", l)?;
                decaler_niveau(&this, l - ancien);
                Ok(())
            })?)?;
            frame.set("GetFrameLevel", creer_methode(lua, |_, this: LuaTable| {
                this.get::<i32>("frameLevel")
            })?)?;

            // TSK-542 : `Raise`/`Lower` posent le cadre au-dessus (ou en
            // dessous) de ses voisins de meme strate. `UpdateUIPanelPositions`
            // appelle `frame:Raise()` sur le panneau qu'elle vient de placer :
            // sans la methode, l'ouverture de n'importe quel panneau
            // s'interrompait la. Un compteur monotone suffit a rendre l'ordre
            // demande — le dernier eleve passe devant les precedents — sans
            // parcourir l'arene depuis Lua.
            frame.set("Raise", creer_methode(lua, |lua, this: LuaTable| {
                let globals = lua.globals();
                let niveau = globals.get::<Option<i32>>("__WOW_NIVEAU_ELEVE__")?.unwrap_or(100) + 1;
                globals.set("__WOW_NIVEAU_ELEVE__", niveau)?;
                let ancien = this.get::<Option<i32>>("frameLevel")?.unwrap_or(0);
                this.set("frameLevel", niveau)?;
                decaler_niveau(&this, niveau - ancien);
                Ok(())
            })?)?;
            frame.set("Lower", creer_methode(lua, |_, this: LuaTable| {
                this.set("frameLevel", 0)
            })?)?;

            // 5. Points & Layout
            frame.set("SetPoint", creer_methode(lua, |lua, args: LuaMultiValue| {
                let cible = cible_en_table(&args);
                let (this, point, rel_to, rel_point, ox, oy) = parse_set_point_args(args)?;
                let points: LuaTable = this.get("__points")?;
                let pt_info = lua.create_table()?;
                pt_info.set("point", point.clone())?;
                pt_info.set("relativeTo", rel_to)?;
                    pt_info.set("relativeTable", cible)?;
                pt_info.set("relativePoint", rel_point)?;
                pt_info.set("offsetX", ox)?;
                pt_info.set("offsetY", oy)?;
                // Une ancre du même nom remplace la précédente, elle ne s'y ajoute
                // pas — c'est la règle de WoW, et le FrameXML s'appuie dessus :
                // `MoneyFrame_Update` repositionne `...GoldButtonText` sans passer
                // par `ClearAllPoints`. En empilant, l'ancienne ancre l'emportait
                // et le chiffre restait posé sur la pièce.
                let existing = (1..=points.raw_len()).find(|&i| {
                    points
                        .get::<LuaTable>(i)
                        .and_then(|p| p.get::<String>("point"))
                        .map(|p| p == point)
                        .unwrap_or(false)
                });
                points.set(existing.unwrap_or(points.raw_len() + 1), pt_info)?;
                Ok(())
            })?)?;

            frame.set("SetAllPoints", creer_methode(lua, |_, (this, target): (LuaTable, Option<LuaValue>)| {
                let clear_fn: LuaFunction = this.get("ClearAllPoints")?;
                let _ = clear_fn.call::<()>(this.clone());
                let set_fn: LuaFunction = this.get("SetPoint")?;
                let _ = set_fn.call::<()>((this.clone(), "TOPLEFT", target.clone(), "TOPLEFT", 0.0f32, 0.0f32));
                let _ = set_fn.call::<()>((this, "BOTTOMRIGHT", target, "BOTTOMRIGHT", 0.0f32, 0.0f32));
                Ok(())
            })?)?;

            frame.set("ClearAllPoints", creer_methode(lua, |lua, this: LuaTable| {
                this.set("__points", lua.create_table()?)?;
                Ok(())
            })?)?;

            frame.set("GetNumPoints", creer_methode(lua, |_, this: LuaTable| {
                let points: LuaTable = this.get("__points")?;
                Ok(points.raw_len())
            })?)?;

            // TSK-675 : `Blizzard_CombatLog_AdjustCombatLogHeight` relit l'ancre
            // `TOPLEFT` du journal pour la redescendre de la hauteur de sa barre
            // de filtres. Absente, la methode interrompait le recalage et la
            // barre se posait sur les onglets. Comme dans le client, le cadre de
            // reference est rendu comme objet, et un nom est resolu.
            frame.set("GetPoint", creer_methode(lua, |lua, (this, index): (LuaTable, Option<usize>)| {
                let points: LuaTable = this.get("__points")?;
                let Some(p) = points.get::<Option<LuaTable>>(index.unwrap_or(1))? else {
                    return Ok(LuaMultiValue::new());
                };
                let relatif = match p.get::<LuaValue>("relativeTo")? {
                    LuaValue::String(nom) => lua
                        .globals()
                        .get::<Option<LuaTable>>(nom.to_str()?.to_string())?
                        .map(LuaValue::Table)
                        .unwrap_or(LuaValue::Nil),
                    autre => autre,
                };
                Ok(LuaMultiValue::from_vec(vec![
                    p.get("point")?,
                    relatif,
                    p.get("relativePoint")?,
                    p.get("offsetX")?,
                    p.get("offsetY")?,
                ]))
            })?)?;

            // 6. Scripts & Handlers
            frame.set("SetScript", creer_methode(lua, |lua, (this, handler_name, func): (LuaTable, String, Option<LuaFunction>)| {
                let scripts: LuaTable = this.get("__scripts")?;
                if handler_name.eq_ignore_ascii_case("OnUpdate") {
                    let globals = lua.globals();
                    let onupdate_frames: LuaTable = match globals.get("__ONUPDATE_FRAMES__") {
                        Ok(t) => t,
                        Err(_) => {
                            let t = lua.create_table()?;
                            globals.set("__ONUPDATE_FRAMES__", t.clone())?;
                            t
                        }
                    };
                    if func.is_some() {
                        onupdate_frames.set(this.clone(), true)?;
                    } else {
                        onupdate_frames.set(this.clone(), mlua::Value::Nil)?;
                    }
                }
                // Comme le client (et WoWee, `framexml_emitter.cpp`) : un cadre
                // qui porte un script de souris veut la souris, sauf
                // `EnableMouse` explicite. Retour du 27/09 : les jauges du
                // joueur (`TextStatusBar`, OnEnter sans `enableMouse`) ne
                // montraient jamais leur texte au survol.
                const SCRIPTS_SOURIS: [&str; 7] =
                    ["OnEnter", "OnLeave", "OnMouseDown", "OnMouseUp", "OnDragStart", "OnReceiveDrag", "OnClick"];
                if func.is_some()
                    && SCRIPTS_SOURIS.iter().any(|s| s.eq_ignore_ascii_case(&handler_name))
                    && this.get::<Option<bool>>("__enableMouseExplicite")?.is_none()
                {
                    this.set("enableMouse", true)?;
                }
                scripts.set(handler_name, func)?;
                Ok(())
            })?)?;

            frame.set("GetScript", creer_methode(lua, |_, (this, handler_name): (LuaTable, String)| {
                let scripts: LuaTable = this.get("__scripts")?;
                scripts.get::<Option<LuaFunction>>(handler_name.as_str())
            })?)?;

            // TSK-565 : `SetAttribute`/`GetAttribute` manquaient aux 89 méthodes
            // de cadre, alors que toute la barre d'action Lua repose dessus.
            frame.set("SetAttribute", creer_methode(lua, |_, (this, name, value): (LuaTable, String, LuaValue)| {
                let attributes: LuaTable = this.get("__attributes")?;
                attributes.set(name.as_str(), value.clone())?;
                // TSK-595 : le client declenche `OnAttributeChanged` a chaque
                // appel, meme quand la valeur ne change pas. Le filtrer taisait
                // le second `createframes = true` des menus deroulants, donc
                // l'agrandissement au-dela de huit boutons.
                let scripts: LuaTable = this.get("__scripts")?;
                if let Some(func) = scripts.get::<Option<LuaFunction>>("OnAttributeChanged")? {
                    func.call::<()>((this.clone(), name, value))?;
                }
                Ok(())
            })?)?;

            // TSK-586 : le client accepte deux formes. `GetAttribute("nom")` lit
            // l'attribut tel quel ; `GetAttribute(prefixe, nom, suffixe)` suit la
            // chaine des « attributs modifies » des gabarits securises, qui
            // encode le modificateur et le bouton (`shift-type1`). Seule la
            // premiere existait : `SecureButton_GetModifiedAttribute` appelait la
            // seconde, recevait nil, et tout clic sur un bouton d'action
            // s'arretait avant meme de connaitre son type d'action.
            frame.set("GetAttribute", creer_methode(lua, |_, (this, a, b, c): (LuaTable, LuaValue, Option<String>, Option<LuaValue>)| {
                let attributes: LuaTable = this.get("__attributes")?;
                let Some(name) = b else {
                    let nom = match a {
                        LuaValue::String(s) => s.to_str()?.to_owned(),
                        _ => return Ok(LuaValue::Nil),
                    };
                    return attributes.get::<LuaValue>(nom.as_str());
                };

                let texte = |v: &LuaValue| -> String {
                    match v {
                        LuaValue::String(s) => s.to_str().map(|s| s.to_owned()).unwrap_or_default(),
                        _ => String::new(),
                    }
                };
                let prefixe = texte(&a);
                let suffixe = c.as_ref().map(texte).unwrap_or_default();

                // Ordre de resolution du client : du plus precis au plus general,
                // l'etoile tenant lieu de joker sur le modificateur puis sur le
                // bouton.
                for cle in [
                    format!("{prefixe}{name}{suffixe}"),
                    format!("*{name}{suffixe}"),
                    format!("{prefixe}{name}*"),
                    format!("*{name}*"),
                    name.clone(),
                ] {
                    let valeur = attributes.get::<LuaValue>(cle.as_str())?;
                    if !valeur.is_nil() {
                        return Ok(valeur);
                    }
                }
                Ok(LuaValue::Nil)
            })?)?;

            frame.set("HookScript", creer_methode(lua, |lua, (this, handler_name, hook): (LuaTable, String, LuaFunction)| {
                let scripts: LuaTable = this.get("__scripts")?;
                if handler_name.eq_ignore_ascii_case("OnUpdate") {
                    let globals = lua.globals();
                    let onupdate_frames: LuaTable = match globals.get("__ONUPDATE_FRAMES__") {
                        Ok(t) => t,
                        Err(_) => {
                            let t = lua.create_table()?;
                            globals.set("__ONUPDATE_FRAMES__", t.clone())?;
                            t
                        }
                    };
                    onupdate_frames.set(this.clone(), true)?;
                }
                let existing = scripts.get::<Option<LuaFunction>>(handler_name.as_str())?;
                if let Some(orig) = existing {
                    let chained = creer_methode(lua, move |_lua, args: LuaMultiValue| {
                        orig.call::<()>(args.clone())?;
                        hook.call::<()>(args)?;
                        Ok(())
                    })?;
                    scripts.set(handler_name, chained)?;
                } else {
                    scripts.set(handler_name, hook)?;
                }
                Ok(())
            })?)?;

            // 7. Event handling
            let d = disp.clone();
            let fn_name = frame_name.clone();
            frame.set("RegisterEvent", creer_methode(lua, move |_, (_this, event): (LuaTable, String)| {
                d.write().register_event(&fn_name, &event);
                Ok(())
            })?)?;

            let d = disp.clone();
            let fn_name = frame_name.clone();
            frame.set("UnregisterEvent", creer_methode(lua, move |_, (_this, event): (LuaTable, String)| {
                d.write().unregister_event(&fn_name, &event);
                Ok(())
            })?)?;

            let d = disp.clone();
            let fn_name = frame_name.clone();
            frame.set("UnregisterAllEvents", creer_methode(lua, move |_, _this: LuaTable| {
                d.write().unregister_all_events(&fn_name);
                Ok(())
            })?)?;

            let d = disp.clone();
            let fn_name = frame_name.clone();
            frame.set("IsEventRegistered", creer_methode(lua, move |_, (_this, event): (LuaTable, String)| {
                let subscribers = d.read().get_subscribers(&event);
                Ok(subscribers.contains(&fn_name))
            })?)?;

            // TSK-573 : un bouton n'accepte que les clics declares. Celui qui
            // ne prend pas le gauche (l'en-tete du suivi, `RightButtonUp`
            // seul) laisse un appui gauche au cadre qui le porte : c'est par
            // lui qu'on le deplace.
            frame.set("RegisterForClicks", creer_methode(lua, |_, (this, clics): (LuaTable, LuaMultiValue)| {
                let gauche = clics.iter().any(|c| match c {
                    LuaValue::String(s) => s.to_str().map(|s| s.starts_with("LeftButton") || s.starts_with("Any")).unwrap_or(false),
                    _ => false,
                });
                this.set("__clicsGauches", gauche)
            })?)?;
            frame.set("RegisterForDrag", creer_methode(lua, |_, (_this, _clicks): (LuaTable, LuaMultiValue)| {
                Ok(())
            })?)?;

            // TSK-936 suite : groupes d'animation (api/compat_addons.rs).
            frame.set("CreateAnimationGroup", creer_un_groupe_d_animation(lua)?)?;

            // 8. Primitives : CreateTexture
            let st_textures = state_cadres.clone();
            frame.set("CreateTexture", creer_methode(lua, move |lua, (this, name, layer): (LuaTable, Option<String>, Option<String>)| {
                let tex = lua.create_table()?;
                tex.set_metatable(Some(metatable_du_type(lua, "Texture")?));
                tex.set("type", "Texture")?;
                tex.set("frameType", "Texture")?;
                tex.set("GetObjectType", creer_methode(lua, |_, _: LuaTable| Ok("Texture".to_string()))?)?;
                tex.set("IsObjectType", creer_methode(lua, |_, (_, attendu): (LuaTable, String)| Ok(attendu == "Texture"))?)?;
                let parent_name = nom_pour_parent(&this);
                let tex_name = match name {
                    Some(n) if n.to_ascii_lowercase().contains("$parent") => remplacer_parent(&n, &parent_name),
                    Some(n) => n,
                    None => "".into(),
                };
                tex.set("name", tex_name.clone())?;
                tex.set("__name", tex_name.clone())?;
                tex.set("texturePath", "")?;
                tex.set("__parent", this.clone())?;
                tex.set("isShown", true)?;
                tex.set("alpha", 1.0f32)?;
                tex.set("width", 0.0f32)?;
                tex.set("height", 0.0f32)?;
                tex.set("layer", layer.unwrap_or_else(|| "ARTWORK".into()))?;
                tex.set("blendMode", "BLEND")?;

                if !tex_name.is_empty() {
                    let _ = lua.globals().set(tex_name.as_str(), tex.clone());
                }

                tex.set("GetName", creer_methode(lua, |_, t: LuaTable| Ok(nom_public_de_region(&t)))?)?;
                tex.set("GetParent", creer_methode(lua, |_, t: LuaTable| t.get::<Option<LuaTable>>("__parent"))?)?;
                // TSK-544 : `QuestInfo_Display` deplace ses textes vers le
                // cadre defilant du panneau ; la region doit changer de liste.
                tex.set("SetParent", creer_methode(lua, |lua, (t, new_parent): (LuaTable, Option<LuaTable>)| {
                    changer_de_parent(lua, &t, new_parent, "__regions")
                })?)?;
                
                // TSK-587 : `SetTexture(nil)` efface la texture, ce dont WoW se
                // sert pour vider une case de sac. En exigeant une chaîne, on
                // levait une erreur sur la première case vide et
                // `ContainerFrame_Update` s'arrêtait là : aucune des cases
                // suivantes ne recevait son icône. Une couleur unie
                // (`SetTexture(r, g, b)`) efface de même le chemin.
                tex.set("SetTexture", creer_methode(lua, |_, (t, args): (LuaTable, LuaMultiValue)| {
                    // TSK-935 : `SetTexture(chemin)`, `SetTexture(r, g, b[, a])` (aplat, 3.3.5)
                    // ou `SetTexture(fileDataID)` (clients recents, Ace3) -- l'identifiant est
                    // garde tel quel en chaine, le rendu ne saura pas le resoudre mais le
                    // getter rend bien quelque chose, comme le client.
                    // TSK-1032 : l'aplat se range dans `colorR..colorA`, ce que lit l'export
                    // (`gui_host`), qui dessine alors un rectangle plein. Il etait range sous
                    // `vertexColor`, que personne ne lit : tous les fonds poses ainsi
                    // (armurerie, inspecteur) restaient transparents. Un chemin pose ensuite
                    // efface l'aplat, sinon l'image serait teinte par l'ancienne couleur.
                    let mut it = args.iter();
                    let premier = it.next();
                    if !matches!(premier, Some(LuaValue::Number(_)) | Some(LuaValue::Integer(_))) && t.get::<bool>("__aplat").unwrap_or(false) {
                        for cle in ["colorR", "colorG", "colorB", "colorA", "__aplat"] {
                            t.set(cle, LuaValue::Nil)?;
                        }
                    }
                    match (premier, args.len()) {
                        (Some(LuaValue::String(s)), _) => t.set("texturePath", s.to_str()?.to_owned())?,
                        // TSK-1299 : `SetTexture(fileID, "REPEAT", "CLAMP", ...)` n'est pas un aplat : trois nombres au moins.
                        (Some(LuaValue::Number(_)) | Some(LuaValue::Integer(_)), n) if n >= 3 && args.iter().take(3).all(|v| matches!(v, LuaValue::Number(_) | LuaValue::Integer(_))) => {
                            let v: Vec<f32> = args.iter().filter_map(|v| match v { LuaValue::Number(x) => Some(*x as f32), LuaValue::Integer(x) => Some(*x as f32), _ => None }).collect();
                            t.set("texturePath", "")?;
                            t.set("colorR", v[0])?;
                            t.set("colorG", v[1])?;
                            t.set("colorB", v[2])?;
                            t.set("colorA", v.get(3).copied().unwrap_or(1.0))?;
                            t.set("__aplat", true)?;
                        }
                        // TSK-1299 : un FileDataID (carte du monde 4.4, icones) se lit `fdid:<n>` dans le client.
                        (Some(LuaValue::Integer(n)), _) => t.set("texturePath", format!("fdid:{n}"))?,
                        (Some(LuaValue::Number(n)), _) => t.set("texturePath", format!("fdid:{}", *n as i64))?,
                        _ => t.set("texturePath", "")?,
                    }
                    Ok(())
                })?)?;
                // TSK-1299 : une texture est lue a l'affichage, donc toujours « chargee » (carte du monde 4.4).
                tex.set("IsObjectLoaded", creer_methode(lua, |_, _t: LuaTable| Ok(true))?)?;
                tex.set("GetTexture", creer_methode(lua, |_, t: LuaTable| {
                    // Une texture vide vaut nil pour Lua, pas la chaîne vide :
                    // le FrameXML teste `if (texture) then`.
                    let p = t.get::<String>("texturePath").unwrap_or_default();
                    Ok(if p.is_empty() { None } else { Some(p) })
                })?)?;

                // TSK-1291 : formes a quatre valeurs (gauche, droite, haut, bas) et a huit (coins UL, LL, UR, LR, utilisees
                // par le backdrop 4.4) ; voir `decoupe_de_huit_valeurs`.
                tex.set("SetTexCoord", creer_methode(lua, |_, (t, v): (LuaTable, LuaVariadic<f32>)| {
                    let (l, r, top, b, tourne) = match v.len() {
                        8 => decoupe_de_huit_valeurs([v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]]),
                        n if n >= 4 => (v[0], v[1], v[2], v[3], false),
                        _ => return Ok(()),
                    };
                    t.set("texCoordL", l)?;
                    t.set("texCoordR", r)?;
                    t.set("texCoordT", top)?;
                    t.set("texCoordB", b)?;
                    t.set("texRot90", tourne)?;
                    Ok(())
                })?)?;
                // TSK-587 : le calque décide de l'ordre de dessin des régions
                // d'un même cadre, il doit donc rester modifiable après coup
                // (`PlayerFrame.lua`, `GameTime.lua`, `TutorialFrame.lua`).
                tex.set("SetDrawLayer", creer_methode(lua, |_, (t, layer, sublevel): (LuaTable, String, Option<i32>)| {
                    t.set("drawSubLevel", sublevel.unwrap_or(0))?;
                    t.set("layer", layer)?;
                    Ok(())
                })?)?;
                // TSK-1296 : couche et sous-niveau, comme le client (la barre d'etat 4.4 pose son remplissage un cran au-dessus).
                tex.set("GetDrawLayer", creer_methode(lua, |_, t: LuaTable| Ok((t.get::<Option<String>>("layer")?.unwrap_or_else(|| "ARTWORK".into()), t.get::<Option<i32>>("drawSubLevel")?.unwrap_or(0))))?)?;

                tex.set("GetTexCoord", creer_methode(lua, |_, t: LuaTable| {
                    let l = t.get::<f32>("texCoordL").unwrap_or(0.0);
                    let r = t.get::<f32>("texCoordR").unwrap_or(1.0);
                    let top = t.get::<f32>("texCoordT").unwrap_or(0.0);
                    let b = t.get::<f32>("texCoordB").unwrap_or(1.0);
                    Ok((l, r, top, b))
                })?)?;

                tex.set("SetVertexColor", creer_methode(lua, |_, (t, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                    t.set("colorR", r)?;
                    t.set("colorG", g)?;
                    t.set("colorB", b)?;
                    t.set("colorA", a.unwrap_or(1.0))?;
                    Ok(())
                })?)?;
                tex.set("GetVertexColor", creer_methode(lua, |_, t: LuaTable| {
                    let r = t.get::<f32>("colorR").unwrap_or(1.0);
                    let g = t.get::<f32>("colorG").unwrap_or(1.0);
                    let b = t.get::<f32>("colorB").unwrap_or(1.0);
                    let a = t.get::<f32>("colorA").unwrap_or(1.0);
                    Ok((r, g, b, a))
                })?)?;

                tex.set("SetAlpha", creer_methode(lua, |_, (t, a): (LuaTable, f32)| {
                    t.set("alpha", a)
                })?)?;
                tex.set("GetAlpha", creer_methode(lua, |_, t: LuaTable| {
                    t.get::<f32>("alpha")
                })?)?;
                // TSK-578 : `SetItemButtonDesaturated` grise l'icône d'un objet
                // verrouillé, sur chaque mise à jour d'emplacement équipé.
                tex.set("SetDesaturated", creer_methode(lua, |_, (t, d): (LuaTable, Option<bool>)| {
                    t.set("desaturated", d.unwrap_or(false))
                })?)?;
                tex.set("IsDesaturated", creer_methode(lua, |_, t: LuaTable| {
                    t.get::<bool>("desaturated").or(Ok(false))
                })?)?;

                tex.set("SetBlendMode", creer_methode(lua, |_, (t, m): (LuaTable, String)| {
                    t.set("blendMode", m.to_uppercase())
                })?)?;
                tex.set("GetBlendMode", creer_methode(lua, |_, t: LuaTable| {
                    t.get::<String>("blendMode")
                })?)?;

                tex.set("SetWidth", creer_methode(lua, |_, (t, w): (LuaTable, f32)| t.set("width", w))?)?;
                tex.set("GetWidth", creer_methode(lua, |_, t: LuaTable| t.get::<f32>("width"))?)?;
                tex.set("SetHeight", creer_methode(lua, |_, (t, h): (LuaTable, f32)| t.set("height", h))?)?;
                tex.set("GetHeight", creer_methode(lua, |_, t: LuaTable| t.get::<f32>("height"))?)?;
                tex.set("SetSize", creer_methode(lua, |_, (t, w, h): (LuaTable, f32, f32)| {
                    t.set("width", w)?;
                    t.set("height", h)?;
                    Ok(())
                })?)?;

                tex.set("Show", creer_methode(lua, |_, t: LuaTable| t.set("isShown", true))?)?;
                tex.set("Hide", creer_methode(lua, |_, t: LuaTable| t.set("isShown", false))?)?;
                tex.set("IsShown", creer_methode(lua, |_, t: LuaTable| t.get::<bool>("isShown"))?)?;
                // `IsVisible` : montre et tous ses parents aussi (`CombatFeedback`
                // l'appelle sur un texte, retour du 28/09).
                tex.set("IsVisible", creer_methode(lua, |_, r: LuaTable| {
                    if !r.get::<Option<bool>>("isShown")?.unwrap_or(true) {
                        return Ok(false);
                    }
                    match r.get::<Option<LuaTable>>("__parent")? {
                        Some(p) => match p.get::<Option<LuaFunction>>("IsVisible")? {
                            Some(f) => f.call::<bool>(p),
                            None => Ok(true),
                        },
                        None => Ok(true),
                    }
                })?)?;

                let tex_points = lua.create_table()?;
                tex.set("__points", tex_points)?;
                tex.set("SetPoint", creer_methode(lua, |lua, args: LuaMultiValue| {
                    let cible = cible_en_table(&args);
                    let (t, point, rel_to, rel_point, ox, oy) = parse_set_point_args(args)?;
                    let points: LuaTable = t.get("__points")?;
                    let pt_info = lua.create_table()?;
                    pt_info.set("point", point.clone())?;
                    pt_info.set("relativeTo", rel_to)?;
                    pt_info.set("relativeTable", cible)?;
                    pt_info.set("relativePoint", rel_point)?;
                    pt_info.set("offsetX", ox)?;
                    pt_info.set("offsetY", oy)?;
                    // TSK-761 : une ancre du meme nom remplace la precedente (regle de WoW, deja
                    // suivie pour les cadres) ; `WorldMapHighlight` se repose a chaque survol.
                    let existante = (1..=points.raw_len()).find(|&i| {
                        points
                            .get::<LuaTable>(i)
                            .and_then(|p| p.get::<String>("point"))
                            .map(|p| p == point)
                            .unwrap_or(false)
                    });
                    points.set(existante.unwrap_or(points.raw_len() + 1), pt_info)?;
                    Ok(())
                })?)?;
                tex.set("SetAllPoints", creer_methode(lua, |_, (t, target): (LuaTable, Option<LuaValue>)| {
                    let set_fn: LuaFunction = t.get("SetPoint")?;
                    let _ = set_fn.call::<()>((t.clone(), "TOPLEFT", target.clone(), "TOPLEFT", 0.0f32, 0.0f32));
                    let _ = set_fn.call::<()>((t, "BOTTOMRIGHT", target, "BOTTOMRIGHT", 0.0f32, 0.0f32));
                    Ok(())
                })?)?;
                tex.set("ClearAllPoints", creer_methode(lua, |lua, t: LuaTable| {
                    t.set("__points", lua.create_table()?)
                })?)?;

                // Ajouter à la liste des régions de la frame
                poser_bords(lua, &tex, &st_textures)?;
                let regions: LuaTable = this.get("__regions")?;
                let _ = regions.set(regions.raw_len() + 1, tex.clone());
                tex.set("CreateAnimationGroup", creer_un_groupe_d_animation(lua)?)?;
                peupler_le_prototype(&metatable_du_type(lua, "Texture")?, &tex)?;

                Ok(tex)
            })?)?;

            // 9. Méthodes FontString
            let st_textes = state_cadres.clone();
            frame.set("CreateFontString", creer_methode(lua, move |lua, (this, name, layer, gabarit): (LuaTable, Option<String>, Option<String>, Option<LuaValue>)| {
                // TSK-936 : un gabarit qui n'est pas une chaine (ElvUI passe un cadre) est ignore.
                let gabarit: Option<String> = match gabarit {
                    Some(LuaValue::String(s)) => Some(s.to_str()?.to_string()),
                    _ => None,
                };
                let fs = lua.create_table()?;
                fs.set_metatable(Some(metatable_du_type(lua, "FontString")?));
                fs.set("type", "FontString")?;
                fs.set("frameType", "FontString")?;
                fs.set("GetObjectType", creer_methode(lua, |_, _: LuaTable| Ok("FontString".to_string()))?)?;
                // TSK-544 : `SetAlphaGradient(debut, longueur)` fait apparaitre
                // le texte de quete lettre a lettre et rend vrai tant que le
                // debut du degrade n'a pas atteint la fin du texte ;
                // `QuestInfoFadingFrame_OnUpdate` attend le faux pour montrer
                // les objectifs et reactiver « Accepter ». Le degrade n'est pas
                // dessine : le texte est entier, seule la duree est tenue.
                fs.set("SetAlphaGradient", creer_methode(lua, |_, (f, debut): (LuaTable, f64)| {
                    let longueur = f.get::<Option<String>>("text")?.map_or(0, |t| t.chars().count());
                    Ok(debut < longueur as f64)
                })?)?;
                // Comme les textures : `GameTimeFrame_OnLoad` recale le texte
                // de son bouton (TSK-541).
                fs.set("SetDrawLayer", creer_methode(lua, |_, (t, layer, sublevel): (LuaTable, String, Option<i32>)| {
                    t.set("drawSubLevel", sublevel.unwrap_or(0))?;
                    t.set("layer", layer)
                })?)?;
                fs.set("GetDrawLayer", creer_methode(lua, |_, t: LuaTable| Ok((t.get::<Option<String>>("layer")?, t.get::<Option<i32>>("drawSubLevel")?.unwrap_or(0))))?)?;
                fs.set("IsObjectType", creer_methode(lua, |_, (_, attendu): (LuaTable, String)| Ok(attendu == "FontString"))?)?;
                let parent_name = nom_pour_parent(&this);
                let fs_name = match name {
                    Some(n) if n.to_ascii_lowercase().contains("$parent") => remplacer_parent(&n, &parent_name),
                    Some(n) => n,
                    None => "".into(),
                };
                fs.set("name", fs_name.clone())?;
                fs.set("__name", fs_name.clone())?;
                fs.set("text", "")?;
                fs.set("font", "Fonts\\FRIZQT__.TTF")?;
                fs.set("fontHeight", 12.0f32)?;
                fs.set("fontFlags", "")?;
                fs.set("__parent", this.clone())?;
                fs.set("isShown", true)?;
                fs.set("alpha", 1.0f32)?;
                fs.set("width", 0.0f32)?;
                fs.set("height", 0.0f32)?;
                fs.set("layer", layer.unwrap_or_else(|| "ARTWORK".into()))?;
                fs.set("justifyH", "CENTER")?;
                fs.set("justifyV", "MIDDLE")?;

                // TSK-620 : le gabarit, enfin lu. Il est applique apres les
                // valeurs par defaut et avant l'enregistrement global, pour que
                // le FrameXML puisse encore le surcharger a la main juste
                // apres, comme dans le client.
                if let Some(gabarit) = gabarit {
                    if let Some(police) = resoudre_police(lua, &LuaValue::String(lua.create_string(&gabarit)?)) {
                        appliquer_police(&fs, &police)?;
                        // TSK-628 : retenir *de qui* la police vient, pas
                        // seulement ses valeurs. `GetFontObject` doit rendre
                        // l'objet d'origine, et un libelle ne dit pas d'ou
                        // viennent sa taille et sa couleur.
                        fs.set("fontObject", gabarit.clone())?;
                    } else {
                        log::debug!(
                            "TSK-620 : gabarit de police « {gabarit} » inconnu pour {fs_name}, \
                             les valeurs par defaut restent"
                        );
                    }
                }

                // TSK-1344 : un texte declare par le cadre sous le nom global d'un texte que son gabarit lui a deja
                // donne (`FriendsFrameTitleText` du XML 4.4, en plus du `$parentTitleText` de `ButtonFrameTemplate`)
                // ne prend pas ce nom : le nom reste au texte du gabarit, place en haut du cadre. Sinon le titre (et le
                // nom de la guilde) s'ecrivait dans le second, ancre sous le cadre, derriere les onglets.
                let deja_au_parent = !fs_name.is_empty()
                    && lua
                        .globals()
                        .get::<Option<LuaTable>>(fs_name.as_str())
                        .ok()
                        .flatten()
                        .and_then(|t| t.get::<Option<LuaTable>>("__parent").ok().flatten())
                        .is_some_and(|p| p == this);
                if deja_au_parent {
                    log::info!("[framexml] {fs_name} : nom deja porte par un texte du meme cadre (gabarit), garde au premier");
                } else if !fs_name.is_empty() {
                    let _ = lua.globals().set(fs_name.as_str(), fs.clone());
                }

                fs.set("GetName", creer_methode(lua, |_, f: LuaTable| Ok(nom_public_de_region(&f)))?)?;
                fs.set("GetParent", creer_methode(lua, |_, f: LuaTable| f.get::<Option<LuaTable>>("__parent"))?)?;
                // TSK-544 : `QuestInfo_Display` deplace ses textes vers le
                // cadre defilant du panneau ; la region doit changer de liste.
                fs.set("SetParent", creer_methode(lua, |lua, (f, new_parent): (LuaTable, Option<LuaTable>)| {
                    changer_de_parent(lua, &f, new_parent, "__regions")
                })?)?;

                // TSK-584 : `SetText(nil)` efface le texte dans le client, il ne
                // leve pas d'erreur. `UnitFrame_Update` s'en sert des qu'une
                // unite n'existe pas : `GetUnitName("target")` rend `nil` sans
                // cible. Exiger une chaine interrompait l'`OnLoad` du
                // TargetFrame, qui naissait alors sans cible de cible ni barre
                // d'incantation.
                fs.set("SetText", creer_methode(lua, |_, (f, text): (LuaTable, Option<LuaValue>)| {
                    let texte = match text {
                        Some(LuaValue::String(s)) => s.to_str()?.to_owned(),
                        Some(LuaValue::Integer(n)) => n.to_string(),
                        Some(LuaValue::Number(n)) => n.to_string(),
                        _ => String::new(),
                    };
                    f.set("text", texte)?;
                    Ok(())
                })?)?;
                fs.set("GetText", creer_methode(lua, |_, f: LuaTable| {
                    f.get::<String>("text")
                })?)?;
                // TSK-542 palier C : `PaperDollFrame_SetLevel` pose l'entete par
                // `CharacterLevelText:SetFormattedText(PLAYER_LEVEL, ...)`. Sans
                // cette methode l'erreur tombait avant la ligne du titre, et la
                // fiche gardait le texte de secours du XML (« Level level race
                // class »). C'est `string.format` applique au texte du widget.
                fs.set("SetFormattedText", creer_methode(lua, |lua, args: LuaMultiValue| {
                    let mut args = args.into_iter();
                    let widget = LuaTable::from_lua(args.next().unwrap_or(LuaValue::Nil), lua)?;
                    let format: LuaFunction =
                        lua.globals().get::<LuaTable>("string")?.get("format")?;
                    let texte: String = format.call(LuaMultiValue::from_iter(args))?;
                    widget.set("text", texte)?;
                    Ok(())
                })?)?;

                fs.set("SetFont", creer_methode(lua, |_, (f, font, size, flags): (LuaTable, String, f32, Option<LuaValue>)| {
                    f.set("font", font)?;
                    f.set("fontHeight", size)?;
                    f.set("fontFlags", drapeaux_de_police(flags))?;
                    Ok(())
                })?)?;
                fs.set("GetFont", creer_methode(lua, |_, f: LuaTable| {
                    let font = f.get::<String>("font").unwrap_or_default();
                    let size = f.get::<f32>("fontHeight").unwrap_or(12.0);
                    let flags = f.get::<String>("fontFlags").unwrap_or_default();
                    Ok((font, size, flags))
                })?)?;

                // TSK-1038 : interligne d'une `FontString` (`spacing` du XML). `WorldMapFrame_OnLoad`
                // le lit pour mesurer les objectifs de quete (`WorldMapFrame.lua:114`) ; absent, tout
                // l'`OnLoad` de la carte du monde s'arretait la. Garde, pas encore applique au rendu.
                fs.set("SetSpacing", creer_methode(lua, |_, (f, v): (LuaTable, Option<f32>)| f.set("spacing", v.unwrap_or(0.0)))?)?;
                fs.set("GetSpacing", creer_methode(lua, |_, f: LuaTable| Ok(f.get::<Option<f32>>("spacing")?.unwrap_or(0.0)))?)?;

                fs.set("SetTextColor", creer_methode(lua, |_, (f, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                    f.set("colorR", r)?;
                    f.set("colorG", g)?;
                    f.set("colorB", b)?;
                    f.set("colorA", a.unwrap_or(1.0))?;
                    Ok(())
                })?)?;
                // TSK-586 : une FontString est une région colorable comme une
                // texture. `ActionButton_Update` grise le raccourci d'un bouton
                // hors de portée par `SetVertexColor`, et l'absence de cette
                // méthode interrompait l'`OnLoad` des douze boutons d'action —
                // donc l'attribut `type` du clic sécurisé n'était jamais posé.
                fs.set("SetVertexColor", creer_methode(lua, |_, (f, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                    f.set("colorR", r)?;
                    f.set("colorG", g)?;
                    f.set("colorB", b)?;
                    f.set("colorA", a.unwrap_or(1.0))?;
                    Ok(())
                })?)?;
                fs.set("GetTextColor", creer_methode(lua, |_, f: LuaTable| {
                    // TSK-725 : sans couleur posee sur le texte, celle de sa police.
                    let (pr, pg, pb, pa) = (
                        f.get::<Option<f32>>("textColorR")?.unwrap_or(1.0),
                        f.get::<Option<f32>>("textColorG")?.unwrap_or(1.0),
                        f.get::<Option<f32>>("textColorB")?.unwrap_or(1.0),
                        f.get::<Option<f32>>("textColorA")?.unwrap_or(1.0),
                    );
                    let r = f.get::<f32>("colorR").unwrap_or(pr);
                    let g = f.get::<f32>("colorG").unwrap_or(pg);
                    let b = f.get::<f32>("colorB").unwrap_or(pb);
                    let a = f.get::<f32>("colorA").unwrap_or(pa);
                    Ok((r, g, b, a))
                })?)?;

                // TSK-583 : le champ `alpha` existait, sans accesseur. L'`OnLoad`
                // de `PlayerFrameGroupIndicator` estompe ses quatre regions, et
                // s'interrompait sur le libelle, seul a ne pas etre une texture.
                fs.set("SetAlpha", creer_methode(lua, |_, (f, a): (LuaTable, f32)| {
                    f.set("alpha", a.clamp(0.0, 1.0))
                })?)?;
                fs.set("GetAlpha", creer_methode(lua, |_, f: LuaTable| {
                    Ok(f.get::<f32>("alpha").unwrap_or(1.0))
                })?)?;

                fs.set("SetJustifyH", creer_methode(lua, |_, (f, j): (LuaTable, String)| {
                    f.set("justifyH", j.to_uppercase())
                })?)?;
                fs.set("GetJustifyH", creer_methode(lua, |_, f: LuaTable| {
                    f.get::<String>("justifyH")
                })?)?;

                fs.set("SetJustifyV", creer_methode(lua, |_, (f, j): (LuaTable, String)| {
                    f.set("justifyV", j.to_uppercase())
                })?)?;
                fs.set("GetJustifyV", creer_methode(lua, |_, f: LuaTable| {
                    f.get::<String>("justifyV")
                })?)?;

                fs.set("SetShadowColor", creer_methode(lua, |_, (f, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                    f.set("shadowR", r)?;
                    f.set("shadowG", g)?;
                    f.set("shadowB", b)?;
                    f.set("shadowA", a.unwrap_or(1.0))?;
                    Ok(())
                })?)?;
                fs.set("SetShadowOffset", creer_methode(lua, |_, (f, x, y): (LuaTable, f32, f32)| {
                    f.set("shadowOffsetX", x)?;
                    f.set("shadowOffsetY", y)?;
                    Ok(())
                })?)?;
                // TSK-1297 : le grimoire 4.4 lit l'ombre d'un nom de sort pour la decaler a l'etat desactive.
                fs.set("GetShadowOffset", creer_methode(lua, |_, f: LuaTable| {
                    Ok((f.get::<Option<f32>>("shadowOffsetX")?.unwrap_or(0.0), f.get::<Option<f32>>("shadowOffsetY")?.unwrap_or(0.0)))
                })?)?;

                // TSK-620 : l'objet de police est resolu, pas seulement retenu.
                // Le champ `fontObject` reste pose pour qui veut le relire ;
                // ce sont les proprietes effectives qui changent l'affichage.
                fs.set("SetFontObject", creer_methode(lua, |lua, (f, police): (LuaTable, LuaValue)| {
                    if let Some(source) = resoudre_police(lua, &police) {
                        appliquer_police(&f, &source)?;
                    }
                    f.set("fontObject", police)
                })?)?;

                // TSK-628 : `ReputationFrame_Update` rend sa couleur d'origine
                // a la case « en sommeil » par
                // `texte:SetTextColor(texte:GetFontObject():GetTextColor())`.
                // Sans accesseur, l'appel mourait au milieu du
                // rafraichissement, et la liste s'arretait a la ligne en cours.
                fs.set("GetFontObject", creer_methode(lua, |lua, f: LuaTable| {
                    let police = f.get::<LuaValue>("fontObject").unwrap_or(LuaValue::Nil);
                    Ok(resoudre_police(lua, &police))
                })?)?;

                fs.set("SetWidth", creer_methode(lua, |_, (f, w): (LuaTable, f32)| f.set("width", w))?)?;
                fs.set("GetWidth", creer_methode(lua, |_, f: LuaTable| {
                    let w = f.get::<f32>("width").unwrap_or(0.0);
                    if w > 0.0 {
                        Ok(w)
                    } else {
                        let text = f.get::<Option<String>>("text").ok().flatten().unwrap_or_default();
                        Ok((strip_color_codes_char_count(&text) as f32) * 7.0)
                    }
                })?)?;
                fs.set("GetTextWidth", creer_methode(lua, |_, f: LuaTable| {
                    let text = f.get::<Option<String>>("text").ok().flatten().unwrap_or_default();
                    Ok((strip_color_codes_char_count(&text) as f32) * 7.0)
                })?)?;
                fs.set("SetHeight", creer_methode(lua, |_, (f, h): (LuaTable, f32)| f.set("height", h))?)?;
                // TSK-1145 : sans hauteur imposee, le client rend celle du texte enroule (StaticPopup_Resize
                // en tire la hauteur de la boite ; 0 posait les boutons sur le texte).
                fs.set("GetHeight", creer_methode(lua, |_, f: LuaTable| {
                    let hauteur = f.get::<Option<f32>>("height").ok().flatten().unwrap_or(0.0);
                    let texte = f.get::<Option<String>>("text").ok().flatten().unwrap_or_default();
                    if hauteur > 0.0 || texte.is_empty() {
                        return Ok(hauteur);
                    }
                    let largeur = f.get::<Option<f32>>("width").ok().flatten().unwrap_or(0.0);
                    let taille = f.get::<Option<f32>>("fontHeight").ok().flatten().unwrap_or(14.0);
                    let police = f.get::<Option<String>>("font").ok().flatten();
                    Ok(hauteur_enroulee_du_texte(&texte, largeur, taille, police.as_deref()))
                })?)?;
                fs.set("GetStringWidth", creer_methode(lua, |_, f: LuaTable| {
                    let text = f.get::<Option<String>>("text").ok().flatten().unwrap_or_default();
                    Ok((strip_color_codes_char_count(&text) as f32) * 7.0)
                })?)?;
                // 4.4 : largeur sans la limite du cadre ; ici la meme estimation.
                fs.set("GetUnboundedStringWidth", fs.get::<LuaValue>("GetStringWidth")?)?;

                // TSK-670 : la hauteur reelle quand le texte s'enroule. Une
                // largeur imposee sans hauteur, c'est la facon du FrameXML de
                // dire « enroule ici » ; le texte prend alors autant de lignes
                // qu'il en faut. Repondre 14 dans ce cas faisait croire une
                // ligne la ou l'ecran en dessinait trois.
                fs.set("GetStringHeight", creer_methode(lua, |_, f: LuaTable| {
                    let largeur = f.get::<Option<f32>>("width").ok().flatten().unwrap_or(0.0);
                    let texte = f.get::<Option<String>>("text").ok().flatten().unwrap_or_default();
                    let taille = f.get::<Option<f32>>("fontHeight").ok().flatten().unwrap_or(14.0);
                    let police = f.get::<Option<String>>("font").ok().flatten();
                    Ok(hauteur_enroulee_du_texte(&texte, largeur, taille, police.as_deref()))
                })?)?;
                // TSK-1301 : hauteur d'une ligne (taille de la police) ; le cadre de discussion 4.4 en tire son interligne.
                fs.set("GetLineHeight", creer_methode(lua, |_, f: LuaTable| Ok(f.get::<Option<f32>>("fontHeight").ok().flatten().unwrap_or(14.0)))?)?;
                fs.set("SetSize", creer_methode(lua, |_, (f, w, h): (LuaTable, f32, f32)| {
                    f.set("width", w)?;
                    f.set("height", h)?;
                    Ok(())
                })?)?;

                // Un texte montre ou cache change l'ecran : les familles
                // suivies par generation se reexportent (texte des jauges au
                // survol, retour du 27/09).
                fs.set("Show", creer_methode(lua, |lua, f: LuaTable| {
                    if f.get::<Option<bool>>("isShown")? != Some(true) {
                        marquer_affichage_change(lua, &f)?;
                    }
                    f.set("isShown", true)
                })?)?;
                fs.set("Hide", creer_methode(lua, |lua, f: LuaTable| {
                    if f.get::<Option<bool>>("isShown")? != Some(false) {
                        marquer_affichage_change(lua, &f)?;
                    }
                    f.set("isShown", false)
                })?)?;
                fs.set("IsShown", creer_methode(lua, |_, f: LuaTable| f.get::<bool>("isShown"))?)?;
                // `IsVisible` : montre et tous ses parents aussi (`CombatFeedback`
                // l'appelle sur un texte, retour du 28/09).
                fs.set("IsVisible", creer_methode(lua, |_, r: LuaTable| {
                    if !r.get::<Option<bool>>("isShown")?.unwrap_or(true) {
                        return Ok(false);
                    }
                    match r.get::<Option<LuaTable>>("__parent")? {
                        Some(p) => match p.get::<Option<LuaFunction>>("IsVisible")? {
                            Some(f) => f.call::<bool>(p),
                            None => Ok(true),
                        },
                        None => Ok(true),
                    }
                })?)?;

                let fs_points = lua.create_table()?;
                fs.set("__points", fs_points)?;
                fs.set("SetPoint", creer_methode(lua, |lua, args: LuaMultiValue| {
                    let cible = cible_en_table(&args);
                    let (f, point, rel_to, rel_point, ox, oy) = parse_set_point_args(args)?;
                    let points: LuaTable = f.get("__points")?;
                    let pt_info = lua.create_table()?;
                    pt_info.set("point", point.clone())?;
                    pt_info.set("relativeTo", rel_to)?;
                    pt_info.set("relativeTable", cible)?;
                    pt_info.set("relativePoint", rel_point)?;
                    pt_info.set("offsetX", ox)?;
                    pt_info.set("offsetY", oy)?;
                    // Une ancre du meme nom remplace la precedente, comme pour les cadres et les
                    // textures. En s'empilant, celles de `QuestInfo_Display` (journal puis dialogue,
                    // ordres differents) formaient des cycles : parchemin de quete vide.
                    let existante = (1..=points.raw_len()).find(|&i| {
                        points.get::<LuaTable>(i).and_then(|p| p.get::<String>("point")).is_ok_and(|p| p == point)
                    });
                    points.set(existante.unwrap_or(points.raw_len() + 1), pt_info)?;
                    Ok(())
                })?)?;
                fs.set("SetAllPoints", creer_methode(lua, |_, (f, target): (LuaTable, Option<LuaValue>)| {
                    let set_fn: LuaFunction = f.get("SetPoint")?;
                    let _ = set_fn.call::<()>((f.clone(), "TOPLEFT", target.clone(), "TOPLEFT", 0.0f32, 0.0f32));
                    let _ = set_fn.call::<()>((f, "BOTTOMRIGHT", target, "BOTTOMRIGHT", 0.0f32, 0.0f32));
                    Ok(())
                })?)?;
                fs.set("ClearAllPoints", creer_methode(lua, |lua, f: LuaTable| {
                    f.set("__points", lua.create_table()?)
                })?)?;

                poser_bords(lua, &fs, &st_textes)?;
                let regions: LuaTable = this.get("__regions")?;
                let _ = regions.set(regions.raw_len() + 1, fs.clone());
                fs.set("CreateAnimationGroup", creer_un_groupe_d_animation(lua)?)?;
                peupler_le_prototype(&metatable_du_type(lua, "FontString")?, &fs)?;

                Ok(fs)
            })?)?;

            // TSK-544 : le curseur d'un `Slider` (`<ThumbTexture>`). L'hote le
            // place selon la valeur ; ici il n'est que retenu.
            // TSK-936 : un chemin devient une vraie region (ElvUI colore `GetThumbTexture()`).
            frame.set("SetThumbTexture", creer_methode(lua, |_, (this, tex): (LuaTable, LuaValue)| {
                match tex {
                    LuaValue::Table(t) => this.set("__thumbTexture", t),
                    LuaValue::String(_) | LuaValue::Integer(_) | LuaValue::Number(_) => {
                        let region: LuaTable = match this.get::<Option<LuaTable>>("__thumbTexture")? {
                            Some(r) => r,
                            None => {
                                let creer: LuaFunction = this.get("CreateTexture")?;
                                let r: LuaTable = creer.call((this.clone(), LuaValue::Nil, "ARTWORK"))?;
                                this.set("__thumbTexture", r.clone())?;
                                r
                            }
                        };
                        let poser: LuaFunction = region.get("SetTexture")?;
                        poser.call::<()>((region, tex))
                    }
                    _ => this.set("__thumbTexture", LuaValue::Nil),
                }
            })?)?;
            frame.set("GetThumbTexture", creer_methode(lua, |_, this: LuaTable| {
                this.get::<LuaValue>("__thumbTexture")
            })?)?;
            // 10. Méthodes StatusBar
            frame.set("minVal", 0.0f32)?;
            frame.set("maxVal", 100.0f32)?;
            frame.set("val", 100.0f32)?;
            frame.set("SetMinMaxValues", creer_methode(lua, |_, (this, min, max): (LuaTable, f32, f32)| {
                this.set("minVal", min)?;
                this.set("maxVal", max)?;
                Ok(())
            })?)?;
            // TSK-542 : pas d'un `StatusBar` mais d'un `Slider` — la barre de
            // defilement des listes a recyclage. `HybridScrollFrame_OnLoad`
            // l'appelle sur sa barre : absente, elle emportait tout le reste de
            // l'`OnLoad`, dont le calcul des boutons.
            // Pas absent (option sans `valueStep`) : le pas courant reste.
            frame.set("SetValueStep", creer_methode(lua, |_, (this, pas): (LuaTable, Option<f32>)| {
                let Some(pas) = pas else { return Ok(()) };
                this.set("valueStep", pas)
            })?)?;
            frame.set("GetValueStep", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<f32>>("valueStep")?.unwrap_or(1.0))
            })?)?;
            frame.set("GetMinMaxValues", creer_methode(lua, |_, this: LuaTable| {
                let min = this.get::<f32>("minVal").unwrap_or(0.0);
                let max = this.get::<f32>("maxVal").unwrap_or(100.0);
                Ok((min, max))
            })?)?;
            // TSK-544 : borne par `SetMinMaxValues` et annonce par
            // `OnValueChanged` quand la valeur change, comme le client. La
            // barre de defilement ne transmettait rien a sa fenetre.
            // TSK-716 : seul le curseur d'une glissiere depend de la valeur a
            // l'export. Une `StatusBar` (barre d'incantation, jauges) change de
            // valeur a chaque image : marquer l'affichage faisait reconstruire
            // toutes les familles ouvertes a chaque image (60 -> 9 FPS).
            let glissiere = ftype.eq_ignore_ascii_case("Slider");
            frame.set("SetValue", creer_methode(lua, move |lua, (this, val): (LuaTable, Option<f32>)| {
                // Sans valeur (CVar inconnu), le client ne bouge pas la glissiere.
                let Some(val) = val else { return Ok(()) };
                let min = this.get::<Option<f32>>("minVal")?.unwrap_or(0.0);
                let max = this.get::<Option<f32>>("maxVal")?.unwrap_or(100.0).max(min);
                let borne = val.clamp(min, max);
                let avant = this.get::<Option<f32>>("val")?;
                this.set("val", borne)?;
                if avant != Some(borne) {
                    // TSK-652 : le curseur d'une glissiere se place d'apres sa
                    // valeur : reexporter la famille.
                    if glissiere {
                        marquer_affichage_change(lua, &this)?;
                    }
                    appeler_script(&this, "OnValueChanged", borne)?;
                }
                Ok(())
            })?)?;
            frame.set("GetValue", creer_methode(lua, |_, this: LuaTable| {
                this.get::<f32>("val")
            })?)?;
            frame.set("SetStatusBarColor", creer_methode(lua, |_, (this, r, g, b, a): (LuaTable, f32, f32, f32, Option<f32>)| {
                this.set("barColorR", r)?;
                this.set("barColorG", g)?;
                this.set("barColorB", b)?;
                this.set("barColorA", a.unwrap_or(1.0))?;
                Ok(())
            })?)?;
            // TSK-936 : un chemin, un objet Texture (le FrameXML passe `$parentBar`), un
            // `fileDataID` ou une couleur `(r, g, b[, a])`.
            frame.set("SetStatusBarTexture", creer_methode(lua, |_, args: LuaMultiValue| {
                let mut args = args.into_iter();
                let this: LuaTable = match args.next() {
                    Some(LuaValue::Table(t)) => t,
                    _ => return Ok(()),
                };
                let texture = args.next().unwrap_or(LuaValue::Nil);
                // `(r, g, b[, a])` ou `(chemin, "BORDER")` : les nombres qui suivent sont une couleur.
                let nombre = |v: Option<LuaValue>| v.and_then(|v| v.as_f32());
                let (g, b, a) = (nombre(args.next()), nombre(args.next()), nombre(args.next()));
                match texture {
                    LuaValue::String(s) => this.set("barTexture", s)?,
                    LuaValue::Table(t) => {
                        if let Ok(Some(chemin)) = t.get::<Option<String>>("texturePath") {
                            this.set("barTexture", chemin)?;
                        }
                        this.set("barTextureObjet", t)?;
                    }
                    LuaValue::Integer(i) => this.set("barTexture", i.to_string())?,
                    LuaValue::Number(r) => match (g, b) {
                        (Some(g), Some(b)) => this.set("barColor", vec![r as f32, g, b, a.unwrap_or(1.0)])?,
                        _ => this.set("barTexture", (r as i64).to_string())?,
                    },
                    _ => {}
                }
                Ok(())
            })?)?;

            // 11. Méthodes Button
            //
            // TSK-578 : ces quatre textures ne se résumaient qu'à une chaîne rangée
            // dans un champ. Or WoW en fait de véritables régions, nommées
            // `<Bouton>NormalTexture` et publiées dans `_G` : le FrameXML d'origine
            // les relit ainsi (`_G[self:GetName().."NormalTexture"]:SetWidth(50)`
            // dans `BagSlotButtonTemplate`). Sans région réelle, l'`OnLoad` des
            // emplacements de sacs s'interrompait avant de les rendre opérants.
            //
            // Le champ chaîne est conservé en parallèle : `gui_host` y lit le
            // chemin de texture du bouton pour le rendu.
            //
            // TSK-645 : les deux textures de coche (`CheckedTexture`) suivent la
            // meme mecanique, a une difference pres — leur region se cree a la
            // demande. Le compilateur ne lit pas encore l'element XML
            // `<CheckedTexture>`, et le FrameXML fait suivre l'appel du getter
            // sans jamais verifier (`button:GetCheckedTexture():SetTexCoord(...)`
            // dans `LFGFrame.lua`, `PlayerSpecTab_OnLoad` dans les talents) :
            // rendre `nil` interrompait l'`OnLoad` a cet appel.
            for (setter, getter, field, suffix, a_la_demande) in [
                // TSK-936 : champs internes prefixes : `bouton.normalTexture` est un champ que les
                // addons posent eux-memes (LibActionButton y garde la region).
                ("SetNormalTexture", "GetNormalTexture", "__normalTexture", "NormalTexture", false),
                ("SetPushedTexture", "GetPushedTexture", "__pushedTexture", "PushedTexture", false),
                ("SetHighlightTexture", "GetHighlightTexture", "__highlightTexture", "HighlightTexture", false),
                ("SetDisabledTexture", "GetDisabledTexture", "__disabledTexture", "DisabledTexture", false),
                ("SetCheckedTexture", "GetCheckedTexture", "__checkedTexture", "CheckedTexture", true),
                (
                    "SetDisabledCheckedTexture",
                    "GetDisabledCheckedTexture",
                    "__disabledCheckedTexture",
                    "DisabledCheckedTexture",
                    true,
                ),
            ] {
                let region_field = format!("{field}Region");
                let rf = region_field.clone();
                frame.set(setter, creer_methode(lua, move |_, (this, path): (LuaTable, LuaValue)| {
                    let resolved = match path {
                        LuaValue::String(ref s) => Some(s.to_str()?.to_string()),
                        LuaValue::Table(ref t) => t.get::<Option<String>>("texturePath").ok().flatten(),
                        // TSK-935 : fileDataID des clients recents, garde en chaine.
                        LuaValue::Integer(n) => Some(n.to_string()),
                        LuaValue::Number(n) => Some(format!("{}", n as i64)),
                        _ => None,
                    };
                    let Some(resolved) = resolved else { return Ok(()) };
                    this.set(field, resolved.clone())?;

                    // TSK-587 : les textures d'état (enfoncé, survolé, désactivé)
                    // ne se montrent que pendant l'interaction correspondante,
                    // que le moteur n'implémente pas. Dessinées en permanence,
                    // elles recouvraient l'icône de l'objet : `ButtonHilight-Square`
                    // est un carré noir opaque, censé n'être combiné en mode
                    // additif qu'au survol. D'où des cases de sac noires alors
                    // que l'icône était bien posée. Le parseur XML applique
                    // depuis toujours la même règle.
                    let etat_interaction = suffix != "NormalTexture";

                    // Une région déjà construite (cas du FrameXML, qui déclare
                    // `<NormalTexture name="$parentNormalTexture">`) est adoptée telle
                    // quelle : la recréer perdrait sa taille et ses ancres.
                    if let LuaValue::Table(ref given) = path {
                        if etat_interaction {
                            given.set("__etatInteraction", true)?;
                        }
                        // TSK-1431 : la coche se dessine sur l'icone (`NormalTexture`), comme dans le client, meme
                        // declaree avant elle (gabarit `CharacterCreateIconButtonTemplate` : halo du choix de race
                        // et de classe, cache sous l'icone a calque egal).
                        if a_la_demande && given.get::<Option<String>>("layer")?.is_none_or(|l| l.eq_ignore_ascii_case("ARTWORK")) {
                            given.set("layer", "OVERLAY")?;
                        }
                        this.set(&*rf, given.clone())?;
                        return Ok(());
                    }

                    // Créer la région à la première pose, la réutiliser ensuite :
                    // `_G` doit garder la même table d'un appel à l'autre.
                    let region: LuaTable = match this.get::<Option<LuaTable>>(&*rf)? {
                        Some(existing) => existing,
                        None => {
                            let create: LuaFunction = this.get("CreateTexture")?;
                            let region: LuaTable =
                                create.call((this.clone(), format!("$parent{suffix}"), "ARTWORK"))?;
                            if etat_interaction {
                                region.set("__etatInteraction", true)?;
                            }
                            this.set(&*rf, region.clone())?;
                            region
                        }
                    };
                    let set_texture: LuaFunction = region.get("SetTexture")?;
                    set_texture.call::<()>((region, resolved))?;
                    Ok(())
                })?)?;

                let rf = region_field.clone();
                frame.set(getter, creer_methode(lua, move |_, this: LuaTable| {
                    let existante = this.get::<LuaValue>(&*rf)?;
                    if !a_la_demande || !existante.is_nil() {
                        return Ok(existante);
                    }
                    let create: LuaFunction = this.get("CreateTexture")?;
                    let region: LuaTable =
                        create.call((this.clone(), format!("$parent{suffix}"), "ARTWORK"))?;
                    region.set("__etatInteraction", true)?;
                    this.set(&*rf, region.clone())?;
                    Ok(LuaValue::Table(region))
                })?)?;
            }
            // TSK-1348 : variantes « atlas » des textures d'etat (interface 4.4 : `LFGRoleButtonTemplate_OnLoad` pose
            // l'icone de role par `SetNormalAtlas`). Meme region que `SetNormalTexture`..., a laquelle on applique
            // `SetAtlas` ; sans elles l'appel etait muet et les boutons de role restaient invisibles.
            for (setter, field, suffix) in [
                ("SetNormalAtlas", "__normalTexture", "NormalTexture"),
                ("SetPushedAtlas", "__pushedTexture", "PushedTexture"),
                ("SetHighlightAtlas", "__highlightTexture", "HighlightTexture"),
                ("SetDisabledAtlas", "__disabledTexture", "DisabledTexture"),
            ] {
                let rf = format!("{field}Region");
                frame.set(setter, creer_methode(lua, move |_, (this, atlas, taille): (LuaTable, Option<String>, LuaValue)| {
                    let Some(atlas) = atlas else { return Ok(()) };
                    let (region, nouvelle): (LuaTable, bool) = match this.get::<Option<LuaTable>>(&*rf)? {
                        Some(existing) => (existing, false),
                        None => {
                            let create: LuaFunction = this.get("CreateTexture")?;
                            let region: LuaTable = create.call((this.clone(), format!("$parent{suffix}"), "ARTWORK"))?;
                            if suffix != "NormalTexture" {
                                region.set("__etatInteraction", true)?;
                            }
                            this.set(&*rf, region.clone())?;
                            (region, true)
                        }
                    };
                    if let Ok(set_atlas) = region.get::<LuaFunction>("SetAtlas") {
                        set_atlas.call::<()>((region.clone(), atlas, taille))?;
                    }
                    // Une region creee ici couvre le bouton (celle du XML garde ses ancres).
                    if nouvelle {
                        if let Ok(tout) = region.get::<LuaFunction>("SetAllPoints") {
                            tout.call::<()>((region, this.clone()))?;
                        }
                    }
                    Ok(())
                })?)?;
            }
            // TSK-593 -- Surbrillance verrouillee. `UIDropDownMenu_Refresh`
            // l'emploie sur chaque entree pour marquer la ligne choisie.
            frame.set("LockHighlight", creer_methode(lua, |_, this: LuaTable| {
                this.set("highlightLocked", true)
            })?)?;
            frame.set("UnlockHighlight", creer_methode(lua, |_, this: LuaTable| {
                this.set("highlightLocked", false)
            })?)?;
            frame.set("IsHighlightLocked", creer_methode(lua, |_, this: LuaTable| {
                this.get::<Option<bool>>("highlightLocked").map(|v| v.unwrap_or(false))
            })?)?;
            frame.set("Enable", creer_methode(lua, |_, this: LuaTable| {
                this.set("enabled", true)
            })?)?;
            frame.set("Disable", creer_methode(lua, |_, this: LuaTable| {
                this.set("enabled", false)
            })?)?;
            frame.set("IsEnabled", creer_methode(lua, |_, this: LuaTable| {
                this.get::<Option<bool>>("enabled").map(|v| v.unwrap_or(true))
            })?)?;
            // `SetButtonState` / `GetButtonState` : "NORMAL", "PUSHED" ou "DISABLED".
            //
            // TSK-578 : `MainMenuMicroButton_SetPushed` l'appelle sur chaque
            // `OnMouseDown` des micro-boutons, et le `OnMouseUp` relit l'état pour
            // savoir s'il doit relâcher. Sans elles, tout appui sur la barre de
            // menus finissait en erreur, des deux côtés du clic.
            //
            // Le second paramètre de WoW (`lockButtonState`) n'a d'effet que sur
            // le survol, que l'on ne dessine pas : on le retient sans l'utiliser.
            frame.set("SetButtonState", creer_methode(lua, 
                |_, (this, state, locked): (LuaTable, String, Option<bool>)| {
                    this.set("buttonState", state)?;
                    this.set("buttonStateLocked", locked.unwrap_or(false))
                })?)?;
            frame.set("GetButtonState", creer_methode(lua, |_, this: LuaTable| {
                this.get::<Option<String>>("buttonState")
                    .map(|v| v.unwrap_or_else(|| "NORMAL".into()))
            })?)?;
            // `SetChecked` / `GetChecked` : l'état enfoncé d'un `CheckButton`.
            //
            // TSK-578 : `BagSlotButton_UpdateChecked` le pose en fin de tout clic
            // et de tout dépôt sur un emplacement de sac, pour montrer que le sac
            // correspondant est ouvert. Son absence interrompait `OnReceiveDrag`
            // — le sac partait bien, mais le gestionnaire finissait en erreur.
            //
            // WoW accepte un booléen comme un nombre, et rend `1` ou `nil`, forme
            // dont le FrameXML dépend (`if self:GetChecked() then`).
            frame.set("SetChecked", creer_methode(lua, |lua, (this, checked): (LuaTable, LuaValue)| {
                // Une chaine est lue comme un nombre, comme le client :
                // `SpellButton_UpdateSelection` passe "false" et "true", et le
                // grimoire du client n'est jamais coche. Lue comme vraie,
                // "false" cochait tous les boutons et le halo additif
                // `CheckButtonHilight`, dessine opaque, cachait leurs icones.
                let on = match &checked {
                    LuaValue::Nil => false,
                    LuaValue::Boolean(b) => *b,
                    LuaValue::String(s) => s.to_str().ok().and_then(|s| s.trim().parse::<f64>().ok()).is_some_and(|n| n != 0.0),
                    other => other.as_integer().map(|n| n != 0).unwrap_or(true),
                };
                // TSK-652 : la coche se dessine d'apres l'etat : la famille
                // doit etre reexportee.
                if this.get::<Option<bool>>("checked")?.unwrap_or(false) != on {
                    marquer_affichage_change(lua, &this)?;
                }
                this.set("checked", on)
            })?)?;
            frame.set("GetChecked", creer_methode(lua, |_, this: LuaTable| {
                let on = this.get::<Option<bool>>("checked")?.unwrap_or(false);
                Ok(if on { Some(1u32) } else { None })
            })?)?;
            // `SetText` sur un bouton pose le libellé de sa chaîne de texte,
            // `$parentText` — c'est elle qui est dessinée, pas le bouton.
            //
            // TSK-578 : sans cette propagation, `MoneyFrame_Update` appelait bien
            // `goldButton:SetText(12)`, mais `ContainerFrame1MoneyFrameGoldButtonText`
            // restait vide : trois pièces sans le moindre chiffre sous le sac à dos.
            // Le défaut est général — tout libellé de bouton du FrameXML en dépend.
            // TSK-544 : la chaine du bouton est celle que `SetFontString` a
            // designee (`<ButtonText>`, quel que soit son nom), a defaut
            // `_G[nom.."Text"]`. Les lignes du journal des quetes nomment la
            // leur `$parentNormalText` : leur titre n'atteignait pas l'ecran.
            // TSK-1117 : la police normale posee avant la chaine l'habille aussi (le gabarit compile pose
            // <NormalFont> avant <ButtonText> : « All » des metiers restait centre).
            frame.set("SetFontString", creer_methode(lua, |lua, (this, fs): (LuaTable, LuaValue)| {
                if let (LuaValue::Table(texte), Some(source)) = (&fs, resoudre_police(lua, &this.get::<LuaValue>("normalFontObject")?)) {
                    appliquer_police(texte, &source)?;
                }
                this.set("__fontString", fs)
            })?)?;
            frame.set("SetText", creer_methode(lua, |lua, (this, text): (LuaTable, Option<String>)| {
                let text = text.unwrap_or_default();
                // TSK-936 : `bouton.text = bouton:CreateFontString(...)` est une convention
                // d'addon (ElvUI) ; le champ n'est alors pas a nous et reste intact.
                let actuel = this.get::<LuaValue>("text")?;
                let avant = match &actuel {
                    LuaValue::String(s) => s.to_str()?.to_string(),
                    _ => String::new(),
                };
                if !matches!(actuel, LuaValue::Table(_)) {
                    this.set("text", text.clone())?;
                }
                let mut label = chaine_du_bouton(lua, &this)?;
                // TSK-1117 : un bouton sans <ButtonText> (UIPanelButtonGrayTemplate : « Defaults »
                // des options) recoit, comme dans le client, une chaine implicite centree, habillee
                // par sa police normale (SetFontString).
                let est_bouton = this
                    .get::<Option<String>>("frameType")?
                    .is_some_and(|t| t.eq_ignore_ascii_case("Button") || t.eq_ignore_ascii_case("CheckButton"));
                if label.is_none() && est_bouton && !text.is_empty() {
                    let creer: LuaFunction = this.get("CreateFontString")?;
                    let fs: LuaTable = creer.call((this.clone(), LuaValue::Nil, "OVERLAY"))?;
                    fs.get::<LuaFunction>("SetPoint")?.call::<()>((fs.clone(), "CENTER", this.clone(), "CENTER", 0, 0))?;
                    this.get::<LuaFunction>("SetFontString")?.call::<()>((this.clone(), fs.clone()))?;
                    label = Some(fs);
                }
                if let Some(label) = label {
                    label.set("text", text.clone())?;
                }
                // TSK-550 : une zone de saisie annonce le changement,
                // `isUserInput` faux (`AccountLoginAccountEdit` cache ainsi son
                // texte d'aide quand le compte est pre-rempli).
                let est_saisie = this
                    .get::<Option<String>>("frameType")?
                    .is_some_and(|t| t.eq_ignore_ascii_case("EditBox"));
                if est_saisie && avant != text {
                    // TSK-1356 : en Cata, le client annonce le changement plus tard, pas pendant `SetText` :
                    // `MoneyInputFrame_SetCopper` 4.4 compte ses `expectChanges` apres `SetNumber` (erreur a la
                    // mise en vente sinon). `ajustements_cata.lua` fournit ce report ; WotLK reste immediat.
                    if let Ok(differer) = lua.globals().get::<LuaFunction>("__wow_differer_texte") {
                        differer.call::<()>(this.clone())?;
                        return Ok(());
                    }
                    let scripts: Option<LuaTable> = this.get("__scripts")?;
                    if let Some(f) = scripts.and_then(|s| s.get::<LuaFunction>("OnTextChanged").ok()) {
                        if let Err(e) = f.call::<()>((this.clone(), false)) {
                            log::warn!("[FrameXML] OnTextChanged en echec pour {} : {e}", nom_de_widget(&this).unwrap_or_default());
                        }
                    }
                }
                Ok(())
            })?)?;
            frame.set("GetText", creer_methode(lua, |lua, this: LuaTable| {
                match this.get::<LuaValue>("text")? {
                    LuaValue::String(s) => Ok(s.to_str()?.to_string()),
                    // TSK-1349 : une zone de saisie vide n'a pas de texte ; la chaine `<nom>Text` voisine est son
                    // libelle (`BrowseNameText`, « Nom »), que la recherche de l'hotel des ventes envoyait au serveur.
                    LuaValue::Table(_) | LuaValue::Nil if this.get::<Option<String>>("frameType")?.as_deref() == Some("EditBox") => Ok(String::new()),
                    LuaValue::Table(_) | LuaValue::Nil => Ok(chaine_du_bouton(lua, &this)?
                        .and_then(|fs| fs.get::<Option<String>>("text").ok().flatten())
                        .unwrap_or_default()),
                    autre => Ok(autre.to_string()?),
                }
            })?)?;
            // TSK-544 : `Button:SetFormattedText`, comme la chaine de police
            // (`GossipFrameAvailableQuestsUpdate` titre ainsi ses boutons).
            frame.set("SetFormattedText", creer_methode(lua, |lua, args: LuaMultiValue| {
                let mut args = args.into_iter();
                let widget = LuaTable::from_lua(args.next().unwrap_or(LuaValue::Nil), lua)?;
                let format: LuaFunction = lua.globals().get::<LuaTable>("string")?.get("format")?;
                let texte: String = format.call(LuaMultiValue::from_iter(args))?;
                let set_text: LuaFunction = widget.get("SetText")?;
                set_text.call::<()>((widget, texte))
            })?)?;
            // `Button:GetFontString()` rend la chaine de texte posee par le
            // `<ButtonText name="$parentText">` du gabarit, c'est-a-dire
            // `_G[nom.."Text"]` -- la meme convention que `SetText` juste
            // au-dessus. TSK-650 : l'`OnLoad` des cinq `AutoCompleteButton`
            // s'arretait dessus (`AutoComplete.xml:40`), et la saisie de
            // discussion arrivait sans sa liste de completion.
            frame.set("GetFontString", creer_methode(lua, |lua, this: LuaTable| chaine_du_bouton(lua, &this))?)?;
            // TSK-519 : l'écran de connexion pilote le focus clavier de ses zones
            // de saisie (compte, mot de passe) dès son `OnShow`. L'hôte n'a pas
            // encore de gestion de focus, on se contente de mémoriser l'état sur
            // le widget pour que le parcours Lua aille jusqu'au bout.
            // TSK-671 : le focus ne peut pas rester un simple memo sur la table.
            // L'hote a son propre `GuiFocusState`, qui decide ou va la frappe
            // physique ; tant que les deux ne se parlaient pas,
            // `ChatEdit_ActivateChat` levait `__focus` sans que rien n'ecoute le
            // clavier. La demande est deposee dans une globale que l'hote draine
            // a chaque tour -- et non dans `LuaGameState`, qui appartient a un
            // autre domaine (voir le ticket).
            frame.set("SetFocus", creer_methode(lua, |lua, this: LuaTable| {
                this.set("__focus", true)?;
                if let Some(nom) = nom_de_widget(&this) {
                    lua.globals().set("__focus_demande", nom)?;
                }
                Ok(())
            })?)?;
            frame.set("ClearFocus", creer_methode(lua, |lua, this: LuaTable| {
                this.set("__focus", false)?;
                // La chaine vide vaut « plus personne » : `nil` voudrait dire
                // « rien de demande », ce qui laisserait le focus en place.
                lua.globals().set("__focus_demande", "")
            })?)?;
            frame.set("HasFocus", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<bool>>("__focus")?.unwrap_or(false))
            })?)?;
            // TSK-675 : l'historique de saisie. `ChatEdit_SendText`
            // (`ChatFrame.lua:3655`) y range chaque ligne envoyee ; sans la
            // methode, il s'interrompait juste apres l'envoi, et la zone de
            // saisie ne se refermait jamais -- ni texte efface, ni focus rendu.
            frame.set("AddHistoryLine", creer_methode(lua, |lua, (this, ligne): (LuaTable, String)| {
                let historique: LuaTable = match this.get::<Option<LuaTable>>("__historique")? {
                    Some(h) => h,
                    None => {
                        let h = lua.create_table()?;
                        this.set("__historique", h.clone())?;
                        h
                    }
                };
                historique.raw_set(historique.raw_len() + 1, ligne)?;
                let max = this.get::<Option<usize>>("__historique_max")?.unwrap_or(32);
                while historique.raw_len() > max {
                    let retirer: LuaFunction = lua.globals().get::<LuaTable>("table")?.get("remove")?;
                    retirer.call::<()>((historique.clone(), 1))?;
                }
                Ok(())
            })?)?;
            frame.set("ClearHistory", creer_methode(lua, |lua, this: LuaTable| {
                this.set("__historique", lua.create_table()?)
            })?)?;
            frame.set("SetHistoryLines", creer_methode(lua, |_, (this, n): (LuaTable, usize)| {
                this.set("__historique_max", n)
            })?)?;
            frame.set("GetHistoryLines", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<usize>>("__historique_max")?.unwrap_or(32))
            })?)?;
            frame.set("HighlightText", creer_methode(lua, |_, _: LuaMultiValue| Ok(()))?)?;
            // TSK-547 : zones de saisie numeriques (`TradeSkillInputBox`,
            // quantite a fabriquer). Le nombre est le texte, comme le client.
            frame.set("SetNumber", creer_methode(lua, |lua, (this, n): (LuaTable, LuaValue)| {
                let texte = match n {
                    LuaValue::Integer(i) => i.to_string(),
                    LuaValue::Number(f) => (f as i64).to_string(),
                    _ => String::new(),
                };
                let set_text: LuaFunction = this.get("SetText")?;
                set_text.call::<()>((this, lua.create_string(&texte)?))
            })?)?;
            frame.set("GetNumber", creer_methode(lua, |_, this: LuaTable| {
                let texte = this.get::<Option<String>>("text")?.unwrap_or_default();
                Ok(texte.trim().parse::<i64>().unwrap_or(0))
            })?)?;
            // TSK-548 : position du curseur de saisie. Ce client ecrit
            // toujours en fin de texte : le curseur y est. L'autocompletion
            // du destinataire (`AutoComplete_Update`) la lit a chaque frappe.
            frame.set("GetUTF8CursorPosition", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<String>>("text")?.map_or(0, |t| t.chars().count()))
            })?)?;
            frame.set("GetCursorPosition", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<String>>("text")?.map_or(0, |t| t.len()))
            })?)?;
            frame.set("SetAutoFocus", creer_methode(lua, |_, (this, actif): (LuaTable, bool)| {
                this.set("autoFocus", actif)
            })?)?;
            frame.set("IsAutoFocus", creer_methode(lua, |_, this: LuaTable| {
                Ok(this.get::<Option<bool>>("autoFocus")?.unwrap_or(true))
            })?)?;
            // TSK-1290 : `password="1"` (XML) ou `SetPassword` : la saisie s'affiche masquee (lue par l'export).
            frame.set("SetPassword", creer_methode(lua, |_, (this, actif): (LuaTable, bool)| this.set("isPassword", actif))?)?;
            frame.set("IsPassword", creer_methode(lua, |_, this: LuaTable| Ok(this.get::<Option<bool>>("isPassword")?.unwrap_or(false)))?)?;
            frame.set("SetMaxLetters", creer_methode(lua, |_, (this, n): (LuaTable, u32)| {
                this.set("maxLetters", n)
            })?)?;
            // TSK-779 : `ChatEdit_OnInputLanguageChanged` l'appelle a chaque
            // ouverture de la saisie. Un clavier latin rend « ROMAN ».
            // TSK-721 : c'est la langue de saisie du clavier (IME : ROMAN, KOREAN,
            // CHINESE...), lue en `INPUT_ROMAN` ; la langue parlee est
            // `GetDefaultLanguage` / `editBox.language` (`api/chat.rs`).
            frame.set("GetInputLanguage", creer_methode(lua, |_, _this: LuaTable| {
                Ok("ROMAN")
            })?)?;
            frame.set("SetMaxBytes", creer_methode(lua, |_, (this, n): (LuaTable, u32)| {
                this.set("maxBytes", n)
            })?)?;
            // TSK-936 suite : l'editeur de code de Details releve les limites avant de les lever.
            frame.set("GetMaxBytes", creer_methode(lua, |_, this: LuaTable| Ok(this.get::<Option<u32>>("maxBytes")?.unwrap_or(0)))?)?;
            frame.set("GetMaxLetters", creer_methode(lua, |_, this: LuaTable| Ok(this.get::<Option<u32>>("maxLetters")?.unwrap_or(0)))?)?;
            frame.set("EnableKeyboard", creer_methode(lua, |_, (this, actif): (LuaTable, bool)| {
                this.set("keyboardEnabled", actif)
            })?)?;
            frame.set("GetTextWidth", creer_methode(lua, |_, this: LuaTable| {
                let text = this.get::<Option<String>>("text").ok().flatten().unwrap_or_default();
                Ok((strip_color_codes_char_count(&text) as f32) * 7.0)
            })?)?;
            frame.set("GetStringWidth", creer_methode(lua, |_, this: LuaTable| {
                let text = this.get::<Option<String>>("text").ok().flatten().unwrap_or_default();
                Ok((strip_color_codes_char_count(&text) as f32) * 7.0)
            })?)?;
            // 4.4 : largeur sans la limite du cadre ; ici la meme estimation.
            frame.set("GetUnboundedStringWidth", frame.get::<LuaValue>("GetStringWidth")?)?;

            frame.set("GetTextHeight", creer_methode(lua, |_, _this: LuaTable| {
                Ok(14.0f32)
            })?)?;
            frame.set("GetStringHeight", creer_methode(lua, |_, _this: LuaTable| {
                Ok(14.0f32)
            })?)?;
            frame.set("Click", creer_methode(lua, |lua, (this, button): (LuaTable, Option<String>)| {
                let btn = button.unwrap_or_else(|| "LeftButton".into());
                // TSK-651 : `Click` joue le clic complet, bascule de la case
                // comprise (cf. `LuaEngine::fire_frame_script`).
                let est_case = this
                    .get::<Option<String>>("frameType")?
                    .is_some_and(|t| t.eq_ignore_ascii_case("CheckButton"));
                if est_case && this.get::<Option<bool>>("enabled")? != Some(false) {
                    let coche = this.get::<Option<bool>>("checked")?.unwrap_or(false);
                    this.set("checked", !coche)?;
                    // TSK-1126 : la coche se redessine (comme `SetChecked`).
                    marquer_affichage_change(lua, &this)?;
                }
                let scripts: LuaTable = this.get("__scripts")?;
                if let Ok(on_click) = scripts.get::<LuaFunction>("OnClick") {
                    if let Err(e) = on_click.call::<()>((this.clone(), btn, false)) {
                        log::warn!("[FrameXML] Click en echec pour {} : {e}", nom_de_widget(&this).unwrap_or_default());
                    }
                }
                Ok(())
            })?)?;

            // TSK-1296 : methodes de l'API moderne (4.4) posees sur chaque cadre des sa creation, quel que soit son type
            // (et sa casse, `STATUSBAR`) et meme pendant ses gabarits ; la table n'existe qu'en mode Cata
            // (`interface_moderne::preparer`), WotLK n'a donc aucune methode de plus.
            if let Some(modernes) = lua.globals().get::<Option<LuaTable>>("__QUEST3D_METHODES_MODERNES__")? {
                for paire in modernes.pairs::<LuaValue, LuaValue>() {
                    let (k, v) = paire?;
                    if frame.raw_get::<LuaValue>(k.clone())?.is_nil() {
                        frame.raw_set(k, v)?;
                    }
                }
            }
            // TSK-629 : Attacher une metatable avec __index exposant les méthodes d'origine.
            // Dans WoW FrameXML (ex: Blizzard_TokenUI), du code peut dériver ou écraser
            // une méthode locale (comme `scrollBar.Hide = function(self) ... end`) et invoquer
            // la méthode de base via `getmetatable(self).__index.Hide(self)`.
            let mt = lua.create_table()?;
            let index_tbl = lua.create_table()?;
            for (k, v) in frame.clone().pairs::<LuaValue, LuaValue>().flatten() {
                if matches!(v, LuaValue::Function(_)) {
                    let _ = index_tbl.set(k, v);
                }
            }
            mt.set("__index", index_tbl)?;
            frame.set_metatable(Some(mt));

            // Si le nom est fourni, l'enregistrer dans l'environnement global _G
            if let Some(ref n) = name {
                lua.globals().set(n.as_str(), frame.clone())?;
            }

            // TSK-1011 : 6e argument (compilateur FrameXML) : l'`id` du XML, pose avant le gabarit.
            if let Some(id) = id_xml {
                frame.set("id", id)?;
            }
            // Si des templates sont spécifiés dans `inherits`, les appliquer si disponibles
            if let Some(ref inh_str) = inherits {
                if let Ok(templates) = lua.globals().get::<LuaTable>("__WOW_TEMPLATES__") {
                    for tpl in inh_str.split(',') {
                        let tpl_name = tpl.trim();
                        if let Ok(constructor) = templates.get::<LuaFunction>(tpl_name) {
                            let _ = constructor.call::<()>((frame.clone(), parent_tbl.clone(), frame_name.clone()));
                        }
                    }
                }

                // Le gabarit vient peut-être de poser un `OnLoad`. Mesuré sur
                // les boutons de catégorie du panneau vidéo, créés par
                // `OptionsList_OnLoad` : le script était bien enregistré et le
                // `FontString` bien présent, mais `button.text` restait nil —
                // personne n'appelait le handler.
                if differer_onload != Some(true) {
                    let handler = frame
                        .get::<LuaTable>("__scripts")
                        .and_then(|s| s.get::<LuaFunction>("OnLoad"));
                    if let Ok(handler) = handler {
                        if let Err(e) = handler.call::<()>(frame.clone()) {
                            let nom = frame_name.clone();
                            println!("[FrameXML] OnLoad de gabarit en echec pour {nom} : {e}");
                            crate::releve::noter(format!("OnLoad de gabarit {nom} : {e}"));
                        }
                    }
                }
            }

            let meta = metatable_du_type(lua, &ftype)?;
            frame.set_metatable(Some(meta.clone()));
            // TSK-936 : le prototype du type recoit les methodes du premier cadre cree (le
            // FrameXML appelle `getmetatable(self).__index.SetChecked(self, ...)` pour
            // contourner un crochet, ElvUI etend `getmetatable(cadre).__index`). Les champs
            // propres a chaque cadre restent sur le cadre, qui les masque de toute facon.
            if let Some(index) = meta.get::<Option<LuaTable>>("__index")? {
                if index.raw_get::<LuaValue>("__peuple")?.is_nil() {
                    for paire in frame.pairs::<LuaValue, LuaValue>() {
                        let (cle, valeur) = paire?;
                        if matches!(valeur, LuaValue::Function(_)) && index.raw_get::<LuaValue>(cle.clone())?.is_nil() {
                            index.raw_set(cle, valeur)?;
                        }
                    }
                    index.raw_set("__peuple", true)?;
                }
            }
            // TSK-935 : une infobulle creee par `CreateFrame("GameTooltip", ...)` (DBM-PvP,
            // LibQTip) recoit les methodes de l'infobulle globale (`SetOwner`, `AddLine`,
            // `NumLines`...) et son propre tampon de lignes.
            if ftype.eq_ignore_ascii_case("GameTooltip") {
                // Le modele du moteur, pas `_G.GameTooltip` : quand `GameTooltip.xml` cree le
                // cadre global lui-meme, `_G.GameTooltip` est deja ce cadre encore vide.
                if let Ok(Some(modele)) = lua.globals().get::<Option<LuaTable>>("__QUEST3D_INFOBULLE_MODELE__") {
                    for paire in modele.pairs::<LuaValue, LuaValue>() {
                        let (cle, valeur) = paire?;
                        if matches!(valeur, LuaValue::Function(_)) && frame.raw_get::<LuaValue>(cle.clone())?.is_nil() {
                            frame.raw_set(cle, valeur)?;
                        }
                    }
                    frame.raw_set("lines", lua.create_table()?)?;
                    frame.raw_set("isShown", false)?;
                }
            }
            Ok(frame)
        })?,
    )?;

    // TSK-542 : `UIParent` est construit plus haut à la main, avec une poignée
    // de méthodes. Mesuré en cliquant le micro-bouton du personnage :
    // `ShowUIPanel` finit dans `UpdateUIPanelPositions`, qui lit
    // `UIParent:GetAttribute("TOP_OFFSET")` — absent du stub, et l'ouverture de
    // la fiche s'arrêtait là. Plutôt que d'ajouter la méthode manquante puis la
    // suivante, on le fait naître du même `CreateFrame` que tous les autres
    // cadres : il porte alors le jeu de méthodes complet, une fois pour toutes.
    // Les valeurs propres au cadre racine sont reposées par-dessus.
    let create_frame: LuaFunction = globals.get("CreateFrame")?;
    let ui_parent: LuaTable =
        create_frame.call(("Frame", "UIParent", LuaValue::Nil, LuaValue::Nil, true))?;
    ui_parent.set("width", 1024.0f32)?;
    ui_parent.set("height", 768.0f32)?;
    ui_parent.set("isShown", true)?;
    ui_parent.set(UIPARENT_COMPLET, true)?;
    globals.set("UIParent", ui_parent)?;

    // TSK-645 : le Lua de WoW accepte les specificateurs positionnels
    // (`%1$s`, `%2$s`) que les traducteurs emploient pour changer l'ordre des
    // mots ; Lua 5.1 nu les refuse. `MASTERY_POINTS_SPENT` en porte, et
    // l'ecran des talents s'interrompait sur son premier onglet, dans
    // `SetFormattedText`. On reordonne les arguments avant de passer la main au
    // `string.format` d'origine, qui ne voit plus que du `%s` ordinaire.
    lua.load(
        r#"
        local natif = string.format
        local function reordonner(gabarit, ...)
            -- TSK-1297 : le Lua de WoW accepte aussi `%F` (flottant, comme `%f`), que les chaines 4.4 emploient.
            if type(gabarit) == "string" and gabarit:find("F", 1, true) then
                gabarit = gabarit:gsub("(%%[%-%+ #0]*%d*%.?%d*)F", "%1f")
            end
            if type(gabarit) ~= "string" or not gabarit:find("%%%d+%$") then
                -- TSK-1296 : une valeur manquante (statistique que l'hote ne calcule pas, chaine 4.4 a plus de champs
                -- que les retours 3.3.5) donne 0 au lieu d'arreter tout le script de la fenetre.
                local n = select('#', ...)
                local attendus = 0
                if type(gabarit) == "string" then
                    for spec in gabarit:gmatch("%%[%-%+ #0]*%d*%.?%d*([%a%%])") do
                        if spec ~= "%" then attendus = attendus + 1 end
                    end
                end
                if n < attendus then
                    local a = {...}
                    for i = n + 1, attendus do a[i] = 0 end
                    return natif(gabarit, unpack(a, 1, attendus))
                end
                return natif(gabarit, ...)
            end
            local donnes = {...}
            local ordre = {}
            local propre = gabarit:gsub("%%(%d+)%$", function(i)
                ordre[#ordre + 1] = tonumber(i)
                return "%"
            end)
            local remis = {}
            for rang, source in ipairs(ordre) do
                remis[rang] = donnes[source]
            end
            return natif(propre, unpack(remis))
        end
        string.format = reordonner
        format = reordonner
    "#,
    )
    .set_name("format_positionnel.lua")
    .exec()?;

    // TSK-670 : la version de reference de `__framexml_fire_onload`.
    //
    // Chaque fichier compile en emet une copie, mais sous garde
    // (`if not _G.__framexml_fire_onload`) : la definir ici la rend maitresse
    // partout, sans toucher aux artefacts generes (cf. TSK-661).
    //
    // Ce qu'elle ajoute a la version generee : la liste des `OnLoad` qui ont
    // echoue. Un `OnLoad` qui lit sa geometrie (`FCF_UpdateButtonSide` lit
    // `GetRight()` des sa deuxieme ligne) ne peut pas aboutir au chargement --
    // les bords ne naissent qu'au premier `solve_layout`, apres le montage.
    // L'hote rejoue ces `OnLoad`-la une fois la geometrie connue.
    lua.load(
        r#"
        __framexml_onload_echecs = {}
        function __framexml_fire_onload(frame, name)
            if not frame or not frame.GetScript then return end
            local handler = frame:GetScript("OnLoad")
            if not handler then return end
            local ok, err = pcall(handler, frame)
            if not ok then
                print("[FrameXML] OnLoad en echec pour " .. tostring(name) .. " : " .. tostring(err))
                table.insert(__framexml_onload_echecs, { frame = frame, name = name, err = tostring(err) })
            end
        end

        -- Rejoue les `OnLoad` tombes, et rend le nombre de ceux qui aboutissent
        -- cette fois. Ceux qui echouent encore restent signales mais ne sont pas
        -- remis en file : un `OnLoad` qui ne passe pas avec la geometrie resolue
        -- bute sur autre chose, et le rejouer en boucle n'y changerait rien.
        function __framexml_rejouer_les_onload()
            local echecs = __framexml_onload_echecs
            __framexml_onload_echecs = {}
            local rejoues = 0
            for _, en_echec in ipairs(echecs) do
                local frame = en_echec.frame
                local handler = frame and frame.GetScript and frame:GetScript("OnLoad")
                if handler then
                    local ok, err = pcall(handler, frame)
                    if ok then
                        rejoues = rejoues + 1
                        -- TSK-1117 : un echec rattrape se distingue d'un echec definitif dans le journal.
                        print("[FrameXML] OnLoad rejoue avec succes pour " .. tostring(en_echec.name))
                    else
                        print("[FrameXML] OnLoad toujours en echec pour "
                            .. tostring(en_echec.name) .. " : " .. tostring(err))
                    end
                end
            end
            return rejoues
        end
    "#,
    )
    .set_name("framexml_onload.lua")
    .exec()?;

    Ok(())
}


/// TSK-645 : un cadre n'est pas dessine seul. `Raise` et `SetFrameLevel` ne
/// posaient le niveau que sur le cadre vise, laissant ses descendants au niveau
/// herite a leur creation. `UpdateUIPanelPositions` appelle `Raise()` sur tout
/// panneau ouvert : le fond de `PlayerTalentFrame` montait alors a 101 pendant
/// que ses talents, ses onglets et sa barre de points restaient vers 5, et le
/// fond recouvrait son propre contenu -- le cadre s'ouvrait noir, seules les
/// icones debordant hors de son rectangle restaient visibles. Le client garde
/// les niveaux des enfants *relatifs* a celui du parent ; on propage donc le
/// meme ecart a tout le sous-arbre.
fn decaler_niveau(cadre: &LuaTable, delta: i32) {
    if delta == 0 {
        return;
    }
    let Ok(enfants) = cadre.get::<LuaTable>("__children") else { return };
    for enfant in enfants.sequence_values::<LuaTable>().flatten() {
        let niveau = enfant.get::<Option<i32>>("frameLevel").ok().flatten().unwrap_or(0);
        let _ = enfant.set("frameLevel", niveau + delta);
        decaler_niveau(&enfant, delta);
    }
}

/// TSK-542 palier C : `OnShow` et `OnHide` suivent la **visibilite**, pas le
/// drapeau propre du cadre. `PaperDollFrame` nait affiche sous un
/// `CharacterFrame` cache : ouvrir la fiche fait basculer le parent, et
/// l'enfant devient visible sans que son propre drapeau ne change. Ne
/// declencher que sur le basculement local laissait donc `PaperDollFrame_OnShow`
/// et les `PaperDollItemSlotButton_OnShow` muets -- l'entete gardait le texte de
/// secours du XML et les cases ne s'abonnaient jamais a `UNIT_INVENTORY_CHANGED`.
///
/// La descente s'arrete aux enfants caches : leur sous-arbre ne change pas de
/// visibilite quand un ancetre bascule. Une erreur dans un gestionnaire
/// n'interrompt pas la tournee, comme dans le client ou chaque script est
/// independant.
/// Tous les ancetres du cadre sont montres (le cadre lui-meme n'est pas regarde).
fn parents_visibles(cadre: &LuaTable) -> LuaResult<bool> {
    let mut courant = cadre.get::<Option<LuaTable>>("__parent")?;
    for _ in 0..64 {
        let Some(p) = courant else { return Ok(true) };
        if !p.get::<Option<bool>>("isShown")?.unwrap_or(true) {
            return Ok(false);
        }
        courant = p.get::<Option<LuaTable>>("__parent")?;
    }
    Ok(true)
}

fn propager_visibilite(cadre: &LuaTable, script: &str) {
    if let Ok(scripts) = cadre.get::<LuaTable>("__scripts") {
        if let Ok(gestionnaire) = scripts.get::<LuaFunction>(script) {
            // TSK-616 : l'erreur etait avalee. Un `OnHide` d'options qui
            // s'arretait (UIParent sans geometrie) laissait le menu de jeu
            // ferme sans aucune trace ; comme l'`OnLoad`, on le dit.
            if let Err(e) = gestionnaire.call::<()>(cadre.clone()) {
                log::warn!(
                    "[FrameXML] {script} en echec pour {} : {e}",
                    nom_de_widget(cadre).unwrap_or_default()
                );
                // Un cadre anonyme se situe par son parent.
                let parent = cadre.get::<Option<LuaTable>>("__parent").ok().flatten().and_then(|p| nom_de_widget(&p)).unwrap_or_default();
                let i = gestionnaire.info();
                let ou = format!("{}:{}", i.short_src.as_deref().unwrap_or("?"), i.line_defined.unwrap_or(0));
                crate::releve::noter(format!("{script} {} (sous {parent}, script {ou}) : {e}", nom_de_widget(cadre).unwrap_or_default()));
            }
        }
    }
    let Ok(enfants) = cadre.get::<LuaTable>("__children") else { return };
    for enfant in enfants.sequence_values::<LuaTable>().flatten() {
        if enfant.get::<bool>("isShown").unwrap_or(false) {
            propager_visibilite(&enfant, script);
        }
    }
}

#[cfg(test)]
mod tests_tsk936_suite {
    use super::remplacer_parent;

    #[test]
    fn le_nom_du_parent_remplace_parent_quelle_que_soit_la_casse() {
        assert_eq!(remplacer_parent("$parentStar", "Bouton"), "BoutonStar");
        assert_eq!(remplacer_parent("$Parent_ScrollChild", "Bouton"), "Bouton_ScrollChild");
        assert_eq!(remplacer_parent("$PARENT_A_$parent_B", "X"), "X_A_X_B");
        assert_eq!(remplacer_parent("Sans", "X"), "Sans");
    }
}

#[cfg(test)]
mod regression_tests {
    use crate::LuaEngine;

    /// Retour du 28/09 : OnUpdate seulement pour les cadres visibles, parents
    /// compris ; IsVisible remonte toute la chaine.
    #[test]
    fn onupdate_ne_tourne_pas_sous_un_parent_cache() {
        let mut engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            local grand = CreateFrame("Frame", "GrandParentTest", UIParent)
            local parent = CreateFrame("Frame", "ParentTest", grand)
            local enfant = CreateFrame("Frame", "EnfantTest", parent)
            TOURS = 0
            enfant:SetScript("OnUpdate", function() TOURS = TOURS + 1 end)
            grand:Hide()
        "#,
            )
            .unwrap();
        engine.update(0.1).unwrap();
        let (tours, visible): (i64, bool) = engine.lua.load("return TOURS, EnfantTest:IsVisible()").eval().unwrap();
        assert_eq!((tours, visible), (0, false));
        engine.execute("GrandParentTest:Show()").unwrap();
        engine.update(0.1).unwrap();
        let tours: i64 = engine.lua.load("return TOURS").eval().unwrap();
        assert_eq!(tours, 1);
    }

    /// Retour du 27/09 : un script de souris active la souris du cadre, sauf
    /// `EnableMouse(false)` explicite.
    #[test]
    fn un_script_de_souris_active_la_souris() {
        let engine = LuaEngine::new().unwrap();
        let r = engine
            .lua
            .load(r#"
                local a = CreateFrame("StatusBar", "JaugeTest", UIParent)
                local b = CreateFrame("Frame", "MuetTest", UIParent)
                local c = CreateFrame("Frame", "RefusTest", UIParent)
                local avant = tostring(a:IsMouseEnabled())
                a:SetScript("OnEnter", function() end)
                b:SetScript("OnEvent", function() end)
                c:EnableMouse(false) c:SetScript("OnEnter", function() end)
                return avant .. tostring(a:IsMouseEnabled()) .. tostring(b:IsMouseEnabled()) .. tostring(c:IsMouseEnabled())"#)
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "falsetruefalsefalse");
    }

    /// TSK-725 : un texte sans couleur propre prend celle de sa police (le
    /// parchemin des quetes : `QuestFont` est noire) ; `SetTextColor` l'emporte.
    #[test]
    fn la_couleur_d_un_texte_vient_de_sa_police() {
        let engine = LuaEngine::new().unwrap();
        let r = engine
            .lua
            .load(r#"
                local police = CreateFont("PoliceTsk725")
                police:SetTextColor(0.18, 0.12, 0.06, 1)
                local cadre = CreateFrame("Frame", "CadreTsk725", UIParent)
                local texte = cadre:CreateFontString("TexteTsk725", "ARTWORK", "PoliceTsk725")
                local r1, g1 = texte:GetTextColor()
                texte:SetTextColor(1, 0, 0)
                local r2, g2 = texte:GetTextColor()
                return string.format("%.2f,%.2f|%.2f,%.2f", r1, g1, r2, g2)"#)
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "0.18,0.12|1.00,0.00");
    }

    /// TSK-727 : les fonctions que le journal du 29/09 disait absentes existent
    /// et se comportent sans lever d'erreur (unite inconnue comprise).
    #[test]
    fn api_des_cadres_d_unite_tsk727() {
        let engine = LuaEngine::new().unwrap();
        let r = engine
            .lua
            .load(r#"
                GameTooltip:Show()
                GameTooltip:FadeOut()
                return tostring(GameTooltip:IsShown()) .. "|"
                    .. tostring(UnitIsCharmed("player")) .. "|"
                    .. tostring(UnitReaction("player", "inconnue"))"#)
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "false|false|nil");
    }

    /// TSK-716 : la barre d'incantation fait `SetValue` a chaque image ; sans
    /// changement d'affichage, les familles ouvertes etaient reexportees a
    /// chaque image. Seule la glissiere marque l'affichage.
    #[test]
    fn set_value_d_une_barre_ne_marque_pas_l_affichage() {
        let engine = LuaEngine::new().unwrap();
        let r = engine
            .lua
            .load(r#"
                local barre = CreateFrame("StatusBar", "BarreTsk716", UIParent)
                local glissiere = CreateFrame("Slider", "GlissiereTsk716", UIParent)
                local g0 = __generation_affichage or 0
                barre:SetValue(10) barre:SetValue(20)
                local g1 = __generation_affichage or 0
                glissiere:SetValue(10)
                local g2 = __generation_affichage or 0
                return tostring(g1 == g0) .. "|" .. tostring(g2 > g1) .. "|" .. barre:GetValue()"#)
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "true|true|20");
    }

    /// TSK-706 (C) : `SetFontObject` sur un cadre (chat) en pose la police.
    #[test]
    fn set_font_object_d_un_cadre_pose_sa_police() {
        let engine = LuaEngine::new().unwrap();
        let r = engine
            .lua
            .load(r#"
                local p = CreateFont("PoliceTsk706")
                p:SetFont("Fonts\\ARIALN.TTF", 14, "")
                local c = CreateFrame("ScrollingMessageFrame", "CadreTsk706", UIParent)
                c:SetFontObject("PoliceTsk706")
                local f, t = c:GetFont()
                return f .. "|" .. t"#)
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "Fonts\\ARIALN.TTF|14");
    }

    /// TSK-706 (D) : coin bas-droit tenu, le cadre grandit vers la droite et
    /// vers le bas, s'arrete a sa taille minimale, et son bord haut ne bouge pas.
    #[test]
    fn start_sizing_puis_redimensionner_respecte_le_coin_et_les_bornes() {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().geometrie_resolue.insert("CadreRedim".into(), (100.0, 200.0, 300.0, 120.0));
        let r: String = engine.lua.load(r#"
            local f = CreateFrame("Frame", "CadreRedim", UIParent)
            f:SetMinResize(200, 100)
            f:StartSizing("BOTTOMRIGHT")
            local sans = tostring(__redimension)
            f:SetResizable(true)
            f:StartSizing("BOTTOMRIGHT")
            __quest3d_redimensionner(50, -30)
            local a = f:GetWidth() .. "x" .. f:GetHeight()
            __quest3d_redimensionner(-500, 500)
            local b = f:GetWidth() .. "x" .. f:GetHeight()
            local p, _, _, x, y = f:GetPoint(1)
            f:StopMovingOrSizing()
            return sans .. "|" .. a .. "|" .. b .. "|" .. p .. " " .. x .. " " .. y .. "|" .. tostring(__redimension)"#)
            .eval::<String>()
            .unwrap();
        // Bas-droit : +50 de large, +30 de haut (le curseur descend) ; puis
        // borne a 200x100 ; le bord haut (200 + 120 = 320) reste fixe, donc
        // le bas remonte a 320 - 100 = 220.
        assert_eq!(r, "nil|350x150|200x100|BOTTOMLEFT 100 220|nil");
    }

    /// TSK-692 : un CVar se relit en chaine, comme dans le client.
    #[test]
    fn set_cvar_stocke_une_chaine() {
        let engine = LuaEngine::new().unwrap();
        let r = engine
            .lua
            .load(r#"SetCVar("a", 1) SetCVar("b", 2.5) SetCVar("c", true) SetCVar("d", "x")
                return GetCVar("a") .. "|" .. GetCVar("b") .. "|" .. GetCVar("c") .. "|" .. GetCVar("d") .. "|" .. tostring(GetCVar("a") == "1")"#)
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "1|2.5|1|x|true");
    }

    /// Grimoire sans icones (retours du 26/09) : `SpellButton_UpdateSelection`
    /// passe les chaines "false" et "true". Une chaine se lit comme un nombre.
    #[test]
    fn set_checked_lit_une_chaine_comme_un_nombre() {
        let engine = LuaEngine::new().unwrap();
        let r = engine
            .lua
            .load(
                r#"
            local c = CreateFrame("CheckButton", "CaseTest", UIParent)
            local t = {}
            for _, v in ipairs({ "false", "true", "0", "1" }) do
                c:SetChecked(v) t[#t + 1] = v .. "=" .. tostring(c:GetChecked())
            end
            c:SetChecked(true) t[#t + 1] = "vrai=" .. tostring(c:GetChecked())
            c:SetChecked(0) t[#t + 1] = "0=" .. tostring(c:GetChecked())
            c:SetChecked(1) t[#t + 1] = "1=" .. tostring(c:GetChecked())
            c:SetChecked(nil) t[#t + 1] = "nil=" .. tostring(c:GetChecked())
            return table.concat(t, " ")
        "#,
            )
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "false=nil true=nil 0=nil 1=1 vrai=1 0=nil 1=1 nil=nil");
    }

    /// TSK-645 : elever un panneau ne doit pas faire passer son fond devant son
    /// propre contenu. `Raise` et `SetFrameLevel` doivent emmener le sous-arbre
    /// avec eux, en conservant l'ecart de niveau de chaque descendant.
    #[test]
    fn elever_un_cadre_emmene_ses_descendants() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            local panneau = CreateFrame("Frame", "PanneauTest", UIParent)
            local contenu = CreateFrame("Frame", "ContenuTest", panneau)
            local bouton = CreateFrame("Button", "BoutonTest", contenu)
            local base = panneau:GetFrameLevel()
            ecart_contenu = contenu:GetFrameLevel() - base
            ecart_bouton = bouton:GetFrameLevel() - base

            panneau:Raise()
            niveau_panneau = panneau:GetFrameLevel()
            niveau_contenu = contenu:GetFrameLevel()
            niveau_bouton = bouton:GetFrameLevel()

            panneau:SetFrameLevel(7)
            apres_contenu = contenu:GetFrameLevel()
            apres_bouton = bouton:GetFrameLevel()
        "#,
            )
            .unwrap();

        let lire = |nom: &str| engine.lua.globals().get::<i32>(nom).unwrap();
        let (ecart_contenu, ecart_bouton) = (lire("ecart_contenu"), lire("ecart_bouton"));
        assert!(ecart_contenu > 0 && ecart_bouton > ecart_contenu);

        let niveau_panneau = lire("niveau_panneau");
        assert!(niveau_panneau > 100, "Raise doit passer au-dessus des voisins");
        assert_eq!(lire("niveau_contenu"), niveau_panneau + ecart_contenu);
        assert_eq!(lire("niveau_bouton"), niveau_panneau + ecart_bouton);

        assert_eq!(lire("apres_contenu"), 7 + ecart_contenu);
        assert_eq!(lire("apres_bouton"), 7 + ecart_bouton);
    }

    #[test]
    fn texture_identity_and_compiled_parent_anchors() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            local bag = CreateFrame("Frame", "RegressionBag", UIParent)
            local top = bag:CreateTexture("$parentBackgroundTop", "ARTWORK")
            assert(top.type == "Texture" and top.frameType == "Texture")
            top:SetPoint("TOPRIGHT", "$parent", "TOPRIGHT", 0, 0)
            assert(top.__points[1].relativeTo == "RegressionBag")
            local middle = bag:CreateTexture(nil, "ARTWORK")
            assert(middle.type == "Texture" and middle.frameType == "Texture")
            middle:SetPoint("TOP", "$parentBackgroundTop", "BOTTOM", 0, -4)
            assert(middle.__points[1].relativeTo == "RegressionBagBackgroundTop")
            assert(middle.__points[1].offsetY == -4)
            middle:SetTexture("Interface\\ContainerFrame\\UI-Bag-Components")
            assert(middle:GetTexture() == "Interface\\ContainerFrame\\UI-Bag-Components")
            local child = CreateFrame("Button", "RegressionChild", bag)
            child:SetPoint("TOP", "$parentBackgroundTop", "BOTTOM", 0, 0)
            assert(child.__points[1].relativeTo == "RegressionBagBackgroundTop")
            local label = bag:CreateFontString(nil, "ARTWORK")
            label:SetPoint("TOP", "$parent", "TOP", 0, 0)
            assert(label.__points[1].relativeTo == "RegressionBag")
            top:ClearAllPoints()
            top:SetAllPoints(bag)
            assert(top.__points[1].relativeTo == "RegressionBag")
            assert(top.__points[2].relativeTo == "RegressionBag")
            top:ClearAllPoints()
            top:SetPoint("TOPLEFT", nil, "TOPLEFT", 3, -5)
            assert(top.__points[1].relativeTo == nil)
            assert(top.__points[1].offsetX == 3)
        "#).unwrap();
    }

    /// TSK-542 palier C : `PaperDollFrame_SetLevel` pose l'entete de la fiche
    /// par `SetFormattedText(PLAYER_LEVEL, niveau, race, classe)`. La methode
    /// manquait, et l'erreur tombait avant la ligne du titre : l'entete gardait
    /// le texte de secours du XML au lieu du niveau du personnage.
    #[test]
    fn set_formatted_text_applique_le_gabarit_de_globalstrings() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            PLAYER_LEVEL = "Level %s %s %s"
            local cadre = CreateFrame("Frame", "RegressionFiche", UIParent)
            local entete = cadre:CreateFontString("RegressionFicheNiveau", "ARTWORK")
            entete:SetText("Level level race class")
            entete:SetFormattedText(PLAYER_LEVEL, 3, "Night Elf", "Warrior")
            assert(entete:GetText() == "Level 3 Night Elf Warrior", entete:GetText())
            entete:SetFormattedText("%d point", 7)
            assert(entete:GetText() == "7 point", entete:GetText())
        "#).unwrap();
    }

    /// TSK-633 : les bords d'un cadre viennent de l'arene, pas de ses ancres.
    /// Un cadre jamais resolu rend `nil` — comme dans le client, ou un cadre
    /// jamais affiche n'a pas de bords. Un zero mentirait, et
    /// `ContainerFrameItemButton_OnEnter` compare a `GetScreenWidth() / 2`.
    #[test]
    fn les_bords_viennent_de_la_geometrie_resolue() {
        let engine = LuaEngine::new().unwrap();
        engine
            .state
            .write()
            .geometrie_resolue
            .insert("RegressionAncre".to_string(), (100.0, 200.0, 40.0, 20.0));
        engine.execute(r#"
            local ancre = CreateFrame("Frame", "RegressionAncre", UIParent)
            assert(ancre:GetLeft() == 100, tostring(ancre:GetLeft()))
            assert(ancre:GetRight() == 140, tostring(ancre:GetRight()))
            assert(ancre:GetBottom() == 200, tostring(ancre:GetBottom()))
            assert(ancre:GetTop() == 220, tostring(ancre:GetTop()))
            local cx, cy = ancre:GetCenter()
            assert(cx == 120 and cy == 210, tostring(cx) .. " " .. tostring(cy))
            local x, y, l, h = ancre:GetRect()
            assert(x == 100 and y == 200 and l == 40 and h == 20)

            local jamais = CreateFrame("Frame", "RegressionJamaisResolu", UIParent)
            jamais:SetPoint("TOPLEFT", UIParent, "TOPLEFT", 5, -5)
            assert(jamais:GetLeft() == nil)
            assert(jamais:GetRight() == nil)
            assert(jamais:GetBottom() == nil)
            assert(jamais:GetTop() == nil)
            assert(jamais:GetCenter() == nil)
            assert(jamais:GetRect() == nil)
        "#).unwrap();
    }

    /// TSK-1030 : une ancre sans cible d'un cadre sans parent se rapporte a l'ecran, comme dans le client
    /// (ChatFrame2-10, sans parent, ancres a `frame:GetParent()` : GetRight nil, OnLoad en echec).
    #[test]
    fn une_ancre_sans_cible_ni_parent_vise_l_ecran() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            local f = CreateFrame("Frame", "RegressionSansParent", nil)
            f:SetSize(430, 120)
            f:SetPoint("BOTTOMLEFT", f:GetParent(), "BOTTOMLEFT", 100, 100)
            assert(f:GetLeft() == 100, tostring(f:GetLeft()))
            assert(f:GetRight() == 530, tostring(f:GetRight()))
        "#).unwrap();
    }

    /// TSK-1117 : un bouton sans chaine designee en recoit une a son premier texte (« Defaults »).
    #[test]
    fn un_bouton_sans_chaine_en_recoit_une_a_son_texte() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            local p = CreateFont("RegressionBlanc") p:SetJustifyH("CENTER")
            local b = CreateFrame("Button", "RegressionGris", UIParent)
            b:SetNormalFontObject("RegressionBlanc")
            b:SetText("Defaults")
            local fs = b:GetFontString()
            assert(fs ~= nil, "pas de chaine")
            assert(fs:GetText() == "Defaults", tostring(fs:GetText()))
            assert(b:GetText() == "Defaults")
        "#).unwrap();
    }

    /// TSK-1117 : la police normale posee avant la chaine du bouton l'habille quand meme.
    #[test]
    fn la_police_normale_habille_une_chaine_designee_apres() {
        let engine = LuaEngine::new().unwrap();
        engine.execute(r#"
            local p = CreateFont("RegressionGauche") p:SetJustifyH("LEFT")
            local b = CreateFrame("Button", "RegressionBouton", UIParent)
            b:SetNormalFontObject("RegressionGauche")
            local t = b:CreateFontString("RegressionBoutonText", "ARTWORK")
            b:SetFontString(t)
            assert(t:GetJustifyH() == "LEFT", tostring(t:GetJustifyH()))
        "#).unwrap();
    }

    /// TSK-670 : ce qui est dessine tient dans le cadre.
    ///
    /// Rien dans l'arene ne rogne un enfant qui deborde de son parent : une
    /// ligne de trop ne serait pas coupee, elle sortirait par le haut de la
    /// fenetre de discussion. Le compte des lignes affichees est donc la seule
    /// borne, et il doit se faire sur la hauteur *enroulee* de chaque message :
    /// compter un message par ligne laissait un message long deborder d'autant
    /// de lignes qu'il en occupait.
    #[test]
    fn les_lignes_dessinees_ne_sortent_pas_par_le_haut() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            cadre = CreateFrame("ScrollingMessageFrame", "RegressionDiscussion", UIParent)
            cadre:SetSize(200, 100)
            cadre:SetFont("Fonts\\FRIZQT__.TTF", 14)
            for i = 1, 30 do cadre:AddMessage("court " .. i) end
        "#,
            )
            .unwrap();

        // 100 de haut, des lignes de 14 * 1.1 : six tiennent, pas sept.
        let courtes: usize = engine
            .lua
            .load("return cadre:GetNumLinesDisplayed()")
            .eval()
            .unwrap();
        assert_eq!(courtes, 6, "six lignes courtes tiennent dans 100");

        // Un message qui s'enroule sur plusieurs lignes prend la place de
        // plusieurs messages courts.
        engine
            .execute(
                r#"
            cadre:AddMessage(string.rep("un message tres long qui s'enroule ", 4))
        "#,
            )
            .unwrap();
        let avec_un_long: usize = engine
            .lua
            .load("return cadre:GetNumLinesDisplayed()")
            .eval()
            .unwrap();
        assert!(
            avec_un_long < courtes,
            "un message enroule doit en chasser d'autres : {avec_un_long} au lieu de moins de {courtes}"
        );

        // Et la derniere ligne visible ne commence pas au-dessus du cadre.
        let (hauteur_cumulee, hauteur_cadre): (f32, f32) = engine
            .lua
            .load(
                r#"
                local cumul = 0
                for rang = 1, cadre:GetNumLinesDisplayed() do
                    local ligne = _G["RegressionDiscussionMessageLine" .. rang]
                    cumul = cumul + ligne:GetStringHeight()
                end
                return cumul, cadre:GetHeight()
            "#,
            )
            .eval()
            .unwrap();
        assert!(
            hauteur_cumulee <= hauteur_cadre,
            "les lignes dessinees occupent {hauteur_cumulee} dans un cadre de {hauteur_cadre}"
        );
    }
}

/// Nombre de lignes qu'un `ScrollingMessageFrame` peut montrer (TSK-650).
///
/// Le client officiel mesure chaque ligne enroulee ; ici on divise la hauteur
/// du cadre par celle d'une ligne, et la mise en page fait le reste. Un cadre
/// sans hauteur connue (avant le premier `solve_layout`) rend une valeur par
/// defaut plutot que zero, sans quoi aucun message ne s'afficherait jamais.
fn lignes_affichables(cadre: &LuaTable) -> LuaResult<usize> {
    let hauteur = cadre.get::<Option<f32>>("height")?.unwrap_or(0.0);
    let police = cadre.get::<Option<f32>>("fontHeight")?.unwrap_or(14.0);
    let interligne = cadre.get::<Option<f32>>("spacing")?.unwrap_or(0.0);
    let ligne = (police + interligne).max(1.0);
    if hauteur <= 0.0 {
        return Ok(10);
    }
    Ok(((hauteur / ligne).floor() as usize).max(1))
}

/// Hauteur d'un texte enroule a `largeur` (TSK-670).
///
/// Meme regle que `WidgetNode::hauteur_enroulee` cote arene : un caractere
/// large de `taille * 0.55`, une ligne haute de `taille * 1.1`. Les deux ne
/// peuvent pas partager de code -- l'arene vit dans `quest3d-gui`, qui depend
/// de Bevy, et ce module ne doit pas en dependre -- mais elles doivent rendre
/// la meme valeur : `la_mesure_du_texte_est_la_meme_des_deux_cotes`
/// (`src/gui_host.rs`) casse si elles divergent.
///
/// Sans largeur, pas d'enroulement : une seule ligne, comme dans le client.
/// TSK-706 (C) : largeur moyenne d'une police rapportee a Friz Quadrata
/// (mesures : Friz 0,457, Arial Narrow 0,356, Morpheus 0,420, Skurri 0,374 em).
/// Meme table que `WidgetNode::largeur_par_caractere` (quest3d-gui) : l'ecran
/// et le comptage des lignes du chat doivent enrouler pareil.
fn rapport_de_largeur(police: Option<&str>) -> f32 {
    let nom = police
        .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f).to_ascii_lowercase())
        .unwrap_or_default();
    match nom.as_str() {
        "arialn.ttf" => 0.356 / 0.457,
        "morpheus.ttf" => 0.420 / 0.457,
        "skurri.ttf" => 0.374 / 0.457,
        _ => 1.0,
    }
}

pub(crate) fn hauteur_enroulee_du_texte(texte: &str, largeur: f32, taille: f32, police: Option<&str>) -> f32 {
    let taille = if taille.is_finite() && taille > 0.0 { taille } else { 13.0 };
    let hauteur_de_ligne = (taille * 1.1).max(1.0);
    if largeur <= 0.0 || texte.is_empty() {
        return hauteur_de_ligne;
    }
    let par_caractere = taille * 0.55 * rapport_de_largeur(police);
    let lignes: usize = texte
        .split('\n')
        .map(|ligne| {
            let caracteres = strip_color_codes_char_count(ligne) as f32;
            ((caracteres * par_caractere / largeur).ceil() as usize).max(1)
        })
        .sum();
    (lignes as f32) * hauteur_de_ligne
}

/// Hauteur qu'occupera le message `index` une fois enroule dans le cadre.
fn hauteur_du_message(cadre: &LuaTable, messages: &LuaTable, index: i64) -> LuaResult<f32> {
    let message: LuaTable = messages.get(index)?;
    let texte = message.get::<Option<String>>("texte")?.unwrap_or_default();
    let largeur = cadre.get::<Option<f32>>("width")?.unwrap_or(0.0);
    let taille = cadre.get::<Option<f32>>("fontHeight")?.unwrap_or(14.0);
    let interligne = cadre.get::<Option<f32>>("spacing")?.unwrap_or(0.0);
    let police = cadre.get::<Option<String>>("font")?;
    Ok(hauteur_enroulee_du_texte(&texte, largeur, taille, police.as_deref()) + interligne)
}

/// Combien de messages tiennent dans le cadre a partir de `depart`, en allant
/// de `pas` en `pas` (`-1` vers les plus anciens, `+1` vers les plus recents).
///
/// C'est ce comptage qui empeche le debordement par le haut : l'arene ne rogne
/// aucun enfant qui depasse son cadre, donc une ligne de trop ne serait pas
/// coupee, elle sortirait au-dessus de la fenetre de discussion. Tant que la
/// hauteur du cadre n'est pas connue (avant le premier `solve_layout`), on
/// retombe sur le compte approche de `lignes_affichables`.
fn combien_tiennent(cadre: &LuaTable, depart: i64, pas: i64) -> LuaResult<usize> {
    let messages: LuaTable = cadre.get("__messages")?;
    let total = messages.raw_len() as i64;
    let hauteur = cadre.get::<Option<f32>>("height")?.unwrap_or(0.0);
    if hauteur <= 0.0 {
        return lignes_affichables(cadre);
    }
    let mut cumul = 0.0;
    let mut tiennent = 0usize;
    let mut index = depart;
    while index >= 1 && index <= total {
        let h = hauteur_du_message(cadre, &messages, index)?;
        if tiennent > 0 && cumul + h > hauteur {
            break;
        }
        cumul += h;
        tiennent += 1;
        index += pas;
    }
    Ok(tiennent)
}

/// Nombre de lignes reellement dessinees au decalage courant.
fn lignes_dessinees(cadre: &LuaTable) -> LuaResult<usize> {
    let total = cadre.get::<LuaTable>("__messages")?.raw_len() as i64;
    let decalage = cadre.get::<Option<i64>>("scrollOffset")?.unwrap_or(0);
    combien_tiennent(cadre, total - decalage, -1)
}

/// Le plus grand decalage utile : remonter au-dela ne montrerait que du vide.
///
/// Se compte depuis le plus ancien message -- avec l'enroulement, le nombre de
/// messages tenant dans le cadre depend de leur longueur, et borner par le
/// compte d'en bas empecherait d'atteindre le haut d'un historique de messages
/// longs.
fn decalage_maximal(cadre: &LuaTable) -> LuaResult<i64> {
    let total = cadre.get::<LuaTable>("__messages")?.raw_len() as i64;
    let tiennent = combien_tiennent(cadre, 1, 1)? as i64;
    Ok((total - tiennent).max(0))
}

/// Pose le decalage de defilement en le bornant, puis redessine.
fn poser_le_decalage(lua: &Lua, cadre: &LuaTable, decalage: i64) -> LuaResult<()> {
    let borne = decalage.clamp(0, decalage_maximal(cadre)?);
    cadre.set("scrollOffset", borne)?;
    redessiner_les_lignes(lua, cadre)
}

/// Rechaine les `FontString` d'un `ScrollingMessageFrame` (TSK-650).
///
/// La ligne du bas est ancree au bas du cadre, chaque ligne plus ancienne au
/// sommet de la precedente : l'enroulement d'un message long ecarte les lignes
/// au-dessus de lui sans calcul ici. Les `FontString` sont creees une fois puis
/// reutilisees ; celles qui depassent le nombre de messages sont masquees, pas
/// detruites.
fn redessiner_les_lignes(lua: &Lua, cadre: &LuaTable) -> LuaResult<()> {
    // TSK-706 (B) : l'hote reexporte la fenetre quand cette version change.
    // Sans elle, un message ajoute par le Lua ou un defilement changeait les
    // lignes sans que l'ecran le sache.
    let version = cadre.get::<Option<i64>>("__version_lignes")?.unwrap_or(0);
    cadre.set("__version_lignes", version + 1)?;
    let messages: LuaTable = cadre.get("__messages")?;
    let lignes: LuaTable = cadre.get("__lignes")?;
    let total = messages.raw_len() as i64;
    let decalage = cadre.get::<Option<i64>>("scrollOffset")?.unwrap_or(0);

    // Index du message du bas, puis on remonte tant que la place y est.
    let bas = total - decalage;
    let tiennent = combien_tiennent(cadre, bas, -1)? as i64;
    // Les `FontString` deja creees qui ne servent plus doivent etre masquees,
    // sinon un message long -- qui en laisse moins tenir -- garderait a l'ecran
    // les lignes du tour precedent.
    let visibles = tiennent.max(lignes.raw_len() as i64);
    let creer: LuaFunction = cadre.get("CreateFontString")?;
    let nom_cadre = cadre.get::<Option<String>>("__name")?.unwrap_or_default();
    let (police, taille, drapeaux) = (
        cadre.get::<Option<String>>("font")?.unwrap_or_else(|| "Fonts\\FRIZQT__.TTF".to_string()),
        cadre.get::<Option<f32>>("fontHeight")?.unwrap_or(14.0),
        cadre.get::<Option<String>>("fontFlags")?.unwrap_or_default(),
    );

    for rang in 1..=visibles {
        let index_message = bas - rang + 1;
        let ligne: LuaTable = match lignes.get::<Option<LuaTable>>(rang)? {
            Some(l) => l,
            None => {
                let nom = format!("{nom_cadre}MessageLine{rang}");
                let l: LuaTable = creer.call((cadre.clone(), nom, "ARTWORK"))?;
                lignes.raw_set(rang, l.clone())?;
                l
            }
        };

        if rang > tiennent || index_message < 1 || index_message > total {
            appeler(lua, &ligne, "Hide", ())?;
            continue;
        }

        let message: LuaTable = messages.get(index_message)?;
        appeler(lua, &ligne, "SetFont", (police.clone(), taille, drapeaux.clone()))?;
        // TSK-1055 : l'alignement du cadre (`UIErrorsFrame` centre ses lignes), a gauche sinon.
        let alignement = cadre.get::<Option<String>>("justifyH")?.unwrap_or_else(|| "LEFT".to_string());
        appeler(lua, &ligne, "SetJustifyH", (alignement,))?;
        appeler(lua, &ligne, "SetText", (message.get::<String>("texte")?,))?;
        appeler(lua, &ligne, "SetTextColor", (
            message.get::<f32>("r")?,
            message.get::<f32>("g")?,
            message.get::<f32>("b")?,
        ))?;
        appeler(lua, &ligne, "SetWidth", (cadre.get::<Option<f32>>("width")?.unwrap_or(0.0),))?;
        appeler(lua, &ligne, "SetAlpha", (message.get::<Option<f32>>("a")?.unwrap_or(1.0),))?;
        appeler(lua, &ligne, "ClearAllPoints", ())?;
        // TSK-1055 : `insertMode="TOP"` (`UIErrorsFrame`) : le plus recent en haut, les plus
        // anciens dessous ; sinon le plus recent en bas, comme la discussion.
        let en_haut = cadre.get::<Option<String>>("insertMode")?.is_some_and(|m| m.eq_ignore_ascii_case("TOP"));
        let (point, relatif) = if en_haut { ("TOPLEFT", "BOTTOMLEFT") } else { ("BOTTOMLEFT", "TOPLEFT") };
        if rang == 1 {
            appeler(lua, &ligne, "SetPoint", (point, cadre.clone(), point, 0.0, 0.0))?;
        } else {
            let precedente: LuaTable = lignes.get(rang - 1)?;
            appeler(lua, &ligne, "SetPoint", (point, precedente, relatif, 0.0, 0.0))?;
        }
        appeler(lua, &ligne, "Show", ())?;
    }

    Ok(())
}

/// Appelle une methode d'un widget Lua en lui passant `self`.
fn appeler<A: mlua::IntoLuaMulti>(lua: &Lua, widget: &LuaTable, methode: &str, args: A) -> LuaResult<()> {
    let f: LuaFunction = widget.get(methode)?;
    let mut arguments = args.into_lua_multi(lua)?;
    arguments.push_front(LuaValue::Table(widget.clone()));
    f.call::<()>(arguments)
}

#[cfg(test)]
mod tests_tsk1055 {
    use crate::LuaEngine;

    /// `UIErrorsFrame` d'origine : `displayDuration="5"`, `insertMode="TOP"`, centre. Le plus
    /// recent en haut, fondu apres 5 s, efface a 5 + fondu.
    #[test]
    fn un_message_d_erreur_s_efface_en_fondu_et_le_plus_recent_est_en_haut() {
        let e = LuaEngine::new().unwrap();
        e.lua.load(r#"
            __t = 100
            GetTime = function() return __t end
            local f = CreateFrame("MessageFrame", "ErreursTsk1055", UIParent)
            f:SetSize(512, 60) f:SetPoint("TOP", UIParent, "TOP", 0, -122)
            f:SetInsertMode("TOP") f:SetTimeVisible(5) f:SetFadeDuration(1) f:SetJustifyH("CENTER")
            f:AddMessage("premier", 1, 0.1, 0.1)
            __t = 101
            f:AddMessage("second", 1, 0.1, 0.1)
        "#).exec().unwrap();
        let ligne1: (String, String, String) = e.lua.load("local l = ErreursTsk1055MessageLine1 local p = l:GetPoint(1) return l:GetText(), l:GetJustifyH(), p").eval().unwrap();
        assert_eq!(ligne1, ("second".into(), "CENTER".into(), "TOPLEFT".into()), "le plus recent en haut, centre");
        let expirer = |t: f64| e.lua.load(format!("return ErreursTsk1055:__Expirer({t})")).eval::<bool>().unwrap();
        assert!(!expirer(104.0), "rien ne bouge avant 5 s");
        assert!(expirer(105.5), "le premier commence son fondu");
        let a: f32 = e.lua.load("return ErreursTsk1055MessageLine2:GetAlpha()").eval().unwrap();
        assert!((a - 0.5).abs() < 0.01, "alpha {a}");
        assert!(expirer(106.2));
        assert_eq!(e.lua.load("return ErreursTsk1055:GetNumMessages()").eval::<u32>().unwrap(), 1);
        assert!(expirer(107.0));
        assert_eq!(e.lua.load("return ErreursTsk1055:GetNumMessages()").eval::<u32>().unwrap(), 0);
    }
}

#[cfg(test)]
mod tests_tsk1038 {
    use crate::LuaEngine;

    /// `WorldMapBlobFrame_OnLoad` : un `QuestPOIFrame` porte ses methodes de trace, un `Frame` non.
    #[test]
    fn un_quest_poi_frame_a_ses_methodes_de_trace() {
        let e = LuaEngine::new().unwrap();
        let (poi, cadre): (bool, bool) = e.lua.load(
            "local b = CreateFrame('QuestPOIFrame', 'BlobTsk1038', UIParent) \
             b:SetFillTexture('x'); b:SetBorderTexture('y'); b:SetFillAlpha(128); b:SetBorderAlpha(192) \
             return b.GetNumTooltips ~= nil, CreateFrame('Frame', 'CadreTsk1038', UIParent).SetFillTexture ~= nil",
        ).eval().unwrap();
        assert!(poi);
        assert!(!cadre, "un Frame ordinaire n'a pas a les porter");
    }

    /// `WorldMapFrame.lua:114` lit l'interligne d'une `FontString`.
    #[test]
    fn une_font_string_garde_son_interligne() {
        let e = LuaEngine::new().unwrap();
        let (defaut, pose): (f32, f32) = e.lua.load(
            "local f = CreateFrame('Frame', 'CadreTsk1038b', UIParent) local s = f:CreateFontString(nil, 'ARTWORK') \
             local d = s:GetSpacing() s:SetSpacing(2) return d, s:GetSpacing()",
        ).eval().unwrap();
        assert_eq!((defaut, pose), (0.0, 2.0));
    }
}

#[cfg(test)]
mod tests_tsk1032 {
    use crate::LuaEngine;

    /// `SetTexture(r, g, b, a)` pose un aplat lisible par l'export ; un chemin pose ensuite l'efface.
    #[test]
    fn un_aplat_porte_sa_couleur_et_un_chemin_l_efface() {
        let e = LuaEngine::new().unwrap();
        let (r, g, b, a, chemin): (f32, f32, f32, f32, Option<String>) = e.lua.load(
            "local f = CreateFrame('Frame', 'CadreTsk1032', UIParent) local t = f:CreateTexture(nil, 'BACKGROUND') \
             t:SetTexture(0.1, 0.2, 0.3, 0.9) return t.colorR, t.colorG, t.colorB, t.colorA, t:GetTexture()",
        ).eval().unwrap();
        assert_eq!((r, g, b, a), (0.1, 0.2, 0.3, 0.9));
        assert_eq!(chemin, None, "un aplat n'a pas de fichier");
        let (couleur, chemin): (Option<f32>, Option<String>) = e.lua.load(
            "local t = CadreTsk1032:CreateTexture() t:SetTexture(1, 0, 0) t:SetTexture('Interface\\Buttons\\WHITE8X8') return t.colorR, t:GetTexture()",
        ).eval().unwrap();
        assert_eq!(couleur, None, "le chemin efface l'aplat");
        assert!(chemin.is_some());
        let teinte: f32 = e.lua.load(
            "local t = CadreTsk1032:CreateTexture() t:SetTexture('Interface\\Buttons\\WHITE8X8') t:SetVertexColor(0.5, 1, 1) t:SetTexture('Interface\\Buttons\\WHITE8X8') return t.colorR",
        ).eval().unwrap();
        assert_eq!(teinte, 0.5, "une teinte posee par SetVertexColor survit a un nouveau chemin");
    }
}

#[cfg(test)]
mod tests_tsk1145 {
    use crate::LuaEngine;

    /// `StaticPopup_Resize` : `32 + text:GetHeight() + 8 + button1:GetHeight()`. Le texte (`<AbsDimension x="290" y="0"/>`)
    /// n'a pas de hauteur imposee : il doit rendre celle de ses lignes enroulees, pas 0.
    #[test]
    fn une_font_string_sans_hauteur_rend_celle_de_son_texte_enroule() {
        let e = LuaEngine::new().unwrap();
        let (vide, une_ligne, quatre, imposee): (f32, f32, f32, f32) = e.lua.load(
            "local f = CreateFrame('Frame', 'CadreTsk1145', UIParent) local s = f:CreateFontString(nil, 'ARTWORK') \
             s:SetWidth(290) local vide = s:GetHeight() \
             s:SetText('Accept') local une = s:GetHeight() \
             s:SetText(string.rep('If you find your corpse, you can resurrect for no penalty. ', 4)) local quatre = s:GetHeight() \
             s:SetHeight(20) return vide, une, quatre, s:GetHeight()",
        ).eval().unwrap();
        assert_eq!(vide, 0.0, "un texte vide ne prend pas de place");
        assert!(une_ligne > 10.0 && une_ligne < 20.0, "une ligne : {une_ligne}");
        assert!(quatre >= 3.0 * une_ligne, "texte enroule sur plusieurs lignes : {quatre}");
        assert_eq!(imposee, 20.0, "une hauteur imposee prime");
    }
}

#[cfg(test)]
mod ancres_de_fontstring {
    use crate::LuaEngine;

    /// `QuestInfo_Display` repose `TOPLEFT` a chaque affichage : une seule ancre doit rester.
    #[test]
    fn un_setpoint_du_meme_nom_remplace_l_ancre() {
        let e = LuaEngine::new().unwrap();
        let n: i64 = e.lua.load(r#"
            local f = CreateFrame("Frame", "Hote", UIParent)
            local t = f:CreateFontString("Texte")
            t:SetPoint("TOPLEFT", UIParent, "BOTTOMLEFT", 0, 0)
            t:SetPoint("TOPLEFT", f, "BOTTOMLEFT", 0, -10)
            return t:GetNumPoints()
        "#).eval().unwrap();
        assert_eq!(n, 1);
    }
}
