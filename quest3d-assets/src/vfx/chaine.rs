//! TSK-1009 etape 5, partie 1 -- la chaine des visuels de sorts : `Spell.dbc` -> `SpellVisual.dbc`
//! -> `SpellVisualKit.dbc` -> `SpellVisualEffectName.dbc`, portage a l'identique de
//! `wow_spell_visuals.py::load_spell_visual_chain` (memes colonnes, memes replis, meme
//! couverture). Pour chaque sort : chemins `.m2` des phases precast, cast, impact, etat et
//! canalisation, modele du missile, nom du slot de chaque couche, vitesse du missile.

use std::collections::{BTreeMap, HashMap};

use quest3d_formats::dbc::{DbcRow, DbcTable};
use quest3d_mpq::MpqSet;
use serde::Serialize;

/// Colonnes de `Spell.dbc` (nom, visuel 0, masque d'ecole) selon le nombre de champs : 234 pour la
/// 3.3.5a, 239 pour la table 3.0 qui ne sort que si les archives sont mal ordonnees.
fn disposition_de_spell(champs: usize) -> Option<(usize, usize, usize)> {
    match champs {
        234 => Some((136, 131, 225)),
        239 => Some((142, 137, 231)),
        _ => None,
    }
}
const SPELL_VITESSE: usize = 47;

const SV_PRECAST: usize = 1;
const SV_CAST: usize = 2;
const SV_IMPACT: usize = 3;
const SV_ETAT: usize = 4;
const SV_CANALISATION: usize = 6;
const SV_MISSILE: usize = 8;
/// TSK-1188 : `PersistentAreaKit`, le visuel d'une zone au sol (Ouragan : `Druid_Astral_Storm`).
const SV_ZONE_PERSISTANTE: usize = 25;
/// TSK-1188 : `ImpactAreaKit`, joue a l'arrivee sur la zone (Blizzard : `Blizzard_Spawn2`).
const SV_ZONE_IMPACT: usize = 24;
/// Slots de `SpellVisualKit.dbc`, dans l'ordre de priorite du script.
const SLOTS_DU_KIT: [(&str, usize); 10] = [
    ("SpecialEffect0", 11),
    ("BaseEffect", 5),
    ("LeftHandEffect", 6),
    ("RightHandEffect", 7),
    ("ChestEffect", 4),
    ("HeadEffect", 3),
    ("BreathEffect", 8),
    ("SpecialEffect1", 12),
    ("SpecialEffect2", 13),
    // TSK-1188 : modele pose dans le monde (Mort et decomposition : `DeathAndDecay_Area_Runes`,
    // Blizzard : `Blizzard_Spawn2`), seul visuel du kit de zone de ces sorts.
    ("WorldEffect", 14),
];
const SVEN_CHEMIN: usize = 2;

/// Le visuel d'un sort, au format de `spell_vfx_full_table.json` (`quest3d_vfx::SpellVisualEntry`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct VisuelDeSort {
    pub name: String,
    pub school_mask: u32,
    pub visual_id: u32,
    pub precast: Vec<String>,
    pub cast: Vec<String>,
    pub impact: Vec<String>,
    pub state: Vec<String>,
    pub channel: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub area: Vec<String>,
    pub missile: String,
    pub slots: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
}

/// Ce que la chaine perd a chaque etape (pour le manifeste).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Couverture {
    pub spell_visual_kit_effect_refs: usize,
    pub spell_visual_kit_effect_refs_resolved: usize,
    pub spell_visual_missile_refs: usize,
    pub spell_visual_missile_refs_resolved: usize,
    pub spells_with_visual_id: usize,
    pub spells_with_visual_id_resolved: usize,
}

/// `.mdx` (extension d'origine parfois stockee) -> `.m2`.
pub fn chemin_m2(chemin: &str) -> String {
    // TSK-1270 : un modele du client 4.4 est un FileDataID (`fdid:<n>`), lu tel quel.
    if chemin.starts_with("fdid:") {
        return chemin.to_string();
    }
    match chemin.rfind('.') {
        Some(i) => format!("{}.m2", &chemin[..i]),
        None => format!("{chemin}.m2"),
    }
}

