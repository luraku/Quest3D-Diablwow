//! TSK-393 : détection des doodads "source de lumière" (torches, lanternes,
//! braseros) et scintillement de leur flamme -- le moteur d'origine anime la
//! texture de flamme et projette une vraie lumière mobile, alors que le
//! chargeur M2 actuel (`m2_loader::build_standard_material_with_flags`) ne
//! construit qu'un plan additif/`unlit` figé, sans lumière Bevy associée.

use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use std::collections::HashMap;

/// Sous-chaînes de nom de fichier (basename, minuscules) qui identifient un
/// doodad de type source de lumière à flamme (torche/lanterne/brasero).
const LIGHT_TOKENS: &[&str] = &[
    "lantern",
    "torch",
    "brazier",
    "campfire",
    "firepit",
    "fire_pit",
    "bonfire",
    "candle",
    "candelabra",
    "chandelier",
    "streetlamp",
    "lamppost",
];

/// Sous-chaînes identifiant un émetteur de fumée environnementale (forges, cheminées, feux) (TSK-424)
const SMOKE_TOKENS: &[&str] = &[
    "smoke",
    "chimney",
    "blacksmith",
    "campfire",
    "firepit",
    "fire_pit",
    "bonfire",
    "forge",
    "smokering",
];

/// Sous-chaînes identifiant un émetteur de vapeur ou brume (geysers, cascades, vapeur) (TSK-424)
const STEAM_TOKENS: &[&str] = &[
    "steam",
    "mist",
    "steam_vent",
    "waterfall_mist",
    "geyser",
];

/// Détecte si un placement M2 est une source de lumière à flamme, à partir
/// du nom de fichier (basename, sans dossier -- un chemin complet ferait
/// remonter de faux positifs via ses dossiers, ex. `PASSIVEDOODADS\LIGHTS\`).
pub fn is_light_like(model_path: &str) -> bool {
    let lower = model_path.to_ascii_lowercase();
    let n: &str = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    LIGHT_TOKENS.iter().any(|t| n.contains(t))
}

/// Noms de lieu ou d'objet qui contiennent un mot-clé sans être une source :
/// `ironforge` contient `forge` (950 sapins `IRONFORGESNOWTREE01` fumaient
/// autour de Brewnall), `steamtank` contient `steam` (réservoirs en ruine).
const FAUX_AMIS: &[&str] = &["ironforge", "steamtank"];

fn nom_sans_faux_amis(model_path: &str) -> String {
    let lower = model_path.to_ascii_lowercase();
    let mut n = lower.rsplit(['\\', '/']).next().unwrap_or(&lower).to_string();
    for faux in FAUX_AMIS {
        n = n.replace(faux, "");
    }
    n
}

/// Détecte si un placement M2 est un émetteur de fumée environnementale (TSK-424)
pub fn is_smoke_like(model_path: &str) -> bool {
    let n = nom_sans_faux_amis(model_path);
    SMOKE_TOKENS.iter().any(|t| n.contains(t))
}

/// TSK-764 : modeles qui ne servent qu'a porter des particules (le jeu d'origine n'en montre que les
/// particules). Rendre leur maillage donnait de grandes dalles grises opaques autour des feux d'Orgrimmar.
pub fn is_particle_only_mesh(model_path: &str) -> bool {
    let lower = model_path.to_ascii_lowercase();
    let n = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    n.contains("smokeemitter") || n.contains("floatingembers")
}

/// Détecte si un placement M2 est un émetteur de vapeur ou brume (TSK-424)
pub fn is_steam_like(model_path: &str) -> bool {
    let n = nom_sans_faux_amis(model_path);
    STEAM_TOKENS.iter().any(|t| n.contains(t))
}

/// Marqueur posé sur la racine d'un placement classé source de lumière par
/// `is_light_like`.
#[derive(Component)]
pub struct LightProp;

/// Porté par la `PointLight` du pool de flammes, pour faire varier son intensité dans le temps --
/// simule le scintillement du moteur d'origine.
#[derive(Component)]
pub struct FlameFlicker {
    pub base_intensity: f32,
    pub phase: f32,
}

