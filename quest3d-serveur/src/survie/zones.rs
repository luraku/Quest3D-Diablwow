//! TSK-1190 : les 20 zones de la survie (fiche § 11, validees le 2026-11-10), leur difficulte et
//! leurs boss (elites de la zone, entrees `creature_template` d'AzerothCore), et la regle d'ouverture.
//!
//! TSK-1157, decisions de l'utilisateur du 2026-11-30 (Q2, Q3) : la progression des zones est celle
//! du compte. La zone 1 est ouverte d'office ; la zone N+1 s'ouvre pour tous les heros des qu'un heros
//! quelconque a fini (vaincu le boss final de) la zone N. Une zone ouverte l'est pour tout heros, quel
//! que soit son niveau : l'XP d'un heros ne debloque rien, sa puissance vient de ses objets et de ses
//! sorts. Chaque zone est plus difficile que la precedente (`difficulte`, `palier`).
//!
//! TSK-1427, decision de l'utilisateur du 2026-11-30 : chaque zone a sa carte et son point de depart, ou
//! le serveur local teleporte le heros (changement de carte compris) ; la progression integre des donjons
//! et des raids. `ZONES` est rangee dans l'ordre de la progression (difficulte croissante) ; le numero
//! `n` d'une zone est son identifiant stable (profils, `.survie zone <n>`), pas son rang : les zones
//! d'instance (21 a 28) s'intercalent entre celles du monde selon leur niveau.
//!
//! TSK-1427 suite, decision du 2026-11-30 (« Ordre : tu decides ») : les huit instances restent a leur
//! place ; Uldaman (29), Stratholme (30) et le repaire d'Onyxia (31, raid) s'ajoutent selon le niveau de
//! leurs creatures dans la base d'AzerothCore (Uldaman 35-47, Stratholme 55-62, Onyxia 80-83 depuis le
//! patch 3.2.2, donc en fin de progression). La difficulte devient croissante au sens large (deux
//! zones voisines peuvent partager la meme) ; le palier, qui fait la puissance des ennemis, reste le
//! rang, strictement croissant.

#[derive(Debug)]
pub struct ZoneDeSurvie {
    pub n: u32,
    pub nom: &'static str,
    pub carte: u32,
    /// Difficulte de la zone (1 a 30, croissante au sens large depuis TSK-1427 suite) : les ennemis y sont au moins au niveau
    /// `3 × difficulte` (`niveau_des_ennemis`). Ancien « niveau global d'ouverture » de TSK-1190, qui
    /// n'ouvre plus rien (decision Q3 du 2026-11-30).
    pub difficulte: u32,
    pub boss: &'static [u32],
    /// TSK-1190 : point de depart en exterieur (x, y, z du monde ; z recale sur le terrain quand le
    /// serveur a le sol du client), un lieu connu et degage de la zone.
    /// TSK-1427 : dans une instance, l'entree du donjon (point d'arrivee des portails d'AzerothCore,
    /// `areatrigger_teleport`) ; le sol sous ce point est celui des WMO de la carte.
    pub depart: (f32, f32, f32),
}

impl ZoneDeSurvie {
    /// TSK-1427 : zone d'une carte d'instance (donjon, raid), hors des quatre continents.
    pub fn instance(&self) -> bool {
        !matches!(self.carte, 0 | 1 | 530 | 571)
    }
}

const fn z(n: u32, nom: &'static str, carte: u32, difficulte: u32, boss: &'static [u32], depart: (f32, f32, f32)) -> ZoneDeSurvie {
    ZoneDeSurvie { n, nom, carte, difficulte, boss, depart }
}

