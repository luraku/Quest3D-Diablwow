//! TSK-1028 (zero extraction 1/3) : les effets de sorts calcules depuis les MPQ du client au lancement.
//!
//! Sans jeu d'effets installe (`assets/vfx/wotlk-hd`), ou avec `QUEST3D_ZERO_EXTRACTION=1`, le client produit
//! lui-meme le jeu d'effets par le generateur Rust (`quest3d_assets::vfx::publication`, le meme que la
//! commande `quest3d-assets --etapes vfx`) dans un cache propre au client (empreinte de ses archives), puis
//! y pointe le chargeur (`VFX_ASSET_ROOT`). Un client inchange reutilise le cache ; un autre client en
//! produit un autre. Rien n'est ecrit dans le depot.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::{Path, PathBuf};

/// Dossier des caches de Quest3D : `QUEST3D_CACHE_DIR`, sinon le cache utilisateur du systeme.
pub fn dossier_de_cache() -> PathBuf {
    if let Some(d) = quest3d_plateforme::env::var_os("QUEST3D_CACHE_DIR").filter(|v| !v.is_empty()) {
        return d.into();
    }
    let maison = |v: &str| quest3d_plateforme::env::var_os(v).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        if let Some(h) = maison("HOME") {
            return h.join("Library/Caches/quest3d");
        }
    } else if cfg!(windows) {
        if let Some(l) = maison("LOCALAPPDATA") {
            return l.join("quest3d/cache");
        }
    } else if let Some(x) = maison("XDG_CACHE_HOME").or_else(|| maison("HOME").map(|h| h.join(".cache"))) {
        return x.join("quest3d");
    }
    quest3d_plateforme::env::temp_dir().join("quest3d-cache")
}

/// Dossier `vfx` du cache pour l'empreinte de client `empreinte`.
pub fn vfx_du_cache(cache: &Path, empreinte: &str) -> PathBuf {
    cache.join(format!("client-{}", &empreinte[..empreinte.len().min(16)])).join("vfx")
}

/// TSK-1188 C03 : a appeler au demarrage, avant le chargement du catalogue d'effets. Avec un client
/// (`QUEST3D_MPQ_CLIENT`), le jeu d'effets est calcule depuis ses MPQ, en memoire, dans la tache de
/// chargement du catalogue : ni `assets/vfx` ni cache disque. `VFX_ASSET_ROOT` garde la main (outils).
/// Rend vrai si le producteur est pose.
pub fn preparer_les_effets() -> bool {
    if quest3d_plateforme::env::var_os("VFX_ASSET_ROOT").is_some() {
        return false;
    }
    // TSK-1271 : en Cata, effets calcules depuis le seul client Cata (en memoire), jamais depuis WotLK.
    #[cfg(feature = "cata")]
    if crate::mode_cata::actif() {
        let Some(casc) = crate::mode_cata::client_cata() else { return false };
        return quest3d_vfx::datasets::PRODUCTEUR_EN_MEMOIRE
            .set(Box::new(move || {
                let set = quest3d_donnees_cata::ouvrir(&casc).map_err(|e| e.to_string())?;
                // TSK-1409 (DEC-049) : visuels 4.4 lus nativement par `quest3d-effets-cata` ; placements gardes a part.
                let jeu = quest3d_effets_cata::produire(&set, &casc.display().to_string())?;
                eprintln!("[zero-extraction] effets lus du client Cata : {} sorts, {} geometries, {} textures ({} manquantes)", jeu.sorts, jeu.geometries, jeu.nombre_de_textures, jeu.textures_manquantes);
                let _ = quest3d_effets_cata::PLACEMENTS.set(jeu.placements);
                Ok((jeu.table, jeu.geometrie, jeu.textures, quest3d_assets::vfx::publication::CAPACITES.iter().map(|c| c.to_string()).collect()))
            }))
            .is_ok();
    }
    let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT").map(PathBuf::from) else { return false };
    let client = match quest3d_assets::detecter_le_client(&data) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[zero-extraction] client illisible ({e}) : effets de assets/vfx");
            return false;
        }
    };
    quest3d_vfx::datasets::PRODUCTEUR_EN_MEMOIRE
        .set(Box::new(move || {
            let debut = quest3d_plateforme::time::Instant::now();
            let set = quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).map_err(|e| e.to_string())?;
            let jeu = quest3d_assets::vfx::publication::produire(&set, &client.data.display().to_string(), &mut |_| {})?;
            eprintln!(
                "[zero-extraction] effets lus des MPQ en memoire en {:.1} s : {} sorts, {} geometries, {} textures",
                debut.elapsed().as_secs_f32(),
                jeu.rapport.sorts,
                jeu.rapport.geometries,
                jeu.rapport.textures
            );
            Ok((jeu.table, jeu.geometrie, jeu.textures, quest3d_assets::vfx::publication::CAPACITES.iter().map(|c| c.to_string()).collect()))
        }))
        .is_ok()
}

