//! TSK-1009 etape 5, partie 5 -- publication du jeu d'effets, portage de
//! `wow_vfx_profiles.generate` et `publish` : verification des tables du client (dispositions
//! 3.3.5a), table complete, geometrie des modeles cites, textures des emetteurs et des maillages,
//! puis une generation immuable `generations/<id>/` (les trois fichiers) et `manifest.json`
//! (schema 1) ecrit en dernier, par renommage, comme le script. L'identifiant est une empreinte
//! du contenu : regenerer le meme jeu reutilise la meme generation.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::emetteurs::table_complete;
use super::geometrie::{chemin_de_la_vue, lire_la_geometrie, Geometrie};
use super::textures::{convertir, empaqueter};

pub const TABLE: &str = "spell_vfx_full_table.json";
pub const GEOMETRIE: &str = "spell_vfx_geometry_table.json";
pub const TEXTURES: &str = "vfx_textures.pak";
pub const CAPACITES: [&str; 8] = ["wotlk-dbc", "m2-geometry", "m2-material-flags", "particles", "ribbons", "key-times", "uv-scroll", "ribbon-blends"];

/// `check_dbc_layouts` : les colonnes lues sont celles de la 3.3.5a ; une autre disposition (dont la
/// table 3.0 a 239 champs, signe d'archives mal ordonnees) est refusee.
pub fn verifier_les_tables(set: &MpqSet) -> Result<(), String> {
    // TSK-1270 : client 4.4 : pas de `Spell.dbc`, la table des effets fabriquee (5 colonnes) le remplace.
    let sorts = if set.read("DBFilesClient\\Spell.dbc").is_none() && set.read("DBFilesClient\\SpellXSpellVisual.dbc").is_some() {
        ("SpellXSpellVisual.dbc", 5usize)
    } else {
        ("Spell.dbc", 234)
    };
    for (nom, champs) in [sorts, ("SpellVisual.dbc", 32), ("SpellVisualKit.dbc", 38), ("SpellVisualEffectName.dbc", 7)] {
        let octets = set.read(&format!("DBFilesClient\\{nom}")).ok_or_else(|| format!("{nom} absent du client"))?;
        let t = DbcTable::parse(&octets).map_err(|e| format!("{nom} : {e}"))?;
        if nom == "Spell.dbc" && t.field_count == 239 {
            return Err(format!("Spell.dbc a 239 champs ({} sorts) : table 3.0, pas 3.3.5a ; verifier l'ordre des archives", t.record_count));
        }
        if t.field_count != champs || t.record_size != champs * 4 {
            return Err(format!("{nom} : disposition inattendue ({} champs)", t.field_count));
        }
    }
    Ok(())
}

/// Ce que la publication a produit.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RapportVfx {
    pub generation: String,
    pub sorts: usize,
    pub modeles_a_emetteurs: usize,
    pub modeles_demandes: usize,
    pub geometries: usize,
    pub textures: usize,
    pub textures_manquantes: Vec<String>,
    pub erreurs_de_geometrie: Vec<(String, String)>,
}

/// Date ISO 8601 (UTC) d'un instant en secondes Unix.
pub fn date_iso(secondes: u64) -> String {
    let jours = (secondes / 86_400) as i64;
    let reste = secondes % 86_400;
    // Jours depuis 1970 -> date civile (Howard Hinnant).
    let z = jours + 719_468;
    let ere = z.div_euclid(146_097);
    let doe = z - ere * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let jour = doy - (153 * mp + 2) / 5 + 1;
    let mois = if mp < 10 { mp + 3 } else { mp - 9 };
    let annee = yoe + ere * 400 + i64::from(mois <= 2);
    format!("{annee:04}-{mois:02}-{jour:02}T{:02}:{:02}:{:02}+00:00", reste / 3600, reste % 3600 / 60, reste % 60)
}

fn empreinte(octets: &[u8]) -> String {
    format!("{:x}", Sha256::digest(octets))
}

