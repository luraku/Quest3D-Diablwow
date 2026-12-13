//! Modele du HUD natif du joueur 2 (TSK-991 etape 2). Deplace de `src/hud_joueur_2.rs` le
//! 2026-12-02 ; le binaire garde le montage `bevy_ui` et le systeme de mise a jour, et convertit ses
//! `PlayerStats` / `NameplateStats` en [`Caracteristiques`] (seul changement : le modele ne lit
//! plus ces types du binaire, il en recoit les six champs utiles).

use bevy::prelude::Color;
use quest3d_net::world::spell::ActionButton;

/// Nombre de boutons de barre du HUD natif.
pub const BOUTONS: usize = 6;

/// La cible du joueur 2 telle que le HUD l'affiche.
#[derive(Debug, Clone, PartialEq)]
pub struct CibleHud {
    pub nom: String,
    pub vie: Option<(u32, u32)>,
}

/// Un bouton de barre : libelle, recharge restante (s) et fraction restante (0 prete, 1 pleine).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoutonHud {
    pub libelle: String,
    pub restant: f32,
    pub fraction: f32,
}

/// Tout ce que le HUD du joueur 2 affiche.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModeleHud {
    pub nom: String,
    pub niveau: Option<u32>,
    pub vie: (u32, u32),
    /// `(valeur, max, type)` ; type 0 mana, 1 rage, 2 focalisation, 3 energie, 6 puissance runique.
    pub ressource: Option<(u32, u32, u8)>,
    pub cible: Option<CibleHud>,
    pub boutons: [BoutonHud; BOUTONS],
}

/// Les champs d'un `PlayerStats` ou d'un `NameplateStats` (binaire) que le HUD lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Caracteristiques {
    pub health: Option<u32>,
    pub max_health: Option<u32>,
    pub level: Option<u32>,
    pub power: Option<u32>,
    pub max_power: Option<u32>,
    pub power_type: Option<u8>,
}

/// Recharge restante d'un sort : `(restant, total)` en secondes.
pub type Recharge<'a> = &'a dyn Fn(u32) -> Option<(f32, f32)>;

/// Le modele du HUD. `stats` : caracteristiques propres du joueur 2 (champs prives fusionnes) ;
/// `avatar` : ce que le monde voit de son avatar (repli tant que `stats` est vide) ; `nom_du_sort`
/// pour les libelles ; `recharge` pour les recharges.
pub fn modele_du_hud(
    nom: &str,
    stats: &Caracteristiques,
    avatar: Option<&Caracteristiques>,
    cible: Option<CibleHud>,
    boutons: &[Option<ActionButton>; BOUTONS],
    nom_du_sort: &dyn Fn(u32) -> Option<String>,
    recharge: Recharge<'_>,
) -> ModeleHud {
    let vie = stats.health.or(avatar.and_then(|a| a.health)).unwrap_or(0);
    let vie_max = stats.max_health.or(avatar.and_then(|a| a.max_health)).unwrap_or(0);
    let niveau = stats.level.or(avatar.and_then(|a| a.level));
    let power_type = stats.power_type.or(avatar.and_then(|a| a.power_type)).unwrap_or(0);
    let ressource = match (stats.power.or(avatar.and_then(|a| a.power)), stats.max_power.or(avatar.and_then(|a| a.max_power))) {
        (Some(v), Some(m)) if m > 0 => Some((v.min(m), m, power_type)),
        _ => None,
    };
    let boutons = std::array::from_fn(|i| match boutons[i] {
        None => BoutonHud::default(),
        Some(ActionButton::Spell(id)) => {
            let libelle = nom_du_sort(id).map(|n| abreger(&n)).unwrap_or_else(|| format!("#{id}"));
            let (restant, fraction) = match recharge(id) {
                Some((r, t)) if r > 0.0 && t > 0.0 => (r, (r / t).clamp(0.0, 1.0)),
                _ => (0.0, 0.0),
            };
            BoutonHud { libelle, restant, fraction }
        }
        Some(ActionButton::Item(id)) => BoutonHud { libelle: format!("obj {id}"), ..Default::default() },
        Some(ActionButton::Macro(_)) => BoutonHud { libelle: "macro".into(), ..Default::default() },
    });
    ModeleHud { nom: nom.to_string(), niveau, vie: (vie.min(vie_max.max(vie)), vie_max), ressource, cible, boutons }
}