/// Profils d'interface que l'hote sait charger depuis les MPQ (`ascension` n'a pas de client MPQ ici).
const PROFILS_D_INTERFACE: [&str; 2] = ["wotlk-stock", "wotlk-hd"];

/// Dossier `ui-<version du compilateur>` du cache : un pack par profil, `<ui>/<profil>/ui/compiled_lua/<profil>`.
/// La version dans le nom : un changement de `framexml.rs` (nouvelle version) recompile au lancement suivant.
pub fn ui_du_cache(cache: &Path, empreinte: &str) -> PathBuf {
    vfx_du_cache(cache, empreinte).with_file_name(format!("ui-{}", quest3d_lua::framexml::VERSION_DU_COMPILATEUR))
}

/// TSK-1030 (zero extraction 2/3) : sans pack d'interface installe (`assets/ui/compiled_lua/wotlk-stock`), ou
/// avec `QUEST3D_ZERO_EXTRACTION=1`, compile l'interface du client (FrameXML, GlueXML, addons Blizzard et
/// du projet) par l'etape `ui` du generateur dans le cache, puis y pointe l'hote (`QUEST3D_UI_CACHE`, lu par
/// `chemins::packs_d_interface`). Les retouches du projet ne sont pas dans le pack : ce sont les crochets
/// de `correctifs_ui` (TSK-1113), appliques au chargement.
pub fn preparer_l_interface(racine_des_assets: &Path) -> Option<PathBuf> {
    if quest3d_plateforme::env::var_os("QUEST3D_UI_CACHE").is_some() {
        return None;
    }
    let force = quest3d_plateforme::env::var("QUEST3D_ZERO_EXTRACTION").is_ok_and(|v| v == "1");
    if !force && racine_des_assets.join("assets/ui/compiled_lua/wotlk-stock/Interface").est_dossier() {
        return None;
    }
    let data = PathBuf::from(quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT")?);
    let client = match quest3d_assets::detecter_le_client(&data) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[zero-extraction] client illisible ({e}) : pas d'interface compilee");
            return None;
        }
    };
    let ui = ui_du_cache(&dossier_de_cache(), &client.empreinte);
    for profil in PROFILS_D_INTERFACE {
        let debut = quest3d_plateforme::time::Instant::now();
        match compiler_l_interface(&data, &ui, profil) {
            Ok(()) => eprintln!("[zero-extraction] interface {profil} prete en {:.1} s ({})", debut.elapsed().as_secs_f32(), ui.display()),
            Err(e) => {
                eprintln!("[zero-extraction] interface {profil} : {e}");
                return None;
            }
        }
    }
    // Avant la construction de l'application : aucun autre fil ne lit encore l'environnement.
    quest3d_plateforme::env::set_var("QUEST3D_UI_CACHE", &ui);
    Some(ui)
}

