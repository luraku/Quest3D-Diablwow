//! TSK-1153 lots C et D / TSK-1158 : personnages joueurs HD de Forever (WoW Classic) dans Quest3D.
//!
//! Reglage `quest3dPersonnagesHd` ; installation `QUEST3D_FOREVER` (dossier `_forever_`, detecte par
//! le lanceur) ; cles `QUEST3D_TACT_KEYS` facultatives (les tables utiles se lisent sans). Quand le
//! reglage est pris et que Forever a le modele de la race et du sexe, `M2ModelCache::
//! load_animated_character` charge le modele HD (`charger_personnage_hd`) ; sinon le modele 3.3.5a.
//!
//! - Modele : `ChrRaceXChrModel` -> `CreatureDisplayInfo` -> `CreatureModelData.FileDataID` (M2 MD21),
//!   `.skin` par `SFID`, animations externes par `AFID` (`.anim` en chunk `AFM2`).
//! - Apparence du serveur (octets 3.3.5) -> choix HD (`personnage_hd::resoudre_l_apparence`).
//! - Geosets : options, puis equipement 3.3.5a (`ItemDisplayInfo.GeosetGroup`).
//! - Textures : toiles composees par type (peau 1, cheveux 6, yeux 19...), l'armure 3.3.5a posee
//!   sur la peau dans les sections 0 a 7 (memes regions qu'en 3.3.5a, au double) ; type 0 par
//!   FileDataID ; cape (type 2) depuis `ItemDisplayInfo` du client 3.3.5a.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use bevy::prelude::*;
use quest3d_casc::{CascOpenOptions, CascStorage};
use quest3d_donnees_modernes::personnage_hd::{self, Donnees};

/// `quest3dPersonnagesHd` : vrai pour les modeles HD de Forever quand ils existent.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct PersonnagesHd(pub bool);

static ACTIF: AtomicBool = AtomicBool::new(false);

/// Le reglage, lu par le chargeur de modeles (qui n'a pas acces au monde).
pub fn actif() -> bool {
    ACTIF.load(Ordering::Relaxed)
}

/// Recopie la ressource vers le drapeau du chargeur. Les personnages deja poses gardent leur
/// modele ; les suivants (et l'avatar au prochain chargement) prennent le nouveau.
pub fn suivre_le_reglage_system(r: Option<Res<PersonnagesHd>>) {
    let voulu = r.is_some_and(|r| r.0);
    if ACTIF.swap(voulu, Ordering::Relaxed) != voulu {
        info!("[personnages HD] {}", if voulu { "actives (prochains chargements)" } else { "desactives" });
    }
}

/// Le reglage enregistre (`cvars.json`, ecrit aussi par le lanceur), des le demarrage : l'amorce des
/// options attend le FrameXML du jeu, apres le chargement de la selection et de l'avatar.
pub fn reglage_enregistre_system(mut commands: Commands) {
    if let Some(v) = quest3d_features::charger(quest3d_features::chemin_des_cvars().as_deref()).get("quest3dPersonnagesHd") {
        commands.insert_resource(PersonnagesHd(quest3d_features::vrai(v)));
    }
}

/// L'installation Forever ouverte et ses tables de personnalisation, une fois.
pub struct SourceHd {
    casc: Mutex<CascStorage>,
    pub donnees: Donnees,
}

impl SourceHd {
    /// Un fichier par FileDataID (lecture partielle si des blocs sont chiffres sans cle).
    pub fn lire(&self, fdid: u32) -> Option<Vec<u8>> {
        let casc = self.casc.lock().ok()?;
        casc.read_by_file_data_id(fdid).ok().or_else(|| casc.read_partiel_by_file_data_id(fdid).ok().map(|(o, _)| o))
    }
}

/// La source, ouverte au premier appel ; `None` sans `QUEST3D_FOREVER` ou si l'ouverture echoue
/// (journalise une fois).
pub fn source() -> Option<&'static SourceHd> {
    static SOURCE: OnceLock<Option<SourceHd>> = OnceLock::new();
    SOURCE
        .get_or_init(|| {
            let dossier = PathBuf::from(quest3d_plateforme::env::var("QUEST3D_FOREVER").ok().filter(|v| !v.trim().is_empty())?);
            let debut = quest3d_plateforme::time::Instant::now();
            let casc = match CascStorage::open_with(&dossier, &CascOpenOptions::from_env()) {
                Ok(c) => c,
                Err(e) => {
                    warn!("[personnages HD] Forever illisible ({}) : {e:?} ; personnages 3.3.5a", dossier.display());
                    return None;
                }
            };
            let lire = |nom: &str| {
                let f = personnage_hd::file_data_id(nom)?;
                casc.read_by_file_data_id(f).ok().or_else(|| casc.read_partiel_by_file_data_id(f).ok().map(|(o, _)| o))
            };
            match Donnees::charger(lire) {
                Ok(donnees) => {
                    info!("[personnages HD] Forever ouvert ({}) en {:.1} s", dossier.display(), debut.elapsed().as_secs_f32());
                    Some(SourceHd { casc: Mutex::new(casc), donnees })
                }
                Err(e) => {
                    warn!("[personnages HD] tables de personnalisation illisibles : {e} ; personnages 3.3.5a");
                    None
                }
            }
        })
        .as_ref()
}

