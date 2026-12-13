// TSK-1320 -- animations d'UV des M2 (cascades, fontaines, portails) calculees dans le fragment shader.
// Les pistes (translation, rotation, echelle) sont echantillonnees sur leur boucle par le processeur une
// seule fois (`uv_animees::pistes_depuis`) ; ici on interpole selon `globals.time` et on compose comme
// TSK-840 : rotation et echelle autour du centre de la texture, puis translation. Le materiau n'est
// plus modifie par le processeur. Miroir Rust de ce calcul, teste : `uv_animees::transformee_gpu`.
import bevy_pbr::render::{
    mesh_view_bindings::globals,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    forward_io::{VertexOutput, FragmentOutput},
};

struct PistesUv {
    // x translation, y rotation, z echelle (secondes ; 0 = piste fixe), w nombre d'echantillons.
    durees: vec4<f32>,
    translation: array<vec4<f32>, 9>,
    rotation: array<vec4<f32>, 5>,
    echelle: array<vec4<f32>, 9>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> pistes: PistesUv;

// (indice, fraction) dans les echantillons au temps t pour une piste de duree d.
fn position(t: f32, d: f32) -> vec2<f32> {
    if d <= 0.0 {
        return vec2<f32>(0.0, 0.0);
    }
    let n = pistes.durees.w;
    let x = fract(t / d) * (n - 1.0);
    let i = min(floor(x), n - 2.0);
    return vec2<f32>(i, x - i);
}

// Echantillon i d'une piste vec2 (deux par vec4) ; lecture directe de l'uniforme (un tableau passe par
// valeur ne s'indexe pas avec un indice calcule en WGSL).
fn translation_de(i: u32) -> vec2<f32> {
    let c = pistes.translation[i / 2u];
    return select(c.zw, c.xy, (i % 2u) == 0u);
}

fn echelle_de(i: u32) -> vec2<f32> {
    let c = pistes.echelle[i / 2u];
    return select(c.zw, c.xy, (i % 2u) == 0u);
}

fn angle(p: vec2<f32>) -> f32 {
    let i = u32(p.x);
    let a = pistes.rotation[i / 4u][i % 4u];
    let b = pistes.rotation[(i + 1u) / 4u][(i + 1u) % 4u];
    return mix(a, b, p.y);
}

fn uv_anime(uv: vec2<f32>) -> vec2<f32> {
    let t = globals.time;
    let pt = position(t, pistes.durees.x);
    let tr = mix(translation_de(u32(pt.x)), translation_de(u32(pt.x) + 1u), pt.y);
    let a = angle(position(t, pistes.durees.y));
    let pe = position(t, pistes.durees.z);
    let e = mix(echelle_de(u32(pe.x)), echelle_de(u32(pe.x) + 1u), pe.y);
    let centre = vec2<f32>(0.5, 0.5);
    let p = (uv - centre) * e;
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y) + centre + tr;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var anime = in;
    anime.uv = uv_anime(in.uv);
    var pbr_input = pbr_input_from_standard_material(anime, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);

    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
