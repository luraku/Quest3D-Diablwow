// TSK-1439 E3 (T3) : prepasse du fondu trame. Le meme rejet que la passe principale, pour qu'un pixel
// rejete n'ecrive pas sa profondeur (sinon on voit la couleur du fond : echec de T2). Pas de rejet dans les
// vues orthographiques (ombres de la lumiere directionnelle) : l'occultant estompe garde son ombre.
// Reste repris de `pbr_prepass.wesl` de Bevy 0.20.1 (sans carte de normales ni differe).
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    render::{mesh_functions, pbr_prepass_functions},
};

fn tramer(position: vec4<f32>, instance_index: u32) {
    let niveau = mesh_functions::get_tag(instance_index);
    var bayer = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    let c = vec2<u32>(floor(position.xy)) % 4u;
    if bayer[c.y * 4u + c.x] < niveau {
        discard;
    }
}

@if(PREPASS_FRAGMENT)
@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
@if(!VIEW_PROJECTION_ORTHOGRAPHIC)
    tramer(in.position, in.instance_index);
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);

    var out: FragmentOutput;
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.unclipped_depth;
@if(NORMAL_PREPASS)
    out.normal = vec4(normalize(in.world_normal) * 0.5 + vec3(0.5), 1.0);
@if(MOTION_VECTOR_PREPASS)
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(in.world_position, in.previous_world_position);
    return out;
}
@else
@fragment
fn fragment(in: VertexOutput) {
@if(!VIEW_PROJECTION_ORTHOGRAPHIC)
    tramer(in.position, in.instance_index);
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);
}
