//! TSK-782 : eclairs d'orage. Quand la meteo du serveur est un orage (`SMSG_WEATHER` etat 86, type
//! `WEATHER_TYPE_STORM`), un calendrier deterministe (graine) tire des eclairs dont la frequence suit
//! l'intensite. Chaque eclair est un scintillement de une a trois pulsations (attaque breve, decroissance
//! quadratique jusqu'a zero exact) qui ajoute, quelques dixiemes de seconde, une lumiere bleutee a la
//! lumiere directionnelle, a l'ambiante, a la lumiere du terrain et de l'eau, et au ciel (voile et trait
//! d'eclair dans `sky.wesl`, uniforme `eclair`). Le tonnerre suit, retarde par la distance de l'eclair.
//!
//! La logique (`Orage::avancer`) n'a aucune dependance au moteur et se teste seule ; `eclairs_system`
//! l'applique apres `update_day_night_and_weather_system`, qui recalcule a chaque image toutes les valeurs
//! touchees ici : a flash nul, l'eclairage est exactement celui du cycle jour/nuit.
//!
//! Son : le client WotLK n'a pas d'entree de tonnerre meteo (`SoundEntries` « Weather - » : pluie, neige,
//! sable seulement). L'entree retenue est celle des eclairs de decor des Terres foudroyees (4936,
//! `BlastedLandsLightningbolt01Stand`, trois grondements graves de 4 a 6 s), a valider a l'ecoute.
//!
//! Accessibilite : `quest3dReduceFlashing` reduit chaque eclair a une seule pulsation lente et faible,
//! espacee d'au moins `INTERVALLE_MINIMAL_REDUIT` secondes.

use bevy::prelude::*;

use crate::sky::{LumiereDuMonde, SkyDome, SkyMaterial, WeatherState, WEATHER_TYPE_STORM};

/// Intensite de meteo sous laquelle l'orage ne tire aucun eclair.
pub const INTENSITE_MINIMALE: f32 = 0.05;
/// Intervalle moyen entre deux eclairs a l'intensite minimale et a l'intensite maximale (s).
pub const INTERVALLE_FAIBLE: f32 = 24.0;
pub const INTERVALLE_FORT: f32 = 4.0;
/// Intervalle minimal entre deux eclairs quand les clignotements sont reduits (s).
pub const INTERVALLE_MINIMAL_REDUIT: f32 = 10.0;
/// Duree de montee d'une pulsation (s).
pub const ATTAQUE: f32 = 0.015;
/// Vitesse du son (km/s) : delai du tonnerre.
pub const VITESSE_DU_SON: f32 = 0.343;
/// Eclairement ajoute par un flash plein (lux), a comparer aux 3200 lux du plein jour.
pub const ECLAIREMENT_DU_FLASH: f32 = 7000.0;
/// Luminosite ambiante ajoutee par un flash plein (110 de jour).
pub const AMBIANCE_DU_FLASH: f32 = 160.0;
/// Teinte de l'eclair (lineaire) : blanc bleute.
pub const TEINTE: [f32; 3] = [0.72, 0.80, 1.0];
/// Entree `SoundEntries` jouee comme tonnerre (voir l'en-tete du module).
pub const SON_DU_TONNERRE: u32 = 4936;

/// Generateur pseudo-aleatoire deterministe (SplitMix64) : meme graine, meme calendrier.
#[derive(Clone, Debug, PartialEq)]
pub struct Generateur(u64);

impl Generateur {
    pub fn new(graine: u64) -> Self {
        Self(graine)
    }