/// TSK-768 : porté par chaque mesh d'un doodad-lumière. Son `MeshTag` contient la phase de
/// scintillement (bits d'un `f32`) ; `apply_flame_material` lui donne le matériau à shader.
#[derive(Component)]
// TSK-1161 : pose une fois, jamais modifie, lu a chaque image : resume par table.
#[component(summary_tick)]
pub struct FlamePart;

/// TSK-768 : extension de `StandardMaterial` qui module la couleur des flammes dans le fragment
/// shader (`flame_flicker.wesl`). Le matériau est partagé entre toutes les instances et n'est plus
/// modifié par le CPU : le rendu ne le re-prépare pas à chaque trame (30 -> 50 FPS mesurés).
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct FlameFlickerExtension {
    /// 1 = scintille, 0 = couleur de base inchangée (`QUEST3D_SANS_SCINTILLEMENT`, comparaison).
    #[uniform(100)]
    pub scintillement: u32,
}

impl MaterialExtension for FlameFlickerExtension {
    fn fragment_shader() -> ShaderRef {
        "shaders/flame_flicker.wesl".into()
    }
}

pub type FlameMaterial = ExtendedMaterial<StandardMaterial, FlameFlickerExtension>;

/// Un `FlameMaterial` par `StandardMaterial` de base, partagé par toutes les flammes.
#[derive(Resource, Default)]
pub struct FlameMaterialCache(HashMap<AssetId<StandardMaterial>, Handle<FlameMaterial>>);

/// Remplace le matériau standard des meshes `FlamePart` par la version à shader.
pub fn apply_flame_material(
    mut commands: Commands,
    mut cache: ResMut<FlameMaterialCache>,
    mut flame_materials: ResMut<Assets<FlameMaterial>>,
    standard_materials: Res<Assets<StandardMaterial>>,
    flammes: Query<(Entity, Ref<FlamePart>)>,
    materiaux: Query<&MeshMaterial3d<StandardMaterial>>,
) {
    let scintillement = u32::from(quest3d_plateforme::env::var_os("QUEST3D_SANS_SCINTILLEMENT").is_none());
    for entity in crate::ajouts_rapides::ajoutes(&flammes) {
        let Ok(material) = materiaux.get(entity) else { continue };
        let base_id = material.0.id();
        let handle = cache.0.entry(base_id).or_insert_with(|| {
            let base = standard_materials.get(base_id).cloned().unwrap_or_default();
            flame_materials.add(ExtendedMaterial { base, extension: FlameFlickerExtension { scintillement } })
        });
        commands
            .entity(entity)
            .try_remove::<MeshMaterial3d<StandardMaterial>>()
            .try_insert(MeshMaterial3d(handle.clone()));
    }
}

/// Dérive une phase de scintillement stable et propre à chaque instance à
/// partir de sa position monde -- évite que toutes les torches d'une même
/// zone clignotent en parfaite synchronisation, sans dépendre d'une
/// ressource RNG dédiée.
pub fn flicker_phase(translation: Vec3) -> f32 {
    let h = (translation.x * 12.9898 + translation.y * 78.233 + translation.z * 37.719).sin() * 43_758.547;
    h.fract().abs() * std::f32::consts::TAU
}

/// Facteur de scintillement dans `[0.6, 1.0]`, combinaison de deux
/// fréquences pour éviter un effet trop régulier/sinusoïdal pur.
fn flicker_factor(elapsed: f32, phase: f32) -> f32 {
    let a = (elapsed * 9.0 + phase).sin();
    let b = (elapsed * 23.0 + phase * 1.7).sin();
    0.8 + 0.1 * a + 0.1 * b
}

/// Fait scintiller la couleur des matériaux de flamme (plans additifs) et
/// l'intensité des `PointLight` des doodads-lumière, chacun selon sa propre
/// phase (`FlameFlicker::phase`).
/// TSK-767 : nombre de `PointLight` de flamme partagees par toutes les lanternes. Une lumiere par
/// lanterne (3 000 en ville) faisait tomber le jeu a 8 FPS ; ce pool suit les plus proches.
const LUMIERES_POOL: usize = 24;
/// Au-dela de cette distance (m), une flamme ne projette plus de lumiere (sa portee est 6 m).
const LUMIERE_DISTANCE_MAX: f32 = 60.0;
/// La selection est refaite toutes les N trames (la camera bouge peu en 8 trames).
const LUMIERES_PERIODE_TRAMES: u32 = 8;

