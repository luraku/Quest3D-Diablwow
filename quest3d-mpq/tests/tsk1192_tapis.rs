//! TSK-1192 : le tapis en peau d'ours de la caserne de Hurlevent nomme `BearRug.blp`, que le client HD
//! livre en `BearRug.tga` ; sans repli, le tapis se dessinait en aplat bleu.

#[test]
fn la_texture_du_tapis_d_ours_se_lit() {
    let Some(dir) = std::env::var_os("QUEST3D_MPQ_CLIENT").map(std::path::PathBuf::from).filter(|d| d.is_dir()) else {
        eprintln!("QUEST3D_MPQ_CLIENT absent, test ignore");
        return;
    };
    let mpq = quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]).expect("archives");
    let octets = mpq.read(r"world\generic\human\passive doodads\rugs\bearrug.blp").expect("texture du tapis");
    let (rgba, w, h) = quest3d_formats::blp::decode_blp(&octets).expect("decodage");
    assert_eq!((w, h), (512, 512));
    // Une vraie peau : des tons varies, pas un aplat.
    let distincts: std::collections::HashSet<_> = rgba.as_chunks::<4>().0.iter().step_by(97).map(|p| [p[0], p[1], p[2]]).collect();
    assert!(distincts.len() > 50, "{} teintes", distincts.len());
}
