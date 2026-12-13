//! L'execution d'une demande de generation, partagee par la commande `quest3d-assets` et l'onglet
//! GenAssets du launcher (TSK-1010) : detection du client, etapes dans l'ordre, journal ligne a
//! ligne (rendu par un rappel, pour que le launcher l'affiche pendant que le fil travaille),
//! `generated.json` et bilan.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::{Path, PathBuf};
use quest3d_plateforme::time::Instant;

use quest3d_mpq::MpqSet;

use crate::generation::{maintenant, Origine};
use crate::{detecter_le_client, diagnostiquer, interface, modeles, polices, Diagnostic, Etape, Generation};

/// Ce qu'on demande au generateur.
#[derive(Debug, Clone)]
pub struct Demande {
    /// Dossier `Data` du client (ou son parent).
    pub client: PathBuf,
    pub profil: String,
    /// Dossier `assets` du depot.
    pub sortie: PathBuf,
    pub etapes: Vec<Etape>,
    /// Refait une etape deja produite.
    pub forcer: bool,
    /// N'ecrit rien d'autre que `generated.json` : enregistre ce qui est deja sur le disque.
    pub constater: bool,
    /// Dossier des retouches (`<dossier>/<profil>/<chemin>.patch`), hors du depot public.
    pub retouches: Option<PathBuf>,
    /// Bases AzerothCore importees pour les amorces ; vide : celles du depot (`tests_data/acore`).
    pub bases_du_monde: Vec<PathBuf>,
}

/// Le resultat d'une demande.
#[derive(Debug, Clone)]
pub struct Bilan {
    pub diagnostic: Diagnostic,
    /// Etapes indispensables qui n'ont rien produit.
    pub echecs: usize,
}

impl Bilan {
    pub fn reussi(&self) -> bool {
        self.diagnostic.est_complet() && self.echecs == 0
    }
}

/// Dossier des retouches par defaut : `QUEST3D_RETOUCHES`, sinon rien.
pub fn retouches_par_defaut() -> Option<PathBuf> {
    quest3d_plateforme::env::var_os("QUEST3D_RETOUCHES").map(PathBuf::from).filter(|p| p.est_dossier())
}

