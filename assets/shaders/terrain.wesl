import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::view,
    mesh_view_bindings,
    mesh_view_types::FOG_MODE_OFF,
    shadows,
};
@if(DISTANCE_FOG)
import bevy_pbr::render::pbr_functions::apply_fog;

struct TerrainMaterial {
    light_dir: vec4<f32>,
    light_color: vec4<f32>,
    // TSK-923 : x = terme d'ambiance (0,28 de jour), suit l'eclairage ambiant de la scene.
    ambiance: vec4<f32>,
    // x = atlas slot count, y = per-chunk texture repeat (tiling) factor.
    params: vec4<f32>,
    // TSK-1415 : x = intensite du sable mouille (0 : coupe), y = bande au-dessus de l'eau, z = sous l'eau (yards).
    rive: vec4<f32>,
    // TSK-1415 : niveau d'eau de chaque chunk (`iy * 16 + ix`, quatre par vec4) ; -1e9 sans eau.
    eau: array<vec4<f32>, 64>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> terrain: TerrainMaterial;
// Vertical strip of `atlasCount` square layers, one per distinct texture
// used by this tile -- not a real WGPU texture array (a single loaded PNG
// asset can't easily become one), so layers are addressed by row instead.
@group(constants::MATERIAL_BIND_GROUP) @binding(1)
var atlas_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2)
var atlas_sampler: sampler;
// RGB = raw alpha of layers 1/2/3 (layer 0's weight is implicit).
@group(constants::MATERIAL_BIND_GROUP) @binding(3)
var alpha_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4)
var alpha_sampler: sampler;
// 16x16, one texel per chunk; RGBA = atlas slot index (as a 0-1 unorm
// byte) of that chunk's 4 layers.
@group(constants::MATERIAL_BIND_GROUP) @binding(5)
var layer_index_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6)
var layer_index_sampler: sampler;

// Samples atlas slot `slot` (0-based) at tiled UV `uv`, addressing the strip
// by row with safe derivative calculation (textureSampleGrad) and slot clamping
// so wrap-around derivatives never trigger mipmap bleed across slots.
fn sample_atlas(slot: f32, uv: vec2<f32>, atlas_count: f32) -> vec4<f32> {
    let ddx = dpdx(uv);
    let ddy = dpdy(uv);
    let ddx_atlas = vec2<f32>(ddx.x, ddx.y / atlas_count);
    let ddy_atlas = vec2<f32>(ddy.x, ddy.y / atlas_count);

    let u = fract(uv.x);
    // Clamp inside slot to prevent bilinear bleeding into adjacent atlas rows
    let v_in_slot = clamp(fract(uv.y), 0.5 / 256.0, 255.5 / 256.0);
    let row_uv = vec2<f32>(u, (slot + v_in_slot) / atlas_count);

    return textureSampleGrad(atlas_texture, atlas_sampler, row_uv, ddx_atlas, ddy_atlas);
}

// Bruit procédural pour ombres de nuages au sol
fn cloud_hash2(p: vec2<f32>) -> vec2<f32> {
    let p2 = vec2<f32>(
        dot(p, vec2<f32>(127.1, 311.7)),
        dot(p, vec2<f32>(269.5, 183.3))
    );
    return fract(sin(p2) * 43758.5453);
}

