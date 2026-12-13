//! TSK-984 lot A : ce que le client d'origine joue sans qu'aucun serveur ne le demande.
//!
//! - **Ambiances de zone** (`AreaTable.AmbienceID` -> `SoundAmbience.dbc`, jour et nuit) en boucle,
//!   fondu entre deux zones, remplacees sous l'eau par l'ambiance sous-marine ; **musique d'intro**
//!   (`AreaTable.IntroSound` -> `ZoneIntroMusic.dbc`) jouee une fois a l'entree, pas plus souvent
//!   que son delai minimal.
//! - **Voix des creatures** (`CreatureDisplayInfo.SoundID` -> `CreatureSoundData.dbc` : agression,
//!   blessure, mort ; `CreatureDisplayInfo.NPCSoundID` -> `NPCSounds.dbc` : salut, au revoir a
//!   l'ouverture et a la fermeture d'un dialogue) et **sons d'emote** (`EmotesTextSound.dbc` par
//!   race et sexe).
//! - **Emetteurs du monde** (`SoundEmitters.dbc`) : boucles placees sur la carte, attenuees par la
//!   distance, demarrees et arretees selon la position du joueur.
//! - **Melangeur** : `Sound_NumChannels` borne les voies d'effets simultanees,
//!   `Sound_AmbienceVolume` / `Sound_EnableAmbience` pilotent les ambiances, les effets sont
//!   attenues sous l'eau (pas de filtre passe-bas : la lecture Bevy n'a pas de DSP).
//!
//! Dispositions 3.3.5a (colonnes mesurees sur le client) :
//! `SoundAmbience` 0 id, 1 jour, 2 nuit ; `ZoneIntroMusic` 0 id, 1 nom, 2 son, 3 priorite,
//! 4 delai minimal (minutes) ; `AreaTable` 7 `AmbienceID`, 9 `IntroSound` ; `CreatureDisplayInfo`
//! 2 `SoundID`, 12 `NPCSoundID` ; `CreatureSoundData` 3 blessure, 6 mort, 10 agression ;
//! `NPCSounds` 1 salut, 2 au revoir, 3 agace, 4 acquiescement ; `EmotesTextSound` 1 emote,
//! 2 race, 3 sexe, 4 son ; `SoundEmitters` 1..3 position, 7 son, 8 carte, 9 nom.

use std::collections::{HashMap, HashSet};

use bevy::audio::{AudioPlayer, AudioSink, AudioSinkPlayback, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

use crate::sound_system::{AudioSystemState, SoundEvent};

/// Rayon d'audition d'un emetteur du monde, en yards.
pub const PORTEE_D_EMETTEUR: f32 = 40.0;
/// Duree du fondu entre deux ambiances, en secondes.
const FONDU_S: f32 = 2.0;
/// Attenuation des effets quand la camera est sous l'eau.
pub const ATTENUATION_SOUS_L_EAU: f32 = 0.45;
const AREA_AMBIENCE_FIELD: usize = 7;
const AREA_INTRO_FIELD: usize = 9;
const AREA_PARENT_FIELD: usize = 2;

/// Phase d'une voix de creature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VoixDeCreature {
    Agression,
    Blessure,
    Mort,
    Salut,
    AuRevoir,
}

/// Tables d'ambiance et de voix lues une fois dans les DBC du client.
#[derive(Resource, Default)]
pub struct TablesDAmbiance {
    area_parent: HashMap<u32, u32>,
    /// zone -> `SoundAmbience` id ; `SoundAmbience` -> (jour, nuit) en `SoundEntries`.
    area_ambience: HashMap<u32, u32>,
    ambiances: HashMap<u32, (u32, u32)>,
    /// zone -> `ZoneIntroMusic` id ; intro -> (son, delai minimal en secondes).
    area_intro: HashMap<u32, u32>,
    intros: HashMap<u32, (u32, f32)>,
    /// `CreatureDisplayInfo` -> (`CreatureSoundData`, `NPCSounds`).
    apparences: HashMap<u32, (u32, u32)>,
    /// `CreatureSoundData` -> (blessure, mort, agression).
    cris: HashMap<u32, (u32, u32, u32)>,
    /// `NPCSounds` -> (salut, au revoir).
    voix: HashMap<u32, (u32, u32)>,
    /// (emote, race, sexe) -> son ; race 0 ou sexe 0 valent pour tous.
    emotes: HashMap<(u32, u32, u32), u32>,
    /// Emetteurs par carte : (position mangos x, y, z, son, nom).
    emetteurs: HashMap<u32, Vec<(Vec3, u32, String)>>,
}

