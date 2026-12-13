//! TSK-1009 etape 2 -- l'interface du client compilee en Lua, depuis les MPQ :
//!
//! 1. inventaire : les `(listfile)` des archives donnent les `.xml`, `.lua` et `.toc` de
//!    `Interface\FrameXML`, `Interface\GlueXML` et `Interface\AddOns\Blizzard_*` ; ce que les
//!    `.toc` et les `<Script file>` / `<Include file>` citent en plus est ajoute (archives sans liste) ;
//! 2. chaque fichier est lu par priorite des archives (`MpqSet`) ; un `.xml` est compile en `.xml.lua`
//!    par le compilateur Rust (`quest3d_lua::framexml`), `Bindings.xml` par `compiler_les_bindings`
//!    (portage de `wow_bindings_compiler.py`), un `.lua` ou `.toc` est copie tel quel ;
//! 3. les addons du projet (`addons/` de ce crate, embarques dans le binaire) sont ajoutes ;
//! 4. les retouches (correctifs `*.patch` d'un dossier hors du depot public, qui contiennent des
//!    lignes du client) sont rejouees ;
//! 5. `comparer` et `capturer_les_retouches` confrontent le resultat a un pack de reference (celui
//!    du Mac) : un `.lua` different est une vraie retouche manuelle, un `.xml.lua` different peut
//!    aussi tenir au compilateur (le pack du Mac vient du compilateur Python).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use quest3d_mpq::MpqSet;

/// Les addons du projet, embarques : chemin relatif a `Interface/AddOns`, contenu.
pub const ADDONS_DU_PROJET: &[(&str, &str)] = &[
    ("Quest3D/Bindings.xml", include_str!("../addons/Quest3D/Bindings.xml")),
    ("Quest3D/NamePlates.lua", include_str!("../addons/Quest3D/NamePlates.lua")),
    ("Quest3D/Quest3D.lua", include_str!("../addons/Quest3D/Quest3D.lua")),
    ("Quest3D_Armory/Quest3D_Armory.lua", include_str!("../addons/Quest3D_Armory/Quest3D_Armory.lua")),
    ("Quest3D_MP3Player/Quest3D_MP3Player.lua", include_str!("../addons/Quest3D_MP3Player/Quest3D_MP3Player.lua")),
    ("Quest3D_MP3Player/Quest3D_MP3Player.toc", include_str!("../addons/Quest3D_MP3Player/Quest3D_MP3Player.toc")),
    ("Quest3D_Nameplates/Quest3D_Nameplates.lua", include_str!("../addons/Quest3D_Nameplates/Quest3D_Nameplates.lua")),
    ("Quest3D_Nameplates/Quest3D_Nameplates.toc", include_str!("../addons/Quest3D_Nameplates/Quest3D_Nameplates.toc")),
    ("Quest3D_Options/Quest3D_Options.lua", include_str!("../addons/Quest3D_Options/Quest3D_Options.lua")),
    ("Quest3D_Options/Quest3D_Options.toc", include_str!("../addons/Quest3D_Options/Quest3D_Options.toc")),
];

/// Un fichier d'interface du client que le pack compile reprend.
pub fn est_un_fichier_d_interface(nom: &str) -> bool {
    let n = nom.replace('/', "\\").to_ascii_lowercase();
    let dossier = n.starts_with("interface\\framexml\\") || n.starts_with("interface\\gluexml\\") || n.starts_with("interface\\addons\\blizzard_");
    dossier && (n.ends_with(".xml") || n.ends_with(".lua") || n.ends_with(".toc"))
}

