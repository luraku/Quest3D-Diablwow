//! TSK-1063 -- les sorts du joueur sur le serveur local, lus dans le client.
//!
//! Le serveur local ne connaissait que quelques sorts (tir, montures, peche, apprivoisement) et
//! repondait « sort inconnu » aux autres : sans `SMSG_SPELL_START` ni `SMSG_SPELL_GO`, le client
//! n'affichait ni barre d'incantation ni effet. Le catalogue est lu dans `Spell.dbc`,
//! `SpellCastTimes.dbc` et `SpellRange.dbc` du client (`--client` ou `QUEST3D_MPQ_CLIENT`) :
//! temps d'incantation, portee, vitesse du projectile, ecole et, pour les trois effets, leur type,
//! leurs points et leur cible implicite. Le combat (`combat.rs`) en tire degats et soins simples ;
//! les autres effets (auras, invocations, teleportations) ne font que leur visuel.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use quest3d_formats::dbc::{DbcRow, DbcTable};
use quest3d_mpq::MpqSet;

/// Colonnes de `Spell.dbc` 3.3.5a (234 champs), les memes que lit le client (`icon_cache.rs`,
/// `spell_text.rs`).
mod col {
    pub const ATTRIBUTS: usize = 4;
    pub const INCANTATION: usize = 28;
    pub const PORTEE: usize = 46;
    pub const VITESSE: usize = 47;
    pub const EFFET: usize = 71;
    pub const DES: usize = 74;
    pub const BASE: usize = 80;
    pub const CIBLE_A: usize = 86;
    pub const AURA: usize = 95;
    pub const DECLENCHE: usize = 116;
    pub const NOM: usize = 136;
    pub const ECOLE: usize = 225;
    pub const CHAMPS: usize = 234;
}

const SPELL_ATTR0_PASSIVE: u32 = 0x40;
/// Types d'effet (`SpellEffects` d'AzerothCore).
const EFFET_DEGATS_D_ECOLE: u32 = 2;
const EFFET_DRAIN_DE_VIE: u32 = 9;
const EFFET_SOIN: u32 = 10;
const EFFET_AURA: u32 = 6;
const EFFET_DEGATS_D_ARME_SANS_ECOLE: u32 = 17;
const EFFET_POURCENT_D_ARME: u32 = 31;
const EFFET_DEGATS_D_ARME: u32 = 58;
const EFFET_DEGATS_D_ARME_NORMALISES: u32 = 121;
/// Auras periodiques : degats et soins, joues ici en un seul coup.
const AURA_DEGATS_PERIODIQUES: u32 = 3;
const AURA_SOIN_PERIODIQUE: u32 = 8;
/// `SPELL_AURA_PERIODIC_TRIGGER_SPELL` : l'aura lance un autre sort a chaque tic (Blizzard -> 42208).
const AURA_DECLENCHEMENT_PERIODIQUE: u32 = 23;
/// Cibles implicites hostiles (`Targets`) : cible ennemie, zone autour de la cible, cone, chaine.
const CIBLES_ENNEMIES: [u32; 6] = [6, 15, 16, 22, 53, 77];

/// Ce que le serveur local retient d'un sort.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FicheDeSort {
    pub id: u32,
    pub nom: String,
    pub incantation_ms: u32,
    /// Portee hostile maximale (yards), 0 : personnelle.
    pub portee: f32,
    /// Vitesse du projectile (yards par seconde), 0 : impact immediat.
    pub vitesse: f32,
    /// Masque d'ecole (1 physique, 2 sacre, 4 feu...).
    pub ecole: u8,
    /// Degats d'un lancer (min, max), 0 si le sort n'en fait pas.
    pub degats: (u32, u32),
    /// Les degats viennent de l'arme (frappe heroique...) : s'ajoutent a ceux de la melee.
    pub degats_d_arme: bool,
    /// Soin d'un lancer (min, max), 0 si le sort ne soigne pas.
    pub soin: (u32, u32),
    /// Un effet vise une cible ennemie.
    pub vise_un_ennemi: bool,
    /// TSK-1188 : sort lance a chaque tic par une aura de declenchement periodique (0 sans).
    pub declenche: u32,
}

impl FicheDeSort {
    pub fn blesse(&self) -> bool {
        self.degats.1 > 0 || self.degats_d_arme
    }
    pub fn soigne(&self) -> bool {
        self.soin.1 > 0
    }
}

/// Points d'un effet : `BasePoints + 1 .. BasePoints + DieSides` (la colonne stocke la base moins un).
fn points(base: i32, des: i32) -> (u32, u32) {
    let min = (base + 1).max(0) as u32;
    let max = (base + des.max(1)).max(0) as u32;
    (min, max.max(min))
}

