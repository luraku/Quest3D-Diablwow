//! TSK-1169 C02/C03 : banc d'herbe dense, rendu classique contre meshlets de Bevy 0.20.
//! Hors du client : un champ de touffes (32 brins de 8 segments, 512 triangles chacune), camera
//! fixe rasante, images/s mesurees pendant `--duree` secondes apres 5 s de chauffe, puis fermeture.
//!
//!   cargo run --release --example banc_herbe --features meshlets -- --mode classique --touffes 40000
//!   cargo run --release --example banc_herbe --features meshlets -- --mode meshlets  --touffes 40000
//!
//! Meshlets : Vulkan ou Metal, carte a atomiques 64 bits sur texture (voir la ligne `[socle]` du
//! client). La ligne finale `[banc] ...` est a recopier dans TSK-1169.

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use bevy::pbr::experimental::meshlet::{MeshletMesh, MeshletMesh3d, MeshletPlugin, MESHLET_DEFAULT_VERTEX_POSITION_QUANTIZATION_FACTOR};
use bevy::prelude::*;
use bevy::window::PresentMode;

#[derive(Resource, Clone, Copy)]
struct Reglage {
    meshlets: bool,
    touffes: u32,
    duree: f32,
}

#[derive(Resource, Default)]
struct Mesure {
    debut: Option<f32>,
    echantillons: Vec<f64>,
}

const CHAUFFE_S: f32 = 5.0;

fn lire_les_arguments() -> Reglage {
    let a: Vec<String> = std::env::args().collect();
    let val = |nom: &str| a.iter().position(|x| x == nom).and_then(|i| a.get(i + 1)).cloned();
    Reglage {
        meshlets: val("--mode").as_deref() == Some("meshlets"),
        touffes: val("--touffes").and_then(|v| v.parse().ok()).unwrap_or(40_000),
        duree: val("--duree").and_then(|v| v.parse().ok()).unwrap_or(20.0),
    }
}

/// Une touffe : `brins` brins coniques de `segments` etages, courbes, autour de l'origine.
/// Attributs exactement {POSITION, NORMAL, UV_0}, indices u32 (entree des meshlets).
pub fn touffe(brins: u32, segments: u32) -> Mesh {
    let (mut pos, mut nor, mut uv, mut idx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for b in 0..brins {
        let h = (b as f32 * 2.399963).rem_euclid(std::f32::consts::TAU); // angle d'or
        let r = 0.15 * ((b as f32 + 0.5) / brins as f32).sqrt();
        let (base, dir) = (Vec3::new(r * h.cos(), 0.0, r * h.sin()), Vec3::new(h.cos(), 0.0, h.sin()));
        let cote = Vec3::new(-dir.z, 0.0, dir.x);
        let hauteur = 0.35 + 0.25 * ((b * 7919) % 100) as f32 / 100.0;
        let premier = pos.len() as u32;
        for s in 0..=segments {
            let t = s as f32 / segments as f32;
            let centre = base + dir * (0.12 * t * t) + Vec3::Y * hauteur * t;
            let largeur = 0.012 * (1.0 - t);
            let normale = dir.cross(cote).normalize_or(Vec3::Y);
            for (k, signe) in [-1.0f32, 1.0].into_iter().enumerate() {
                pos.push((centre + cote * largeur * signe).to_array());
                nor.push((-normale).to_array());
                uv.push([k as f32, t]);
            }
        }
        for s in 0..segments {
            let i = premier + s * 2;
            idx.extend_from_slice(&[i, i + 2, i + 1, i + 1, i + 2, i + 3]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nor)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(idx))
}

fn main() {
    let reglage = lire_les_arguments();
    let mut app = App::new();
    app.insert_resource(reglage)
        .init_resource::<Mesure>()
        .add_plugins((
            DefaultPlugins.set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Quest3D - banc d'herbe (TSK-1169)".into(),
                    present_mode: PresentMode::AutoNoVsync,
                    ..default()
                }),
                ..default()
            }),
            FrameTimeDiagnosticsPlugin::default(),
        ))
        .add_systems(Startup, poser_la_scene)
        .add_systems(Update, mesurer);
    if reglage.meshlets {
        app.add_plugins(MeshletPlugin { cluster_buffer_slots: 1 << 22 });
    }
    app.run();
}