/// Les fichiers qu'un `.toc` ou un `.xml` cite (`chemin` avec `\`), resolus dans son dossier.
pub fn references(chemin: &str, texte: &str) -> Vec<String> {
    let chemin = chemin.replace('/', "\\");
    let dossier = chemin.rsplit_once('\\').map_or("", |(d, _)| d);
    let joindre = |rel: &str| {
        let rel = rel.trim().replace('/', "\\");
        if rel.to_ascii_lowercase().starts_with("interface\\") { rel } else { format!("{dossier}\\{rel}") }
    };
    let mut sortie = Vec::new();
    if chemin.to_ascii_lowercase().ends_with(".toc") {
        for ligne in texte.lines().map(str::trim) {
            if !ligne.is_empty() && !ligne.starts_with('#') {
                sortie.push(joindre(ligne));
            }
        }
        return sortie;
    }
    // `<Script file="X.lua"/>`, `<Include file="Y.xml"/>`.
    let bas = texte.to_ascii_lowercase();
    for balise in ["<script", "<include"] {
        let mut debut = 0;
        while let Some(i) = bas[debut..].find(balise) {
            let ouverture = debut + i;
            let fin = bas[ouverture..].find('>').map_or(bas.len(), |f| ouverture + f);
            if let Some(f) = bas[ouverture..fin].find("file=") {
                let apres = ouverture + f + 5;
                let guillemet = texte.as_bytes().get(apres).copied().unwrap_or(b'"') as char;
                if let Some(longueur) = texte[apres + 1..fin].find(guillemet) {
                    sortie.push(joindre(&texte[apres + 1..apres + 1 + longueur]));
                }
            }
            debut = fin.max(ouverture + 1);
        }
    }
    sortie
}

/// L'inventaire des fichiers d'interface du client : la liste des archives, completee par ce que
/// les `.toc` et `.xml` citent. Ordre stable (tri sans casse). Un nom garde la casse de la liste
/// des archives quand il y est (comme le pack du Mac) ; celle d'un `.toc` ou d'un `<Script file>`
/// ne sert que pour un fichier absent des listes.
pub fn fichiers_d_interface(set: &MpqSet) -> Vec<String> {
    let mut vus: HashSet<String> = HashSet::new();
    let mut a_lire: Vec<String> = set.liste_des_fichiers().into_iter().filter(|n| est_un_fichier_d_interface(n)).collect();
    let connus: HashMap<String, String> = a_lire.iter().map(|n| (n.to_ascii_lowercase(), n.clone())).collect();
    let casse_des_archives = |n: String| connus.get(&n.to_ascii_lowercase()).cloned().unwrap_or(n);
    // Les points d'entree du client, au cas ou les listes manquent.
    for racine in ["Interface\\FrameXML\\FrameXML.toc", "Interface\\GlueXML\\GlueXML.toc"] {
        a_lire.push(casse_des_archives(racine.to_string()));
    }
    let mut fichiers = Vec::new();
    while let Some(nom) = a_lire.pop() {
        if !vus.insert(nom.to_ascii_lowercase()) {
            continue;
        }
        let Some(octets) = set.read(&nom) else { continue };
        let bas = nom.to_ascii_lowercase();
        if bas.ends_with(".toc") || bas.ends_with(".xml") {
            let texte = String::from_utf8_lossy(&octets);
            for r in references(&nom, &texte) {
                if est_un_fichier_d_interface(&r) && !vus.contains(&r.to_ascii_lowercase()) {
                    a_lire.push(casse_des_archives(r));
                }
            }
        }
        fichiers.push(nom);
    }
    fichiers.sort_by_key(|n| n.to_ascii_lowercase());
    fichiers
}

fn chaine_lua(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

/// Portage de `wow_bindings_compiler.py` (TSK-694) : `Bindings.xml` en Lua qui remplit
/// `__QUEST3D_BINDINGS__` dans l'ordre du fichier.
pub fn compiler_les_bindings(xml: &str, source: &str) -> Result<String, String> {
    let racine = quest3d_lua::framexml::lire_le_document(xml)?;
    let mut sortie = vec![
        format!("-- Genere par wow_bindings_compiler.py depuis {source} (TSK-694). Ne pas editer."),
        "__QUEST3D_BINDINGS__ = __QUEST3D_BINDINGS__ or {}".to_string(),
        "local B = __QUEST3D_BINDINGS__".to_string(),
    ];
    let mut pile = vec![&racine];
    let mut liaisons = Vec::new();
    while let Some(e) = pile.pop() {
        if e.tag.eq_ignore_ascii_case("Binding") {
            liaisons.push(e);
        }
        for c in e.children.iter().rev() {
            pile.push(c);
        }
    }
    for b in liaisons {
        let mut champs = vec![format!("name = {}", chaine_lua(b.attr("name").unwrap_or("")))];
        for attr in ["header", "platform"] {
            if let Some(v) = b.attr(attr).filter(|v| !v.is_empty()) {
                champs.push(format!("{attr} = {}", chaine_lua(v)));
            }
        }
        for attr in ["runOnUp", "hidden", "debug"] {
            if b.attr(attr).is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                champs.push(format!("{attr} = true"));
            }
        }
        champs.push(format!("func = function(keystate)\n{}\nend", b.text.trim()));
        sortie.push(format!("B[#B + 1] = {{ {} }}", champs.join(", ")));
    }
    Ok(sortie.join("\n") + "\n")
}