/// TSK-1124 (zero extraction 3/3) : sans `assets/fonts/frizqt__.ttf`, ou avec `QUEST3D_ZERO_EXTRACTION=1`, les
/// cinq polices du client (etape `polices`) dans le cache ; l'interface les charge par `QUEST3D_POLICES_DIR`
/// (`quest3d_gui::render::chemin_de_police`). Sans elles, aucun texte ne s'affiche.
pub fn preparer_les_polices(racine_des_assets: &Path) -> Option<PathBuf> {
    if quest3d_plateforme::env::var_os("QUEST3D_POLICES_DIR").is_some() {
        return None;
    }
    let force = quest3d_plateforme::env::var("QUEST3D_ZERO_EXTRACTION").is_ok_and(|v| v == "1");
    // TSK-1271 : en Cata, les polices viennent du client Cata (CASC), meme si le depot en a.
    #[cfg(feature = "cata")]
    if crate::mode_cata::actif() {
        let casc = crate::mode_cata::client_cata()?;
        let set = quest3d_donnees_cata::ouvrir(&casc).ok()?;
        let sortie = dossier_de_cache().join("polices-cata");
        let r = quest3d_assets::polices::produire(&set, &sortie);
        if !r.reussi() {
            eprintln!("[zero-extraction] polices du client Cata : {:?}", r.erreurs);
            return None;
        }
        let polices = sortie.join("fonts");
        eprintln!("[zero-extraction] polices du client Cata pretes ({}, remplacees : {:?})", polices.display(), r.remplacees);
        quest3d_plateforme::env::set_var("QUEST3D_POLICES_DIR", &polices);
        return Some(polices);
    }
    if !force && racine_des_assets.join("assets/fonts/frizqt__.ttf").est_fichier() {
        // TSK-1430 : sous Android, Bevy lit ses assets dans l'APK, pas sur la carte : les polices poussées sur la
        // carte (`assets/fonts`) passent par la source `file://`, sinon aucun texte (survie, noms) ne s'affiche.
        #[cfg(target_os = "android")]
        quest3d_plateforme::env::set_var("QUEST3D_POLICES_DIR", racine_des_assets.join("assets/fonts"));
        return None;
    }
    let data = PathBuf::from(quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT")?);
    let client = quest3d_assets::detecter_le_client(&data).ok()?;
    let sortie = vfx_du_cache(&dossier_de_cache(), &client.empreinte).with_file_name("polices");
    if let Err(e) = executer_l_etape(&data, &sortie, "wotlk-hd", quest3d_assets::Etape::Polices) {
        eprintln!("[zero-extraction] polices : {e}");
        return None;
    }
    let polices = sortie.join("fonts");
    eprintln!("[zero-extraction] polices du client pretes ({})", polices.display());
    // Avant la construction de l'application : aucun autre fil ne lit encore l'environnement.
    quest3d_plateforme::env::set_var("QUEST3D_POLICES_DIR", &polices);
    Some(polices)
}

/// L'etape `ui` du generateur pour un profil ; un pack deja produit pour ce client est repris tel quel.
fn compiler_l_interface(data: &Path, ui: &Path, profil: &str) -> Result<(), String> {
    executer_l_etape(data, &ui.join(profil), profil, quest3d_assets::Etape::Ui)
}

/// Une etape du generateur dans `sortie` ; une etape deja produite pour ce client est reprise telle quelle.
fn executer_l_etape(data: &Path, sortie: &Path, profil: &str, etape: quest3d_assets::Etape) -> Result<(), String> {
    let d = quest3d_assets::Demande {
        client: data.to_path_buf(),
        profil: profil.into(),
        sortie: sortie.to_path_buf(),
        etapes: vec![etape],
        forcer: false,
        constater: false,
        retouches: None,
        bases_du_monde: Vec::new(),
    };
    let mut journal = Vec::new();
    let b = quest3d_assets::executer(&d, &mut |l| journal.push(l))?;
    if b.echecs > 0 {
        return Err(format!("{} echec(s) : {}", b.echecs, journal.join(" | ")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1124 : les cinq polices viennent du client, la ou `chemin_de_police` les cherche.
    #[test]
    fn tsk1124_les_polices_viennent_du_client() {
        let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") else {
            eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
            return;
        };
        let sortie = quest3d_plateforme::env::temp_dir().join(format!("quest3d-tsk1124-{}", std::process::id()));
        executer_l_etape(Path::new(&data), &sortie, "wotlk-hd", quest3d_assets::Etape::Polices).expect("polices");
        for p in quest3d_assets::polices::POLICES_ATTENDUES {
            assert!(sortie.join("fonts").join(p).metadata().is_ok_and(|m| m.len() > 10_000), "{p}");
        }
        let _ = quest3d_plateforme::fs::remove_dir_all(sortie);
    }

    /// Bout en bout sur le vrai client : cache vide -> pack d'interface compile, ou l'hote trouve UIParent.
    #[test]
    fn tsk1030_l_interface_se_compile_depuis_le_client() {
        let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") else {
            eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
            return;
        };
        let client = quest3d_assets::detecter_le_client(Path::new(&data)).expect("client");
        let cache = quest3d_plateforme::env::temp_dir().join(format!("quest3d-tsk1030-{}", std::process::id()));
        let ui = ui_du_cache(&cache, &client.empreinte);
        compiler_l_interface(Path::new(&data), &ui, "wotlk-stock").expect("compilation");
        let pack = ui.join("wotlk-stock/ui/compiled_lua/wotlk-stock");
        assert!(pack.join("Interface/FrameXML/UIParent.xml.lua").est_fichier());
        assert!(pack.join("Interface/GlueXML/GlueParent.lua").est_fichier());
        // Deuxieme appel : repris du cache (aucune recompilation, le fichier n'est pas reecrit).
        let avant = quest3d_plateforme::fs::metadata(pack.join("Interface/FrameXML/UIParent.xml.lua")).unwrap().modified().unwrap();
        compiler_l_interface(Path::new(&data), &ui, "wotlk-stock").expect("cache");
        let apres = quest3d_plateforme::fs::metadata(pack.join("Interface/FrameXML/UIParent.xml.lua")).unwrap().modified().unwrap();
        assert_eq!(avant, apres);
        let _ = quest3d_plateforme::fs::remove_dir_all(cache);
    }

    #[test]
    fn le_cache_depend_du_client() {
        let c = Path::new("/c");
        assert_ne!(vfx_du_cache(c, "aaaaaaaaaaaaaaaaaaaa"), vfx_du_cache(c, "bbbbbbbbbbbbbbbbbbbb"));
        assert_eq!(vfx_du_cache(c, "0123456789abcdef0123"), Path::new("/c/client-0123456789abcdef/vfx"));
    }

    /// TSK-1188 C03 : le jeu d'effets se lit des MPQ en memoire, complet et conforme, sans aucun fichier.
    #[test]
    fn les_effets_se_lisent_en_memoire() {
        let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") else {
            eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
            return;
        };
        let client = quest3d_assets::detecter_le_client(Path::new(&data)).expect("client");
        let set = quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).expect("archives");
        let jeu = quest3d_assets::vfx::publication::produire(&set, "test", &mut |_| {}).expect("production");
        let caps = quest3d_assets::vfx::publication::CAPACITES.iter().map(|c| c.to_string()).collect();
        let d = quest3d_vfx::datasets::dataset_en_memoire((jeu.table, jeu.geometrie, jeu.textures, caps)).expect("jeu relu");
        assert!(d.table.spells.len() > 20_000 && d.geometry.len() > 500 && d.textures.len() > 500, "{} {} {}", d.table.spells.len(), d.geometry.len(), d.textures.len());
        assert!(d.is_compliant);
        // TSK-1188 : la zone d'Ouragan est le modele de tempete du client, et ce modele est charge.
        let ouragan = &d.table.spells["16914"];
        assert!(ouragan.area.iter().any(|m| m.to_ascii_lowercase().contains("druid_astral_storm")), "{:?}", ouragan.area);
        assert!(ouragan.area.iter().all(|m| d.table.models.contains_key(m) || d.geometry.contains_key(m)), "{:?}", ouragan.area);
        // TSK-1191 : les angles d'emission des particules sont lus (cone, pas une colonne droite).
        let angles = d.table.models.values().flat_map(|m| &m.particle_emitters).filter(|e| e.horizontal_range.first().is_some_and(|h| *h > 0.0)).count();
        assert!(angles > 1000, "{angles} emetteurs avec un angle horizontal");
        // TSK-1188 : le WorldEffect du kit de zone (Mort et decomposition, Blizzard) est lu.
        for (sort, modele) in [("43265", "deathanddecay_area_runes"), ("10", "blizzard_spawn2")] {
            let zone = &d.table.spells[sort].area;
            assert!(zone.iter().any(|m| m.to_ascii_lowercase().contains(modele)), "{sort} : {zone:?}");
        }
    }

    /// TSK-1028 C01 : parite de la table produite en memoire avec la generation `c8e27145` (jeu installe
    /// dans `assets/vfx`, hors depot), champ par champ. `cargo test --bin quest3d tsk1028_parite -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tsk1028_parite_avec_c8e27145() {
        let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") else { return };
        let reference = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/vfx/wotlk-hd/generations/c8e271453de74715be229e4215f48ead/spell_vfx_full_table.json");
        let Ok(octets) = quest3d_plateforme::fs::read(&reference) else { return };
        let avant: serde_json::Value = serde_json::from_slice(&octets).unwrap();
        let client = quest3d_assets::detecter_le_client(Path::new(&data)).expect("client");
        let set = quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).expect("archives");
        let jeu = quest3d_assets::vfx::publication::produire(&set, "test", &mut |_| {}).expect("production");
        let apres: serde_json::Value = serde_json::from_slice(&jeu.table).unwrap();
        let (a, b) = (avant["spells"].as_object().unwrap(), apres["spells"].as_object().unwrap());
        println!("sorts : avant {} apres {} ; absents apres {}", a.len(), b.len(), a.keys().filter(|k| !b.contains_key(*k)).count());
        let mut ecarts: std::collections::BTreeMap<String, (usize, Vec<String>)> = Default::default();
        for (id, s) in a {
            let Some(t) = b.get(id) else { continue };
            for (champ, v) in s.as_object().unwrap() {
                let mut nouveau = t.get(champ).cloned().unwrap_or_default();
                if champ == "slots" {
                    nouveau.as_object_mut().map(|o| o.remove("area"));
                }
                // Ajout seul : l'ancienne liste est le debut de la nouvelle (modeles de zone ajoutes).
                let ajout = matches!((v, &nouveau), (serde_json::Value::Array(x), serde_json::Value::Array(y)) if y.len() > x.len() && y.starts_with(x));
                if ajout {
                    ecarts.entry(format!("{champ} (ajout seul)")).or_default().0 += 1;
                } else if &nouveau != v {
                    let e = ecarts.entry(champ.clone()).or_default();
                    e.0 += 1;
                    if e.1.len() < 3 {
                        e.1.push(format!("{id}: {v} -> {}", t.get(champ).map_or("absent".into(), |x| x.to_string())));
                    }
                }
            }
        }
        let nouveaux: std::collections::BTreeSet<&String> = b.values().flat_map(|t| t.as_object().unwrap().keys()).filter(|k| !a.values().next().unwrap().as_object().unwrap().contains_key(*k)).collect();
        println!("champs nouveaux : {nouveaux:?}");
        for (champ, (n, ex)) in &ecarts {
            println!("{champ} : {n} sorts differents ; {ex:?}");
        }
        let (ma, mb) = (avant["models"].as_object().unwrap(), apres["models"].as_object().unwrap());
        println!("modeles : avant {} apres {} ; identiques {}", ma.len(), mb.len(), ma.iter().filter(|(k, v)| mb.get(*k) == Some(v)).count());
    }

    /// TSK-1191 : sonde des emetteurs des sorts du chevalier de la mort (texture, melange) : carres noirs
    /// a eclairs bleus en jeu (banc13). `cargo test --bin quest3d tsk1191_sonde_emetteurs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tsk1191_sonde_emetteurs_du_chevalier_de_la_mort() {
        let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") else { return };
        let client = quest3d_assets::detecter_le_client(Path::new(&data)).expect("client");
        let set = quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).expect("archives");
        let jeu = quest3d_assets::vfx::publication::produire(&set, "test", &mut |_| {}).expect("production");
        let caps = quest3d_assets::vfx::publication::CAPACITES.iter().map(|c| c.to_string()).collect();
        let d = quest3d_vfx::datasets::dataset_en_memoire((jeu.table, jeu.geometrie, jeu.textures, caps)).expect("jeu relu");
        for sort in ["45477", "45462", "43265", "49998", "45902", "47541", "42208"] {
            let Some(e) = d.table.spells.get(sort) else { println!("[sonde] {sort} absent"); continue };
            let mut modeles: Vec<&String> = e.precast.iter().chain(&e.cast).chain(&e.impact).chain(&e.area).chain(e.state.iter().flatten()).chain(e.missile.iter()).collect();
            modeles.extend(e.slots.values().flatten());
            for m in modeles {
                let Some(md) = d.table.models.get(m) else { continue };
                for em in &md.particle_emitters {
                    println!("[sonde] {sort} {m} particules {} melange {} type {}", em.texture_path, em.blending_type, em.emitter_type);
                }
                for r in &md.ribbon_emitters {
                    println!("[sonde] {sort} {m} ruban {:?}", r);
                }
            }
        }
    }

    /// Bout en bout sur le vrai client : cache vide -> jeu d'effets calcule, que le chargeur du client relit.
    #[test]
    fn les_effets_se_calculent_depuis_le_client() {
        let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") else {
            eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
            return;
        };
        let client = quest3d_assets::detecter_le_client(Path::new(&data)).expect("client");
        let cache = quest3d_plateforme::env::temp_dir().join(format!("quest3d-tsk1028-{}", std::process::id()));
        let vfx = vfx_du_cache(&cache, &client.empreinte);
        let set = quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).expect("archives");
        quest3d_assets::vfx::publication::publier(&set, vfx.parent().unwrap(), "wotlk-hd", "test", &mut |_| {}).expect("publication");
        let jeu = quest3d_vfx::datasets::select_vfx_dataset(&vfx, "auto", "wotlk-3.3.5a").expect("jeu d'effets relu");
        assert!(jeu.table.spells.len() > 20_000, "{}", jeu.table.spells.len());
        let _ = quest3d_plateforme::fs::remove_dir_all(cache);
    }
}