impl TablesDAmbiance {
    pub fn load(mpq: &MpqSet) -> Self {
        let lire = |nom: &str| -> Option<DbcTable> {
            let t = DbcTable::parse(&mpq.read(&format!(r"DBFilesClient\{nom}.dbc"))?).ok();
            if t.is_none() {
                warn!("[ambiance] {nom}.dbc illisible");
            }
            t
        };
        let mut t = Self::default();
        if let Some(a) = lire("AreaTable") {
            for r in (0..a.record_count).filter_map(|i| a.get_row_by_index(i)) {
                let id = r.get_u32(0);
                t.area_parent.insert(id, r.get_u32(AREA_PARENT_FIELD));
                if a.field_count > AREA_INTRO_FIELD {
                    t.area_ambience.insert(id, r.get_u32(AREA_AMBIENCE_FIELD));
                    t.area_intro.insert(id, r.get_u32(AREA_INTRO_FIELD));
                }
            }
        }
        if let Some(s) = lire("SoundAmbience") {
            for r in (0..s.record_count).filter_map(|i| s.get_row_by_index(i)) {
                t.ambiances.insert(r.get_u32(0), (r.get_u32(1), r.get_u32(2)));
            }
        }
        if let Some(z) = lire("ZoneIntroMusic") {
            for r in (0..z.record_count).filter_map(|i| z.get_row_by_index(i)) {
                t.intros.insert(r.get_u32(0), (r.get_u32(2), r.get_u32(4) as f32 * 60.0));
            }
        }
        // `CreatureDisplayInfo.SoundID` (2) vaut souvent 0 : le son vient alors du modele,
        // `CreatureModelData.SoundID` (3) via `ModelID` (1) -- mesure sur le loup (display 100).
        let sons_de_modele: HashMap<u32, u32> = lire("CreatureModelData")
            .map(|m| (0..m.record_count).filter_map(|i| m.get_row_by_index(i)).map(|r| (r.get_u32(0), r.get_u32(3))).collect())
            .unwrap_or_default();
        if let Some(d) = lire("CreatureDisplayInfo") {
            for r in (0..d.record_count).filter_map(|i| d.get_row_by_index(i)) {
                let mut son = r.get_u32(2);
                if son == 0 {
                    son = sons_de_modele.get(&r.get_u32(1)).copied().unwrap_or(0);
                }
                t.apparences.insert(r.get_u32(0), (son, if d.field_count > 12 { r.get_u32(12) } else { 0 }));
            }
        }
        if let Some(c) = lire("CreatureSoundData") {
            for r in (0..c.record_count).filter_map(|i| c.get_row_by_index(i)) {
                t.cris.insert(r.get_u32(0), (r.get_u32(3), r.get_u32(6), r.get_u32(10)));
            }
        }
        if let Some(n) = lire("NPCSounds") {
            for r in (0..n.record_count).filter_map(|i| n.get_row_by_index(i)) {
                t.voix.insert(r.get_u32(0), (r.get_u32(1), r.get_u32(2)));
            }
        }
        if let Some(e) = lire("EmotesTextSound") {
            for r in (0..e.record_count).filter_map(|i| e.get_row_by_index(i)) {
                t.emotes.insert((r.get_u32(1), r.get_u32(2), r.get_u32(3)), r.get_u32(4));
            }
        }
        if let Some(e) = lire("SoundEmitters") {
            for r in (0..e.record_count).filter_map(|i| e.get_row_by_index(i)) {
                let son = r.get_u32(7);
                if son != 0 {
                    t.emetteurs
                        .entry(r.get_u32(8))
                        .or_default()
                        .push((Vec3::new(r.get_f32(1), r.get_f32(2), r.get_f32(3)), son, r.get_string(9).to_string()));
                }
            }
        }
        info!(
            "[ambiance] {} ambiances, {} intros, {} apparences, {} cris, {} voix, {} sons d'emote, {} emetteurs",
            t.ambiances.len(),
            t.intros.len(),
            t.apparences.len(),
            t.cris.len(),
            t.voix.len(),
            t.emotes.len(),
            t.emetteurs.values().map(Vec::len).sum::<usize>()
        );
        t
    }

