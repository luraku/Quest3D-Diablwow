use glam::{Quat, Vec3};
use quest3d_formats::m2::AnimKeyframes;

/// Échantillonne un canal de translation/scale (`value_dim == 3`) par interpolation linéaire
/// entre les deux keyframes encadrant `time_ms`. Clampe aux bornes hors intervalle (pas de
/// bouclage de séquence à ce niveau — c'est la responsabilité de l'appelant, cf. WoW
/// `M2Sequence.duration`/`flags`).
pub fn sample_vec3(kf: &AnimKeyframes, time_ms: u32) -> Option<Vec3> {
    let (a, b, t) = surrounding_pair(kf, time_ms)?;
    let va = kf.values_f32[a];
    let vb = kf.values_f32[b];
    Some(Vec3::new(va[0], va[1], va[2]).lerp(Vec3::new(vb[0], vb[1], vb[2]), t))
}

/// Échantillonne un canal de rotation (`value_dim == 4`) par interpolation sphérique (slerp)
/// entre les deux keyframes encadrant `time_ms`.
pub fn sample_quat(kf: &AnimKeyframes, time_ms: u32) -> Option<Quat> {
    let (a, b, t) = surrounding_pair(kf, time_ms)?;
    let va = kf.values_f32[a];
    let vb = kf.values_f32[b];
    let qa = Quat::from_xyzw(va[0], va[1], va[2], va[3]).normalize();
    let qb = Quat::from_xyzw(vb[0], vb[1], vb[2], vb[3]).normalize();
    Some(qa.slerp(qb, t))
}

/// Trouve l'index des deux keyframes encadrant `time_ms` et le ratio d'interpolation `t`
/// entre elles (clampé à `[0, 1]`, saturé aux bornes si `time_ms` est hors intervalle).
fn surrounding_pair(kf: &AnimKeyframes, time_ms: u32) -> Option<(usize, usize, f32)> {
    let ts = &kf.timestamps_ms;
    if ts.is_empty() || ts.len() != kf.values_f32.len() {
        return None;
    }
    if ts.len() == 1 || time_ms <= ts[0] {
        return Some((0, 0, 0.0));
    }
    if time_ms >= *ts.last().unwrap() {
        let last = ts.len() - 1;
        return Some((last, last, 0.0));
    }
    let next = ts.iter().position(|&t| t > time_ms).unwrap();
    let prev = next - 1;
    let span = (ts[next] - ts[prev]) as f32;
    let t = if span > 0.0 { (time_ms - ts[prev]) as f32 / span } else { 0.0 };
    Some((prev, next, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec3_keyframes() -> AnimKeyframes {
        AnimKeyframes {
            timestamps_ms: vec![0, 1000],
            values_f32: vec![[0.0, 0.0, 0.0, 0.0], [10.0, 0.0, 0.0, 0.0]],
            value_dim: 3,
        }
    }

    #[test]
    fn sample_vec3_interpolates_at_midpoint() {
        let kf = vec3_keyframes();
        let v = sample_vec3(&kf, 500).unwrap();
        assert!((v.x - 5.0).abs() < 1e-4);
    }

    #[test]
    fn sample_vec3_clamps_before_and_after_range() {
        let kf = vec3_keyframes();
        assert_eq!(sample_vec3(&kf, 0).unwrap(), Vec3::ZERO);
        assert_eq!(sample_vec3(&kf, 5000).unwrap(), Vec3::new(10.0, 0.0, 0.0));
    }

    #[test]
    fn sample_quat_slerp_at_midpoint_is_normalized() {
        let kf = AnimKeyframes {
            timestamps_ms: vec![0, 1000],
            values_f32: vec![[0.0, 0.0, 0.0, 1.0], [0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2]],
            value_dim: 4,
        };
        let q = sample_quat(&kf, 500).unwrap();
        assert!((q.length() - 1.0).abs() < 1e-4);
    }
}
