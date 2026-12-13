//! Hauteur du sol pour le serveur local, lue dans les ADT du client (`--client`). Sans elle, les bots
//! gardaient la hauteur du joueur a leur apparition et couraient dans le sol ou dans le vide des
//! qu'il y avait une pente (constate sur le PC, 31 octobre). Les tuiles sont lues a la demande et
//! gardees ; une tuile absente l'est aussi (pas de relecture).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use std::sync::Arc;

use quest3d_formats::adt::{aire_du_point, hauteur_du_sol, tuile_du_point, AdtTile};
use quest3d_mpq::MpqSet;

use crate::sol_wmo::{lire_wdt, Collision, Pose};

/// Le dossier `World\Maps\<nom>` d'une carte du monde.
fn dossier_de_carte(carte: u32) -> Option<&'static str> {
    Some(match carte {
        0 => "Azeroth",
        1 => "Kalimdor",
        530 => "Expansion01",
        571 => "Northrend",
        _ => return None,
    })
}

pub struct Sol {
    archives: MpqSet,
    tuiles: Mutex<HashMap<(u32, i32, i32), Option<AdtTile>>>,
    /// TSK-1046 : drapeaux d'`AreaTable.dbc` par aire, lus a la premiere demande.
    drapeaux: std::sync::OnceLock<HashMap<u32, u32>>,
    /// TSK-1427 : dossiers des cartes d'instance (`Map.dbc`, colonne 1), lus a la premiere demande.
    dossiers: std::sync::OnceLock<HashMap<u32, String>>,
    /// TSK-1427 : collision des WMO de chaque carte d'instance, construite a la premiere demande.
    collisions: Mutex<HashMap<u32, Option<Arc<Collision>>>>,
}

/// TSK-1427 : montee tolérée au-dessus de la reference quand on cherche le sol sous un point (marche,
/// rampe) ; au-dela, un sol est un etage superieur.
const MONTEE: f32 = 2.5;
/// TSK-1427 : pas de la grille de l'aire de jeu d'une instance (yards) et denivele permis d'un pas.
const PAS_DE_L_AIRE: f32 = 3.0;
const MARCHE: f32 = 2.0;
/// TSK-1427 : au plus autant de points dans l'aire de jeu d'une instance.
const POINTS_MAX: usize = 12_000;

/// TSK-1046 : lieux ou la survie ne se lance pas : capitale (0x100), sanctuaire (0x800), village
/// (0x200000) d'`AreaTable` ; et toute carte hors des quatre continents (instance, interieur).
const AIRE_HABITEE: u32 = 0x100 | 0x800 | 0x20_0000;

/// TSK-1427 suite : points de l'aire de jeu (x, y, sol) et sa grille de navigation.
pub type AireEtGrille = (Vec<(f32, f32, f32)>, crate::survie::chemin::Grille);

impl Sol {
    pub fn depuis_les_archives(archives: MpqSet) -> Self {
        Self { archives, tuiles: Mutex::new(HashMap::new()), drapeaux: std::sync::OnceLock::new(), dossiers: std::sync::OnceLock::new(), collisions: Mutex::new(HashMap::new()) }
    }

    pub fn depuis_le_client(data: &Path) -> Result<Self, String> {
        let data = if data.join("Data").is_dir() { data.join("Data") } else { data.to_path_buf() };
        let langue = quest3d_mpq::langue_du_client(&data);
        let set = MpqSet::open_without_backups(&data, &[data.join(&langue)]).map_err(|e| format!("archives de {} : {e}", data.display()))?;
        Ok(Self::depuis_les_archives(set))
    }

    /// Hauteur du terrain au point `(x, y)` de `carte` (`None` : carte inconnue, tuile absente, trou).
    pub fn hauteur(&self, carte: u32, x: f32, y: f32) -> Option<f32> {
        self.avec_la_tuile(carte, x, y, |t, tx, ty| hauteur_du_sol(t, tx, ty, x, y))
    }