fn champ(row: &DbcRow<'_>, champs: usize, i: usize) -> u32 {
    if i < champs {
        row.get_u32(i)
    } else {
        0
    }
}

fn lire(set: &MpqSet, nom: &str) -> Result<DbcTable, String> {
    let octets = set.read(&format!("DBFilesClient\\{nom}")).ok_or_else(|| format!("{nom} introuvable dans le client (DBFilesClient\\{nom})"))?;
    DbcTable::parse(&octets).map_err(|e| format!("{nom} : {e}"))
}

#[derive(Default)]
struct Phases {
    precast: Vec<String>,
    cast: Vec<String>,
    impact: Vec<String>,
    state: Vec<String>,
    channel: Vec<String>,
    area: Vec<String>,
    missile: String,
    slots: BTreeMap<String, Vec<String>>,
}

/// La chaine pour tous les sorts qui ont au moins un modele, et sa couverture.
pub fn chaine_des_visuels(set: &MpqSet) -> Result<(BTreeMap<u32, VisuelDeSort>, Couverture), String> {
    let mut couverture = Couverture::default();

    let t = lire(set, "SpellVisualEffectName.dbc")?;
    let mut chemins_d_effet: HashMap<u32, String> = HashMap::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let id = r.get_u32(0);
        let chemin = if SVEN_CHEMIN < t.field_count { r.get_string(SVEN_CHEMIN) } else { "" };
        if id != 0 && !chemin.is_empty() {
            chemins_d_effet.insert(id, chemin_m2(chemin));
        }
    }

    let t = lire(set, "SpellVisualKit.dbc")?;
    let mut slots_du_kit: HashMap<u32, Vec<(&'static str, u32)>> = HashMap::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let kit = r.get_u32(0);
        if kit == 0 {
            continue;
        }
        let slots: Vec<(&'static str, u32)> = SLOTS_DU_KIT.iter().map(|&(n, c)| (n, champ(&r, t.field_count, c))).filter(|(_, e)| *e != 0).collect();
        couverture.spell_visual_kit_effect_refs += slots.len();
        couverture.spell_visual_kit_effect_refs_resolved += slots.iter().filter(|(_, e)| chemins_d_effet.contains_key(e)).count();
        if !slots.is_empty() {
            slots_du_kit.insert(kit, slots);
        }
    }
    let chemins_du_kit = |kit: u32| -> (Vec<String>, Vec<String>) {
        let mut chemins = Vec::new();
        let mut noms = Vec::new();
        for (nom, effet) in slots_du_kit.get(&kit).map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(c) = chemins_d_effet.get(effet) {
                chemins.push(c.clone());
                noms.push(nom.to_string());
            }
        }
        (chemins, noms)
    };

    let t = lire(set, "SpellVisual.dbc")?;
    let mut visuels: HashMap<u32, Phases> = HashMap::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let vid = r.get_u32(0);
        if vid == 0 {
            continue;
        }
        let kit = |c: usize| chemins_du_kit(champ(&r, t.field_count, c));
        let mut p = Phases::default();
        let (precast, s) = kit(SV_PRECAST);
        p.precast = precast;
        p.slots.insert("precast".into(), s);
        let (mut cast, mut s) = kit(SV_CAST);
        let missile_id = champ(&r, t.field_count, SV_MISSILE);
        p.missile = if missile_id != 0 { chemins_d_effet.get(&missile_id).cloned().unwrap_or_default() } else { String::new() };
        if missile_id != 0 {
            couverture.spell_visual_missile_refs += 1;
            if !p.missile.is_empty() {
                couverture.spell_visual_missile_refs_resolved += 1;
            }
        }
        if cast.is_empty() && !p.missile.is_empty() {
            cast = vec![p.missile.clone()];
            s = vec!["MissileSubstitution".into()];
        }
        p.cast = cast;
        p.slots.insert("cast".into(), s);
        let (mut impact, mut s) = kit(SV_IMPACT);
        if impact.is_empty() && !p.missile.is_empty() {
            impact = vec![p.missile.clone()];
            s = vec!["MissileSubstitution".into()];
        }
        p.impact = impact;
        p.slots.insert("impact".into(), s);
        let (state, s) = kit(SV_ETAT);
        p.state = state;
        let (channel, sc) = kit(SV_CANALISATION);
        p.channel = channel;
        p.slots.insert("channel".into(), sc);
        p.slots.insert("state".into(), s);
        let (mut area, mut sa) = kit(SV_ZONE_IMPACT);
        let (persistante, sp) = kit(SV_ZONE_PERSISTANTE);
        for (c, n) in persistante.into_iter().zip(sp) {
            if !area.contains(&c) {
                area.push(c);
                sa.push(n);
            }
        }
        p.area = area;
        p.slots.insert("area".into(), sa);
        if !(p.precast.is_empty() && p.cast.is_empty() && p.impact.is_empty() && p.state.is_empty() && p.channel.is_empty() && p.area.is_empty() && p.missile.is_empty()) {
            visuels.insert(vid, p);
        }
    }

    // TSK-1270 : client 4.4 sans `Spell.dbc` : la table des effets fabriquee (sort, visuel, ecole, vitesse, nom).
    let (t, (col_nom, col_visuel, col_ecole), col_vitesse) = match lire(set, "Spell.dbc") {
        Ok(t) => {
            let d = disposition_de_spell(t.field_count).ok_or_else(|| format!("Spell.dbc : disposition inconnue ({} champs)", t.field_count))?;
            (t, d, SPELL_VITESSE)
        }
        Err(e) => match lire(set, "SpellXSpellVisual.dbc") {
            Ok(t) if t.field_count == 5 => (t, (4, 1, 2), 3),
            _ => return Err(e),
        },
    };
    let mut sorts = BTreeMap::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let id = r.get_u32(0);
        let vid = champ(&r, t.field_count, col_visuel);
        if id == 0 || vid == 0 {
            continue;
        }
        couverture.spells_with_visual_id += 1;
        let Some(p) = visuels.get(&vid) else { continue };
        let nom = r.get_string(col_nom);
        let vitesse = r.get_f32(col_vitesse);
        sorts.insert(
            id,
            VisuelDeSort {
                name: if nom.is_empty() { format!("Spell#{id}") } else { nom.to_string() },
                school_mask: champ(&r, t.field_count, col_ecole),
                visual_id: vid,
                precast: p.precast.clone(),
                cast: p.cast.clone(),
                impact: p.impact.clone(),
                state: p.state.clone(),
                channel: p.channel.clone(),
                area: p.area.clone(),
                missile: p.missile.clone(),
                slots: p.slots.clone(),
                speed: (vitesse > 0.0 && vitesse < 1000.0).then(|| (vitesse * 1000.0).round() / 1000.0),
            },
        );
    }
    couverture.spells_with_visual_id_resolved = sorts.len();
    Ok((sorts, couverture))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use quest3d_mpq::ecriture::ecrire_une_archive;
    use std::path::Path;

    /// Table WDBC : `lignes` de (colonne, valeur), `chaines` le bloc de texte.
    pub fn table(champs: usize, lignes: &[Vec<(usize, u32)>], chaines: &[u8]) -> Vec<u8> {
        let mut o = b"WDBC".to_vec();
        for v in [lignes.len() as u32, champs as u32, (champs * 4) as u32, chaines.len() as u32] {
            o.extend(v.to_le_bytes());
        }
        for l in lignes {
            let mut r = vec![0u32; champs];
            for &(c, v) in l {
                r[c] = v;
            }
            for v in r {
                o.extend(v.to_le_bytes());
            }
        }
        o.extend(chaines);
        o
    }

    /// Boule de feu (visuel 7 : precast mains, missile, impact) ; Eclair de givre (visuel 8 :
    /// cast seul, missile non resolu) ; un sort sans visuel ; un visuel vers un kit vide.
    /// Bloc de chaines WDBC et la position de chacune.
    pub fn chaines(textes: &[&str]) -> (Vec<u8>, Vec<u32>) {
        let mut bloc = vec![0u8];
        let mut positions = Vec::new();
        for t in textes {
            positions.push(bloc.len() as u32);
            bloc.extend(t.as_bytes());
            bloc.push(0);
        }
        (bloc, positions)
    }

    pub fn archives() -> Vec<(String, Vec<u8>)> {
        let (bloc, p) = chaines(&["Spells\\FireBall_Precast_Hand.mdx", "Spells\\FireBall_Missile.m2", "Spells\\Fire_Impact.m2", "Spells\\Frost_Cast_Hand.m2"]);
        let sven = table(7, &[vec![(0, 1), (2, p[0])], vec![(0, 2), (2, p[1])], vec![(0, 3), (2, p[2])], vec![(0, 4), (2, p[3])]], &bloc);
        let kits = table(38, &[vec![(0, 10), (6, 1), (7, 1)], vec![(0, 11), (5, 3)], vec![(0, 12), (7, 4)], vec![(0, 13), (11, 99)]], &[]);
        let visuels = table(32, &[vec![(0, 7), (1, 10), (3, 11), (8, 2)], vec![(0, 8), (2, 12), (8, 77)], vec![(0, 9), (1, 13)]], &[]);
        let (bloc, n) = chaines(&["Fireball", "Frostbolt", "Rien"]);
        let sorts = table(234, &[
            vec![(0, 133), (131, 7), (136, n[0]), (225, 4), (47, 24f32.to_bits())],
            vec![(0, 116), (131, 8), (136, n[1]), (225, 16)],
            vec![(0, 5), (136, n[2])],
            vec![(0, 6), (131, 9), (136, n[2])],
        ], &bloc);
        vec![
            ("DBFilesClient\\SpellVisualEffectName.dbc".into(), sven),
            ("DBFilesClient\\SpellVisualKit.dbc".into(), kits),
            ("DBFilesClient\\SpellVisual.dbc".into(), visuels),
            ("DBFilesClient\\Spell.dbc".into(), sorts),
        ]
    }

    pub fn ensemble(nom: &str, fichiers: &[(String, Vec<u8>)]) -> (MpqSet, std::path::PathBuf) {
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-vfx-{nom}-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        let refs: Vec<(&str, &[u8])> = fichiers.iter().map(|(n, o)| (n.as_str(), o.as_slice())).collect();
        quest3d_plateforme::fs::write(d.join("common.MPQ"), ecrire_une_archive(&refs)).unwrap();
        (MpqSet::open(&d, &[] as &[&Path]).unwrap(), d)
    }

    #[test]
    fn la_chaine_suit_le_script_python() {
        let (set, d) = ensemble("chaine", &archives());
        let (sorts, c) = chaine_des_visuels(&set).unwrap();
        let feu = &sorts[&133];
        assert_eq!(feu.name, "Fireball");
        assert_eq!((feu.school_mask, feu.visual_id, feu.speed), (4, 7, Some(24.0)));
        assert_eq!(feu.precast, ["Spells\\FireBall_Precast_Hand.m2", "Spells\\FireBall_Precast_Hand.m2"], ".mdx -> .m2, deux mains");
        assert_eq!(feu.slots["precast"], ["LeftHandEffect", "RightHandEffect"]);
        assert_eq!(feu.missile, "Spells\\FireBall_Missile.m2");
        assert_eq!(feu.cast, std::slice::from_ref(&feu.missile), "cast vide : repli sur le missile");
        assert_eq!(feu.slots["cast"], ["MissileSubstitution"]);
        assert_eq!(feu.impact, ["Spells\\Fire_Impact.m2"]);
        let givre = &sorts[&116];
        assert_eq!((givre.cast.len(), givre.impact.len(), givre.missile.as_str()), (1, 0, ""), "missile 77 inconnu");
        assert!(!sorts.contains_key(&5) && !sorts.contains_key(&6), "sans visuel, ou kit sans effet resolu");
        assert_eq!(
            c,
            Couverture {
                spell_visual_kit_effect_refs: 5,
                spell_visual_kit_effect_refs_resolved: 4,
                spell_visual_missile_refs: 2,
                spell_visual_missile_refs_resolved: 1,
                spells_with_visual_id: 3,
                spells_with_visual_id_resolved: 2,
            }
        );
        // Le JSON se relit par le client.
        let json = serde_json::to_string(feu).unwrap();
        assert!(json.contains("\"slots\":{") && json.contains("\"speed\":24.0"), "{json}");
        let _ = quest3d_plateforme::fs::remove_dir_all(d);
    }
}