/// Les zones dans l'ordre de la progression (difficulte croissante). Zones d'instance (TSK-1427) :
/// Gouffre de Ragefeu (389), Mortemines (36), Cavernes des Lamentations (43), Monastere ecarlate (189,
/// cimetiere), Uldaman (70), Zul'Farrak (209), Profondeurs de Rochenoire (230), Stratholme (329, porte
/// principale), et trois raids : Coeur du Magma (409), Karazhan (532) et le repaire d'Onyxia (249).
pub const ZONES: [ZoneDeSurvie; 31] = [
    z(1, "Forêt d'Elwynn", 0, 1, &[448, 471, 99], (-9464.0, 62.0, 56.0)),
    z(2, "Durotar", 1, 3, &[5824, 3270], (340.0, -4700.0, 16.0)),
    z(21, "Gouffre de Ragefeu", 389, 4, &[11520, 11517, 11518, 11519], (3.8, -14.8, -17.8)),
    z(3, "Marche de l'Ouest", 0, 5, &[520, 506, 599], (-10630.0, 1100.0, 33.0)),
    z(4, "Loch Modan", 0, 6, &[1398, 14267, 2476], (-5400.0, -2900.0, 340.0)),
    z(22, "Les Mortemines", 36, 7, &[639, 644, 643, 1763, 646, 647], (-16.4, -383.1, 61.8)),
    z(5, "Les Carmines", 0, 8, &[334, 486, 335], (-9250.0, -2150.0, 64.0)),
    z(23, "Cavernes des Lamentations", 43, 9, &[3654, 3671, 3669, 3670, 3673, 5775], (-163.5, 132.9, -73.7)),
    z(6, "Bois de la Pénombre", 0, 10, &[522, 412, 1200], (-10560.0, -1180.0, 28.0)),
    z(7, "Les Paluns", 0, 11, &[1140, 2108, 1037], (-3790.0, -800.0, 9.0)),
    z(8, "Orneval", 1, 12, &[10647, 3792, 12037], (2730.0, -400.0, 108.0)),
    z(24, "Monastère écarlate", 189, 13, &[3983, 4543, 3974, 6487, 3975, 3976, 3977], (1688.99, 1053.48, 18.68)),
    z(9, "Contreforts de Hautebrande", 0, 14, &[8211, 2603, 14277], (-830.0, -540.0, 11.0)),
    z(10, "Mille pointes", 1, 15, &[5935, 4339, 5934], (-5407.0, -2419.0, 90.0)),
    z(29, "Uldaman", 70, 15, &[6910, 6906, 7228, 7023, 7206, 7291, 4854, 2748], (-226.8, 49.09, -46.03)),
    z(25, "Zul'Farrak", 209, 16, &[7267, 7273, 8127, 7272, 7271, 7275], (1213.5, 841.6, 8.9)),
    z(11, "Vallée de Strangleronce", 0, 17, &[2541, 14490, 1493], (-11625.0, -55.0, 16.0)),
    z(12, "Hautes-terres d'Arathi", 0, 18, &[8216, 8218, 2779], (-1250.0, -2530.0, 21.0)),
    z(13, "Féralas", 1, 19, &[5349, 5346, 5347], (-4400.0, 220.0, 25.0)),
    z(26, "Profondeurs de Rochenoire", 230, 20, &[9019, 9033, 9017, 9018, 9056, 9938], (458.3, 26.5, -70.7)),
    z(14, "Cratère d'Un'Goro", 1, 21, &[6582, 6585, 6581], (-6150.0, -1100.0, -217.0)),
    z(15, "Steppes ardentes", 0, 22, &[8976, 10119], (-8370.0, -2750.0, 186.0)),
    z(16, "Berceau-de-l'Hiver", 1, 23, &[10202, 10196, 10199], (6720.0, -4650.0, 721.0)),
    z(30, "Stratholme", 329, 23, &[10435, 10808, 10997, 10811, 10516, 10436, 10437, 10438, 10440], (3593.15, -3646.56, 138.5)),
    z(27, "Cœur du Magma (raid)", 409, 24, &[11502, 12118, 11982, 11988, 12018, 12057], (1096.0, -467.0, -104.6)),
    z(17, "Silithus", 1, 25, &[6584, 14471, 14473], (-6830.0, 750.0, 42.0)),
    z(18, "Nagrand", 530, 27, &[18683, 18290, 18418], (-1260.0, 7180.0, 57.0)),
    z(28, "Karazhan (raid)", 532, 28, &[15690, 15550, 15687, 16457, 15691, 15688, 16524], (-11101.3, -1999.9, 49.9)),
    z(19, "Vallée d'Ombrelune", 530, 29, &[23267, 23269], (-3980.0, 2160.0, 105.0)),
    z(20, "Glacier de la Couronne de glace", 571, 30, &[33687, 31198, 32482], (6200.0, -60.0, 390.0)),
    z(31, "Repaire d'Onyxia (raid)", 249, 30, &[10184], (29.16, -71.34, -8.18)),
];

/// XP cumulee pour qu'un heros atteigne le niveau `n` (1 a 0) : 250 × n(n-1)/2. Le niveau d'un heros
/// est un suivi (son experience propre, non partagee) ; il n'ouvre aucune zone.
pub fn xp_du_niveau(n: u32) -> u64 {
    250 * u64::from(n) * u64::from(n.saturating_sub(1)) / 2
}

/// Niveau d'un heros d'apres son XP.
pub fn niveau_du_heros(xp: u64) -> u32 {
    let mut n = 1;
    while xp >= xp_du_niveau(n + 1) {
        n += 1;
    }
    n
}

pub fn zone(n: u32) -> Option<&'static ZoneDeSurvie> {
    ZONES.iter().find(|z| z.n == n)
}

/// TSK-1427 : rang de la zone `n` dans la progression (1 pour la premiere).
pub fn rang(n: u32) -> Option<u32> {
    ZONES.iter().position(|z| z.n == n).map(|i| i as u32 + 1)
}