fn ajouter(a: (u32, u32), b: (u32, u32)) -> (u32, u32) {
    (a.0 + b.0, a.1 + b.1)
}

/// Fiche d'une ligne de `Spell.dbc` (234 champs) ; `None` pour un sort passif.
pub fn fiche_de_la_ligne(row: &DbcRow<'_>, incantations: &HashMap<u32, u32>, portees: &HashMap<u32, f32>) -> Option<FicheDeSort> {
    if row.get_u32(col::ATTRIBUTS) & SPELL_ATTR0_PASSIVE != 0 {
        return None;
    }
    let mut f = FicheDeSort {
        id: row.get_u32(0),
        nom: row.get_string(col::NOM).to_string(),
        incantation_ms: incantations.get(&row.get_u32(col::INCANTATION)).copied().unwrap_or(0),
        portee: portees.get(&row.get_u32(col::PORTEE)).copied().unwrap_or(0.0),
        vitesse: row.get_f32(col::VITESSE).max(0.0),
        ecole: (row.get_u32(col::ECOLE) & 0xFF) as u8,
        ..Default::default()
    };
    for k in 0..3 {
        let effet = row.get_u32(col::EFFET + k);
        let p = points(row.get_i32(col::BASE + k), row.get_i32(col::DES + k));
        let aura = row.get_u32(col::AURA + k);
        match effet {
            EFFET_DEGATS_D_ECOLE | EFFET_DRAIN_DE_VIE => f.degats = ajouter(f.degats, p),
            EFFET_DEGATS_D_ARME_SANS_ECOLE | EFFET_DEGATS_D_ARME | EFFET_DEGATS_D_ARME_NORMALISES | EFFET_POURCENT_D_ARME => {
                f.degats_d_arme = true;
                if effet != EFFET_POURCENT_D_ARME {
                    f.degats = ajouter(f.degats, p);
                }
            }
            EFFET_SOIN => f.soin = ajouter(f.soin, p),
            EFFET_AURA if aura == AURA_DEGATS_PERIODIQUES => f.degats = ajouter(f.degats, p),
            EFFET_AURA if aura == AURA_SOIN_PERIODIQUE => f.soin = ajouter(f.soin, p),
            EFFET_AURA if aura == AURA_DECLENCHEMENT_PERIODIQUE && f.declenche == 0 => f.declenche = row.get_u32(col::DECLENCHE + k),
            _ => {}
        }
        if effet != 0 && CIBLES_ENNEMIES.contains(&row.get_u32(col::CIBLE_A + k)) {
            f.vise_un_ennemi = true;
        }
    }
    Some(f)
}

/// Les sorts du client, par identifiant.
#[derive(Debug, Default)]
pub struct CatalogueDesSorts {
    pub sorts: HashMap<u32, FicheDeSort>,
}

impl CatalogueDesSorts {
    pub fn fiche(&self, id: u32) -> Option<&FicheDeSort> {
        self.sorts.get(&id)
    }

    pub fn est_vide(&self) -> bool {
        self.sorts.is_empty()
    }

    /// Lit les trois tables d'un ensemble d'archives.
    pub fn depuis_les_archives(set: &MpqSet) -> Result<Self, String> {
        let lire = |nom: &str| -> Result<DbcTable, String> {
            let octets = set.read(&format!("DBFilesClient\\{nom}")).ok_or_else(|| format!("{nom} absent des archives"))?;
            DbcTable::parse(&octets).map_err(|e| format!("{nom} : {e}"))
        };
        let mut incantations = HashMap::new();
        let t = lire("SpellCastTimes.dbc")?;
        for i in 0..t.record_count {
            if let Some(r) = t.get_row_by_index(i) {
                incantations.insert(r.get_u32(0), r.get_i32(1).max(0) as u32);
            }
        }
        let mut portees = HashMap::new();
        let t = lire("SpellRange.dbc")?;
        for i in 0..t.record_count {
            if let Some(r) = t.get_row_by_index(i) {
                portees.insert(r.get_u32(0), r.get_f32(3));
            }
        }
        let t = lire("Spell.dbc")?;
        if t.field_count != col::CHAMPS {
            return Err(format!("Spell.dbc a {} champs, pas {} (3.3.5a)", t.field_count, col::CHAMPS));
        }
        let mut sorts = HashMap::new();
        for i in 0..t.record_count {
            if let Some(f) = t.get_row_by_index(i).and_then(|r| fiche_de_la_ligne(&r, &incantations, &portees)) {
                sorts.insert(f.id, f);
            }
        }
        Ok(Self { sorts })
    }