/// Execute la demande ; chaque ligne du journal passe par `journal`. `Err` quand le client est
/// introuvable ou que `generated.json` ne s'ecrit pas.
pub fn executer(d: &Demande, journal: &mut dyn FnMut(String)) -> Result<Bilan, String> {
    let client = detecter_le_client(&d.client).map_err(|e| format!("client : {e}"))?;
    journal(format!("client : {}", client.resume()));
    if client.build.is_some_and(|b| b != crate::client::BUILD_3_3_5A) {
        journal(format!("attention : build {} et non 12340 (3.3.5a) ; le resultat n'est pas garanti", client.build.unwrap_or(0)));
    }
    journal(format!("profil : {}, sortie : {}", d.profil, d.sortie.display()));
    if let Some(r) = &d.retouches {
        journal(format!("retouches : {}", r.join(&d.profil).display()));
    }

    // Une generation d'un autre profil ou d'un autre client repart de zero.
    let mut g = Generation::lire(&d.sortie)
        .filter(|g| g.profil == d.profil && g.client.empreinte == client.empreinte)
        .unwrap_or_else(|| Generation::nouvelle(&d.profil, &client));
    let mut set: Option<MpqSet> = None;
    let mut echecs = 0;
    for etape in &d.etapes {
        let debut = Instant::now();
        let presents = etape.constater(&d.sortie, &d.profil);
        if d.constater {
            if presents > 0 {
                g.noter(*etape, Origine::Constatee, presents, maintenant());
                journal(format!("  {:<8} constatee : {presents} fichier(s)", etape.nom()));
            } else {
                journal(format!("  {:<8} absente : rien sous {}", etape.nom(), etape.sorties(&d.profil).iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")));
            }
            continue;
        }
        if presents > 0 && !d.forcer && g.etapes.contains_key(etape) {
            journal(format!("  {:<8} deja la ({presents} fichier(s)) ; forcer pour la refaire", etape.nom()));
            // TSK-1160 : les addons du projet suivent le binaire, pas le client.
            if *etape == Etape::Ui {
                let (n, erreurs) = crate::interface::rafraichir_les_addons_du_projet(&d.sortie, &d.profil);
                if n > 0 {
                    journal(format!("  {:<8} {n} fichier(s) d'addon du projet mis a jour", etape.nom()));
                }
                for e in &erreurs {
                    journal(format!("  {:<8} addon du projet : {e}", etape.nom()));
                }
                echecs += erreurs.len();
            }
            continue;
        }
        match etape {
            Etape::Ui | Etape::Polices | Etape::Modeles | Etape::Vfx | Etape::Textures => {
                if set.is_none() {
                    journal("  ouverture des archives...".into());
                    match MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]) {
                        Ok(s) => set = Some(s),
                        Err(e) => {
                            journal(format!("  {:<8} ECHEC : archives illisibles : {e}", etape.nom()));
                            echecs += 1;
                            continue;
                        }
                    }
                }
                let set = set.as_ref().expect("ouvert");
                if *etape == Etape::Vfx {
                    let profil_vfx = crate::etapes::profil_vfx(&d.profil);
                    match crate::vfx::publication::publier(set, &d.sortie, profil_vfx, &client.data.display().to_string(), journal) {
                        Ok(r) => {
                            if !r.textures_manquantes.is_empty() {
                                journal(format!("    {} texture(s) absente(s) du client : {}", r.textures_manquantes.len(), r.textures_manquantes.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
                            }
                            for (m, e) in r.erreurs_de_geometrie.iter().take(5) {
                                journal(format!("    geometrie illisible : {m} ({e})"));
                            }
                            journal(format!(
                                "  {:<8} vfx/{profil_vfx} generation {} : {} sorts, {} modeles a emetteurs, {} geometries, {} textures ; {:.1} s",
                                etape.nom(),
                                r.generation,
                                r.sorts,
                                r.modeles_a_emetteurs,
                                r.geometries,
                                r.textures,
                                debut.elapsed().as_secs_f32()
                            ));
                            g.noter(*etape, Origine::Produite, etape.constater(&d.sortie, &d.profil), maintenant());
                        }
                        Err(e) => {
                            journal(format!("  {:<8} ECHEC : {e}", etape.nom()));
                            echecs += 1;
                        }
                    }
                    continue;
                }
                // TSK-1166 : textures precompressees en BC7.
                if *etape == Etape::Textures {
                    #[cfg(feature = "encodeur")]
                    {
                        let r = crate::textures::produire(set, &d.sortie, d.forcer);
                        for e in r.erreurs.iter().take(10) {
                            journal(format!("    erreur : {e}"));
                        }
                        journal(format!(
                            "  {:<8} {} encodee(s) en BC7, {} deja la ; GPU {:.0} Mo -> {:.0} Mo ; {} erreur(s) ; {:.1} s",
                            etape.nom(),
                            r.encodees,
                            r.deja_la,
                            r.octets_rgba as f64 / 1e6,
                            r.octets_bc7 as f64 / 1e6,
                            r.erreurs.len(),
                            debut.elapsed().as_secs_f32()
                        ));
                        g.noter(*etape, Origine::Produite, etape.constater(&d.sortie, &d.profil), maintenant());
                    }
                    #[cfg(not(feature = "encodeur"))]
                    journal(format!("  {:<8} build sans encodeur BC7 (fonctionnalite `encodeur`) : rien a produire", etape.nom()));
                    continue;
                }
                if *etape == Etape::Modeles {
                    let r = modeles::produire(set, &d.sortie);
                    for e in &r.erreurs {
                        journal(format!("    erreur : {e}"));
                    }
                    journal(format!("  {:<8} {}/{} modeles jouables lisibles en M2 natif (constat : {}) ; {:.1} s", etape.nom(), r.lisibles(), r.modeles.len(), modeles::FICHIER, debut.elapsed().as_secs_f32()));
                    if r.reussi() {
                        g.noter(*etape, Origine::Produite, etape.constater(&d.sortie, &d.profil), maintenant());
                    } else {
                        echecs += 1;
                    }
                    continue;
                }
                if *etape == Etape::Polices {
                    let r = polices::produire(set, &d.sortie);
                    for e in &r.erreurs {
                        journal(format!("    erreur : {e}"));
                    }
                    let remplacees = if r.remplacees.is_empty() { String::new() } else { format!(" ; absentes du client, remplacees par Friz Quadrata : {}", r.remplacees.join(", ")) };
                    journal(format!("  {:<8} {} extraite(s) : {}{remplacees} ; {:.1} s", etape.nom(), r.extraites.len(), r.extraites.join(", "), debut.elapsed().as_secs_f32()));
                    if r.reussi() {
                        g.noter(*etape, Origine::Produite, etape.constater(&d.sortie, &d.profil), maintenant());
                    } else {
                        echecs += 1;
                    }
                    continue;
                }
                // TSK-1030 : le profil d'origine ne lit pas les correctifs du pack HD (CharacterCreate.lua de patch-k...).
                let sans_hd;
                let set = if d.profil == "wotlk-stock" {
                    sans_hd = set.sans_correctifs_hd();
                    &sans_hd
                } else {
                    set
                };
                let r = interface::produire(set, &d.sortie, &d.profil, d.retouches.as_deref());
                for e in r.erreurs.iter().take(20) {
                    journal(format!("    erreur : {e}"));
                }
                if r.erreurs.len() > 20 {
                    journal(format!("    ... et {} autre(s) erreur(s)", r.erreurs.len() - 20));
                }
                let produits = etape.constater(&d.sortie, &d.profil);
                journal(format!(
                    "  {:<8} {} lus, {} compiles, {} copies, {} addons du projet, {} retouche(s), {} erreur(s) ; {:.1} s",
                    etape.nom(),
                    r.lus,
                    r.compiles,
                    r.copies,
                    r.addons_du_projet,
                    r.retouches_appliquees,
                    r.erreurs.len(),
                    debut.elapsed().as_secs_f32()
                ));
                if produits > 0 && r.compiles > 0 {
                    g.noter(*etape, Origine::Produite, produits, maintenant());
                } else {
                    echecs += 1;
                }
            }
            Etape::Amorces => {
                let bases = if d.bases_du_monde.is_empty() {
                    // Le depot au-dessus de la sortie, sinon le dossier courant (une sortie hors du
                    // depot, `--sortie E:\autre\assets`, lancee depuis la racine du depot).
                    let a_cote = crate::amorces::bases_par_defaut(d.sortie.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
                    if a_cote.is_empty() { crate::amorces::bases_par_defaut(Path::new(".")) } else { a_cote }
                } else {
                    d.bases_du_monde.clone()
                };
                if bases.is_empty() {
                    // Facultatives : le client interroge le serveur.
                    journal(format!("  {:<8} aucune base AzerothCore (--world-db) : amorces facultatives, rien a produire", etape.nom()));
                    continue;
                }
                let mut a = crate::amorces::Amorces::default();
                let mut erreur = None;
                for b in &bases {
                    if let Err(e) = a.lire(b) {
                        erreur = Some(e);
                    }
                }
                match (a.ecrire(&d.sortie), erreur) {
                    (Ok(ecrits), None) => {
                        journal(format!(
                            "  {:<8} {} noms, {} modeles, {} quetes, {} objets depuis {} base(s) : {} ; {:.1} s",
                            etape.nom(),
                            a.noms.len(),
                            a.modeles.len(),
                            a.quetes.len(),
                            a.objets.len(),
                            bases.len(),
                            ecrits.join(", "),
                            debut.elapsed().as_secs_f32()
                        ));
                        if !ecrits.is_empty() {
                            g.noter(*etape, Origine::Produite, etape.constater(&d.sortie, &d.profil), maintenant());
                        }
                    }
                    (Err(e), _) | (_, Some(e)) => {
                        journal(format!("  {:<8} ECHEC : {e}", etape.nom()));
                        echecs += 1;
                    }
                }
            }
        }
    }
    g.ecrire(&d.sortie).map_err(|e| format!("ecriture de {} : {e}", d.sortie.join(crate::FICHIER_DE_GENERATION).display()))?;
    let diagnostic = diagnostiquer(&d.sortie, &d.profil, Some(&client.empreinte));
    journal(format!("bilan : {}", diagnostic.message(&d.profil)));
    Ok(Bilan { diagnostic, echecs })
}

/// Compare le pack d'interface du profil a celui d'un autre dossier `assets` (le pack du Mac) et
/// ecrit le rapport dans `<sortie>/ui/comparaison-<profil>.txt`. Rend le resume.
pub fn comparer_l_interface(sortie: &Path, reference: &Path, profil: &str) -> std::io::Result<String> {
    let c = interface::comparer(&interface::dossier_du_pack(sortie, profil), &interface::dossier_du_pack(reference, profil));
    let rapport = sortie.join("ui").join(format!("comparaison-{profil}.txt"));
    quest3d_plateforme::fs::write(&rapport, c.rapport())?;
    Ok(format!("{} (rapport : {})", c.resume(), rapport.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_mpq::ecriture::ecrire_une_archive;

    #[test]
    fn une_demande_produit_l_interface_et_les_polices_puis_les_saute() {
        let racine = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-execution-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&racine);
        let data = racine.join("Data");
        quest3d_plateforme::fs::create_dir_all(&data).unwrap();
        quest3d_plateforme::fs::write(
            data.join("common.MPQ"),
            ecrire_une_archive(&[
                ("Interface\\FrameXML\\FrameXML.toc", b"UIParent.xml\n"),
                ("Interface\\FrameXML\\UIParent.xml", br#"<Ui><Frame name="UIParent"/></Ui>"#),
                ("Fonts\\FRIZQT__.TTF", b"friz"),
            ]),
        )
        .unwrap();
        let sortie = racine.join("assets");
        let mut d = Demande { client: data, profil: "wotlk-stock".into(), sortie: sortie.clone(), etapes: vec![Etape::Ui, Etape::Polices], forcer: false, constater: false, retouches: None, bases_du_monde: Vec::new() };
        let mut lignes = Vec::new();
        let b = executer(&d, &mut |l| lignes.push(l)).unwrap();
        assert_eq!(b.echecs, 0, "{lignes:#?}");
        assert!(sortie.join("ui/compiled_lua/wotlk-stock/Interface/FrameXML/UIParent.xml.lua").est_fichier());
        assert_eq!(quest3d_plateforme::fs::read(sortie.join("fonts/arialn.ttf")).unwrap(), b"friz");
        let g = Generation::lire(&sortie).unwrap();
        assert!(g.etapes.contains_key(&Etape::Ui) && g.etapes.contains_key(&Etape::Polices));
        // Deuxieme passage : deja la.
        lignes.clear();
        d.etapes = vec![Etape::Polices];
        executer(&d, &mut |l| lignes.push(l)).unwrap();
        assert!(lignes.iter().any(|l| l.contains("deja la")), "{lignes:#?}");
        // Amorces depuis une base AzerothCore donnee.
        d.etapes = vec![Etape::Amorces];
        d.bases_du_monde = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests_data/acore/elwynn.sqlite")];
        let b = executer(&d, &mut |l| lignes.push(l)).unwrap();
        assert_eq!(b.echecs, 0, "{lignes:#?}");
        assert!(sortie.join("quest_templates.json").est_fichier() && sortie.join("creature_entry_to_display.json").est_fichier());
        let _ = quest3d_plateforme::fs::remove_dir_all(racine);
    }
}
