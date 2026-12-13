//! TSK-969 (fin) -- `/texturepack <dossier> | reload | off | status` : rebatit a chaud l'index du
//! pack de textures du `MpqSet` (PNG, BLP, DDS) et memorise le dossier choisi dans
//! `WTF/texturepack.txt` (relu au lancement par `world_source::dossier_du_pack_de_textures`).
//! Les textures deja chargees par les caches ne sont pas relues : un `/reload` les rafraichit.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::prelude::*;

pub fn fichier_du_pack() -> std::path::PathBuf {
    crate::chemins::dossier_des_saved_variables().parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("WTF")).join("texturepack.txt")
}

/// Dossier memorise par `/texturepack <dossier>`, s'il y en a un.
pub fn dossier_memorise() -> Option<std::path::PathBuf> {
    let texte = quest3d_plateforme::fs::read_to_string(fichier_du_pack()).ok()?;
    let ligne = texte.lines().next()?.trim();
    (!ligne.is_empty()).then(|| std::path::PathBuf::from(ligne))
}

fn memoriser(dossier: Option<&std::path::Path>) -> std::io::Result<()> {
    let f = fichier_du_pack();
    if let Some(p) = f.parent() {
        quest3d_plateforme::fs::create_dir_all(p)?;
    }
    match dossier {
        Some(d) => quest3d_plateforme::fs::write(f, d.to_string_lossy().as_bytes()),
        None => {
            let _ = quest3d_plateforme::fs::remove_file(f);
            Ok(())
        }
    }
}

/// Applique un ordre ; rend le message pour le chat.
pub fn appliquer(ordre: &str, mpq: Option<&quest3d_mpq::MpqSet>) -> String {
    let (verbe, reste) = ordre.split_once(char::is_whitespace).map(|(a, b)| (a, b.trim())).unwrap_or((ordre, ""));
    let courant = crate::world_source::dossier_du_pack_de_textures();
    match verbe {
        "status" | "" => match mpq {
            Some(m) => format!("pack de textures : {} ({} fichiers)", courant.display(), m.nombre_de_remplacements()),
            None => "pack de textures : aucune archive montee".to_string(),
        },
        "reload" => match mpq {
            Some(m) => format!("pack de textures recharge : {} fichiers depuis {} (textures deja chargees : /reload)", m.recharger_les_remplacements(&courant), courant.display()),
            None => "aucune archive montee".to_string(),
        },
        "off" => {
            let _ = memoriser(None);
            if let Some(m) = mpq {
                m.recharger_les_remplacements(std::path::Path::new(""));
            }
            "pack de textures retire (relancer pour reprendre le dossier par defaut)".to_string()
        }
        _ => {
            let dossier = std::path::PathBuf::from(if reste.is_empty() { verbe } else { ordre.trim() });
            if !dossier.est_dossier() {
                return format!("dossier introuvable : {}", dossier.display());
            }
            if let Err(e) = memoriser(Some(&dossier)) {
                return format!("dossier non memorise : {e}");
            }
            match mpq {
                Some(m) => format!("pack de textures : {} fichiers depuis {} (textures deja chargees : /reload)", m.recharger_les_remplacements(&dossier), dossier.display()),
                None => format!("pack memorise pour le prochain lancement : {}", dossier.display()),
            }
        }
    }
}

pub fn commandes_system(lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>, cache: Option<Res<crate::m2_loader::M2ModelCache>>, mut chat: Option<ResMut<crate::chat_ui::ChatLog>>) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let mut ordres = Vec::new();
    {
        let mut st = engine.state.write();
        st.intentions_quest3d.retain(|(c, a)| {
            if c == "texturepack" {
                ordres.push(a.clone());
                false
            } else {
                true
            }
        });
    }
    drop(engine);
    for ordre in ordres {
        let mpq = cache.as_ref().and_then(|c| c.mpq_set.as_deref());
        let message = appliquer(&ordre, mpq);
        info!("[textures] {message}");
        if let Some(c) = chat.as_deref_mut() {
            c.push_system(&format!("Textures : {message}"));
        }
    }
}