    fn suivant(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniforme dans [0, 1).
    pub fn uniforme(&mut self) -> f32 {
        (self.suivant() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn entre(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.uniforme()
    }
}

/// Une pulsation lumineuse d'un eclair, relative au debut de l'eclair (s).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulsation {
    pub debut: f32,
    pub duree: f32,
    pub crete: f32,
}

impl Pulsation {
    /// Enveloppe : montee lineaire en `ATTAQUE`, puis decroissance quadratique jusqu'a zero exact a
    /// `debut + duree` ; nulle hors de l'intervalle.
    pub fn intensite(&self, t: f32) -> f32 {
        if t < self.debut || t >= self.fin() {
            return 0.0;
        }
        let x = t - self.debut;
        let attaque = ATTAQUE.min(self.duree * 0.5);
        if x < attaque {
            return self.crete * x / attaque;
        }
        let r = 1.0 - (x - attaque) / (self.duree - attaque);
        self.crete * r * r
    }

    pub fn fin(&self) -> f32 {
        self.debut + self.duree
    }
}

/// Un eclair : ses pulsations, sa direction dans le ciel et sa distance.
#[derive(Clone, Debug, PartialEq)]
pub struct Eclair {
    pub pulsations: Vec<Pulsation>,
    /// Azimut du trait dans le ciel (radians, autour de l'axe vertical).
    pub azimut: f32,
    /// Graine de forme du trait (shader).
    pub forme: f32,
    /// Distance (km) : plus proche, plus brillant et plus fort, tonnerre plus tot.
    pub distance_km: f32,
}

impl Eclair {
    pub fn duree(&self) -> f32 {
        self.pulsations.iter().map(Pulsation::fin).fold(0.0, f32::max)
    }

    /// Intensite du flash a `t` secondes du debut (la plus forte pulsation active).
    pub fn intensite(&self, t: f32) -> f32 {
        self.pulsations.iter().map(|p| p.intensite(t)).fold(0.0, f32::max)
    }

    pub fn delai_du_tonnerre(&self) -> f32 {
        self.distance_km / VITESSE_DU_SON
    }

    /// Volume du tonnerre (0 a 1) : decroit avec la distance.
    pub fn volume_du_tonnerre(&self) -> f32 {
        (1.4 / (1.0 + self.distance_km)).clamp(0.15, 1.0)
    }
}

/// Ce que l'orage produit pour une image.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SortieOrage {
    /// Intensite du flash (0 = eclairage normal).
    pub flash: f32,
    /// Intensite du trait visible dans le ciel (0 = aucun).
    pub trait_visible: f32,
    pub azimut: f32,
    pub forme: f32,
    /// Un tonnerre a jouer cette image, et son volume.
    pub tonnerre: Option<f32>,
}

/// Etat de l'orage : calendrier des eclairs et tonnerres en attente.
#[derive(Resource, Clone, Debug)]
pub struct Orage {
    alea: Generateur,
    /// Temps avant le prochain eclair (s) ; `None` : a tirer au premier pas d'orage.
    prochain: Option<f32>,
    /// Eclair en cours et temps ecoule depuis son debut.
    courant: Option<(Eclair, f32)>,
    /// Tonnerres en attente : (temps restant, volume).
    tonnerres: Vec<(f32, f32)>,
}

impl Default for Orage {
    fn default() -> Self {
        Self::new(0x51C0_782E)
    }
}

impl Orage {
    pub fn new(graine: u64) -> Self {
        Self { alea: Generateur::new(graine), prochain: None, courant: None, tonnerres: Vec::new() }
    }

    /// Intervalle moyen entre eclairs pour une intensite (s).
    pub fn intervalle_moyen(intensite: f32) -> f32 {
        let g = ((intensite - INTENSITE_MINIMALE) / (1.0 - INTENSITE_MINIMALE)).clamp(0.0, 1.0);
        INTERVALLE_FAIBLE + (INTERVALLE_FORT - INTERVALLE_FAIBLE) * g
    }

    fn tirer_l_intervalle(&mut self, intensite: f32, reduit: bool) -> f32 {
        let i = Self::intervalle_moyen(intensite) * self.alea.entre(0.4, 1.6);
        if reduit { i.max(INTERVALLE_MINIMAL_REDUIT) } else { i }
    }