/// TSK-1427 : la zone qui precede `n` dans la progression (aucune pour la premiere).
pub fn precedente(n: u32) -> Option<&'static ZoneDeSurvie> {
    let i = ZONES.iter().position(|z| z.n == n)?;
    i.checked_sub(1).map(|i| &ZONES[i])
}

/// La zone `n` est ouverte pour le compte : la premiere d'office, sinon la zone precedente (dans
/// l'ordre de la progression) finie par un heros quelconque (`terminees`, zones dont un heros a vaincu
/// le boss final). TSK-1427 : une zone deja finie reste ouverte (un profil d'avant l'insertion des
/// donjons garde ses zones).
pub fn ouverte(n: u32, terminees: &std::collections::BTreeSet<u32>) -> bool {
    match (zone(n), precedente(n)) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(_), Some(p)) => terminees.contains(&p.n) || terminees.contains(&n),
    }
}

/// `.survie zone <n>` : la zone si elle existe et qu'elle est ouverte, sinon le refus a afficher.
/// Aucun critere sur le heros : une zone ouverte l'est pour tous.
pub fn choisir(n: u32, terminees: &std::collections::BTreeSet<u32>) -> Result<&'static ZoneDeSurvie, String> {
    let Some(z) = zone(n) else { return Err(format!("Usage : .survie zone <n> (zones : {})", ZONES.iter().map(|z| z.n.to_string()).collect::<Vec<_>>().join(", "))) };
    if ouverte(n, terminees) {
        return Ok(z);
    }
    let precedente = precedente(n).map_or(String::new(), |p| format!(" {} ({})", p.n, p.nom));
    Err(format!("[Survie] Zone {} ({}) verrouillee : terminez d'abord la zone{precedente} avec un heros.", z.n, z.nom))
}

/// Palier de la partie dans la zone (`Zone::palier` de la simulation) : TSK-1427 : le rang de la zone
/// dans la progression (1 a 31). Il multiplie la vie et les degats des ennemis
/// (`Regles::puissance_ennemie`), et monte la rarete, le niveau des objets et l'or (`butin`,
/// `partie::or_de_l_ennemi`).
pub fn palier(z: &ZoneDeSurvie) -> u32 {
    rang(z.n).unwrap_or(1)
}

