//! TSK-962 -- profileur integre. Panneau en jeu (`Action::ToggleProfiler`, `/profil show|hide`)
//! avec cadence, temps de trame de la derniere seconde (moyenne, p95, max), entites et objets
//! visibles, memoire du processus et temps GPU quand Bevy les donne, et les systemes les plus
//! couteux (`profil_systemes::Chrono`). `/profil start|stop` exporte une ligne CSV par trame dans
//! `logs/profil_<horodatage>.csv` ; `/profil mark <texte>` y pose une marque, correlable avec la
//! video (TSK-957) et le replay (TSK-958). Cout nul panneau ferme et export arrete.

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;

use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::profil_systemes::{self, ExportCourant, MESURE_DEMANDEE};

#[derive(Resource, Default)]
pub struct Profileur {
    pub visible: bool,
    trames_ms: Vec<f32>,
    depuis: f32,
    derniere_ligne: String,
    depuis_gpu: u32,
}

#[derive(Component)]
pub struct PanneauDeProfil;

/// TSK-991 (2026-12-04) : temps GPU d'une passe de rendu, par vue. Bevy 0.20 nomme une passe de la
/// meme facon pour chaque camera (`render/main_opaque_pass_3d/elapsed_gpu`) : a deux cameras 3D, le
/// diagnostic recoit deux mesures par image, et sa moyenne lissee (`smoothed`) melangeait les deux
/// vues. Les mesures d'une meme image portent le meme instant (`sync_diagnostics`) et arrivent dans
/// l'ordre de rendu des cameras (ordre croissant : camera 1 a l'ordre 0, camera 2 du joueur 2 a
/// l'ordre 3) : `par_vue[i]` est la moyenne de la i-eme mesure de chaque image.
#[derive(Debug, Clone, PartialEq)]
pub struct PasseGpu {
    pub nom: String,
    /// Moyenne (ms) par vue, dans l'ordre de rendu, sur les dernieres images.
    pub par_vue: Vec<f64>,
}

impl PasseGpu {
    pub fn total(&self) -> f64 {
        self.par_vue.iter().sum()
    }
}

/// Les mesures d'un diagnostic regroupees par image (meme instant), des `images` dernieres images,
/// moyennees rang par rang.
pub fn moyennes_par_vue(mesures: &[(bevy::platform::time::Instant, f64)], images: usize) -> Vec<f64> {
    let mut groupes: Vec<Vec<f64>> = Vec::new();
    let mut dernier = None;
    for (t, v) in mesures {
        if dernier != Some(*t) {
            groupes.push(Vec::new());
            dernier = Some(*t);
        }
        if let Some(g) = groupes.last_mut() {
            g.push(*v);
        }
    }
    let debut = groupes.len().saturating_sub(images.max(1));
    let groupes = &groupes[debut..];
    let vues = groupes.iter().map(Vec::len).max().unwrap_or(0);
    (0..vues)
        .map(|i| {
            let valeurs: Vec<f64> = groupes.iter().filter_map(|g| g.get(i).copied()).collect();
            valeurs.iter().sum::<f64>() / valeurs.len().max(1) as f64
        })
        .collect()
}

/// Les passes GPU de premier niveau (`render/<passe>/elapsed_gpu`), par vue, triees par temps
/// decroissant. Vide quand le pilote ne publie pas de temps GPU (Metal).
pub fn passes_gpu(diagnostics: &DiagnosticsStore, images: usize) -> Vec<PasseGpu> {
    passes_par_vue(diagnostics, "elapsed_gpu", images)
}

/// TSK-991 : idem pour un autre champ des passes (`elapsed_cpu` : temps du fil de rendu passe a
/// enregistrer la passe, par vue).
pub fn passes_par_vue(diagnostics: &DiagnosticsStore, champ: &str, images: usize) -> Vec<PasseGpu> {
    let mut passes: Vec<PasseGpu> = diagnostics
        .iter()
        .filter_map(|d| {
            let composants: Vec<&str> = d.path().components().collect();
            match composants.as_slice() {
                ["render", nom, c] if *c == champ => {
                    let mesures: Vec<_> = d.measurements().map(|m| (m.time, m.value)).collect();
                    let par_vue = moyennes_par_vue(&mesures, images);
                    (!par_vue.is_empty()).then(|| PasseGpu { nom: nom.to_string(), par_vue })
                }
                _ => None,
            }
        })
        .collect();
    passes.sort_by(|a, b| b.total().total_cmp(&a.total()));
    passes
}