    /// TSK-1046 : aire du point (chunk ADT), `None` hors des continents ou sans tuile.
    pub fn aire(&self, carte: u32, x: f32, y: f32) -> Option<u32> {
        self.avec_la_tuile(carte, x, y, |t, tx, ty| aire_du_point(t, tx, ty, x, y))
    }

    /// TSK-1046 : raison de refuser une partie de survie ici (ville, village, sanctuaire, instance).
    /// `zone` : celle que le client annonce (`CMSG_ZONEUPDATE`) : elle seule connait les villes en WMO
    /// au-dessus d'un autre terrain (Dalaran sur la foret du Chant de cristal).
    pub fn lieu_interdit_a_la_survie(&self, carte: u32, x: f32, y: f32, zone: Option<u32>) -> Option<String> {
        // TSK-1427 : une instance n'est permise que si une zone de survie y est prevue (donjon, raid).
        if dossier_de_carte(carte).is_none() && !crate::survie::zones::ZONES.iter().any(|z| z.carte == carte) {
            return Some("pas dans une instance ni un interieur hors des zones de survie : sortez dans le monde".into());
        }
        let drapeaux = self.drapeaux.get_or_init(|| self.lire_les_drapeaux());
        [self.aire(carte, x, y), zone]
            .into_iter()
            .flatten()
            .find(|a| drapeaux.get(a).copied().unwrap_or(0) & AIRE_HABITEE != 0)
            .map(|a| format!("pas en ville ni au village (aire {a}) : eloignez-vous des habitations"))
    }

    /// TSK-1046 : point de depart d'une partie : `depart` s'il est permis, sinon le plus proche permis
    /// sur une spirale (pas de 25 m, jusqu'a 600 m), au sol. `None` si rien ne convient.
    /// TSK-1427 : dans une instance, le sol est celui des WMO sous `depart.2` (pas de 2 m, jusqu'a 48 m).
    pub fn depart_de_survie(&self, carte: u32, depart: (f32, f32, f32)) -> Option<(f32, f32, f32)> {
        let permis = |x: f32, y: f32| self.lieu_interdit_a_la_survie(carte, x, y, None).is_none();
        let (x0, y0, z0) = depart;
        let instance = dossier_de_carte(carte).is_none();
        let pas = if instance { 2.0 } else { 25.0 };
        for anneau in 0..=24 {
            let r = anneau as f32 * pas;
            let pas = if anneau == 0 { 1 } else { 8 * anneau };
            for k in 0..pas {
                let a = k as f32 / pas as f32 * std::f32::consts::TAU;
                let (x, y) = (x0 + r * a.cos(), y0 + r * a.sin());
                let h = if instance { self.hauteur_pres(carte, x, y, z0).filter(|h| self.debout(carte, x, y, *h)) } else { self.hauteur(carte, x, y) };
                if let (true, Some(h)) = (permis(x, y), h) {
                    return Some((x, y, h));
                }
            }
        }
        None
    }

