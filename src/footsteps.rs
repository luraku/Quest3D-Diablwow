//! TSK-730 -- pas du joueur : le bon son, au bon moment, depuis la bonne source.
//!
//! Chaine du client d'origine, retrouvee dans les DBC du client 3.3.5 :
//!
//! - **modele** -> `CreatureModelData.SoundID` -> `CreatureSoundData` colonne 9
//!   (`CreatureFootstepID`) ;
//! - **sol** : couche dominante du terrain sous le joueur -> `effectId` de la
//!   couche (`MCLY`) -> `GroundEffectTexture` (dernier champ = `TerrainType.ID`)
//!   -> `TerrainType` colonne 4 (cle de la table de pas) ;
//! - **son** : `FootstepTerrainLookup(CreatureFootstepID, cle)` -> `SoundEntries`.
//!
//! Le **moment** vient du modele : l'evenement `$FSD` de son animation de marche
//! ou de course donne l'instant de chaque pas (`quest3d_formats::m2::instants_de_pas`),
//! pas un minuteur. Non traites : eclaboussure en eau peu profonde, sons de
//! bottes selon l'armure, pas des autres joueurs et des creatures.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::animation::AnimationPlayer;
use bevy::prelude::*;
use quest3d_formats::adt::{AdtTile, MapChunk, CHUNK_YD};
use quest3d_formats::dbc::DbcTable;
use quest3d_formats::m2::{instants_de_pas, PasDAnimation, ANIM_COURSE, ANIM_MARCHE};

use crate::camera_follow::{AvatarAnimState, AvatarAnimations};
use crate::sound_system::SoundEvent;

/// `CreatureFootstepID` des bipedes moyens (humains, elfes, orcs...), utilise
/// quand le modele du joueur n'a pas de ligne dans `CreatureModelData`.
const PAS_BIPEDE_PAR_DEFAUT: u32 = 7;
/// Type de terrain quand aucune couche ne porte d'effet connu (`Dirt`).
const TERRAIN_PAR_DEFAUT: u32 = 0;

/// Tables de pas lues dans les DBC du client, une fois.
#[derive(Resource, Default)]
pub struct PasTables {
    /// `(CreatureFootstepID, cle de terrain)` -> (id `SoundEntries` du pas,
    /// id de l'eclaboussure en eau peu profonde).
    lookup: HashMap<(u32, u32), (u32, u32)>,
    /// `effectId` d'une couche -> `TerrainType.ID`.
    terrain_par_effet: HashMap<u32, u32>,
    /// `TerrainType.ID` -> cle de `FootstepTerrainLookup` (colonne 4).
    cle_par_terrain: HashMap<u32, u32>,
    /// Chemin de modele en minuscules (`.m2`) -> `CreatureFootstepID`.
    pas_par_modele: HashMap<String, u32>,
    /// `CreatureDisplayInfo.ID` -> `CreatureFootstepID` (creatures : le serveur
    /// donne l'apparence, pas le chemin du modele).
    pas_par_affichage: HashMap<u32, u32>,
    /// `CreatureDisplayInfo.ID` -> chemin `.m2` du modele (montures).
    chemin_par_affichage: HashMap<u32, String>,
}

