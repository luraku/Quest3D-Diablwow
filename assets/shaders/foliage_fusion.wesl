// TSK-1325 : feuillage fusionne (passe statique). Copie de `foliage_wind.wesl` (TSK-112), seul le calcul du vent
// change : donnees de chaque arbre lues par sommet (tangente) et dans le tampon `arbres`.
import bevy_pbr::render::{
    mesh_bindings::mesh,
    mesh_view_bindings::globals,
    mesh_functions,
    skinning,
    morph::{morph_position, morph_normal, morph_tangent},
    forward_io::{Vertex, UncompressedVertex, VertexOutput, decompress_vertex},
    view_transformations::position_world_to_clip,
};

// TSK-1325 : un vecteur par sommet (position locale, indice de son arbre dans ce tampon), puis deux par arbre :
// (colonne X de l'orientation-echelle, position x), (colonne Y, position y).
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage, read> arbres: array<vec4<f32>>;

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
// TSK-1325 : numero du sommet passe a part (`Vertex` ne le porte qu'avec des cibles de morphing, jamais ici).
fn vertex(vertex_no_morph: Vertex, @builtin(vertex_index) indice_du_sommet: u32) -> VertexOutput {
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
    // TSK-1325 : feuillage fusionne. Meme vent que `foliage_wind.wesl`, arbre par arbre : le tampon `arbres`
    // donne, par sommet, sa position locale dans son arbre et ou lire l'arbre, et, par arbre, son
    // orientation-echelle (colonnes X et Y, en monde) et sa position (x, y). Le deplacement local
    // (x, y) de l'arbre est porte en monde : tree * (p + d) = tree * p + R * d, ou tree * p est la position
    // fusionnee placee par le conteneur.
    let wind_time = globals.time;
    // Sommet lu par son numero dans le maillage (comme les cibles de morphing de Bevy).
    // Le debut des donnees de ce maillage dans le tampon partage est son `MeshTag`.
    let base = mesh_functions::get_tag(vertex_no_morph.instance_index);
    let numero = indice_du_sommet - mesh[vertex_no_morph.instance_index].first_vertex_index;
    let sommet = arbres[base + numero];
    let local = sommet.xyz;
    let premier = base + u32(sommet.w + 0.5);
    let col_x = arbres[premier];
    let col_y = arbres[premier + 1u];
    let ecart = ecart_au_vent(local, vec2<f32>(col_x.w, col_y.w), wind_time);
    let deplacement = col_x.xyz * ecart.x + col_y.xyz * ecart.y;

    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0))
        + vec4<f32>(deplacement, 0.0);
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