    fn lire_les_drapeaux(&self) -> HashMap<u32, u32> {
        let Some(t) = self.archives.read("DBFilesClient\\AreaTable.dbc").and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok()) else {
            return HashMap::new();
        };
        (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).map(|r| (r.get_u32(0), r.get_u32(4))).collect()
    }

    fn avec_la_tuile<T>(&self, carte: u32, x: f32, y: f32, f: impl FnOnce(&AdtTile, i32, i32) -> Option<T>) -> Option<T> {
        let dossier = self.dossier(carte)?;
        let (tx, ty) = tuile_du_point(x, y);
        let mut tuiles = self.tuiles.lock().unwrap_or_else(|e| e.into_inner());
        let tuile = tuiles.entry((carte, tx, ty)).or_insert_with(|| {
            let chemin = format!("World\\Maps\\{dossier}\\{dossier}_{ty}_{tx}.adt");
            self.archives.read(&chemin).and_then(|o| AdtTile::parse(&o).ok())
        });
        f(tuile.as_ref()?, tx, ty)
    }

    /// TSK-1427 : dossier `World\Maps\<dossier>` de toute carte : continents, sinon `Map.dbc`.
    pub fn dossier(&self, carte: u32) -> Option<String> {
        if let Some(d) = dossier_de_carte(carte) {
            return Some(d.to_string());
        }
        self.dossiers
            .get_or_init(|| {
                let Some(t) = self.archives.read("DBFilesClient\\Map.dbc").and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok()) else { return HashMap::new() };
                (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).map(|r| (r.get_u32(0), r.get_string(1).to_string())).filter(|(_, d)| !d.is_empty()).collect()
            })
            .get(&carte)
            .cloned()
    }

    /// TSK-1427 : collision des WMO d'une carte d'instance (aucune pour un continent) : le WMO global, ou
    /// les WMO poses par les tuiles de la carte. Construite une fois.
    pub fn collision(&self, carte: u32) -> Option<Arc<Collision>> {
        if dossier_de_carte(carte).is_some() {
            return None;
        }
        if let Some(c) = self.collisions.lock().unwrap_or_else(|e| e.into_inner()).get(&carte) {
            return c.clone();
        }
        let c = self.construire_la_collision(carte).map(Arc::new);
        self.collisions.lock().unwrap_or_else(|e| e.into_inner()).insert(carte, c.clone());
        c
    }

    fn construire_la_collision(&self, carte: u32) -> Option<Collision> {
        let dossier = self.dossier(carte)?;
        let wdt = lire_wdt(&self.archives.read(&format!("World\\Maps\\{dossier}\\{dossier}.wdt"))?);
        let mut c = Collision::default();
        if let Some((chemin, position, rotation)) = &wdt.wmo_global {
            c.ajouter_wmo(&self.archives, chemin, &Pose::depuis_modf(*position, *rotation, 1.0));
        }
        let mut poses = std::collections::HashSet::new();
        for (tx, ty) in &wdt.tuiles {
            let Some(t) = self.archives.read(&format!("World\\Maps\\{dossier}\\{dossier}_{ty}_{tx}.adt")).and_then(|o| AdtTile::parse(&o).ok()) else { continue };
            for p in &t.wmo_placements {
                let Some(nom) = t.wmo_names.get(p.name_id as usize) else { continue };
                if !poses.insert(p.unique_id) {
                    continue;
                }
                let echelle = if p.scale == 0 { 1.0 } else { p.scale as f32 / 1024.0 };
                let pose = Pose { position: crate::sol_wmo::position_de_placement(p.position), ..Pose::depuis_modf([1.0; 3], p.rotation, echelle) };
                c.ajouter_wmo(&self.archives, nom, &pose);
            }
        }
        (c.nombre_de_triangles() > 0).then_some(c)
    }

    /// TSK-1427 : le sol sous `(x, y)` le plus haut qui ne depasse pas `reference` de plus de `MONTEE` :
    /// terrain (carte a tuiles) ou sol d'un WMO (instance). Sur un continent, le terrain seul.
    pub fn hauteur_pres(&self, carte: u32, x: f32, y: f32, reference: f32) -> Option<f32> {
        let terrain = self.hauteur(carte, x, y);
        let Some(c) = self.collision(carte) else { return terrain };
        c.sols(x, y).into_iter().chain(terrain).filter(|h| *h <= reference + MONTEE).max_by(f32::total_cmp)
    }

    /// TSK-1427 : un personnage tient debout en `(x, y, h)` d'une instance : rien entre ses pieds et sa tete.
    fn debout(&self, carte: u32, x: f32, y: f32, h: f32) -> bool {
        self.collision(carte).is_none_or(|c| !c.coupe([x, y, h + 0.3], [x, y, h + 2.0]))
    }

    /// TSK-1427 : l'aire de jeu d'une partie dans une instance : les points (grille de `PAS_DE_L_AIRE`)
    /// qu'on atteint a pied depuis `depart` sans traverser un mur, a moins de `rayon`, chacun sur son sol
    /// et sous un plafond assez haut. Vide sur un continent (aucune contrainte) ou sans collision.
    pub fn aire_de_jeu(&self, carte: u32, depart: (f32, f32, f32), rayon: f32) -> Vec<(f32, f32, f32)> {
        self.grille_de_jeu(carte, depart, rayon).map(|(points, _)| points).unwrap_or_default()
    }

    /// TSK-1427 suite (« Oui contourner ») : l'aire de jeu et sa grille de navigation : une cellule par
    /// point de l'aire, et un lien entre deux cellules voisines quand on passe de l'une a l'autre sans
    /// traverser de triangle et sans monter de plus d'une marche (verifie aussi entre deux cellules deja
    /// atteintes par d'autres chemins, pour ne perdre aucun passage). Le premier point est le depart.
    pub fn grille_de_jeu(&self, carte: u32, depart: (f32, f32, f32), rayon: f32) -> Option<AireEtGrille> {
        let c = self.collision(carte)?;
        let (x0, y0, z0) = depart;
        let h0 = self.hauteur_pres(carte, x0, y0, z0)?;
        let mut grille = crate::survie::chemin::Grille::nouvelle((x0, y0), PAS_DE_L_AIRE).avec_les_murs(c.clone());
        grille.ajouter((0, 0), h0);
        let mut vus: HashMap<(i32, i32), f32> = HashMap::from([((0, 0), h0)]);
        let mut file = std::collections::VecDeque::from([(0i32, 0i32, h0)]);
        let mut points = vec![(x0, y0, h0)];
        while let Some((i, j, h)) = file.pop_front() {
            let (px, py) = (x0 + i as f32 * PAS_DE_L_AIRE, y0 + j as f32 * PAS_DE_L_AIRE);
            for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (ni, nj) = (i + di, j + dj);
                let (x, y) = (x0 + ni as f32 * PAS_DE_L_AIRE, y0 + nj as f32 * PAS_DE_L_AIRE);
                if let Some(&hn) = vus.get(&(ni, nj)) {
                    // Deja atteinte : seulement le lien, s'il est franchissable.
                    if (hn - h).abs() <= MARCHE && !c.coupe([px, py, h + 1.0], [x, y, hn + 1.0]) {
                        grille.lier((i, j), (ni, nj));
                    }
                    continue;
                }
                if points.len() >= POINTS_MAX {
                    continue;
                }
                if ((x - x0).powi(2) + (y - y0).powi(2)).sqrt() > rayon {
                    continue;
                }
                let terrain = self.hauteur(carte, x, y);
                let Some(hn) = c.sols(x, y).into_iter().chain(terrain).filter(|s| (s - h).abs() <= MARCHE).min_by(|a, b| (a - h).abs().total_cmp(&(b - h).abs())) else { continue };
                if c.coupe([x, y, hn + 0.3], [x, y, hn + 2.0]) || c.coupe([px, py, h + 1.0], [x, y, hn + 1.0]) {
                    continue;
                }
                vus.insert((ni, nj), hn);
                grille.ajouter((ni, nj), hn);
                grille.lier((i, j), (ni, nj));
                points.push((x, y, hn));
                file.push_back((ni, nj, hn));
            }
        }
        Some((points, grille))
    }

    /// La hauteur ou poser un mobile pres de `reference` : le sol (terrain, ou sol d'un WMO dans une
    /// instance, TSK-1427) s'il est a moins de `ecart_max` de la reference, sinon la reference (un pont,
    /// un etage de batiment au-dessus du terrain d'un continent : le serveur n'y lit pas les WMO).
    pub fn poser(&self, carte: u32, x: f32, y: f32, reference: f32, ecart_max: f32) -> f32 {
        match self.hauteur_pres(carte, x, y, reference) {
            Some(h) if (h - reference).abs() <= ecart_max => h,
            _ => reference,
        }
    }
}

