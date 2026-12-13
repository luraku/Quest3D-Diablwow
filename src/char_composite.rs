//! TSK-347 / TSK-373 / TSK-376 — Module de composition d'atlas et gestion de l'apparence des personnages :
//! - Délégation complète à la crate modulaire `quest3d-char`.
//! - Conversion des atlas bruts `RawRgbaAtlas` (512x512 RGBA) en textures GPU Bevy (`Image`).
//! - Système ECS `avatar_composite_skin_system` pour surveiller l'apparence et l'inventaire.

use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use quest3d_mpq::MpqSet;

#[allow(unused_imports)]
pub use quest3d_char::{
    AtlasRegion, CharacterAppearance, EquipmentDisplays, GeosetContext, RawRgbaAtlas,
    ResolvedCharSections, CANVAS_HEIGHT, CANVAS_WIDTH, should_render_geoset,
};

use crate::camera_follow::AvatarModelRoot;
use crate::net_entities::PlayerStats;
use crate::net_movement::LocalPlayerAppearance;

/// Index de `CharSections.dbc` en mémoire (compatible Bevy ECS Resource)
/// TSK-916 : l'index est partage (`Arc`) pour que la composition des atlas puisse tourner dans une
/// `Task` sans cloner la table.
#[derive(Resource, Clone, Default)]
pub struct CharSectionsIndex(pub std::sync::Arc<quest3d_char::CharSectionsIndex>);