impl PasTables {
    /// `None` si l'une des cinq tables est illisible : un son de repli
    /// deviné serait précisément ce que ce module remplace.
    pub fn depuis_dbc(
        footstep_terrain_lookup: &[u8],
        ground_effect_texture: &[u8],
        terrain_type: &[u8],
        creature_model_data: &[u8],
        creature_sound_data: &[u8],
        creature_display_info: &[u8],
    ) -> Option<Self> {
        let mut t = Self::default();

        let ftl = DbcTable::parse(footstep_terrain_lookup).ok()?;
        for i in 0..ftl.record_count {
            let Some(r) = ftl.get_row_by_index(i) else { continue };
            // (ID, CreatureFootstepID, cle de terrain, SoundID, SoundIDSplash)
            t.lookup.insert((r.get_u32(1), r.get_u32(2)), (r.get_u32(3), r.get_u32(4)));
        }

        let get = DbcTable::parse(ground_effect_texture).ok()?;
        for i in 0..get.record_count {
            let Some(r) = get.get_row_by_index(i) else { continue };
            // Dernier des 11 champs : `TerrainType.ID`.
            t.terrain_par_effet.insert(r.get_u32(0), r.get_u32(10));
        }

        let tt = DbcTable::parse(terrain_type).ok()?;
        for i in 0..tt.record_count {
            let Some(r) = tt.get_row_by_index(i) else { continue };
            t.cle_par_terrain.insert(r.get_u32(0), r.get_u32(4));
        }

        let csd = DbcTable::parse(creature_sound_data).ok()?;
        let mut pas_par_son: HashMap<u32, u32> = HashMap::new();
        for i in 0..csd.record_count {
            let Some(r) = csd.get_row_by_index(i) else { continue };
            pas_par_son.insert(r.get_u32(0), r.get_u32(9));
        }

        let cmd = DbcTable::parse(creature_model_data).ok()?;
        let mut pas_par_id_de_modele: HashMap<u32, u32> = HashMap::new();
        let mut chemin_par_id_de_modele: HashMap<u32, String> = HashMap::new();
        for i in 0..cmd.record_count {
            let Some(r) = cmd.get_row_by_index(i) else { continue };
            let chemin = r.get_string(2).to_ascii_lowercase().replace(".mdx", ".m2");
            if !chemin.is_empty() {
                chemin_par_id_de_modele.insert(r.get_u32(0), chemin.clone());
            }
            if let Some(&pas) = pas_par_son.get(&r.get_u32(13)) {
                if pas != 0 {
                    pas_par_id_de_modele.insert(r.get_u32(0), pas);
                    if !chemin.is_empty() {
                        t.pas_par_modele.insert(chemin, pas);
                    }
                }
            }
        }

        // Apparence (creatures) -> modele (colonne 1) -> pas.
        let cdi = DbcTable::parse(creature_display_info).ok()?;
        for i in 0..cdi.record_count {
            let Some(r) = cdi.get_row_by_index(i) else { continue };
            if let Some(&pas) = pas_par_id_de_modele.get(&r.get_u32(1)) {
                t.pas_par_affichage.insert(r.get_u32(0), pas);
            }
            if let Some(chemin) = chemin_par_id_de_modele.get(&r.get_u32(1)) {
                t.chemin_par_affichage.insert(r.get_u32(0), chemin.clone());
            }
        }

        (!t.lookup.is_empty()).then_some(t)
    }

    /// `CreatureFootstepID` d'une apparence de creature.
    pub fn pas_de_l_affichage(&self, display_id: u32) -> u32 {
        self.pas_par_affichage.get(&display_id).copied().unwrap_or(PAS_BIPEDE_PAR_DEFAUT)
    }

    /// Chemin `.m2` du modele d'une apparence (monture).
    pub fn chemin_de_l_affichage(&self, display_id: u32) -> Option<&str> {
        self.chemin_par_affichage.get(&display_id).map(String::as_str)
    }

    /// Type de terrain d'une couche d'effet (`Dirt` sans effet connu).
    pub fn terrain_de_l_effet(&self, effet: u32) -> u32 {
        self.terrain_par_effet.get(&effet).copied().unwrap_or(TERRAIN_PAR_DEFAUT)
    }

    /// `CreatureFootstepID` d'un modele (chemin `.m2`, casse indifferente).
    pub fn pas_du_modele(&self, chemin_m2: &str) -> u32 {
        self.pas_par_modele
            .get(&chemin_m2.to_ascii_lowercase())
            .copied()
            .unwrap_or(PAS_BIPEDE_PAR_DEFAUT)
    }

    /// Id `SoundEntries` du pas d'un modele sur un type de terrain, ou de son
    /// eclaboussure quand il marche dans l'eau peu profonde (`dans_l_eau`).
    pub fn son(&self, pas_du_modele: u32, terrain: u32, dans_l_eau: bool) -> Option<u32> {
        let cle = self.cle_par_terrain.get(&terrain).copied().unwrap_or(0);
        let (pas, eclaboussure) = self.lookup.get(&(pas_du_modele, cle)).copied()?;
        Some(if dans_l_eau && eclaboussure != 0 { eclaboussure } else { pas })
    }
}