#[cfg(test)]
mod tests_tsk1046 {
    use super::Sol;

    fn sol() -> Option<Sol> {
        let d = std::path::PathBuf::from(std::env::var_os("QUEST3D_MPQ_CLIENT")?);
        Sol::depuis_le_client(&d).ok()
    }

    /// TSK-1046 C01 et C03 sur les vraies tuiles : le sol de Comte-de-l'Or et celui d'une colline
    /// d'Elwynn ; la survie refusee dans Hurlevent, a Comte-de-l'Or (village, si l'`AreaTable` du client le
    /// marque comme tel), a Dalaran ; acceptee dans la foret.
    /// TSK-1427 : nouvelle regle des instances : permise dans celles ou une zone de survie est prevue
    /// (Mortemines, Coeur du Magma), refusee dans les autres (Prison de Hurlevent, Naxxramas).
    #[test]
    fn le_sol_et_les_lieux_de_la_survie() {
        let Some(s) = sol() else { return };
        let h = s.hauteur(0, -9464.0, 62.0).expect("sol de Comte-de-l'Or");
        assert!((50.0..70.0).contains(&h), "{h}");
        assert!(s.lieu_interdit_a_la_survie(0, -8830.0, 625.0, None).is_some(), "Hurlevent");
        // Le client local (2026-11-30) marque Comte-de-l'Or (aire 87) 0x40 seulement, sans le drapeau de
        // village : la regle ne peut alors pas le refuser. Meme garde pour Dalaran (4395).
        let drapeaux = s.drapeaux.get_or_init(|| s.lire_les_drapeaux());
        let habitee = |aire: u32| drapeaux.get(&aire).copied().unwrap_or(0) & super::AIRE_HABITEE != 0;
        if habitee(87) {
            assert!(s.lieu_interdit_a_la_survie(0, -9464.0, 62.0, None).is_some(), "Comte-de-l'Or");
        }
        if habitee(4395) {
            assert!(s.lieu_interdit_a_la_survie(571, 5804.0, 636.0, Some(4395)).is_some(), "Dalaran");
        }
        println!("[lieux] drapeaux du client : Comte-de-l'Or {:#x}, Dalaran {:#x}", drapeaux.get(&87).copied().unwrap_or(0), drapeaux.get(&4395).copied().unwrap_or(0));
        assert_eq!(s.lieu_interdit_a_la_survie(36, -16.0, -383.0, None), None, "Mortemines (zone de survie)");
        assert_eq!(s.lieu_interdit_a_la_survie(409, 1096.0, -467.0, None), None, "Coeur du Magma (zone de survie)");
        assert!(s.lieu_interdit_a_la_survie(34, 54.2, 0.3, None).is_some(), "Prison de Hurlevent (instance hors survie)");
        assert!(s.lieu_interdit_a_la_survie(533, 3005.7, -3447.8, None).is_some(), "Naxxramas (instance hors survie)");
        assert_eq!(s.lieu_interdit_a_la_survie(0, -9620.0, -830.0, Some(12)), None, "foret d'Elwynn");
    }