/// Produit le jeu d'effets `profil_vfx` (`wotlk-hd`) sous `<sortie>/vfx/` depuis les archives.
/// TSK-1188 C03 : le jeu d'effets calcule en memoire (table, geometrie, paquet de textures), tel que
/// le chargeur de `quest3d-vfx` le lit ; `publier` l'ecrit, le client le passe directement au chargeur.
pub struct JeuVfx {
    pub table: Vec<u8>,
    pub geometrie: Vec<u8>,
    pub textures: Vec<u8>,
    pub rapport: RapportVfx,
    couverture: serde_json::Value,
}

pub fn produire(set: &MpqSet, data_dir: &str, journal: &mut dyn FnMut(String)) -> Result<JeuVfx, String> {
    verifier_les_tables(set)?;
    journal("    chaine des visuels et emetteurs...".into());
    let table = table_complete(set, "wotlk", data_dir, &mut |l| journal(format!("    {l}")))?;

    // `wow_vfx_profiles.generate` : les modeles a emetteurs et ceux des phases precast, cast, impact.
    let mut chemins: BTreeSet<String> = table.models.keys().cloned().collect();
    for s in table.spells.values() {
        for l in [&s.precast, &s.cast, &s.impact, &s.area] {
            chemins.extend(l.iter().cloned());
        }
    }
    let mut geometrie: BTreeMap<String, Geometrie> = BTreeMap::new();
    let mut erreurs = Vec::new();
    for (i, c) in chemins.iter().enumerate() {
        if i % 250 == 0 {
            journal(format!("    geometrie {i}/{} ({} exploitables)", chemins.len(), geometrie.len()));
        }
        let Some(m2) = set.read(c) else { continue };
        // TSK-1270 : modele 4.4 (`MD21`) : MD20 ramene a la forme 3.3.5, vue par le FileDataID de `SFID`.
        let (m2, vue) = match super::emetteurs::md21_en_md20(&m2) {
            Some((md20, vues)) => (md20, vues.first().and_then(|v| set.read(&format!("fdid:{v}")))),
            None => {
                let vue = set.read(&chemin_de_la_vue(c));
                (m2, vue)
            }
        };
        match lire_la_geometrie(&m2, vue.as_deref()) {
            Ok(Some(g)) => {
                geometrie.insert(c.clone(), g);
            }
            Ok(None) => {}
            Err(e) => erreurs.push((c.clone(), e)),
        }
    }

    let mut textures: BTreeSet<String> = BTreeSet::new();
    for m in table.models.values() {
        textures.extend(m.particle_emitters.iter().map(|e| e.texture_path.clone()).filter(|t| !t.is_empty()));
        textures.extend(m.ribbon_emitters.iter().map(|r| r.texture_path.clone()).filter(|t| !t.is_empty()));
    }
    for g in geometrie.values() {
        textures.extend(g.submeshes.iter().filter_map(|s| s.tex.clone()).filter(|t| !t.is_empty()));
    }
    journal(format!("    conversion de {} textures...", textures.len()));
    let (pngs, manquantes) = convertir(set, &textures);

    let octets_table = serde_json::to_vec(&table).map_err(|e| e.to_string())?;
    let octets_geometrie = serde_json::to_vec(&geometrie).map_err(|e| e.to_string())?;
    let octets_textures = empaqueter(&pngs);
    if table.spells.is_empty() || geometrie.is_empty() || pngs.is_empty() {
        return Err(format!("jeu vide : {} sorts, {} geometries, {} textures", table.spells.len(), geometrie.len(), pngs.len()));
    }

    let mut tout = Sha256::new();
    for o in [&octets_table, &octets_geometrie, &octets_textures] {
        tout.update(empreinte(o));
    }
    let generation = format!("{:x}", tout.finalize())[..32].to_string();
    let couverture = json!({
        "dbc": table.manifest.coverage,
        "models_requested": chemins.len(),
        "geometry_errors": erreurs.iter().map(|(m, e)| json!({"model": m, "error": e})).collect::<Vec<_>>(),
        "missing_textures": manquantes,
        "spells": table.spells.len(),
        "geometry_models": geometrie.len(),
        "textures": pngs.len(),
    });
    let rapport = RapportVfx {
        generation,
        sorts: table.spells.len(),
        modeles_a_emetteurs: table.models.len(),
        modeles_demandes: chemins.len(),
        geometries: geometrie.len(),
        textures: pngs.len(),
        textures_manquantes: manquantes,
        erreurs_de_geometrie: erreurs,
    };
    Ok(JeuVfx { table: octets_table, geometrie: octets_geometrie, textures: octets_textures, rapport, couverture })
}

