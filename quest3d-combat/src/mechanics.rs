use glam::Vec3;

/// Vérifie si une cible à `target_pos` est à portée d'une origine `origin_pos`
pub fn is_in_range_3d(origin_pos: Vec3, target_pos: Vec3, max_range: f32) -> bool {
    if max_range <= 0.0 {
        return true;
    }
    origin_pos.distance(target_pos) <= max_range
}

/// Calcule la distance 2D horizontale (ignorant la hauteur Y)
pub fn distance_2d(a: Vec3, b: Vec3) -> f32 {
    let dx = a.x - b.x;
    let dz = a.z - b.z;
    (dx * dx + dz * dz).sqrt()
}

/// Vérifie si l'acteur fait face à sa cible dans un cône donné (ex: 180° = PI rad)
pub fn is_facing_target(actor_pos: Vec3, actor_yaw: f32, target_pos: Vec3, max_angle_rad: f32) -> bool {
    let dir = Vec3::new(target_pos.x - actor_pos.x, 0.0, target_pos.z - actor_pos.z);
    if dir.length_squared() < 0.001 {
        return true;
    }
    let target_dir = dir.normalize();
    // Orientation WoW : yaw 0 = axe +X ou -Z selon convention
    let facing_dir = Vec3::new(actor_yaw.cos(), 0.0, actor_yaw.sin());
    let dot = facing_dir.dot(target_dir).clamp(-1.0, 1.0);
    dot.acos() <= max_angle_rad
}

/// Formule de calcul d'atténuation d'armure standard WoW 3.3.5a
pub fn calculate_armor_reduction(armor: f32, attacker_level: u32) -> f32 {
    let k = match attacker_level {
        0..=59 => 85.0 * (attacker_level as f32) + 400.0,
        60..=80 => 467.5 * (attacker_level as f32) - 22167.5,
        _ => 467.5 * 80.0 - 22167.5,
    };
    let reduction = armor / (armor + k);
    reduction.clamp(0.0, 0.75) // Cap à 75% d'absorption
}