    /// TSK-1427 C02 sur les vraies donnees : chaque zone d'instance (huit donjons, trois raids) a un depart
    /// sur le sol de ses WMO, a moins de 10 m et 3 m de hauteur du point de la fiche, ou l'on tient debout ;
    /// son aire de jeu (sol atteint a pied, 90 m) a au moins 100 points, chacun sur un sol et sous un
    /// plafond assez haut ; hors des WMO d'une instance a WMO global, aucun sol (le vide).
    #[test]
    fn les_zones_d_instance_ont_un_depart_et_des_apparitions_au_sol() {
        let Some(s) = sol() else { return };
        let mut raids = 0;
        for z in crate::survie::zones::ZONES.iter().filter(|z| z.instance()) {
            let (x, y, h) = z.depart;
            let (dx, dy, dh) = s.depart_de_survie(z.carte, z.depart).unwrap_or_else(|| panic!("{} : aucun depart", z.nom));
            let ecart = ((dx - x).powi(2) + (dy - y).powi(2)).sqrt();
            assert!(ecart < 10.0 && (dh - h).abs() < 3.0, "{} : depart ({dx}, {dy}, {dh}) loin de la fiche", z.nom);
            assert!(s.debout(z.carte, dx, dy, dh), "{} : plafond au depart", z.nom);
            let aire = s.aire_de_jeu(z.carte, (dx, dy, dh + 0.5), 90.0);
            assert!(aire.len() >= 100, "{} : aire de {} points", z.nom, aire.len());
            for &(px, py, ph) in &aire {
                assert!(((px - dx).powi(2) + (py - dy).powi(2)).sqrt() <= 90.0 + 1e-3);
                let c = s.collision(z.carte).expect("collision");
                let sur_un_sol = c.sols(px, py).iter().chain(s.hauteur(z.carte, px, py).as_ref()).any(|h| (h - ph).abs() < 0.01);
                assert!(sur_un_sol, "{} : point ({px}, {py}, {ph}) hors du sol", z.nom);
                assert!(s.debout(z.carte, px, py, ph), "{} : point ({px}, {py}, {ph}) sous un plafond", z.nom);
            }
            if z.nom.contains("raid") {
                raids += 1;
            }
            println!("[instances] {} (carte {}) : depart a {ecart:.1} m de la fiche, aire de {} points", z.nom, z.carte, aire.len());
        }
        assert_eq!(raids, 3, "trois raids (Coeur du Magma, Karazhan, Onyxia)");
        assert_eq!(s.hauteur_pres(389, 3000.0, 3000.0, 0.0), None, "le vide hors du WMO du Gouffre de Ragefeu");
    }

