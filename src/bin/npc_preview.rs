//! TSK-375 : outil CLI autonome de validation visuelle des PNJs/créatures --
//! résout un `display_id` depuis les DBCs créatures, compose son atlas
//! humanoïde et son maillage M2 via les crates pures `quest3d-mpq`/`quest3d-char`
//! (aucune connexion serveur requise), rend une frame dans une fenêtre Bevy
//! et capture un screenshot à l'angle spécifié avant de quitter proprement.
//!
//! Usage : `cargo run --bin npc_preview -- --display-id 1310 [--angle 0|90|180|270] [--close-up] [--out screenshots/foo.png]`

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::app::AppExit;
use bevy::asset::RenderAssetUsages;
use bevy::light::{CascadeShadowConfigBuilder, GlobalAmbientLight};
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::view::screenshot::{save_to_disk, Screenshot};

use quest3d_formats::blp::decode_blp;
use quest3d_formats::dbc::DbcTable;
use quest3d_formats::m2::{BlendingMode, FullMeshGeometry, M2Model, M2Skin};
use quest3d_mpq::MpqSet;

use quest3d_char::{CharGeosetIndex, CharSectionsIndex, GeosetContext, ItemDisplayInfoIndex};

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();
    let list_humanoids = args.iter().any(|a| a == "--list-humanoids");
    let search_query = parse_flag_value(&args, "--search");
    let close_up = args.iter().any(|a| a == "--close-up");
    let angle_deg: f32 = parse_flag_value(&args, "--angle").and_then(|v| v.parse().ok()).unwrap_or(0.0);

    let display_id: u32 = match parse_flag_value(&args, "--display-id").and_then(|v| v.parse().ok()) {
        Some(id) => id,
        None if list_humanoids || search_query.is_some() => 0,
        None => {
            eprintln!("Usage: npc_preview --display-id <N> [--angle <deg>] [--close-up] [--out <path.png>]");
            eprintln!("       npc_preview --search <motif>  (recherche un display_id par nom de modèle M2)");
            eprintln!("       npc_preview --list-humanoids  (liste les display_id de PNJ humanoïdes disponibles)");
            std::process::exit(2);
        }
    };
    let out_path = parse_flag_value(&args, "--out").unwrap_or_else(|| format!("screenshots/npc_preview_{display_id}.png"));

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "npc_preview".into(),
                resolution: (800u32, 800u32).into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(PreviewConfig { display_id, out_path, list_humanoids, search_query, close_up, angle_deg })
        .add_systems(Startup, setup_scene)
        .add_systems(Update, (wait_and_screenshot, exit_after_screenshot))
        .run();
}

#[derive(Resource)]
struct PreviewConfig {
    display_id: u32,
    out_path: String,
    list_humanoids: bool,
    search_query: Option<String>,
    close_up: bool,
    angle_deg: f32,
}

#[derive(Resource)]
struct ExitTimer(Timer);

fn parse_flag_value(args: &[String], name: &str) -> Option<String> {
    for (i, arg) in args.iter().enumerate() {
        if arg == name {
            return args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
        }
        if let Some(v) = arg.strip_prefix(&format!("{name}=")) {
            return Some(v.to_string());
        }
    }
    None
}