/// Couche visible au point `(u, v)` d'un chunk : la couche 0 est la base, chaque
/// couche suivante se fond par-dessus avec son alpha (`alpha_maps[i - 1]`). La
/// couche au poids final le plus fort l'emporte. `u` (colonne) va vers l'ouest
/// et `v` (ligne) vers le nord, chacun de 0 a 1 sur le chunk, comme
/// `MapChunk::triangulate` et le rendu du sol.
pub fn couche_dominante(chunk: &MapChunk, u: f32, v: f32) -> usize {
    let n = chunk.layers.len();
    if n <= 1 {
        return 0;
    }
    let col = ((u.clamp(0.0, 1.0) * 64.0) as usize).min(63);
    let ligne = ((v.clamp(0.0, 1.0) * 64.0) as usize).min(63);
    let mut poids = vec![0.0f32; n];
    poids[0] = 1.0;
    for i in 1..n {
        let a = chunk
            .alpha_maps
            .get(i - 1)
            .and_then(|m| m.get(ligne * 64 + col))
            .copied()
            .unwrap_or(0) as f32
            / 255.0;
        for p in poids.iter_mut().take(i) {
            *p *= 1.0 - a;
        }
        poids[i] = a;
    }
    poids
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// `effectId` de la couche dominante sous `(wx, wy)` (coordonnees monde), dans
/// une tuile deja lue. `None` si aucun chunk ne couvre le point.
pub fn effet_sous(tile: &AdtTile, tile_x: i32, tile_y: i32, wx: f32, wy: f32) -> Option<u32> {
    let tuile = quest3d_world::coords::ADT_TILE_YD;
    let nw_x = (32.0 - tile_x as f32) * tuile;
    let nw_y = (32.0 - tile_y as f32) * tuile;
    // `chunk_y` se lit sur X monde et `chunk_x` sur Y monde (inversion de `triangulate`).
    let chunk_y = ((nw_x - wx) / CHUNK_YD).floor();
    let chunk_x = ((nw_y - wy) / CHUNK_YD).floor();
    if !(0.0..16.0).contains(&chunk_x) || !(0.0..16.0).contains(&chunk_y) {
        return None;
    }
    let chunk = tile
        .chunks
        .iter()
        .find(|c| c.index_x == chunk_x as u32 && c.index_y == chunk_y as u32)?;
    let vers_le_nord = (nw_x - chunk_y * CHUNK_YD) - wx;
    let vers_l_ouest = (nw_y - chunk_x * CHUNK_YD) - wy;
    let couche = couche_dominante(chunk, vers_l_ouest / CHUNK_YD, vers_le_nord / CHUNK_YD);
    chunk.layers.get(couche).map(|l| l.effect_id)
}

/// Pas franchis entre deux instants d'un cycle (`precedent` -> `courant`, en ms,
/// dans `[0, duree)`), avec bouclage.
pub fn pas_franchis(precedent: u32, courant: u32, instants: &[u32]) -> usize {
    instants
        .iter()
        .filter(|&&t| {
            if courant >= precedent {
                t > precedent && t <= courant
            } else {
                t > precedent || t <= courant
            }
        })
        .count()
}

/// D'ou une entite distante tire son `CreatureFootstepID`.
#[derive(Debug, Clone)]
pub enum SourceDePas {
    /// Apparence d'une creature (`CreatureDisplayInfo.ID`).
    Affichage(u32),
    /// Chemin du modele d'un joueur distant (race et genre).
    Chemin(String),
}

/// Instants de pas du modele d'une entite distante, poses au spawn.
#[derive(Component, Debug, Clone)]
pub struct ModeleDePas {
    pub instants: HashMap<u16, PasDAnimation>,
    pub source: SourceDePas,
}

/// Type de terrain sous le joueur, partage avec les pas des autres entites
/// (approximation : elles marchent presque toujours sur le meme sol que lui).
#[derive(Resource, Default)]
pub struct TerrainDuJoueur(pub u32);

/// Distance au-dela de laquelle un pas n'est plus joue (yards, estimation).
const PORTEE_DES_PAS: f32 = 35.0;

/// Etat local du systeme de pas.
#[derive(Default)]
pub struct EtatPas {
    modele: Option<(u8, u8)>,
    chemin_m2: String,
    instants: HashMap<u16, PasDAnimation>,
    tuile: Option<((i32, i32), Arc<AdtTile>)>,
    derniere_phase: Option<(AvatarAnimState, u32)>,
    en_saut: bool,
    dernier_terrain: u32,
    variante: usize,
    signale: bool,
}

/// Declenche le son de chaque pas de l'avatar, a l'instant que porte son animation.
#[allow(clippy::too_many_arguments)]
pub fn pas_du_joueur_system(
    tables: Option<Res<PasTables>>,
    anims: Option<Res<AvatarAnimations>>,
    players: Query<&AnimationPlayer>,
    appearance: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    player_pos: Res<crate::net_shared::PlayerWorldPos>,
    spawn: Res<crate::menu::SpawnConfig>,
    saut: Option<Res<crate::camera_follow::PlayerJumpState>>,
    stats: Option<Res<crate::net_entities::PlayerStats>>,
    mut sons: MessageWriter<SoundEvent>,
    mut terrain_partage: ResMut<TerrainDuJoueur>,
    mut etat: Local<EtatPas>,
) {
    let (Some(tables), Some(anims), Some(appearance), Some(cache)) = (tables, anims, appearance, m2_cache) else { return };
    let Some(mpq) = cache.mpq_set.as_ref() else { return };

    // Instants de pas du modele du joueur, lus une fois par race et genre.
    if etat.modele != Some((appearance.race, appearance.gender)) {
        // TSK-1304 : en Cata, l'avatar est le modele HD du client 4.4 (`fdid:<n>`) : ses evenements de pas sont la.
        let hd = crate::mode_cata::actif()
            .then(crate::personnages_hd::source_cata)
            .flatten()
            .and_then(|s| s.donnees.modele(appearance.race.into(), appearance.gender.into()))
            .map(|m| format!("fdid:{}", m.fichier));
        let chemin = hd.unwrap_or_else(|| crate::m2_loader::character_m2_path(appearance.race, appearance.gender));
        let octets = mpq.read(&crate::m2_loader::normalize_m2_path(&chemin));
        etat.instants = octets.as_deref().map(instants_de_pas).unwrap_or_default();
        etat.chemin_m2 = chemin;
        etat.modele = Some((appearance.race, appearance.gender));
        etat.derniere_phase = None;
        info!(
            "[pas] {} : pas de marche {:?}, de course {:?}, CreatureFootstepID {}",
            etat.chemin_m2,
            etat.instants.get(&ANIM_MARCHE),
            etat.instants.get(&ANIM_COURSE),
            tables.pas_du_modele(&etat.chemin_m2),
        );
    }

    // A cheval, ce sont les sabots de la monture qui sonnent (`pas_de_monture_system`).
    if stats.as_ref().is_some_and(|s| s.mount_display_id.unwrap_or(0) != 0) {
        etat.derniere_phase = None;
        etat.en_saut = false;
        return;
    }
    let etat_anim = anims.current;
    // Atterrissage : l'avatar reste en `JumpLoop` jusqu'au contact, et le modele
    // place les pieds au sol a 34 ms de `JumpEnd` (`$SL0`/`$SR0`) : un pas.
    let atterrit = std::mem::replace(&mut etat.en_saut, etat_anim == AvatarAnimState::JumpLoop)
        && etat_anim != AvatarAnimState::JumpLoop;
    let franchis = if atterrit {
        etat.derniere_phase = None;
        1
    } else {
        let (id_anim, node) = match etat_anim {
            AvatarAnimState::Walk => (ANIM_MARCHE, anims.node_for_state(etat_anim)),
            AvatarAnimState::Run => (ANIM_COURSE, anims.node_for_state(etat_anim)),
            _ => {
                etat.derniere_phase = None;
                return;
            }
        };
        let Some((duree_ms, instants)) = etat.instants.get(&id_anim).cloned() else {
            if !etat.signale {
                etat.signale = true;
                warn!("[pas] aucun evenement de pas pour l'animation {id_anim} de {} : pas silencieux", etat.chemin_m2);
            }
            return;
        };
        let Some(seek) = anims
            .player_entities
            .iter()
            .find_map(|e| players.get(*e).ok())
            .and_then(|p| p.animation(node))
            .map(|a| a.seek_time())
        else {
            return;
        };
        let courant = ((seek * 1000.0) as u32) % duree_ms.max(1);
        let Some((etat_precedent, precedent)) = etat.derniere_phase else {
            etat.derniere_phase = Some((etat_anim, courant));
            return;
        };
        etat.derniere_phase = Some((etat_anim, courant));
        if etat_precedent != etat_anim {
            return;
        }
        pas_franchis(precedent, courant, &instants)
    };
    if franchis == 0 {
        return;
    }

    // Sol sous le joueur, au moment du pas.
    if let Some(pos) = player_pos.0 {
        let (tx, ty) = crate::coords::world_to_tile(pos.x, pos.y);
        if etat.tuile.as_ref().map(|(c, _)| *c) != Some((tx, ty)) {
            etat.tuile = crate::adt_loader::read_adt_bytes(mpq, spawn.continent, ty as u32, tx as u32)
                .and_then(|b| AdtTile::parse(&b).ok())
                .map(|t| ((tx, ty), Arc::new(t)));
        }
        if let Some((_, tuile)) = &etat.tuile {
            if let Some(effet) = effet_sous(tuile, tx, ty, pos.x, pos.y) {
                etat.dernier_terrain = tables.terrain_de_l_effet(effet);
            }
        }
    }

    terrain_partage.0 = etat.dernier_terrain;
    let pas = tables.pas_du_modele(&etat.chemin_m2);
    // Dans l'eau sans nager (les pieds au sec ou a la nage n'en font pas) :
    // eclaboussure. La nage n'a pas de son de pas dans les tables du client.
    let dans_l_eau = saut.as_ref().is_some_and(|s| s.dans_l_eau && !s.nageait);
    if saut.as_ref().is_some_and(|s| s.nageait) {
        return;
    }
    let Some(entree) = tables.son(pas, etat.dernier_terrain, dans_l_eau) else { return };
    debug!("[pas] {franchis} pas ({etat_anim:?}), terrain {}, eau {dans_l_eau}, entree {entree}", etat.dernier_terrain);
    for _ in 0..franchis {
        etat.variante = etat.variante.wrapping_add(1);
        sons.write(SoundEvent::Pas { entree, variante: etat.variante });
    }
}

/// Pas des creatures et des autres joueurs, a l'instant que porte le modele de
/// chacun, atténués par la distance a l'avatar (TSK-991 etape 9 : au plus proche des deux avatars en
/// ecran partage).
#[allow(clippy::too_many_arguments)]
pub fn pas_des_autres_system(
    tables: Option<Res<PasTables>>,
    terrain: Res<TerrainDuJoueur>,
    avatar: Query<&Transform, With<crate::camera_follow::Avatar>>,
    entites: Query<(Entity, &crate::net_entities::RemoteAnimations, &ModeleDePas, &Transform)>,
    players: Query<&AnimationPlayer>,
    mut sons: MessageWriter<SoundEvent>,
    mut phases: Local<HashMap<Entity, (AvatarAnimState, u32)>>,
    mut variante: Local<usize>,
    joueur_2: crate::son_a_deux::AuditeurDuJoueur2,
) {
    let Some(tables) = tables else { return };
    let Ok(avatar) = avatar.single() else { return };
    // TSK-991 etape 9 : en ecran partage, distance au plus proche des deux avatars ; a un joueur, a
    // l'avatar seul, comme avant.
    let auditeurs = joueur_2.avec_l_avatar(avatar.translation);
    phases.retain(|e, _| entites.contains(*e));
    for (entite, anims, modele, transform) in &entites {
        let distance = crate::son_a_deux::distance(transform.translation, &auditeurs);
        let (id_anim, etat) = match anims.current {
            AvatarAnimState::Walk => (ANIM_MARCHE, AvatarAnimState::Walk),
            AvatarAnimState::Run => (ANIM_COURSE, AvatarAnimState::Run),
            _ => {
                phases.remove(&entite);
                continue;
            }
        };
        let Some((duree_ms, instants)) = modele.instants.get(&id_anim) else { continue };
        let Some(seek) = anims
            .player_entities
            .iter()
            .find_map(|e| players.get(*e).ok())
            .and_then(|p| p.animation(anims.node_for_state(etat)))
            .map(|a| a.seek_time())
        else {
            continue;
        };
        let courant = ((seek * 1000.0) as u32) % (*duree_ms).max(1);
        let precedent = phases.insert(entite, (etat, courant));
        let Some((etat_precedent, precedent)) = precedent else { continue };
        if etat_precedent != etat || distance > PORTEE_DES_PAS {
            continue;
        }
        let franchis = pas_franchis(precedent, courant, instants);
        if franchis == 0 {
            continue;
        }
        let pas = match &modele.source {
            SourceDePas::Affichage(id) => tables.pas_de_l_affichage(*id),
            SourceDePas::Chemin(chemin) => tables.pas_du_modele(chemin),
        };
        let Some(entree) = tables.son(pas, terrain.0, false) else { continue };
        let volume = (1.0 - distance / PORTEE_DES_PAS).clamp(0.0, 1.0).powi(2);
        debug!("[pas] autre {entite:?} ({etat:?}) {franchis} pas, {:?}, distance {distance:.1}, volume {volume:.2}, entree {entree}", modele.source);
        for _ in 0..franchis {
            *variante = variante.wrapping_add(1);
            sons.write(SoundEvent::PasDistant { entree, variante: *variante, volume });
        }
    }
}

/// Etat du son de monture : instants lus une fois par apparence, horloge du cycle.
#[derive(Default)]
pub struct EtatMonture {
    affichage: u32,
    instants: HashMap<u16, PasDAnimation>,
    horloge_ms: f32,
    derniere: u32,
    signale: bool,
}

/// Sabots de la monture du joueur (TSK-730). L'apparence vient du serveur
/// (`UNIT_FIELD_MOUNTDISPLAYID`) ; les instants sont ceux du M2 de la monture.
/// Quest3D ne charge pas de modele de monture (un cylindre de substitution) :
/// la phase du cycle suit une horloge qui rejoue la duree de l'animation, pas
/// une animation reellement jouee.
#[allow(clippy::too_many_arguments)]
pub fn pas_de_monture_system(
    time: Res<Time>,
    tables: Option<Res<PasTables>>,
    anims: Option<Res<AvatarAnimations>>,
    stats: Option<Res<crate::net_entities::PlayerStats>>,
    terrain: Res<TerrainDuJoueur>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    mut sons: MessageWriter<SoundEvent>,
    mut etat: Local<EtatMonture>,
    mut variante: Local<usize>,
) {
    let (Some(tables), Some(anims), Some(stats), Some(cache)) = (tables, anims, stats, m2_cache) else { return };
    let affichage = stats.mount_display_id.unwrap_or(0);
    if affichage == 0 {
        etat.affichage = 0;
        return;
    }
    let (id_anim, en_marche) = match anims.current {
        AvatarAnimState::Walk => (ANIM_MARCHE, true),
        AvatarAnimState::Run => (ANIM_COURSE, true),
        _ => (ANIM_COURSE, false),
    };
    if etat.affichage != affichage {
        let Some(mpq) = cache.mpq_set.as_ref() else { return };
        let octets = tables
            .chemin_de_l_affichage(affichage)
            .and_then(|c| mpq.read(&crate::m2_loader::normalize_m2_path(c)));
        etat.instants = octets.as_deref().map(instants_de_pas).unwrap_or_default();
        etat.affichage = affichage;
        etat.horloge_ms = 0.0;
        etat.derniere = 0;
        info!(
            "[pas] monture {affichage} ({:?}) : marche {:?}, course {:?}, CreatureFootstepID {}",
            tables.chemin_de_l_affichage(affichage),
            etat.instants.get(&ANIM_MARCHE),
            etat.instants.get(&ANIM_COURSE),
            tables.pas_de_l_affichage(affichage),
        );
    }
    if !en_marche {
        etat.horloge_ms = 0.0;
        etat.derniere = 0;
        return;
    }
    let Some((duree, instants)) = etat.instants.get(&id_anim).cloned() else {
        if !etat.signale {
            etat.signale = true;
            warn!("[pas] monture {affichage} : aucun evenement de pas pour l'animation {id_anim} : sabots silencieux");
        }
        return;
    };
    etat.horloge_ms += time.delta_secs() * 1000.0;
    let courant = (etat.horloge_ms as u32) % duree.max(1);
    let precedent = etat.derniere;
    etat.derniere = courant;
    let franchis = pas_franchis(precedent, courant, &instants);
    if franchis == 0 {
        return;
    }
    let pas = tables.pas_de_l_affichage(affichage);
    let Some(entree) = tables.son(pas, terrain.0, false) else { return };
    debug!("[pas] monture {franchis} pas, terrain {}, entree {entree}", terrain.0);
    for _ in 0..franchis {
        *variante = variante.wrapping_add(1);
        sons.write(SoundEvent::Pas { entree, variante: *variante });
    }
}

/// TSK-732 C04 : etat de l'eau retenu d'une image a l'autre.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EtatDEau {
    pub dans_l_eau: bool,
    pub en_saut: bool,
    pub vitesse_verticale: f32,
}