fn cloud_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = dot(cloud_hash2(i + vec2<f32>(0.0, 0.0)) * 2.0 - 1.0, f - vec2<f32>(0.0, 0.0));
    let b = dot(cloud_hash2(i + vec2<f32>(1.0, 0.0)) * 2.0 - 1.0, f - vec2<f32>(1.0, 0.0));
    let c = dot(cloud_hash2(i + vec2<f32>(0.0, 1.0)) * 2.0 - 1.0, f - vec2<f32>(0.0, 1.0));
    let d = dot(cloud_hash2(i + vec2<f32>(1.0, 1.0)) * 2.0 - 1.0, f - vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y) * 0.5 + 0.5;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let atlas_count = max(terrain.params.x, 1.0);
    let repeat = terrain.params.y;

    // `in.uv` spans the whole 16x16-chunk tile in [0,1); the low-res index
    // texture is nearest-sampled at the same UV to pick out this
    // fragment's chunk (one texel = one chunk, so no interpolation risk).
    let idx = textureSample(layer_index_texture, layer_index_sampler, in.uv) * 255.0;
    let slot0 = round(idx.r);
    let slot1 = round(idx.g);
    let slot2 = round(idx.b);
    let slot3 = round(idx.a);

    let a = textureSample(alpha_texture, alpha_sampler, in.uv).rgb;
    let w1 = a.r;
    let w2 = a.g;
    let w3 = a.b;
    let w0 = clamp(1.0 - (w1 + w2 + w3), 0.0, 1.0);

    // TSK-122 -- `repeat` is baked as a *per-chunk* tiling factor
    let tiled_uv = in.uv * repeat * 16.0;
    // TSK-1386 : `params.w` = 1 (Retail) : la couche dominante l'emporte, comme le client Retail sans `MTXP`
    // (wow.export `adt.fragment.shader` : poids * (1 - (max - poids)), puis normalisation).
    var p = vec4<f32>(w0, w1, w2, w3);
    if (terrain.params.w > 0.5) {
        let m = max(max(p.x, p.y), max(p.z, p.w));
        p = p * (vec4<f32>(1.0) - clamp(vec4<f32>(m) - p, vec4<f32>(0.0), vec4<f32>(1.0)));
        p = p / max(p.x + p.y + p.z + p.w, 1e-4);
    }
    var texel = sample_atlas(slot0, tiled_uv, atlas_count) * p.x;
    texel += sample_atlas(slot1, tiled_uv, atlas_count) * p.y;
    texel += sample_atlas(slot2, tiled_uv, atlas_count) * p.z;
    texel += sample_atlas(slot3, tiled_uv, atlas_count) * p.w;
    // TSK-1386 : couleurs de sommet MCCV (0,5 neutre ; x2 comme wow.export), presentes en Retail seulement.
    var teinte = vec3<f32>(1.0);
