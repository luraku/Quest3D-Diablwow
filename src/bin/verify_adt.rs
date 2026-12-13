// TSK-009 : relecture croisée d'un fichier .adt généré par scripts/write_adt.py
// via le parser Rust indépendant quest3d_formats::adt::AdtTile, avant industrialisation.
// Usage: cargo run --bin verify_adt -- <chemin.adt>
use quest3d_formats::adt::AdtTile;
use std::path::Path;

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: {} <chemin.adt>", args[0]);
        std::process::exit(2);
    }
    let path = Path::new(&args[1]);
    let bytes = quest3d_plateforme::fs::read(path).expect("lecture du fichier .adt");
    println!("Fichier: {} ({} octets)", path.display(), bytes.len());

    let adt = AdtTile::parse(&bytes).expect("parsing ADT échoué");
    println!("Version: {}", adt.version);
    println!("Textures MTEX ({}):", adt.textures.len());
    for (i, t) in adt.textures.iter().enumerate() {
        println!("  [{i}] {t}");
    }
    println!("Chunks MCNK: {}", adt.chunks.len());
    assert_eq!(adt.chunks.len(), 256, "un ADT complet doit contenir 256 chunks MCNK");

    let mesh = adt.triangulate(16, 10, 0.0, 0.0, false);
    println!(
        "Maillage tuile: {} sommets, {} indices ({} triangles)",
        mesh.positions.len(),
        mesh.indices.len(),
        mesh.indices.len() / 3
    );
    assert_eq!(mesh.positions.len(), 256 * 145);
    assert_eq!(mesh.chunk_index_offsets.len(), 256);

    let mut min_h = f32::MAX;
    let mut max_h = f32::MIN;
    for p in &mesh.positions {
        min_h = min_h.min(p[1]);
        max_h = max_h.max(p[1]);
    }
    println!("Plage de hauteurs (scène Bevy, axe Y): {min_h:.2} .. {max_h:.2}");

    let c00 = adt.get_chunk(0, 0).expect("chunk (0,0) présent");
    println!(
        "Chunk (0,0): n_layers={}, area_id={}, holes={}",
        c00.layers.len(),
        c00.area_id,
        c00.holes
    );
    assert_eq!(c00.layers.len(), 1, "1 seule couche de texture attendue (portée réduite)");

    for (i, chunk) in adt.chunks.iter().enumerate() {
        let expected_x = (i % 16) as u32;
        let expected_y = (i / 16) as u32;
        assert_eq!(chunk.index_x, expected_x, "index_x incohérent au chunk {i}");
        assert_eq!(chunk.index_y, expected_y, "index_y incohérent au chunk {i}");
    }
    println!("Indices index_x/index_y cohérents sur les 256 chunks.");

    println!("\n✅ Validation OK : {} relu et cohérent avec le parser indépendant.", path.display());
}