    /// TSK-1046 : aucun des departs des zones de survie n'est dans un lieu habite (TSK-1427 : instances
    /// comprises).
    #[test]
    fn les_departs_des_zones_sont_hors_des_lieux_habites() {
        let Some(s) = sol() else { return };
        for z in &crate::survie::zones::ZONES {
            let (x, y, _) = z.depart;
            let (dx, dy, _) = s.depart_de_survie(z.carte, z.depart).unwrap_or_else(|| panic!("zone {} ({}) : aucun depart permis", z.n, z.nom));
            assert_eq!(s.lieu_interdit_a_la_survie(z.carte, dx, dy, None), None);
            let d = ((dx - x).powi(2) + (dy - y).powi(2)).sqrt();
            println!("[departs] zone {} {} : {:.0} m du point de la fiche", z.n, z.nom, d);
        }
    }
}

#[cfg(test)]
mod sonde_tsk1046 {
    /// TSK-1046 (sonde) : drapeaux d'AreaTable de quelques aires. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn drapeaux_des_aires() {
        let Some(d) = std::env::var_os("QUEST3D_MPQ_CLIENT").map(std::path::PathBuf::from) else { return };
        let set = quest3d_mpq::MpqSet::open_without_backups(&d, &[d.join("enUS")]).unwrap();
        let t = quest3d_formats::dbc::DbcTable::parse(&set.read("DBFilesClient\\AreaTable.dbc").unwrap()).unwrap();
        println!("[sonde] {} champs", t.field_count);
        let w = quest3d_formats::dbc::DbcTable::parse(&set.read("DBFilesClient\\WorldMapArea.dbc").unwrap()).unwrap();
        for r in (0..w.record_count).filter_map(|i| w.get_row_by_index(i)).filter(|r| [12, 14].contains(&r.get_u32(2))) {
            println!("[sonde-wma] aire {} carte {} {} gauche {} droite {} haut {} bas {}", r.get_u32(2), r.get_u32(1), r.get_string(3), r.get_f32(4), r.get_f32(5), r.get_f32(6), r.get_f32(7));
        }
        for id in [9u32, 24, 59, 60, 34, 12, 87, 1519, 1537, 1637, 1657, 1638, 1497, 141, 702, 14, 362, 4395, 3703, 3487, 1581] {
            if let Some(r) = (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).find(|r| r.get_u32(0) == id) {
                println!("[sonde] {id} carte {} parent {} drapeaux {:#x} nom {}", r.get_u32(1), r.get_u32(2), r.get_u32(4), r.get_string(11));
            }
        }
    }
}