fn setup_scene(
    mut commands: Commands,
    config: Res<PreviewConfig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(main_dir) = resolve_mpq_client_dir() else {
        eprintln!("npc_preview: aucun répertoire client MPQ trouvé");
        std::process::exit(1);
    };
    let mut extra_dirs = Vec::new();
    for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
        let loc_dir = main_dir.join(loc);
        if loc_dir.existe() && loc_dir.est_dossier() {
            extra_dirs.push(loc_dir);
        }
    }
    let mpq = match MpqSet::open(&main_dir, &extra_dirs) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("npc_preview: échec d'ouverture du MpqSet : {e}");
            std::process::exit(1);
        }
    };

    let dbcs = CreatureDbcs::load(&mpq);
    if let Some(ref q) = config.search_query {
        let query_lower = q.to_lowercase();
        if let Some(t) = &dbcs.display_info {
            for i in 0..t.record_count {
                if let Some(row) = t.get_row_by_index(i) {
                    let did = row.get_u32(0);
                    if let Some((model_path, tex, _)) = dbcs.resolve(did) {
                        let path_lower = model_path.to_lowercase();
                        let tex_lower = tex.as_deref().unwrap_or("").to_lowercase();
                        if path_lower.contains(&query_lower) || tex_lower.contains(&query_lower) {
                            println!("display_id={did} -> model='{model_path}' tex='{:?}'", tex);
                        }
                    }
                }
            }
        }
        std::process::exit(0);
    }
    if config.list_humanoids {
        if let Some(t) = &dbcs.display_info {
            for i in 0..t.record_count {
                if let Some(row) = t.get_row_by_index(i) {
                    let extra_id = row.get_u32(3);
                    if let Some(extra) = dbcs.humanoid_extra_info.get(&extra_id) {
                        println!("humanoid display_id={} race={} sex={} hair={} facial={} extra_id={extra_id}", row.get_u32(0), extra.race_id, extra.sex_id, extra.hair_style_id, extra.facial_hair_id);
                    }
                }
            }
        }
        std::process::exit(0);
    }
    let Some((model_path, tex_override, extra_info)) = dbcs.resolve(config.display_id) else {
        eprintln!("npc_preview: display_id {} introuvable dans CreatureDisplayInfo.dbc", config.display_id);
        std::process::exit(1);
    };
    println!("npc_preview: display_id={} -> model='{model_path}' extra={:?}", config.display_id, extra_info.as_ref().map(|e| (e.race_id, e.sex_id, e.hair_style_id, e.facial_hair_id)));

    let norm_path = normalize_m2_path(&model_path);
    let Some(m2_bytes) = mpq.read(&norm_path) else {
        eprintln!("npc_preview: modèle introuvable dans les MPQ : '{norm_path}'");
        std::process::exit(1);
    };
    let m2 = match M2Model::parse(&m2_bytes) {
        Ok(m2) => m2,
        Err(e) => {
            eprintln!("npc_preview: échec de parsing M2 '{norm_path}' : {e}");
            std::process::exit(1);
        }
    };
    let skin = if let Some(ref embedded) = m2.embedded_skin {
        embedded.clone()
    } else {
        let skin_path = get_skin_path_for_m2(&norm_path);
        let Some(skin_bytes) = mpq.read(&skin_path) else {
            eprintln!("npc_preview: skin introuvable : '{skin_path}'");
            std::process::exit(1);
        };
        match M2Skin::parse(&skin_bytes) {
            Ok(skin) => skin,
            Err(e) => {
                eprintln!("npc_preview: échec de parsing Skin '{skin_path}' : {e}");
                std::process::exit(1);
            }
        }
    };

    let char_sections = CharSectionsIndex::load(&mpq);
    let item_display_index = ItemDisplayInfoIndex::load(&mpq);
    let char_geosets = CharGeosetIndex::load(&mpq);

    let (parts, (min_pos, max_pos)) = build_preview_parts(
        &mpq,
        &m2,
        &skin,
        &norm_path,
        tex_override.as_deref(),
        extra_info.as_ref(),
        &char_sections,
        &item_display_index,
        &char_geosets,
        &mut meshes,
        &mut materials,
        &mut images,
    );
    println!("npc_preview: {} sous-maillages instanciés pour '{}' (AABB min={:?} max={:?})", parts.len(), norm_path, min_pos, max_pos);

    commands.spawn((
        Transform::default(),
        Visibility::default(),
    )).with_children(|parent| {
        for (mesh, mat) in parts {
            parent.spawn((
                Mesh3d(mesh),
                MeshMaterial3d(mat),
            ));
        }
    });

    let height = (max_pos.y - min_pos.y).max(0.5);
    let center = (min_pos + max_pos) * 0.5;

    let target_look = if config.close_up {
        Vec3::new(center.x, max_pos.y - height * 0.12, center.z) // Focus tête / visage
    } else {
        center // Focus corps entier
    };
    let cam_dist = if config.close_up {
        (height * 0.35).clamp(0.5, 1.2)
    } else {
        height * 1.5
    };

    let rad = config.angle_deg.to_radians();
    let cam_pos = target_look + Vec3::new(cam_dist * rad.cos(), 0.0, cam_dist * rad.sin());
    println!("npc_preview: target_look={:?} cam_pos={:?} cam_dist={cam_dist}", target_look, cam_pos);
    commands.spawn((
        Camera3d::default(),
        Transform::from_translation(cam_pos).looking_at(target_look, Vec3::Y),
    ));

    commands.spawn((
        DirectionalLight {
            illuminance: 9000.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(3.0, 5.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
        CascadeShadowConfigBuilder::default().build(),
    ));
    commands.insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 500.0, ..default() });
    commands.insert_resource(ExitTimer(Timer::from_seconds(0.5, TimerMode::Once)));
}