    /// Remonte les zones parentes jusqu'a une valeur non nulle dans `table`.
    fn en_remontant(&self, area_id: u32, table: &HashMap<u32, u32>) -> Option<u32> {
        let mut courante = area_id;
        for _ in 0..16 {
            match table.get(&courante) {
                Some(&v) if v != 0 => return Some(v),
                _ => {}
            }
            match self.area_parent.get(&courante) {
                Some(&p) if p != 0 && p != courante => courante = p,
                _ => break,
            }
        }
        None
    }

    /// L'entree `SoundEntries` de l'ambiance d'une zone, de jour ou de nuit (repli sur l'autre).
    pub fn ambiance(&self, area_id: u32, nuit: bool) -> Option<u32> {
        let (jour, nuit_id) = *self.ambiances.get(&self.en_remontant(area_id, &self.area_ambience)?)?;
        let choix = if nuit { [nuit_id, jour] } else { [jour, nuit_id] };
        choix.into_iter().find(|&id| id != 0)
    }

    /// La musique d'intro d'une zone : (identifiant d'intro, son, delai minimal en secondes).
    pub fn intro(&self, area_id: u32) -> Option<(u32, u32, f32)> {
        let id = self.en_remontant(area_id, &self.area_intro)?;
        let (son, delai) = *self.intros.get(&id)?;
        (son != 0).then_some((id, son, delai))
    }

    /// Le son d'une voix de creature pour une apparence.
    pub fn voix(&self, display_id: u32, voix: VoixDeCreature) -> Option<u32> {
        let (cris, pnj) = *self.apparences.get(&display_id)?;
        let son = match voix {
            VoixDeCreature::Blessure => self.cris.get(&cris)?.0,
            VoixDeCreature::Mort => self.cris.get(&cris)?.1,
            VoixDeCreature::Agression => self.cris.get(&cris)?.2,
            VoixDeCreature::Salut => self.voix.get(&pnj)?.0,
            VoixDeCreature::AuRevoir => self.voix.get(&pnj)?.1,
        };
        (son != 0).then_some(son)
    }

    /// Le son d'une emote textuelle pour une race et un sexe (1 homme, 2 femme ; 0 = tous).
    pub fn son_d_emote(&self, emote: u32, race: u32, sexe: u32) -> Option<u32> {
        [(emote, race, sexe), (emote, race, 0), (emote, 0, sexe), (emote, 0, 0)]
            .into_iter()
            .find_map(|cle| self.emotes.get(&cle).copied().filter(|&s| s != 0))
    }

