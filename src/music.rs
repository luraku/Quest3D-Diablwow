//! TSK-304 -- Musique d'ambiance : lecture aléatoire de fichiers .mp3 depuis
//! un dossier local choisi par l'utilisateur (mode `bake`). Complète
//! `sound_system.rs` (TSK-289), qui ne couvre que les effets sonores (pas de
//! musique de fond, malgré ce que son ticket annonçait -- cf. TSK-289/musique
//! jamais câblée).
//!
//! TSK-314 -- En mode `--data-source mpq`, la playlist est pilotée par
//! `zone_music::track_zone_music_system` (zone du joueur -> `ZoneMusic.dbc`
//! -> pistes lues directement depuis les archives MPQ), via
//! `MusicPlaylist::set_zone_tracks` -- le dossier local n'est alors plus
//! utilisé (`zone_driven == true`).

use std::path::PathBuf;
use std::sync::Arc;

use bevy::audio::{AudioSink, AudioSinkPlayback, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;
use rand::seq::SliceRandom;

/// Origine d'une piste de la playlist -- fichier local (mode `bake`, TSK-304)
/// ou octets lus depuis les MPQ (mode `mpq`, TSK-314).
#[derive(Clone)]
enum TrackSource {
    LocalFile(PathBuf),
    Mpq { name: String, bytes: Arc<[u8]> },
}

/// Playlist de musique d'ambiance -- configurée via le panneau Options ('O').
#[derive(Resource)]
pub struct MusicPlaylist {
    pub directory: String,
    pub enabled: bool,
    pub volume: f32,
    /// `true` en mode `--data-source mpq` : les pistes viennent de
    /// `set_zone_tracks` (zone courante), le dossier local est ignoré et
    /// masqué dans le panneau Options (`settings.rs`).
    pub zone_driven: bool,
    /// Nom de la zone dont proviennent les pistes courantes (mode MPQ).
    pub zone_label: Option<String>,
    tracks: Vec<TrackSource>,
    order: Vec<usize>,
    pos: usize,
    /// TSK-496 -- indices déjà joués (le dernier élément est le morceau
    /// courant), consommé par `previous_track` pour permettre "Précédent"
    /// sans nouveau tirage aléatoire. Borné (voir `next_track`) pour ne pas
    /// grossir indéfiniment sur une session longue.
    history: Vec<usize>,
    current: Option<Entity>,
    pub current_track: Option<String>,
    pub status: String,
    /// Demande de passage au morceau suivant, posée par l'UI (bouton
    /// "Suivant"), consommée par `music_playback_system`.
    pub skip_requested: bool,
    /// TSK-496 -- demande de retour au morceau précédent (bouton
    /// "Précédent"), consommée par `music_playback_system`.
    pub back_requested: bool,
    /// TSK-496 -- lecture en pause (bouton "Lecture/Pause") : la piste en
    /// cours reste chargée (pas de despawn), juste suspendue.
    pub paused: bool,
    /// TSK-496 -- lecture arrêtée (bouton "Stop") : la piste en cours est
    /// coupée et aucune nouvelle piste n'est lancée tant que l'utilisateur
    /// ne relance pas explicitement (Lecture/Suivant/Précédent) --
    /// distinct de `enabled` qui désactive toute la fonctionnalité.
    pub stopped: bool,
    /// TSK-496 -- lecture aléatoire (vrai par défaut, comportement
    /// historique inchangé) vs séquentielle dans l'ordre du dossier/de la
    /// playlist de zone.
    pub shuffle: bool,
}

impl Default for MusicPlaylist {
    fn default() -> Self {
        Self {
            directory: String::new(),
            // TSK-496 -- musique d'ambiance lancée par défaut dès le
            // démarrage (écran de sélection de royaume/personnage) plutôt
            // que d'attendre une activation manuelle dans les Options.
            enabled: true,
            volume: 0.4,
            zone_driven: false,
            zone_label: None,
            tracks: Vec::new(),
            order: Vec::new(),
            pos: 0,
            history: Vec::new(),
            current: None,
            current_track: None,
            status: String::new(),
            skip_requested: false,
            back_requested: false,
            paused: false,
            stopped: false,
            shuffle: true,
        }
    }
}

impl MusicPlaylist {
    /// Relit le contenu de `directory` (non récursif) et mélange l'ordre de
    /// lecture. Ne touche pas au morceau en cours -- `music_playback_system`
    /// enchaînera sur la nouvelle liste une fois celui-ci terminé.
    pub fn rescan(&mut self) {
        if self.zone_driven {
            return;
        }
        self.tracks.clear();
        self.pos = 0;
        let dir = self.directory.trim();
        if dir.is_empty() {
            self.status = "Aucun dossier configuré".to_string();
            return;
        }
        let entries = match quest3d_plateforme::fs::read_dir(dir) {
            Ok(e) => e,
            Err(err) => {
                self.status = format!("Erreur de lecture du dossier : {err}");
                return;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_mp3 = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("mp3"))
                .unwrap_or(false);
            if is_mp3 {
                self.tracks.push(TrackSource::LocalFile(path));
            }
        }
        self.rebuild_order();
        self.status = if self.tracks.is_empty() {
            "Aucun fichier .mp3 trouvé dans ce dossier".to_string()
        } else {
            format!("{} morceau(x) trouvé(s)", self.tracks.len())
        };
    }

    /// TSK-314 -- Remplace la playlist par les pistes de la zone courante,
    /// lues depuis les MPQ (`zone_music::track_zone_music_system`). Force le
    /// changement de morceau immédiat (`skip_requested`) pour refléter le
    /// changement de zone sans attendre la fin de la piste en cours.
    pub fn set_zone_tracks(&mut self, zone_label: &str, tracks: Vec<(String, Arc<[u8]>)>) {
        self.zone_driven = true;
        self.zone_label = Some(zone_label.to_string());
        self.tracks = tracks
            .into_iter()
            .map(|(name, bytes)| TrackSource::Mpq { name, bytes })
            .collect();
        self.rebuild_order();
        self.status = format!("Zone : {zone_label} ({} piste(s))", self.tracks.len());
        self.skip_requested = true;
    }

    /// TSK-496 -- (re)construit l'ordre de lecture : mélangé si
    /// `self.shuffle`, sinon l'ordre naturel du dossier/de la playlist de
    /// zone. Appelé après `rescan`/`set_zone_tracks` et quand l'utilisateur
    /// bascule la lecture aléatoire.
    fn rebuild_order(&mut self) {
        self.order = (0..self.tracks.len()).collect();
        if self.shuffle {
            self.order.shuffle(&mut rand::rng());
        }
        self.pos = 0;
    }

    /// TSK-522 -- applique une commande de musique poussée par l'API Lua
    /// (`PlayMusicFile`, `StopMusic`, `PauseMusic`, `ResumeMusic`,
    /// `SetMusicVolume`, `quest3d-lua/src/api/system.rs`) au lecteur réel.
    /// Rend `false` si `commande` n'est pas une commande de musique (c'est
    /// alors un son d'interface ordinaire).
    ///
    /// La pause garde la piste chargée (`music_playback_system` met le
    /// `AudioSink` en pause) : la reprise repart à la même position.
    pub fn appliquer_commande_lua(&mut self, commande: &str) -> bool {
        let basse = commande.to_ascii_lowercase();
        if basse == "music_pause" {
            if !self.stopped {
                self.paused = true;
            }
        } else if basse == "music_resume" {
            self.paused = false;
            self.stopped = false;
        } else if basse == "music_stop" {
            self.stopped = true;
            self.paused = false;
        } else if let Some(vol) = basse.strip_prefix("set_music_vol:") {
            if let Ok(v) = vol.trim().parse::<f32>() {
                self.volume = v.clamp(0.0, 1.0);
            }
        } else if basse.starts_with("music:") {
            // Lecture : reprend une piste en pause, ou relance la playlist
            // après un arrêt. Le chemin demandé n'est pas encore résolu (la
            // playlist vient du dossier configuré ou de la zone).
            self.paused = false;
            self.stopped = false;
        } else {
            return false;
        }
        true
    }

    /// TSK-496 -- bascule lecture aléatoire / séquentielle depuis l'UI.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        self.shuffle = shuffle;
        self.rebuild_order();
    }

    /// Tire le prochain morceau de l'ordre courant ; reconstruit l'ordre et
    /// repart de zéro une fois la playlist épuisée (boucle).
    fn next_track(&mut self) -> Option<TrackSource> {
        if self.tracks.is_empty() {
            return None;
        }
        if self.pos >= self.order.len() {
            self.rebuild_order();
        }
        let idx = self.order[self.pos];
        self.pos += 1;
        self.history.push(idx);
        if self.history.len() > 50 {
            self.history.remove(0);
        }
        self.tracks.get(idx).cloned()
    }

    /// TSK-496 -- reprend le morceau lu juste avant l'actuel (bouton
    /// "Précédent"), via l'historique plutôt qu'un nouveau tirage --
    /// `None` s'il n'y a rien avant le morceau courant dans l'historique.
    fn previous_track(&mut self) -> Option<TrackSource> {
        if self.history.len() < 2 {
            return None;
        }
        self.history.pop();
        let idx = *self.history.last().expect("len >= 2 checked above");
        self.tracks.get(idx).cloned()
    }
}

