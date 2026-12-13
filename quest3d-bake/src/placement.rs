//! TSK-313 : déplacé tel quel depuis `src/placements.rs` du client Quest3D --
//! lecture des placements bakés (`adt_<tx>_<ty>.json`). TSK-1426 : le type
//! `Placement` est dans `quest3d-monde`.

use quest3d_monde::Placement;
use std::path::Path;

pub fn load_placements(path: &Path) -> Vec<Placement> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_placements_from_json() {
        let dir = std::env::temp_dir().join("quest3d_bake_test_placements");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("adt_32_49.json");
        std::fs::write(
            &path,
            r#"[{"hash":"abc123","kind":"m2","model":"WORLD/GENERIC/BARREL.M2","pos":[1.0,2.0,3.0],"rot":[0.0,90.0,0.0],"scale":1.0}]"#,
        )
        .unwrap();

        let placements = load_placements(&path);
        assert_eq!(placements.len(), 1);
        assert_eq!(placements[0].hash, "abc123");
        assert_eq!(placements[0].kind, "m2");
        assert_eq!(placements[0].model, "WORLD/GENERIC/BARREL.M2");
        assert_eq!(placements[0].pos, [1.0, 2.0, 3.0]);
        assert_eq!(placements[0].rot, [0.0, 90.0, 0.0]);
        assert_eq!(placements[0].scale, 1.0);

        // Fichier absent -> liste vide (comportement historique silencieux).
        assert!(load_placements(&dir.join("absent.json")).is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }
}