fn wait_and_screenshot(
    mut commands: Commands,
    time: Res<Time>,
    timer: Option<ResMut<ExitTimer>>,
    config: Res<PreviewConfig>,
    mut captured: Local<bool>,
) {
    if *captured {
        return;
    }
    let Some(mut timer) = timer else { return; };
    timer.0.tick(time.delta());
    if timer.0.is_finished() {
        *captured = true;
        if let Some(dir) = std::path::Path::new(&config.out_path).parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(dir);
        }
        println!("npc_preview: capture -> {}", config.out_path);
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(config.out_path.clone()));
    }
}

fn exit_after_screenshot(
    time: Res<Time>,
    timer: Option<Res<ExitTimer>>,
    mut exit: MessageWriter<AppExit>,
    mut elapsed_since_capture: Local<Option<f32>>,
) {
    let Some(timer) = timer else { return };
    if !timer.0.is_finished() {
        return;
    }
    let t = elapsed_since_capture.get_or_insert(0.0);
    *t += time.delta_secs();
    if *t > 0.8 {
        exit.write(AppExit::Success);
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
fn build_preview_parts(
    mpq: &MpqSet,
    m2: &M2Model,
    skin: &M2Skin,
    norm_path: &str,
    tex_override: Option<&str>,
    extra_info: Option<&HumanoidExtraInfo>,
    char_sections: &CharSectionsIndex,
    item_display_index: &ItemDisplayInfoIndex,
    char_geosets: &CharGeosetIndex,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> (Vec<(Handle<Mesh>, Handle<StandardMaterial>)>, (Vec3, Vec3)) {
    let mut parts = Vec::new();
    let mut min_pos = Vec3::splat(f32::MAX);
    let mut max_pos = Vec3::splat(f32::MIN);
    let is_humanoid_model = norm_path.len() >= 10 && norm_path[..10].eq_ignore_ascii_case("Character\\");
    let deduced_race_gender = deduce_race_and_gender_from_path(norm_path);

    let npc_composite_handle = if let Some(extra) = extra_info {
        let effective_race = deduced_race_gender.map(|(r, _)| r).unwrap_or(extra.race_id);
        let personnalisation = quest3d_char::Personnalisation { race: effective_race, ..extra.personnalisation() };
        quest3d_char::build_npc_composite_atlas(mpq, char_sections, item_display_index, personnalisation, &extra.equipped_display_ids).map(|atlas| raw_atlas_to_bevy_image(&atlas, images))
    } else if is_humanoid_model {
        let (race, sex) = deduced_race_gender.unwrap_or((1, 0));
        quest3d_char::build_npc_composite_atlas(
            mpq,
            char_sections,
            item_display_index,
            quest3d_char::Personnalisation::par_defaut(race, sex),
            &[],
        ).map(|atlas| raw_atlas_to_bevy_image(&atlas, images))
    } else {
        None
    };

    let hair_texture_handle = extra_info.and_then(|extra| {
        let resolved = char_sections.resolve(extra.personnalisation());
        if !resolved.hair.is_empty() {
            load_texture_named(mpq, &resolved.hair, norm_path, images)
        } else {
            None
        }
    });

    let effective_override = tex_override.or_else(|| default_character_skin_for_path(norm_path));
    let selected_geosets = is_humanoid_model.then(|| {
        let (race, sex, hair_id, facial_id) = extra_info
            .map(|e| (e.race_id, e.sex_id, e.hair_style_id, e.facial_hair_id))
            .or_else(|| deduced_race_gender.map(|(r, g)| (r, g, 0, 0)))
            .unwrap_or((1, 0, 0, 0));
        let hair = char_geosets.selected_hair_scalp(race, sex, hair_id);
        let facial = char_geosets.selected_facial(race, sex, facial_id);
        (hair, facial)
    });

    // TSK-1429 : gants, manches et robe selon l'equipement (meme regle que `M2ModelCache`).
    let equipement = extra_info
        .map(|e| item_display_index.geosets_d_equipement(&e.equipped_display_ids, |id| skin.submeshes.iter().any(|s| s.id == id)))
        .unwrap_or_default();

    let has_tabard = extra_info.map(|e| e.equipped_display_ids[18].is_some()).unwrap_or(false);
    // TSK-1035 : emplacement 5 = ceinture.
    let belt_geoset = extra_info
        .and_then(|e| e.equipped_display_ids[5])
        .and_then(|disp| item_display_index.geoset_groups.get(&disp).copied())
        .and_then(|g| quest3d_char::belt_geoset_for(g[0]));

    for batch in &skin.batches {
        let submesh_idx = batch.skin_section_index as usize;
        if let Some(sub) = skin.submeshes.get(submesh_idx) {
            let ctx = GeosetContext {
                has_cape_texture: false,
                equipement,
                has_tabard,
                bare_npc: is_humanoid_model && extra_info.is_none(),
                selected: selected_geosets,
                belt_geoset,
            };
            if !quest3d_char::should_render_geoset(sub.id, &ctx) {
                continue;
            }
        }

        let tex_entry = m2.texture_lookup_table.get(batch.texture_combo_index as usize).and_then(|&idx| m2.textures.get(idx as usize));
        let geoset_group = skin.submeshes.get(submesh_idx).map(|s| s.id / 100).unwrap_or(0);
        if tex_entry.map(|t| t.texture_type == 8).unwrap_or(false) && geoset_group == 0 {
            continue;
        }

        let Some(sub_geo) = m2.extract_submesh_geometry(skin, submesh_idx) else { continue };
        for p in &sub_geo.positions {
            let bevy_p = Vec3::new(p[0], p[2], -p[1]);
            min_pos = min_pos.min(bevy_p);
            max_pos = max_pos.max(bevy_p);
        }
        let mesh = build_bevy_mesh(&FullMeshGeometry {
            positions: sub_geo.positions,
            normals: sub_geo.normals,
            uvs: sub_geo.uvs,
            uv2s: sub_geo.uv2s,
            bone_weights: sub_geo.bone_weights,
            bone_indices: sub_geo.bone_indices,
            indices: sub_geo.indices,
        }, false);
        let mesh_handle = meshes.add(mesh);

        let (tex_filename, direct_image_handle): (Option<String>, Option<Handle<Image>>) = match tex_entry {
            Some(t) if matches!(t.texture_type, 1 | 11 | 12 | 13) => {
                if let Some(ref h) = npc_composite_handle {
                    (None, Some(h.clone()))
                } else if effective_override.is_some() {
                    (effective_override.map(|s| s.to_string()), None)
                } else if !t.filename.is_empty() {
                    (Some(t.filename.clone()), None)
                } else {
                    (None, None)
                }
            }
            Some(t) if !t.filename.is_empty() => (Some(t.filename.clone()), None),
            Some(t) if t.texture_type == 6 => {
                if let Some(ref h) = hair_texture_handle {
                    (None, Some(h.clone()))
                } else if let Some(extra) = extra_info {
                    (Some(format!(r"Character\{}\Hair00_00.blp", race_folder_name(extra.race_id))), None)
                } else if let Some((race, _)) = deduced_race_gender {
                    (Some(format!(r"Character\{}\Hair00_00.blp", race_folder_name(race))), None)
                } else {
                    (Some(r"Character\Orc\Hair00_00.blp".to_string()), None)
                }
            }
            Some(t) if t.texture_type == 8 => {
                if geoset_group == 7 {
                    if let Some(ref h) = npc_composite_handle {
                        (None, Some(h.clone()))
                    } else if let Some(extra) = extra_info {
                        (Some(format!(r"Character\{}\Skin00_00.blp", race_folder_name(extra.race_id))), None)
                    } else if let Some((race, _)) = deduced_race_gender {
                        (Some(format!(r"Character\{}\Skin00_00.blp", race_folder_name(race))), None)
                    } else {
                        (effective_override.map(|s| s.to_string()), None)
                    }
                } else if let Some(ref h) = hair_texture_handle {
                    (None, Some(h.clone()))
                } else if let Some(extra) = extra_info {
                    (Some(format!(r"Character\{}\Hair00_00.blp", race_folder_name(extra.race_id))), None)
                } else {
                    (Some(r"Character\Orc\Hair00_00.blp".to_string()), None)
                }
            }
            _ => (effective_override.map(|s| s.to_string()), None),
        };

        let image_handle = if let Some(h) = direct_image_handle {
            Some(h)
        } else if let Some(ref fname) = tex_filename {
            load_texture_named(mpq, fname, norm_path, images)
                .or_else(|| effective_override.and_then(|ov| load_texture_named(mpq, ov, norm_path, images)))
        } else if let Some(ov) = effective_override {
            load_texture_named(mpq, ov, norm_path, images)
        } else {
            None
        };

        let render_flags = m2.render_flags.get(batch.material_index as usize);
        let standard_mat = build_standard_material_with_flags(render_flags, image_handle);
        let material_handle = materials.add(standard_mat);
        parts.push((mesh_handle, material_handle));
    }

    if min_pos.x > max_pos.x {
        min_pos = Vec3::ZERO;
        max_pos = Vec3::new(1.0, 2.0, 1.0);
    }

    (parts, (min_pos, max_pos))
}

fn raw_atlas_to_bevy_image(atlas: &quest3d_char::RawRgbaAtlas, images: &mut Assets<Image>) -> Handle<Image> {
    let image = Image::new(
        Extent3d { width: atlas.width, height: atlas.height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        atlas.data.clone(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    images.add(image)
}

fn load_texture_named(mpq: &MpqSet, tex_filename: &str, model_path: &str, images: &mut Assets<Image>) -> Option<Handle<Image>> {
    let mut candidates = vec![
        tex_filename.to_string(),
        format!("{tex_filename}.blp"),
        format!(r"Textures\BakedNpcTextures\{tex_filename}"),
        format!(r"Textures\BakedNpcTextures\{tex_filename}.blp"),
        format!(r"Textures\{tex_filename}"),
        format!(r"Textures\{tex_filename}.blp"),
    ];
    if let Some(dir) = get_directory(model_path) {
        candidates.push(format!(r"{dir}\{tex_filename}"));
        candidates.push(format!(r"{dir}\{tex_filename}.blp"));
    }

    for cand in candidates {
        let norm_cand = cand.replace('/', "\\");
        if let Some(blp_bytes) = mpq.read(&norm_cand) {
            if let Ok((rgba_data, width, height)) = decode_blp(&blp_bytes) {
                let image = Image::new(
                    Extent3d { width, height, depth_or_array_layers: 1 },
                    TextureDimension::D2,
                    rgba_data,
                    TextureFormat::Rgba8UnormSrgb,
                    RenderAssetUsages::default(),
                );
                return Some(images.add(image));
            }
        }
    }
    None
}

fn get_directory(path: &str) -> Option<&str> {
    let norm = path.trim_end_matches(['/', '\\']);
    let last_sep = norm.rfind(['/', '\\'])?;
    Some(&norm[..last_sep])
}

fn build_bevy_mesh(geo: &FullMeshGeometry, _has_bones: bool) -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let positions: Vec<[f32; 3]> = geo.positions.iter().map(|p| [p[0], p[2], -p[1]]).collect();
    let normals: Vec<[f32; 3]> = geo.normals.iter().map(|n| [n[0], n[2], -n[1]]).collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    if !normals.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    }
    if !geo.uvs.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, geo.uvs.clone());
    }
    if !geo.indices.is_empty() {
        mesh.insert_indices(Indices::U32(geo.indices.clone()));
    }
    mesh
}

fn build_standard_material_with_flags(render_flags: Option<&quest3d_formats::m2::M2RenderFlags>, texture: Option<Handle<Image>>) -> StandardMaterial {
    let is_unlit = render_flags.map(|rf| rf.is_unlit()).unwrap_or(false);
    let is_two_sided = render_flags.map(|rf| rf.is_two_sided()).unwrap_or(true);
    let mode = render_flags.map(|rf| rf.mode()).unwrap_or(BlendingMode::Opaque);

    let alpha_mode = if texture.is_none() && !matches!(mode, BlendingMode::Additive | BlendingMode::BlendAdd | BlendingMode::Modulate | BlendingMode::Modulate2x) {
        AlphaMode::Opaque
    } else {
        match mode {
            BlendingMode::AlphaTesting => AlphaMode::Mask(0.5),
            BlendingMode::AlphaBlend => AlphaMode::Blend,
            BlendingMode::Additive | BlendingMode::BlendAdd | BlendingMode::Modulate | BlendingMode::Modulate2x => AlphaMode::Add,
            _ => AlphaMode::Opaque,
        }
    };
    let unlit = is_unlit || matches!(mode, BlendingMode::Additive | BlendingMode::BlendAdd);
    let depth_bias = match alpha_mode { AlphaMode::Add | AlphaMode::Blend => 1.0, _ => 0.0 };

    StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: texture,
        perceptual_roughness: 0.85,
        reflectance: 0.15,
        cull_mode: if is_two_sided { None } else { Some(bevy::render::render_resource::Face::Back) },
        alpha_mode,
        unlit,
        depth_bias,
        ..default()
    }
}

fn normalize_m2_path(raw: &str) -> String {
    let mut s = raw.trim().replace('/', "\\");
    let lower = s.to_ascii_lowercase();
    if lower.ends_with(".mdx") || lower.ends_with(".mdl") {
        s.truncate(s.len() - 4);
        s.push_str(".m2");
    } else if !lower.ends_with(".m2") {
        s.push_str(".m2");
    }
    s
}

fn get_skin_path_for_m2(m2_path: &str) -> String {
    let norm = normalize_m2_path(m2_path);
    if norm.to_ascii_lowercase().ends_with(".m2") {
        format!("{}00.skin", &norm[..norm.len() - 3])
    } else {
        format!("{norm}00.skin")
    }
}

fn race_folder_name(race: u8) -> &'static str {
    match race {
        1 => "Human", 2 => "Orc", 3 => "Dwarf", 4 => "NightElf", 5 => "Scourge",
        6 => "Tauren", 7 => "Gnome", 8 => "Troll", 10 => "BloodElf", 11 => "Draenei",
        _ => "Human",
    }
}

