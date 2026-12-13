//! TSK-1009 -- les etapes du generateur, leurs sorties attendues et leur constat sur disque.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Profils d'interface connus (`--profil`).
pub const PROFILS: &[&str] = &["wotlk-stock", "wotlk-hd", "ascension"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Etape {
    /// Interface du client compilee en Lua, index et manifeste (etape 2 du ticket).
    Ui,
    /// Polices du client (etape 3).
    Polices,
    /// Modeles jouables : constat du M2 natif (etape 4, DEC-011 levee) ; les anciens GLB comptent aussi.
    Modeles,
    /// Tables et textures des effets de sorts (etape 5).
    Vfx,
    /// Amorces de noms et de quetes (etape 6, facultatives).
    Amorces,
    /// TSK-1166 : BLP non compresses precompresses en BC7 (facultatives, build `encodeur`).
    Textures,
}

impl Etape {
    pub const TOUTES: [Etape; 6] = [Etape::Ui, Etape::Polices, Etape::Modeles, Etape::Vfx, Etape::Amorces, Etape::Textures];

    pub fn nom(self) -> &'static str {
        match self {
            Etape::Ui => "ui",
            Etape::Polices => "polices",
            Etape::Modeles => "modeles",
            Etape::Vfx => "vfx",
            Etape::Amorces => "amorces",
            Etape::Textures => "textures",
        }
    }

    pub fn depuis(nom: &str) -> Option<Etape> {
        Etape::TOUTES.into_iter().find(|e| e.nom().eq_ignore_ascii_case(nom.trim()))
    }

    /// Le client ne demarre pas correctement sans elle.
    pub fn indispensable(self) -> bool {
        matches!(self, Etape::Ui | Etape::Polices | Etape::Modeles)
    }

    /// Etape du ticket TSK-1009 qui la realise.
    pub fn etape_du_ticket(self) -> u32 {
        match self {
            Etape::Ui => 2,
            Etape::Polices => 3,
            Etape::Modeles => 4,
            Etape::Vfx => 5,
            Etape::Amorces => 6,
            // Ajoutee apres le ticket TSK-1009 (TSK-1166).
            Etape::Textures => 7,
        }
    }

    /// Ce que l'etape produit, relatif au dossier de sortie (`assets`).
    pub fn sorties(self, profil: &str) -> Vec<PathBuf> {
        match self {
            Etape::Ui => vec![PathBuf::from(format!("ui/compiled_lua/{profil}/Interface"))],
            Etape::Polices => vec![PathBuf::from("fonts")],
            Etape::Modeles => vec![PathBuf::from(crate::modeles::FICHIER), PathBuf::from("objects/characters"), PathBuf::from("objects/weapons")],
            Etape::Vfx => vec![PathBuf::from(format!("vfx/{}", profil_vfx(profil)))],
            Etape::Amorces => vec![PathBuf::from("quest_templates.json"), PathBuf::from("item_templates.json"), PathBuf::from("creature_entry_to_name.json"), PathBuf::from("creature_entry_to_display.json")],
            Etape::Textures => vec![PathBuf::from(crate::textures::DOSSIER)],
        }
    }

    /// Nombre de fichiers presents sous ses sorties (0 : rien).
    pub fn constater(self, sortie: &Path, profil: &str) -> u64 {
        self.sorties(profil).iter().map(|s| compter(&sortie.join(s))).sum()
    }
}

/// Le profil VFX d'un profil d'interface (DEC-027) : `wotlk-stock` lit celui du client HD a defaut du sien.
pub fn profil_vfx(profil: &str) -> &str {
    // Le client ne lit que `vfx/wotlk-hd` et `vfx/ascension` (`quest3d_vfx::datasets`) : les deux
    // profils d'interface 3.3.5a partagent le jeu d'effets du client WotLK.
    if profil == "ascension" {
        "ascension"
    } else {
        "wotlk-hd"
    }
}

/// Liste `ui,polices` (ou `toutes`) en etapes, dans l'ordre canonique.
pub fn lire_les_etapes(texte: &str) -> Result<Vec<Etape>, String> {
    if texte.trim().eq_ignore_ascii_case("toutes") {
        return Ok(Etape::TOUTES.to_vec());
    }
    let mut etapes = Vec::new();
    for nom in texte.split(',').filter(|n| !n.trim().is_empty()) {
        let e = Etape::depuis(nom).ok_or_else(|| format!("etape inconnue : {nom} (ui, polices, modeles, vfx, amorces, textures, toutes)"))?;
        if !etapes.contains(&e) {
            etapes.push(e);
        }
    }
    etapes.sort();
    Ok(etapes)
}

fn compter(chemin: &Path) -> u64 {
    if chemin.est_fichier() {
        return 1;
    }
    let Ok(entrees) = quest3d_plateforme::fs::read_dir(chemin) else { return 0 };
    entrees.flatten().map(|e| compter(&e.path())).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_etapes_se_lisent_et_se_constatent() {
        assert_eq!(lire_les_etapes("vfx, ui,ui").unwrap(), vec![Etape::Ui, Etape::Vfx]);
        assert_eq!(lire_les_etapes("toutes").unwrap().len(), 6);
        assert!(lire_les_etapes("ui,son").is_err());
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-etapes-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(d.join("ui/compiled_lua/wotlk-hd/Interface/FrameXML")).unwrap();
        quest3d_plateforme::fs::write(d.join("ui/compiled_lua/wotlk-hd/Interface/FrameXML/a.xml.lua"), "x").unwrap();
        quest3d_plateforme::fs::write(d.join("ui/compiled_lua/wotlk-hd/Interface/FrameXML/b.lua"), "x").unwrap();
        assert_eq!(Etape::Ui.constater(&d, "wotlk-hd"), 2);
        assert_eq!(Etape::Ui.constater(&d, "wotlk-stock"), 0);
        assert_eq!(Etape::Polices.constater(&d, "wotlk-hd"), 0);
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
    }
}
