//! TSK-1429 : manches 3D (groupe 8), gants (groupe 4) et robe (groupe 13) d'après l'équipement, sur le
//! client 3.3.5a réel (`QUEST3D_MPQ_CLIENT`) : modèles de chaque race, `Item.dbc`, `ItemDisplayInfo.dbc`,
//! `CreatureDisplayInfoExtra.dbc`.

use quest3d_char::{should_render_geoset, GeosetContext, ItemDisplayInfoIndex};
use quest3d_formats::dbc::DbcTable;
use quest3d_formats::m2::M2Skin;
use quest3d_mpq::MpqSet;
use std::collections::{BTreeMap, HashSet};

const RACES: [&str; 10] = ["Human", "Orc", "Dwarf", "NightElf", "Scourge", "Tauren", "Gnome", "Troll", "BloodElf", "Draenei"];

fn client() -> Option<MpqSet> {
    let d = quest3d_mpq::chemin_du_client_de_test();
    MpqSet::open(d, &[format!("{d}/enUS")]).ok()
}

/// (race, sexe) -> sous-maillages du `.skin` 00 du modèle.
fn modeles(set: &MpqSet) -> BTreeMap<(usize, usize), Vec<u16>> {
    let mut m = BTreeMap::new();
    for (r, race) in RACES.iter().enumerate() {
        for (s, sexe) in ["Male", "Female"].iter().enumerate() {
            let chemin = format!(r"Character\{race}\{sexe}\{race}{sexe}00.skin");
            let skin = M2Skin::parse(&set.read(&chemin).unwrap_or_else(|| panic!("{chemin} absent"))).expect("skin");
            m.insert((r, s), skin.submeshes.iter().map(|sm| sm.id).collect());
        }
    }
    m
}

/// display_id -> InventoryType, depuis `Item.dbc` (colonnes 5 et 6).
fn types_d_objet(set: &MpqSet) -> BTreeMap<u32, u32> {
    let table = DbcTable::parse(&set.read(r"DBFilesClient\Item.dbc").expect("Item.dbc")).expect("Item.dbc");
    (0..table.record_count).filter_map(|i| table.get_row_by_index(i)).map(|r| (r.get_u32(5), r.get_u32(6))).collect()
}

fn rendus(ids: &[u16], ctx: &GeosetContext, groupe: u16) -> Vec<u16> {
    let mut v: Vec<u16> = ids.iter().copied().filter(|&id| id / 100 == groupe && should_render_geoset(id, ctx)).collect();
    v.dedup();
    v
}

#[test]
fn tsk1429_un_torse_a_manches_dessine_801_plus_n_dans_chaque_race() {
    let Some(set) = client() else {
        eprintln!("[ignore] client WotLK absent");
        return;
    };
    let index = ItemDisplayInfoIndex::load(&set);
    let types = types_d_objet(&set);
    let modeles = modeles(&set);
    // Torses (5), robes (20) et chemises (4) portés.
    let torses: Vec<(u32, u32, [u32; 3])> = types
        .iter()
        .filter(|(_, t)| matches!(**t, 4 | 5 | 20))
        .filter_map(|(&d, &t)| index.geoset_groups.get(&d).map(|g| (d, t, *g)))
        .collect();
    let mut par_valeur: BTreeMap<u32, usize> = BTreeMap::new();
    for (_, _, g) in &torses {
        *par_valeur.entry(g[0]).or_default() += 1;
    }
    println!("torses/robes/chemises a geosetGroup : {} ; geosetGroup[0] -> nombre {par_valeur:?}", torses.len());
    assert!(par_valeur.get(&1).copied().unwrap_or(0) > 50, "des torses a manches 802 existent");

    let mut verifies = 0;
    for ((r, s), ids) in &modeles {
        assert!(ids.contains(&802) && ids.contains(&803), "{}{s} : 802 et 803 attendus", RACES[*r]);
        assert!(!ids.contains(&801), "801 (« none ») n'a pas de maillage");
        for &(d, t, g) in &torses {
            let emplacement = if t == 4 { 3 } else { 4 };
            let mut equipes = [None; 19];
            equipes[emplacement] = Some(d);
            let present = |id: u16| ids.contains(&id);
            let ctx = GeosetContext { equipement: index.geosets_d_equipement(&equipes, present), ..Default::default() };
            let manches = rendus(ids, &ctx, 8);
            let attendu = 801 + g[0] as u16;
            if g[0] == 0 {
                assert!(manches.is_empty(), "display {d} sans manches : {manches:?}");
            } else if ids.contains(&attendu) {
                assert_eq!(manches, vec![attendu], "display {d} (race {r} sexe {s})");
                verifies += 1;
            } else {
                assert!(manches.is_empty(), "display {d} : {attendu} absent du modele, rien a dessiner");
            }
            for groupe in [4, 5, 8, 9, 11, 13] {
                assert!(rendus(ids, &ctx, groupe).len() <= 1, "display {d} : double geoset du groupe {groupe}");
            }
            if g[2] > 0 {
                assert_eq!(rendus(ids, &ctx, 13), vec![1301 + g[2] as u16], "robe {d}");
            }
        }
    }
    println!("{verifies} couples (modele, torse a manches) dessinent 801+n");
    assert!(verifies > 1000);
}