@if(VERTEX_COLORS)
    teinte = in.color.rgb * 2.0;
    // TSK-1415 : sable mouille des rives. Niveau d'eau du chunk du fragment (meme adressage que
    // `layer_index_texture`) ; bande pleine de -z/2 a +0,2 yard autour de l'eau, fondue jusqu'a -z et
    // +y, bord haut legerement ondule (clapot). Sans eau dans le chunk ni ses voisins : `mouille` = 0.
    let case_eau = clamp(vec2<i32>(floor(in.uv * 16.0)), vec2<i32>(0), vec2<i32>(15));
    let k_eau = u32(case_eau.y * 16 + case_eau.x);
    let niveau_eau = terrain.eau[k_eau / 4u][k_eau % 4u];
    let d_eau = in.world_position.y - niveau_eau;
    let clapot = 0.12 * sin(mesh_view_bindings::globals.time * 0.9 + (in.world_position.x + in.world_position.z) * 0.07);
    let bande_eau = (1.0 - smoothstep(0.2, max(terrain.rive.y, 0.3), d_eau - clapot))
        * smoothstep(-terrain.rive.z, -0.5 * terrain.rive.z, d_eau);
    let mouille = select(0.0, bande_eau * terrain.rive.x, niveau_eau > -1.0e8);
    let base = texel.rgb * teinte * (1.0 - 0.38 * mouille);
    // TSK-1386 : l'alpha des textures `_s` est leur brillance speculaire ; `params.z` en regle la force (0 : sans).
    let brillance = texel.a * terrain.params.z;

    // TSK-171 : Normale continue lissée par sommet (interpolée), éliminant les facettes polygonales
    var normal = normalize(in.world_normal);

    // Pseudo relief doux tiré du gradient de luminance de la texture (dérivées d'écran, cf. Mikkelsen 2010,
    // « Bump Mapping Unparametrized Surfaces on the GPU ») ; TSK-1451 : atténué entre 45 et 120 m.
    let dist = length(view.world_position.xyz - in.world_position.xyz);
    let bump_fade = 1.0 - clamp((dist - 45.0) / (120.0 - 45.0), 0.0, 1.0);
    // TSK-1202 : derivees hors du `if` : le WGSL du navigateur (Chrome) refuse dpdx/dpdy en flot non uniforme
    // (« must only be called from uniform control flow ») et le terrain n'etait pas dessine. Meme resultat.
    let world_dpdx = dpdx(in.world_position.xyz);
    let world_dpdy = dpdy(in.world_position.xyz);
    let luminance = dot(base, vec3<f32>(0.299, 0.587, 0.114));
    let d_lum_x = dpdx(luminance);
    let d_lum_y = dpdy(luminance);
    if bump_fade > 0.01 {
        let tangent = normalize(world_dpdx);
        let bitangent = normalize(world_dpdy);
        let bump_strength = 1.2 * bump_fade;
        let perturbed = normal - tangent * d_lum_x * bump_strength - bitangent * d_lum_y * bump_strength;
        normal = normalize(perturbed);
    }

    // Direction de la lumière directionnelle (synchronisée avec la shadow map)
    var L = terrain.light_dir.xyz;
    if (mesh_view_bindings::lights.n_directional_lights > 0u) {
        L = mesh_view_bindings::lights.directional_lights[0].direction_to_light;
    }
    let light_dir = normalize(L);
    let NdotL = max(dot(normal, light_dir), 0.0);

    // Échantillonnage de l'ombre portée directionnelle (CSM) des arbres, personnages, créatures et bâtiments :
    let view_z = dot(vec4<f32>(
        mesh_view_bindings::view.view_from_world[0].z,
        mesh_view_bindings::view.view_from_world[1].z,
        mesh_view_bindings::view.view_from_world[2].z,
        mesh_view_bindings::view.view_from_world[3].z
    ), in.world_position);
    var shadow: f32 = 1.0;
    if (mesh_view_bindings::lights.n_directional_lights > 0u) {
        shadow = shadows::fetch_directional_shadow(0u, in.world_position, normal, view_z, in.position.xy);
    }

    // Ombre portée des nuages qui défilent avec le vent :
    let cloud_wind = vec2<f32>(mesh_view_bindings::globals.time * 0.008, mesh_view_bindings::globals.time * 0.005);
    let cloud_uv = in.world_position.xz * 0.0035 + cloud_wind;
    let cloud_p = cloud_uv * 0.8;
    let c_noise = cloud_noise(cloud_p) * 0.65 + cloud_noise(cloud_p * 2.2 + vec2<f32>(1.7, 3.1)) * 0.35;
    let cloud_cov = smoothstep(0.38, 0.68, c_noise);
    let cloud_shadow = mix(1.0, 0.52, cloud_cov); // Atténuation nette sous les ombres de nuages

    // Shading WoW : lumière directe modulée par les ombres portées + lumière ambiante
    let direct_term = NdotL * shadow * cloud_shadow;
    let wrap_term = max(-dot(normal, light_dir), 0.0) * 0.15;
    let ambient_term = terrain.ambiance.x;

    // TSK-923 : le plancher suit l'ambiance (0,25 de jour), sinon la nuit restait aussi claire que le jour.
    let lit = clamp(direct_term + wrap_term + ambient_term, ambient_term * 0.9, 1.35);

    let vue = normalize(view.world_position.xyz - in.world_position.xyz);
    let n_dot_h = max(dot(normal, normalize(light_dir + vue)), 0.0);
    // TSK-1415 : reflet etroit du sable mouille, en plus de la brillance des textures `_s`.
    let speculaire = (pow(n_dot_h, 24.0) * brillance + pow(n_dot_h, 48.0) * 0.3 * mouille) * shadow * cloud_shadow;
    var color = vec4<f32>(base * terrain.light_color.rgb * lit + terrain.light_color.rgb * speculaire, 1.0);
    // TSK-923 : meme brouillard de distance que les M2 et WMO (`DistanceFog` de la camera).
@if(DISTANCE_FOG)
    if (mesh_view_bindings::fog.mode != FOG_MODE_OFF) {
        color = apply_fog(mesh_view_bindings::fog, color, in.world_position.xyz, view.world_position.xyz, in.position.xy);
    }
    return color;
}