impl std::ops::Deref for CharSectionsIndex {
    type Target = quest3d_char::CharSectionsIndex;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for CharSectionsIndex {
    fn deref_mut(&mut self) -> &mut Self::Target {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

impl CharSectionsIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        Self(std::sync::Arc::new(quest3d_char::CharSectionsIndex::load(mpq_set)))
    }
}

/// Index de `ItemDisplayInfo.dbc` en mémoire (compatible Bevy ECS Resource)
#[derive(Resource, Clone, Default)]
pub struct ItemDisplayInfoIndex(pub std::sync::Arc<quest3d_char::ItemDisplayInfoIndex>);

impl std::ops::Deref for ItemDisplayInfoIndex {
    type Target = quest3d_char::ItemDisplayInfoIndex;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for ItemDisplayInfoIndex {
    fn deref_mut(&mut self) -> &mut Self::Target {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

impl ItemDisplayInfoIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        Self(std::sync::Arc::new(quest3d_char::ItemDisplayInfoIndex::load(mpq_set)))
    }
}

/// Index de `CharHairGeosets.dbc` / `CharacterFacialHairStyles.dbc` (compatible Bevy ECS Resource)
#[derive(Resource, Clone, Default)]
pub struct CharGeosetIndex(pub quest3d_char::CharGeosetIndex);

impl std::ops::Deref for CharGeosetIndex {
    type Target = quest3d_char::CharGeosetIndex;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for CharGeosetIndex {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl CharGeosetIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        Self(quest3d_char::CharGeosetIndex::load(mpq_set))
    }
}

/// Convertit un `RawRgbaAtlas` (512x512 RGBA) en `bevy::render::texture::Image`
pub fn raw_atlas_to_bevy_image(atlas: &RawRgbaAtlas) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: atlas.width,
            height: atlas.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &atlas.data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = crate::texture_sampler::tiled_image_sampler();
    // TSK-1170 : BC1/BC3 quand le GPU l'accepte.
    crate::texture_sampler::compresser_une_composition(image)
}

/// Compose l'atlas de texture d'un joueur sous forme de Bevy `Image`
pub fn build_character_composite_atlas(
    mpq: &MpqSet,
    char_sections: &quest3d_char::CharSectionsIndex,
    item_display: &quest3d_char::ItemDisplayInfoIndex,
    appearance: &LocalPlayerAppearance,
    equipped_display_ids: &[Option<u32>; 19],
) -> Option<Image> {
    // TSK-1265 : sans CharSections (client 4.4), l'atlas serait vide (silhouette noire) : le modele garde sa texture.
    if mpq.est_un_client_moderne() {
        return None;
    }
    let char_app = CharacterAppearance {
        name: appearance.name.clone(),
        race: appearance.race,
        gender: appearance.gender,
        skin: appearance.skin,
        face: appearance.face,
        hair_style: appearance.hair_style,
        hair_color: appearance.hair_color,
        facial_hair: appearance.facial_hair,
        class: appearance.class,
        initial_equipment: appearance.initial_equipment,
    };

    quest3d_char::build_character_composite_atlas(
        mpq,
        char_sections,
        item_display,
        &char_app,
        equipped_display_ids,
    ).map(|atlas| raw_atlas_to_bevy_image(&atlas))
}

/// Compose l'atlas de texture d'un PNJ humanoïde sous forme de Bevy `Image`
pub fn build_npc_composite_atlas(
    mpq: &MpqSet,
    char_sections: &quest3d_char::CharSectionsIndex,
    item_display: &quest3d_char::ItemDisplayInfoIndex,
    personnalisation: quest3d_char::Personnalisation,
    equipped_displays: &[Option<u32>],
) -> Option<Image> {
    quest3d_char::build_npc_composite_atlas(mpq, char_sections, item_display, personnalisation, equipped_displays)
        .map(|atlas| raw_atlas_to_bevy_image(&atlas))
}

/// Ressource de cache pour le suivi de l'état de composition de l'avatar local
#[derive(Resource, Default)]
pub struct AvatarCompositeSkinState {
    /// TSK-960 : `display_id` impose par la transmogrification locale, par emplacement.
    pub transmog_display: [Option<u32>; 19],
    pub last_appearance_hash: u64,
    pub last_equipped_display_ids: [Option<u32>; 19],
    pub composite_image: Option<Handle<Image>>,
    pub composite_material: Option<Handle<StandardMaterial>>,
    /// TSK-1292 : client moderne (Cata) : `last_equipped_display_ids` est l'equipement affiche, calcule sans atlas
    /// 3.3.5 ; `modele_de_forme` recharge le personnage HD quand il change.
    pub equipement_moderne: bool,
}

/// TSK-1410 : en client moderne, apparence du joueur local (race, sexe, classe, peau, visage, coiffure, couleur,
/// pilosite), publiee a chaque image pour le barbier 4.4 (`hud_cata`).
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub static APPARENCE_MODERNE: std::sync::Mutex<Option<(u8, u8, u8, [u8; 5])>> = std::sync::Mutex::new(None);

/// Système qui surveille l'apparence et l'inventaire du joueur et applique l'atlas composite sur le modèle 3D
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn avatar_composite_skin_system(
    mpq_res: Option<Res<crate::m2_loader::M2ModelCache>>,
    char_sections: Option<Res<CharSectionsIndex>>,
    item_display: Option<Res<ItemDisplayInfoIndex>>,
    world_db: Option<Res<crate::world_db::WorldDatabase>>,
    name_cache: Option<Res<crate::net_entities::NameCache>>,
    mut appearance: ResMut<LocalPlayerAppearance>,
    stats: Res<PlayerStats>,
    mut skin_state: ResMut<AvatarCompositeSkinState>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut body_materials: Query<&mut MeshMaterial3d<StandardMaterial>, With<crate::camera_follow::AvatarBodyMesh>>,
    avatar_roots: Query<Entity, With<AvatarModelRoot>>,
    mut mesh_materials: Query<&mut MeshMaterial3d<StandardMaterial>, Without<crate::camera_follow::AvatarBodyMesh>>,
    children_q: Query<&Children>,
    attached_props: Query<Entity, With<crate::avatar_equipment::AttachedWeaponProp>>,
    native_m2_parts: Query<Entity, With<crate::camera_follow::M2NativeAvatarMesh>>,
) {
    if avatar_roots.is_empty() {
        return;
    }

    let Some(cache) = mpq_res else { return };
    let Some(ref mpq) = cache.mpq_set else { return };
    // TSK-1293 : sans CharSections (client 4.4), la composition 3.3.5 ne rend rien : elle etait retentee a chaque image
    // (40 000 recompositions journalisees en une partie). La peau 4.4 vient du chemin HD (`personnages_hd`).
    if mpq.est_un_client_moderne() {
        // TSK-1292 : seul l'equipement affiche est suivi (objets visibles du serveur, sinon la liste des personnages,
        // tant que l'objet n'est pas connu).
        let initial = |slot: usize| appearance.initial_equipment.get(slot).map(|e| e.0).filter(|&d| d > 0);
        let mut equipe = [None; 19];
        for (slot, case) in equipe.iter_mut().enumerate() {
            *case = skin_state.transmog_display[slot].or_else(|| match stats.visible_item_entries[slot] {
                Some(0) => None,
                Some(entree) => name_cache.as_ref().and_then(|nc| nc.items.get(&entree)).map(|i| i.display_id).filter(|&d| d > 0).or_else(|| initial(slot)),
                None => initial(slot),
            });
        }
        // TSK-1410 : apparence changee par le serveur (barbier) : peau, visage, coiffure, couleur, pilosite.
        if let Some(b) = stats.player_bytes {
            let [peau, visage, coiffure, couleur] = b.to_le_bytes();
            let pilosite = stats.player_bytes_2.map_or(appearance.facial_hair, |x| (x & 0xFF) as u8);
            let actuelle = (appearance.skin, appearance.face, appearance.hair_style, appearance.hair_color, appearance.facial_hair);
            if actuelle != (peau, visage, coiffure, couleur, pilosite) {
                info!("[personnages HD] apparence changee : {actuelle:?} -> {:?}", (peau, visage, coiffure, couleur, pilosite));
                (appearance.skin, appearance.face, appearance.hair_style, appearance.hair_color, appearance.facial_hair) = (peau, visage, coiffure, couleur, pilosite);
            }
        }
        *APPARENCE_MODERNE.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((appearance.race, appearance.gender, appearance.class, [appearance.skin, appearance.face, appearance.hair_style, appearance.hair_color, appearance.facial_hair]));
        if !skin_state.equipement_moderne || equipe != skin_state.last_equipped_display_ids {
            info!("[personnages HD] equipement affiche : {equipe:?}");
            skin_state.last_equipped_display_ids = equipe;
            skin_state.equipement_moderne = true;
        }
        return;
    }
    let Some(sections) = char_sections else { return };
    let Some(display_idx) = item_display else { return };

    let mut current_equipped_display = [None; 19];
    for slot in 0..19 {
        let explicitly_cleared = stats.visible_item_entries[slot] == Some(0)
            || stats.equipped_items.get(slot).copied().flatten() == Some(0);

        current_equipped_display[slot] = skin_state.transmog_display[slot]
            .or_else(|| stats.visible_item_entries[slot]
            .and_then(|entry| {
                name_cache
                    .as_ref()
                    .and_then(|nc| nc.items.get(&entry))
                    .map(|info| info.display_id)
                    .or_else(|| world_db.as_ref().and_then(|db| db.get_item(entry)).map(|info| info.display_id))
            })
            .or_else(|| {
                stats.equipped_items.get(slot).copied().flatten().and_then(|guid| {
                    let entry_opt = name_cache.as_ref().and_then(|nc| {
                        nc.item_guid_to_entry.get(&guid)
                            .or_else(|| nc.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF)))
                            .copied()
                    });
                    entry_opt.and_then(|entry| {
                        name_cache.as_ref().and_then(|nc| nc.items.get(&entry)).map(|info| info.display_id)
                            .or_else(|| world_db.as_ref().and_then(|db| db.get_item(entry)).map(|info| info.display_id))
                    })
                })
            })
            .or_else(|| {
                if explicitly_cleared {
                    return None;
                }
                if slot < appearance.initial_equipment.len() && appearance.initial_equipment[slot].0 > 0 {
                    let direct_val = appearance.initial_equipment[slot].0;
                    if display_idx.get_textures(direct_val).is_some() {
                        Some(direct_val)
                    } else if let Some(info) = world_db.as_ref().and_then(|db| db.get_item(direct_val)) {
                        Some(info.display_id)
                    } else {
                        Some(direct_val)
                    }
                } else {
                    None
                }
            }));
    }

    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    appearance.race.hash(&mut hasher);
    appearance.gender.hash(&mut hasher);
    appearance.skin.hash(&mut hasher);
    appearance.face.hash(&mut hasher);
    appearance.hair_style.hash(&mut hasher);
    appearance.hair_color.hash(&mut hasher);
    appearance.facial_hair.hash(&mut hasher);
    current_equipped_display.hash(&mut hasher);
    let state_hash = hasher.finish();

    if state_hash != skin_state.last_appearance_hash || skin_state.composite_material.is_none() {
        info!("TSK-347: Recomposition de la texture d'avatar (race={}, gender={}, displays={:?})",
            appearance.race, appearance.gender, current_equipped_display);

        if let Some(composite_img) = build_character_composite_atlas(
            mpq,
            &sections,
            &display_idx,
            &appearance,
            &current_equipped_display,
        ) {
            let img_handle = images.add(composite_img);
            let mat_handle = materials.add(StandardMaterial {
                base_color_texture: Some(img_handle.clone()),
                perceptual_roughness: 0.9,
                metallic: 0.0,
                reflectance: 0.2,
                cull_mode: None,
                ..default()
            });

            skin_state.last_appearance_hash = state_hash;
            skin_state.last_equipped_display_ids = current_equipped_display;
            skin_state.composite_image = Some(img_handle);
            skin_state.composite_material = Some(mat_handle);
        }
    }

    if let Some(ref mat_handle) = skin_state.composite_material {
        // TSK-426 : application dynamique immédiate du matériau composite sur les maillages de corps M2-natifs
        for mut mat_3d in &mut body_materials {
            if mat_3d.0 != *mat_handle {
                mat_3d.0 = mat_handle.clone();
            }
        }

        // Repli / compatibilité GLB hérité
        for root in &avatar_roots {
            let mut stack = vec![root];
            while let Some(entity) = stack.pop() {
                if attached_props.contains(entity) || native_m2_parts.contains(entity) {
                    continue;
                }
                if let Ok(mut mat_3d) = mesh_materials.get_mut(entity) {
                    if mat_3d.0 != *mat_handle {
                        mat_3d.0 = mat_handle.clone();
                    }
                }
                if let Ok(children) = children_q.get(entity) {
                    for child in children {
                        stack.push(*child);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_orc_starting_gear_composite_atlas() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(ref mpq) = cache.mpq_set.clone() else { return; };
        let char_sections = CharSectionsIndex::load(mpq);
        let item_display = ItemDisplayInfoIndex::load(mpq);

        for gender in [0, 1] {
            let appearance = LocalPlayerAppearance {
                name: "TestOrc".to_string(),
                race: 2, // Orc
                gender,
                skin: 0,
                face: 0,
                hair_style: 0,
                hair_color: 0,
                facial_hair: 0,
                class: 1, // Warrior
                initial_equipment: [(0, 0); 23],
            };

            let mut equipped_displays = [None; 19];
            equipped_displays[4] = Some(1460); // Chest
            equipped_displays[6] = Some(1463); // Legs
            equipped_displays[7] = Some(1465); // Feet

            let img = build_character_composite_atlas(mpq, &char_sections, &item_display, &appearance, &equipped_displays);
            assert!(img.is_some(), "Atlas composite doit être généré avec succès pour gender={gender}");
            let image = img.unwrap();
            assert_eq!(image.data.as_ref().map(|d| d.len()), Some((512 * 512 * 4) as usize));
        }
    }

    /// TSK-1170 C04 (local) : une vraie peau composee (orc equipe) encodee en BC reste proche de
    /// l'originale ; ecart moyen par canal et part de texels a plus de 32 niveaux d'ecart.
    #[test]
    #[cfg(not(target_os = "android"))]
    fn tsk1170_une_vraie_peau_reste_fidele_en_bc() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(ref mpq) = cache.mpq_set.clone() else { return; };
        let (cs, id) = (CharSectionsIndex::load(mpq), ItemDisplayInfoIndex::load(mpq));
        let mut equip = [None; 19];
        equip[4] = Some(1460);
        equip[6] = Some(1463);
        equip[7] = Some(1465);
        let img = build_npc_composite_atlas(mpq, &cs, &id, quest3d_char::Personnalisation::par_defaut(2, 0), &equip).expect("atlas");
        let origine = img.data.clone().unwrap();
        let bc = crate::texture_sampler::compresser_en_bc(img);
        let format = match bc.texture_descriptor.format {
            bevy::render::render_resource::TextureFormat::Bc1RgbaUnormSrgb => quest3d_formats::blp::BlpFormat::Dxt1,
            bevy::render::render_resource::TextureFormat::Bc3RgbaUnormSrgb => quest3d_formats::blp::BlpFormat::Dxt5,
            f => panic!("format inattendu {f:?}"),
        };
        let d = quest3d_formats::blp::decoder_rgba8(format, bc.width(), bc.height(), bc.data.as_deref().unwrap());
        let ecarts: Vec<f64> = origine.iter().zip(&d).map(|(a, b)| (*a as f64 - *b as f64).abs()).collect();
        let moyen = ecarts.iter().sum::<f64>() / ecarts.len() as f64;
        let forts = ecarts.iter().filter(|e| **e > 32.0).count() as f64 / ecarts.len() as f64;
        println!("[TSK-1170] peau d'orc equipee {:?} : ecart moyen {moyen:.2}, {:.3} % de canaux a plus de 32", bc.texture_descriptor.format, forts * 100.0);
        assert!(moyen < 4.0 && forts < 0.01, "moyen {moyen}, forts {forts}");
    }

    #[test]
    fn test_npc_composite_atlas_generation() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(ref mpq) = cache.mpq_set.clone() else { return; };
        let char_sections = CharSectionsIndex::load(mpq);
        let item_display = ItemDisplayInfoIndex::load(mpq);

        let mut equip_displays = [None; 19];
        equip_displays[4] = Some(1460);
        equip_displays[6] = Some(1463);
        equip_displays[7] = Some(1465);

        let img = build_npc_composite_atlas(
            mpq,
            &char_sections,
            &item_display,
            quest3d_char::Personnalisation::par_defaut(2, 0), // Orc masculin, choix 0
            &equip_displays,
        );

        assert!(img.is_some(), "Atlas composite de PNJ doit être généré");
        let image = img.unwrap();
        let data = image.data.as_deref().expect("image data");
        assert_eq!(data.len(), (CANVAS_WIDTH * CANVAS_HEIGHT * 4) as usize);

        let px = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * CANVAS_WIDTH + x) * 4) as usize;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        let arm = px(10, 10);
        assert!(
            arm[0] > 0 || arm[1] > 0 || arm[2] > 0,
            "La peau du bras ne doit pas être noire pure"
        );
    }
}
