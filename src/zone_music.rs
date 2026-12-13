//! TSK-314 -- Musique d'ambiance par zone en mode MPQ natif.
//!
//! Chaîne de résolution (TSK-1451 : indices de `AreaTable.dbc` d'après AzerothCore `AreaTableEntry`
//! (`DBCStructure.h` : 2 zone parente ; 5 à 9 inutilisés par le serveur, dont 8 la musique), et de `ZoneMusic.dbc`
//! d'après WoWDBDefs (`ZoneMusic.dbd` : `Sounds[2]` en 6 et 7, jour et nuit)) :
//! `MapChunk.area_id` (chunk ADT le plus proche du joueur) -> `AreaTable.dbc`
//! (id -> ParentAreaNum, ZoneMusic id) -> `ZoneMusic.dbc` (id -> SoundEntries
//! id jour/nuit) -> `SoundEntries.dbc`, déjà indexée par `AudioSystemState`
//! (TSK-289) -> fichiers .mp3 lus directement dans les MPQ (TSK-312).
//!
//! Hors périmètre du trait `WorldDataSource` (DEC-012/TSK-313, décision
//! actée) : ce module relit l'ADT courant indépendamment du pipeline de
//! rendu, via le `MpqSet` partagé des caches modèles.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use quest3d_formats::adt::MapChunk;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

use crate::coords::{world_to_tile, ADT_TILE_YD};
use crate::connection::ConnectionState;
use crate::menu::SpawnConfig;
use crate::music::MusicPlaylist;
use crate::net_movement::{continent_dir_for_map_id, PlayerWorldPos, WorldStatus, WorldStatusRes};
use crate::sound_system::AudioSystemState;
use crate::world_source::{DataSource, WorldDataSources};

const AREA_PARENT_FIELD: usize = 2;
const AREA_ZONE_MUSIC_FIELD: usize = 8;
const ZONE_MUSIC_DAY_FIELD: usize = 6;
const ZONE_MUSIC_NIGHT_FIELD: usize = 7;
/// `AreaTable.dbc` est une donnée : une chaîne de parents qui boucle ne doit pas bloquer la recherche. Le vrai
/// arbre fait deux niveaux (zone, sous-zone) ; seize pas laissent une large marge.
const MAX_PARENT_DEPTH: usize = 16;

/// Index en mémoire d'`AreaTable.dbc` + `ZoneMusic.dbc`, chargé une fois au
/// lancement en mode `--data-source mpq`.
#[derive(Resource, Default)]
pub struct ZoneMusicIndex {
    area_parent: HashMap<u32, u32>,
    area_zone_music: HashMap<u32, u32>,
    /// zone_music_id -> (SoundEntries id jour, SoundEntries id nuit)
    zone_music_sounds: HashMap<u32, (u32, u32)>,
}

impl ZoneMusicIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        let mut index = Self::default();

        match mpq_set.read(r"DBFilesClient\AreaTable.dbc") {
            Some(bytes) => match DbcTable::parse(&bytes) {
                Ok(table) => {
                    for i in 0..table.record_count {
                        if let Some(row) = table.get_row_by_index(i) {
                            let id = row.get_u32(0);
                            index.area_parent.insert(id, row.get_u32(AREA_PARENT_FIELD));
                            index.area_zone_music.insert(id, row.get_u32(AREA_ZONE_MUSIC_FIELD));
                        }
                    }
                    info!("zone_music: {} zones indexées depuis AreaTable.dbc", index.area_parent.len());
                }
                Err(err) => warn!("zone_music: échec du parsing d'AreaTable.dbc : {err}"),
            },
            None => warn!("zone_music: DBFilesClient\\AreaTable.dbc introuvable dans les MPQ montés"),
        }

        match mpq_set.read(r"DBFilesClient\ZoneMusic.dbc") {
            Some(bytes) => match DbcTable::parse(&bytes) {
                Ok(table) => {
                    for i in 0..table.record_count {
                        if let Some(row) = table.get_row_by_index(i) {
                            let id = row.get_u32(0);
                            index.zone_music_sounds.insert(
                                id,
                                (row.get_u32(ZONE_MUSIC_DAY_FIELD), row.get_u32(ZONE_MUSIC_NIGHT_FIELD)),
                            );
                        }
                    }
                    info!("zone_music: {} entrées indexées depuis ZoneMusic.dbc", index.zone_music_sounds.len());
                }
                Err(err) => warn!("zone_music: échec du parsing de ZoneMusic.dbc : {err}"),
            },
            None => warn!("zone_music: DBFilesClient\\ZoneMusic.dbc introuvable dans les MPQ montés"),
        }

        index
    }

    /// L'entrée `SoundEntries` de la musique d'une zone : la première zone, en partant de `area_id` et en remontant
    /// vers les zones parentes, dont la musique (`ZoneMusic`) a une piste. La piste de jour d'abord (pas de cycle
    /// jour/nuit simulé ici), celle de nuit à défaut.
    pub fn sound_entry_for_area(&self, area_id: u32) -> Option<u32> {
        let mut zone = Some(area_id);
        for _ in 0..MAX_PARENT_DEPTH {
            let courante = zone?;
            let pistes = self.area_zone_music.get(&courante).filter(|&&m| m != 0).and_then(|m| self.zone_music_sounds.get(m));
            if let Some(&(jour, nuit)) = pistes {
                if let Some(piste) = [jour, nuit].into_iter().find(|&p| p != 0) {
                    return Some(piste);
                }
            }
            zone = self.area_parent.get(&courante).copied().filter(|&p| p != 0 && p != courante);
        }
        None
    }
}

