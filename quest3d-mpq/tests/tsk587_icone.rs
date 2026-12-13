//! TSK-587 : l'icône d'objet est correcte dans l'arène mais n'atteint pas
//! l'écran. Ce test interroge la même chaîne que `load_texture` : lecture MPQ
//! puis décodage BLP.

#[test]
fn icone_inv_gauntlets_05_lisible_et_decodable() {
    let dir = &std::path::PathBuf::from(quest3d_mpq::wow("clients/Wotlk - 3/World of Warcraft HD/Data"));
    if !dir.is_dir() {
        eprintln!("client absent, test ignoré");
        return;
    }
    let extra: Vec<std::path::PathBuf> = ["enUS"].iter().map(|l| dir.join(l)).filter(|p| p.is_dir()).collect();
    let mpq = quest3d_mpq::MpqSet::open(dir, &extra).expect("ouverture MpqSet");

    for chemin in [
        r"Interface\Icons\INV_Gauntlets_05",
        r"Interface\Icons\INV_Gauntlets_05.blp",
        r"Interface\ContainerFrame\UI-Bags-Bank.blp",
        r"Interface\MoneyFrame\UI-MoneyIcons.blp",
    ] {
        match mpq.read(chemin) {
            None => eprintln!("LU  {chemin} : absent des archives"),
            Some(octets) => match quest3d_formats::blp::decode_blp(&octets) {
                Ok((rgba, w, h)) => eprintln!("LU  {chemin} : {} octets -> {w}x{h} ({} rgba)", octets.len(), rgba.len()),
                Err(e) => eprintln!("LU  {chemin} : {} octets -> DÉCODAGE EN ÉCHEC : {e}", octets.len()),
            },
        }
    }
}
