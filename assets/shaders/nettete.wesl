// TSK-968 : nettete adaptative au contraste (RCAS de FidelityFX FSR 1.0, licence MIT, AMD 2021),
// appliquee a la zone rendue a resolution reduite (origine, taille = echelle x cible).

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct NetteteUniforme {
    // 0 = aucune, 1 = maximale (RCAS : 2^-sharpness, ici lineaire 0..1 -> 0..2 stops).
    nettete: f32,
    echelle: f32,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var echantillonneur: sampler;
@group(0) @binding(2) var<uniform> reglage: NetteteUniforme;

fn lire(p: vec2<i32>) -> vec3<f32> {
    return textureLoad(source, p, 0).rgb;
}

@fragment
fn fragment_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    // TSK-1027 : la scene est rendue dans le coin (echelle x cible) ; on l'agrandit a toute la cible
    // (bilineaire), puis la nettete ajoute l'ecart RCAS du texel source.
    let taille = vec2<f32>(textureDimensions(source));
    let uv_source = in.uv * reglage.echelle;
    let origine = textureSample(source, echantillonneur, uv_source);
    if (reglage.nettete <= 0.0) {
        return origine;
    }
    let p = vec2<i32>(uv_source * taille);
    let limite = vec2<i32>(taille * reglage.echelle) - vec2<i32>(1, 1);
    let e = lire(p);
    let b = lire(clamp(p + vec2<i32>(0, -1), vec2<i32>(0, 0), limite));
    let d = lire(clamp(p + vec2<i32>(-1, 0), vec2<i32>(0, 0), limite));
    let f = lire(clamp(p + vec2<i32>(1, 0), vec2<i32>(0, 0), limite));
    let h = lire(clamp(p + vec2<i32>(0, 1), vec2<i32>(0, 0), limite));
    // Luminance par canal : minimum et maximum de la croix.
    let mn = min(min(min(d, e), min(f, b)), h);
    let mx = max(max(max(d, e), max(f, b)), h);
    // Ampleur de la nettete : plus la croix est proche du blanc ou du noir, moins on accentue.
    let rcp_m = 1.0 / max(mx, vec3(1.0e-4));
    let amp = clamp(min(mn, 2.0 - mx) * rcp_m, vec3(0.0), vec3(1.0));
    let amp_r = sqrt(amp);
    // Poids negatif des voisins, borne a -0.2 (valeur de reference de RCAS), module par la nettete.
    let puissance = exp2(-2.0 * (1.0 - reglage.nettete));
    let poids = amp_r * (-0.2 * puissance);
    let somme_poids = 4.0 * poids + 1.0;
    let resultat = ((b + d + f + h) * poids + e) / max(somme_poids, vec3(1.0e-3));
    return vec4(clamp(origine.rgb + (resultat - e), vec3(0.0), vec3(1.0)), origine.a);
}
