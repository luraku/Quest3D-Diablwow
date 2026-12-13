// TSK-1439 (T5) : silhouette du joueur en vue du dessus. Couleur unie semi-transparente, dessinee la ou
// le joueur est cache (test `Less` sans ecriture, `quest3d_vue_dessus::fondu::MateriauSilhouette`).
// Le fragment est avance de 1 yd vers la camera (profondeur inversee infinie de Bevy : z = proche / distance),
// pour que le corps ne se cache pas lui-meme (bras devant le torse).
import bevy_pbr::render::{forward_io::VertexOutput, mesh_view_bindings::view};

struct Silhouette {
    couleur: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> silhouette: Silhouette;

struct Sortie {
    @location(0) couleur: vec4<f32>,
    @builtin(frag_depth) profondeur: f32,
}

@fragment
fn fragment(in: VertexOutput) -> Sortie {
    var out: Sortie;
    out.couleur = silhouette.couleur;
    let proche = view.clip_from_view[3][2];
    let distance = proche / max(in.position.z, 1e-7);
    out.profondeur = proche / max(distance - 1.0, proche);
    return out;
}
