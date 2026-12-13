//! TSK-1153 lot A -- personnages HD (Forever, Classic moderne) : modele, choix de personnalisation,
//! geosets et peau composee, d'apres les tables `ChrModel` / `ChrCustomization*` / `ChrModelTexture*`.
//!
//! Le 3.3.5a compose la peau depuis `CharSections` ; les modeles HD la composent depuis les choix du
//! joueur : chaque choix porte des elements (`ChrCustomizationElement`), dont des materiaux
//! (`ChrCustomizationMaterial` : cible de texture + fichier) et des geosets. La cible donne un calque
//! (`ChrModelTextureLayer` : type de texture du modele, mode de melange, sections), le type donne la
//! toile (`ChrModelMaterial` : dimensions) et la section un rectangle (`CharComponentTextureSections`).
//! Reference : wow.export (`DBCharacterCustomization.js`, `character-appearance.js`,
//! `CharMaterialRenderer.js` et `char.fragment.shader`), reproduit ici sur le CPU. WoWee ne couvre
//! pas ce systeme (3.3.5a seulement).

use std::collections::{BTreeMap, HashMap};
use std::io;

use quest3d_formats::dbd::{Schema, Table};

/// Le build dont les schemas sont embarques (`dbd/`).
pub const BUILD: &str = "1.60.1.70450";

/// Type de texture de la peau du corps (les autres types se lient tels quels, voir wow.export).
pub const TEXTURE_PEAU: u32 = 1;

const SCHEMAS: &[(&str, &str)] = &[
    ("ChrModel", include_str!("../dbd/ChrModel.dbd")),
    ("ChrRaceXChrModel", include_str!("../dbd/ChrRaceXChrModel.dbd")),
    ("CreatureDisplayInfo", include_str!("../dbd/CreatureDisplayInfo.dbd")),
    ("CreatureModelData", include_str!("../dbd/CreatureModelData.dbd")),
    ("ChrCustomizationOption", include_str!("../dbd/ChrCustomizationOption.dbd")),
    ("ChrCustomizationChoice", include_str!("../dbd/ChrCustomizationChoice.dbd")),
    ("ChrCustomizationElement", include_str!("../dbd/ChrCustomizationElement.dbd")),
    ("ChrCustomizationGeoset", include_str!("../dbd/ChrCustomizationGeoset.dbd")),
    ("ChrCustomizationMaterial", include_str!("../dbd/ChrCustomizationMaterial.dbd")),
    ("ChrModelTextureLayer", include_str!("../dbd/ChrModelTextureLayer.dbd")),
    ("ChrModelMaterial", include_str!("../dbd/ChrModelMaterial.dbd")),
    ("CharComponentTextureSections", include_str!("../dbd/CharComponentTextureSections.dbd")),
    ("TextureFileData", include_str!("../dbd/TextureFileData.dbd")),
    ("ChrCustomizationConversion", include_str!("../dbd/ChrCustomizationConversion.dbd")),
    ("ChrCustomization", include_str!("../dbd/ChrCustomization.dbd")),
];

/// FileDataID des tables (stables d'un build a l'autre) : le client lit sans liste de fichiers.
pub fn file_data_id(table: &str) -> Option<u32> {
    Some(match table {
        "ChrModel" => 3384313,
        "ChrRaceXChrModel" => 3490304,
        "CreatureDisplayInfo" => 1108759,
        "CreatureModelData" => 1365368,
        "ChrCustomizationOption" => 3384247,
        "ChrCustomizationChoice" => 3450554,
        "ChrCustomizationElement" => 3512765,
        "ChrCustomizationGeoset" => 3456171,
        "ChrCustomizationMaterial" => 3459652,
        "ChrModelTextureLayer" => 3548976,
        "ChrModelMaterial" => 3566562,
        "CharComponentTextureSections" => 1360263,
        "TextureFileData" => 982459,
        "ChrCustomizationConversion" => 3463337,
        "ChrCustomization" => 1611874,
        "ChrCustomizationReq" => 3450453,
        _ => return None,
    })
}