/// TSK-1269 : le client Cataclysm Classic 4.4 (`QUEST3D_CASC_CLIENT`) et ses tables de personnalisation, ouverts une
/// fois, pour le joueur quand `CharSections` manque (CASC seul). `None` sans client 4.4 ou si ses tables sont illisibles.
pub fn source_cata() -> Option<&'static SourceHd> {
    static SOURCE: OnceLock<Option<SourceHd>> = OnceLock::new();
    SOURCE
        .get_or_init(|| {
            let dossier = PathBuf::from(quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT").ok().filter(|v| !v.trim().is_empty())?);
            let casc = CascStorage::open_with(&dossier, &CascOpenOptions::from_env()).ok()?;
            let lire = |nom: &str| {
                let f = casc.resolve_path(&format!("DBFilesClient\\{nom}.db2")).or_else(|| personnage_hd::file_data_id(nom))?;
                casc.read_by_file_data_id(f).ok().or_else(|| casc.read_partiel_by_file_data_id(f).ok().map(|(o, _)| o))
            };
            match Donnees::charger_cata(lire) {
                Ok(donnees) => {
                    info!("[personnages HD] client 4.4 ouvert ({}) : tables de personnalisation lues", dossier.display());
                    Some(SourceHd { casc: Mutex::new(casc), donnees })
                }
                Err(e) => {
                    warn!("[personnages HD] tables 4.4 illisibles : {e} ; personnage 3.3.5");
                    None
                }
            }
        })
        .as_ref()
}

static CHOIX_DU_JOUEUR: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// TSK-1386 : choix de personnalisation Retail du personnage joue ((option, choix), tels que le serveur les envoie).
#[allow(dead_code)] // TSK-1417 : appele par le harnais avec la feature retail
pub fn poser_les_choix_du_joueur(c: Vec<(u32, u32)>) {
    *CHOIX_DU_JOUEUR.lock().unwrap() = c;
}

pub fn choix_du_joueur() -> Vec<(u32, u32)> {
    CHOIX_DU_JOUEUR.lock().map(|c| c.clone()).unwrap_or_default()
}

/// TSK-1386 : partie Retail 12.1.5 : les personnages se composent depuis les tables HD du client Retail.
pub fn retail_actif() -> bool {
    cfg!(feature = "retail") && crate::connection::protocole_de_depart() == crate::connection::PROTOCOLE_RETAIL
}

/// TSK-1386 : le client Retail (`QUEST3D_CASC_CLIENT`, listfile et CDN de secours de l'environnement) et ses tables HD
/// au build 70961, ouverts une fois. `None` hors Retail ou si les tables sont illisibles.
#[cfg(feature = "retail")]
pub fn source_retail() -> Option<&'static SourceHd> {
    static SOURCE: OnceLock<Option<SourceHd>> = OnceLock::new();
    SOURCE
        .get_or_init(|| {
            let dossier = PathBuf::from(quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT").ok().filter(|v| !v.trim().is_empty())?);
            let casc = CascStorage::open_with(&dossier, &CascOpenOptions::from_env()).ok()?;
            let lire = |nom: &str| {
                let f = casc.resolve_path(&format!("DBFilesClient\\{nom}.db2")).or_else(|| personnage_hd::file_data_id(nom))?;
                casc.read_by_file_data_id(f).ok().or_else(|| casc.read_partiel_by_file_data_id(f).ok().map(|(o, _)| o))
            };
            match quest3d_donnees_retail::donnees_hd(lire) {
                Ok(donnees) => {
                    info!("[personnages HD] client Retail ouvert ({}) : tables 70961 lues", dossier.display());
                    Some(SourceHd { casc: Mutex::new(casc), donnees })
                }
                Err(e) => {
                    warn!("[personnages HD] tables Retail illisibles : {e} ; personnage 3.3.5");
                    None
                }
            }
        })
        .as_ref()
}

#[cfg(not(feature = "retail"))]
pub fn source_retail() -> Option<&'static SourceHd> {
    None
}