/// TSK-732 C04 : vitesse de chute (yards/s, negative) au-dela de laquelle l'arrivee dans l'eau
/// est un plongeon et non une entree a pied (celle-ci sonne deja par les pas eclaboussants).
const CHUTE_DE_PLONGEON: f32 = -1.0;

/// TSK-732 C04 : l'avatar arrive dans l'eau en tombant ou en sautant (pas en y marchant).
pub fn plongeon(avant: EtatDEau, maintenant: EtatDEau) -> bool {
    maintenant.dans_l_eau && !avant.dans_l_eau && (avant.en_saut || avant.vitesse_verticale < CHUTE_DE_PLONGEON)
}

/// TSK-732 C04 : entree `SoundEntries` du plongeon selon la taille du modele, lue dans le nom
/// de son eclaboussure de pas (`FootstepSplash{Small,Medium,Huge}...`, `FootstepTerrainLookup`) :
/// `CharacterSplashSound{Small,Medium,large}` (1090, 1096, 1097 du client 3.3.5).
pub fn eclaboussure_de_plongeon(nom_eclaboussure_de_pas: &str) -> &'static str {
    let n = nom_eclaboussure_de_pas.to_ascii_lowercase();
    if n.contains("small") {
        "CharacterSplashSoundSmall"
    } else if n.contains("huge") || n.contains("giant") {
        "CharacterSplashSoundlarge"
    } else {
        "CharacterSplashSoundMedium"
    }
}

