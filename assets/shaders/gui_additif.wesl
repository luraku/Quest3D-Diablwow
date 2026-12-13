// Texture d'interface en fusion additive (alphaMode="ADD" du FrameXML).
import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

struct Additif {
    couleur: vec4<f32>,
    // (u_min, v_min, u_max, v_max) : portion de texture (SetTexCoord).
    uv: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> materiau: Additif;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var echantillonneur: sampler;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let uv = mix(materiau.uv.xy, materiau.uv.zw, mesh.uv);
    let c = textureSample(texture, echantillonneur, uv) * materiau.couleur;
    // La fusion (src * alpha + dst) est posee par le pipeline.
    return c;
}