    /// Lit le client dont `data` est le dossier `Data` (ou son parent).
    pub fn depuis_le_client(data: &Path) -> Result<Self, String> {
        let data: PathBuf = if data.join("Data").is_dir() { data.join("Data") } else { data.to_path_buf() };
        let langue = quest3d_mpq::langue_du_client(&data);
        let set = MpqSet::open_without_backups(&data, &[data.join(&langue)]).map_err(|e| format!("archives de {} : {e}", data.display()))?;
        Self::depuis_les_archives(&set)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Une table WDBC de `champs` colonnes ; chaque ligne est une liste (colonne, valeur brute).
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

    /// Boule de feu (incantation 3 s, 30 m, 24 yd/s, feu, 14 a 22), Soins (2,5 s, 46 a 56),
    /// Frappe heroique (arme + 11), un passif.
    pub fn archives_de_test() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let temps = table(4, &[vec![(0, 1), (1, 0)], vec![(0, 7), (1, 3000)], vec![(0, 9), (1, 2500)]], &[]);
        let portees = table(5, &[vec![(0, 1), (3, 0)], vec![(0, 4), (3, 30f32.to_bits())], vec![(0, 2), (3, 5f32.to_bits())]], &[]);
        let chaines = b"\0Fireball\0Lesser Heal\0Heroic Strike\0Passif\0";
        let sorts = table(
            col::CHAMPS,
            &[
                vec![(0, 133), (col::INCANTATION, 7), (col::PORTEE, 4), (col::VITESSE, 24f32.to_bits()), (col::ECOLE, 4), (col::EFFET, 2), (col::BASE, 13), (col::DES, 9), (col::CIBLE_A, 6), (col::NOM, 1)],
                vec![(0, 2050), (col::INCANTATION, 9), (col::PORTEE, 4), (col::ECOLE, 2), (col::EFFET, 10), (col::BASE, 45), (col::DES, 11), (col::CIBLE_A, 21), (col::NOM, 10)],
                vec![(0, 78), (col::INCANTATION, 1), (col::PORTEE, 2), (col::ECOLE, 1), (col::EFFET, 58), (col::BASE, 10), (col::DES, 1), (col::CIBLE_A, 6), (col::NOM, 22)],
                vec![(0, 9999), (col::ATTRIBUTS, SPELL_ATTR0_PASSIVE), (col::NOM, 36)],
            ],
            chaines,
        );
        (sorts, temps, portees)
    }

    pub fn catalogue_de_test() -> CatalogueDesSorts {
        let (sorts, temps, portees) = archives_de_test();
        let archive = quest3d_mpq::ecriture::ecrire_une_archive(&[
            ("DBFilesClient\\Spell.dbc", &sorts),
            ("DBFilesClient\\SpellCastTimes.dbc", &temps),
            ("DBFilesClient\\SpellRange.dbc", &portees),
        ]);
        let d = std::env::temp_dir().join(format!("quest3d-serveur-sorts-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("common.MPQ"), archive).unwrap();
        let c = CatalogueDesSorts::depuis_le_client(&d).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        c
    }

    /// TSK-1188 : sur le vrai client, les sorts de zone a tics donnent le sort lance a chaque tic.
    #[test]
    fn les_tics_des_sorts_de_zone_se_lisent_dans_le_client() {
        let Some(data) = std::env::var_os("QUEST3D_MPQ_CLIENT") else { return };
        let c = CatalogueDesSorts::depuis_le_client(std::path::Path::new(&data)).unwrap();
        let tic = |id| c.fiche(id).map(|f| f.declenche);
        assert_eq!((tic(10), tic(5740), tic(16914), tic(1510), tic(133)), (Some(42208), Some(42223), Some(42231), Some(42243), Some(0)));
    }

    #[test]
    fn les_fiches_se_lisent_dans_les_tables_du_client() {
        let c = catalogue_de_test();
        let feu = c.fiche(133).unwrap();
        assert_eq!((feu.nom.as_str(), feu.incantation_ms, feu.portee, feu.vitesse, feu.ecole), ("Fireball", 3000, 30.0, 24.0, 4));
        assert_eq!(feu.degats, (14, 22));
        assert!(feu.vise_un_ennemi && feu.blesse() && !feu.soigne());
        let soin = c.fiche(2050).unwrap();
        assert_eq!((soin.soin, soin.incantation_ms, soin.vise_un_ennemi), ((46, 56), 2500, false));
        let frappe = c.fiche(78).unwrap();
        assert!(frappe.degats_d_arme && frappe.blesse());
        assert_eq!((frappe.degats, frappe.portee, frappe.incantation_ms), ((11, 11), 5.0, 0));
        assert!(c.fiche(9999).is_none(), "passif ecarte");
    }
}