/// Un libelle court (douze caracteres au plus) pour un nom de sort.
pub fn abreger(nom: &str) -> String {
    let n: String = nom.chars().take(12).collect();
    if nom.chars().count() > 12 {
        format!("{}.", n.trim_end())
    } else {
        n
    }
}

/// Les six premiers emplacements de barre d'apres `SMSG_ACTION_BUTTONS` (emplacements 0 a 5).
pub fn six_premiers(boutons: &[(u8, ActionButton)]) -> [Option<ActionButton>; BOUTONS] {
    let mut six = [None; BOUTONS];
    for (slot, b) in boutons {
        if let Some(case) = six.get_mut(*slot as usize) {
            *case = Some(*b);
        }
    }
    six
}

/// Couleur de la barre de ressource selon son type.
pub fn couleur_de_ressource(genre: u8) -> Color {
    match genre {
        1 => Color::srgb(0.8, 0.1, 0.1),
        2 => Color::srgb(1.0, 0.5, 0.25),
        3 => Color::srgb(0.95, 0.85, 0.1),
        6 => Color::srgb(0.0, 0.82, 1.0),
        _ => Color::srgb(0.1, 0.3, 0.95),
    }
}

/// Pourcentage de remplissage d'une barre (0 a 100).
pub fn pourcentage(v: u32, max: u32) -> f32 {
    if max == 0 {
        0.0
    } else {
        (v as f32 / max as f32 * 100.0).clamp(0.0, 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sans_nom(_: u32) -> Option<String> {
        None
    }

    /// Memes assertions que `hud_joueur_2::tests::le_modele_du_hud_suit_les_stats_la_cible_et_les_recharges`
    /// (binaire, qui reste et passe par la conversion de `PlayerStats`).
    #[test]
    fn le_modele_du_hud_suit_les_caracteristiques_la_cible_et_les_recharges() {
        let stats = Caracteristiques { health: Some(80), max_health: Some(100), level: Some(7), power: Some(30), max_power: Some(120), power_type: Some(0) };
        let boutons = six_premiers(&[(0, ActionButton::Spell(133)), (2, ActionButton::Item(6948)), (5, ActionButton::Macro(1)), (40, ActionButton::Spell(1))]);
        assert_eq!(boutons[1], None);
        assert_eq!(boutons[0], Some(ActionButton::Spell(133)));
        let noms = |id: u32| (id == 133).then(|| "Boule de feu".to_string());
        let recharge = |id: u32| (id == 133).then_some((2.0, 8.0));
        let cible = Some(CibleHud { nom: "Kobold".into(), vie: Some((40, 80)) });
        let m = modele_du_hud("Deux", &stats, None, cible.clone(), &boutons, &noms, &recharge);
        assert_eq!((m.nom.as_str(), m.niveau, m.vie, m.ressource), ("Deux", Some(7), (80, 100), Some((30, 120, 0))));
        assert_eq!(m.cible, cible);
        assert_eq!(m.boutons[0], BoutonHud { libelle: "Boule de feu".into(), restant: 2.0, fraction: 0.25 });
        assert_eq!(m.boutons[2].libelle, "obj 6948");
        assert_eq!(m.boutons[5].libelle, "macro");
        assert_eq!(m.boutons[1], BoutonHud::default());
        let avatar = Caracteristiques { health: Some(55), max_health: Some(60), level: Some(3), ..Default::default() };
        let m = modele_du_hud("Deux", &Caracteristiques::default(), Some(&avatar), None, &[None; BOUTONS], &sans_nom, &|_| None);
        assert_eq!((m.vie, m.niveau, m.ressource, m.cible), ((55, 60), Some(3), None, None));
        assert_eq!(abreger("Eclair de givre ameliore"), "Eclair de gi.");
        assert_eq!(pourcentage(1, 0), 0.0);
    }
}