/// Les lignes GPU du panneau : total, puis les passes les plus couteuses, une valeur par vue.
pub fn lignes_gpu(passes: &[PasseGpu], combien: usize) -> String {
    if passes.is_empty() {
        return String::new();
    }
    let total: f64 = passes.iter().map(PasseGpu::total).sum();
    let vues = passes.iter().map(|p| p.par_vue.len()).max().unwrap_or(0);
    let mut t = format!("GPU {total:.1} ms par image (passes de premier niveau ; jusqu'a {vues} vue(s) par passe, dans l'ordre des cameras)\n");
    for p in passes.iter().take(combien) {
        let valeurs = p.par_vue.iter().map(|v| format!("{v:.2}")).collect::<Vec<_>>().join(" | ");
        t.push_str(&format!("  {:<32} {valeurs} ms\n", p.nom));
    }
    t
}

/// Les lignes du temps CPU d'encodage des passes (`elapsed_cpu`), par vue.
pub fn lignes_cpu_des_passes(passes: &[PasseGpu], combien: usize) -> String {
    if passes.is_empty() {
        return String::new();
    }
    let total: f64 = passes.iter().map(PasseGpu::total).sum();
    let mut t = format!("CPU d'encodage des passes {total:.1} ms par image (fil de rendu)\n");
    for p in passes.iter().take(combien) {
        let valeurs = p.par_vue.iter().map(|v| format!("{v:.2}")).collect::<Vec<_>>().join(" | ");
        t.push_str(&format!("  {:<32} {valeurs} ms\n", p.nom));
    }
    t
}

/// La somme des systemes de l'ecran partage (prefixe `multi:`) dans l'instantane.
pub fn total_de_l_ecran_partage(lignes: &[profil_systemes::LigneDeProfil]) -> Option<(f64, usize)> {
    let multi: Vec<&profil_systemes::LigneDeProfil> = lignes.iter().filter(|l| l.nom.starts_with("multi:")).collect();
    (!multi.is_empty()).then(|| (multi.iter().map(|l| l.total_ms).sum(), multi.len()))
}

