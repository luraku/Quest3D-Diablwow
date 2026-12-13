//! TSK-740 -- lecteur de cinematiques en processus separe (`ffmpeg`).
//!
//! Les films du client (`Interface/Cinematics/*.avi`, MPEG-4 + MP3) sont
//! decodes par `ffmpeg` : une extraction du son en WAV (jouee par Bevy), puis
//! un flux d'images brutes RGBA a cadence reelle (`-re`) lu par un fil et
//! pose sur un sprite plein ecran. Aucun code FFmpeg n'est lie au client.
//!
//! `MovieFrame` (GlueXML) demande la lecture par `__QUEST3D_MOVIE__.request` ;
//! la fin ou l'echec rend la main par `OnMovieFinished`.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Mutex};

use bevy::audio::Volume;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::AppState;

const Z_FILM: f32 = 850.0;

/// TSK-984 lot V : `Movie.dbc` (0 identifiant, 1 fichier sans extension sous `Interface\Cinematics`).
#[derive(Resource, Default)]
pub struct TableDesFilms(pub HashMap<u32, String>);

impl TableDesFilms {
    pub fn load(mpq: &quest3d_mpq::MpqSet) -> Self {
        let mut t = Self::default();
        match mpq.read(r"DBFilesClient\Movie.dbc").and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok()) {
            Some(table) => {
                for r in (0..table.record_count).filter_map(|i| table.get_row_by_index(i)) {
                    let fichier = r.get_string(1);
                    if !fichier.is_empty() {
                        t.0.insert(r.get_u32(0), fichier.to_string());
                    }
                }
                info!("[film] {} films dans Movie.dbc", t.0.len());
            }
            None => warn!("[film] Movie.dbc absent ou illisible : films du serveur non joues"),
        }
        t
    }

    /// Chemin de lecture (`Interface\Cinematics\NOM`) d'un film du serveur.
    pub fn chemin(&self, film: u32) -> Option<String> {
        let nom = self.0.get(&film)?;
        Some(if nom.contains('\\') { nom.clone() } else { format!("Interface\\Cinematics\\{nom}") })
    }
}

/// Film demande par le serveur (`SMSG_TRIGGER_MOVIE`), consomme par `film_system`.
#[derive(Resource, Default)]
pub struct DemandeDeFilm(pub Option<u32>);

/// Un sous-titre : debut et fin en secondes, texte.
pub type SousTitre = (f32, f32, String);

fn secondes(h: &str) -> Option<f32> {
    let h = h.trim().replace(',', ".");
    let mut parts: Vec<f32> = h.split(':').map(|p| p.trim().parse::<f32>().ok()).collect::<Option<Vec<_>>>()?;
    parts.reverse();
    Some(parts.iter().enumerate().map(|(i, v)| v * 60f32.powi(i as i32)).sum())
}

/// Sous-titres au format SRT (`1`, `00:00:01,000 --> 00:00:03,500`, texte) ou en lignes
/// `[mm:ss.mmm] texte` (fin au sous-titre suivant ou quatre secondes plus tard).
pub fn parser_sous_titres(texte: &str) -> Vec<SousTitre> {
    let mut sorties: Vec<SousTitre> = Vec::new();
    let mut en_cours: Option<(f32, f32, Vec<String>)> = None;
    let fermer = |en_cours: &mut Option<(f32, f32, Vec<String>)>, sorties: &mut Vec<SousTitre>| {
        if let Some((d, f, lignes)) = en_cours.take() {
            let t = lignes.join("\n").trim().to_string();
            if !t.is_empty() {
                sorties.push((d, f, t));
            }
        }
    };
    for ligne in texte.lines() {
        let l = ligne.trim_end_matches('\r');
        if let Some((a, b)) = l.split_once("-->") {
            fermer(&mut en_cours, &mut sorties);
            if let (Some(d), Some(f)) = (secondes(a), secondes(b.split_whitespace().next().unwrap_or(""))) {
                en_cours = Some((d, f, Vec::new()));
            }
            continue;
        }
        if let Some(apres) = l.strip_prefix('[') {
            if let Some((h, reste)) = apres.split_once(']') {
                if let Some(d) = secondes(h) {
                    fermer(&mut en_cours, &mut sorties);
                    sorties.push((d, d + 4.0, reste.trim().to_string()));
                    continue;
                }
            }
        }
        if let Some(c) = en_cours.as_mut() {
            if l.trim().is_empty() {
                fermer(&mut en_cours, &mut sorties);
            } else {
                c.2.push(l.trim().to_string());
            }
        }
    }
    fermer(&mut en_cours, &mut sorties);
    // Les lignes `[..]` finissent au sous-titre suivant.
    sorties.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in 0..sorties.len().saturating_sub(1) {
        let suivant = sorties[i + 1].0;
        if sorties[i].1 > suivant {
            sorties[i].1 = suivant;
        }
    }
    sorties
}