#[test]
fn tsk1429_gants_et_robe_sur_les_pnj_habilles() {
    let Some(set) = client() else {
        eprintln!("[ignore] client WotLK absent");
        return;
    };
    let index = ItemDisplayInfoIndex::load(&set);
    let modeles = modeles(&set);
    let table = DbcTable::parse(&set.read(r"DBFilesClient\CreatureDisplayInfoExtra.dbc").expect("extra")).expect("extra");
    // Colonnes 8.. : casque, epaules, chemise, torse, ceinture, jambes, pieds, poignets, mains, tabard, cape
    // (meme correspondance que `M2ModelCache`).
    let vers = [0usize, 2, 3, 4, 5, 6, 7, 8, 9, 18, 14];
    let (mut pnj, mut manches, mut masquees_par_gants, mut robes, mut robes_des_jambes) = (0, 0, 0, 0, 0);
    let (mut bottes_vues, mut genouilleres) = (0, 0);
    let mut races_vues = HashSet::new();
    for i in 0..table.record_count {
        let Some(row) = table.get_row_by_index(i) else { continue };
        let (race, sexe) = (row.get_u32(1) as usize, row.get_u32(2) as usize);
        let Some(r) = [1usize, 2, 3, 4, 5, 6, 7, 8, 10, 11].iter().position(|&x| x == race) else { continue };
        let Some(ids) = modeles.get(&(r, sexe)) else { continue };
        let mut equipes = [None; 19];
        for (c, &e) in vers.iter().enumerate() {
            equipes[e] = Some(row.get_u32(8 + c)).filter(|&d| d > 0);
        }
        let g = |e: usize| equipes[e].and_then(|d| index.geoset_groups.get(&d).copied()).unwrap_or([0; 3]);
        let ctx = GeosetContext { equipement: index.geosets_d_equipement(&equipes, |id| ids.contains(&id)), ..Default::default() };
        pnj += 1;
        races_vues.insert(r);
        for groupe in [4, 5, 8, 9, 11, 13] {
            assert!(rendus(ids, &ctx, groupe).len() <= 1, "extra {} : double geoset du groupe {groupe}", row.get_u32(0));
        }
        let sleeves = rendus(ids, &ctx, 8);
        if g(9)[0] > 0 {
            assert!(sleeves.is_empty(), "extra {} : gants a geoset, manches {sleeves:?}", row.get_u32(0));
            if g(4)[0] > 0 || g(3)[0] > 0 {
                masquees_par_gants += 1;
            }
            let attendu = 401 + g(9)[0] as u16;
            assert_eq!(rendus(ids, &ctx, 4), vec![if ids.contains(&attendu) { attendu } else { 401 }]);
        } else {
            assert_eq!(rendus(ids, &ctx, 4), vec![401]);
            let n = if g(4)[0] > 0 { g(4)[0] } else { g(3)[0] };
            if n > 0 && ids.contains(&(801 + n as u16)) {
                assert_eq!(sleeves, vec![801 + n as u16]);
                manches += 1;
            }
        }
        let r2 = if g(4)[2] > 0 { g(4)[2] } else { g(6)[2] };
        if r2 > 0 {
            assert_eq!(rendus(ids, &ctx, 13), vec![1301 + r2 as u16]);
            // TSK-1429 suite : sous une robe, ni bottes, ni genouilleres, ni groupe 11.
            assert!(rendus(ids, &ctx, 5).is_empty() && rendus(ids, &ctx, 9).is_empty() && rendus(ids, &ctx, 11).is_empty());
            robes += 1;
            if g(4)[2] == 0 { robes_des_jambes += 1; }
        } else {
            assert_eq!(rendus(ids, &ctx, 13), if ids.contains(&1301) { vec![1301] } else { vec![] }, "jambes nues");
            let bottes = 501 + g(7)[0] as u16;
            let attendu = if g(7)[0] > 0 && ids.contains(&bottes) { vec![bottes] } else if ids.contains(&501) { vec![501] } else { vec![] };
            assert_eq!(rendus(ids, &ctx, 5), attendu, "extra {} : bottes", row.get_u32(0));
            let genoux = 901 + g(6)[1] as u16;
            let attendu = if g(6)[1] > 0 && g(7)[0] == 0 && ids.contains(&genoux) { vec![genoux] } else { vec![] };
            if !attendu.is_empty() {
                genouilleres += 1;
            }
            assert_eq!(rendus(ids, &ctx, 9), attendu, "extra {} : genouilleres", row.get_u32(0));
            if g(7)[0] > 0 && ids.contains(&bottes) {
                bottes_vues += 1;
            }
        }
    }
    println!("{pnj} PNJ habilles ({} races) : {manches} a manches, {masquees_par_gants} manches masquees par des gants, {robes} robes (dont {robes_des_jambes} par les jambes), {bottes_vues} bottes 3D, {genouilleres} genouilleres", races_vues.len());
    assert!(pnj > 10_000 && manches > 1000 && masquees_par_gants > 20 && robes > 500 && bottes_vues > 100);
}