/// Le texte du panneau d'apres les mesures de la derniere seconde.
#[allow(clippy::too_many_arguments)] // une valeur par mesure affichee
pub fn texte_du_panneau(fps: f64, trames_ms: &[f32], entites: usize, visibles: usize, memoire_mo: Option<f64>, gpu_ms: Option<f64>, passes: &[PasseGpu], lignes: &[profil_systemes::LigneDeProfil]) -> String {
    let mut d: Vec<f32> = trames_ms.to_vec();
    d.sort_by(|a, b| a.total_cmp(b));
    let n = d.len().max(1);
    let moy = d.iter().sum::<f32>() / n as f32;
    let p95 = d.get(n * 95 / 100).or(d.last()).copied().unwrap_or(0.0);
    let max = d.last().copied().unwrap_or(0.0);
    let mut t = format!("PROFIL  {fps:.0} i/s  trame moy {moy:.1} ms  p95 {p95:.1}  max {max:.1}\n");
    t.push_str(&format!("entites {entites}  visibles {visibles}"));
    if let Some(m) = memoire_mo {
        t.push_str(&format!("  memoire {m:.0} Mo"));
    }
    if let Some(g) = gpu_ms {
        t.push_str(&format!("  GPU {g:.1} ms"));
    }
    t.push('\n');
    t.push_str(&lignes_gpu(passes, 8));
    t.push_str(&lignes_cpu_des_passes(&profil_systemes::passes_cpu(), 6));
    for v in profil_systemes::appels_par_vue() {
        t.push_str(&format!("{}\n", v.ligne()));
    }
    if let Some((ms, n)) = total_de_l_ecran_partage(lignes) {
        t.push_str(&format!("ecran partage : {ms:.2} ms/s ({n} systemes multi:)\n"));
    }
    for l in lignes.iter().take(14) {
        t.push_str(&format!("{:<34} {:>5.2} ms/s  x{:<4} max {:.1}\n", l.nom, l.total_ms / 1000.0 * 1000.0 / 1.0, l.appels, l.pire_ms));
    }
    t
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn profileur_system(
    mut commands: Commands,
    time: Res<Time<Real>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<KeyBindings>>,
    diagnostics: Res<DiagnosticsStore>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
    mut profileur: ResMut<Profileur>,
    mut export: ResMut<ExportCourant>,
    entites: Query<Entity>,
    visibles: Query<&ViewVisibility>,
    mut panneau: Query<(Entity, &mut Text), With<PanneauDeProfil>>,
) {
    // Touche et commandes Lua.
    if bindings.as_ref().is_some_and(|b| action_just_pressed(b, &keyboard, Action::ToggleProfiler)) {
        profileur.visible = !profileur.visible;
    }
    let mut ordres = Vec::new();
    if let Some(rt) = lua_runtime.as_ref() {
        if let Ok(engine) = rt.0.read() {
            let mut st = engine.state.write();
            st.intentions_quest3d.retain(|(c, a)| {
                if c == "profil" {
                    ordres.push(a.clone());
                    false
                } else {
                    true
                }
            });
        }
    }
    for ordre in ordres {
        let (verbe, reste) = ordre.split_once(' ').unwrap_or((ordre.as_str(), ""));
        let message = match verbe {
            "show" | "on" => {
                profileur.visible = true;
                "panneau affiche".to_string()
            }
            "hide" | "off" => {
                profileur.visible = false;
                "panneau masque".to_string()
            }
            "start" => match profil_systemes::demarrer_l_export(&mut export.0) {
                Some(chemin) => format!("export par trame dans {}", chemin.display()),
                None => "export impossible (dossier des journaux)".to_string(),
            },
            "stop" => match profil_systemes::arreter_l_export(&mut export.0) {
                Some((chemin, n)) => format!("export termine : {} ({n} trames)", chemin.display()),
                None => "aucun export en cours".to_string(),
            },
            "mark" => {
                profil_systemes::marquer(reste);
                format!("marque « {reste} »")
            }
            autre => format!("commande inconnue : {autre} (show, hide, start, stop, mark)"),
        };
        info!("[profil] {message}");
        if let Some(chat) = chat.as_deref_mut() {
            chat.push_system(&format!("Profil : {message}"));
        }
    }
    MESURE_DEMANDEE.store(profileur.visible || export.0.fichier.is_some(), std::sync::atomic::Ordering::Relaxed);

    // Panneau.
    if !profileur.visible {
        if let Some((e, _)) = panneau.iter().next() {
            commands.entity(e).despawn();
        }
        profileur.trames_ms.clear();
        return;
    }
    profileur.trames_ms.push(time.delta_secs() * 1000.0);
    profileur.depuis += time.delta_secs();
    if profileur.depuis >= 0.5 {
        profileur.depuis = 0.0;
        let fps = diagnostics.get(&FrameTimeDiagnosticsPlugin::FPS).and_then(|d| d.smoothed()).unwrap_or(0.0);
        let memoire = diagnostics.iter().find(|d| d.path().as_str() == "process/mem_usage").and_then(|d| d.value());
        let gpu = diagnostics
            .iter()
            .filter(|d| d.path().as_str().starts_with("render/") && d.path().as_str().ends_with("elapsed_gpu"))
            .filter_map(|d| d.smoothed())
            .fold(None, |acc: Option<f64>, v| Some(acc.unwrap_or(0.0).max(v)));
        // TSK-1196 : `QUEST3D_PROFIL_GPU=1` journalise toutes les 5 s le temps GPU de chaque passe.
        static GPU_AU_JOURNAL: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_PROFIL_GPU").is_ok_and(|v| v == "1"));
        if *GPU_AU_JOURNAL {
            profileur.depuis_gpu += 1;
            if profileur.depuis_gpu >= 10 {
                profileur.depuis_gpu = 0;
                // TSK-991 : une valeur par vue (`a+b`), dans l'ordre des cameras ; temps CPU d'encodage aussi.
                let cpu = passes_par_vue(&diagnostics, "elapsed_cpu", 60);
                info!("[cpu-passes] {}", cpu.iter().map(|p| format!("{} {}", p.nom, p.par_vue.iter().map(|v| format!("{v:.2}")).collect::<Vec<_>>().join("+"))).collect::<Vec<_>>().join(" | "));
                let passes = passes_gpu(&diagnostics, 60);
                if passes.is_empty() {
                    // Constate sur Metal (Apple M4 Pro, 2026-11-11) : seuls les `elapsed_cpu` sont publies.
                    info!("[gpu] aucun temps GPU publie par le pilote (Metal : seulement les temps CPU des passes)");
                }
                info!(
                    "[gpu] {}",
                    passes.iter().map(|p| format!("{} {}", p.nom, p.par_vue.iter().map(|v| format!("{v:.2}")).collect::<Vec<_>>().join("+"))).collect::<Vec<_>>().join(" | ")
                );
            }
        }
        let lignes = profil_systemes::instantane();
        // TSK-991 : les passes GPU par vue (deux cameras 3D en ecran partage), sur les 30 dernieres images.
        let passes = passes_gpu(&diagnostics, 30);
        profil_systemes::poser_les_passes_cpu(passes_par_vue(&diagnostics, "elapsed_cpu", 30));
        profileur.derniere_ligne = texte_du_panneau(fps, &profileur.trames_ms, entites.iter().count(), visibles.iter().filter(|v| v.get()).count(), memoire, gpu, &passes, &lignes);
        profileur.trames_ms.clear();
    }
    let texte = profileur.derniere_ligne.clone();
    match panneau.iter_mut().next() {
        Some((_, mut t)) => t.0 = texte,
        None => {
            commands.spawn((
                Text::new(texte),
                TextFont { font_size: bevy::text::FontSize::Px(13.0), ..default() },
                TextColor(Color::srgba(0.9, 1.0, 0.9, 0.95)),
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
                Node { position_type: PositionType::Absolute, top: Val::Px(40.0), right: Val::Px(10.0), padding: UiRect::all(Val::Px(6.0)), ..default() },
                GlobalZIndex(1001),
                PanneauDeProfil,
            ));
        }
    }
}

pub struct ProfileurPlugin;

impl Plugin for ProfileurPlugin {
    fn build(&self, app: &mut App) {
        // TSK-1133 : avec `bevy/trace_tracy`, Bevy ajoute deja RenderDiagnosticsPlugin ; l'ajouter une
        // seconde fois faisait paniquer le client au demarrage.
        if !app.is_plugin_added::<bevy::render::diagnostic::RenderDiagnosticsPlugin>() {
            app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
        }
        if !app.is_plugin_added::<bevy::diagnostic::SystemInformationDiagnosticsPlugin>() {
            app.add_plugins(bevy::diagnostic::SystemInformationDiagnosticsPlugin);
        }
        app.init_resource::<Profileur>()
            .init_resource::<ExportCourant>()
            .add_systems(Update, profileur_system)
            .add_systems(Last, profil_systemes::export_par_trame_system);
        // TSK-991 (2026-12-04) : actifs ajoutes ou modifies par seconde (re-extraits par le rendu).
        app.add_systems(
            Last,
            (
                profil_systemes::compter_les_actifs_system::<StandardMaterial>,
                profil_systemes::compter_les_actifs_system::<Mesh>,
                profil_systemes::compter_les_actifs_system::<Image>,
                profil_systemes::compter_les_actifs_system::<ColorMaterial>,
                profil_systemes::compter_les_actifs_system::<quest3d_monde::TerrainMaterial>,
                profil_systemes::compter_les_actifs_system::<crate::water::WaterMaterial>,
                profil_systemes::compter_les_actifs_system::<crate::sky::SkyMaterial>,
                profil_systemes::compter_les_actifs_system::<crate::foliage::FoliageMaterial>,
                profil_systemes::compter_les_actifs_system::<crate::foliage::MateriauFeuillageFusionne>,
                profil_systemes::compter_les_actifs_system::<crate::light_fx::FlameMaterial>,
                profil_systemes::compter_les_actifs_system::<crate::uv_animees::MateriauUvAnime>,
                profil_systemes::journal_des_actifs_system,
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_panneau_resume_la_seconde() {
        let lignes = vec![profil_systemes::LigneDeProfil { nom: "stream_tiles_system", appels: 60, moyenne_ms: 0.5, pire_ms: 4.0, total_ms: 30.0 }];
        let t = texte_du_panneau(59.6, &[16.0, 17.0, 40.0], 1200, 300, Some(812.0), Some(5.5), &[], &lignes);
        assert!(t.starts_with("PROFIL  60 i/s  trame moy 24.3 ms  p95 40.0  max 40.0"), "{t}");
        assert!(t.contains("memoire 812 Mo") && t.contains("GPU 5.5 ms") && t.contains("stream_tiles_system"), "{t}");
    }

    /// TSK-991 : deux cameras 3D rendent les memes passes ; le panneau donne leur temps GPU vue par
    /// vue (pas une moyenne des deux), et la somme des systemes de l'ecran partage.
    #[test]
    fn tsk991_le_temps_gpu_se_lit_par_camera() {
        use bevy::diagnostic::{Diagnostic, DiagnosticMeasurement, DiagnosticPath};
        use bevy::platform::time::Instant;
        use std::time::Duration;
        let mut store = DiagnosticsStore::default();
        let t0 = Instant::now();
        let mut ajouter = |chemin: &'static str, par_image: &[&[f64]]| {
            let mut d = Diagnostic::new(DiagnosticPath::const_new(chemin));
            for (i, valeurs) in par_image.iter().enumerate() {
                let time = t0 + Duration::from_millis(16 * i as u64);
                for v in *valeurs {
                    d.add_measurement(DiagnosticMeasurement { time, value: *v });
                }
            }
            store.add(d);
        };
        // Camera 1 (ordre 0) puis camera 2 (ordre 3), trois images.
        ajouter("render/main_opaque_pass_3d/elapsed_gpu", &[&[10.0, 4.0], &[12.0, 6.0], &[14.0, 8.0]]);
        ajouter("render/early_prepass/elapsed_gpu", &[&[1.0, 1.0], &[1.0, 1.0], &[1.0, 1.0]]);
        ajouter("render/tonemapping/elapsed_gpu", &[&[0.5], &[0.5], &[0.5]]);
        // Une passe imbriquee et un temps CPU ne comptent pas.
        ajouter("render/main_opaque_pass_3d/sous/elapsed_gpu", &[&[99.0]]);
        ajouter("render/main_opaque_pass_3d/elapsed_cpu", &[&[99.0]]);
        let passes = passes_gpu(&store, 30);
        assert_eq!(passes.len(), 3, "{passes:?}");
        assert_eq!(passes[0], PasseGpu { nom: "main_opaque_pass_3d".into(), par_vue: vec![12.0, 6.0] });
        assert_eq!(passes[1].par_vue, vec![1.0, 1.0]);
        assert_eq!(passes[2].par_vue, vec![0.5]);
        // Sur la derniere image seulement.
        assert_eq!(passes_gpu(&store, 1)[0].par_vue, vec![14.0, 8.0]);
        assert_eq!(passes_par_vue(&store, "elapsed_cpu", 30)[0].par_vue, vec![99.0]);
        let lignes = vec![
            profil_systemes::LigneDeProfil { nom: "multi:ciel_du_joueur_2", appels: 4, moyenne_ms: 0.5, pire_ms: 1.0, total_ms: 2.0 },
            profil_systemes::LigneDeProfil { nom: "multi:plaques_du_joueur_2", appels: 4, moyenne_ms: 0.25, pire_ms: 0.5, total_ms: 1.0 },
            profil_systemes::LigneDeProfil { nom: "stream_tiles_system", appels: 4, moyenne_ms: 1.0, pire_ms: 2.0, total_ms: 4.0 },
        ];
        let t = texte_du_panneau(4.0, &[250.0], 50_000, 9_000, None, Some(12.0), &passes, &lignes);
        assert!(t.contains("GPU 20.5 ms par image") && t.contains("jusqu'a 2 vue(s)"), "{t}");
        assert!(t.contains("main_opaque_pass_3d") && t.contains("12.00 | 6.00 ms"), "{t}");
        assert!(t.contains("ecran partage : 3.00 ms/s (2 systemes multi:)"), "{t}");
    }
}