/// TSK-1153 lot C : animations externes d'un M2 MD21 (chunk `AFID` : id, variante, FileDataID).
pub fn animations_afid(m2: &[u8]) -> HashMap<(u16, u16), u32> {
    let mut v = HashMap::new();
    let mut pos = 0usize;
    while pos + 8 <= m2.len() {
        let taille = u32::from_le_bytes(m2[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let Some(corps) = m2.get(pos + 8..pos + 8 + taille) else { break };
        if &m2[pos..pos + 4] == b"AFID" {
            for e in corps.as_chunks::<8>().0 {
                let f = u32::from_le_bytes(e[4..8].try_into().unwrap());
                if f != 0 {
                    v.insert((u16::from_le_bytes([e[0], e[1]]), u16::from_le_bytes([e[2], e[3]])), f);
                }
            }
        }
        pos += 8 + taille;
    }
    v
}

/// Le contenu d'animation d'un `.anim` : le corps du chunk `AFM2` (Legion et suivants, adresses
/// relatives a ce corps), sinon le fichier tel quel (format WotLK).
pub fn contenu_d_anim(octets: Vec<u8>) -> Vec<u8> {
    let mut pos = 0usize;
    while pos + 8 <= octets.len() {
        let taille = u32::from_le_bytes(octets[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if pos + 8 + taille > octets.len() {
            break;
        }
        match &octets[pos..pos + 4] {
            b"AFM2" => return octets[pos + 8..pos + 8 + taille].to_vec(),
            b"AFSA" | b"AFSB" => pos += 8 + taille,
            _ => break,
        }
    }
    octets
}

/// Le bloc `MD20` d'un fichier MD21 (les adresses du modele y sont relatives), ou le fichier.
/// Le corps du premier chunk `id` d'un fichier chunke (M2 `MD21`, `.skel`).
pub fn chunk<'a>(fichier: &'a [u8], id: &[u8; 4]) -> Option<&'a [u8]> {
    let mut pos = 0usize;
    while pos + 8 <= fichier.len() {
        let taille = u32::from_le_bytes(fichier[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let corps = fichier.get(pos + 8..pos + 8 + taille)?;
        if &fichier[pos..pos + 4] == id {
            return Some(corps);
        }
        pos += 8 + taille;
    }
    None
}

/// TSK-1386 : FileDataID du squelette externe (`SKID`) d'un M2 `MD21`.
pub fn squelette_externe(m2: &[u8]) -> Option<u32> {
    chunk(m2, b"SKID").filter(|c| c.len() >= 4).map(|c| u32::from_le_bytes(c[..4].try_into().unwrap()))
}

/// TSK-1386 : greffe le squelette d'un `.skel` (wowdev « M2/.skel ») dans le bloc `MD20` d'un modele qui n'a pas ses os
/// (Retail). Les os (`SKB1`) et les sequences (`SKS1`) sont recopies au bout du bloc, leurs decalages (relatifs au debut
/// du chunk) recales ; les pistes des sequences integrees (drapeau 0x20) et globales aussi. Les sequences externes
/// gardent le decalage relatif a leur `.anim` (`integrer_les_anims_externes` s'en charge). Rend le bloc `MD20` complete.
// shortcut: le squelette parent (`SKPD`) n'est pas suivi ; a faire si un modele Retail n'a pas d'os apres greffe.
pub fn greffer_le_squelette(md20: &[u8], skel: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |b: &[u8], o: usize| b.get(o..o + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap()));
    let (skb1, sks1) = (chunk(skel, b"SKB1")?, chunk(skel, b"SKS1")?);
    let mut d = md20.to_vec();
    let poser = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
    // Sequences d'abord : leurs drapeaux disent quelles pistes sont dans le squelette.
    let base_s = d.len().next_multiple_of(16);
    d.resize(base_s, 0);
    d.extend_from_slice(sks1);
    // SKS1 : boucles globales, sequences, table des sequences ; MD20 : 20, 28, 36.
    for (src, dst) in [(0usize, 20usize), (8, 28), (16, 36)] {
        let (n, o) = (u32_at(sks1, src)?, u32_at(sks1, src + 4)?);
        poser(&mut d, dst, n);
        poser(&mut d, dst + 4, if n > 0 { o + base_s as u32 } else { 0 });
    }
    let (nseq, oseq) = (u32_at(sks1, 8)? as usize, u32_at(sks1, 12)? as usize);
    let integree: Vec<bool> = (0..nseq).map(|i| u32_at(sks1, oseq + i * 64 + 12).is_some_and(|f| f & 0x20 != 0)).collect();
    let base_b = d.len().next_multiple_of(16);
    d.resize(base_b, 0);
    d.extend_from_slice(skb1);
    // SKB1 : os, table des os cles ; MD20 : 44, 52.
    for (src, dst) in [(0usize, 44usize), (8, 52)] {
        let (n, o) = (u32_at(skb1, src)?, u32_at(skb1, src + 4)?);
        poser(&mut d, dst, n);
        poser(&mut d, dst + 4, if n > 0 { o + base_b as u32 } else { 0 });
    }
    let (nos, oos) = (u32_at(skb1, 0)? as usize, base_b + u32_at(skb1, 4)? as usize);
    for i in 0..nos {
        // M2CompBone (88 octets) : pistes translation, rotation, echelle a 16, 36, 56 (20 octets chacune).
        for piste in [16usize, 36, 56] {
            let p = oos + i * 88 + piste;
            let globale = d.get(p + 2..p + 4).map(|v| i16::from_le_bytes([v[0], v[1]]))? >= 0;
            for tab in [p + 4, p + 12] {
                let (n, o) = (u32_at(&d, tab)? as usize, u32_at(&d, tab + 4)? as usize);
                if n == 0 {
                    continue;
                }
                let o = o + base_b;
                poser(&mut d, tab + 4, o as u32);
                for s in 0..n {
                    let e = o + s * 8;
                    let (m, io) = (u32_at(&d, e)?, u32_at(&d, e + 4)?);
                    if m > 0 && (globale || integree.get(s).copied().unwrap_or(false)) {
                        poser(&mut d, e + 4, io + base_b as u32);
                    }
                }
            }
        }
    }
    Some(d)
}

pub fn bloc_md20(m2: &[u8]) -> &[u8] {
    if m2.starts_with(b"MD21") && m2.len() >= 8 {
        let taille = u32::from_le_bytes(m2[4..8].try_into().unwrap()) as usize;
        if let Some(b) = m2.get(8..8 + taille) {
            return b;
        }
    }
    m2
}

/// TSK-1153 lot D : geosets d'equipement 3.3.5a (`ItemDisplayInfo.GeosetGroup`) par emplacement :
/// gants (4), bottes (5), manches et robe (8, 13), genoux (9), cape (15), tabard (12). Rend les
/// geosets voulus (`groupe * 100 + 1 + valeur`). `groupes(emplacement)` donne les trois valeurs.
pub fn geosets_d_equipement(groupes: impl Fn(usize) -> Option<[u32; 3]>) -> Vec<u16> {
    let g = |groupe: u16, v: u32| groupe * 100 + 1 + v as u16;
    let mut v = Vec::new();
    if let Some(x) = groupes(9).filter(|x| x[0] > 0) {
        v.push(g(4, x[0]));
    }
    if let Some(x) = groupes(7).filter(|x| x[0] > 0) {
        v.push(g(5, x[0]));
    }
    if let Some(x) = groupes(4) {
        if x[0] > 0 {
            v.push(g(8, x[0]));
        }
        if x[2] > 0 {
            v.push(g(13, x[2]));
        }
    }
    if let Some(x) = groupes(6) {
        if x[0] > 0 {
            v.push(g(9, x[0]));
        }
        if x[2] > 0 && !v.iter().any(|s| s / 100 == 13) {
            v.push(g(13, x[2]));
        }
    }
    if let Some(x) = groupes(14) {
        v.push(g(15, x[0]));
    }
    if groupes(18).is_some() {
        v.push(1202);
    }
    v
}

/// Geosets dessines (wow.export `apply_customization_geosets`) : par defaut 0, les `xx01`, les
/// `32xx`, sauf les groupes 17 (yeux brillants) et 35 ; puis les geosets que les options touchent
/// (`allumes` gagnent sur `eteints`) ; puis l'equipement, qui impose son geoset a son groupe. Sans
/// equipement, ni tabard (12) ni cape (15).
pub fn geosets_visibles(presents: &[u16], allumes: &[u16], eteints: &[u16], equipement: &[u16]) -> Vec<u16> {
    presents
        .iter()
        .copied()
        .filter(|&id| {
            // Le corps : jamais touche par une option (wow.export `if (geoset.id === 0) continue`).
            // La coiffure (type 0) eteignait tous les autres geosets du groupe 0, corps compris :
            // l'orque femme n'avait plus ni bras ni mains.
            if id == 0 {
                return true;
            }
            let groupe = id / 100;
            if let Some(e) = equipement.iter().find(|e| *e / 100 == groupe) {
                return id == *e;
            }
            if allumes.contains(&id) {
                return true;
            }
            if eteints.contains(&id) {
                return false;
            }
            // Tabard (12) : seulement equipe. Cape (15) : sans cape, le modele HD dessine 1501, la peau du haut du dos
            // (TSK-1292 : ecartee, elle laissait un trou transparent entre les epaules) ; les autres capes, equipees.
            id == 0 || (id % 100 == 1 || groupe == 32) && !matches!(groupe, 12 | 17 | 35)
        })
        .collect()
}

/// Les tables utiles, lues une fois.
pub struct Donnees {
    t: HashMap<&'static str, Table>,
}

/// Le modele HD d'une race et d'un sexe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeleHd {
    pub chr_model: u32,
    /// FileDataID du `.m2`.
    pub fichier: u32,
    /// `CharComponentTextureLayoutID`.
    pub disposition: u32,
}

/// Un rectangle d'une toile, en pixels (origine en haut a gauche).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub l: u32,
    pub h: u32,
}

/// Un calque a poser sur une toile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calque {
    pub cible: u32,
    pub fichier: u32,
    pub mode: u32,
    pub rect: Rect,
}