#[cfg(test)]
mod tests_tsk1270 {
    #[cfg(feature = "cata")]
    /// TSK-1270 : la chaine des effets de sorts se calcule depuis le seul client 4.4 : Boule de feu (133) a un
    /// missile et un impact, Eclair de givre (116) un visuel ; les modeles sont des FileDataID lisibles.
    #[test]
    fn tsk1270_les_effets_de_sorts_viennent_du_client_4_4() {
        // `world_source` pose un faux `QUEST3D_CASC_CLIENT` pendant ses tests (meme processus) : un vrai client seulement.
        let Some(d) = quest3d_donnees_cata::client_cata_de_test().filter(|d| std::path::Path::new(d).join(".build.info").exists()) else { return };
        let set = quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap();
        let (sorts, c) = quest3d_assets::vfx::chaine::chaine_des_visuels(&set).unwrap();
        println!("{} sorts avec effets ; couverture {c:?}", sorts.len());
        for id in [133u32, 116, 100, 78, 6343, 2061] {
            if let Some(v) = sorts.get(&id) {
                println!("{id} {} visuel {} : precast {:?} cast {:?} impact {:?} missile {:?} vitesse {:?}", v.name, v.visual_id, v.precast, v.cast, v.impact, v.missile, v.speed);
            } else {
                println!("{id} : aucun effet");
            }
        }
        let feu = sorts.get(&133).expect("Boule de feu");
        assert!(!feu.missile.is_empty() && !feu.impact.is_empty(), "Boule de feu : {feu:?}");
        assert!(sorts.len() > 1000, "trop peu de sorts : {}", sorts.len());
        let m = feu.missile.clone();
        assert!(set.read(&m).is_some_and(|o| o.starts_with(b"MD21") || o.starts_with(b"MD20")), "modele du missile illisible : {m}");
    }
}