/// Ce que l'etape a fait.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rapport {
    pub lus: usize,
    pub compiles: usize,
    pub copies: usize,
    pub addons_du_projet: usize,
    pub retouches_appliquees: usize,
    pub erreurs: Vec<String>,
}

/// Dossier du pack d'un profil : `<sortie>/ui/compiled_lua/<profil>/Interface`.
pub fn dossier_du_pack(sortie: &Path, profil: &str) -> PathBuf {
    sortie.join("ui").join("compiled_lua").join(profil).join("Interface")
}

fn ecrire(cible: &Path, contenu: &[u8], erreurs: &mut Vec<String>) -> bool {
    if let Some(d) = cible.parent() {
        if let Err(e) = quest3d_plateforme::fs::create_dir_all(d) {
            erreurs.push(format!("{} : {e}", d.display()));
            return false;
        }
    }
    match quest3d_plateforme::fs::write(cible, contenu) {
        Ok(()) => true,
        Err(e) => {
            erreurs.push(format!("{} : {e}", cible.display()));
            false
        }
    }
}

/// Ecrit les addons du projet (embarques dans le binaire) dans le pack. `si_change` : n'ecrit que les
/// fichiers dont le contenu differe. Rend le nombre d'addons ecrits (sans le Lua compile des bindings).
fn ecrire_les_addons_du_projet(pack: &Path, si_change: bool, erreurs: &mut Vec<String>) -> usize {
    let mut fichiers: Vec<(PathBuf, String, bool)> = Vec::new();
    for (relatif, contenu) in ADDONS_DU_PROJET {
        fichiers.push((pack.join("AddOns").join(relatif), contenu.to_string(), true));
        if relatif.ends_with("Bindings.xml") {
            match compiler_les_bindings(contenu, "Bindings.xml") {
                Ok(lua) => fichiers.push((pack.join("AddOns").join(format!("{relatif}.lua")), lua, false)),
                Err(e) => erreurs.push(format!("{relatif} : {e}")),
            }
        }
    }
    let mut ecrits = 0;
    for (cible, contenu, compte) in fichiers {
        if si_change && quest3d_plateforme::fs::read(&cible).is_ok_and(|actuel| actuel == contenu.as_bytes()) {
            continue;
        }
        if ecrire(&cible, contenu.as_bytes(), erreurs) && compte {
            ecrits += 1;
        }
    }
    ecrits
}

/// TSK-1160 : les addons du projet changent avec le binaire, pas avec le client : quand l'etape `ui`
/// deja produite pour ce client est reprise, ils sont remis a jour (seuls ceux qui different sont
/// reecrits). Sans cela, un addon modifie restait dans sa version du premier lancement.
pub fn rafraichir_les_addons_du_projet(sortie: &Path, profil: &str) -> (usize, Vec<String>) {
    let mut erreurs = Vec::new();
    let pack = dossier_du_pack(sortie, profil);
    if !pack.est_dossier() {
        return (0, erreurs);
    }
    let n = ecrire_les_addons_du_projet(&pack, true, &mut erreurs);
    (n, erreurs)
}

