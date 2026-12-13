//! TSK-1081 (sonde) : ecart entre la hauteur MDDF des decors et la hauteur du terrain ADT au meme
//! point, sur une tuile d'Elwynn. `cargo test -p quest3d-mpq --test tsk1081_decors_au_sol -- --ignored --nocapture`.

#[test]
#[ignore]
fn ecart_decors_terrain_elwynn() {
    let Some(dir) = std::env::var_os("QUEST3D_MPQ_CLIENT").map(std::path::PathBuf::from) else { return };
    let mpq = quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]).expect("archives");
    for (tx, ty) in [(32, 48), (32, 49), (31, 49)] {
        let Some(o) = mpq.read(&format!("World\\Maps\\Azeroth\\Azeroth_{tx}_{ty}.adt")) else { println!("[sonde] {tx}_{ty} absente"); continue };
        let tuile = quest3d_formats::adt::AdtTile::parse(&o).expect("adt");
        println!("[sonde] {tx}_{ty} : {} octets, {} decors, {} chunks ; premier {:?}", o.len(), tuile.doodad_placements.len(), tuile.chunks.len(), tuile.doodad_placements.first().map(|d| d.position));
        const C: f32 = 17066.666;
        let mut ecarts: Vec<(f32, String)> = tuile
            .doodad_placements
            .iter()
            .filter_map(|d| {
                let (wx, wy) = (C - d.position[2], C - d.position[0]);
                let h = quest3d_formats::adt::hauteur_du_sol(&tuile, ty, tx, wx, wy)?;
                Some((d.position[1] - h, format!("{} @ {wx:.1} {wy:.1} {:.1}", tuile.doodad_names.get(d.name_id as usize).cloned().unwrap_or_default(), d.position[1])))
            })
            .collect();
        ecarts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = ecarts.len();
        if n == 0 { continue }
        let q = |f: f32| ecarts[((n as f32 - 1.0) * f) as usize].0;
        println!("[sonde] tuile {tx}_{ty} : {n} decors, ecart decor - terrain : q10 {:.2} mediane {:.2} q90 {:.2}", q(0.1), q(0.5), q(0.9));
        for (e, nom) in ecarts.iter().filter(|(_, n)| n.to_lowercase().contains("catapult") || n.to_lowercase().contains("cart")).take(6) {
            println!("[sonde]    {e:.2} {nom}");
        }
    }
}
