//! Read-only, headless check of the same dataset selector used at game startup.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = args.get(1).map(String::as_str).unwrap_or("assets/vfx");
    let profile = args.get(2).map(String::as_str).unwrap_or("auto");
    let server = args.get(3).map(String::as_str).unwrap_or("wotlk-3.3.5a");
    let dataset = quest3d_vfx::datasets::select_vfx_dataset(std::path::Path::new(root), profile, server)
        .unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
    for (name, png) in &dataset.textures {
        image::load_from_memory(png).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    println!("profile={} generation={} source={} spells={} geometry={} textures={} (all PNGs decoded)",
        dataset.profile, dataset.generation, dataset.table.manifest.source,
        dataset.table.spells.len(), dataset.geometry.len(), dataset.textures.len());
    for id in ["403", "8921"] {
        if let Some(spell) = dataset.table.spells.get(id) {
            println!("spell {id}: {} (school {})", spell.name, spell.school_mask);
        }
    }
}