    /// Tire un eclair : 1 a 3 pulsations (le plus souvent 2), espacees de 50 a 140 ms ; en mode reduit,
    /// une seule pulsation lente et faible.
    pub fn tirer_un_eclair(&mut self, intensite: f32, reduit: bool) -> Eclair {
        let distance_km = self.alea.entre(0.6, 6.0);
        let proximite = (1.0 - (distance_km - 0.6) / 5.4 * 0.6).clamp(0.4, 1.0);
        let force = (0.55 + 0.45 * intensite.clamp(0.0, 1.0)) * proximite;
        let azimut = self.alea.entre(-std::f32::consts::PI, std::f32::consts::PI);
        let forme = self.alea.entre(0.0, 100.0);
        let tirage = self.alea.uniforme();
        let pulsations = if reduit {
            vec![Pulsation { debut: 0.0, duree: 0.45, crete: force * 0.3 }]
        } else {
            let n = if tirage < 0.2 { 1 } else if tirage < 0.65 { 2 } else { 3 };
            let mut v = Vec::with_capacity(n);
            let mut debut = 0.0;
            for i in 0..n {
                let duree = self.alea.entre(0.08, 0.2);
                let crete = if i == 0 { force } else { force * self.alea.entre(0.5, 1.0) };
                v.push(Pulsation { debut, duree, crete });
                debut += duree * self.alea.entre(0.45, 0.8) + self.alea.entre(0.05, 0.14);
            }
            v
        };
        Eclair { pulsations, azimut, forme, distance_km }
    }

    /// Avance de `dt` secondes. `actif` : la meteo est un orage d'intensite `intensite`. Hors orage,
    /// l'eclair en cours, le calendrier et les tonnerres en attente sont abandonnes : aucun flash.
    pub fn avancer(&mut self, dt: f32, actif: bool, intensite: f32, reduit: bool) -> SortieOrage {
        if !actif || intensite < INTENSITE_MINIMALE {
            self.prochain = None;
            self.courant = None;
            self.tonnerres.clear();
            return SortieOrage::default();
        }
        let dt = dt.max(0.0);
        let mut sortie = SortieOrage::default();

        // Tonnerres en attente.
        let mut volume: Option<f32> = None;
        self.tonnerres.retain_mut(|(reste, v)| {
            *reste -= dt;
            if *reste <= 0.0 {
                volume = Some(volume.map_or(*v, |w: f32| w.max(*v)));
                false
            } else {
                true
            }
        });
        sortie.tonnerre = volume;

        // Eclair en cours.
        if let Some((eclair, t)) = self.courant.as_mut() {
            *t += dt;
            if *t >= eclair.duree() {
                self.courant = None;
            }
        }
        // Prochain eclair.
        if self.courant.is_none() {
            let prochain = match self.prochain {
                Some(p) => p - dt,
                None => self.tirer_l_intervalle(intensite, reduit),
            };
            if prochain <= 0.0 {
                let eclair = self.tirer_un_eclair(intensite, reduit);
                self.tonnerres.push((eclair.delai_du_tonnerre(), eclair.volume_du_tonnerre()));
                self.courant = Some((eclair, 0.0));
                let suivant = self.tirer_l_intervalle(intensite, reduit);
                self.prochain = Some(suivant);
            } else {
                self.prochain = Some(prochain);
            }
        }
        if let Some((eclair, t)) = self.courant.as_ref() {
            sortie.flash = eclair.intensite(*t);
            // Le trait reste visible tant que l'eclair dure, plus fort pendant les pulsations.
            sortie.trait_visible = if reduit { 0.0 } else { (0.35 + sortie.flash).min(1.0) };
            sortie.azimut = eclair.azimut;
            sortie.forme = eclair.forme;
        }
        sortie
    }

    #[allow(dead_code)] // TSK-1417 : servi seulement par les tests
    pub fn en_cours(&self) -> bool {
        self.courant.is_some()
    }
}

/// Eclairage d'une image tel que le cycle jour/nuit l'a pose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eclairage {
    pub illuminance: f32,
    pub couleur: [f32; 3],
    pub ambiance: f32,
}