#[cfg(test)]
mod tests_tsk1270_publication {
    #[cfg(feature = "cata")]
    /// TSK-1270 : la publication complete (table, geometries, textures) passe sur le seul client 4.4.
    #[test]
    fn tsk1270_la_publication_des_effets_passe_en_4_4() {
        // `world_source` pose un faux `QUEST3D_CASC_CLIENT` pendant ses tests (meme processus) : un vrai client seulement.
        let Some(d) = quest3d_donnees_cata::client_cata_de_test().filter(|d| std::path::Path::new(d).join(".build.info").exists()) else { return };
        let set = quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap();
        let jeu = quest3d_assets::vfx::publication::produire(&set, &d, &mut |_| {}).unwrap();
        println!("rapport : {} sorts, {} geometries, {} textures, {} manquantes, {} erreurs", jeu.rapport.sorts, jeu.rapport.geometries, jeu.rapport.textures, jeu.rapport.textures_manquantes.len(), jeu.rapport.erreurs_de_geometrie.len());
        assert!(jeu.rapport.sorts > 1000 && jeu.rapport.geometries > 100);
        let m = quest3d_assets::vfx::emetteurs::lire_les_emetteurs(&set.read("fdid:166129").unwrap()).expect("emetteurs du missile");
        for e in m.particle_emitters.iter().take(3) {
            println!("particule : texture {} type {} melange {} os {}", e.texture_path, e.emitter_type, e.blending_type, e.bone);
        }
        println!("{} particules, {} rubans", m.particle_emitters.len(), m.ribbon_emitters.len());
        assert!(m.particle_emitters.iter().all(|e| e.texture_path.starts_with("fdid:") && e.blending_type <= 7), "emetteurs incoherents");
    }
}
