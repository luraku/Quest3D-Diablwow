//! TSK-816 -- fetes du calendrier (`Blizzard_Calendar`).
//!
//! Comme le client 3.3.5a : la liste des fetes, leurs noms, descriptions et textures viennent de
//! `Holidays.dbc` (`HolidayNames.dbc`, `HolidayDescriptions.dbc`) ; le serveur n'envoie que les fetes
//! dont il a change les dates (`GameEventMgr::modifiedHolidays`, fin de `SMSG_CALENDAR_SEND_CALENDAR`),
//! qui remplacent alors celles de la table. Une date dont l'annee vaut 31 revient chaque annee
//! (`SetHolidayEventTime` d'AzerothCore).
//!
//! Disposition 3.3.5a de `Holidays.dbc` (55 champs, `HolidaysEntryfmt` de TrinityCore) : 0 id,
//! 1-10 durees d'etape (heures), 11-36 dates compactes, 37 region, 38 boucle, 39-48 drapeaux,
//! 49 nom (`HolidayNames`), 50 description (`HolidayDescriptions`), 51 texture, 52 priorite, 53 filtre.

use bevy::prelude::*;
use quest3d_lua::state::FeteCalendrierLua;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use quest3d_net::world::calendrier::{decoder_heure, FeteCalendrier, DATES_DE_FETE, ETAPES_DE_FETE};
use std::collections::HashMap;

const CHAMPS_HOLIDAYS: u32 = 55;

/// Une ligne de `Holidays.dbc`, nommee.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeteDbc {
    pub nom: String,
    pub description: String,
    pub brute: FeteCalendrier,
}

#[derive(Resource, Debug, Default)]
pub struct CatalogueDesFetes(pub Vec<FeteDbc>);

/// Textes localises d'une table `id, texte[16], drapeaux` : la premiere langue non vide.
fn textes(table: Option<DbcTable>) -> HashMap<u32, String> {
    let Some(t) = table else { return HashMap::new() };
    (0..t.record_count)
        .filter_map(|i| t.get_row_by_index(i))
        .filter_map(|r| (1..17).map(|c| r.get_string(c)).find(|s| !s.is_empty()).map(|s| (r.get_u32(0), s.to_string())))
        .collect()
}

/// Lit les trois tables (octets bruts) ; `None` si `Holidays.dbc` n'a pas la disposition 3.3.5a.
pub fn lire(holidays: &[u8], noms: Option<&[u8]>, descriptions: Option<&[u8]>) -> Option<Vec<FeteDbc>> {
    let t = DbcTable::parse(holidays).ok()?;
    if t.field_count as u32 != CHAMPS_HOLIDAYS {
        warn!("[fetes] Holidays.dbc : {} champs, {CHAMPS_HOLIDAYS} attendus -- fetes non lues", t.field_count);
        return None;
    }
    let noms = textes(noms.and_then(|o| DbcTable::parse(o).ok()));
    let descriptions = textes(descriptions.and_then(|o| DbcTable::parse(o).ok()));
    let mut v = Vec::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let brute = FeteCalendrier {
            id: r.get_u32(0),
            durees: (1..1 + ETAPES_DE_FETE).map(|c| r.get_u32(c)).collect(),
            dates: (11..11 + DATES_DE_FETE).map(|c| r.get_u32(c)).collect(),
            region: r.get_u32(37),
            boucle: r.get_u32(38),
            drapeaux: (39..39 + ETAPES_DE_FETE).map(|c| r.get_u32(c)).collect(),
            texture: r.get_string(51).to_string(),
            priorite: r.get_u32(52),
            filtre: r.get_u32(53) as i32,
        };
        let nom = noms.get(&r.get_u32(49)).cloned().unwrap_or_default();
        let description = descriptions.get(&r.get_u32(50)).cloned().unwrap_or_default();
        v.push(FeteDbc { nom, description, brute });
    }
    Some(v)
}

impl CatalogueDesFetes {
    pub fn load(mpq: &MpqSet) -> Self {
        let Some(h) = mpq.read("DBFilesClient\\Holidays.dbc") else {
            warn!("[fetes] Holidays.dbc illisible : calendrier sans fetes");
            return Self::default();
        };
        let noms = mpq.read("DBFilesClient\\HolidayNames.dbc");
        let descriptions = mpq.read("DBFilesClient\\HolidayDescriptions.dbc");
        let v = lire(&h, noms.as_deref(), descriptions.as_deref()).unwrap_or_default();
        info!("[fetes] {} fetes de Holidays.dbc", v.len());
        Self(v)
    }
}