pub fn publier(set: &MpqSet, sortie: &Path, profil_vfx: &str, data_dir: &str, journal: &mut dyn FnMut(String)) -> Result<RapportVfx, String> {
    if profil_vfx != "wotlk-hd" {
        return Err(format!("le jeu d'effets « {profil_vfx} » ne vient pas d'un client WotLK : seul wotlk-hd se genere ici"));
    }
    let JeuVfx { table: octets_table, geometrie: octets_geometrie, textures: octets_textures, rapport, couverture } = produire(set, data_dir, journal)?;
    let generation = rapport.generation.clone();
    let fichiers = [("table", TABLE, &octets_table), ("geometry", GEOMETRIE, &octets_geometrie), ("textures", TEXTURES, &octets_textures)];
    let racine = sortie.join("vfx").join(profil_vfx);
    let dossier = racine.join("generations").join(&generation);
    let mut entrees = serde_json::Map::new();
    let ecrire = |chemin: &Path, o: &[u8]| quest3d_plateforme::fs::write(chemin, o).map_err(|e| format!("{} : {e}", chemin.display()));
    if !dossier.est_dossier() {
        let etape = racine.join(format!(".staging-{generation}"));
        let _ = quest3d_plateforme::fs::remove_dir_all(&etape);
        quest3d_plateforme::fs::create_dir_all(&etape).map_err(|e| format!("{} : {e}", etape.display()))?;
        for (_, nom, o) in &fichiers {
            ecrire(&etape.join(nom), o)?;
        }
        quest3d_plateforme::fs::create_dir_all(racine.join("generations")).map_err(|e| e.to_string())?;
        quest3d_plateforme::fs::rename(&etape, &dossier).map_err(|e| format!("{} : {e}", dossier.display()))?;
    }
    for (role, nom, o) in &fichiers {
        entrees.insert(role.to_string(), json!({"path": format!("generations/{generation}/{nom}"), "size": o.len(), "sha256": empreinte(o)}));
    }
    let manifeste = json!({
        "schema_version": 1,
        "profile": profil_vfx,
        "source": "wotlk",
        "extension": "wotlk",
        "build": "3.3.5a",
        "compatible_with": ["wotlk-3.3.5a"],
        "generation": generation,
        "created": date_iso(crate::generation::maintenant()),
        "files": entrees,
        "capabilities": CAPACITES,
        "coverage": couverture,
        "generator": format!("quest3d-assets {}", crate::VERSION_DU_GENERATEUR),
    });
    let provisoire = racine.join(format!(".manifest-{generation}.json"));
    ecrire(&provisoire, (serde_json::to_string_pretty(&manifeste).map_err(|e| e.to_string())? + "\n").as_bytes())?;
    let final_ = racine.join("manifest.json");
    // Windows refuse de renommer sur un fichier existant.
    let _ = quest3d_plateforme::fs::remove_file(&final_);
    quest3d_plateforme::fs::rename(&provisoire, &final_).map_err(|e| format!("{} : {e}", final_.display()))?;
    Ok(rapport)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfx::chaine::tests::{archives, ensemble};

    #[test]
    fn la_date_est_iso() {
        assert_eq!(date_iso(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(date_iso(1_793_464_200), "2026-10-31T16:30:00+00:00"); // datetime.fromtimestamp(.., utc)
    }

    /// Un client complet : chaine de la Boule de feu, impact a emetteur et geometrie, textures.
    fn client() -> Vec<(String, Vec<u8>)> {
        let mut f = archives();
        // Dispositions exactes de la 3.3.5a (les tables de test de la chaine sont plus courtes).
        for (nom, champs) in [("SpellVisual.dbc", 32), ("SpellVisualKit.dbc", 38), ("SpellVisualEffectName.dbc", 7)] {
            let i = f.iter().position(|(n, _)| n.ends_with(nom)).unwrap();
            let t = &f[i].1;
            assert_eq!(u32::from_le_bytes(t[8..12].try_into().unwrap()) as usize, champs, "{nom}");
        }
        let (m2, vue) = crate::vfx::geometrie::tests::modele_et_vue();
        // Le modele d'impact porte les emetteurs ; le missile porte la geometrie.
        let impact = crate::vfx::emetteurs::tests::modele_d_effet();
        f.push(("Spells\\Fire_Impact.m2".into(), impact));
        f.push(("Spells\\FireBall_Missile.m2".into(), m2));
        f.push(("Spells\\FireBall_Missile00.skin".into(), vue));
        let blp = quest3d_formats::blp::encoder_blp_rgba(&[255u8; 16 * 16 * 4], 16, 16);
        f.push(("SPELLS\\Fire_Particle.blp".into(), blp.clone()));
        f.push(("SPELLS\\Beam.blp".into(), blp));
        f
    }

    /// TSK-1028 C02 : une `Spell.dbc` 3.0 (239 champs, archives mal ordonnees) est refusee par son nom,
    /// et la production s'arrete avant de lire quoi que ce soit de travers.
    #[test]
    fn une_table_3_0_est_refusee_clairement() {
        let mut f = client();
        let i = f.iter().position(|(n, _)| n.ends_with("\\Spell.dbc")).unwrap();
        f[i].1 = crate::vfx::chaine::tests::table(239, &[vec![(0, 133)]], &[0]);
        let (set, _d) = ensemble("table-3-0", &f);
        let e = verifier_les_tables(&set).unwrap_err();
        assert!(e.contains("239 champs") && e.contains("3.0"), "{e}");
        assert_eq!(produire(&set, "Data", &mut |_| {}).err(), Some(e));
    }

    #[test]
    fn un_jeu_publie_se_relit_par_le_client() {
        let (set, d) = ensemble("publication", &client());
        let sortie = d.join("assets");
        let mut lignes = Vec::new();
        let r = publier(&set, &sortie, "wotlk-hd", "Data", &mut |l| lignes.push(l)).unwrap();
        assert_eq!((r.sorts, r.modeles_a_emetteurs, r.geometries, r.textures), (2, 1, 1, 2), "{r:?}");
        let racine = sortie.join("vfx/wotlk-hd");
        let manifeste: serde_json::Value = serde_json::from_slice(&quest3d_plateforme::fs::read(racine.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifeste["profile"], "wotlk-hd");
        assert_eq!(manifeste["generation"], r.generation.as_str());
        for role in ["table", "geometry", "textures"] {
            let f = &manifeste["files"][role];
            let octets = quest3d_plateforme::fs::read(racine.join(f["path"].as_str().unwrap())).unwrap();
            assert_eq!(octets.len() as u64, f["size"].as_u64().unwrap());
            assert_eq!(empreinte(&octets), f["sha256"].as_str().unwrap());
        }
        let table: serde_json::Value = serde_json::from_slice(&quest3d_plateforme::fs::read(racine.join(manifeste["files"]["table"]["path"].as_str().unwrap())).unwrap()).unwrap();
        assert_eq!((table["manifest"]["source"].as_str(), table["manifest"]["schema_version"].as_u64()), (Some("wotlk"), Some(2)));
        // Le chargeur du client accepte le jeu (empreintes, schema, source, tables, pack de textures).
        let lu = quest3d_vfx::datasets::select_vfx_dataset(&sortie.join("vfx"), "wotlk-hd", "wotlk-3.3.5a").expect("jeu lisible par le client");
        assert_eq!((lu.generation.as_str(), lu.table.spells.len(), lu.geometry.len(), lu.textures.len()), (r.generation.as_str(), 2, 1, 2));
        assert!(lu.is_compliant, "capacites m2-material-flags et key-times verifiees sur les donnees");
        // Regenerer le meme jeu reutilise la meme generation.
        let r2 = publier(&set, &sortie, "wotlk-hd", "Data", &mut |_| {}).unwrap();
        assert_eq!(r2.generation, r.generation);
        assert!(publier(&set, &sortie, "ascension", "Data", &mut |_| {}).is_err());
        let _ = quest3d_plateforme::fs::remove_dir_all(d);
    }
}