/// Niveau minimal des ennemis retenus dans la zone (3 × difficulte, au plus 80).
pub fn niveau_des_ennemis(z: &ZoneDeSurvie) -> u8 {
    (z.difficulte * 3).min(80) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// TSK-1190 : chaque zone a un depart dans le monde, et celui d'Elwynn est loin de l'abbaye de
    /// Northshire (le banc y naissait, camera enfermee).
    #[test]
    fn chaque_zone_a_un_depart_hors_de_l_abbaye() {
        for z in &ZONES {
            let (x, y, _) = z.depart;
            assert!(x.abs() < 17_066.0 && y.abs() < 17_066.0, "{} hors carte", z.nom);
        }
        let (x, y, _) = zone(1).unwrap().depart;
        assert!(((x + 8913.0).powi(2) + (y + 131.0).powi(2)).sqrt() > 500.0);
    }

    /// TSK-1427 : zones aux numeros uniques (1 a 31), rangees par difficulte croissante (au sens large
    /// depuis l'ajout d'Uldaman, de Stratholme et d'Onyxia) ; les 20 zones du monde gardent leur numero et
    /// leur ordre ; onze instances, dont trois raids, les huit premieres a leur place d'avant.
    #[test]
    fn trente_et_une_zones_rangees_et_de_plus_en_plus_exigeantes() {
        let mut numeros: Vec<u32> = ZONES.iter().map(|z| z.n).collect();
        numeros.sort_unstable();
        assert_eq!(numeros, (1..=31).collect::<Vec<_>>());
        assert!(ZONES.iter().all(|z| !z.boss.is_empty()));
        assert!(ZONES.windows(2).all(|w| w[0].difficulte <= w[1].difficulte));
        assert!(ZONES.iter().all(|z| (1..=30).contains(&z.difficulte)));
        let monde: Vec<u32> = ZONES.iter().filter(|z| !z.instance()).map(|z| z.n).collect();
        assert_eq!(monde, (1..=20).collect::<Vec<_>>(), "les zones du monde gardent leur ordre");
        let instances: Vec<u32> = ZONES.iter().filter(|z| z.instance()).map(|z| z.carte).collect();
        assert_eq!(instances, vec![389, 36, 43, 189, 70, 209, 230, 329, 409, 532, 249]);
        assert_eq!((rang(1), rang(21), rang(20), rang(31), rang(99)), (Some(1), Some(3), Some(30), Some(31), None));
        assert_eq!(precedente(21).map(|z| z.n), Some(2));
        assert_eq!(precedente(3).map(|z| z.n), Some(21), "la Marche de l'Ouest suit le Gouffre de Ragefeu");
        assert_eq!((precedente(29).map(|z| z.n), precedente(25).map(|z| z.n)), (Some(10), Some(29)), "Uldaman entre Mille pointes et Zul'Farrak");
        assert_eq!((precedente(30).map(|z| z.n), precedente(27).map(|z| z.n)), (Some(16), Some(30)), "Stratholme entre Berceau-de-l'Hiver et le Coeur du Magma");
        assert_eq!(precedente(31).map(|z| z.n), Some(20), "Onyxia (niveau 80) en dernier");
        assert!(precedente(1).is_none());
    }

    /// TSK-1157 Q3 : chaque zone est plus difficile que la precedente : palier, niveau des ennemis et
    /// puissance (vie, degats) des ennemis croissent strictement de la zone 1 a la zone 20.
    #[test]
    fn la_difficulte_croit_de_zone_en_zone() {
        let r = crate::survie::regles::Regles::default();
        for w in ZONES.windows(2) {
            assert!(palier(&w[0]) < palier(&w[1]));
            assert!(niveau_des_ennemis(&w[0]) <= niveau_des_ennemis(&w[1]));
            let (v0, d0) = r.puissance_ennemie(0.0, palier(&w[0]));
            let (v1, d1) = r.puissance_ennemie(0.0, palier(&w[1]));
            assert!(v1 > v0 && d1 > d0, "{} -> {}", w[0].nom, w[1].nom);
        }
        let derniere = &ZONES[ZONES.len() - 1];
        assert!(niveau_des_ennemis(&ZONES[0]) < niveau_des_ennemis(derniere));
        // Bornes : la derniere zone reste a moins de 20 fois la premiere (equilibrage dans la fiche).
        let (v, _) = r.puissance_ennemie(0.0, palier(derniere));
        assert!(v > 5.0 && v < 20.0, "{v}");
    }

    #[test]
    fn le_niveau_du_heros_suit_son_xp() {
        assert_eq!((niveau_du_heros(0), niveau_du_heros(249), niveau_du_heros(250), niveau_du_heros(750)), (1, 1, 2, 3));
        assert_eq!(niveau_du_heros(xp_du_niveau(30)), 30);
        assert_eq!(niveau_du_heros(xp_du_niveau(30) - 1), 29);
    }

    /// TSK-1157 Q3 : une zone s'ouvre seulement quand la precedente est finie (plus par l'XP).
    #[test]
    fn une_zone_s_ouvre_quand_la_precedente_est_finie() {
        let aucune = BTreeSet::new();
        assert!(ouverte(1, &aucune));
        assert!(!ouverte(2, &aucune));
        assert!(ouverte(2, &BTreeSet::from([1])), "zone 1 finie");
        assert!(!ouverte(3, &BTreeSet::from([1])), "finir la zone 1 n'ouvre que la zone 2");
        // TSK-1427 : apres Durotar vient le Gouffre de Ragefeu (21), puis la Marche de l'Ouest (3).
        assert!(ouverte(21, &BTreeSet::from([1, 2])));
        assert!(!ouverte(3, &BTreeSet::from([1, 2])), "il faut finir le Gouffre de Ragefeu");
        assert!(ouverte(3, &BTreeSet::from([1, 2, 21])));
        assert!(ouverte(3, &BTreeSet::from([1, 2, 3])), "une zone deja finie reste ouverte");
        assert!(!ouverte(32, &(1..=31).collect()));
        // TSK-1427 suite : Uldaman s'intercale ; un profil qui avait fini Zul'Farrak le garde ouvert.
        assert!(ouverte(29, &BTreeSet::from([10])));
        assert!(!ouverte(25, &BTreeSet::from([10])), "il faut finir Uldaman");
        assert!(ouverte(25, &BTreeSet::from([10, 25])));
        assert!(!ouverte(0, &aucune));
    }

    /// TSK-1157 Q3 : `.survie zone` refuse une zone verrouillee ou inconnue et accepte une zone ouverte.
    #[test]
    fn une_zone_verrouillee_est_refusee() {
        let finies = BTreeSet::from([1]);
        assert_eq!(choisir(1, &finies).map(|z| z.n), Ok(1));
        assert_eq!(choisir(2, &finies).map(|z| z.n), Ok(2));
        let refus = choisir(3, &finies).unwrap_err();
        assert!(refus.contains("verrouillee") && refus.contains("zone 21"), "{refus}");
        assert!(choisir(32, &finies).unwrap_err().starts_with("Usage"));
        assert!(choisir(0, &finies).is_err());
    }
}