/// Enchaîne la playlist : lance le prochain morceau à l'activation, dès que
/// le morceau courant se termine, ou sur demande de l'UI (`skip_requested`).
///
/// La fin de piste se détecte par la **disparition de l'entité** elle-même
/// (`PlaybackSettings::DESPAWN`), pas par l'absence du composant
/// `AudioSink` : ce dernier n'est attaché qu'une fois le décodage terminé
/// (quelques frames après le spawn), donc s'y fier pour détecter "terminé"
/// respawnait une nouvelle piste par-dessus l'ancienne encore en cours de
/// chargement -> plusieurs pistes lues en même temps.
pub fn music_playback_system(
    mut commands: Commands,
    mut playlist: ResMut<MusicPlaylist>,
    asset_server: Res<AssetServer>,
    mut audio_sources: ResMut<Assets<AudioSource>>,
    entities: Query<Entity>,
    mut sinks: Query<&mut AudioSink>,
) {
    if !playlist.enabled {
        if let Some(entity) = playlist.current.take() {
            if entities.get(entity).is_ok() {
                commands.entity(entity).despawn();
            }
            playlist.current_track = None;
        }
        playlist.skip_requested = false;
        playlist.back_requested = false;
        return;
    }

    // TSK-496 -- "Stop" : coupe la piste en cours et n'en relance aucune
    // tant que l'utilisateur ne relance pas explicitement la lecture
    // (Lecture/Suivant/Précédent) -- contrairement à `!enabled` ci-dessus,
    // ne touche pas à la fonctionnalité elle-même.
    if playlist.stopped {
        if let Some(entity) = playlist.current.take() {
            if entities.get(entity).is_ok() {
                commands.entity(entity).despawn();
            }
            playlist.current_track = None;
        }
        playlist.skip_requested = false;
        playlist.back_requested = false;
        return;
    }

    // Volume + pause/reprise appliqués en direct sur le morceau en cours
    // (le curseur/bouton ne doit pas attendre le prochain morceau).
    if let Some(entity) = playlist.current {
        if let Ok(mut sink) = sinks.get_mut(entity) {
            sink.set_volume(Volume::Linear(playlist.volume));
            if playlist.paused && !sink.is_paused() {
                sink.pause();
            } else if !playlist.paused && sink.is_paused() {
                sink.play();
            }
        }
    }

    let skip = playlist.skip_requested;
    let back = playlist.back_requested;
    playlist.skip_requested = false;
    playlist.back_requested = false;
    if skip || back {
        // Suivant/Précédent doivent reprendre la lecture même si le
        // morceau précédent était en pause.
        playlist.paused = false;
    } else if playlist.paused {
        // En pause, la piste en cours reste chargée (pas de despawn) --
        // rien d'autre à faire tant qu'aucun saut n'est demandé.
        return;
    }

    let needs_next = match playlist.current {
        Some(entity) => skip || back || entities.get(entity).is_err(),
        None => true,
    };
    if !needs_next {
        return;
    }

    if let Some(entity) = playlist.current.take() {
        // L'entité peut déjà avoir disparu d'elle-même (fin de piste
        // naturelle via `PlaybackSettings::DESPAWN`) le même tick qu'un
        // "Suivant" -- ne despawn que si elle existe encore, sinon
        // `Commands::entity` panique sur une entité déjà libérée.
        if entities.get(entity).is_ok() {
            commands.entity(entity).despawn();
        }
    }

    let track = if back { playlist.previous_track() } else { playlist.next_track() };
    let Some(track) = track else {
        return;
    };
    let volume = playlist.volume;
    let (handle, name) = match track {
        TrackSource::LocalFile(path) => {
            let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
            // Chemin absolu hors du dossier `assets/` -- nécessite le schéma
            // `file://` pour que l'`AssetServer` (source par défaut =
            // `assets/`) le résolve.
            let asset_path = format!("file://{}", path.display());
            (asset_server.load::<AudioSource>(asset_path), name)
        }
        TrackSource::Mpq { name, bytes } => {
            if !crate::sound_system::is_audio_decodable(&bytes) {
                warn!("music: piste MPQ corrompue ou non décodable ignorée : {name}");
                return;
            }
            let display_name = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
            (audio_sources.add(AudioSource { bytes }), display_name)
        }
    };
    let entity = commands
        .spawn((
            AudioPlayer(handle),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)),
        ))
        .id();
    playlist.current = Some(entity);
    playlist.current_track = Some(name);
}

