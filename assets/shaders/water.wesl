// Eau de Quest3D : Fresnel (TSK-011), profondeur par alpha de sommet (TSK-742), lumiere du monde
// (TSK-923) ; TSK-966 : houle de sommet, normales ondulantes, reflet du soleil, profondeur lue dans
// la prepasse (refraction, ecume de rive), lave emissive, vase mate.

import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, decompress_vertex},
    mesh_functions,
    view_transformations::{position_world_to_clip, depth_ndc_to_view_z},
    mesh_view_bindings::{view, globals},
    mesh_view_bindings as view_bindings,
    mesh_view_types::FOG_MODE_OFF,
};
@if(DISTANCE_FOG)
import bevy_pbr::render::pbr_functions::apply_fog;
@if(DEPTH_PREPASS)
import bevy_pbr::prepass::utils::prepass_depth;

struct WaterMaterial {
    base_color: vec4<f32>,
    reflect_color: vec4<f32>,
    // TSK-923 : couleur et intensite de la lumiere du monde (soleil, nuit, meteo).
    light_color: vec4<f32>,
    // TSK-966 : famille (0 eau, 1 ocean, 2 lave, 3 vase), amplitude de houle (yd), vitesse, qualite (0..2).
    params: vec4<f32>,
    // TSK-966 : direction vers le soleil (xyz), intensite du reflet (w).
    sun_dir: vec4<f32>,
    // TSK-966 (fin) : texture d'eau liee (x), reflet planaire lie (y), echelle des ondulations (z).
    options: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> water: WaterMaterial;
@group(constants::MATERIAL_BIND_GROUP) @binding(1)
var ondulations_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2)
var ondulations_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3)
var reflet_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4)
var reflet_sampler: sampler;

// Houle : deux ondes croisees et une petite ondulation ; rend (hauteur, dh/dx, dh/dz).
fn houle(p: vec2<f32>, t: f32) -> vec3<f32> {
    let a = water.params.y;
    let v = water.params.z;
    let k1 = vec2<f32>(0.21, 0.13);
    let k2 = vec2<f32>(-0.09, 0.27);
    let k3 = vec2<f32>(0.9, 0.7);
    let p1 = dot(p, k1) + t * 0.9 * v;
    let p2 = dot(p, k2) + t * 0.7 * v;
    let p3 = dot(p, k3) + t * 2.1 * v;
    let h = a * (sin(p1) * 0.55 + sin(p2) * 0.35 + sin(p3) * 0.1);
    let dx = a * (cos(p1) * 0.55 * k1.x + cos(p2) * 0.35 * k2.x + cos(p3) * 0.1 * k3.x);
    let dz = a * (cos(p1) * 0.55 * k1.y + cos(p2) * 0.35 * k2.y + cos(p3) * 0.1 * k3.y);
    return vec3<f32>(h, dx, dz);
}

@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    var out: VertexOutput;
    // Bevy 0.20 : les attributs peuvent arriver compresses ; `decompress_vertex` rend les valeurs.
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
    var world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    var normal = vec3<f32>(0.0, 1.0, 0.0);
@if(VERTEX_NORMALS)
    normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, vertex_in.instance_index);
    if (water.params.w >= 1.0 && water.params.y > 0.0) {
        let h = houle(world_position.xz, globals.time);
        world_position.y = world_position.y + h.x;
        normal = normalize(vec3<f32>(-h.y, 1.0, -h.z));
    }
    out.world_position = world_position;
    out.position = position_world_to_clip(world_position.xyz);
    out.world_normal = normal;