/// Produit le pack d'interface du profil depuis les MPQ (le dossier du pack est vide d'abord), puis
/// rejoue les retouches de `retouches` s'il est donne.
pub fn produire(set: &MpqSet, sortie: &Path, profil: &str, retouches: Option<&Path>) -> Rapport {
    let pack = dossier_du_pack(sortie, profil);
    let mut r = Rapport::default();
    if pack.existe() {
        if let Err(e) = quest3d_plateforme::fs::remove_dir_all(&pack) {
            r.erreurs.push(format!("{} : {e}", pack.display()));
            return r;
        }
    }
    for nom in fichiers_d_interface(set) {
        let Some(octets) = set.read(&nom) else { continue };
        r.lus += 1;
        let relatif = nom.replace('\\', "/");
        let relatif = relatif.strip_prefix("Interface/").unwrap_or(&relatif).to_string();
        let bas = relatif.to_ascii_lowercase();
        if bas.ends_with(".xml") {
            let texte = String::from_utf8_lossy(&octets);
            let texte = texte.trim_start_matches('\u{feff}');
            let compile = if bas.ends_with("/bindings.xml") { compiler_les_bindings(texte, &nom) } else { quest3d_lua::framexml::Compilateur::compiler(texte, &nom) };
            match compile {
                Ok(lua) => {
                    if ecrire(&pack.join(format!("{relatif}.lua")), lua.as_bytes(), &mut r.erreurs) {
                        r.compiles += 1;
                    }
                }
                Err(e) => r.erreurs.push(format!("{nom} : {e}")),
            }
        } else if ecrire(&pack.join(&relatif), &octets, &mut r.erreurs) {
            r.copies += 1;
        }
    }
    r.addons_du_projet = ecrire_les_addons_du_projet(&pack, false, &mut r.erreurs);
    if let Some(dossier) = retouches.map(|d| d.join(profil)).filter(|d| d.est_dossier()) {
        let (appliquees, erreurs) = appliquer_les_retouches(&dossier, &pack);
        r.retouches_appliquees = appliquees;
        r.erreurs.extend(erreurs);
    }
    r
}

/// Tous les fichiers sous `racine`, en chemins relatifs avec `/`.
pub fn fichiers_sous(racine: &Path) -> Vec<String> {
    let mut sortie = Vec::new();
    let mut pile = vec![racine.to_path_buf()];
    while let Some(d) = pile.pop() {
        let Ok(entrees) = quest3d_plateforme::fs::read_dir(&d) else { continue };
        for e in entrees.flatten() {
            let p = e.path();
            if p.est_dossier() {
                pile.push(p);
            } else if !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("._")) {
                sortie.push(p.strip_prefix(racine).unwrap_or(&p).to_string_lossy().replace('\\', "/"));
            }
        }
    }
    sortie.sort();
    sortie
}

/// Rejoue les correctifs `<rel>.patch` de `dossier` sur les fichiers de `pack`. Rend (appliques, erreurs).
pub fn appliquer_les_retouches(dossier: &Path, pack: &Path) -> (usize, Vec<String>) {
    let mut appliques = 0;
    let mut erreurs = Vec::new();
    for rel in fichiers_sous(dossier).into_iter().filter(|r| r.ends_with(".patch")) {
        let cible_rel = rel.trim_end_matches(".patch");
        let cible = pack.join(cible_rel);
        let Ok(texte) = quest3d_plateforme::fs::read_to_string(dossier.join(&rel)) else { continue };
        // Les `.lua` du client sont en CRLF, les correctifs captures en LF (`lire_texte`) : rejouer sur du LF
        // puis rendre au fichier ses fins de ligne.
        let brut = quest3d_plateforme::fs::read_to_string(&cible).unwrap_or_default();
        let crlf = brut.contains("\r\n");
        let actuel = brut.replace("\r\n", "\n");
        let patch = match diffy::Patch::from_str(&texte) {
            Ok(p) => p,
            Err(e) => {
                erreurs.push(format!("retouche {rel} illisible : {e}"));
                continue;
            }
        };
        match diffy::apply(&actuel, &patch) {
            Ok(nouveau) => {
                let nouveau = if crlf { nouveau.replace('\n', "\r\n") } else { nouveau };
                if ecrire(&cible, nouveau.as_bytes(), &mut erreurs) {
                    appliques += 1;
                }
            }
            Err(e) => erreurs.push(format!("retouche {rel} non applicable (le fichier genere a change) : {e}")),
        }
    }
    (appliques, erreurs)
}

