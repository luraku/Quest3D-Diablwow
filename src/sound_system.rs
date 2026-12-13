//! TSK-289 & TSK-341 — Système Audio & Effets Sonores WotLK (Sound System).
//!
//! Gère l'immersion sonore du monde :
//! - Validation systématique du décodeur audio (`is_audio_decodable`) pour intercepter
//!   les flux MP3/WAV corrompus ou tronqués avant Bevy (`bevy_audio`/`symphonia`).
//! - Résolution des bruits de pas, sorts, mêlée et interface via les tables natives
//!   (`SoundEntries.dbc`, `Spell.dbc`) avec repli propre.
//! - Effets météorologiques et ambiance de zone.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::sync::Arc;
use bevy::audio::{AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;

/// Vérifie si les octets d'un flux audio (.wav / .mp3 / .ogg) sont décodables
/// par rodio / Symphonia avant de les passer à Bevy. TSK-932 : `rodio` reste une
/// dependance directe parce que `bevy_audio` fait `Decoder::new(..).unwrap()` a la
/// lecture (un flux invalide ferait paniquer le jeu). La copie des octets est imposee par
/// `Decoder::new` (lecteur `'static`) ; elle ne concerne que les flux charges une fois.
pub fn is_audio_decodable(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    let cursor = std::io::Cursor::new(bytes.to_vec());
    match rodio::Decoder::new(cursor) {
        Ok(mut decoder) => {
            // Lecture préliminaire du premier échantillon
            let _ = decoder.next();
            true
        }
        Err(err) => {
            trace!("is_audio_decodable: flux audio invalide rejeté : {err}");
            false
        }
    }
}

/// Événement sonore déclenchable depuis n'importe quel système de jeu
#[derive(Message, Debug, Clone)]
pub enum SoundEvent {
    /// Pas du joueur local (TSK-730) : entrée `SoundEntries` choisie par
    /// `footsteps::PasTables`, `variante` fait tourner les fichiers de l'entrée.
    Pas { entree: u32, variante: usize },
    /// Pas d'une creature ou d'un autre joueur, `volume` (0 a 1) selon la distance.
    PasDistant { entree: u32, variante: usize, volume: f32 },
    /// Debut de l'incantation d'un sort (son de precast du visuel)
    SpellCast { spell_id: u32 },
    /// Lancement d'un sort (son du kit de lancement et boucle du missile)
    SpellGo { spell_id: u32 },
    /// Impact d'un sort à destination
    SpellImpact { spell_id: u32 },
    /// Coup de melee, porte ou rate (TSK-730) : swing, et impact si `coup_porte`.
    /// `joueur` : l'attaquant est le joueur local (son arme est connue).
    Melee { joueur: bool, coup_porte: bool, crit: bool },
    /// Gain de niveau ("Ding !")
    LevelUp,
    /// Quête complétée / rendue
    QuestComplete,
    /// Clic d'interface UI (TSK-730 : `GAMEGENERICBUTTONPRESS`).
    #[allow(dead_code)]
    UiClick,
    /// TSK-730 : `PlaySound(nom)` du FrameXML : entree `SoundEntries` par son nom (ou son numero),
    /// comme le client d'origine ; un nom absent de la table reste muet.
    Nom { nom: String },
    #[allow(dead_code)]
    /// Son météorologique (pluie / tempête)
    Weather { sound_id: u32 },
    /// TSK-942 : une entree `SoundEntries` demandee par le serveur (`SMSG_PLAY_SOUND`,
    /// `SMSG_PLAY_OBJECT_SOUND`), jouee une fois sans position.
    Entree { id: u32 },
    /// TSK-984 suite : une entree `SoundEntries` jouee par un decor, attenuee par la distance (0 a 1).
    EntreeAttenuee { id: u32, volume: f32 },
    /// TSK-984 lot A : voix d'une creature (agression, blessure, mort, salut, au revoir) par apparence.
    Voix { display_id: u32, voix: crate::ambiance_sonore::VoixDeCreature },
    /// TSK-984 lot A : son d'une emote textuelle (`EmotesTextSound.dbc`), race et sexe de l'emetteur (0 : inconnus).
    Emote { emote: u32, race: u32, sexe: u32 },
    /// TSK-1151 : `PlaySoundFile` : fichier d'addon (`disque`) ou du jeu (MPQ) sur un canal du client.
    Fichier { poignee: u32, chemin: String, disque: Option<std::path::PathBuf>, canal: String },
    /// TSK-1151 : `StopSound(poignee[, fondu_ms])`.
    ArretFichier { poignee: u32, fondu_ms: Option<u32> },
}

/// TSK-984 lot A : marque une voie d'effet en cours, comptee contre `Sound_NumChannels`.
#[derive(Component)]
pub struct VoixDEffet;

/// TSK-1151 : un fichier joue par `PlaySoundFile`, retrouve par sa poignee (`StopSound`).
#[derive(Component)]
pub struct VoixDeFichier {
    pub poignee: u32,
    pub volume: f32,
}

/// TSK-1151 : fondu de sortie d'une `VoixDeFichier` (`StopSound(poignee, fondu_ms)`).
#[derive(Component)]
pub struct FonduDeVoix {
    pub reste_s: f32,
    pub total_s: f32,
}

/// TSK-1151 : volume d'un canal du client (`PlaySoundFile(f, canal)`), d'apres les CVars son.
pub fn volume_du_canal(etat: &AudioSystemState, canal: &str) -> f32 {
    match canal.to_ascii_lowercase().as_str() {
        "master" => etat.volume_maitre,
        "music" => etat.volume_maitre * etat.volume_musique,
        "ambience" => etat.volume_maitre * etat.volume_ambiance,
        "dialog" | "talkinghead" => etat.volume_maitre * etat.volume_dialogue,
        _ => etat.sfx_volume,
    }
}

/// TSK-1151 : fondu des voix arretees avec un delai ; detruites a la fin.
pub fn fondu_des_voix_system(
    time: Res<Time>,
    mut commands: Commands,
    mut voix: Query<(Entity, &VoixDeFichier, &mut FonduDeVoix, Option<&mut AudioSink>)>,
) {
    for (e, v, mut f, sink) in &mut voix {
        f.reste_s -= time.delta_secs();
        if f.reste_s <= 0.0 {
            commands.entity(e).despawn();
        } else if let Some(mut sink) = sink {
            sink.set_volume(Volume::Linear(v.volume * f.reste_s / f.total_s));
        }
    }
}

/// TSK-984 suite : un effet entendu sous l'eau, passe par un filtre passe-bas de rodio
/// (`Source::low_pass`) a `coupure_hz`. Les octets sont ceux d'un `AudioSource` deja valide.
/// `rodio_bevy` est le rodio 0.22 de Bevy (le projet garde aussi rodio 0.19 pour la diffusion).
#[derive(Asset, TypePath, Clone)]
pub struct SourceFiltree {
    pub bytes: Arc<[u8]>,
    pub coupure_hz: u32,
}

/// Frequence de coupure sous l'eau : les aigus s'eteignent, les basses passent.
pub const COUPURE_SOUS_L_EAU_HZ: u32 = 700;

impl AsRef<[u8]> for SourceFiltree {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl bevy::audio::Decodable for SourceFiltree {
    type Decoder = rodio_bevy::source::BltFilter<rodio_bevy::Decoder<std::io::Cursor<SourceFiltree>>>;

    fn decoder(&self) -> Self::Decoder {
        use bevy::audio::Source;
        rodio_bevy::Decoder::builder()
            .with_byte_len(self.bytes.len() as u64)
            .with_data(std::io::Cursor::new(self.clone()))
            .build()
            .expect("octets valides par is_audio_decodable")
            .low_pass(self.coupure_hz)
    }
}

/// Métadonnées d'une entrée sonore WotLK (SoundEntries.dbc)
#[derive(Debug, Clone)]
pub struct SoundEntryInfo {
    pub id: u32,
    pub name: String,
    pub file_paths: Vec<String>,
    pub volume: f32,
}

/// Ressource globale du système audio
#[derive(Resource)]
pub struct AudioSystemState {
    /// Table SoundEntries indexée par ID
    pub sound_entries: HashMap<u32, SoundEntryInfo>,
    /// Table SoundEntries indexée par nom en minuscules (recherche rapide)
    pub sound_entries_by_name: HashMap<String, u32>,
    /// Volume global des effets sonores (0.0 à 1.0)
    pub sfx_volume: f32,
    #[allow(dead_code)]
    /// Volume global de la musique (0.0 à 1.0)
    pub music_volume: f32,
    /// Cache des octets de fichiers `.wav` / `.mp3` validés et déjà lus depuis les MPQ,
    /// indexés par chemin résolu.
    sfx_cache: HashMap<String, Arc<[u8]>>,
    /// TSK-984 lot A : voies d'effets simultanees (`Sound_NumChannels`) et attenuation (sous l'eau).
    pub voies_max: usize,
    pub attenuation: f32,
    /// Chemins deja signales absents, pour ne journaliser qu'une fois chacun.
    manquants: std::collections::HashSet<String>,
    /// TSK-1151 : volumes des canaux de `PlaySoundFile` (maitre effectif, coupure generale comprise ;
    /// les autres sont des facteurs du maitre).
    pub volume_maitre: f32,
    pub volume_musique: f32,
    pub volume_ambiance: f32,
    pub volume_dialogue: f32,
}

impl Default for AudioSystemState {
    fn default() -> Self {
        Self {
            sound_entries: HashMap::new(),
            sound_entries_by_name: HashMap::new(),
            sfx_volume: 0.8,
            music_volume: 0.5,
            sfx_cache: HashMap::new(),
            voies_max: 32,
            attenuation: 1.0,
            manquants: std::collections::HashSet::new(),
            volume_maitre: 1.0,
            volume_musique: 0.4,
            volume_ambiance: 0.6,
            volume_dialogue: 1.0,
        }
    }
}

impl AudioSystemState {
    /// Charge la table `SoundEntries.dbc` depuis l'archive MPQ si présente.
    ///
    /// Champ 23 = `DirectoryBase` (chemin réel = `DirectoryBase + "\" + File`,
    /// cf. WoWee `zone_manager.cpp` `getSoundPaths`) : sans lui les fichiers
    /// ne sont trouvables dans les MPQ que si `DirectoryBase` est vide.
    pub fn load_from_mpq(&mut self, dbc_bytes: &[u8]) {
        let Some(entrees) = entrees_du_dbc(dbc_bytes) else { return };
        for e in entrees {
            // TSK-730 : a nom repete, la premiere entree (la plus ancienne) garde le nom, comme
            // `get_sound_entry_by_name` le faisait pour les tables sans doublon.
            if !e.file_paths.is_empty() {
                self.sound_entries_by_name.entry(e.name.to_ascii_lowercase()).or_insert(e.id);
            }
            self.sound_entries.insert(e.id, e);
        }
        info!(
            "AudioSystemState: {} entrées sonores chargées et indexées depuis SoundEntries.dbc",
            self.sound_entries.len()
        );
    }

    /// TSK-1411 : pour le son seulement, une entree dont aucun fichier n'existe dans les archives
    /// montees reprend celle de la table d'origine (le `SoundEntries.dbc` de l'archive suivante,
    /// hors `patch-4.mpq` qui la sert) : meme identifiant d'abord, sinon meme nom. Les visuels ne
    /// lisent pas cette table. Rend (entrees sans fichier, reprises par id, reprises par nom).
    pub fn completer_par_l_origine(&mut self, mpq: &quest3d_mpq::MpqSet) -> (usize, usize, usize) {
        let existe = |f: &str| mpq.has_file(f);
        let sans_fichier = self.sound_entries.values().filter(|e| !e.file_paths.is_empty() && !e.file_paths.iter().any(|f| existe(f))).count();
        if sans_fichier == 0 {
            return (0, 0, 0);
        }
        let Some((servie, origine, octets)) = table_d_origine(mpq) else {
            info!("[sons] {sans_fichier} entrees SoundEntries sans fichier ; aucune table d'origine pour les reprendre");
            return (sans_fichier, 0, 0);
        };
        let Some(origine_e) = entrees_du_dbc(&octets) else { return (sans_fichier, 0, 0) };
        let (par_id, par_nom) = self.appliquer_repli(&origine_e, existe);
        info!(
            "[sons] TSK-1411 : {sans_fichier} entrees de {servie} sans fichier ; {par_id} reprises par id et {par_nom} par nom depuis {origine}"
        );
        (sans_fichier, par_id, par_nom)
    }

    /// TSK-1411 : coeur de `completer_par_l_origine`, sans archive (teste seul).
    pub fn appliquer_repli(&mut self, origine: &[SoundEntryInfo], existe: impl Fn(&str) -> bool) -> (usize, usize) {
        let present = |e: &SoundEntryInfo| e.file_paths.iter().any(|f| existe(f));
        let par_id: HashMap<u32, &SoundEntryInfo> = origine.iter().filter(|e| present(e)).map(|e| (e.id, e)).collect();
        let mut par_nom: HashMap<String, &SoundEntryInfo> = HashMap::new();
        for e in origine.iter().filter(|e| present(e)) {
            par_nom.entry(e.name.to_ascii_lowercase()).or_insert(e);
        }
        let (mut n_id, mut n_nom) = (0, 0);
        for e in self.sound_entries.values_mut() {
            if e.file_paths.is_empty() || e.file_paths.iter().any(|f| existe(f)) {
                continue;
            }
            let repli = if let Some(o) = par_id.get(&e.id) {
                n_id += 1;
                o
            } else if let Some(o) = par_nom.get(&e.name.to_ascii_lowercase()) {
                n_nom += 1;
                o
            } else {
                continue;
            };
            debug!("[sons] entree {} ({}) : fichiers absents, reprise de l'origine {} ({:?})", e.id, e.name, repli.id, repli.file_paths);
            e.file_paths = repli.file_paths.clone();
            e.volume = repli.volume;
        }
        (n_id, n_nom)
    }

    /// Recherche une entrée SoundEntries par son nom (insensible à la casse)
    pub fn get_sound_entry_by_name(&self, name: &str) -> Option<&SoundEntryInfo> {
        let key = name.to_ascii_lowercase();
        let &id = self.sound_entries_by_name.get(&key)?;
        self.sound_entries.get(&id)
    }

    /// Chemins et volume d'une entrée `SoundEntries` (TSK-730), `None` si
    /// l'entrée est inconnue ou sans fichier.
    pub fn entree(&self, id: u32) -> Option<(Vec<String>, f32)> {
        let e = self.sound_entries.get(&id)?;
        (!e.file_paths.is_empty()).then(|| (e.file_paths.clone(), e.volume))
    }

    /// TSK-730 : son d'interface par le nom que lui donne le client (`PlaySound("igMainMenuOpen")`)
    /// ou par son numero (`PlaySound(850)`) ; `None` si la table ne le connait pas (plus de nom
    /// devine ni de fichier de repli).
    pub fn resolve_ui_sound(&self, nom: &str) -> Option<(Vec<String>, f32)> {
        let nom = nom.trim();
        if let Ok(id) = nom.parse::<u32>() {
            return self.entree(id);
        }
        let e = self.get_sound_entry_by_name(nom)?;
        (!e.file_paths.is_empty()).then(|| (e.file_paths.clone(), e.volume))
    }

    /// Résout et charge les octets d'un effet sonore depuis les MPQ.
    /// Valide préalablement la décodabilité (`is_audio_decodable`) pour éviter
    /// tout panic en arrière-plan.
    fn load_sfx(&mut self, mpq: &quest3d_mpq::MpqSet, candidates: &[String]) -> Option<Arc<[u8]>> {
        for path in candidates {
            if let Some(bytes) = self.sfx_cache.get(path) {
                return Some(bytes.clone());
            }
        }
        for path in candidates {
            if let Some(data) = mpq.read(path) {
                if is_audio_decodable(&data) {
                    let bytes: Arc<[u8]> = Arc::from(data);
                    self.sfx_cache.insert(path.clone(), bytes.clone());
                    return Some(bytes);
                } else {
                    debug!("sound_system: fichier audio non décodable ignoré : {path}");
                }
            }
        }
        None
    }
}

/// TSK-730 : entrees que le moteur du client 3.3.5 joue lui-meme (noms en capitales de
/// `SoundEntries.dbc`, mesures sur le client : 124 `LEVELUPSOUND`, 619 `QUESTCOMPLETED`,
/// 624 `GAMEGENERICBUTTONPRESS`). Plus de fichier de repli ecrit a la main.
const SON_NIVEAU: &str = "LEVELUPSOUND";
const SON_QUETE_TERMINEE: &str = "QUESTCOMPLETED";
const SON_BOUTON: &str = "GAMEGENERICBUTTONPRESS";

/// Lignes de `SoundEntries.dbc` (3.3.5 : 0 id, 2 nom, 3..13 fichiers, 23 `DirectoryBase`,
/// 24 volume). `None` si la table est illisible ou trop courte.
pub fn entrees_du_dbc(dbc_bytes: &[u8]) -> Option<Vec<SoundEntryInfo>> {
    let table = DbcTable::parse(dbc_bytes).ok()?;
    if table.field_count < 24 {
        warn!("AudioSystemState: SoundEntries.dbc n'a que {} champs (24 requis pour DirectoryBase)", table.field_count);
        return None;
    }
    let mut sortie = Vec::with_capacity(table.record_count);
    for i in 0..table.record_count {
        let Some(row) = table.get_row_by_index(i) else { continue };
        let id = row.get_u32(0);
        let dir_base = row.get_string(23).trim_end_matches(['\\', '/']);
        let file_paths = (3..13)
            .map(|c| row.get_string(c))
            .filter(|f| !f.is_empty())
            .map(|f| chemin_de_son(dir_base, f))
            .collect();
        let volume = row.get_f32(24).clamp(0.0, 1.0);
        sortie.push(SoundEntryInfo { id, name: row.get_string(2).to_string(), file_paths, volume: if volume > 0.0 { volume } else { 1.0 } });
    }
    Some(sortie)
}

/// TSK-1411 : `DirectoryBase\Fichier` sans separateur double (`Sound\Spells\\FireWardTarget.wav`
/// de la table ne se trouvait pas dans les archives : 8 entrees du client mesure).
pub fn chemin_de_son(dir_base: &str, fichier: &str) -> String {
    let brut = if dir_base.is_empty() { fichier.to_string() } else { format!("{dir_base}\\{}", fichier.trim_start_matches(['\\', '/'])) };
    let mut c = String::with_capacity(brut.len());
    for ch in brut.chars() {
        if ch == '\\' && c.ends_with('\\') {
            continue;
        }
        c.push(ch);
    }
    c
}

/// TSK-1411 : (archive qui sert `SoundEntries.dbc`, archive d'origine, octets de la table d'origine) :
/// la premiere archive, par priorite decroissante, dont la table differe de la table servie.
fn table_d_origine(mpq: &quest3d_mpq::MpqSet) -> Option<(String, String, Vec<u8>)> {
    const CHEMIN: &str = r"DBFilesClient\SoundEntries.dbc";
    let servie = mpq.read_dans_les_archives(CHEMIN)?;
    let mut nom_servie = None;
    for p in mpq.chemins_des_archives() {
        let Ok(a) = quest3d_mpq::MpqArchive::open(p) else { continue };
        if !a.has_file(CHEMIN) {
            continue;
        }
        let Ok(Some(o)) = a.read_file(CHEMIN) else { continue };
        let nom = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        if nom_servie.is_none() {
            nom_servie = Some(nom);
            continue;
        }
        if o != servie {
            return Some((nom_servie.unwrap_or_default(), nom, o));
        }
    }
    None
}

/// R5 / TSK-511 : Relaye les impacts réels de projectiles / sorts à l'arrivée vers le système audio
pub fn forward_spell_impact_arrival_to_sound_system(
    mut arrival_events: MessageReader<quest3d_vfx::SpellImpactArrivalEvent>,
    mut sound_events: MessageWriter<SoundEvent>,
) {
    for ev in arrival_events.read() {
        sound_events.write(SoundEvent::SpellImpact { spell_id: ev.spell_id });
    }
}

/// TSK-700 (lot 2) : pont des CVars `Sound_*` du panneau Audio vers le volume
/// des effets (`AudioSystemState::sfx_volume`) et de la musique
/// (`MusicPlaylist::volume`). N'ecrit que lorsqu'une CVar change : l'ancien
/// panneau de reglages ecrit les memes ressources, et deux ecrivains qui se
/// battent a chaque image donnent un volume qui saute.
///
/// `Sound_EnableAllSound` et `Sound_EnableSFX` / `Sound_EnableMusic` coupent
/// (volume 0) ; sinon volume = `Sound_MasterVolume` x volume propre.
/// Non relies (aucun service dans ce client) : ambiance, voix, canaux,
/// materiel, reverberation.
pub fn pont_cvars_son_system(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut audio_state: ResMut<AudioSystemState>,
    mut playlist: ResMut<crate::music::MusicPlaylist>,
    mut derniere: Local<Option<[String; 8]>>,
) {
    let Some(lua) = lua else { return };
    let Ok(engine) = lua.0.read() else { return };
    let Ok(cvars) = engine.lua.globals().get::<quest3d_lua::mlua::Table>("__QUEST3D_CVARS__") else { return };
    let lire = |nom: &str| cvars.get::<Option<String>>(nom).ok().flatten().unwrap_or_default();
    let lues = [
        lire("Sound_EnableAllSound"), lire("Sound_EnableSFX"), lire("Sound_EnableMusic"),
        lire("Sound_MasterVolume"), lire("Sound_SFXVolume"), lire("Sound_MusicVolume"),
        lire("Sound_AmbienceVolume"), lire("Sound_DialogVolume"),
    ];
    if derniere.as_ref() == Some(&lues) {
        return;
    }
    let actif = |s: &str| s != "0";
    let volume = |s: &str| s.parse::<f32>().ok().map(|v| v.clamp(0.0, 1.0));
    let tout = actif(&lues[0]);
    let maitre = volume(&lues[3]).unwrap_or(1.0);
    audio_state.sfx_volume = if tout && actif(&lues[1]) { maitre * volume(&lues[4]).unwrap_or(0.8) } else { 0.0 };
    playlist.volume = if tout && actif(&lues[2]) { maitre * volume(&lues[5]).unwrap_or(0.4) } else { 0.0 };
    // TSK-1151 : canaux de `PlaySoundFile` (Spoken joue ses voix sur Master ou Dialog).
    audio_state.volume_maitre = if tout { maitre } else { 0.0 };
    audio_state.volume_musique = if actif(&lues[2]) { volume(&lues[5]).unwrap_or(0.4) } else { 0.0 };
    audio_state.volume_ambiance = volume(&lues[6]).unwrap_or(0.6);
    audio_state.volume_dialogue = volume(&lues[7]).unwrap_or(1.0);
    info!(
        "TSK-700: son -> effets {:.2}, musique {:.2} (tout={} sfx={} musique={} maitre={} sfxvol={} musvol={})",
        audio_state.sfx_volume, playlist.volume, lues[0], lues[1], lues[2], lues[3], lues[4], lues[5]
    );
    *derniere = Some(lues);
}

/// Système principal de consommation des événements sonores et lecture audio Bevy.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sound_event_listener_system(
    mut commands: Commands,
    mut events: MessageReader<SoundEvent>,
    mut audio_state: ResMut<AudioSystemState>,
    mut audio_sources: ResMut<Assets<AudioSource>>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    visuels: Option<Res<crate::spell_sounds::SonsDesSorts>>,
    melee: Option<Res<crate::melee_sounds::SonsDeMelee>>,
    stats: Option<Res<crate::net_entities::PlayerStats>>,
    noms: Option<Res<crate::net_entities::NameCache>>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    ambiance: Option<Res<crate::ambiance_sonore::TablesDAmbiance>>,
    voies: Query<(), With<VoixDEffet>>,
    mut sources_filtrees: ResMut<Assets<SourceFiltree>>,
    voix_de_fichier: Query<(Entity, &VoixDeFichier)>,
) {
    let mpq = m2_cache.as_ref().and_then(|c| c.mpq_set.clone());
    let sfx_volume = audio_state.sfx_volume * audio_state.attenuation;
    // TSK-984 lot A : au-dela de `Sound_NumChannels` voies en cours, les nouveaux effets sont ignores.
    let mut voies_en_cours = voies.iter().count();
    let voies_max = audio_state.voies_max;

    let mut play = |commands: &mut Commands,
                audio_state: &mut AudioSystemState,
                audio_sources: &mut Assets<AudioSource>,
                candidates: &[String],
                volume_mul: f32| {
        // TSK-732 : ces deux sorties etaient muettes ; un son qui ne part pas
        // doit dire a quelle frontiere il s'arrete.
        let Some(mpq) = mpq.as_deref() else {
            warn!("[sons] lecture impossible : MpqSet absent (candidats {candidates:?})");
            return;
        };
        let Some(bytes) = audio_state.load_sfx(mpq, candidates) else {
            if audio_state.manquants.insert(candidates.join("|")) {
                warn!("[sons] fichier absent ou illisible dans les MPQ : {candidates:?} (son de patch absent du client ?)");
            }
            return;
        };
        if voies_en_cours >= voies_max {
            debug!("[sons] {voies_max} voies occupees : effet ignore ({candidates:?})");
            return;
        }
        voies_en_cours += 1;
        debug!("[sons] lecture : {} octets, volume {:.2} x {volume_mul:.2}", bytes.len(), sfx_volume);
        let reglages = PlaybackSettings::DESPAWN.with_volume(Volume::Linear(sfx_volume * volume_mul));
        // TSK-984 suite : sous l'eau (`attenuation` < 1), l'effet passe par le filtre passe-bas.
        if audio_state.attenuation < 0.999 {
            let handle = sources_filtrees.add(SourceFiltree { bytes, coupure_hz: COUPURE_SOUS_L_EAU_HZ });
            commands.spawn((AudioPlayer(handle), reglages, VoixDEffet));
        } else {
            let handle = audio_sources.add(AudioSource { bytes });
            commands.spawn((AudioPlayer(handle), reglages, VoixDEffet));
        }
    };

    // Un `PlaySoundFile` suivi de `StopSound` dans la meme trame (sonde d'existence de Spoken) :
    // l'entite de la voix n'existe pas encore quand l'arret la cherche ; elle ne part pas.
    let lot: Vec<&SoundEvent> = events.read().collect();
    let arretees: std::collections::HashSet<u32> = lot.iter().filter_map(|e| match e { SoundEvent::ArretFichier { poignee, .. } => Some(*poignee), _ => None }).collect();
    for event in lot {
        match event {
            SoundEvent::Pas { entree, variante } | SoundEvent::PasDistant { entree, variante, .. } => {
                let Some(e) = audio_state.sound_entries.get(entree) else { continue };
                if e.file_paths.is_empty() {
                    continue;
                }
                let (mut candidates, vol) = (e.file_paths.clone(), e.volume);
                let n = candidates.len();
                candidates.rotate_left(variante % n);
                let attenuation = if let SoundEvent::PasDistant { volume, .. } = event { *volume } else { 1.0 };
                play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol * attenuation);
            }
            SoundEvent::SpellCast { spell_id } | SoundEvent::SpellGo { spell_id } | SoundEvent::SpellImpact { spell_id } => {
                // TSK-730 : les sons viennent du visuel du sort (SpellVisual et ses
                // kits) ; un sort qui n'en a pas reste silencieux, comme le client.
                let Some(sons) = visuels
                    .as_ref()
                    .zip(icones.as_ref())
                    .and_then(|(v, i)| v.du_visuel(i.visuel_du_sort(*spell_id)?))
                else {
                    debug!("[sons] sort {spell_id} {event:?} : pas de son (tables absentes ou visuel sans son)");
                    continue;
                };
                let choix: &[u32] = match event {
                    SoundEvent::SpellCast { .. } => &[sons.precast],
                    SoundEvent::SpellGo { .. } => &[sons.lancement, sons.missile],
                    _ => &[sons.impact],
                };
                for &id in choix.iter().filter(|&&id| id != 0) {
                    debug!("[sons] sort {spell_id} {event:?} -> entree {id} ({})", audio_state.sound_entries.get(&id).map_or("aucune", |e| e.name.as_str()));
                    if let Some((candidates, vol)) = audio_state.entree(id) {
                        play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol);
                    }
                }
            }
            SoundEvent::Melee { joueur, coup_porte, crit } => {
                let Some(melee) = melee.as_ref() else { continue };
                // TSK-730 : l'arme du joueur (main droite, emplacement 15) donne sa
                // sous-classe ; un attaquant dont on ne connait pas l'arme frappe a
                // mains nues, seule reference sans invention.
                let sous_classe = if *joueur {
                    stats
                        .as_ref()
                        .and_then(|s| s.equipped_items[15])
                        .and_then(|guid| noms.as_ref()?.item_guid_to_entry.get(&guid).copied())
                        .and_then(|entree| noms.as_ref()?.items.get(&entree))
                        .filter(|i| i.class == crate::melee_sounds::CLASSE_ARME)
                        .map_or(crate::melee_sounds::SOUS_CLASSE_POING, |i| i.subclass)
                } else {
                    crate::melee_sounds::SOUS_CLASSE_POING
                };
                let choix = [melee.swing(sous_classe, *crit), coup_porte.then(|| melee.impact(sous_classe, *crit)).flatten()];
                for id in choix.into_iter().flatten() {
                    debug!("[sons] melee (joueur {joueur}, arme {sous_classe}, coup porte {coup_porte}, crit {crit}) -> entree {id} ({})", audio_state.sound_entries.get(&id).map_or("aucune", |e| e.name.as_str()));
                    if let Some((candidates, vol)) = audio_state.entree(id) {
                        play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol);
                    }
                }
            }
            // TSK-730 : le message du journal est ecrit par l'appelant (net_entities) ; ici, le son seul.
            SoundEvent::LevelUp | SoundEvent::QuestComplete | SoundEvent::UiClick | SoundEvent::Nom { .. } => {
                let (nom, mul) = match event {
                    SoundEvent::LevelUp => (SON_NIVEAU, 1.0),
                    SoundEvent::QuestComplete => (SON_QUETE_TERMINEE, 1.0),
                    SoundEvent::UiClick => (SON_BOUTON, 1.0),
                    SoundEvent::Nom { nom } => (nom.as_str(), 1.0),
                    _ => unreachable!(),
                };
                match audio_state.resolve_ui_sound(nom) {
                    Some((candidates, vol)) => play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol * mul),
                    None => {
                        if audio_state.manquants.insert(format!("nom:{nom}")) {
                            debug!("[sons] PlaySound({nom}) : aucune entree de ce nom dans SoundEntries.dbc");
                        }
                    }
                }
            }
            // TSK-1151 : fichier d'addon (disque) ou du jeu (MPQ), sur le volume de son canal ; ne compte
            // pas contre les voies d'effets (une voix de dialogue ne doit pas etre ignoree).
            SoundEvent::Fichier { poignee, chemin, disque, canal } => {
                if arretees.contains(poignee) {
                    debug!("[sons] PlaySoundFile {poignee} arrete dans la meme trame : {chemin}");
                    continue;
                }
                let octets: Option<Arc<[u8]>> = match disque {
                    Some(p) => quest3d_plateforme::fs::read(p).ok().filter(|o| is_audio_decodable(o)).map(Arc::from),
                    None => mpq.as_deref().and_then(|m| audio_state.load_sfx(m, std::slice::from_ref(chemin))),
                };
                let Some(bytes) = octets else {
                    if audio_state.manquants.insert(chemin.clone()) {
                        warn!("[sons] PlaySoundFile : {chemin} introuvable ou illisible");
                    }
                    continue;
                };
                let volume = volume_du_canal(&audio_state, canal);
                info!("[sons] PlaySoundFile {poignee} : {chemin} ({} octets, canal {canal}, volume {volume:.2})", bytes.len());
                let handle = audio_sources.add(AudioSource { bytes });
                commands.spawn((AudioPlayer(handle), PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)), VoixDeFichier { poignee: *poignee, volume }));
            }
            SoundEvent::ArretFichier { poignee, fondu_ms } => {
                for (e, v) in &voix_de_fichier {
                    if v.poignee != *poignee {
                        continue;
                    }
                    match fondu_ms {
                        Some(ms) => {
                            let s = *ms as f32 / 1000.0;
                            commands.entity(e).try_insert(FonduDeVoix { reste_s: s, total_s: s });
                        }
                        None => commands.entity(e).despawn(),
                    }
                }
            }
            SoundEvent::EntreeAttenuee { id, volume } => {
                if let Some((candidates, vol)) = audio_state.entree(*id) {
                    play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol * volume.clamp(0.0, 1.0));
                }
            }
            SoundEvent::Entree { id } => match audio_state.entree(*id) {
                Some((candidates, vol)) if !candidates.is_empty() => {
                    play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol);
                }
                _ => warn!("[sons] entree {id} demandee par le serveur : absente de SoundEntries.dbc ou sans fichier"),
            },
            SoundEvent::Voix { display_id, voix } => {
                let Some(id) = ambiance.as_ref().and_then(|t| t.voix(*display_id, *voix)) else {
                    debug!("[sons] apparence {display_id} : pas de voix {voix:?}");
                    continue;
                };
                if let Some((candidates, vol)) = audio_state.entree(id) {
                    play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol);
                }
            }
            SoundEvent::Emote { emote, race, sexe } => {
                let Some(id) = ambiance.as_ref().and_then(|t| t.son_d_emote(*emote, *race, *sexe)) else { continue };
                if let Some((candidates, vol)) = audio_state.entree(id) {
                    play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol);
                }
            }
            SoundEvent::Weather { sound_id } => {
                let weather_info = audio_state.sound_entries.get(sound_id).map(|e| (e.file_paths.clone(), e.volume));
                if let Some((candidates, vol)) = weather_info {
                    if !candidates.is_empty() {
                        play(&mut commands, &mut audio_state, &mut audio_sources, &candidates, vol);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1151 : volume de chaque canal de `PlaySoundFile`, coupure generale comprise.
    #[test]
    fn tsk1151_volume_du_canal() {
        let mut e = AudioSystemState { sfx_volume: 0.5, volume_maitre: 0.8, volume_musique: 0.25, volume_ambiance: 0.5, volume_dialogue: 1.0, ..Default::default() };
        assert_eq!(volume_du_canal(&e, "Master"), 0.8);
        assert_eq!(volume_du_canal(&e, "Dialog"), 0.8);
        assert_eq!(volume_du_canal(&e, "Music"), 0.2);
        assert_eq!(volume_du_canal(&e, "Ambience"), 0.4);
        assert_eq!(volume_du_canal(&e, "SFX"), 0.5);
        assert_eq!(volume_du_canal(&e, "inconnu"), 0.5, "canal inconnu : effets, comme le client");
        e.volume_maitre = 0.0;
        assert_eq!(volume_du_canal(&e, "Dialog"), 0.0, "son coupe");
    }

    /// TSK-1174 : sonde d'existence de Spoken (`PlaySoundFile` puis `StopSound` dans la meme trame) :
    /// la voix ne doit pas partir ; une autre poignee du meme lot, si.
    #[test]
    fn tsk1174_un_fichier_arrete_dans_la_meme_trame_ne_part_pas() {
        // WAV PCM 16 bits mono 8 kHz, 64 echantillons nuls.
        let mut wav = Vec::new();
        let donnees = 128u32;
        for p in [&b"RIFF"[..], &(36 + donnees).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &8000u32.to_le_bytes(), &16000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &donnees.to_le_bytes()] {
            wav.extend_from_slice(p);
        }
        wav.resize(wav.len() + donnees as usize, 0);
        assert!(is_audio_decodable(&wav));
        let f = quest3d_plateforme::env::temp_dir().join(format!("tsk1174_{}.wav", std::process::id()));
        quest3d_plateforme::fs::write(&f, &wav).unwrap();
        let mut app = App::new();
        app.add_plugins(bevy::asset::AssetPlugin::default())
            .init_asset::<AudioSource>()
            .init_asset::<SourceFiltree>()
            .add_message::<SoundEvent>()
            .insert_resource(AudioSystemState::default())
            .init_resource::<crate::net_entities::CombatLog>()
            .add_systems(Update, sound_event_listener_system);
        let fichier = |poignee| SoundEvent::Fichier { poignee, chemin: "voix.wav".into(), disque: Some(f.clone()), canal: "Master".into() };
        app.world_mut().write_message(fichier(1));
        app.world_mut().write_message(SoundEvent::ArretFichier { poignee: 1, fondu_ms: None });
        app.world_mut().write_message(fichier(2));
        app.update();
        let poignees: Vec<u32> = app.world_mut().query::<&VoixDeFichier>().iter(app.world()).map(|v| v.poignee).collect();
        assert_eq!(poignees, vec![2]);
    }

    /// TSK-1151 : une voix de Spoken (Ogg Vorbis) se decode. `QUEST3D_SPOKEN_OGG=<fichier .ogg>`.
    #[test]
    #[ignore = "demande QUEST3D_SPOKEN_OGG"]
    fn tsk1151_une_voix_de_spoken_se_decode() {
        let Some(f) = quest3d_plateforme::env::var_os("QUEST3D_SPOKEN_OGG") else { return };
        let o = quest3d_plateforme::fs::read(f).unwrap();
        assert!(o.starts_with(b"OggS"));
        assert!(is_audio_decodable(&o));
    }

    #[test]
    fn test_is_audio_decodable_rejects_empty_and_garbage() {
        assert!(!is_audio_decodable(&[]));
        assert!(!is_audio_decodable(&[0u8; 8]));
        assert!(!is_audio_decodable(b"NOT_A_VALID_AUDIO_HEADER_TEST"));
    }

    #[test]
    fn test_real_sound_entries_dbc_if_available() {
        let Some(client_dir) = crate::world_source::resolve_mpq_client_dir() else {
            return;
        };
        let mut extra_dirs = Vec::new();
        for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
            let loc_dir = client_dir.join(loc);
            if loc_dir.existe() && loc_dir.est_dossier() {
                extra_dirs.push(loc_dir);
            }
        }
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&client_dir, &extra_dirs) else {
            return;
        };
        if let Some(dbc_bytes) = mpq.read(r"DBFilesClient\SoundEntries.dbc") {
            let mut state = AudioSystemState::default();
            state.load_from_mpq(&dbc_bytes);
            assert!(state.sound_entries.len() > 100);

            // TSK-730 : entrées de pas du client (herbe 562, terre 560, pierre 564, neige 563).
            for id in [562u32, 560, 564, 563] {
                let paths = state.sound_entries.get(&id).map(|e| e.file_paths.clone()).unwrap_or_default();
                let loaded = state.load_sfx(&mpq, &paths);
                assert!(loaded.is_some(), "L'entrée de pas {id} doit pouvoir être chargée depuis les MPQ");
                let bytes = loaded.unwrap();
                assert!(is_audio_decodable(&bytes), "Le décodeur audio rodio doit pouvoir décoder les WAV");
            }
        }
    }

    fn entree_test(id: u32, nom: &str, f: &[&str]) -> SoundEntryInfo {
        SoundEntryInfo { id, name: nom.into(), file_paths: f.iter().map(|x| x.to_string()).collect(), volume: 0.5 }
    }

    /// TSK-1411 : `DirectoryBase` termine par un separateur ne double plus le separateur.
    #[test]
    fn tsk1411_chemin_sans_separateur_double() {
        assert_eq!(chemin_de_son(r"Sound\Spells", r"\FireWardTarget.wav"), r"Sound\Spells\FireWardTarget.wav");
        assert_eq!(chemin_de_son(r"Sound\Spells", "a.wav"), r"Sound\Spells\a.wav");
        assert_eq!(chemin_de_son("", r"Sound\\x.wav"), r"Sound\x.wav");
    }

    /// TSK-1411 : une entree sans fichier reprend l'origine (meme id, sinon meme nom) ; une entree
    /// dont un fichier existe, ou sans equivalent present, ne change pas (aucun son invente).
    #[test]
    fn tsk1411_repli_par_id_puis_par_nom() {
        let mut e = AudioSystemState::default();
        for x in [
            entree_test(1, "A", &["neuf/a.ogg"]),
            entree_test(2, "Loup", &["neuf/loup.ogg"]),
            entree_test(3, "C", &["vieux/c.wav"]),
            entree_test(4, "Rien", &["neuf/rien.ogg"]),
        ] {
            e.sound_entries.insert(x.id, x);
        }
        let origine = [entree_test(1, "A", &["vieux/a.wav"]), entree_test(9, "loup", &["vieux/loup.wav"]), entree_test(4, "Rien", &["vieux/absent.wav"])];
        let existe = |f: &str| f.starts_with("vieux/") && f != "vieux/absent.wav";
        assert_eq!(e.appliquer_repli(&origine, existe), (1, 1));
        assert_eq!(e.sound_entries[&1].file_paths, vec!["vieux/a.wav"]);
        assert_eq!(e.sound_entries[&2].file_paths, vec!["vieux/loup.wav"], "meme nom, casse indifferente");
        assert_eq!(e.sound_entries[&3].file_paths, vec!["vieux/c.wav"], "fichier present : inchange");
        assert_eq!(e.sound_entries[&4].file_paths, vec!["neuf/rien.ogg"], "origine sans fichier : reste muette");
    }

    /// TSK-1411 C01 : sur le client, les entrees sans fichier (788 mesurees sur le client HD, servies
    /// par patch-4.mpq) diminuent apres le repli, et Colere / Eclat lunaire ont leurs fichiers.
    #[test]
    fn tsk1411_le_repli_reduit_les_entrees_sans_fichier() {
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let extras: Vec<_> = ["enUS", "frFR", "deDE", "esES", "ruRU"].iter().map(|l| dir.join(l)).filter(|d| d.est_dossier()).collect();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &extras) else { return };
        let Some(dbc) = mpq.read(r"DBFilesClient\SoundEntries.dbc") else { return };
        let mut e = AudioSystemState::default();
        e.load_from_mpq(&dbc);
        let (sans, par_id, par_nom) = e.completer_par_l_origine(&mpq);
        let reste = e.sound_entries.values().filter(|x| !x.file_paths.is_empty() && !x.file_paths.iter().any(|f| mpq.has_file(f))).count();
        eprintln!("TSK-1411 : {sans} entrees sans fichier, {par_id} reprises par id, {par_nom} par nom, {reste} restent muettes");
        assert_eq!(reste, sans - par_id - par_nom);
        if sans > 0 {
            assert!(par_id + par_nom > 0, "la table d'origine doit reprendre des entrees");
        }
        for nom in ["solarwrath_cast", "moonfire_impact"] {
            if let Some(x) = e.get_sound_entry_by_name(nom) {
                eprintln!("{nom} : {:?} present {}", x.file_paths.first(), x.file_paths.iter().any(|f| mpq.has_file(f)));
            }
        }
    }

    /// TSK-730 : `PlaySound` par le nom de la table ou par son numero ; nom inconnu : rien.
    #[test]
    fn tsk730_playsound_lit_la_table_par_nom_ou_numero() {
        let mut e = AudioSystemState::default();
        e.sound_entries.insert(850, entree_test(850, "igMainMenuOpen", &[r"Sound\Interface\uEscapeScreenOpen.wav"]));
        e.sound_entries_by_name.insert("igmainmenuopen".into(), 850);
        assert_eq!(e.resolve_ui_sound("IGMAINMENUOPEN").map(|r| r.0), Some(vec![r"Sound\Interface\uEscapeScreenOpen.wav".to_string()]));
        assert_eq!(e.resolve_ui_sound("850").map(|r| r.1), Some(0.5));
        assert!(e.resolve_ui_sound("igMainMenuClose").is_none(), "pas de nom devine ni de fichier de repli");
        // Sur le client : les noms du moteur existent et portent un fichier present.
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let extras: Vec<_> = ["enUS", "frFR", "deDE", "esES", "ruRU"].iter().map(|l| dir.join(l)).filter(|d| d.est_dossier()).collect();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &extras) else { return };
        let Some(dbc) = mpq.read(r"DBFilesClient\SoundEntries.dbc") else { return };
        let mut r = AudioSystemState::default();
        r.load_from_mpq(&dbc);
        for nom in [SON_NIVEAU, SON_QUETE_TERMINEE, SON_BOUTON, "igMainMenuOpen", "igQuestListComplete", "CharacterSplashSoundMedium"] {
            let (f, _) = r.resolve_ui_sound(nom).unwrap_or_else(|| panic!("{nom} absent de SoundEntries"));
            assert!(f.iter().any(|x| mpq.has_file(x)), "{nom} : aucun fichier present ({f:?})");
        }
    }
}
