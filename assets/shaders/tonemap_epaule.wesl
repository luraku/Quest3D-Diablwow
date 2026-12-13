// TSK-1424 : tone mapping a epaule (courbe ecrite pour Quest3D). Pied lineaire (identite jusqu'au genou : les
// couleurs d'origine du client ne bougent pas), puis une epaule exponentielle qui ramene les
// hautes lumieres vers 1 sans les ecreter. La courbe s'applique a la plus forte composante et
// l'echelle obtenue aux trois canaux : la teinte est conservee.
// Meme formule que `src/tonemap_epaule.rs` (`courbe_epaule`) ; un test y verifie `GENOU`.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

const GENOU: f32 = 0.75;

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var echantillonneur: sampler;

fn courbe_epaule(x: f32) -> f32 {
    if x <= GENOU {
        return x;
    }
    let reste = 1.0 - GENOU;
    return GENOU + reste * (1.0 - exp(-(x - GENOU) / reste));
}

@fragment
fn fragment_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let couleur = textureSample(source, echantillonneur, in.uv);
    let c = max(couleur.rgb, vec3(0.0));
    let m = max(c.r, max(c.g, c.b));
    if m <= GENOU {
        return vec4(c, couleur.a);
    }
    return vec4(c * (courbe_epaule(m) / m), couleur.a);
}