fn poser_la_scene(
    mut commands: Commands,
    reglage: Res<Reglage>,
    mut maillages: ResMut<Assets<Mesh>>,
    mut meshlets: ResMut<Assets<MeshletMesh>>,
    mut materiaux: ResMut<Assets<StandardMaterial>>,
) {
    let t = touffe(32, 8);
    let triangles = t.indices().map_or(0, |i| i.len() / 3);
    let mat = materiaux.add(StandardMaterial { base_color: Color::srgb(0.25, 0.55, 0.18), perceptual_roughness: 0.9, ..default() });
    let cote = (reglage.touffes as f32).sqrt().ceil() as u32;
    let pas = 0.3;
    let modele = if reglage.meshlets {
        Some(meshlets.add(MeshletMesh::from_mesh(&t, MESHLET_DEFAULT_VERTEX_POSITION_QUANTIZATION_FACTOR).expect("touffe convertible en meshlets")))
    } else {
        None
    };
    let classique = maillages.add(t);
    for n in 0..reglage.touffes {
        let (x, z) = ((n % cote) as f32 * pas, (n / cote) as f32 * pas);
        let tr = Transform::from_xyz(x, 0.0, z).with_rotation(Quat::from_rotation_y(n as f32 * 1.7));
        match &modele {
            Some(m) => commands.spawn((MeshletMesh3d(m.clone()), MeshMaterial3d(mat.clone()), tr)),
            None => commands.spawn((Mesh3d(classique.clone()), MeshMaterial3d(mat.clone()), tr)),
        };
    }
    let etendue = cote as f32 * pas;
    commands.spawn((
        Mesh3d(maillages.add(Plane3d::default().mesh().size(etendue, etendue))),
        MeshMaterial3d(materiaux.add(StandardMaterial { base_color: Color::srgb(0.3, 0.22, 0.12), ..default() })),
        Transform::from_xyz(etendue / 2.0, 0.0, etendue / 2.0),
    ));
    commands.spawn((DirectionalLight { illuminance: 20_000.0, ..default() }, Transform::from_rotation(Quat::from_euler(EulerRot::YXZ, 0.6, -0.9, 0.0))));
    commands.spawn((
        Camera3d::default(),
        Msaa::Off, // exige par les meshlets ; meme reglage pour les deux modes
        Transform::from_xyz(-2.0, 1.6, -2.0).looking_at(Vec3::new(etendue / 2.0, 0.0, etendue / 2.0), Vec3::Y),
    ));
    info!(
        "[banc] mode {} : {} touffes de {} triangles ({} millions de triangles)",
        if reglage.meshlets { "meshlets" } else { "classique" },
        reglage.touffes,
        triangles,
        reglage.touffes as usize * triangles / 1_000_000
    );
}

fn mesurer(time: Res<Time>, diag: Res<DiagnosticsStore>, reglage: Res<Reglage>, mut mesure: ResMut<Mesure>, mut sortie: MessageWriter<AppExit>) {
    let ecoule = time.elapsed_secs();
    if ecoule < CHAUFFE_S {
        return;
    }
    let debut = *mesure.debut.get_or_insert(ecoule);
    if let Some(ms) = diag.get(&FrameTimeDiagnosticsPlugin::FRAME_TIME).and_then(|d| d.value()) {
        mesure.echantillons.push(ms);
    }
    if ecoule - debut >= reglage.duree {
        let mut v = mesure.echantillons.clone();
        v.sort_by(|a, b| a.total_cmp(b));
        let moyenne = v.iter().sum::<f64>() / v.len().max(1) as f64;
        let p95 = v.get(v.len() * 95 / 100).copied().unwrap_or(0.0);
        info!(
            "[banc] mode {} touffes {} : {:.1} images/s en moyenne ({:.2} ms), 95e centile {:.2} ms, {} images",
            if reglage.meshlets { "meshlets" } else { "classique" },
            reglage.touffes,
            1000.0 / moyenne.max(1e-6),
            moyenne,
            p95,
            v.len()
        );
        sortie.write(AppExit::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La touffe a exactement ce qu'exigent les meshlets, et le nombre de triangles annonce.
    #[test]
    fn la_touffe_est_une_entree_de_meshlets() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let t = touffe(32, 8);
        let ids: Vec<_> = t.attributes().map(|(a, _)| a.id).collect();
        assert_eq!(ids, vec![Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_NORMAL.id, Mesh::ATTRIBUTE_UV_0.id]);
        assert_eq!(t.indices().map(|i| i.len() / 3), Some(32 * 8 * 2));
        assert!(MeshletMesh::from_mesh(&t, MESHLET_DEFAULT_VERTEX_POSITION_QUANTIZATION_FACTOR).is_ok());
    }
}
