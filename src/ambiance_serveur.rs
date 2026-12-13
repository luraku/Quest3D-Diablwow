//! TSK-942 -- ambiance demandee par le serveur : sons et musiques (`SoundEntries.dbc`), lumiere
//! forcee (`Light.dbc`), et les textes d'emote (`EmotesText.dbc` / `EmotesTextData.dbc`).
//!
//! `net_movement` range les demandes dans `AmbianceDuServeur` ; `appliquer_l_ambiance_du_serveur_system`
//! les joue avec les ressources audio et l'ambiance de `sky`.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

use crate::sound_system::{AudioSystemState, SoundEvent};

/// Demandes en attente, posees par `net_movement`.
#[derive(Resource, Default)]
pub struct AmbianceDuServeur {
    pub sons: Vec<u32>,
    pub musique: Option<u32>,
    /// `Some(None)` : retirer la lumiere forcee ; `Some(Some(id))` : la poser.
    pub lumiere: Option<Option<u32>>,
}

static IDS_PAR_NOM: std::sync::OnceLock<HashMap<String, u32>> = std::sync::OnceLock::new();

/// TSK-950 : l'id `EmotesText` d'un jeton (`WAVE`, `DANCE`...), pour `DoEmote` et `/wave`.
pub fn id_de_l_emote(jeton: &str) -> Option<u32> {
    IDS_PAR_NOM.get()?.get(&jeton.to_ascii_uppercase()).copied()
}

/// `EmotesText.dbc` (19 colonnes en 3.3.5a : id, nom, emote, 16 textes) et `EmotesTextData.dbc`
/// (id puis 16 colonnes de langues et le masque). Dispositions posees de memoire, verifiees au
/// chargement par le nombre de colonnes.
#[derive(Resource, Default)]
pub struct TextesDEmotes {
    /// id d'emote textuelle -> (nom, textes avec cible, textes sans cible).
    pub emotes: HashMap<u32, (String, Vec<String>, Vec<String>)>,
}

impl TextesDEmotes {
    pub fn load(mpq: &MpqSet) -> Self {
        let lire = |chemin: &str| -> Option<DbcTable> { DbcTable::parse(&mpq.read(chemin)?).ok() };
        let mut textes: HashMap<u32, String> = HashMap::new();
        match lire(r"DBFilesClient\EmotesTextData.dbc") {
            Some(t) if t.field_count >= 17 => {
                for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                    // Francais (colonne 3) puis anglais (1), puis la premiere langue renseignee.
                    let texte = [3usize, 1].into_iter().chain(2..17).map(|c| r.get_string(c)).find(|s| !s.is_empty()).unwrap_or("");
                    if !texte.is_empty() {
                        textes.insert(r.get_u32(0), texte.to_string());
                    }
                }
            }
            Some(t) => warn!("[emotes] EmotesTextData.dbc : {} colonnes, disposition inconnue", t.field_count),
            None => warn!("[emotes] EmotesTextData.dbc introuvable"),
        }
        let mut emotes = HashMap::new();
        match lire(r"DBFilesClient\EmotesText.dbc") {
            Some(t) if t.field_count == 19 => {
                for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                    let ids: Vec<u32> = (3..19).map(|c| r.get_u32(c)).collect();
                    let texte = |id: u32| textes.get(&id).cloned();
                    // Les textes qui nomment la cible contiennent « %s » ; les autres s'emploient sans cible.
                    let (avec, sans): (Vec<String>, Vec<String>) = ids.iter().filter_map(|&id| texte(id)).partition(|s| s.contains("%s"));
                    emotes.insert(r.get_u32(0), (r.get_string(1).to_string(), avec, sans));
                }
            }
            Some(t) => warn!("[emotes] EmotesText.dbc : {} colonnes, disposition inconnue", t.field_count),
            None => warn!("[emotes] EmotesText.dbc introuvable"),
        }
        info!("[emotes] {} emotes textuelles, {} textes", emotes.len(), textes.len());
        let _ = IDS_PAR_NOM.set(emotes.iter().map(|(id, (nom, _, _))| (nom.to_ascii_uppercase(), *id)).collect());
        Self { emotes }
    }

    /// Le texte d'une emote pour le chat (sans le nom de l'emetteur, que le chat prefixe) :
    /// « fait un signe de la main a Alice. » ou « fait un signe de la main. ».
    pub fn texte(&self, emote_texte: u32, cible: &str) -> String {
        match self.emotes.get(&emote_texte) {
            Some((_, avec, _)) if !cible.is_empty() && !avec.is_empty() => avec[0].replace("%s", cible),
            Some((_, _, sans)) if !sans.is_empty() => sans[0].clone(),
            Some((nom, avec, _)) if !avec.is_empty() => avec[0].replace("%s", if cible.is_empty() { nom } else { cible }),
            Some((nom, ..)) => format!("fait un geste ({}).", nom.to_lowercase()),
            None => format!("fait un geste (emote {emote_texte})."),
        }
    }
}

/// Joue les sons et la musique demandes, pose ou retire la lumiere forcee.
pub fn appliquer_l_ambiance_du_serveur_system(
    mut demandes: ResMut<AmbianceDuServeur>,
    mut sons: MessageWriter<SoundEvent>,
    audio: Option<Res<AudioSystemState>>,
    cache_m2: Option<Res<crate::m2_loader::M2ModelCache>>,
    mut playlist: Option<ResMut<crate::music::MusicPlaylist>>,
    mut ambiance: Option<ResMut<crate::sky::AmbianceCourante>>,
) {
    for id in demandes.sons.drain(..) {
        sons.write(SoundEvent::Entree { id });
    }
    if let Some(id) = demandes.musique.take() {
        let pistes: Vec<(String, Arc<[u8]>)> = match (audio.as_ref(), cache_m2.as_ref().and_then(|c| c.mpq_set.clone())) {
            (Some(audio), Some(mpq)) => audio
                .entree(id)
                .map(|(chemins, _)| chemins)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|chemin| {
                    let octets = mpq.read(&chemin)?;
                    crate::sound_system::is_audio_decodable(&octets).then(|| (chemin, Arc::<[u8]>::from(octets)))
                })
                .collect(),
            _ => Vec::new(),
        };
        match (playlist.as_mut(), pistes.is_empty()) {
            (Some(playlist), false) => {
                info!("[ambiance] musique du serveur : entree {id}, {} piste(s)", pistes.len());
                playlist.set_zone_tracks(&format!("serveur {id}"), pistes);
            }
            _ => warn!("[ambiance] musique {id} demandee par le serveur : entree inconnue, sans fichier ou lecteur absent"),
        }
    }
    if let Some(lumiere) = demandes.lumiere.take() {
        if let Some(ambiance) = ambiance.as_mut() {
            info!("[ambiance] lumiere forcee : {lumiere:?}");
            ambiance.forcer(lumiere);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_texte_d_emote_prend_la_cible_quand_il_y_en_a_une() {
        let mut t = TextesDEmotes::default();
        t.emotes.insert(1, ("WAVE".into(), vec!["fait signe a %s.".into()], vec!["fait signe.".into()]));
        t.emotes.insert(2, ("DANCE".into(), vec![], vec![]));
        assert_eq!(t.texte(1, "Alice"), "fait signe a Alice.");
        assert_eq!(t.texte(1, ""), "fait signe.");
        assert_eq!(t.texte(2, ""), "fait un geste (dance).");
        assert_eq!(t.texte(3, "Bob"), "fait un geste (emote 3).");
    }
}