/// Distance horizontale (coords mangos X/Y) entre un chunk MCNK et une
/// position joueur -- `MapChunk.position` est `[X_north, Y_west, Z_base]`,
/// coin nord-ouest du chunk (mesure TSK-541 sur la tuile Azeroth 32_48 :
/// `position[0]` couvre -9033..-8533, l'etendue X de la tuile).
fn chunk_dist_sq(chunk: &MapChunk, wx: f32, wy: f32) -> f32 {
    let demi = ADT_TILE_YD / 32.0;
    let dx = chunk.position[0] - demi - wx;
    let dy = chunk.position[1] - demi - wy;
    dx * dx + dy * dy
}

/// Retrouve l'`area_id` du chunk MCNK le plus proche du joueur, en relisant
/// la tuile ADT concernée (indépendant du pipeline de rendu/streaming).
pub(crate) fn area_id_at(mpq_set: &MpqSet, continent: &str, wx: f32, wy: f32) -> Option<u32> {
    let (tx, ty) = world_to_tile(wx, wy);
    // Le nom de fichier ADT réel de Blizzard inverse les deux composantes
    // par rapport à la convention interne `world_to_tile`/`tile_center_world`
    // (`Continent_{depuis_wy}_{depuis_wx}.adt`) -- cf. `world_source.rs`.
    let bytes = crate::adt_loader::read_adt_bytes(mpq_set, continent, ty as u32, tx as u32)?;
    let tile = match quest3d_formats::adt::AdtTile::parse(&bytes) {
        Ok(tile) => tile,
        Err(err) => {
            warn!("zone_music: échec du parsing ADT ({continent} {tx},{ty}) : {err}");
            return None;
        }
    };
    tile.chunks
        .iter()
        .min_by(|a, b| {
            chunk_dist_sq(a, wx, wy)
                .partial_cmp(&chunk_dist_sq(b, wx, wy))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|c| c.area_id)
}

/// Détecte les changements de tuile du joueur et, en mode MPQ, met à jour la
/// playlist avec les pistes de la zone courante (`ZoneMusic.dbc`). Ne
/// s'exécute pas en mode `bake` (comportement TSK-304 inchangé).
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn track_zone_music_system(
    data_sources: Res<WorldDataSources>,
    zone_index: Option<Res<ZoneMusicIndex>>,
    audio_state: Res<AudioSystemState>,
    player_pos: Res<PlayerWorldPos>,
    spawn_config: Res<SpawnConfig>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    mut playlist: ResMut<MusicPlaylist>,
    mut last_tile: Local<Option<(i32, i32)>>,
    mut last_sound_id: Local<Option<u32>>,
) {
    if data_sources.mode != DataSource::Mpq {
        return;
    }
    let Some(zone_index) = zone_index else {
        return;
    };
    let Some(pos) = player_pos.0 else {
        return;
    };

    let tile = world_to_tile(pos.x, pos.y);
    if *last_tile == Some(tile) {
        return;
    }
    *last_tile = Some(tile);

    let Some(mpq_set) = m2_cache.as_ref().and_then(|c| c.mpq_set.as_ref()) else {
        warn!("zone_music: MpqSet non disponible, musique de zone indisponible");
        return;
    };

    let Some(area_id) = area_id_at(mpq_set, spawn_config.continent, pos.x, pos.y) else {
        warn!("zone_music: aucune tuile ADT lisible pour la position du joueur ({}, {})", pos.x, pos.y);
        return;
    };

    let Some(sound_id) = zone_index.sound_entry_for_area(area_id) else {
        debug!("zone_music: aucune entrée ZoneMusic pour area_id={area_id} (silence de zone)");
        return;
    };

    if *last_sound_id == Some(sound_id) {
        return;
    }
    *last_sound_id = Some(sound_id);

    let Some(entry) = audio_state.sound_entries.get(&sound_id) else {
        warn!("zone_music: SoundEntries id={sound_id} absent de la table indexée (area_id={area_id})");
        return;
    };
    if entry.file_paths.is_empty() {
        warn!("zone_music: SoundEntries id={sound_id} ('{}') sans fichier référencé", entry.name);
        return;
    }

    let mut tracks = Vec::with_capacity(entry.file_paths.len());
    for path in &entry.file_paths {
        match mpq_set.read(path) {
            Some(bytes) => {
                if crate::sound_system::is_audio_decodable(&bytes) {
                    tracks.push((path.clone(), Arc::<[u8]>::from(bytes)));
                } else {
                    warn!("zone_music: fichier MPQ rejeté (audio corrompu / non décodable) : {path}");
                }
            }
            None => warn!("zone_music: fichier introuvable dans les MPQ montés : {path} (SoundEntries id={sound_id})"),
        }
    }
    if tracks.is_empty() {
        warn!("zone_music: aucun fichier audio valide et décodable pour SoundEntries id={sound_id} ('{}')", entry.name);
        return;
    }

    info!(
        "zone_music: zone changée -> area_id={area_id}, SoundEntries id={sound_id} ('{}'), {} piste(s)",
        entry.name,
        tracks.len()
    );
    playlist.set_zone_tracks(&entry.name, tracks);
}

/// TSK-421 -- musique d'ambiance sur l'écran de sélection de personnage,
/// déclenchée par la zone du personnage actuellement sélectionné dans la
/// liste (`ConnectionState::selected_character_guid`) plutôt que par la
/// position réelle du joueur (inexistante à ce stade, avant `InWorld`).
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn track_char_select_music_system(
    world_status: Res<WorldStatusRes>,
    conn_state: Res<ConnectionState>,
    data_sources: Res<WorldDataSources>,
    zone_index: Option<Res<ZoneMusicIndex>>,
    audio_state: Res<AudioSystemState>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    mut playlist: ResMut<MusicPlaylist>,
    mut last_guid: Local<Option<u64>>,
) {
    if data_sources.mode != DataSource::Mpq {
        return;
    }
    let WorldStatus::SelectingCharacter(characters) = &world_status.0 else {
        *last_guid = None;
        return;
    };
    let Some(guid) = conn_state.selected_character_guid else {
        return;
    };
    if *last_guid == Some(guid) {
        return;
    }
    let Some(character) = characters.iter().find(|c| c.guid == guid) else {
        return;
    };
    *last_guid = Some(guid);

    let Some(zone_index) = zone_index else {
        return;
    };
    let Some(mpq_set) = m2_cache.as_ref().and_then(|c| c.mpq_set.as_ref()) else {
        return;
    };
    // TSK-1360 : une carte d'instance a tuiles (Gilneas, Kezan) a son propre dossier, comme pour le terrain.
    let Some(continent) =
        continent_dir_for_map_id(character.map_id).or_else(|| crate::net_movement::dossier_d_instance_a_tuiles(mpq_set, character.map_id))
    else {
        debug!("zone_music: map_id={} sans continent connu (écran de sélection)", character.map_id);
        return;
    };

    let Some(area_id) = area_id_at(mpq_set, continent, character.x, character.y) else {
        return;
    };
    let Some(sound_id) = zone_index.sound_entry_for_area(area_id) else {
        debug!("zone_music: aucune entrée ZoneMusic pour area_id={area_id} (personnage {})", character.name);
        return;
    };
    let Some(entry) = audio_state.sound_entries.get(&sound_id) else {
        return;
    };
    if entry.file_paths.is_empty() {
        return;
    }

    let mut tracks = Vec::with_capacity(entry.file_paths.len());
    for path in &entry.file_paths {
        match mpq_set.read(path) {
            Some(bytes) => {
                if crate::sound_system::is_audio_decodable(&bytes) {
                    tracks.push((path.clone(), Arc::<[u8]>::from(bytes)));
                }
            }
            None => warn!("zone_music: fichier introuvable dans les MPQ montés : {path} (SoundEntries id={sound_id})"),
        }
    }
    if tracks.is_empty() {
        return;
    }

    info!(
        "zone_music: écran de sélection -- personnage '{}' -> area_id={area_id}, SoundEntries id={sound_id} ('{}'), {} piste(s)",
        character.name,
        entry.name,
        tracks.len()
    );
    playlist.set_zone_tracks(&entry.name, tracks);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1451 : une sous-zone sans musique prend celle de sa zone ; la nuit sert quand le jour manque ; une
    /// chaîne qui boucle s'arrête.
    #[test]
    fn la_musique_se_cherche_en_remontant_les_zones() {
        let index = ZoneMusicIndex {
            area_parent: HashMap::from([(87, 12), (12, 0), (500, 501), (501, 500)]),
            area_zone_music: HashMap::from([(12, 3), (87, 0), (40, 4), (500, 0), (501, 0)]),
            zone_music_sounds: HashMap::from([(3, (1001, 1002)), (4, (0, 2002))]),
        };
        assert_eq!(index.sound_entry_for_area(87), Some(1001));
        assert_eq!(index.sound_entry_for_area(40), Some(2002));
        assert_eq!(index.sound_entry_for_area(500), None);
        assert_eq!(index.sound_entry_for_area(9999), None);
    }
}