#[cfg(test)]
mod sonde_tsk1427 {
    /// TSK-1427 (sonde) : les cartes d'instance candidates, leur WDT, leur collision et le sol sous leur
    /// entree. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn instances_candidates() {
        let Some(d) = std::env::var_os("QUEST3D_MPQ_CLIENT").map(std::path::PathBuf::from) else { return };
        let s = super::Sol::depuis_le_client(&d).unwrap();
        let candidates: &[(u32, &str, (f32, f32, f32))] = &[
            (389, "RFC", (3.8, -14.8, -17.8)),
            (36, "Mortemines", (-16.4, -383.1, 61.8)),
            (33, "Ombrecroc", (-229.1, 2109.2, 76.9)),
            (189, "Monastere", (1688.99, 1053.48, 18.68)),
            (209, "ZF", (1213.5, 841.6, 8.9)),
            (230, "BRD", (458.3, 26.5, -70.7)),
            (409, "MC", (1096.0, -467.0, -104.6)),
            (532, "Karazhan", (-11101.3, -1999.9, 49.9)),
            (249, "Onyxia", (29.2, -71.3, -8.2)),
            (43, "Lamentations", (-163.5, 132.9, -73.7)),
            (533, "Naxx", (3005.7, -3447.8, 293.9)),
            // TSK-1427 suite (2026-11-30) : Uldaman, Stratholme (deux entrees), Onyxia.
            (70, "Uldaman", (-226.8, 49.09, -46.03)),
            (70, "Uldaman (sortie)", (-214.02, 383.607, -38.77)),
            (329, "Stratholme (porte)", (3593.15, -3646.56, 138.5)),
            (329, "Stratholme (service)", (3395.09, -3380.25, 142.7)),
        ];
        for (carte, nom, (x, y, z)) in candidates {
            let t0 = std::time::Instant::now();
            let dossier = s.dossier(*carte);
            let wdt = dossier.as_ref().and_then(|d| s.archives.read(&format!("World\\Maps\\{d}\\{d}.wdt"))).map(|o| crate::sol_wmo::lire_wdt(&o));
            let c = s.collision(*carte);
            println!(
                "[sonde] {carte} {nom} dossier {dossier:?} drapeaux {:?} global {:?} tuiles {} ; triangles {} boite {:?} ({:?})",
                wdt.as_ref().map(|w| w.drapeaux),
                wdt.as_ref().and_then(|w| w.wmo_global.clone()),
                wdt.as_ref().map_or(0, |w| w.tuiles.len()),
                c.as_ref().map_or(0, |c| c.nombre_de_triangles()),
                c.as_ref().and_then(|c| c.boite),
                t0.elapsed()
            );
            let sols = c.as_ref().map(|c| c.sols(*x, *y)).unwrap_or_default();
            let aire = s.aire_de_jeu(*carte, (*x, *y, *z), 90.0);
            println!("[sonde]   sols sous l'entree {sols:?} ; terrain {:?} ; pres {:?} ; aire {} points ; depart {:?}", s.hauteur(*carte, *x, *y), s.hauteur_pres(*carte, *x, *y, *z), aire.len(), s.depart_de_survie(*carte, (*x, *y, *z)));
        }
    }
}