/// Resultat d'une comparaison de deux packs, par chemin relatif (celui d'ici quand la casse differe).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Comparaison {
    pub identiques: Vec<String>,
    /// Differents, `.lua` / `.toc` copies tels quels : de vraies retouches manuelles.
    pub retouches: Vec<String>,
    /// Differents, `.xml.lua` : compilateur different (Rust contre Python) ou retouche.
    pub compiles_differents: Vec<String>,
    pub seulement_ici: Vec<String>,
    pub seulement_dans_la_reference: Vec<String>,
    /// Meme fichier, casse differente : (ici, reference). Compte aussi dans une categorie de contenu.
    pub casse_differente: Vec<(String, String)>,
}

impl Comparaison {
    pub fn resume(&self) -> String {
        format!(
            "{} identiques, {} retouches manuelles (.lua/.toc), {} compiles differents (.xml.lua), {} seulement ici, {} seulement dans la reference, {} casse(s) differente(s)",
            self.identiques.len(),
            self.retouches.len(),
            self.compiles_differents.len(),
            self.seulement_ici.len(),
            self.seulement_dans_la_reference.len(),
            self.casse_differente.len()
        )
    }

    /// Rapport complet, une ligne par fichier.
    pub fn rapport(&self) -> String {
        let mut t = format!("{}\n", self.resume());
        for (ici, reference) in &self.casse_differente {
            t.push_str(&format!("casse differente : {ici} (reference : {reference})\n"));
        }
        for (titre, liste) in [
            ("retouche manuelle", &self.retouches),
            ("seulement dans la reference", &self.seulement_dans_la_reference),
            ("seulement ici", &self.seulement_ici),
            ("compile different", &self.compiles_differents),
        ] {
            for f in liste {
                t.push_str(&format!("{titre} : {f}\n"));
            }
        }
        t
    }
}

fn lire_texte(racine: &Path, rel: &str) -> String {
    quest3d_plateforme::fs::read(racine.join(rel)).map(|o| String::from_utf8_lossy(&o).replace("\r\n", "\n")).unwrap_or_default()
}

/// Compare le pack `ici` a celui de `reference` (chemins compares sans casse, contenu a l'octet
/// pres, fins de ligne CRLF ramenees a LF).
pub fn comparer(ici: &Path, reference: &Path) -> Comparaison {
    let b: BTreeMap<String, String> = fichiers_sous(reference).into_iter().map(|f| (f.to_ascii_lowercase(), f)).collect();
    let mut apparies: HashSet<String> = HashSet::new();
    let mut c = Comparaison::default();
    for f in fichiers_sous(ici) {
        let Some(r) = b.get(&f.to_ascii_lowercase()) else {
            c.seulement_ici.push(f);
            continue;
        };
        apparies.insert(r.to_ascii_lowercase());
        if *r != f {
            c.casse_differente.push((f.clone(), r.clone()));
        }
        if lire_texte(ici, &f) == lire_texte(reference, r) {
            c.identiques.push(f);
        } else if f.ends_with(".xml.lua") {
            c.compiles_differents.push(f);
        } else {
            c.retouches.push(f);
        }
    }
    c.seulement_dans_la_reference = b.iter().filter(|(k, _)| !apparies.contains(*k)).map(|(_, v)| v.clone()).collect();
    c
}

