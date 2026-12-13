// TSK-768 -- scintillement des flammes calcule dans le fragment shader. Meme formule que
// `light_fx::flicker_factor` (0.8 + 0.1 sin(9t + phi) + 0.1 sin(23t + 1.7 phi)) ; la phase de
// l'instance arrive par `MeshTag` (bits d'un f32) et le temps par `globals.time`. Le materiau n'est
// plus jamais modifie par le CPU : le rendu ne le re-prepare pas a chaque trame.
import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings::globals,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    forward_io::{VertexOutput, FragmentOutput},
};

// 1 = scintille, 0 = facteur 1 (comparaison « sans scintillement », QUEST3D_SANS_SCINTILLEMENT).
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> scintillement: u32;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);

    if scintillement != 0u {
        let phase = bitcast<f32>(mesh_functions::get_tag(in.instance_index));
        let t = globals.time;
        let facteur = 0.8 + 0.1 * sin(t * 9.0 + phase) + 0.1 * sin(t * 23.0 + phase * 1.7);
        let c = pbr_input.material.base_color;
        pbr_input.material.base_color = vec4<f32>(c.rgb * facteur, c.a);
    }

    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
