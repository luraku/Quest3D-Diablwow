//! TSK-991 (essai du 2026-12-03 : 6 images/s a deux cartes) : le cout par image de ce que l'ecran
//! partage ajoute au jeu a un joueur, mesure dans le binaire et ecrit au journal toutes les
//! [`PERIODE_S`] secondes : la passe de la carte 2 (`carte_2::carte_du_joueur_2_system`, streaming,
//! etapes differees et objets rejoues avec les ressources de la carte 2) et la pile du joueur 2
//! (`pile_joueur_2::executer_la_pile_joueur_2_system` : synchronisations de sa VM, `OnUpdate`, rendu
//! de son interface). Le reste de l'image (rendu des deux vues, monde du joueur 1) se deduit de la
//! cadence relevee sur la meme periode.

use std::time::Duration;

/// Periode du journal (secondes).
pub const PERIODE_S: f32 = 10.0;

/// Borne du temps virtuel de Bevy par image (`Time<Virtual>::max_delta`, 250 ms par defaut). Essai du
/// 2026-12-03 : toutes les lignes donnaient exactement 250,0 ms par image (40 images « en 10 s ») alors
/// que les lignes du journal etaient espacees de ~13 s : chaque image durait ~325 ms, le temps virtuel
/// (`Res<Time>`) etait borne. La mesure lit donc le temps reel (`Time<Real>`).
pub const DELTA_VIRTUEL_MAX_S: f32 = 0.25;

/// Cumul d'une mesure sur la periode.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cumul {
    pub total: Duration,
    pub max: Duration,
    pub fois: u32,
}

impl Cumul {
    pub fn ajouter(&mut self, d: Duration) {
        self.total += d;
        self.max = self.max.max(d);
        self.fois += 1;
    }

    /// Moyenne par image (ms) sur `images` images (une passe absente d'une image compte zero).
    pub fn moyenne_ms(&self, images: u32) -> f64 {
        if images == 0 {
            0.0
        } else {
            self.total.as_secs_f64() * 1e3 / f64::from(images)
        }
    }
}

/// Les mesures de la periode en cours.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MesureParImage {
    pub passe_carte_2: Cumul,
    pub pile_2: Cumul,
    pub images: u32,
    pub ecoule_s: f32,
    /// Duree de la plus longue image de la periode (secondes).
    pub pire_image_s: f32,
}

impl MesureParImage {
    /// Une image de plus (`dt` : sa duree **reelle**, `Time<Real>` ; le temps virtuel de Bevy est
    /// borne a 250 ms par image et faussait la mesure, voir [`DELTA_VIRTUEL_MAX_S`]). Rend la ligne du
    /// journal quand la periode est ecoulee, et repart a zero.
    pub fn image(&mut self, dt: f32) -> Option<String> {
        self.images += 1;
        self.ecoule_s += dt.max(0.0);
        self.pire_image_s = self.pire_image_s.max(dt);
        if self.ecoule_s < PERIODE_S {
            return None;
        }
        let ligne = self.ligne();
        *self = Self::default();
        Some(ligne)
    }

    /// La ligne du journal de la periode.
    pub fn ligne(&self) -> String {
        let i = self.images.max(1);
        let ms_image = f64::from(self.ecoule_s) * 1e3 / f64::from(i);
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let part = |c: &Cumul| if ms_image > 0.0 { 100.0 * c.moyenne_ms(i) / ms_image } else { 0.0 };
        format!(
            "[ecran partage] cout par image sur {:.0} s de temps reel ({} images, {:.1} i/s, {:.1} ms par image, pire {:.0} ms) : passe de la carte 2 {:.2} ms (max {:.1}, {} passes, {:.0} %), pile du joueur 2 {:.2} ms (max {:.1}, {} passes, {:.0} %)",
            self.ecoule_s,
            self.images,
            f64::from(self.images) / f64::from(self.ecoule_s.max(1e-3)),
            ms_image,
            f64::from(self.pire_image_s) * 1e3,
            self.passe_carte_2.moyenne_ms(i),
            ms(self.passe_carte_2.max),
            self.passe_carte_2.fois,
            part(&self.passe_carte_2),
            self.pile_2.moyenne_ms(i),
            ms(self.pile_2.max),
            self.pile_2.fois,
            part(&self.pile_2),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk991_une_ligne_toutes_les_dix_secondes() {
        let mut m = MesureParImage::default();
        // 6 images/s comme a l'essai : 60 images en 10 s, passe de 20 ms, pile de 5 ms une image sur deux.
        let mut lignes = Vec::new();
        for n in 0..120 {
            m.passe_carte_2.ajouter(Duration::from_millis(20));
            if n % 2 == 0 {
                m.pile_2.ajouter(Duration::from_millis(5));
            }
            if let Some(l) = m.image(1.0 / 6.0) {
                lignes.push(l);
                break;
            }
        }
        assert_eq!(lignes.len(), 1, "une seule ligne en 10 s : {lignes:?}");
        let l = &lignes[0];
        assert!(l.contains("60 images") || l.contains("61 images"), "{l}");
        assert!(l.contains("passe de la carte 2 20.00 ms (max 20.0"), "{l}");
        assert!(l.contains("pile du joueur 2 2.5"), "moyenne par image, absences comptees zero : {l}");
        assert!(l.contains("6.0 i/s"), "{l}");
        assert!(l.contains("pire 167 ms"), "{l}");
        assert_eq!(m.images, 0, "periode suivante repartie de zero");
        assert_eq!(Cumul::default().moyenne_ms(0), 0.0);
    }

    /// Essai du 2026-12-03 : des images de ~325 ms. Mesurees au temps reel, 31 images remplissent les
    /// 10 s (3,1 i/s, ~325 ms) ; au temps virtuel borne a 250 ms, il en aurait fallu 40 (« 4,0 i/s,
    /// 250,0 ms par image », ce qu'ecrivait le journal).
    #[test]
    fn tsk991_la_mesure_n_est_pas_bornee_a_250_ms() {
        let mut m = MesureParImage::default();
        let mut ligne = None;
        for _ in 0..100 {
            if let Some(l) = m.image(0.325) {
                ligne = Some(l);
                break;
            }
        }
        let l = ligne.expect("une ligne");
        assert!(l.contains("31 images") && l.contains("3.1 i/s") && l.contains("pire 325 ms"), "{l}");
        let mut borne = MesureParImage::default();
        let n = (0..100).position(|_| borne.image(0.325_f32.min(DELTA_VIRTUEL_MAX_S)).is_some()).map(|i| i + 1);
        assert_eq!(n, Some(40), "le temps virtuel borne donnait 40 images en 10 s");
    }
}