/// Ecrit dans `dossier` un correctif `<rel>.patch` par retouche manuelle (`.lua`/`.toc` differents)
/// et par fichier qui n'existe que dans la reference ; avec `avec_compiles`, aussi pour chaque
/// `.xml.lua` different (gros quand la reference vient d'un autre compilateur). La prochaine
/// generation qui rejoue ces correctifs donne la reference pour ces fichiers. Rend leur nombre.
pub fn capturer_les_retouches(ici: &Path, reference: &Path, dossier: &Path, avec_compiles: bool) -> std::io::Result<usize> {
    let c = comparer(ici, reference);
    let reference_de = |rel: &str| c.casse_differente.iter().find(|(i, _)| i == rel).map_or(rel.to_string(), |(_, r)| r.clone());
    let compiles: &[String] = if avec_compiles { &c.compiles_differents } else { &[] };
    // `X.lua` de la reference sans `X.lua` ici mais avec `X.xml.lua` : ancienne compilation de `X.xml`
    // sous l'autre nom (compilateur Python) ; le client execute `X.xml.lua` a sa place (TSK-1009).
    let anciens_alias = |rel: &&String| !(rel.ends_with(".lua") && !rel.ends_with(".xml.lua") && ici.join(format!("{}.xml.lua", rel.trim_end_matches(".lua"))).est_fichier());
    let mut n = 0;
    for rel in c.retouches.iter().chain(compiles).chain(c.seulement_dans_la_reference.iter().filter(anciens_alias)) {
        let avant = lire_texte(ici, rel);
        let apres = lire_texte(reference, &reference_de(rel));
        let patch = diffy::create_patch(&avant, &apres);
        let cible = dossier.join(format!("{rel}.patch"));
        if let Some(d) = cible.parent() {
            quest3d_plateforme::fs::create_dir_all(d)?;
        }
        quest3d_plateforme::fs::write(cible, patch.to_string())?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_mpq::ecriture::ecrire_une_archive;

    fn dossier(nom: &str) -> PathBuf {
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-ui-{nom}-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        d
    }

    const TOC: &str = "## Interface: 30300\nUIParent.xml\nUIParent.lua\n";
    const XML: &str = r#"<Ui><Script file="UIParent.lua"/><Include file="Fonts.xml"/><Frame name="UIParent"/></Ui>"#;
    const BINDINGS: &str = r#"<Bindings><Binding name="JUMP" runOnUp="true" header="MOVEMENT">JumpOrAscendStart();</Binding><Binding name="TOGGLEBAG1">ToggleBackpack();</Binding></Bindings>"#;

    fn client() -> PathBuf {
        let d = dossier("client");
        // Archive de base, correctif qui remplace UIParent.lua.
        let base = ecrire_une_archive(&[
            ("Interface\\FrameXML\\FrameXML.toc", TOC.as_bytes()),
            ("Interface\\FrameXML\\UIParent.xml", XML.as_bytes()),
            ("Interface\\FrameXML\\UIParent.lua", b"print('base')"),
            ("Interface\\FrameXML\\Bindings.xml", BINDINGS.as_bytes()),
            ("Interface\\GlueXML\\GlueXML.toc", b"## Interface: 30300\n"),
            ("Interface\\AddOns\\Blizzard_TimeManager\\Blizzard_TimeManager.toc", b"## Interface: 30300\nBlizzard_TimeManager.lua\n"),
            ("Interface\\AddOns\\Blizzard_TimeManager\\Blizzard_TimeManager.lua", b"-- horloge"),
            ("Interface\\Glues\\Common\\Glue.blp", b"BLP2"),
            ("DBFilesClient\\Map.dbc", b"WDBC"),
        ]);
        quest3d_plateforme::fs::write(d.join("common.MPQ"), base).unwrap();
        // Fonts.xml dans une archive a part : retrouve par l'Include meme si la liste manquait.
        quest3d_plateforme::fs::write(d.join("common-2.MPQ"), ecrire_une_archive(&[("Interface\\FrameXML\\Fonts.xml", br#"<Ui><Font name="GameFontNormal" virtual="true"/></Ui>"#)])).unwrap();
        quest3d_plateforme::fs::write(d.join("patch.MPQ"), ecrire_une_archive(&[("Interface\\FrameXML\\UIParent.lua", b"print('patch')")])).unwrap();
        d
    }

    #[test]
    fn les_references_des_toc_et_des_xml_se_resolvent() {
        assert_eq!(references("Interface\\FrameXML\\FrameXML.toc", TOC), ["Interface\\FrameXML\\UIParent.xml", "Interface\\FrameXML\\UIParent.lua"]);
        assert_eq!(references("Interface/FrameXML/UIParent.xml", XML), ["Interface\\FrameXML\\UIParent.lua", "Interface\\FrameXML\\Fonts.xml"]);
        assert!(est_un_fichier_d_interface("Interface\\AddOns\\Blizzard_TalentUI\\Blizzard_TalentUI.lua"));
        assert!(!est_un_fichier_d_interface("Interface\\Glues\\Common\\Glue.blp"));
        assert!(!est_un_fichier_d_interface("Interface\\AddOns\\MonAddon\\MonAddon.lua"));
    }

    #[test]
    fn les_bindings_suivent_l_ordre_et_les_attributs_du_script_python() {
        let lua = compiler_les_bindings(BINDINGS, "Bindings.xml").unwrap();
        assert_eq!(
            lua,
            "-- Genere par wow_bindings_compiler.py depuis Bindings.xml (TSK-694). Ne pas editer.\n__QUEST3D_BINDINGS__ = __QUEST3D_BINDINGS__ or {}\nlocal B = __QUEST3D_BINDINGS__\n\
B[#B + 1] = { name = \"JUMP\", header = \"MOVEMENT\", runOnUp = true, func = function(keystate)\nJumpOrAscendStart();\nend }\n\
B[#B + 1] = { name = \"TOGGLEBAG1\", func = function(keystate)\nToggleBackpack();\nend }\n"
        );
    }

    #[test]
    fn le_pack_se_produit_se_compare_et_rejoue_ses_retouches() {
        let c = client();
        let set = MpqSet::open(&c, &[] as &[&Path]).unwrap();
        let fichiers = fichiers_d_interface(&set);
        assert!(fichiers.contains(&"Interface\\FrameXML\\Fonts.xml".to_string()), "{fichiers:?}");
        assert!(!fichiers.iter().any(|f| f.ends_with(".blp")));

        let sortie = dossier("sortie");
        let r = produire(&set, &sortie, "wotlk-hd", None);
        assert!(r.erreurs.is_empty(), "{:?}", r.erreurs);
        assert_eq!((r.compiles, r.addons_du_projet), (3, ADDONS_DU_PROJET.len()), "UIParent, Fonts, Bindings");
        let pack = dossier_du_pack(&sortie, "wotlk-hd");
        assert_eq!(quest3d_plateforme::fs::read_to_string(pack.join("FrameXML/UIParent.lua")).unwrap(), "print('patch')", "le correctif l'emporte");
        assert!(quest3d_plateforme::fs::read_to_string(pack.join("FrameXML/UIParent.xml.lua")).unwrap().contains("UIParent"));
        assert!(pack.join("FrameXML/Bindings.xml.lua").est_fichier() && pack.join("AddOns/Quest3D/Bindings.xml.lua").est_fichier());
        assert!(pack.join("AddOns/Blizzard_TimeManager/Blizzard_TimeManager.lua").est_fichier());

        // Une reference retouchee : un .lua modifie a la main, un .xml.lua d'un autre compilateur, un fichier en plus.
        let reference = dossier("reference");
        for f in fichiers_sous(&pack) {
            quest3d_plateforme::fs::create_dir_all(reference.join(&f).parent().unwrap()).unwrap();
            quest3d_plateforme::fs::copy(pack.join(&f), reference.join(&f)).unwrap();
        }
        quest3d_plateforme::fs::write(reference.join("FrameXML/UIParent.lua"), "print('patch')\nprint('retouche')").unwrap();
        quest3d_plateforme::fs::write(reference.join("FrameXML/Fonts.xml.lua"), "-- Auto-generated by Quest3D FrameXML Compiler\n").unwrap();
        quest3d_plateforme::fs::write(reference.join("FrameXML/Ajout.lua"), "-- ajoute a la main").unwrap();
        // Ancienne compilation de Fonts.xml sous Fonts.lua (pack du Mac) : comparee, jamais capturee.
        quest3d_plateforme::fs::write(reference.join("FrameXML/Fonts.lua"), "-- Auto-generated by Quest3D FrameXML Compiler\n").unwrap();
        let c1 = comparer(&pack, &reference);
        assert_eq!((c1.retouches.clone(), c1.compiles_differents.clone(), c1.seulement_dans_la_reference.clone()), (vec!["FrameXML/UIParent.lua".to_string()], vec!["FrameXML/Fonts.xml.lua".to_string()], vec!["FrameXML/Ajout.lua".to_string(), "FrameXML/Fonts.lua".to_string()]));

        // Meme fichier, autre casse : apparie, signale, pas « seulement ici ».
        quest3d_plateforme::fs::rename(reference.join("FrameXML/UIParent.xml.lua"), reference.join("FrameXML/UiParent.xml.lua")).unwrap();
        let cc = comparer(&pack, &reference);
        assert_eq!(cc.casse_differente, vec![("FrameXML/UIParent.xml.lua".to_string(), "FrameXML/UiParent.xml.lua".to_string())]);
        assert!(cc.seulement_ici.is_empty() && cc.identiques.contains(&"FrameXML/UIParent.xml.lua".to_string()), "{}", cc.rapport());
        quest3d_plateforme::fs::rename(reference.join("FrameXML/UiParent.xml.lua"), reference.join("FrameXML/UIParent.xml.lua")).unwrap();

        let retouches = dossier("retouches");
        assert_eq!(capturer_les_retouches(&pack, &reference, &retouches.join("wotlk-hd"), false).unwrap(), 2, "sans les compiles");
        assert_eq!(capturer_les_retouches(&pack, &reference, &retouches.join("wotlk-hd"), true).unwrap(), 3);
        let r2 = produire(&set, &sortie, "wotlk-hd", Some(&retouches));
        assert!(r2.erreurs.is_empty(), "{:?}", r2.erreurs);
        assert_eq!(r2.retouches_appliquees, 3);
        let c2 = comparer(&pack, &reference);
        assert!(c2.retouches.is_empty() && c2.compiles_differents.is_empty(), "{}", c2.rapport());
        assert_eq!(c2.seulement_dans_la_reference, ["FrameXML/Fonts.lua"], "l'ancien alias n'est pas recree");
        for d in [c, sortie, reference, retouches] {
            let _ = quest3d_plateforme::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn tsk1030_une_retouche_capturee_se_rejoue_sur_un_lua_en_crlf() {
        let (pack, reference, retouches) = (dossier("crlf-pack"), dossier("crlf-ref"), dossier("crlf-retouches"));
        quest3d_plateforme::fs::create_dir_all(pack.join("FrameXML")).unwrap();
        quest3d_plateforme::fs::create_dir_all(reference.join("FrameXML")).unwrap();
        quest3d_plateforme::fs::write(pack.join("FrameXML/A.lua"), "a = 1\r\nb = 2\r\n").unwrap();
        quest3d_plateforme::fs::write(reference.join("FrameXML/A.lua"), "a = 1\r\nb = 3\r\n").unwrap();
        assert_eq!(capturer_les_retouches(&pack, &reference, &retouches, false).unwrap(), 1);
        let (n, erreurs) = appliquer_les_retouches(&retouches, &pack);
        assert!(erreurs.is_empty(), "{erreurs:?}");
        assert_eq!(n, 1);
        assert_eq!(quest3d_plateforme::fs::read_to_string(pack.join("FrameXML/A.lua")).unwrap(), "a = 1\r\nb = 3\r\n", "fins de ligne gardees");
        for d in [pack, reference, retouches] {
            let _ = quest3d_plateforme::fs::remove_dir_all(d);
        }
    }

    /// TSK-1160 : un pack deja produit recoit la version courante des addons du projet ; un fichier
    /// identique n'est pas reecrit, et sans pack rien n'est cree.
    #[test]
    fn tsk1160_les_addons_du_projet_suivent_le_binaire() {
        let sortie = quest3d_plateforme::env::temp_dir().join(format!("tsk1160-addons-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&sortie);
        assert_eq!(rafraichir_les_addons_du_projet(&sortie, "wotlk-stock").0, 0, "sans pack : rien");
        assert!(!sortie.existe());
        let pack = dossier_du_pack(&sortie, "wotlk-stock");
        let options = pack.join("AddOns/Quest3D_Options/Quest3D_Options.lua");
        quest3d_plateforme::fs::create_dir_all(options.parent().unwrap()).unwrap();
        quest3d_plateforme::fs::write(&options, "-- version du premier lancement").unwrap();
        let (n, erreurs) = rafraichir_les_addons_du_projet(&sortie, "wotlk-stock");
        assert!(erreurs.is_empty(), "{erreurs:?}");
        assert_eq!(n, ADDONS_DU_PROJET.len(), "tous ecrits la premiere fois");
        let attendu = ADDONS_DU_PROJET.iter().find(|(r, _)| r.ends_with("Quest3D_Options.lua")).unwrap().1;
        assert_eq!(quest3d_plateforme::fs::read_to_string(&options).unwrap(), attendu);
        assert_eq!(rafraichir_les_addons_du_projet(&sortie, "wotlk-stock").0, 0, "a jour : rien a reecrire");
        let _ = quest3d_plateforme::fs::remove_dir_all(&sortie);
    }
}