#[cfg(test)]
mod tests {
    use super::MusicPlaylist;

    /// TSK-522 : `PauseMusic` / `ResumeMusic` / `StopMusic` / `SetMusicVolume` du Lua pilotent le
    /// lecteur réel (`MusicPlaylist`), au lieu d'être jetés par le pont.
    #[test]
    fn tsk522_les_commandes_lua_pilotent_le_lecteur() {
        let mut p = MusicPlaylist::default();
        assert!(p.appliquer_commande_lua("MUSIC_PAUSE"));
        assert!(p.paused && !p.stopped, "la pause garde la piste chargée");
        assert!(p.appliquer_commande_lua("MUSIC_RESUME"));
        assert!(!p.paused && !p.stopped, "la reprise relance la même piste");

        assert!(p.appliquer_commande_lua("SET_MUSIC_VOL:0.25"));
        assert!((p.volume - 0.25).abs() < 1e-6);
        assert!(p.appliquer_commande_lua("SET_MUSIC_VOL:7"));
        assert_eq!(p.volume, 1.0, "volume borné à 1");

        assert!(p.appliquer_commande_lua("MUSIC_STOP"));
        assert!(p.stopped && !p.paused);
        // Une pause sur un lecteur arrêté ne le remet pas en pause (rien à suspendre).
        assert!(p.appliquer_commande_lua("MUSIC_PAUSE"));
        assert!(!p.paused);
        assert!(p.appliquer_commande_lua("MUSIC:Custom/Music/TavernTheme.mp3"));
        assert!(!p.stopped && !p.paused, "Lecture relance la playlist après Stop");

        assert!(!p.appliquer_commande_lua("Sound\\Interface\\LevelUp.wav"), "un son ordinaire n'est pas une commande de musique");
    }
}