@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;
@if(VERTEX_COLORS)
    out.color = vertex.color;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_in.instance_index;
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let famille = water.params.x;
    let qualite = water.params.w;
    var normal = normalize(in.world_normal);
    // Ondulations fines a la surface (qualite >= 1), en plus de la houle de sommet.
    if (qualite >= 1.0) {
        let t = globals.time * water.params.z;
        let p = in.world_position.xz;
        let r = vec2<f32>(sin(p.x * 2.3 + t * 1.7) * cos(p.y * 1.9 - t * 1.3), cos(p.x * 1.7 - t * 1.1) * sin(p.y * 2.7 + t * 1.9)) * 0.08 * min(water.params.y * 4.0 + 0.25, 1.0);
        normal = normalize(normal + vec3<f32>(r.x, 0.0, r.y));
    }
    // TSK-966 (fin) : la texture d'eau du client, defilante dans deux directions, perturbe la
    // normale par son gradient de luminance (les `lake_a.*` sont des cartes de lumiere animees).
    if (water.options.x > 0.5 && qualite >= 1.0 && famille < 1.5) {
        let echelle = max(water.options.z, 1.0);
        let t = globals.time * water.params.z * 0.05;
        let uv1 = in.world_position.xz / echelle + vec2<f32>(t, t * 0.6);
        let uv2 = in.world_position.xz / (echelle * 0.7) - vec2<f32>(t * 0.8, t * 0.3);
        let pas = 1.0 / 64.0;
        let l = textureSample(ondulations_texture, ondulations_sampler, uv1).r + textureSample(ondulations_texture, ondulations_sampler, uv2).r;
        let lx = textureSample(ondulations_texture, ondulations_sampler, uv1 + vec2<f32>(pas, 0.0)).r + textureSample(ondulations_texture, ondulations_sampler, uv2 + vec2<f32>(pas, 0.0)).r;
        let lz = textureSample(ondulations_texture, ondulations_sampler, uv1 + vec2<f32>(0.0, pas)).r + textureSample(ondulations_texture, ondulations_sampler, uv2 + vec2<f32>(0.0, pas)).r;
        normal = normalize(normal + vec3<f32>(lx - l, 0.0, lz - l) * 0.6);
    }
    let view_dir = normalize(view.world_position - in.world_position.xyz);
    let fresnel = pow(1.0 - clamp(dot(normal, view_dir), 0.0, 1.0), 5.0);

    var color = mix(water.base_color.rgb, water.reflect_color.rgb, fresnel * 0.85 + 0.05);
    // TSK-966 (fin) : reflet planaire (qualite 3) ; l'image de la camera miroir est inversee
    // gauche-droite, et la normale la deforme legerement.
    if (water.options.y > 0.5 && qualite >= 3.0 && famille < 1.5) {
        let ecran = in.position.xy / view.viewport.zw;
        let uv_reflet = clamp(vec2<f32>(1.0 - ecran.x, ecran.y) + normal.xz * 0.04, vec2<f32>(0.001), vec2<f32>(0.999));
        let reflet = textureSample(reflet_texture, reflet_sampler, uv_reflet).rgb;
        color = mix(water.base_color.rgb, reflet, fresnel * 0.9 + 0.15);
    }
    var alpha = mix(water.base_color.a, 1.0, fresnel * 0.6);

    // TSK-742 : l'alpha de sommet porte la profondeur au-dessus du sol.
    var profondeur = 1.0;
@if(VERTEX_COLORS)
    profondeur = in.color.a;
    var ecume = 0.0;
    // TSK-966 : epaisseur d'eau vue depuis la camera, par la prepasse de profondeur.
    @if(DEPTH_PREPASS)
    if (qualite >= 2.0) {
        let fond = prepass_depth(in.position, 0u);
        let z_fond = depth_ndc_to_view_z(fond);
        let z_eau = depth_ndc_to_view_z(in.position.z);
        let epaisseur = max(z_eau - z_fond, 0.0);
        // Refraction : l'eau peu profonde laisse voir le fond (alpha bas), la profonde se sature.
        let saturation = clamp(epaisseur / 6.0, 0.0, 1.0);
        alpha = mix(alpha * 0.45, alpha, saturation);
        color = mix(color * 1.15, color, saturation);
        ecume = (1.0 - smoothstep(0.0, 0.5, epaisseur)) * step(0.5, famille * -1.0 + 1.0 + step(1.0, famille) * 0.0);
        ecume = ecume * (0.6 + 0.4 * sin(globals.time * 3.0 + in.world_position.x * 4.0 + in.world_position.z * 3.0));
    }
    var teinte = color * mix(1.25, 0.8, profondeur) * water.light_color.rgb;
    // Reflet du soleil (Blinn-Phong) sur l'eau et l'ocean.
    if (famille < 1.5 && water.sun_dir.w > 0.0) {
        let h = normalize(normalize(water.sun_dir.xyz) + view_dir);
        let spec = pow(max(dot(normal, h), 0.0), 160.0) * water.sun_dir.w;
        teinte = teinte + water.light_color.rgb * spec * (0.4 + fresnel);
    }
    if (famille >= 1.5 && famille < 2.5) {
        // Lave : emissive, respiration lente, pas de transparence ni de lumiere du monde.
        let pulsation = 0.85 + 0.15 * sin(globals.time * 0.6 + in.world_position.x * 0.15 + in.world_position.z * 0.11);
        teinte = water.base_color.rgb * 1.6 * pulsation + vec3<f32>(0.25, 0.05, 0.0) * fresnel;
        alpha = 1.0;
        profondeur = 1.0;
        ecume = 0.0;
    } else if (famille >= 2.5) {
        // Vase : opaque et mate.
        teinte = water.base_color.rgb * water.light_color.rgb * 0.9;
        alpha = 0.97;
        ecume = 0.0;
    }
    teinte = mix(teinte, vec3<f32>(0.95, 0.97, 1.0) * water.light_color.rgb, ecume);
    alpha = max(alpha, ecume);
    var sortie = vec4<f32>(teinte, alpha * profondeur);
@if(DISTANCE_FOG)
    if (view_bindings::fog.mode != FOG_MODE_OFF) {
        sortie = apply_fog(view_bindings::fog, sortie, in.world_position.xyz, view.world_position.xyz, in.position.xy);
    }
    return sortie;
}