/// Les sous-titres d'un film : `NOM.srt` ou `NOM.txt` a cote de l'`.avi`.
pub fn sous_titres_du_film(avi: &Path) -> Vec<SousTitre> {
    ["srt", "txt"]
        .iter()
        .map(|ext| avi.with_extension(ext))
        .find(|p| p.est_fichier())
        .and_then(|p| quest3d_plateforme::fs::read_to_string(p).ok())
        .map(|t| parser_sous_titres(&t))
        .unwrap_or_default()
}

/// Le sous-titre a afficher a `t` secondes.
pub fn sous_titre_a(sous_titres: &[SousTitre], t: f32) -> Option<&str> {
    sous_titres.iter().find(|(d, f, _)| t >= *d && t < *f).map(|(_, _, s)| s.as_str())
}

/// `ffmpeg` : le PATH d'abord, puis les emplacements usuels (un client lance
/// depuis le Finder n'a pas le PATH d'un terminal).
pub fn trouver_ffmpeg() -> Option<PathBuf> {
    ["ffmpeg", "/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/usr/bin/ffmpeg"]
        .iter()
        .map(PathBuf::from)
        .find(|p| {
            Command::new(p)
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
}

/// Fichier d'un film du client : `Interface\Cinematics\NOM` sous le dossier
/// de donnees (dossiers de locale compris), extension `.avi`.
pub fn fichier_du_film(chemin: &str) -> Option<PathBuf> {
    let dir = crate::world_source::resolve_mpq_client_dir()?;
    let relatif = chemin.replace('\\', "/");
    let mut bases = vec![dir.clone()];
    for locale in ["enUS", "frFR", "deDE", "esES", "ruRU"] {
        bases.push(dir.join(locale));
    }
    bases.into_iter().map(|b| b.join(format!("{relatif}.avi"))).find(|p| p.est_fichier())
}

/// `Some` seulement si le film ET `ffmpeg` existent.
pub fn resoudre(chemin: &str) -> Option<(PathBuf, PathBuf)> {
    let fichier = fichier_du_film(chemin);
    let ffmpeg = trouver_ffmpeg();
    match (&fichier, &ffmpeg) {
        (Some(f), Some(m)) => Some((m.clone(), f.clone())),
        (None, _) => {
            warn!("[film] fichier introuvable pour {chemin}");
            None
        }
        (_, None) => {
            warn!("[film] ffmpeg introuvable (PATH, /opt/homebrew/bin, /usr/local/bin) : {chemin} non lu");
            None
        }
    }
}

pub(crate) enum Message {
    Son(Vec<u8>),
    Image(Vec<u8>),
    Fin,
}

struct Lecture {
    rx: Mutex<Receiver<Message>>,
    enfant: Arc<Mutex<Option<Child>>>,
    image: Handle<Image>,
    entites: Vec<Entity>,
    /// TSK-984 lot V : film du serveur (acquitte par `CMSG_COMPLETE_MOVIE` a la fin), sous-titres.
    du_serveur: bool,
    sous_titres: Vec<SousTitre>,
    debut_s: f32,
    texte: Option<Entity>,
}

#[derive(Component)]
pub struct SousTitreDeFilm;

#[derive(Resource, Default)]
pub struct LecteurDeFilm(Option<Lecture>);

#[derive(Component)]
pub struct FilmEcran;
#[derive(Component)]
struct FilmSon;

/// Dimensions et cadence du flux, par `ffprobe` (a cote de ffmpeg).
pub(crate) fn dimensions(ffmpeg: &Path, fichier: &PathBuf) -> Option<(u32, u32)> {
    let ffprobe = ffmpeg.with_file_name("ffprobe");
    let sortie = Command::new(if ffprobe.existe() { ffprobe } else { PathBuf::from("ffprobe") })
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0:s=x"])
        .arg(fichier)
        .output()
        .ok()?;
    let texte = String::from_utf8_lossy(&sortie.stdout);
    let (w, h) = texte.trim().split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

pub(crate) fn demarrer(ffmpeg: PathBuf, fichier: PathBuf, taille: (u32, u32)) -> (Receiver<Message>, Arc<Mutex<Option<Child>>>) {
    let (tx, rx) = sync_channel::<Message>(3);
    let enfant: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
    let partage = enfant.clone();
    std::thread::spawn(move || {
        // 1. Le son, extrait en WAV dans un fichier temporaire : sur un tube,
        // l'en-tete WAV a des tailles indefinies et le decodeur le refuse.
        let wav = quest3d_plateforme::env::temp_dir().join(format!("quest3d_film_{}.wav", std::process::id()));
        let extrait = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-i"])
            .arg(&fichier)
            .args(["-vn", "-acodec", "pcm_s16le"])
            .arg(&wav)
            .stderr(Stdio::null())
            .status();
        match (extrait, quest3d_plateforme::fs::read(&wav)) {
            (Ok(st), Ok(octets)) if st.success() && crate::sound_system::is_audio_decodable(&octets) => {
                let _ = tx.send(Message::Son(octets));
            }
            (e, _) => warn!("[film] son illisible ou absent pour {fichier:?} ({e:?})"),
        }
        let _ = quest3d_plateforme::fs::remove_file(&wav);
        // 2. Les images, a cadence reelle.
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-v", "error", "-re", "-i"])
            .arg(&fichier)
            .args(["-an", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut fils) = cmd.spawn() else {
            warn!("[film] ffmpeg n'a pas demarre");
            let _ = tx.send(Message::Fin);
            return;
        };
        let Some(mut sortie) = fils.stdout.take() else {
            let _ = tx.send(Message::Fin);
            return;
        };
        if let Ok(mut g) = partage.lock() {
            *g = Some(fils);
        }
        let mut trame = vec![0u8; (taille.0 * taille.1 * 4) as usize];
        while sortie.read_exact(&mut trame).is_ok() {
            if tx.send(Message::Image(trame.clone())).is_err() {
                break; // lecteur arrete
            }
        }
        if let Ok(mut g) = partage.lock() {
            if let Some(mut f) = g.take() {
                let _ = f.kill();
                let _ = f.wait();
            }
        }
        let _ = tx.send(Message::Fin);
    });
    (rx, enfant)
}

fn arreter(commands: &mut Commands, lecture: Lecture) {
    if let Ok(mut g) = lecture.enfant.lock() {
        if let Some(mut f) = g.take() {
            let _ = f.kill();
            let _ = f.wait();
        }
    }
    for e in lecture.entites {
        commands.entity(e).despawn();
    }
}

/// Lit `__QUEST3D_MOVIE__` (demande, arret), alimente l'ecran et rend la main a Lua.
#[allow(clippy::too_many_arguments)]
pub fn film_system(
    mut commands: Commands,
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut lecteur: ResMut<LecteurDeFilm>,
    mut images: ResMut<Assets<Image>>,
    mut sons: ResMut<Assets<AudioSource>>,
    touches: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    time: Res<Time>,
    mut demande: Option<ResMut<DemandeDeFilm>>,
    table: Option<Res<TableDesFilms>>,
    conn: Option<Res<crate::net_shared::WorldConnection>>,
    mut textes: Query<&mut Text2d, With<SousTitreDeFilm>>,
) {
    let Some(runtime) = runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let lua = &engine.lua;
    let Ok(etat) = lua.globals().get::<quest3d_lua::mlua::Table>("__QUEST3D_MOVIE__") else { return };

    // TSK-984 lot V : film du serveur (`Movie.dbc`) : il passe par la meme demande, marque `du_serveur`.
    let mut du_serveur = false;
    if let Some(film) = demande.as_mut().and_then(|d| d.0.take()) {
        match table.as_ref().and_then(|t| t.chemin(film)) {
            Some(chemin) if lecteur.0.is_none() && resoudre(&chemin).is_some() => {
                let _ = etat.set("request", chemin);
                du_serveur = true;
            }
            autre => {
                warn!("[film] film {film} du serveur non joue ({})", if autre.is_none() { "absent de Movie.dbc" } else { "fichier ou ffmpeg absent, ou lecture en cours" });
                if let Some(c) = conn.as_ref() {
                    c.send(quest3d_net::world::dispatch::WorldCommand::MovieCompleted);
                }
            }
        }
    }

    // Arret demande par Lua (StopMovie, MovieFrame cache).
    if etat.get::<Option<bool>>("stop").ok().flatten().unwrap_or(false) {
        let _ = etat.set("stop", false);
        if let Some(l) = lecteur.0.take() {
            arreter(&mut commands, l);
        }
    }
    // Film indisponible : un message a l'ecran, jamais une erreur Lua.
    if let Ok(Some(chemin)) = etat.get::<Option<String>>("indisponible") {
        let _ = etat.set("indisponible", quest3d_lua::mlua::Value::Nil);
        let texte = format!("Cinematique indisponible : {chemin} (ffmpeg ou fichier introuvable).");
        let _ = lua
            .load(format!(
                "if GlueDialog_Show then pcall(GlueDialog_Show, 'OKAY', {texte:?}) end"
            ))
            .exec();
    }
    // Nouvelle demande.
    if let Ok(Some(chemin)) = etat.get::<Option<String>>("request") {
        if lecteur.0.is_none() {
            let _ = etat.set("request", quest3d_lua::mlua::Value::Nil);
            let Some((ffmpeg, fichier)) = resoudre(&chemin) else { return };
            let Some(taille) = dimensions(&ffmpeg, &fichier) else {
                warn!("[film] dimensions illisibles : {fichier:?}");
                return;
            };
            info!("[film] lecture de {fichier:?} ({}x{})", taille.0, taille.1);
            let mut image = Image::new_fill(
                Extent3d { width: taille.0, height: taille.1, depth_or_array_layers: 1 },
                TextureDimension::D2,
                &[0, 0, 0, 255],
                TextureFormat::Rgba8UnormSrgb,
                default(),
            );
            image.sampler = ImageSampler::linear();
            let handle = images.add(image);
            let fond = commands
                .spawn((FilmEcran, Sprite::from_color(Color::BLACK, Vec2::splat(20000.0)), Transform::from_xyz(0.0, 0.0, Z_FILM)))
                .id();
            // « Contain » sur l'espace virtuel de l'interface (hauteur fixe).
            let h_virt = quest3d_gui::ui_scale::hauteur_virtuelle();
            let aspect = windows.iter().next().map_or(16.0 / 9.0, |w| w.width() / w.height().max(1.0));
            let echelle = (h_virt * aspect / taille.0 as f32).min(h_virt / taille.1 as f32);
            let mut image_film = Sprite::from_image(handle.clone());
            image_film.custom_size = Some(Vec2::new(taille.0 as f32 * echelle, taille.1 as f32 * echelle));
            let film = commands
                .spawn((FilmEcran, image_film, Transform::from_xyz(0.0, 0.0, Z_FILM + 1.0)))
                .id();
            let sous_titres = sous_titres_du_film(&fichier);
            let texte = (!sous_titres.is_empty()).then(|| {
                commands
                    .spawn((FilmEcran, SousTitreDeFilm, Text2d::new(""), TextColor(Color::WHITE), Transform::from_xyz(0.0, -h_virt / 2.0 + 60.0, Z_FILM + 2.0)))
                    .id()
            });
            let mut entites = vec![fond, film];
            entites.extend(texte);
            let (rx, enfant) = demarrer(ffmpeg, fichier, taille);
            lecteur.0 = Some(Lecture { rx: Mutex::new(rx), enfant, image: handle, entites, du_serveur, sous_titres, debut_s: time.elapsed_secs(), texte });
        }
    }

    let Some(lecture) = lecteur.0.as_mut() else { return };
    let mut fini = false;
    let mut derniere: Option<Vec<u8>> = None;
    let rx = lecture.rx.get_mut().expect("recepteur du film");
    while let Ok(m) = rx.try_recv() {
        match m {
            Message::Son(octets) => {
                let source = sons.add(AudioSource { bytes: octets.into() });
                let id = commands
                    .spawn((FilmSon, AudioPlayer(source), PlaybackSettings::DESPAWN.with_volume(Volume::Linear(0.9))))
                    .id();
                lecture.entites.push(id);
            }
            Message::Image(t) => derniere = Some(t),
            Message::Fin => fini = true,
        }
    }
    if let Some(trame) = derniere {
        if let Some(mut image) = images.get_mut(&lecture.image) {
            if image.data.as_ref().is_some_and(|d| d.len() == trame.len()) {
                image.data = Some(trame);
            }
        }
    }
    // Sous-titres a l'instant courant.
    if let Some(e) = lecture.texte {
        if let Ok(mut t) = textes.get_mut(e) {
            let voulu = sous_titre_a(&lecture.sous_titres, time.elapsed_secs() - lecture.debut_s).unwrap_or("");
            if t.0 != voulu {
                t.0 = voulu.to_string();
            }
        }
    }
    // Espace / Entree : passe au film suivant (comme le client) ; Echap : ferme.
    let echap = touches.just_pressed(KeyCode::Escape);
    let passer = touches.just_pressed(KeyCode::Space) || touches.just_pressed(KeyCode::Enter);
    if fini || echap || passer {
        if let Some(l) = lecteur.0.take() {
            if l.du_serveur {
                if let Some(c) = conn.as_ref() {
                    c.send(quest3d_net::world::dispatch::WorldCommand::MovieCompleted);
                }
            }
            arreter(&mut commands, l);
        }
        let script = if echap {
            "if MovieFrame and MovieFrame:IsShown() then MovieFrame:Hide() end"
        } else {
            "if MovieFrame then local f = MovieFrame:GetScript('OnMovieFinished'); if f and MovieFrame:IsShown() then f(MovieFrame) end end"
        };
        if let Err(e) = lua.load(script).exec() {
            warn!("[film] fin de lecture : {e}");
        }
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<LecteurDeFilm>()
        .init_resource::<DemandeDeFilm>()
        .add_systems(Update, film_system.run_if(in_state(AppState::MainMenu).or_else(in_state(AppState::InGame))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_sous_titres_srt_et_en_lignes_se_lisent() {
        let srt = "1\n00:00:01,000 --> 00:00:03,500\nBonjour\nle monde\n\n2\n00:00:04.000 --> 00:00:05.000\nSuite\n";
        let s = parser_sous_titres(srt);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0], (1.0, 3.5, "Bonjour\nle monde".to_string()));
        assert_eq!(sous_titre_a(&s, 2.0), Some("Bonjour\nle monde"));
        assert_eq!(sous_titre_a(&s, 3.7), None);
        assert_eq!(sous_titre_a(&s, 4.5), Some("Suite"));
        let lignes = "[00:02.500] Un\n[00:04.000] Deux\n";
        let l = parser_sous_titres(lignes);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].0, l[0].1, l[0].2.as_str()), (2.5, 4.0, "Un"));
        assert_eq!((l[1].0, l[1].1), (4.0, 8.0));
        assert!(parser_sous_titres("").is_empty());
    }

    #[test]
    fn la_table_des_films_donne_le_chemin_de_lecture() {
        let mut t = TableDesFilms::default();
        t.0.insert(1, "WOW_Intro_1024".into());
        t.0.insert(2, r"Interface\Cinematics\WOW_Wrathgate_1024".into());
        assert_eq!(t.chemin(1).as_deref(), Some(r"Interface\Cinematics\WOW_Intro_1024"));
        assert_eq!(t.chemin(2).as_deref(), Some(r"Interface\Cinematics\WOW_Wrathgate_1024"));
        assert_eq!(t.chemin(3), None);
    }

    /// Un film d'une seconde fabrique par ffmpeg (mire et sinus) : dimensions lues, images et fin recues.
    #[test]
    fn le_lecteur_lit_un_film_court_si_ffmpeg_est_la() {
        let Some(ffmpeg) = trouver_ffmpeg() else {
            eprintln!("ffmpeg absent : test ignore");
            return;
        };
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_film_test_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::create_dir_all(&dossier);
        let avi = dossier.join("mire.avi");
        let statut = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=1:size=64x48:rate=10", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:v", "mpeg4", "-c:a", "pcm_s16le", "-shortest"])
            .arg(&avi)
            .status();
        assert!(statut.is_ok_and(|s| s.success()), "ffmpeg n'a pas produit la mire");
        assert_eq!(dimensions(&ffmpeg, &avi), Some((64, 48)));
        quest3d_plateforme::fs::write(avi.with_extension("srt"), "1\n00:00:00,000 --> 00:00:00,500\nMire\n").unwrap();
        assert_eq!(sous_titres_du_film(&avi).len(), 1);
        let (rx, _enfant) = demarrer(ffmpeg, avi.clone(), (64, 48));
        let (mut images, mut son, mut fin) = (0, false, false);
        let limite = quest3d_plateforme::time::Instant::now() + quest3d_plateforme::time::Duration::from_secs(20);
        while quest3d_plateforme::time::Instant::now() < limite {
            match rx.recv_timeout(quest3d_plateforme::time::Duration::from_secs(5)) {
                Ok(Message::Image(t)) => {
                    assert_eq!(t.len(), 64 * 48 * 4);
                    images += 1;
                }
                Ok(Message::Son(_)) => son = true,
                Ok(Message::Fin) => {
                    fin = true;
                    break;
                }
                Err(_) => break,
            }
        }
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        assert!(fin && images >= 5, "fin={fin} images={images} son={son}");
    }
}
