// TSK-112 : vent procedural du feuillage. Copie du `mesh.wesl` de Bevy 0.20.1 (TSK-1015), seule la
// position de sommet change ; le prepassage (`foliage_wind_prepass.wesl`) applique le meme vent.
import bevy_pbr::render::{
    mesh_bindings::mesh,
    mesh_view_bindings::globals,
    mesh_functions,
    skinning,
    morph::{morph_position, morph_normal, morph_tangent},
    forward_io::{Vertex, UncompressedVertex, VertexOutput, decompress_vertex},
    view_transformations::position_world_to_clip,
};

@if(MORPH_TARGETS)
/// The instance_index parameter must match vertex_in.instance_index. This is a work around for a wgpu dx12 bug.
/// See https://github.com/gfx-rs/naga/issues/2416
fn morph_vertex(vertex_in: UncompressedVertex, instance_index: u32) -> UncompressedVertex {
    var vertex = vertex_in;
    let first_vertex = mesh[instance_index].first_vertex_index;
    let vertex_index = vertex.index - first_vertex;
    let morph_descriptor_index = mesh[instance_index].morph_descriptor_index;

    let weight_count = bevy_pbr::render::morph::layer_count(morph_descriptor_index);
    for (var i: u32 = 0u; i < weight_count; i ++) {
        let weight = bevy_pbr::render::morph::weight_at(i, morph_descriptor_index);
        if weight == 0.0 {
            continue;
        }
        vertex.position += weight * morph_position(vertex_index, i, morph_descriptor_index);
        @if(VERTEX_NORMALS)
        vertex.normal += weight * morph_normal(vertex_index, i, morph_descriptor_index);
        @if(VERTEX_TANGENTS)
        vertex.tangent += vec4(weight * morph_tangent(vertex_index, i, morph_descriptor_index), 0.0);
    }
    return vertex;
}

// TSK-1451 : vent du feuillage, reglages propres a Quest3D (miroir processeur : `foliage::vent_local`, a garder
// identique). `local` : sommet dans le repere Z-up de l'arbre ; `ancre` : position (x, y) de l'arbre en monde, qui
// dephase chaque arbre ; `t` : secondes. Rend le deplacement (x, y) dans le repere de l'arbre.
fn ecart_au_vent(local: vec3<f32>, ancre: vec2<f32>, t: f32) -> vec2<f32> {
    // Souplesse : nulle au pied, pleine a 18 m (lissee), pour que le tronc reste plante.
    let s = clamp(local.z / 18.0, 0.0, 1.0);
    let souplesse = s * s * (3.0 - 2.0 * s);
    let dephasage = ancre.x * 0.071 + ancre.y * 0.113;
    // Rafales lentes qui modulent un balancement dans le sens du vent dominant (0.8, 0.6), plus un ecart en travers.
    let rafale = 0.65 + 0.35 * sin(t * 0.31 + dephasage * 0.5);
    let balancement = sin(t * 1.05 + dephasage) * 0.5 * rafale;
    let travers = sin(t * 1.63 + dephasage * 1.7 + local.x * 0.25) * 0.17;
    // Frisson rapide des feuilles, propre a chaque sommet.
    let frisson = t * 5.3 + dot(local, vec3<f32>(1.9, 1.3, 2.1));
    let dx = 0.8 * balancement - 0.6 * travers + sin(frisson) * 0.07;
    let dy = 0.6 * balancement + 0.8 * travers + cos(frisson * 1.17) * 0.06;
    return vec2<f32>(dx, dy) * souplesse;
}

@vertex
fn vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let uncompressed_vertex_no_morph = decompress_vertex(vertex_no_morph, vertex_no_morph.instance_index);
@if(MORPH_TARGETS)
    var vertex = morph_vertex(uncompressed_vertex_no_morph, vertex_no_morph.instance_index);
@else
    var vertex = uncompressed_vertex_no_morph;

    let mesh_world_from_local = mesh_functions::get_world_from_local(vertex_no_morph.instance_index);

@if(SKINNED)
    // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
    // See https://github.com/gfx-rs/naga/issues/2416 .
    var world_from_local = skinning::skin_model(
        vertex.joint_indices,
        vertex.joint_weights,
        vertex_no_morph.instance_index
    );
@else
    var world_from_local = mesh_world_from_local;

@if(VERTEX_NORMALS && SKINNED)
    out.world_normal = skinning::skin_normals(world_from_local, vertex.normal);
@if(VERTEX_NORMALS && !SKINNED)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
        // See https://github.com/gfx-rs/naga/issues/2416
        vertex_no_morph.instance_index
    );

@if(VERTEX_POSITIONS) {
    // TSK-112 -- vent procédural sur le feuillage (`ecart_au_vent`), ajouté à la position locale avant le
    // passage en monde. `vertex.position.z` est la hauteur et
    // `.x`/`.y` le plan horizontal dans l'espace local Z-up du mesh baké
    // (voir `coords.rs::zup_rotation`, appliqué seulement au placement,
    // pas au mesh lui-même).
    let ecart = ecart_au_vent(vertex.position, world_from_local[3].xy, globals.time);
    vertex.position.x += ecart.x;
    vertex.position.y += ecart.y;

    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
}

@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;

@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
        // See https://github.com/gfx-rs/naga/issues/2416
        vertex_no_morph.instance_index
    );

@if(VERTEX_COLORS)
    out.color = vertex.color;

@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    // Use vertex_no_morph.instance_index instead of vertex.instance_index to work around a wgpu dx12 bug.
    // See https://github.com/gfx-rs/naga/issues/2416
    out.instance_index = vertex_no_morph.instance_index;

@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_no_morph.instance_index, mesh_world_from_local[3]);

    return out;
}

@fragment
fn fragment(
    mesh: VertexOutput,
) -> @location(0) vec4<f32> {
@if(VERTEX_COLORS)
    return mesh.color;
@else
    return vec4<f32>(1.0, 0.0, 1.0, 1.0);
}
