// TSK-976 : filtre de couleur en post-traitement (matrice 3x3 sur la couleur de la vue),
// pour la correction ou la simulation des daltonismes.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct FiltreUniforme {
    matrice: mat3x3<f32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var echantillonneur: sampler;
@group(0) @binding(2) var<uniform> filtre: FiltreUniforme;

@fragment
fn fragment_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let couleur = textureSample(source, echantillonneur, in.uv);
    let filtree = clamp(filtre.matrice * couleur.rgb, vec3(0.0), vec3(1.0));
    return vec4(filtree, couleur.a);
}