/// Debuts (annee 0 = chaque annee) et duree d'une ligne : dates nulles ou invalides ecartees ; la duree
/// est la somme des etapes (heures -> minutes).
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
fn occurrences(f: &FeteCalendrier) -> (Vec<(u32, u32, u32, u32, u32)>, u32) {
    let debuts = f
        .dates
        .iter()
        .filter(|&&d| d != 0 && d != u32::MAX)
        .map(|&d| {
            let h = decoder_heure(d);
            let chaque_annee = (d >> 24) & 0x1F == 31;
            (if chaque_annee { 0 } else { h.annee }, h.mois, h.jour, h.heure, h.minute)
        })
        .filter(|&(_, mois, jour, heure, minute)| (1..=12).contains(&mois) && (1..=31).contains(&jour) && heure < 24 && minute < 60)
        .collect();
    let duree = f.durees.iter().filter(|&&d| d != 0 && d != u32::MAX).map(|&d| d.min(24 * 366)).sum::<u32>() * 60;
    (debuts, duree)
}

/// Fetes du calendrier : chaque ligne de la table, dates et durees remplacees par celles du serveur
/// quand il en a envoye ; une fete sans nom, sans date ou sans duree n'apparait pas.
pub fn fetes_lua(catalogue: &[FeteDbc], modifiees: &[FeteCalendrier]) -> Vec<FeteCalendrierLua> {
    let serveur: HashMap<u32, &FeteCalendrier> = modifiees.iter().map(|f| (f.id, f)).collect();
    catalogue
        .iter()
        .filter_map(|f| {
            let brute = serveur.get(&f.brute.id).copied().unwrap_or(&f.brute);
            let (debuts, duree_minutes) = occurrences(brute);
            let texture = if brute.texture.is_empty() { f.brute.texture.clone() } else { brute.texture.clone() };
            (!f.nom.is_empty() && !debuts.is_empty() && duree_minutes > 0).then(|| FeteCalendrierLua {
                id: f.brute.id,
                nom: f.nom.clone(),
                description: f.description.clone(),
                texture,
                debuts,
                duree_minutes,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_plateforme::CheminExt as _;

    fn date(annee: u32, mois: u32, jour: u32, h: u32) -> u32 {
        ((annee - 2000) << 24) | ((mois - 1) << 20) | ((jour - 1) << 14) | (h << 6)
    }

    /// TSK-816 : les dates du serveur remplacent celles de la table ; l'annee 31 revient chaque annee ;
    /// une fete sans nom ou sans date est ecartee.
    #[test]
    fn tsk816_les_dates_du_serveur_remplacent_celles_de_la_table() {
        let brasse = FeteDbc {
            nom: "Brewfest".into(),
            description: "Biere".into(),
            brute: FeteCalendrier {
                id: 372,
                dates: vec![date(2008, 9, 20, 0), 0],
                durees: vec![384, 0],
                texture: "Calendar_Brewfest".into(),
                ..Default::default()
            },
        };
        let annuelle = FeteDbc {
            nom: "Feast of Winter Veil".into(),
            brute: FeteCalendrier { id: 141, dates: vec![(31 << 24) | (11 << 20) | (14 << 14) | (6 << 6)], durees: vec![432], ..Default::default() },
            ..Default::default()
        };
        let sans_nom = FeteDbc { brute: FeteCalendrier { id: 1, dates: vec![date(2026, 1, 1, 0)], durees: vec![1], ..Default::default() }, ..Default::default() };
        let serveur = FeteCalendrier { id: 372, dates: vec![date(2026, 9, 19, 10)], durees: vec![360, 24], ..Default::default() };
        let v = fetes_lua(&[brasse, annuelle, sans_nom], &[serveur]);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].debuts.clone(), v[0].duree_minutes, v[0].texture.as_str()), (vec![(2026, 9, 19, 10, 0)], 384 * 60, "Calendar_Brewfest"));
        assert_eq!((v[1].debuts.clone(), v[1].duree_minutes), (vec![(0, 12, 15, 6, 0)], 432 * 60));
    }

    /// TSK-816 : la vraie table du client se lit a ses colonnes 3.3.5a (55 champs) avec des noms.
    #[test]
    fn tsk816_holidays_dbc_du_client_se_lit() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let principal = std::path::Path::new(&dir);
        let enus = principal.join("enUS");
        let extra: Vec<&std::path::Path> = if enus.est_dossier() { vec![enus.as_path()] } else { vec![] };
        let Ok(mpq) = MpqSet::open(principal, &extra) else { return };
        let c = CatalogueDesFetes::load(&mpq);
        let nommees: Vec<_> = c.0.iter().filter(|f| !f.nom.is_empty()).collect();
        println!("Holidays.dbc : {} lignes, {} nommees", c.0.len(), nommees.len());
        for f in nommees.iter().take(12) {
            println!("{} {:?} texture={:?} date0={:?} durees={:?}", f.brute.id, f.nom, f.brute.texture, decoder_heure(f.brute.dates[0]), &f.brute.durees[..3]);
        }
        assert!(nommees.len() > 10, "fetes nommees : {}", nommees.len());
        assert!(nommees.iter().any(|f| f.brute.texture.starts_with("Calendar_")), "aucune texture Calendar_*");
        assert!(!fetes_lua(&c.0, &[]).is_empty());
    }
}