/// TSK-732 C04 : plongeon du joueur (saut ou chute dans l'eau) : `CharacterSplashSound*`. La nage
/// elle-meme n'a ni evenement dans le M2 des personnages ni entree dans les tables (mesure : aucun
/// `$FSD`/`$SND` dans les sequences de nage, aucune entree « swim » de joueur dans SoundEntries).
pub fn plongeon_du_joueur_system(
    tables: Option<Res<PasTables>>,
    saut: Option<Res<crate::camera_follow::PlayerJumpState>>,
    appearance: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    audio: Option<Res<crate::sound_system::AudioSystemState>>,
    terrain: Res<TerrainDuJoueur>,
    mut sons: MessageWriter<SoundEvent>,
    mut avant: Local<EtatDEau>,
) {
    let Some(saut) = saut else { return };
    let maintenant = EtatDEau { dans_l_eau: saut.dans_l_eau, en_saut: saut.is_jumping, vitesse_verticale: saut.vertical_velocity };
    let precedent = std::mem::replace(&mut *avant, maintenant);
    if saut.en_vol || !plongeon(precedent, maintenant) {
        return;
    }
    let (Some(tables), Some(appearance), Some(audio)) = (tables, appearance, audio) else { return };
    let pas = tables.pas_du_modele(&crate::m2_loader::character_m2_path(appearance.race, appearance.gender));
    let nom_pas = tables.son(pas, terrain.0, true).and_then(|id| audio.sound_entries.get(&id)).map_or("", |e| e.name.as_str());
    let nom = eclaboussure_de_plongeon(nom_pas);
    match audio.get_sound_entry_by_name(nom) {
        Some(e) => {
            debug!("[eau] plongeon (vitesse {:.1}) : entree {} ({nom})", precedent.vitesse_verticale, e.id);
            sons.write(SoundEvent::Entree { id: e.id });
        }
        None => debug!("[eau] plongeon : {nom} absent de SoundEntries.dbc"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-732 C04 : plongeon seulement en arrivant dans l'eau en l'air ; taille d'apres le pas.
    #[test]
    fn tsk732_le_plongeon_sonne_a_l_arrivee_dans_l_eau_en_l_air() {
        let sec = EtatDEau::default();
        let eau = EtatDEau { dans_l_eau: true, ..Default::default() };
        assert!(plongeon(EtatDEau { en_saut: true, ..sec }, eau), "saut dans l'eau");
        assert!(plongeon(EtatDEau { vitesse_verticale: -8.0, ..sec }, eau), "chute dans l'eau");
        assert!(!plongeon(sec, eau), "entree a pied : les pas eclaboussent deja");
        assert!(!plongeon(EtatDEau { en_saut: true, ..eau }, eau), "deja dans l'eau");
        assert!(!plongeon(EtatDEau { en_saut: true, ..sec }, sec), "pas d'eau");
        assert_eq!(eclaboussure_de_plongeon("FootstepSplashSmallGrass"), "CharacterSplashSoundSmall");
        assert_eq!(eclaboussure_de_plongeon("FootstepSplashMediumDirt"), "CharacterSplashSoundMedium");
        assert_eq!(eclaboussure_de_plongeon("FootstepSplashHugeSand"), "CharacterSplashSoundlarge");
        assert_eq!(eclaboussure_de_plongeon(""), "CharacterSplashSoundMedium", "pas inconnu : bipede moyen");
    }
    use quest3d_formats::adt::TextureLayer;

    fn chunk(alphas: &[(usize, u8)], n_couches: usize) -> MapChunk {
        let mut c = MapChunk {
            layers: vec![TextureLayer::default(); n_couches],
            alpha_maps: vec![vec![0u8; 4096]; n_couches.saturating_sub(1)],
            ..Default::default()
        };
        for &(couche, a) in alphas {
            c.alpha_maps[couche - 1].iter_mut().for_each(|x| *x = a);
        }
        c
    }

    /// TSK-730 : la couche de base l'emporte sans alpha, une couche opaque la
    /// recouvre, et un alpha faible ne suffit pas.
    #[test]
    fn la_couche_dominante_suit_les_alphas() {
        assert_eq!(couche_dominante(&chunk(&[], 3), 0.5, 0.5), 0);
        assert_eq!(couche_dominante(&chunk(&[(1, 255)], 3), 0.5, 0.5), 1);
        assert_eq!(couche_dominante(&chunk(&[(1, 60)], 3), 0.5, 0.5), 0);
        // Deux couches fondues : la derniere, par-dessus, recouvre la precedente.
        assert_eq!(couche_dominante(&chunk(&[(1, 255), (2, 255)], 3), 0.5, 0.5), 2);
        assert_eq!(couche_dominante(&chunk(&[], 1), 0.5, 0.5), 0);
    }

    /// Un texel precis : seule la case (ligne 10, colonne 20) est opaque.
    #[test]
    fn la_couche_dominante_lit_le_bon_texel() {
        let mut c = chunk(&[], 2);
        c.alpha_maps[0][10 * 64 + 20] = 255;
        assert_eq!(couche_dominante(&c, 20.5 / 64.0, 10.5 / 64.0), 1, "colonne = u, ligne = v");
        assert_eq!(couche_dominante(&c, 10.5 / 64.0, 20.5 / 64.0), 0, "axes non echanges");
    }

    /// Les pas franchis comptent chaque instant une fois, y compris au bouclage.
    #[test]
    fn les_pas_franchis_gerent_le_bouclage() {
        let instants = [267, 733];
        assert_eq!(pas_franchis(200, 300, &instants), 1);
        assert_eq!(pas_franchis(300, 700, &instants), 0);
        assert_eq!(pas_franchis(700, 800, &instants), 1);
        assert_eq!(pas_franchis(900, 100, &instants), 0);
        assert_eq!(pas_franchis(900, 300, &instants), 1, "bouclage : 267 franchi");
        assert_eq!(pas_franchis(700, 300, &instants), 2, "bouclage : 733 puis 267");
    }

    /// Une apparence de creature ou de monture donne son identifiant de pas et le
    /// chemin de son modele ; une apparence inconnue prend le bipede moyen.
    #[test]
    fn l_apparence_donne_le_pas_et_le_modele() {
        let mut t = PasTables::default();
        t.pas_par_affichage.insert(8869, 8);
        t.chemin_par_affichage.insert(8869, "creature\\boar\\boar.m2".into());
        assert_eq!(t.pas_de_l_affichage(8869), 8);
        assert_eq!(t.chemin_de_l_affichage(8869), Some("creature\\boar\\boar.m2"));
        assert_eq!(t.pas_de_l_affichage(1), PAS_BIPEDE_PAR_DEFAUT);
        assert_eq!(t.chemin_de_l_affichage(1), None);
    }

    /// La cle du son passe par `TerrainType` : herbe -> cle 6, pas la valeur brute.
    #[test]
    fn le_son_passe_par_la_cle_du_type_de_terrain() {
        let mut t = PasTables::default();
        t.cle_par_terrain.insert(5, 6); // Grass -> cle 6
        t.lookup.insert((7, 6), (562, 1060));
        t.lookup.insert((7, 5), (649, 1059)); // ce que donnerait la confusion terrain = cle
        assert_eq!(t.son(7, 5, false), Some(562));
        assert_eq!(t.son(7, 5, true), Some(1060), "en eau peu profonde : l'eclaboussure de la ligne");
        assert_eq!(t.son(7, 99, false), t.lookup.get(&(7, 0)).map(|l| l.0));
        assert_eq!(t.pas_du_modele("inconnu.m2"), PAS_BIPEDE_PAR_DEFAUT);
    }
}