fn deduce_race_and_gender_from_path(norm_path: &str) -> Option<(u8, u8)> {
    let lower = norm_path.to_ascii_lowercase();
    let race = if lower.contains(r"character\human") { 1 }
        else if lower.contains(r"character\orc") { 2 }
        else if lower.contains(r"character\dwarf") { 3 }
        else if lower.contains(r"character\nightelf") { 4 }
        else if lower.contains(r"character\scourge") { 5 }
        else if lower.contains(r"character\tauren") { 6 }
        else if lower.contains(r"character\gnome") { 7 }
        else if lower.contains(r"character\troll") { 8 }
        else if lower.contains(r"character\bloodelf") { 10 }
        else if lower.contains(r"character\draenei") { 11 }
        else { return None };
    let gender = if lower.contains("female") { 1 } else { 0 };
    Some((race, gender))
}

fn default_character_skin_for_path(norm_path: &str) -> Option<&'static str> {
    let (race, gender) = deduce_race_and_gender_from_path(norm_path)?;
    let folder = race_folder_name(race);
    Some(match (folder, gender) {
        ("Orc", 0) => r"Character\Orc\Male\OrcMaleSkin00_00.blp",
        ("Orc", _) => r"Character\Orc\Female\OrcFemaleSkin00_00.blp",
        ("Troll", 0) => r"Character\Troll\Male\TrollMaleSkin00_00.blp",
        ("Troll", _) => r"Character\Troll\Female\TrollFemaleSkin00_00.blp",
        ("Tauren", 0) => r"Character\Tauren\Male\TaurenMaleSkin00_00.blp",
        ("Tauren", _) => r"Character\Tauren\Female\TaurenFemaleSkin00_00.blp",
        ("Scourge", 0) => r"Character\Scourge\Male\ScourgeMaleSkin00_00.blp",
        ("Scourge", _) => r"Character\Scourge\Female\ScourgeFemaleSkin00_00.blp",
        ("Human", 0) => r"Character\Human\Male\HumanMaleSkin00_00.blp",
        ("Human", _) => r"Character\Human\Female\HumanFemaleSkin00_00.blp",
        ("Dwarf", 0) => r"Character\Dwarf\Male\DwarfMaleSkin00_00.blp",
        ("Dwarf", _) => r"Character\Dwarf\Female\DwarfFemaleSkin00_00.blp",
        ("Gnome", 0) => r"Character\Gnome\Male\GnomeMaleSkin00_00.blp",
        ("Gnome", _) => r"Character\Gnome\Female\GnomeFemaleSkin00_00.blp",
        ("NightElf", 0) => r"Character\NightElf\Male\NightElfMaleSkin00_00.blp",
        ("NightElf", _) => r"Character\NightElf\Female\NightElfFemaleSkin00_00.blp",
        ("BloodElf", 0) => r"Character\BloodElf\Male\BloodElfMaleSkin00_00.blp",
        ("BloodElf", _) => r"Character\BloodElf\Female\BloodElfFemaleSkin00_00.blp",
        ("Draenei", 0) => r"Character\Draenei\Male\DraeneiMaleSkin00_00.blp",
        ("Draenei", _) => r"Character\Draenei\Female\DraeneiFemaleSkin00_00.blp",
        _ => return None,
    })
}