    /// Les emetteurs d'une carte a portee d'une position (indice, distance).
    pub fn emetteurs_autour(&self, carte: u32, position: Vec3) -> Vec<(usize, f32)> {
        self.emetteurs
            .get(&carte)
            .map(|liste| {
                liste
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (p, _, _))| {
                        let d = p.distance(position);
                        (d <= PORTEE_D_EMETTEUR).then_some((i, d))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn emetteur(&self, carte: u32, indice: usize) -> Option<&(Vec3, u32, String)> {
        self.emetteurs.get(&carte)?.get(indice)
    }

    #[cfg(test)]
    fn de_test() -> Self {
        let mut t = Self::default();
        t.area_parent.insert(34, 12);
        t.area_ambience.insert(12, 5);
        t.ambiances.insert(5, (100, 101));
        t.area_intro.insert(12, 3);
        t.intros.insert(3, (200, 120.0));
        t.apparences.insert(50, (7, 9));
        t.cris.insert(7, (300, 301, 302));
        t.voix.insert(9, (400, 401));
        t.emotes.insert((1, 1, 1), 500);
        t.emotes.insert((1, 0, 0), 501);
        t.emetteurs.insert(0, vec![(Vec3::new(10.0, 0.0, 0.0), 600, "ruisseau".into()), (Vec3::new(500.0, 0.0, 0.0), 601, "loin".into())]);
        t
    }
}

/// Volume d'un emetteur ou d'un pas selon la distance : plein a 0, nul a la portee.
pub fn volume_par_distance(distance: f32, portee: f32) -> f32 {
    (1.0 - distance / portee).clamp(0.0, 1.0)
}

/// Vrai la nuit (avant 6 h ou a partir de 21 h), avec l'horloge du ciel.
pub fn est_la_nuit(secondes_du_jour: f32) -> bool {
    let heure = secondes_du_jour / 3600.0;
    !(6.0..21.0).contains(&heure)
}

/// Apparences des unites vues, pour retrouver leurs voix (guid -> `CreatureDisplayInfo`).
#[derive(Resource, Default)]
pub struct ApparencesDesUnites {
    pub guids: HashMap<u64, u32>,
    /// Le PNJ dont le dialogue est ouvert, pour son « au revoir ».
    pub dernier_pnj: Option<u32>,
}

/// Etat des boucles en cours : ambiance, intros deja jouees, emetteurs actifs.
#[derive(Resource, Default)]
pub struct EtatDesAmbiances {
    /// (entree, entite) de l'ambiance qui monte et de celle qui descend.
    courante: Option<(u32, Entity)>,
    sortante: Option<(Entity, f32)>,
    /// Derniere zone resolue et sa position de resolution.
    zone: Option<(u32, Vec3)>,
    /// Intro -> dernier declenchement (secondes du jeu).
    intros_jouees: HashMap<u32, f64>,
    /// Emetteurs actifs : indice -> entite.
    emetteurs: HashMap<usize, Entity>,
    /// Volume d'ambiance (CVars) et activation.
    pub volume: f32,
    pub active: bool,
    pub sous_l_eau: bool,
    /// Fichiers manquants deja signales, pour ne les journaliser qu'une fois.
    manquants: HashSet<u32>,
}

impl EtatDesAmbiances {
    pub fn nouveau() -> Self {
        Self { volume: 0.6, active: true, ..Default::default() }
    }
}

/// Marque une boucle d'ambiance ou d'emetteur (pas comptee dans les voies d'effets).
#[derive(Component)]
pub struct BoucleDAmbiance;

fn octets_de_l_entree(audio: &AudioSystemState, mpq: &MpqSet, id: u32, manquants: &mut HashSet<u32>) -> Option<(std::sync::Arc<[u8]>, f32)> {
    let (chemins, volume) = audio.entree(id)?;
    for chemin in &chemins {
        if let Some(octets) = mpq.read(chemin) {
            if crate::sound_system::is_audio_decodable(&octets) {
                return Some((std::sync::Arc::from(octets), volume));
            }
        }
    }
    if manquants.insert(id) {
        warn!("[ambiance] entree {id} : aucun fichier lisible parmi {chemins:?} (son de patch absent du client ?)");
    }
    None
}

/// Ambiance de zone jour / nuit / sous l'eau avec fondu, musique d'intro a l'entree.
#[allow(clippy::too_many_arguments)]
pub fn ambiance_de_zone_system(
    mut commands: Commands,
    time: Res<Time>,
    tables: Option<Res<TablesDAmbiance>>,
    mut audio: ResMut<AudioSystemState>,
    mut etat: ResMut<EtatDesAmbiances>,
    player_pos: Res<crate::net_shared::PlayerWorldPos>,
    spawn_config: Res<crate::menu::SpawnConfig>,
    data_sources: Res<crate::world_source::WorldDataSources>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    game_time: Res<crate::sky::GameTimeState>,
    volumes_d_eau: Option<Res<crate::water::WaterVolumes>>,
    camera_q: Query<&Transform, With<crate::split_screen::PrimaryCamera>>,
    mut audio_sources: ResMut<Assets<AudioSource>>,
    mut sinks: Query<&mut AudioSink, With<BoucleDAmbiance>>,
    mut sons: MessageWriter<SoundEvent>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("ambiance_de_zone_system");
    // Fondu de la boucle sortante, quoi qu'il arrive.
    if let Some((entite, restant)) = etat.sortante.take() {
        let restant = restant - time.delta_secs();
        if restant <= 0.0 {
            commands.entity(entite).try_despawn();
        } else {
            if let Ok(mut sink) = sinks.get_mut(entite) {
                sink.set_volume(Volume::Linear(etat.volume * restant / FONDU_S));
            }
            etat.sortante = Some((entite, restant));
        }
    }
    if data_sources.mode != crate::world_source::DataSource::Mpq {
        return;
    }
    let (Some(tables), Some(mpq), Some(pos)) = (tables, m2_cache.as_ref().and_then(|c| c.mpq_set.clone()), player_pos.0) else { return };
    // Sous l'eau : la camera sous une surface d'eau (meme regle que le ciel) ; les effets s'attenuent.
    etat.sous_l_eau = camera_q
        .iter()
        .next()
        .zip(volumes_d_eau.as_ref())
        .and_then(|(cam, v)| v.get_water_at(cam.translation).map(|h| h.water_y > cam.translation.y + 0.2))
        .unwrap_or(false);
    let attenuation = if etat.sous_l_eau { ATTENUATION_SOUS_L_EAU } else { 1.0 };
    if (audio.attenuation - attenuation).abs() > 1e-3 {
        audio.attenuation = attenuation;
    }
    // Zone courante, resolue au plus tous les 20 yards.
    let zone = match etat.zone {
        Some((zone, depuis)) if depuis.distance(pos) < 20.0 => zone,
        _ => {
            let Some(zone) = crate::zone_music::area_id_at(&mpq, spawn_config.continent, pos.x, pos.y) else { return };
            etat.zone = Some((zone, pos));
            zone
        }
    };
    let voulue = if !etat.active {
        None
    } else if etat.sous_l_eau {
        audio.get_sound_entry_by_name("underwaterambience").or_else(|| audio.get_sound_entry_by_name("amb_underwater")).map(|e| e.id)
    } else {
        tables.ambiance(zone, est_la_nuit(game_time.time_of_day_secs))
    };
    if etat.courante.map(|(id, _)| id) != voulue {
        if let Some((_, entite)) = etat.courante.take() {
            if let Some((ancienne, _)) = etat.sortante.take() {
                commands.entity(ancienne).try_despawn();
            }
            etat.sortante = Some((entite, FONDU_S));
        }
        if let Some(id) = voulue {
            let mut manquants = std::mem::take(&mut etat.manquants);
            let lu = octets_de_l_entree(&audio, &mpq, id, &mut manquants);
            etat.manquants = manquants;
            if let Some((octets, volume)) = lu {
                let handle = audio_sources.add(AudioSource { bytes: octets });
                let entite = commands
                    .spawn((AudioPlayer(handle), PlaybackSettings::LOOP.with_volume(Volume::Linear(etat.volume * volume)), BoucleDAmbiance))
                    .id();
                info!("[ambiance] zone {zone} : entree {id} ({}){}", audio.sound_entries.get(&id).map_or("?", |e| e.name.as_str()), if etat.sous_l_eau { " sous l'eau" } else { "" });
                etat.courante = Some((id, entite));
            }
        }
    } else if let Some((id, entite)) = etat.courante {
        if let Ok(mut sink) = sinks.get_mut(entite) {
            let volume = audio.sound_entries.get(&id).map_or(1.0, |e| e.volume);
            sink.set_volume(Volume::Linear(etat.volume * volume));
        }
    }
    // Musique d'intro de la zone, une fois par delai minimal.
    if etat.active {
        if let Some((intro, son, delai)) = tables.intro(zone) {
            let maintenant = time.elapsed_secs_f64();
            let rejouable = etat.intros_jouees.get(&intro).is_none_or(|&t| maintenant - t >= f64::from(delai.max(30.0)));
            if rejouable {
                etat.intros_jouees.insert(intro, maintenant);
                info!("[ambiance] intro de zone {zone} : entree {son}");
                sons.write(SoundEvent::Entree { id: son });
            }
        }
    }
}

/// Emetteurs du monde (`SoundEmitters.dbc`) : boucles a portee du joueur, attenuees par la distance.
#[allow(clippy::too_many_arguments)]
pub fn emetteurs_du_monde_system(
    mut commands: Commands,
    time: Res<Time>,
    tables: Option<Res<TablesDAmbiance>>,
    audio: Res<AudioSystemState>,
    mut etat: ResMut<EtatDesAmbiances>,
    player_pos: Res<crate::net_shared::PlayerWorldPos>,
    status: Res<crate::net_shared::WorldStatusRes>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    mut audio_sources: ResMut<Assets<AudioSource>>,
    mut sinks: Query<&mut AudioSink, With<BoucleDAmbiance>>,
    mut prochain: Local<f32>,
) {
    if time.elapsed_secs() < *prochain {
        return;
    }
    *prochain = time.elapsed_secs() + 0.5;
    let (Some(tables), Some(mpq), Some(pos)) = (tables, m2_cache.as_ref().and_then(|c| c.mpq_set.clone()), player_pos.0) else { return };
    let crate::net_shared::WorldStatus::InWorld { map_id, .. } = status.0 else { return };
    let carte = map_id;
    let autour: HashMap<usize, f32> = if etat.active { tables.emetteurs_autour(carte, pos).into_iter().collect() } else { HashMap::new() };
    // Arret des emetteurs sortis de portee.
    let sortis: Vec<usize> = etat.emetteurs.keys().filter(|i| !autour.contains_key(i)).copied().collect();
    for i in sortis {
        if let Some(entite) = etat.emetteurs.remove(&i) {
            commands.entity(entite).try_despawn();
        }
    }
    for (i, distance) in autour {
        let volume = volume_par_distance(distance, PORTEE_D_EMETTEUR) * etat.volume;
        match etat.emetteurs.get(&i) {
            Some(&entite) => {
                if let Ok(mut sink) = sinks.get_mut(entite) {
                    sink.set_volume(Volume::Linear(volume));
                }
            }
            None => {
                let Some((_, son, nom)) = tables.emetteur(carte, i) else { continue };
                let mut manquants = std::mem::take(&mut etat.manquants);
                let lu = octets_de_l_entree(&audio, &mpq, *son, &mut manquants);
                etat.manquants = manquants;
                if let Some((octets, v)) = lu {
                    let handle = audio_sources.add(AudioSource { bytes: octets });
                    let entite = commands.spawn((AudioPlayer(handle), PlaybackSettings::LOOP.with_volume(Volume::Linear(volume * v)), BoucleDAmbiance)).id();
                    debug!("[ambiance] emetteur « {nom} » (entree {son}) a {distance:.0} yd");
                    etat.emetteurs.insert(i, entite);
                }
            }
        }
    }
}

/// `Sound_EnableAmbience` et `Sound_AmbienceVolume` (x volume maitre, x `Sound_EnableAllSound`).
pub fn pont_cvars_ambiance_system(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut etat: ResMut<EtatDesAmbiances>,
    mut audio: ResMut<AudioSystemState>,
    mut derniere: Local<Option<[String; 5]>>,
) {
    let Some(lua) = lua else { return };
    let Ok(engine) = lua.0.read() else { return };
    let Ok(cvars) = engine.lua.globals().get::<quest3d_lua::mlua::Table>("__QUEST3D_CVARS__") else { return };
    let lire = |nom: &str| cvars.get::<Option<String>>(nom).ok().flatten().unwrap_or_default();
    let lues = [lire("Sound_EnableAllSound"), lire("Sound_EnableAmbience"), lire("Sound_MasterVolume"), lire("Sound_AmbienceVolume"), lire("Sound_NumChannels")];
    if derniere.as_ref() == Some(&lues) {
        return;
    }
    let volume = |s: &str| s.parse::<f32>().ok().map(|v| v.clamp(0.0, 1.0));
    etat.active = lues[0] != "0" && lues[1] != "0";
    etat.volume = volume(&lues[2]).unwrap_or(1.0) * volume(&lues[3]).unwrap_or(0.6);
    audio.voies_max = lues[4].parse::<usize>().ok().filter(|&n| n > 0).unwrap_or(32);
    info!("[ambiance] CVars : active {} volume {:.2} voies {}", etat.active, etat.volume, audio.voies_max);
    *derniere = Some(lues);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_ambiance_remonte_les_zones_et_choisit_jour_ou_nuit() {
        let t = TablesDAmbiance::de_test();
        assert_eq!(t.ambiance(34, false), Some(100));
        assert_eq!(t.ambiance(34, true), Some(101));
        assert_eq!(t.ambiance(99, false), None);
        assert_eq!(t.intro(34), Some((3, 200, 120.0)));
        assert!(est_la_nuit(2.0 * 3600.0) && est_la_nuit(22.0 * 3600.0) && !est_la_nuit(12.0 * 3600.0));
    }

    #[test]
    fn les_voix_les_emotes_et_les_emetteurs_se_resolvent() {
        let t = TablesDAmbiance::de_test();
        assert_eq!(t.voix(50, VoixDeCreature::Blessure), Some(300));
        assert_eq!(t.voix(50, VoixDeCreature::Mort), Some(301));
        assert_eq!(t.voix(50, VoixDeCreature::Agression), Some(302));
        assert_eq!(t.voix(50, VoixDeCreature::Salut), Some(400));
        assert_eq!(t.voix(50, VoixDeCreature::AuRevoir), Some(401));
        assert_eq!(t.voix(51, VoixDeCreature::Mort), None);
        assert_eq!(t.son_d_emote(1, 1, 1), Some(500), "race et sexe exacts");
        assert_eq!(t.son_d_emote(1, 4, 2), Some(501), "repli sur tous");
        assert_eq!(t.son_d_emote(2, 1, 1), None);
        let autour = t.emetteurs_autour(0, Vec3::ZERO);
        assert_eq!(autour.len(), 1);
        assert_eq!(autour[0].0, 0);
        assert!((volume_par_distance(autour[0].1, PORTEE_D_EMETTEUR) - 0.75).abs() < 1e-5);
        assert_eq!(volume_par_distance(50.0, PORTEE_D_EMETTEUR), 0.0);
        assert!(t.emetteurs_autour(1, Vec3::ZERO).is_empty());
    }

    #[test]
    fn les_tables_reelles_resolvent_elwynn_si_le_client_est_la() {
        let Some(client_dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let Ok(mpq) = MpqSet::open(&client_dir, &[] as &[std::path::PathBuf]) else { return };
        let t = TablesDAmbiance::load(&mpq);
        // Foret d'Elwynn (12) : ambiance de jour et de nuit, Comte-du-Nord (34) en herite.
        assert!(t.ambiance(12, false).is_some() && t.ambiance(34, true).is_some());
        // `ZoneIntroMusic.dbc` manque au client HD de cette machine (mesure 2026-10-30) ; Elwynn (12) n'a
        // de toute facon pas d'intro (IntroSound = 0), Hurlevent (1519) en a une (61) quand la table est la.
        if mpq.read(r"DBFilesClient\ZoneIntroMusic.dbc").is_some() {
            assert!(t.intro(1519).is_some(), "ZoneIntroMusic de Hurlevent");
        }
        // Loup (display 100) : cris ; humain male de Comte-du-Nord (display 49 marechal McBride) : voix de PNJ.
        assert!(t.voix(100, VoixDeCreature::Mort).is_some());
        assert!(!t.emetteurs.is_empty());
    }
}
