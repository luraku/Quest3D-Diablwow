// TSK-1439 E3 (T3) : passe principale du fondu trame des occultants en vue du dessus. Meme shading que le
// `StandardMaterial` (`pbr.wesl` de Bevy 0.20.1, cas avant), precede du rejet de `niveau` pixels sur 16 ;
// le niveau est le `MeshTag` du maillage (`quest3d_vue_dessus::fondu`). Sert au materiau standard et au
// feuillage (meme liaison).
import bevy_pbr::render::{
    mesh_functions,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    forward_io::{VertexOutput, FragmentOutput},
};

// Motif de Bayer 4 x 4, miroir de `fondu::BAYER` : le pixel est rejete si son seuil est sous le niveau.
fn tramer(position: vec4<f32>, instance_index: u32) {
    let niveau = mesh_functions::get_tag(instance_index);
    var bayer = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    let c = vec2<u32>(floor(position.xy)) % 4u;
    if bayer[c.y * 4u + c.x] < niveau {
        discard;
    }
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    tramer(in.position, in.instance_index);
    var pbr_input = pbr_input_from_standard_material(in, is_front);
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