/// Lumiere du pool, deplacee sur la lanterne qui lui est attribuee.
#[derive(Component)]
pub struct LumierePool;

/// Indices des `max` plus petites distances au carre, parmi celles <= `portee_carree`.
pub(crate) fn lumieres_a_allumer(distances_carrees: &[f32], max: usize, portee_carree: f32) -> Vec<usize> {
    let mut proches: Vec<usize> = (0..distances_carrees.len())
        .filter(|&i| distances_carrees[i] <= portee_carree)
        .collect();
    if proches.len() > max {
        proches.select_nth_unstable_by(max, |&a, &b| distances_carrees[a].total_cmp(&distances_carrees[b]));
        proches.truncate(max);
    }
    proches
}

/// Fait scintiller la couleur des matériaux de flamme (plans additifs), puis attribue les
/// `LUMIERES_POOL` lumieres aux lanternes les plus proches de la camera.
pub fn flicker_light_system(
    mut commands: Commands,
    time: Res<Time>,
    props: Query<&GlobalTransform, With<LightProp>>,
    mut pool: Query<(&mut PointLight, &mut Transform, &mut Visibility, &FlameFlicker), With<LumierePool>>,
    camera_q: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut trame: Local<u32>,
    mut derniere_taille: Local<usize>,
) {
    let elapsed = time.elapsed_secs();
    // TSK-1430 (diagnostic) : `QUEST3D_SANS_LANTERNES=1` n'allume aucune lumiere de lanterne (pertes du GPU Adreno).
    static SANS: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_SANS_LANTERNES").is_ok_and(|v| v == "1"));
    if *SANS {
        return;
    }
    if pool.is_empty() {
        for i in 0..LUMIERES_POOL {
            commands.spawn((
                LumierePool,
                PointLight {
                    color: Color::srgb(1.0, 0.6, 0.25),
                    intensity: 8_000.0,
                    range: 6.0,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::default(),
                Visibility::Hidden,
                FlameFlicker { base_intensity: 8_000.0, phase: i as f32 * 0.7 },
            ));
        }
        return;
    }
    *trame = trame.wrapping_add(1);
    if *trame % LUMIERES_PERIODE_TRAMES == 1 {
        let Ok(camera) = camera_q.single() else { return };
        let cam = camera.translation();
        let positions: Vec<Vec3> = props.iter().map(|gt| gt.translation()).collect();
        let distances: Vec<f32> = positions.iter().map(|p| p.distance_squared(cam)).collect();
        let choisies =
            lumieres_a_allumer(&distances, LUMIERES_POOL, LUMIERE_DISTANCE_MAX * LUMIERE_DISTANCE_MAX);
        if choisies.len() != *derniere_taille {
            info!("[lumieres] {} lanternes eclairees sur {} (pool de {})", choisies.len(), positions.len(), LUMIERES_POOL);
            *derniere_taille = choisies.len();
        }
        let mut slots = choisies.into_iter();
        for (_, mut transform, mut vis, _) in &mut pool {
            match slots.next() {
                Some(i) => {
                    transform.translation = positions[i] + Vec3::Y * 0.4;
                    *vis = Visibility::Inherited;
                }
                None => *vis = Visibility::Hidden,
            }
        }
    }
    for (mut light, _, vis, flicker) in &mut pool {
        if *vis != Visibility::Hidden {
            light.intensity = flicker.base_intensity * flicker_factor(elapsed, flicker.phase + 1.3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seules_les_lumieres_les_plus_proches_restent_allumees() {
        let d = [400.0, 1.0, 9.0, 5000.0, 4.0];
        let mut on = lumieres_a_allumer(&d, 2, 1000.0);
        on.sort();
        assert_eq!(on, vec![1, 4]); // 1.0 et 4.0 ; 5000 hors portee
        let mut tout = lumieres_a_allumer(&d, 10, 1000.0);
        tout.sort();
        assert_eq!(tout, vec![0, 1, 2, 4]);
        assert!(lumieres_a_allumer(&[], 3, 10.0).is_empty());
    }

    /// Disques gris de Brewnall (retours du 26/09) : noms relevés sur place.
    #[test]
    fn les_arbres_d_ironforge_ne_fument_pas() {
        for arbre in [
            r"WORLD\KHAZMODAN\IRONFORGE\PASSIVEDOODADS\TREES\IRONFORGESNOWTREE01.M2",
            r"WORLD\KHAZMODAN\IRONFORGE\PASSIVEDOODADS\TREES\IRONFORGETREE02.M2",
            r"WORLD\KHAZMODAN\IRONFORGE\PASSIVEDOODADS\BUSH\IRONFORGEBUSH01.M2",
            r"WORLD\GENERIC\DWARF\PASSIVE DOODADS\BANNERS\IRONFORGEBANNER_ORNATE01.MDX",
        ] {
            assert!(!is_smoke_like(arbre), "{arbre}");
        }
        assert!(!is_steam_like(r"WORLD\KHAZMODAN\IRONFORGE\PASSIVEDOODADS\STEAMTANK\RUINEDSTEAMTANKWHEEL01.M2"));
        assert!(is_smoke_like(r"WORLD\GENERIC\PASSIVEDOODADS\PARTICLEEMITTERS\BLACKSMITH_SMOKE.M2"));
        assert!(is_smoke_like(r"WORLD\GENERIC\DWARF\PASSIVE DOODADS\FORGE\DWARVENFORGE01.M2"));
        assert!(is_steam_like(r"WORLD\GENERIC\HUMAN\PASSIVE DOODADS\STEAM\DEADMINESTEAM01.MDX"));
    }

    #[test]
    fn matches_known_light_props() {
        for n in [
            "LanternPost01.m2",
            "TorchLit01.m2",
            r"WORLD\AZEROTH\ELWYNN\PASSIVEDOODADS\LIGHTS\LanternPost01.m2",
            "Brazier_Fire.m2",
            "CampfireLarge.m2",
        ] {
            assert!(is_light_like(n), "expected light prop: {n}");
        }
    }

    #[test]
    fn does_not_match_unrelated_props() {
        for n in ["ElwynnTree01.m2", "StranglethornRuins03.m2", "HumanMagicShopSign.m2"] {
            assert!(!is_light_like(n), "expected not a light prop: {n}");
        }
    }

    #[test]
    fn flicker_factor_stays_in_bounds() {
        for i in 0..200 {
            let elapsed = i as f32 * 0.05;
            let f = flicker_factor(elapsed, 0.7);
            assert!((0.55..=1.05).contains(&f), "flicker factor out of bounds: {f}");
        }
    }

    #[test]
    fn test_smoke_props() {
        for n in [
            r"WORLD\GENERIC\PASSIVEDOODADS\PARTICLEEMITTERS\BLACKSMITH_SMOKE.m2",
            "Chimney_Smoke01.m2",
            "Campfire_Smoke.m2",
        ] {
            assert!(is_smoke_like(n), "expected smoke prop: {n}");
        }
        assert!(!is_smoke_like("ElwynnTree01.m2"));
    }

    #[test]
    fn test_steam_props() {
        for n in [
            r"WORLD\GENERIC\PASSIVEDOODADS\PARTICLEEMITTERS\STEAM_VENT.m2",
            "Waterfall_Mist01.m2",
            "Geyser01.m2",
        ] {
            assert!(is_steam_like(n), "expected steam prop: {n}");
        }
        assert!(!is_steam_like("ElwynnTree01.m2"));
    }
}

#[cfg(test)]
mod tests_tsk764 {
    use super::is_particle_only_mesh;

    #[test]
    fn les_emetteurs_du_feu_d_orgrimmar_n_ont_pas_de_maillage() {
        assert!(is_particle_only_mesh(r"WORLD\KALIMDOR\ORGRIMMAR\PASSIVEDOODADS\ORGRIMMARBONFIRE\ORGRIMMARSMOKEEMITTER.MDX"));
        assert!(is_particle_only_mesh(r"World\Kalimdor\Orgrimmar\PassiveDoodads\OrgrimmarBonfire\OrgrimmarFloatingEmbers.mdx"));
        assert!(!is_particle_only_mesh(r"WORLD\KALIMDOR\ORGRIMMAR\PASSIVEDOODADS\ORGRIMMARBONFIRE\ORGRIMMARBONFIRE01.MDX"));
    }
}