struct HumanoidExtraInfo {
    race_id: u8,
    sex_id: u8,
    skin_color_id: u8,
    face_id: u8,
    hair_style_id: u8,
    hair_color_id: u8,
    facial_hair_id: u8,
    equipped_display_ids: [Option<u32>; 19],
}

impl HumanoidExtraInfo {
    fn personnalisation(&self) -> quest3d_char::Personnalisation {
        quest3d_char::Personnalisation {
            race: self.race_id,
            sexe: self.sex_id,
            peau: self.skin_color_id,
            visage: self.face_id,
            coiffure: self.hair_style_id,
            couleur_cheveux: self.hair_color_id,
            pilosite: self.facial_hair_id,
        }
    }
}

struct CreatureDbcs {
    display_info: Option<DbcTable>,
    model_data: Option<DbcTable>,
    humanoid_extra_info: std::collections::HashMap<u32, HumanoidExtraInfo>,
}

impl CreatureDbcs {
    fn load(mpq: &MpqSet) -> Self {
        let display_info = mpq.read(r"DBFilesClient\CreatureDisplayInfo.dbc").and_then(|b| DbcTable::parse(&b).ok());
        let model_data = mpq.read(r"DBFilesClient\CreatureModelData.dbc").and_then(|b| DbcTable::parse(&b).ok());
        let display_info_extra = mpq.read(r"DBFilesClient\CreatureDisplayInfoExtra.dbc").and_then(|b| DbcTable::parse(&b).ok());

        let mut humanoid_extra_info = std::collections::HashMap::new();
        if let Some(ref extra_table) = display_info_extra {
            for i in 0..extra_table.record_count {
                if let Some(row) = extra_table.get_row_by_index(i) {
                    let extra_id = row.get_u32(0);
                    let race_id = row.get_u32(1) as u8;
                    let sex_id = row.get_u32(2) as u8;
                    let skin_color_id = row.get_u32(3) as u8;
                    let face_id = row.get_u32(4) as u8;
                    let hair_style_id = row.get_u32(5) as u8;
                    let hair_color_id = row.get_u32(6) as u8;
                    let facial_hair_id = row.get_u32(7) as u8;

                    let mut equipped = [None; 19];
                    for slot in 0..11 {
                        let disp = row.get_u32(8 + slot);
                        if disp > 0 {
                            let mapped_slot = match slot {
                                0 => 0, 1 => 2, 2 => 3, 3 => 4, 4 => 5, 5 => 6,
                                6 => 7, 7 => 8, 8 => 9, 9 => 18, 10 => 14, _ => 0,
                            };
                            if mapped_slot < 19 {
                                equipped[mapped_slot] = Some(disp);
                            }
                        }
                    }

                    humanoid_extra_info.insert(
                        extra_id,
                        HumanoidExtraInfo {
                            race_id,
                            sex_id,
                            skin_color_id,
                            face_id,
                            hair_style_id,
                            hair_color_id,
                            facial_hair_id,
                            equipped_display_ids: equipped,
                        },
                    );
                }
            }
        }

        Self { display_info, model_data, humanoid_extra_info }
    }