/// TSK-1386 : groupes de geosets des objets Retail (`ItemDisplayInfo` de 70961), lus une fois ; vide hors Retail.
pub fn groupes_de_geosets_retail() -> &'static std::collections::HashMap<u32, [u32; 3]> {
    static G: OnceLock<std::collections::HashMap<u32, [u32; 3]>> = OnceLock::new();
    G.get_or_init(|| {
        #[cfg(feature = "retail")]
        if let Some(src) = source_retail() {
            let casc = src.casc.lock().ok();
            let f = casc.as_ref().and_then(|c| c.resolve_path("DBFilesClient\\ItemDisplayInfo.db2"));
            drop(casc);
            if let Some(o) = f.and_then(|f| src.lire(f)) {
                return quest3d_donnees_retail::groupes_de_geosets(&o);
            }
        }
        Default::default()
    })
}

/// Image Bevy d'une toile composee (RGBA8 sRGB, sampler tuile).
pub fn image_de_toile(rgba: Vec<u8>, largeur: u32, hauteur: u32) -> Image {
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let mut image = Image::new(
        Extent3d { width: largeur, height: hauteur, depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = crate::texture_sampler::tiled_image_sampler();
    // TSK-1170 : BC1/BC3 quand le GPU l'accepte (2048x1024 : 8 Mo en RGBA8, 1 a 2 Mo en BC).
    crate::texture_sampler::compresser_une_composition(image)
}

/// Les textures d'armure 3.3.5a d'un objet, par region (0 bras haut ... 7 pieds), selon le sexe :
/// `_M`/`_F`, puis `_U`, puis sans suffixe (comme `quest3d_char::atlas::composite_player_atlas`).
pub fn textures_d_armure(mpq: &quest3d_mpq::MpqSet, index: &quest3d_char::ItemDisplayInfoIndex, affichage: u32, sexe: u8) -> Vec<(usize, Vec<u8>, u32, u32)> {
    let Some(textures) = index.get_textures(affichage) else { return Vec::new() };
    let suffixe = if sexe == 1 { "F" } else { "M" };
    textures
        .iter()
        .enumerate()
        .filter(|(i, t)| !t.is_empty() && *i < quest3d_char::atlas::ITEM_COMPONENT_DIRS.len())
        .filter_map(|(i, base)| {
            let dossier = quest3d_char::atlas::ITEM_COMPONENT_DIRS[i];
            let octets = [format!(r"Item\TextureComponents\{dossier}\{base}_{suffixe}.blp"), format!(r"Item\TextureComponents\{dossier}\{base}_U.blp"), format!(r"Item\TextureComponents\{dossier}\{base}.blp")]
                .iter()
                .find_map(|c| mpq.read(c))?;
            let (rgba, l, h) = quest3d_formats::blp::decode_blp(&octets).ok()?;
            Some((i, rgba, l, h))
        })
        .collect()
}

/// Ordre de pose des armures (comme en 3.3.5a) : chemise, poignets, jambes, bottes, torse,
/// ceinture, gants, tabard.
pub const ORDRE_DES_ARMURES: [usize; 8] = [3, 8, 6, 7, 4, 5, 9, 18];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m2_loader::{HumanoidExtraInfo, M2ModelCache};

    /// TSK-1153 lots C et D sur les vraies donnees (`QUEST3D_FOREVER`, `QUEST3D_MPQ_CLIENT`) :
    /// humain homme, orque femme, mort-vivant homme, nus puis equipes de l'armure de Tarshaw Jaggedscar (affichage 3743) ;
    /// le modele HD se charge avec ses parties, ses animations, et l'equipement change geosets et peau.
    /// `cargo test --bin quest3d personnages_hd -- --ignored --nocapture`
    #[test]
    #[ignore = "demande QUEST3D_FOREVER et QUEST3D_MPQ_CLIENT"]
    fn un_personnage_hd_se_charge_anime_et_equipe() {
        assert!(source().is_some(), "QUEST3D_FOREVER");
        ACTIF.store(true, Ordering::Relaxed);
        let mut cache = M2ModelCache::new();
        assert!(cache.mpq_set.is_some(), "QUEST3D_MPQ_CLIENT");
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let (mut clips, mut graphes) = (Assets::<AnimationClip>::default(), Assets::<AnimationGraph>::default());
        let mut equipe: [Option<u32>; 19] = [None; 19];
        for (e, d) in [(3, 10077), (4, 10879), (5, 10880), (6, 10881), (7, 10080), (9, 10882)] {
            equipe[e] = Some(d);
        }
        let index = cache.item_display_index.as_ref().expect("ItemDisplayInfo");
        // Des gants et des bottes qui ont un geoset (groupe 1 > 0) et leur texture de main / de pied.
        let avec = |region: usize| {
            let mut v: Vec<u32> = index.geoset_groups.iter().filter(|(d, g)| g[0] > 0 && index.get_textures(**d).is_some_and(|t| !t[region].is_empty())).map(|(d, _)| *d).collect();
            v.sort();
            v.first().copied()
        };
        equipe[9] = avec(2).or(equipe[9]);
        equipe[7] = avec(7).or(equipe[7]);
        let groupes: Vec<_> = equipe.iter().enumerate().filter_map(|(e, d)| d.map(|d| (e, d, index.geoset_groups.get(&d).copied(), index.get_textures(d).map(|t| t.iter().filter(|x| !x.is_empty()).count())))).collect();
        println!("[TSK-1153] equipement (emplacement, affichage, groupes, textures) : {groupes:?}");
        println!("[TSK-1153] geosets d'equipement : {:?}", quest3d_donnees_modernes::personnage_hd::geosets_d_equipement(|e| equipe[e].and_then(|d| index.geoset_groups.get(&d).copied())));
        for (race, sexe) in [(1u8, 0u8), (2, 1), (5, 0)] {
            let nu = HumanoidExtraInfo { race_id: race, sex_id: sexe, skin_id: 2, face_id: 1, hair_style_id: 3, hair_color_id: 2, facial_hair_id: 1, ..Default::default() };
            let habille = HumanoidExtraInfo { equipped_display_ids: equipe, ..nu.clone() };
            let (a, joints, m2, brut) = cache.load_animated_character(race, sexe, Some(&nu), &mut meshes, &mut materials, &mut images).expect("modele");
            assert!(m2.version >= 272, "modele HD (MD21), pas le 3.3.5a : v{}", m2.version);
            assert!(a.parts.len() > 10, "{} parties", a.parts.len());
            assert!(joints.len() > 100);
            // Tenir (0), courir (5), mourir (1) : des images-cles lues dans les .anim.
            let (_, noeuds, _) = crate::m2_anim_loader::build_animation_graph(&m2, &brut, &joints, &mut clips, &mut graphes, &[0, 1, 5]);
            assert_eq!(noeuds.len(), 3, "sequences animees : {:?}", noeuds.keys().collect::<Vec<_>>());
            let (b, ..) = cache.load_animated_character(race, sexe, Some(&habille), &mut meshes, &mut materials, &mut images).expect("modele equipe");
            let maillages = |l: &crate::m2_loader::LoadedM2Model| l.parts.iter().map(|p| p.0.id()).collect::<std::collections::HashSet<_>>();
            let changes = maillages(&a).symmetric_difference(&maillages(&b)).count();
            let peau = |l: &crate::m2_loader::LoadedM2Model| {
                let i = l.part_texture_types.iter().position(|t| *t == Some(1)).expect("lot de peau");
                materials.get(&l.parts[i].1).and_then(|m| m.base_color_texture.clone()).map(|h| h.id())
            };
            assert!(changes > 0, "l'equipement change des geosets (bottes, gants, manches)");
            // `QUEST3D_TSK1153_SORTIE=<dossier>` : la peau equipee en PNG, pour la voir.
            if let Ok(dossier) = quest3d_plateforme::env::var("QUEST3D_TSK1153_SORTIE") {
                let i = b.part_texture_types.iter().position(|t| *t == Some(1)).unwrap();
                let h = materials.get(&b.parts[i].1).and_then(|m| m.base_color_texture.clone()).unwrap();
                let img = images.get(&h).unwrap();
                let (l, ht) = (img.width(), img.height());
                let png = std::path::Path::new(&dossier).join(format!("peau_equipee_race{race}_sexe{sexe}.png"));
                ::image::RgbaImage::from_raw(l, ht, img.data.clone().unwrap()).unwrap().save(&png).unwrap();
            }
            assert_ne!(peau(&a), peau(&b), "l'armure est peinte sur la peau");
            println!("[TSK-1153] race {race} sexe {sexe} : nu {} parties, equipe {} parties ({changes} maillages differents), {} os, {} sequences", a.parts.len(), b.parts.len(), joints.len(), m2.animations.len());
        }
        // Draeneie (squelette externe .skel, non lu) : le modele 3.3.5a prend le relais.
        let draeneie = HumanoidExtraInfo { race_id: 11, sex_id: 1, ..Default::default() };
        let (_, _, m2, _) = cache.load_animated_character(11, 1, Some(&draeneie), &mut meshes, &mut materials, &mut images).expect("modele 3.3.5a");
        assert!(m2.version < 272, "repli 3.3.5a : v{}", m2.version);
        ACTIF.store(false, Ordering::Relaxed);
    }
}