/// La toile d'un type de texture du modele et ses calques, dans l'ordre de pose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toile {
    pub type_texture: u32,
    pub largeur: u32,
    pub hauteur: u32,
    pub calques: Vec<Calque>,
}

impl Donnees {
    /// `lire("ChrModel")` rend le fichier `dbfilesclient/chrmodel.db2`.
    pub fn charger(mut lire: impl FnMut(&str) -> Option<Vec<u8>>) -> io::Result<Self> {
        let mut t = HashMap::new();
        for (nom, dbd) in SCHEMAS {
            let schema = Schema::pour_le_build(dbd, BUILD).ok_or_else(|| io::Error::other(format!("{nom} : pas de bloc pour {BUILD}")))?;
            let octets = lire(nom).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{nom} illisible")))?;
            let table = Table::lire(&octets, &schema).map_err(|e| io::Error::new(e.kind(), format!("{nom} : {e}")))?;
            t.insert(*nom, table);
        }
        Ok(Self { t })
    }

    /// TSK-1386 : les memes tables pour un autre build (Retail 12.1.5) : `schemas` donne (table, schema WoWDBDefs) ;
    /// chaque table est lue avec son bloc `build`.
    pub fn charger_au_build(mut lire: impl FnMut(&str) -> Option<Vec<u8>>, schemas: &[(&'static str, &str)], build: &str) -> io::Result<Self> {
        let mut t = HashMap::new();
        for (nom, dbd) in schemas {
            let schema = Schema::pour_le_build(dbd, build).ok_or_else(|| io::Error::other(format!("{nom} : pas de bloc pour {build}")))?;
            let octets = lire(nom).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{nom} illisible")))?;
            t.insert(*nom, Table::lire(&octets, &schema).map_err(|e| io::Error::new(e.kind(), format!("{nom} : {e}")))?);
        }
        Ok(Self { t })
    }

    /// TSK-1269 : les memes tables lues dans le client Cataclysm Classic 4.4.2 (`dbd/cata/`, ou le bloc 4.4.2 / 1.60.1
    /// d'une table inchangee). Sans `ChrCustomizationConversion` ni `ChrCustomization` : les choix y sont ceux du serveur.
    pub fn charger_cata(mut lire: impl FnMut(&str) -> Option<Vec<u8>>) -> io::Result<Self> {
        const CATA: &str = "4.4.2.60895";
        let tables: [(&'static str, &str, &str); 12] = [
            ("ChrModel", include_str!("../dbd/ChrModel.dbd"), CATA),
            ("ChrRaceXChrModel", include_str!("../dbd/cata/ChrRaceXChrModel.dbd"), CATA),
            ("CreatureDisplayInfo", include_str!("../dbd/cata/CreatureDisplayInfo.dbd"), CATA),
            ("CreatureModelData", include_str!("../dbd/cata/CreatureModelData.dbd"), CATA),
            ("ChrCustomizationOption", include_str!("../dbd/cata/ChrCustomizationOption.dbd"), CATA),
            ("ChrCustomizationChoice", include_str!("../dbd/cata/ChrCustomizationChoice.dbd"), CATA),
            ("ChrCustomizationElement", include_str!("../dbd/cata/ChrCustomizationElement.dbd"), CATA),
            ("ChrCustomizationGeoset", include_str!("../dbd/ChrCustomizationGeoset.dbd"), BUILD),
            ("ChrCustomizationMaterial", include_str!("../dbd/cata/ChrCustomizationMaterial.dbd"), CATA),
            ("ChrModelTextureLayer", include_str!("../dbd/cata/ChrModelTextureLayer.dbd"), CATA),
            ("ChrModelMaterial", include_str!("../dbd/ChrModelMaterial.dbd"), CATA),
            ("CharComponentTextureSections", include_str!("../dbd/CharComponentTextureSections.dbd"), CATA),
        ];
        let mut t = HashMap::new();
        for (nom, dbd, build) in tables {
            let schema = Schema::pour_le_build(dbd, build).ok_or_else(|| io::Error::other(format!("{nom} : pas de bloc pour {build}")))?;
            let octets = lire(nom).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{nom} illisible")))?;
            t.insert(nom, Table::lire(&octets, &schema).map_err(|e| io::Error::new(e.kind(), format!("{nom} : {e}")))?);
        }
        let octets = lire("TextureFileData").ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "TextureFileData illisible"))?;
        let schema = Schema::pour_le_build(include_str!("../dbd/cata/TextureFileData.dbd"), CATA).ok_or_else(|| io::Error::other("TextureFileData : pas de bloc"))?;
        t.insert("TextureFileData", Table::lire(&octets, &schema)?);
        Ok(Self { t })
    }

    fn table(&self, nom: &str) -> &Table {
        &self.t[nom]
    }

    /// Avertissements de lecture (sections chiffrees sans cle...), par table.
    pub fn avertissements(&self) -> Vec<String> {
        self.t.iter().flat_map(|(n, t)| t.db.avertissements.iter().map(move |a| format!("{n} : {a}"))).collect()
    }

    /// Race (`ChrRaces`) et sexe (0 homme, 1 femme) : `ChrRaceXChrModel` -> `ChrModel` ->
    /// `CreatureDisplayInfo` -> `CreatureModelData.FileDataID`.
    pub fn modele(&self, race: u32, sexe: u32) -> Option<ModeleHd> {
        let rx = self.table("ChrRaceXChrModel");
        let ligne = (0..rx.len()).find(|&i| rx.u(i, "ChrRacesID") == race && rx.u(i, "Sex") == sexe)?;
        let chr_model = rx.u(ligne, "ChrModelID");
        let cm = self.table("ChrModel");
        let l = cm.ligne_de(chr_model)?;
        let cdi = self.table("CreatureDisplayInfo");
        let modele = cdi.u(cdi.ligne_de(cm.u(l, "DisplayID"))?, "ModelID");
        let cmd = self.table("CreatureModelData");
        let fichier = cmd.u(cmd.ligne_de(modele)?, "FileDataID");
        Some(ModeleHd { chr_model, fichier, disposition: cm.u(l, "CharComponentTextureLayoutID") })
    }

    /// Options du modele (identifiant, drapeaux) et leurs choix, par `OrderIndex`.
    pub fn options(&self, chr_model: u32) -> Vec<(u32, u32, Vec<u32>)> {
        let o = self.table("ChrCustomizationOption");
        let c = self.table("ChrCustomizationChoice");
        let mut par_option: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
        for i in 0..c.len() {
            par_option.entry(c.u(i, "ChrCustomizationOptionID")).or_default().push((c.u(i, "OrderIndex"), c.id(i)));
        }
        let mut v: Vec<(u32, u32, u32, Vec<u32>)> = (0..o.len())
            .filter(|&i| o.u(i, "ChrModelID") == chr_model)
            .map(|i| {
                let mut choix = par_option.remove(&o.id(i)).unwrap_or_default();
                choix.sort();
                (o.u(i, "OrderIndex"), o.id(i), o.u(i, "Flags"), choix.into_iter().map(|(_, id)| id).collect())
            })
            .collect();
        v.sort();
        v.into_iter().map(|(_, id, f, c)| (id, f, c)).collect()
    }

    /// Nom (`Name_lang`) d'une option et d'un choix, pour les journaux.
    pub fn nom_d_option(&self, option: u32) -> &str {
        let o = self.table("ChrCustomizationOption");
        o.ligne_de(option).map_or("", |l| o.chaine(l, "Name_lang"))
    }

    pub fn nom_de_choix(&self, choix: u32) -> &str {
        let c = self.table("ChrCustomizationChoice");
        c.ligne_de(choix).map_or("", |l| c.chaine(l, "Name_lang"))
    }

    /// Lignes de `ChrCustomizationConversion` d'une race et d'un sexe (sonde) :
    /// (OptionID, Data, choix, DependentOptionID, DependentData).
    pub fn conversions(&self, race: u32, sexe: u32) -> Vec<(u32, u32, u32, u32, u32)> {
        let t = self.table("ChrCustomizationConversion");
        (0..t.len())
            .filter(|&i| t.u(i, "ChrRacesID") == race && t.u(i, "Sex") == sexe)
            .map(|i| (t.u(i, "OptionID"), t.u(i, "Data"), t.u(i, "ChrCustomizationChoiceID"), t.u(i, "DependentOptionID"), t.u(i, "DependentData")))
            .collect()
    }

    /// `ChrCustomization` d'une option (sonde) : (identifiant, BaseSection, UiCustomizationType, Flags, ComponentSection).
    pub fn personnalisation_d_option(&self, option: u32) -> Option<(u32, u32, u32, u32, [u32; 3])> {
        let o = self.table("ChrCustomizationOption");
        let id = o.u(o.ligne_de(option)?, "ChrCustomizationID");
        let c = self.table("ChrCustomization");
        let l = c.ligne_de(id)?;
        Some((id, c.u(l, "BaseSection"), c.u(l, "UiCustomizationType"), c.u(l, "Flags"), [0, 1, 2].map(|i| c.val(l, "ComponentSection", i))))
    }

    /// TSK-1153 lot B : les choix HD d'une apparence 3.3.5 (`octets` : peau, visage, coiffure, couleur
    /// des cheveux, pilosite, comme `PLAYER_BYTES`), voir `resoudre_l_apparence`.
    pub fn choix_de_l_apparence(&self, race: u32, sexe: u32, chr_model: u32, octets: [u32; 5]) -> Vec<u32> {
        let o = self.table("ChrCustomizationOption");
        let c = self.table("ChrCustomization");
        let options: Vec<OptionHd> = self
            .options(chr_model)
            .into_iter()
            .map(|(id, drapeaux, choix)| {
                let ui = o.ligne_de(id).and_then(|l| c.ligne_de(o.u(l, "ChrCustomizationID"))).map(|l| c.u(l, "UiCustomizationType"));
                OptionHd { id, ui, par_defaut: drapeaux & 0x20 == 0, choix }
            })
            .collect();
        resoudre_l_apparence(&options, &self.conversions(race, sexe), octets)
    }

    /// TSK-1153 lot D : les sections d'une disposition (`SectionType` -> rectangle), pour poser les
    /// pieces d'armure 3.3.5a (`ItemDisplayInfo` : bras haut, bras bas, mains, torse haut, torse bas,
    /// jambes haut, jambes bas, pieds = sections 0 a 7).
    pub fn sections(&self, disposition: u32) -> BTreeMap<u32, Rect> {
        let sec = self.table("CharComponentTextureSections");
        (0..sec.len())
            .filter(|&s| sec.u(s, "CharComponentTextureLayoutID") == disposition)
            .map(|s| (sec.u(s, "SectionType"), Rect { x: sec.u(s, "X"), y: sec.u(s, "Y"), l: sec.u(s, "Width"), h: sec.u(s, "Height") }))
            .collect()
    }

    /// TSK-1386 : les choix par defaut du modele, chaque option de `choix` ((option, choix) du serveur Retail) remplacee.
    pub fn appliquer_les_choix(&self, chr_model: u32, choix: &[(u32, u32)]) -> Vec<u32> {
        let options = self.options(chr_model);
        let mut v = self.choix_par_defaut(chr_model);
        for (option, c) in choix {
            if let Some((_, _, de_l_option)) = options.iter().find(|(id, _, _)| id == option) {
                v.retain(|x| !de_l_option.contains(x));
                v.push(*c);
            }
        }
        v
    }

    /// Le premier choix de chaque option affichee par defaut (drapeau 0x20 absent, comme wow.export).
    pub fn choix_par_defaut(&self, chr_model: u32) -> Vec<u32> {
        self.options(chr_model).into_iter().filter(|(_, f, _)| f & 0x20 == 0).filter_map(|(_, _, c)| c.first().copied()).collect()
    }

    /// Geosets touches par les options du modele : (ceux des choix actifs, ceux des autres choix).
    pub fn geosets_des_options(&self, chr_model: u32, actifs: &[u32]) -> (Vec<u16>, Vec<u16>) {
        let (mut allumes, mut eteints) = (Vec::new(), Vec::new());
        for (_, _, choix) in self.options(chr_model) {
            for c in choix {
                let g: Vec<u16> = self.geosets(&[c]).into_iter().map(|x| x as u16).collect();
                if actifs.contains(&c) { allumes.extend(g) } else { eteints.extend(g) }
            }
        }
        (allumes, eteints)
    }

    /// Geosets (`type * 100 + id`) que portent les choix.
    pub fn geosets(&self, choix: &[u32]) -> Vec<u32> {
        let e = self.table("ChrCustomizationElement");
        let g = self.table("ChrCustomizationGeoset");
        let mut v: Vec<u32> = (0..e.len())
            .filter(|&i| choix.contains(&e.u(i, "ChrCustomizationChoiceID")) && e.u(i, "ChrCustomizationGeosetID") != 0)
            .filter_map(|i| g.ligne_de(e.u(i, "ChrCustomizationGeosetID")))
            .map(|l| g.u(l, "GeosetType") * 100 + g.u(l, "GeosetID"))
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Les toiles et leurs calques pour ces choix (wow.export `apply_customization_textures`).
    pub fn toiles(&self, disposition: u32, choix: &[u32]) -> Vec<Toile> {
        let e = self.table("ChrCustomizationElement");
        let m = self.table("ChrCustomizationMaterial");
        let couches = self.table("ChrModelTextureLayer");
        let mat = self.table("ChrModelMaterial");
        let sec = self.table("CharComponentTextureSections");
        let tfd = self.table("TextureFileData");
        let fichier_de: HashMap<u32, u32> =
            (0..tfd.len()).filter(|&i| tfd.u(i, "UsageType") == 0).map(|i| (tfd.u(i, "MaterialResourcesID"), tfd.id(i))).collect();
        let couche_de = |cible: u32| (0..couches.len()).find(|&i| couches.u(i, "CharComponentTextureLayoutsID") == disposition && couches.val(i, "ChrModelTextureTargetID", 0) == cible);
        let materiau_de = |ty: u32| (0..mat.len()).find(|&i| mat.u(i, "CharComponentTextureLayoutsID") == disposition && mat.u(i, "TextureType") == ty);
        let mut toiles: BTreeMap<u32, Toile> = BTreeMap::new();
        for i in (0..e.len()).filter(|&i| choix.contains(&e.u(i, "ChrCustomizationChoiceID"))) {
            let lie = e.u(i, "RelatedChrCustomizationChoiceID");
            if e.u(i, "ChrCustomizationMaterialID") == 0 || (lie != 0 && !choix.contains(&lie)) {
                continue;
            }
            let Some(lm) = m.ligne_de(e.u(i, "ChrCustomizationMaterialID")) else { continue };
            let cible = m.u(lm, "ChrModelTextureTargetID");
            let Some(fichier) = fichier_de.get(&m.u(lm, "MaterialResourcesID")).copied() else { continue };
            let Some(c) = couche_de(cible) else { continue };
            let ty = couches.u(c, "TextureType");
            let Some(mm) = materiau_de(ty) else { continue };
            let (largeur, hauteur) = (mat.u(mm, "Width"), mat.u(mm, "Height"));
            let masque = couches.u(c, "TextureSectionTypeBitMask");
            let rect = if masque == u32::MAX {
                Some(Rect { x: 0, y: 0, l: largeur, h: hauteur })
            } else {
                (0..sec.len())
                    .filter(|&s| sec.u(s, "CharComponentTextureLayoutID") == disposition)
                    .find(|&s| sec.u(s, "SectionType") < 32 && (1u32 << sec.u(s, "SectionType")) & masque != 0)
                    .map(|s| Rect { x: sec.u(s, "X"), y: sec.u(s, "Y"), l: sec.u(s, "Width"), h: sec.u(s, "Height") })
            };
            let Some(rect) = rect else { continue };
            let toile = toiles.entry(ty).or_insert_with(|| Toile { type_texture: ty, largeur, hauteur, calques: Vec::new() });
            toile.calques.push(Calque { cible, fichier, mode: couches.u(c, "BlendMode"), rect });
        }
        let mut v: Vec<Toile> = toiles.into_values().collect();
        for t in &mut v {
            // Ordre de pose de wow.export : par cible.
            t.calques.sort_by_key(|c| c.cible);
        }
        v
    }
}

/// Une option du modele pour `resoudre_l_apparence`.
#[derive(Debug, Clone)]
pub struct OptionHd {
    pub id: u32,
    /// `ChrCustomization.UiCustomizationType` : 0 peau, 1 visage, 2 coiffure, 3 couleur des cheveux,
    /// 4 pilosite (et accessoires du visage).
    pub ui: Option<u32>,
    /// Affichee par defaut (drapeau 0x20 absent).
    pub par_defaut: bool,
    /// Choix par `OrderIndex`.
    pub choix: Vec<u32>,
}

/// Les choix d'une apparence 3.3.5 : les choix par defaut, puis les lignes de
/// `ChrCustomizationConversion` (OptionID 1 a 5 = octet, `Data` = valeur, dependance eventuelle a un
/// autre octet), puis, pour chaque octet dont l'option principale (la premiere de son type) n'a rien
/// recu, le choix de meme rang. Ce dernier cas couvre les races sans conversion (elfe de sang,
/// draenei : Forever est un client vanilla) et la pilosite de l'humain, dont la conversion ne pose
/// que les sourcils ; rangs verifies par `tsk1153_correspondance` (memes nombres de choix, memes
/// geosets de coiffure, couleurs moyennes de peau et de cheveux dans le meme ordre).
pub fn resoudre_l_apparence(options: &[OptionHd], conversions: &[(u32, u32, u32, u32, u32)], octets: [u32; 5]) -> Vec<u32> {
    let mut choisi: Vec<Option<u32>> = options.iter().map(|o| if o.par_defaut { o.choix.first().copied() } else { None }).collect();
    let option_du_choix = |c: u32| options.iter().position(|o| o.choix.contains(&c));
    let mut couverte = vec![false; options.len()];
    for &(option, valeur, choix, dep, dep_valeur) in conversions {
        let octet = |n: u32| (1..=5).contains(&n).then(|| octets[n as usize - 1]);
        if octet(option) != Some(valeur) || (dep != 0 && octet(dep) != Some(dep_valeur)) {
            continue;
        }
        if let Some(i) = option_du_choix(choix) {
            choisi[i] = Some(choix);
            couverte[i] = true;
        }
    }
    for (k, &valeur) in octets.iter().enumerate() {
        let Some(i) = options.iter().position(|o| o.ui == Some(k as u32)) else { continue };
        if !couverte[i] {
            if let Some(&c) = options[i].choix.get(valeur as usize) {
                choisi[i] = Some(c);
            }
        }
    }
    choisi.into_iter().flatten().collect()
}

/// Compose une toile (RGBA, `largeur x hauteur`) : fond noir opaque, puis chaque calque etire sur
/// son rectangle et melange selon son mode (`char.fragment.shader` et les `blendFunc` de wow.export).
/// `image(fichier)` rend le calque decode (RGBA, largeur, hauteur) ; un calque absent est saute.
pub fn composer(toile: &Toile, mut image: impl FnMut(u32) -> Option<(Vec<u8>, u32, u32)>) -> Vec<u8> {
    let (lt, ht) = (toile.largeur as usize, toile.hauteur as usize);
    let mut px = vec![0u8; lt * ht * 4];
    for p in px.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    for c in &toile.calques {
        let Some((src, ls, hs)) = image(c.fichier) else { continue };
        let Some(src) = image::RgbaImage::from_raw(ls, hs, src) else { continue };
        let src = if (ls, hs) == (c.rect.l, c.rect.h) { src } else { image::imageops::resize(&src, c.rect.l, c.rect.h, image::imageops::FilterType::Triangle) };
        for y in 0..c.rect.h.min(toile.hauteur.saturating_sub(c.rect.y)) {
            for x in 0..c.rect.l.min(toile.largeur.saturating_sub(c.rect.x)) {
                let s = src.get_pixel(x, y).0.map(|v| v as f32 / 255.0);
                let i = (((c.rect.y + y) as usize) * lt + (c.rect.x + x) as usize) * 4;
                let d: [f32; 4] = [0, 1, 2, 3].map(|k| px[i + k] as f32 / 255.0);
                let r = melanger(c.mode, d, s);
                for k in 0..4 {
                    px[i + k] = (r[k].clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        }
    }
    px
}

/// Un pixel : `d` la toile, `s` le calque.
fn melanger(mode: u32, d: [f32; 4], s: [f32; 4]) -> [f32; 4] {
    // Couleur que rend le shader, puis melange de la carte (blendFunc).
    let frag = match mode {
        4 => [d[0] * s[0], d[1] * s[1], d[2] * s[2], d[3] * s[3]],
        7 => [1.0 - (1.0 - d[0]) * (1.0 - s[0]), 1.0 - (1.0 - d[1]) * (1.0 - s[1]), 1.0 - (1.0 - d[2]) * (1.0 - s[2]), s[3]],
        6 => {
            let o = |b: f32, l: f32| if l < 0.5 { 2.0 * b * l } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - l) };
            [o(d[0], s[0]), o(d[1], s[1]), o(d[2], s[2]), s[3]]
        }
        _ => s,
    };
    let a = frag[3];
    match mode {
        // Copie (sans melange).
        0 | 1 => frag,
        // Alpha droit : alpha = a + d.a (1 - a).
        9 => [frag[0] * a + d[0] * (1.0 - a), frag[1] * a + d[1] * (1.0 - a), frag[2] * a + d[2] * (1.0 - a), a + d[3] * (1.0 - a)],
        // SRC_ALPHA, ONE_MINUS_SRC_ALPHA sur les quatre canaux.
        _ => [0, 1, 2, 3].map(|k| frag[k] * a + d[k] * (1.0 - a)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_modes_de_melange_suivent_wow_export() {
        let d = [0.5, 0.5, 0.5, 1.0];
        // Copie : le calque remplace, alpha compris.
        assert_eq!(melanger(1, d, [1.0, 0.0, 0.0, 0.25]), [1.0, 0.0, 0.0, 0.25]);
        // Multiplication, calque opaque.
        assert_eq!(melanger(4, d, [0.5, 1.0, 0.0, 1.0]), [0.25, 0.5, 0.0, 1.0]);
        // Ecran, calque a moitie transparent : (1 - 0.5 * 0.5) = 0.75, puis 0.75 * 0.5 + 0.5 * 0.5.
        let r = melanger(7, d, [0.5, 0.5, 0.5, 0.5]);
        assert!((r[0] - 0.625).abs() < 1e-6);
        // Alpha droit sur une toile opaque : reste opaque.
        assert_eq!(melanger(9, d, [1.0, 1.0, 1.0, 0.5])[3], 1.0);
    }

    #[test]
    fn l_apparence_suit_la_conversion_puis_le_rang() {
        let opt = |id, ui, par_defaut, choix: &[u32]| OptionHd { id, ui, par_defaut, choix: choix.to_vec() };
        let options = [
            opt(9, Some(0), true, &[1, 2, 3]),
            opt(10, Some(1), true, &[20, 21]),
            opt(11, Some(2), true, &[44, 45, 46]),
            opt(12, Some(3), true, &[61, 62]),
            opt(9494, Some(4), true, &[78934, 78942]),
            opt(463, Some(1), true, &[4126, 4131]),
            opt(890, Some(4), true, &[9915, 9925]),
            opt(8522, Some(1), false, &[54350]),
        ];
        // Visage 1 : visage 21 ; yeux 4131 seulement si la peau vaut 2. Pilosite : sourcils seulement.
        let conv = [(1, 2, 3, 0, 0), (2, 1, 21, 0, 0), (2, 1, 4131, 1, 2), (3, 2, 46, 0, 0), (5, 1, 9925, 0, 0)];
        let v = resoudre_l_apparence(&options, &conv, [2, 1, 2, 1, 1]);
        // Couleur des cheveux et barbe sans conversion : par rang ; option sans drapeau par defaut absente.
        assert_eq!(v, vec![3, 21, 46, 62, 78942, 4131, 9925]);
        // Peau 0 : la dependance des yeux ne joue plus, ils restent au defaut.
        assert_eq!(resoudre_l_apparence(&options, &conv, [0, 1, 0, 0, 0]), vec![1, 21, 44, 61, 78934, 4126, 9915]);
        // Valeur hors des choix : le defaut reste.
        assert_eq!(resoudre_l_apparence(&options, &[], [9, 9, 9, 9, 9])[..5], [1, 20, 44, 61, 78934]);
    }

    #[test]
    fn geosets_par_defaut_options_puis_equipement() {
        let presents = [0, 101, 102, 201, 401, 402, 702, 1201, 1501, 1701, 3201, 3202, 3501, 1502, 1301, 1302];
        // Choix : barbe 102 allumee, 101 eteinte ; equipement : gants 402, cape 1502.
        let v = geosets_visibles(&presents, &[102], &[101, 3201], &[402, 1502]);
        assert_eq!(v, vec![0, 102, 201, 402, 3202, 1502, 1301]);
        // Ni yeux brillants (17) ni piercings (35) par defaut, meme en xx01.
        assert!(!v.contains(&1701) && !v.contains(&3501));
        let nu = geosets_visibles(&presents, &[], &[], &[]);
        assert!(!nu.iter().any(|g| g / 100 == 12 || g / 100 == 15 && *g != 1501), "ni tabard ni cape nus");
        // TSK-1292 : sans cape, la peau du haut du dos (1501) reste dessinee ; une cape equipee la remplace.
        let dos = geosets_visibles(&[0, 1501, 1502], &[], &[], &[]);
        assert!(dos.contains(&1501) && !dos.contains(&1502), "{dos:?}");
        assert_eq!(geosets_visibles(&[0, 1501, 1502], &[], &[], &[1502]), vec![0, 1502]);
        // Une coiffure (type 0) qui eteint les autres geosets de son groupe laisse le corps.
        assert!(geosets_visibles(&[0, 1, 2, 3], &[2], &[0, 1, 3], &[]).starts_with(&[0, 2]), "corps (0) toujours dessine");
        let groupes = |e: usize| match e {
            9 => Some([1, 0, 0]),
            4 => Some([2, 0, 1]),
            6 => Some([0, 0, 3]),
            14 => Some([0, 0, 0]),
            _ => None,
        };
        // Robe du torse (1302) prioritaire sur celle des jambes ; la cape nue reste 1501.
        assert_eq!(geosets_d_equipement(groupes), vec![402, 803, 1302, 1501]);
    }

    #[test]
    fn afid_md20_et_afm2() {
        let mut m2 = b"MD21".to_vec();
        m2.extend_from_slice(&4u32.to_le_bytes());
        m2.extend_from_slice(b"MD20");
        m2.extend_from_slice(b"AFID");
        m2.extend_from_slice(&16u32.to_le_bytes());
        for (id, var, f) in [(5u16, 0u16, 99u32), (0, 1, 0)] {
            m2.extend_from_slice(&id.to_le_bytes());
            m2.extend_from_slice(&var.to_le_bytes());
            m2.extend_from_slice(&f.to_le_bytes());
        }
        assert_eq!(bloc_md20(&m2), b"MD20");
        assert_eq!(animations_afid(&m2), HashMap::from([((5, 0), 99)]));
        let mut anim = b"AFM2".to_vec();
        anim.extend_from_slice(&3u32.to_le_bytes());
        anim.extend_from_slice(&[1, 2, 3]);
        assert_eq!(contenu_d_anim(anim), vec![1, 2, 3]);
        assert_eq!(contenu_d_anim(vec![9, 9, 9, 9, 9, 9, 9, 9, 9]), vec![9; 9]);
        assert_eq!(file_data_id("ChrModel"), Some(3384313));
        assert!(SCHEMAS.iter().all(|(n, _)| file_data_id(n).is_some()), "chaque table a son FileDataID");
    }

    #[test]
    fn un_calque_est_etire_sur_son_rectangle() {
        let toile = Toile { type_texture: 1, largeur: 4, hauteur: 4, calques: vec![Calque { cible: 1, fichier: 7, mode: 1, rect: Rect { x: 2, y: 0, l: 2, h: 2 } }] };
        let px = composer(&toile, |f| (f == 7).then(|| (vec![255, 0, 0, 255], 1, 1)));
        let a = |x: usize, y: usize| px[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].to_vec();
        assert_eq!(a(0, 0), vec![0, 0, 0, 255]);
        assert_eq!(a(2, 0), vec![255, 0, 0, 255]);
        assert_eq!(a(3, 1), vec![255, 0, 0, 255]);
        assert_eq!(a(3, 2), vec![0, 0, 0, 255]);
    }
    /// TSK-1269 : client Cataclysm Classic 4.4.2 reel (`QUEST3D_CASC_CLIENT`) : l'humain homme a un modele, des
    /// choix par defaut, et la peau du corps (type 1) se compose de calques lisibles ; deux peaux donnent deux toiles.
    #[test]
    fn le_client_cata_compose_la_peau_d_un_humain() {
        let Some(d) = crate::client_cata_de_test() else { return };
        let Ok(c) = quest3d_casc::CascStorage::open(std::path::Path::new(&d)) else { return };
        let lire = |nom: &str| {
            let f = c.resolve_path(&format!("DBFilesClient\\{nom}.db2")).or_else(|| file_data_id(nom))?;
            c.read_partiel_by_file_data_id(f).ok().map(|(o, _)| o)
        };
        let donnees = Donnees::charger_cata(lire).expect("tables 4.4.2");
        let m = donnees.modele(1, 0).expect("humain homme");
        assert_eq!(m.chr_model, 1);
        let defaut = donnees.choix_par_defaut(m.chr_model);
        let toiles = donnees.toiles(m.disposition, &defaut);
        let peau = toiles.iter().find(|t| t.type_texture == TEXTURE_PEAU).expect("toile de peau");
        println!("humain homme : modele {m:?}, {} choix par defaut, {} toiles, peau {}x{} avec {} calques", defaut.len(), toiles.len(), peau.largeur, peau.hauteur, peau.calques.len());
        assert!(!peau.calques.is_empty());
        // une autre peau (rang 5 de l'option 9) change les calques
        let autre: Vec<u32> = defaut.iter().map(|&x| if (17160..17176).contains(&x) { 17165 } else { x }).collect();
        let t2 = donnees.toiles(m.disposition, &autre);
        let p2 = t2.iter().find(|t| t.type_texture == TEXTURE_PEAU).expect("toile de peau");
        assert_ne!(peau.calques, p2.calques, "deux peaux, deux compositions");
        // ... et les fichiers des calques existent dans le client
        let manquants = peau.calques.iter().filter(|k| c.read_by_file_data_id(k.fichier).is_err()).count();
        assert_eq!(manquants, 0);
    }
}