/// Eclairage avec le flash : eclairement et ambiante ajoutes, couleur melangee vers `TEINTE` au prorata
/// de la lumiere ajoutee. A flash nul (ou negatif), l'eclairage est rendu tel quel, bit pour bit.
pub fn appliquer_le_flash(base: Eclairage, flash: f32) -> Eclairage {
    if flash <= 0.0 {
        return base;
    }
    let ajout = ECLAIREMENT_DU_FLASH * flash;
    let poids = ajout / (base.illuminance.max(0.0) + ajout);
    let couleur = [0, 1, 2].map(|i| base.couleur[i] + (TEINTE[i] - base.couleur[i]) * poids);
    Eclairage { illuminance: base.illuminance + ajout, couleur, ambiance: base.ambiance + AMBIANCE_DU_FLASH * flash }
}

/// Ajout bleute a une couleur du ciel (lineaire, `Vec4`) pour un flash ; inchangee a flash nul.
pub fn ciel_eclaire(c: Vec4, flash: f32, poids: f32) -> Vec4 {
    if flash <= 0.0 {
        return c;
    }
    let a = flash * poids;
    Vec4::new(c.x + TEINTE[0] * a, c.y + TEINTE[1] * a, c.z + TEINTE[2] * a, c.w)
}

/// Applique l'orage a l'image : lumiere directionnelle, ambiante, lumiere du terrain et de l'eau, ciel,
/// tonnerre. Doit tourner apres `update_day_night_and_weather_system` (qui pose les valeurs de base a
/// chaque image) et avant `appliquer_la_lumiere_du_monde_system`.
#[allow(clippy::too_many_arguments)]
pub fn eclairs_system(
    temps: Res<Time>,
    mut orage: ResMut<Orage>,
    meteo: Option<Res<WeatherState>>,
    mut lumieres: Query<&mut DirectionalLight, Without<Camera3d>>,
    mut ambiante: Option<ResMut<GlobalAmbientLight>>,
    mut lumiere_du_monde: Option<ResMut<LumiereDuMonde>>,
    mut ciels: ResMut<Assets<SkyMaterial>>,
    dome: Query<&MeshMaterial3d<SkyMaterial>, With<SkyDome>>,
    mut sons: MessageWriter<crate::sound_system::SoundEvent>,
    mut avait_un_flash: Local<bool>,
) {
    let (actif, intensite) = meteo
        .as_ref()
        .map(|m| (m.weather_type == WEATHER_TYPE_STORM, m.current_grade.clamp(0.0, 1.0)))
        .unwrap_or((false, 0.0));
    let s = orage.avancer(temps.delta_secs(), actif, intensite, crate::accessibilite::clignotement_reduit());
    if let Some(volume) = s.tonnerre {
        sons.write(crate::sound_system::SoundEvent::EntreeAttenuee { id: SON_DU_TONNERRE, volume });
    }
    // L'uniforme du ciel n'est remis a zero qu'une fois apres un eclair (pas d'ecriture inutile).
    if s.flash <= 0.0 && s.trait_visible <= 0.0 {
        if std::mem::take(&mut *avait_un_flash) {
            for h in &dome {
                if let Some(mut m) = ciels.get_mut(&h.0) {
                    m.eclair = Vec4::ZERO;
                }
            }
        }
        return;
    }
    *avait_un_flash = true;
    for mut l in &mut lumieres {
        let c = l.color.to_linear();
        let e = appliquer_le_flash(Eclairage { illuminance: l.illuminance, couleur: [c.red, c.green, c.blue], ambiance: 0.0 }, s.flash);
        l.illuminance = e.illuminance;
        l.color = Color::linear_rgb(e.couleur[0], e.couleur[1], e.couleur[2]);
    }
    if let Some(ref mut a) = ambiante {
        a.brightness = appliquer_le_flash(Eclairage { illuminance: 0.0, couleur: [1.0; 3], ambiance: a.brightness }, s.flash).ambiance;
    }
    if let Some(ref mut l) = lumiere_du_monde {
        // Le terrain et l'eau multiplient directement l'albedo : ajout plus doux que pour le PBR.
        l.couleur = ciel_eclaire(l.couleur, s.flash, 0.9);
        l.ambiance += 0.2 * s.flash;
    }
    for h in &dome {
        if let Some(mut m) = ciels.get_mut(&h.0) {
            eclairer_le_ciel(&mut m, &s);
        }
    }
}