/// TSK-1188 : sonde des kits de zone (SpellVisual 23 InstantAreaKit, 24 ImpactAreaKit, 25 PersistentAreaKit)
/// des sorts au sol. `QUEST3D_MPQ_CLIENT=... cargo test -p quest3d-assets sonde_kits_de_zone -- --ignored --nocapture`
#[cfg(test)]
mod sonde_zone {
    use super::*;
    #[test]
    #[ignore]
    fn sonde_kits_de_zone() {
        let data = std::path::PathBuf::from(quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT").unwrap());
        let client = crate::detecter_le_client(&data).unwrap();
        let set = MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).unwrap();
        let sp = lire(&set, "Spell.dbc").unwrap();
        let (_, col_visuel, _) = disposition_de_spell(sp.field_count).unwrap();
        let sv = lire(&set, "SpellVisual.dbc").unwrap();
        let kit = lire(&set, "SpellVisualKit.dbc").unwrap();
        let sven = lire(&set, "SpellVisualEffectName.dbc").unwrap();
        fn ligne<'a>(t: &'a DbcTable, id: u32) -> Option<DbcRow<'a>> { (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).find(|r| r.get_u32(0) == id) }
        for sort in [16914u32, 10, 5740, 26573, 43265, 2120, 48505, 1510] {
            let Some(r) = ligne(&sp, sort) else { continue };
            let vid = champ(&r, sp.field_count, col_visuel);
            let v = ligne(&sv, vid).unwrap();
            let cols: Vec<u32> = (0..sv.field_count).map(|c| champ(&v, sv.field_count, c)).collect();
            println!("sort {sort} visuel {vid} champs={} : {:?}", sv.field_count, cols);
            println!("   effets {:?} auras {:?} declenche {:?}", (71..74).map(|c| r.get_u32(c)).collect::<Vec<_>>(), (95..98).map(|c| r.get_u32(c)).collect::<Vec<_>>(), (116..119).map(|c| r.get_u32(c)).collect::<Vec<_>>());
            for c in [23usize, 24, 25] {
                let k = cols[c];
                if k == 0 { continue; }
                let Some(kr) = ligne(&kit, k) else { continue };
                let effets: Vec<String> = SLOTS_DU_KIT.iter().filter_map(|(n, i)| { let e = champ(&kr, kit.field_count, *i); (e != 0).then(|| format!("{n}={}", ligne(&sven, e).map(|x| x.get_string(SVEN_CHEMIN).to_string()).unwrap_or_default())) }).collect();
                println!("   col {c} kit {k} : {effets:?} brut={:?}", (0..kit.field_count).map(|i| champ(&kr, kit.field_count, i)).collect::<Vec<_>>());
                let w = champ(&kr, kit.field_count, 14);
                if w != 0 { println!("      col14 {w} -> {:?}", ligne(&sven, w).map(|x| x.get_string(SVEN_CHEMIN).to_string())); }
            }
        }
    }

    /// TSK-1188 C05 : pour chaque sort du banc de la survie, le modele que WoWee joue a chaque phase
    /// (`spell_visual_system.cpp` : un seul modele par kit, premier emplacement non vide dans l'ordre
    /// SpecialEffect0, BaseEffect, mains, poitrine, tete, souffle, SpecialEffect1, SpecialEffect2 ; cast et impact
    /// retombent sur `MissileModel` ; aucun kit de zone) face aux modeles que Quest3D joue (`chaine_des_visuels`).
    /// Table markdown sur la sortie. `QUEST3D_MPQ_CLIENT=... cargo test -p quest3d-assets comparaison_wowee_par_sort
    /// -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn comparaison_wowee_par_sort() {
        let data = std::path::PathBuf::from(quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT").unwrap());
        let client = crate::detecter_le_client(&data).unwrap();
        let set = MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).unwrap();
        let sp = lire(&set, "Spell.dbc").unwrap();
        let (_, col_visuel, _) = disposition_de_spell(sp.field_count).unwrap();
        let sv = lire(&set, "SpellVisual.dbc").unwrap();
        let kit = lire(&set, "SpellVisualKit.dbc").unwrap();
        let sven = lire(&set, "SpellVisualEffectName.dbc").unwrap();
        fn ligne<'a>(t: &'a DbcTable, id: u32) -> Option<DbcRow<'a>> {
            (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).find(|r| r.get_u32(0) == id)
        }
        let court = |c: &str| c.rsplit(['\\', '/']).next().unwrap_or(c).trim_end_matches(".m2").to_string();
        let modele = |e: u32| ligne(&sven, e).map(|x| court(&chemin_m2(x.get_string(SVEN_CHEMIN)))).filter(|c| !c.is_empty());
        // WoWee : premier emplacement non vide du kit (les 9 premiers de `SLOTS_DU_KIT`, sans WorldEffect).
        let wowee_kit = |k: u32| -> Option<String> {
            let kr = ligne(&kit, k)?;
            SLOTS_DU_KIT[..9].iter().map(|(_, i)| champ(&kr, kit.field_count, *i)).find(|e| *e != 0).and_then(modele)
        };
        let (nous, _) = chaine_des_visuels(&set).unwrap();
        let liste = |v: &[String]| if v.is_empty() { "—".to_string() } else { v.iter().map(|c| court(c)).collect::<Vec<_>>().join(", ") };
        println!("| Sort | Nom | Phase | WoWee | Quest3D |");
        println!("| :--- | :--- | :--- | :--- | :--- |");
        let banc = [78u32, 772, 845, 6343, 20271, 879, 26573, 35395, 3044, 75, 2643, 19434, 1978, 1752, 1776, 1329, 2098, 585, 8092, 589, 15407, 45477, 43265, 45462, 49998, 403, 8050, 8042, 133, 116, 10, 42208, 686, 348, 5740, 42223, 5176, 2912, 16914, 42231];
        for sort in banc {
            let Some(r) = ligne(&sp, sort) else { continue };
            let nom = r.get_string(disposition_de_spell(sp.field_count).unwrap().0).to_string();
            let vid = champ(&r, sp.field_count, col_visuel);
            let v = ligne(&sv, vid);
            let col = |c: usize| v.as_ref().map_or(0, |v| champ(v, sv.field_count, c));
            let missile = modele(col(SV_MISSILE));
            let w_pre = wowee_kit(col(SV_PRECAST));
            let w_cast = wowee_kit(col(SV_CAST)).or_else(|| missile.clone());
            let w_imp = wowee_kit(col(SV_IMPACT)).or_else(|| missile.clone());
            let q = nous.get(&sort).cloned().unwrap_or_default();
            let o = |x: Option<String>| x.unwrap_or_else(|| "—".into());
            println!("| {sort} | {nom} | precast | {} | {} |", o(w_pre), liste(&q.precast));
            println!("| | | cast | {} | {} |", o(w_cast), liste(&q.cast));
            println!("| | | impact | {} | {} |", o(w_imp), liste(&q.impact));
            println!("| | | missile | {} | {} |", o(missile.clone()), if q.missile.is_empty() { "—".into() } else { court(&q.missile) });
            if !q.area.is_empty() || !q.state.is_empty() || !q.channel.is_empty() {
                println!("| | | zone / etat / canalisation | — (non joue) | {} / {} / {} |", liste(&q.area), liste(&q.state), liste(&q.channel));
            }
        }
    }

    /// TSK-1190 : zones de `WorldMapArea.dbc` (carte, aire, nom, bornes) pour rattacher les elites a leur zone.
    #[test]
    #[ignore]
    fn sonde_zones_du_monde() {
        let data = std::path::PathBuf::from(quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT").unwrap());
        let client = crate::detecter_le_client(&data).unwrap();
        let set = MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).unwrap();
        let t = lire(&set, "WorldMapArea.dbc").unwrap();
        for i in 0..t.record_count {
            let Some(r) = t.get_row_by_index(i) else { continue };
            println!("ZONE\t{}\t{}\t{}\t{}\t{}\t{}\t{}", r.get_u32(1), r.get_u32(2), r.get_string(3), r.get_f32(4), r.get_f32(5), r.get_f32(6), r.get_f32(7));
        }
    }
}
