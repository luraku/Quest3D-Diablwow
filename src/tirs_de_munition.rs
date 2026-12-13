//! TSK-1188 : projectile de munition des tirs a repetition (Tir automatique 75, Tir de baguette 5019,
//! Lancer 2764). Ces sorts n'ont pas de visuel de sort : le jeu d'origine fait voler la munition.
//! Fleche pour le tir automatique, arme tournoyante pour le lancer, balle sinon (modeles du client) ; vol en ligne
//! droite a la vitesse du sort dans `Spell.dbc` (TSK-1451 : champ 47 `Speed`, AzerothCore `SpellEntry`).

use bevy::prelude::*;

/// Tirs a lancer cette image : (sort, depart, arrivee) en coordonnees de scene.
#[derive(Resource, Default)]
pub struct TirsDeMunition(pub Vec<(u32, Vec3, Vec3)>);

#[derive(Component)]
pub struct ProjectileDeMunition {
    depart: Vec3,
    arrivee: Vec3,
    duree: f32,
    ecoule: f32,
    tournoie: bool,
}

/// Modele de la munition du sort (chemin dans les MPQ) et s'il tournoie.
pub fn munition_du_sort(sort: u32) -> (&'static str, bool) {
    const FLECHE: &str = r"Item\ObjectComponents\Ammo\ArrowFlight_01.m2";
    const BALLE: &str = r"Item\ObjectComponents\Ammo\BulletFlight_01.m2";
    const DAGUE: &str = r"Item\ObjectComponents\Weapon\Thrown_1H_Dagger_A_01.m2";
    match sort {
        TIR_AUTOMATIQUE => (FLECHE, false),
        LANCER => (DAGUE, true),
        _ => (BALLE, false),
    }
}

const TIR_AUTOMATIQUE: u32 = 75;
const LANCER: u32 = 2764;
const TIR_DE_BAGUETTE: u32 = 5019;

/// Vitesse du projectile (unites du monde par seconde), relevee dans `Spell.dbc` du client 3.3.5a : 40 pour le tir
/// automatique et le tir (3018), 20 pour le lancer et le tir de baguette.
fn vitesse_du_sort(sort: u32) -> f32 {
    match sort {
        LANCER | TIR_DE_BAGUETTE => 20.0,
        _ => 40.0,
    }
}

/// Duree du vol : distance a la vitesse du sort, bornee pour rester visible de pres (0,1 s, six images a 60 i/s)
/// et ne pas trainer de loin (1,2 s) ; bornes choisies pour Quest3D.
pub fn duree_du_vol(sort: u32, depart: Vec3, arrivee: Vec3) -> f32 {
    (depart.distance(arrivee) / vitesse_du_sort(sort)).clamp(0.1, 1.2)
}

/// Orientation du modele M2 (avant sur son axe X) vers `direction`.
fn orientation(direction: Vec3) -> Quat {
    let lacet = (-direction.x).atan2(-direction.z) + crate::camera_follow::M2_YAW_OFF;
    let horizontale = Vec2::new(direction.x, direction.z).length();
    Quat::from_rotation_y(lacet) * Quat::from_rotation_z(direction.y.atan2(horizontale))
}

pub fn lancer_les_tirs_system(
    mut commands: Commands,
    mut tirs: ResMut<TirsDeMunition>,
    mut cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(cache) = cache.as_deref_mut() else {
        tirs.0.clear();
        return;
    };
    for (sort, depart, arrivee) in tirs.0.drain(..) {
        let (chemin, tournoie) = munition_du_sort(sort);
        let Some(modele) = cache.load_m2_model(chemin, None, &mut meshes, &mut materials, &mut images) else {
            warn!("[tir] munition introuvable : {chemin}");
            continue;
        };
        let parties = if modele.parts.is_empty() { vec![(modele.mesh.clone(), modele.material.clone())] } else { modele.parts.clone() };
        let racine = commands
            .spawn((
                Transform::from_translation(depart).with_rotation(orientation(arrivee - depart)),
                Visibility::Visible,
                ProjectileDeMunition { depart, arrivee, duree: duree_du_vol(sort, depart, arrivee), ecoule: 0.0, tournoie },
            ))
            .id();
        for (mesh, materiau) in parties {
            let mesh = cache.static_variant_of(&mesh, &mut meshes);
            let partie = commands.spawn((Mesh3d(mesh), MeshMaterial3d(materiau), Transform::IDENTITY, Visibility::Inherited)).id();
            commands.entity(racine).add_child(partie);
        }
    }
}

pub fn faire_voler_les_tirs_system(mut commands: Commands, time: Res<Time>, mut q: Query<(Entity, &mut Transform, &mut ProjectileDeMunition)>) {
    for (e, mut t, mut p) in &mut q {
        p.ecoule += time.delta_secs();
        let f = (p.ecoule / p.duree).min(1.0);
        t.translation = p.depart.lerp(p.arrivee, f);
        if p.tournoie {
            t.rotate_local_y(time.delta_secs() * 20.0);
        }
        if f >= 1.0 {
            commands.entity(e).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_tir_a_sa_munition_et_un_vol_borne() {
        assert!(munition_du_sort(75).0.contains("ArrowFlight"));
        assert!(munition_du_sort(5019).0.contains("BulletFlight"));
        assert!(munition_du_sort(2764).1, "le lancer tournoie");
        assert_eq!(duree_du_vol(75, Vec3::ZERO, Vec3::X * 1.0), 0.1);
        assert_eq!(duree_du_vol(75, Vec3::ZERO, Vec3::X * 20.0), 0.5);
        assert_eq!(duree_du_vol(2764, Vec3::ZERO, Vec3::X * 20.0), 1.0);
        assert_eq!(duree_du_vol(75, Vec3::ZERO, Vec3::X * 100.0), 1.2);
    }

    /// Le modele de fleche existe dans le vrai client.
    #[test]
    fn la_fleche_est_dans_le_client() {
        let Some(data) = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT") else { return };
        let client = quest3d_assets::detecter_le_client(std::path::Path::new(&data)).unwrap();
        let set = quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).unwrap();
        for s in [75, 5019, 2764] {
            assert!(set.has_file(munition_du_sort(s).0), "{}", munition_du_sort(s).0);
        }
    }
}