/// Le dome pendant un eclair : degrade bleui par le flash, trait dans le ciel (TSK-991 : servi aussi au
/// ciel du joueur 2, `ciel_joueur_2`).
pub fn eclairer_le_ciel(m: &mut SkyMaterial, s: &SortieOrage) {
    m.zenith_color = ciel_eclaire(m.zenith_color, s.flash, 0.45);
    m.mid_color = ciel_eclaire(m.mid_color, s.flash, 0.5);
    m.horizon_color = ciel_eclaire(m.horizon_color, s.flash, 0.4);
    m.cloud_color = ciel_eclaire(m.cloud_color, s.flash, 0.9);
    m.eclair = Vec4::new(s.trait_visible, s.azimut, s.forme, s.flash);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simule `secondes` a pas fixe ; rend les flashs (un par image) et les instants de tonnerre.
    fn simuler(orage: &mut Orage, secondes: f32, dt: f32, actif: bool, intensite: f32, reduit: bool) -> (Vec<f32>, Vec<f32>) {
        let n = (secondes / dt) as usize;
        let mut flashs = Vec::with_capacity(n);
        let mut tonnerres = Vec::new();
        for i in 0..n {
            let s = orage.avancer(dt, actif, intensite, reduit);
            flashs.push(s.flash);
            if s.tonnerre.is_some() {
                tonnerres.push(i as f32 * dt);
            }
        }
        (flashs, tonnerres)
    }

    /// Nombre d'eclairs : debuts de sequences d'images a flash non nul separees d'au moins 1 s.
    fn compter_les_eclairs(flashs: &[f32], dt: f32) -> usize {
        let mut n = 0;
        let mut dernier: Option<usize> = None;
        for (i, f) in flashs.iter().enumerate() {
            if *f > 0.0 {
                if dernier.is_none_or(|d| (i - d) as f32 * dt > 1.0) {
                    n += 1;
                }
                dernier = Some(i);
            }
        }
        n
    }

    #[test]
    fn tsk782_meme_graine_meme_calendrier() {
        let (a, ta) = simuler(&mut Orage::new(42), 120.0, 1.0 / 60.0, true, 0.8, false);
        let (b, tb) = simuler(&mut Orage::new(42), 120.0, 1.0 / 60.0, true, 0.8, false);
        assert_eq!(a, b);
        assert_eq!(ta, tb);
        let (c, _) = simuler(&mut Orage::new(43), 120.0, 1.0 / 60.0, true, 0.8, false);
        assert_ne!(a, c, "une autre graine donne un autre calendrier");
    }

    #[test]
    fn tsk782_aucun_flash_hors_orage() {
        let mut o = Orage::new(1);
        let (f, t) = simuler(&mut o, 600.0, 1.0 / 30.0, false, 1.0, false);
        assert!(f.iter().all(|x| *x == 0.0));
        assert!(t.is_empty());
        // Intensite sous le seuil : rien non plus.
        let (f, t) = simuler(&mut o, 600.0, 1.0 / 30.0, true, INTENSITE_MINIMALE * 0.5, false);
        assert!(f.iter().all(|x| *x == 0.0) && t.is_empty());
    }

    #[test]
    fn tsk782_la_fin_de_l_orage_coupe_tout_et_le_tonnerre_en_attente() {
        let mut o = Orage::new(7);
        // Jusqu'au premier eclair.
        let mut i = 0;
        while !o.en_cours() {
            o.avancer(1.0 / 60.0, true, 1.0, false);
            i += 1;
            assert!(i < 60 * 60, "un eclair en moins d'une minute a intensite 1");
        }
        let s = o.avancer(0.0, false, 1.0, false);
        assert_eq!(s, SortieOrage::default());
        let (f, t) = simuler(&mut o, 60.0, 1.0 / 60.0, false, 1.0, false);
        assert!(f.iter().all(|x| *x == 0.0) && t.is_empty(), "ni flash ni tonnerre apres la fin de l'orage");
    }

    #[test]
    fn tsk782_la_frequence_suit_l_intensite() {
        let dt = 1.0 / 60.0;
        let (faible, _) = simuler(&mut Orage::new(5), 1200.0, dt, true, 0.1, false);
        let (fort, _) = simuler(&mut Orage::new(5), 1200.0, dt, true, 1.0, false);
        let (nf, nfo) = (compter_les_eclairs(&faible, dt), compter_les_eclairs(&fort, dt));
        // Moyennes attendues : ~1200/22,6 = 53 et ~1200/4,6 = 260 (intervalle + duree de l'eclair).
        assert!((30..=80).contains(&nf), "intensite 0,1 : {nf} eclairs en 20 min");
        assert!((180..=330).contains(&nfo), "intensite 1 : {nfo} eclairs en 20 min");
        assert!(Orage::intervalle_moyen(1.0) < Orage::intervalle_moyen(0.3));
        assert_eq!(Orage::intervalle_moyen(1.0), INTERVALLE_FORT);
        assert_eq!(Orage::intervalle_moyen(INTENSITE_MINIMALE), INTERVALLE_FAIBLE);
    }

    #[test]
    fn tsk782_enveloppe_breve_a_plusieurs_pulsations_et_zero_exact() {
        let mut o = Orage::new(9);
        let mut nombres = [0usize; 4];
        for _ in 0..500 {
            let e = o.tirer_un_eclair(1.0, false);
            nombres[e.pulsations.len()] += 1;
            assert!(e.duree() < 0.8, "eclair de {} s", e.duree());
            // Montee breve : la crete de la premiere pulsation est atteinte en `ATTAQUE`.
            let p = e.pulsations[0];
            assert!((p.intensite(p.debut + ATTAQUE) - p.crete).abs() < 1e-5);
            assert_eq!(p.intensite(p.debut - 1e-4), 0.0);
            assert!(p.crete <= 1.0 && p.crete > 0.2);
            // Retour exact a zero apres la derniere pulsation.
            assert_eq!(e.intensite(e.duree()), 0.0);
            assert_eq!(e.intensite(e.duree() + 0.5), 0.0);
            // Pulsations distinctes : entre deux, l'intensite redescend avant de remonter.
            for w in e.pulsations.windows(2) {
                assert!(w[1].debut > w[0].debut + 0.05);
            }
            assert!(e.delai_du_tonnerre() > 1.5 && e.delai_du_tonnerre() < 18.0);
        }
        assert_eq!(nombres[0], 0);
        assert!(nombres[1] > 0 && nombres[2] > nombres[1] && nombres[3] > 0, "repartition {nombres:?}");
    }

    #[test]
    fn tsk782_double_scintillement_visible_dans_le_calendrier() {
        // Sur un eclair a deux pulsations, le flash image par image monte, redescend, remonte.
        let e = Eclair {
            pulsations: vec![Pulsation { debut: 0.0, duree: 0.1, crete: 1.0 }, Pulsation { debut: 0.16, duree: 0.12, crete: 0.7 }],
            azimut: 0.0,
            forme: 0.0,
            distance_km: 1.0,
        };
        let v: Vec<f32> = (0..20).map(|i| e.intensite(i as f32 / 60.0)).collect();
        let montee = v.iter().position(|x| *x > 0.9).expect("premiere crete");
        let creux = montee + v[montee..].iter().position(|x| *x == 0.0).expect("creux");
        assert!(v[creux..].iter().any(|x| *x > 0.5), "second scintillement : {v:?}");
        assert_eq!(e.intensite(e.duree()), 0.0);
    }

    #[test]
    fn tsk782_tonnerre_apres_l_eclair_selon_la_distance() {
        let dt = 1.0 / 60.0;
        let mut o = Orage::new(11);
        let mut premier_flash = None;
        let mut eclair = None;
        for i in 0..(60 * 120) {
            let s = o.avancer(dt, true, 1.0, false);
            if premier_flash.is_none() && s.flash > 0.0 {
                premier_flash = Some(i as f32 * dt);
                eclair = o.courant.as_ref().map(|(e, _)| e.clone());
            }
            if let (Some(t0), Some(v)) = (premier_flash, s.tonnerre) {
                let e = eclair.as_ref().unwrap();
                let ecart = i as f32 * dt - t0;
                assert!((ecart - e.delai_du_tonnerre()).abs() < 0.05, "tonnerre {ecart} s apres, attendu {}", e.delai_du_tonnerre());
                assert_eq!(v, e.volume_du_tonnerre());
                return;
            }
        }
        panic!("aucun tonnerre en deux minutes");
    }

    #[test]
    fn tsk782_retour_exact_a_l_eclairage_normal() {
        let base = Eclairage { illuminance: 1920.0, couleur: [0.6, 0.62, 0.65], ambiance: 66.0 };
        assert_eq!(appliquer_le_flash(base, 0.0), base);
        let e = appliquer_le_flash(base, 1.0);
        assert!(e.illuminance > base.illuminance * 2.0 && e.ambiance > base.ambiance);
        assert!(e.couleur[2] > e.couleur[0], "teinte bleutee : {:?}", e.couleur);
        let c = Vec4::new(0.1, 0.2, 0.3, 1.0);
        assert_eq!(ciel_eclaire(c, 0.0, 0.5), c);
        assert!(ciel_eclaire(c, 1.0, 0.5).z > c.z);
        // Sequence complete : apres chaque eclair, le flash retombe a zero exact (l'eclairage de base
        // n'est donc plus modifie).
        let (f, _) = simuler(&mut Orage::new(3), 300.0, 1.0 / 60.0, true, 1.0, false);
        let apres: Vec<_> = f.windows(2).filter(|w| w[0] > 0.0 && w[1] == 0.0).collect();
        assert!(!apres.is_empty());
        assert!(f.iter().all(|x| (0.0..=1.0).contains(x)));
    }

    #[test]
    fn tsk782_clignotements_reduits_une_pulsation_faible_et_espacee() {
        let dt = 1.0 / 60.0;
        let mut o = Orage::new(13);
        for _ in 0..100 {
            let e = o.tirer_un_eclair(1.0, true);
            assert_eq!(e.pulsations.len(), 1);
            assert!(e.pulsations[0].crete <= 0.31);
        }
        let (f, _) = simuler(&mut Orage::new(13), 600.0, dt, true, 1.0, true);
        let debuts: Vec<usize> = (1..f.len()).filter(|&i| f[i] > 0.0 && f[i - 1] == 0.0).collect();
        assert!(!debuts.is_empty());
        for w in debuts.windows(2) {
            assert!((w[1] - w[0]) as f32 * dt >= INTERVALLE_MINIMAL_REDUIT, "eclairs a {} s d'ecart", (w[1] - w[0]) as f32 * dt);
        }
        assert!(f.iter().all(|x| *x <= 0.31));
    }

    /// Le son de tonnerre retenu existe dans le client (entree, nom et fichiers presents).
    #[test]
    fn tsk782_son_du_tonnerre_dans_le_client() {
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &[] as &[&std::path::Path]) else { return };
        let Some(dbc) = mpq.read(r"DBFilesClient\SoundEntries.dbc") else { return };
        let mut a = crate::sound_system::AudioSystemState::default();
        a.load_from_mpq(&dbc);
        let e = a.sound_entries.get(&SON_DU_TONNERRE).expect("entree du tonnerre");
        eprintln!("TSK-782 tonnerre : {} {} {:?}", e.id, e.name, e.file_paths);
        assert!(e.name.to_ascii_lowercase().starts_with("blastedlandslightningbolt"));
        assert!(e.file_paths.iter().any(|f| mpq.has_file(f)));
        assert!(a.sound_entries.values().all(|x| !x.name.to_ascii_lowercase().starts_with("weather - thunder")), "une entree meteo de tonnerre existe : la preferer");
    }
}