    fn resolve(&self, display_id: u32) -> Option<(String, Option<String>, Option<HumanoidExtraInfo>)> {
        let t = self.display_info.as_ref()?;
        let row = t.get_row(display_id)?;
        let model_id = row.get_u32(1);
        let extra_id = row.get_u32(3);
        let tex_override = row.get_string(6).to_string();

        let model_path = self.model_data.as_ref()
            .and_then(|md| md.get_row(model_id))
            .map(|r| r.get_string(2).to_string())
            .unwrap_or_else(|| match model_id {
                1 => r"Character\Human\Male\HumanMale.m2",
                2 => r"Character\Orc\Male\OrcMale.m2",
                3 => r"Character\Dwarf\Male\DwarfMale.m2",
                4 => r"Character\NightElf\Female\NightElfFemale.m2",
                5 => r"Character\Undead\Male\UndeadMale.m2",
                6 => r"Character\Tauren\Male\TaurenMale.m2",
                7 => r"Character\Gnome\Female\GnomeFemale.m2",
                8 => r"Character\Troll\Male\TrollMale.m2",
                10 => r"Character\BloodElf\Male\BloodElfMale.m2",
                11 => r"Character\Draenei\Female\DraeneiFemale.m2",
                49 => r"Character\Human\Female\HumanFemale.m2",
                51 => r"Character\Orc\Female\OrcFemale.m2",
                _ => r"Character\Human\Male\HumanMale.m2",
            }.to_string());

        let extra_info = if extra_id > 0 {
            self.humanoid_extra_info.get(&extra_id).map(|e| HumanoidExtraInfo {
                race_id: e.race_id,
                sex_id: e.sex_id,
                skin_color_id: e.skin_color_id,
                face_id: e.face_id,
                hair_style_id: e.hair_style_id,
                hair_color_id: e.hair_color_id,
                facial_hair_id: e.facial_hair_id,
                equipped_display_ids: e.equipped_display_ids,
            })
        } else {
            None
        };

        Some((model_path, (!tex_override.is_empty()).then_some(tex_override), extra_info))
    }
}

fn mpq_client_candidates() -> Vec<std::path::PathBuf> {
    if let Ok(v) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") {
        return vec![std::path::PathBuf::from(v)];
    }
    [
        &quest3d_mpq::wow("clients/Wotlk - 3/World of Warcraft HD/Data"),
        &quest3d_mpq::wow("clients/Capybara WoW v1181 HD v3 2/Game/Data"),
        &quest3d_mpq::wow("Data"),
        "./Data",
        "/Applications/World of Warcraft/Data",
    ]
    .into_iter()
    .map(std::path::PathBuf::from)
    .collect()
}

fn resolve_mpq_client_dir() -> Option<std::path::PathBuf> {
    mpq_client_candidates().into_iter().find(|p| p.existe() && p.est_dossier())
}




