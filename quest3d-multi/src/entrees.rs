//! Entrees du joueur 2 a la manette (TSK-991, etape 1). Deplace de `src/ecran_partage.rs` le
//! 2026-12-02, sans changement. Etape 8 : boutons de sa barre d'action ([`emplacement_du_bouton`])
//! et cycle de sa cible ([`cible_suivante`]).

use bevy::input::gamepad::GamepadButton;
use bevy::math::{Vec2, Vec3};
use quest3d_net::world::opcodes;

/// Le deplacement horizontal (scene) demande par le stick, relatif au lacet de la camera ;
/// `None` sous la zone morte.
pub fn deplacement_du_stick(stick: Vec2, zone_morte: f32, yaw: f32) -> Option<Vec3> {
    if stick.length() < zone_morte {
        return None;
    }
    let stick = stick.clamp_length_max(1.0);
    // Avant de la camera dans le plan : (-sin yaw, 0, -cos yaw) ; droite : (cos yaw, 0, -sin yaw).
    let avant = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
    let droite = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
    Some(avant * stick.y + droite * stick.x)
}

/// L'opcode de transition a envoyer quand l'etat de marche change ; `None` sans changement.
pub fn transition(en_marche_avant: bool, en_marche: bool) -> Option<u16> {
    match (en_marche_avant, en_marche) {
        (false, true) => Some(opcodes::MSG_MOVE_START_FORWARD),
        (true, false) => Some(opcodes::MSG_MOVE_STOP),
        _ => None,
    }
}

/// TSK-991 etape 1 : quelles manettes vibrent quand le joueur `joueur` (0 ou 1) perd de la vie.
/// A un joueur : toutes (comportement d'avant). En ecran partage : la premiere manette est au
/// joueur 2, le joueur 1 joue au clavier et a la souris : seule la manette du joueur touche vibre.
pub fn manettes_a_faire_vibrer<T: Copy>(partage: bool, joueur: u8, manettes: &[T]) -> Vec<T> {
    match (partage, joueur) {
        (false, _) => manettes.to_vec(),
        (true, 1) => manettes.first().copied().into_iter().collect(),
        _ => Vec::new(),
    }
}

/// TSK-991 etape 10 : la manette choisie pour le joueur 2 (`QUEST3D_MANETTE_JOUEUR2`, launcher
/// « Deux joueurs ») : numero a partir de 1 dans l'ordre des manettes branchees ; vide, `0` ou
/// illisible : la premiere (comportement d'avant).
pub fn numero_de_manette(valeur: Option<&str>) -> Option<usize> {
    valeur?.trim().parse::<usize>().ok().filter(|n| *n >= 1).map(|n| n - 1)
}

/// La manette du joueur 2 parmi les manettes branchees : celle choisie si elle est la, sinon la
/// premiere (une manette debranchee ne laisse pas le joueur 2 sans commande).
pub fn manette_du_joueur_2<T: Copy>(manettes: &[T], choisie: Option<usize>) -> Option<T> {
    choisie.and_then(|i| manettes.get(i).copied()).or_else(|| manettes.first().copied())
}

/// TSK-991 etape 8 : les boutons de la manette du joueur 2 qui frappent sa barre d'action, avec les
/// correspondances de la manette du joueur 1 (`src/manette.rs`, `actions_de`) : croix haut, droite,
/// bas, gauche = emplacements 1 a 4 (7 a 10 gachette gauche tenue), RB = 5, RT = 6.
pub const BOUTONS_DE_BARRE: [GamepadButton; 6] =
    [GamepadButton::DPadUp, GamepadButton::DPadRight, GamepadButton::DPadDown, GamepadButton::DPadLeft, GamepadButton::RightTrigger, GamepadButton::RightTrigger2];

/// L'emplacement de barre (1 a 10, `UseAction` de la VM 2) d'un bouton ; `modificateur` : gachette
/// gauche tenue.
pub fn emplacement_du_bouton(bouton: GamepadButton, modificateur: bool) -> Option<u32> {
    let decalage = if modificateur { 6 } else { 0 };
    match bouton {
        GamepadButton::DPadUp => Some(1 + decalage),
        GamepadButton::DPadRight => Some(2 + decalage),
        GamepadButton::DPadDown => Some(3 + decalage),
        GamepadButton::DPadLeft => Some(4 + decalage),
        GamepadButton::RightTrigger => Some(5),
        GamepadButton::RightTrigger2 => Some(6),
        _ => None,
    }
}

/// Les emplacements frappes a cette image (boutons appuyes a cette image), en masque (bit n-1 pour
/// l'emplacement n).
pub fn masque_des_emplacements(appuye: impl Fn(GamepadButton) -> bool, modificateur: bool) -> u16 {
    BOUTONS_DE_BARRE
        .iter()
        .filter(|b| appuye(**b))
        .filter_map(|b| emplacement_du_bouton(*b, modificateur))
        .fold(0, |m, n| m | (1 << (n - 1)))
}

/// Les emplacements d'un masque, dans l'ordre.
pub fn emplacements_du_masque(masque: u16) -> Vec<u32> {
    (1..=16u32).filter(|n| masque & (1 << (n - 1)) != 0).collect()
}

/// Une cible possible du joueur 2 : distance a son avatar et ecart (radians) a l'axe de sa camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidat {
    pub guid: u64,
    pub distance: f32,
    pub ecart: f32,
}

/// Portee du cycle de cible (yards), comme la touche Tab du client.
pub const PORTEE_DU_CYCLE: f32 = 40.0;
/// Demi-angle du cone de la camera 2 ou les cibles sont cherchees (60 degres de part et d'autre).
pub const DEMI_CONE_DU_CYCLE: f32 = std::f32::consts::FRAC_PI_3;

/// TSK-991 etape 8 (conception § 2.5) : la cible suivante (`sens` >= 0) ou precedente (`sens` < 0)
/// du joueur 2 parmi les candidats dans la portee et le cone, du plus proche au plus loin (guid pour
/// departager) ; apres la derniere, la premiere. Sans cible actuelle (ou hors de la liste) : la plus
/// proche (suivante) ou la plus lointaine (precedente). `None` si personne.
pub fn cible_suivante(candidats: &[Candidat], actuelle: Option<u64>, sens: i8, portee: f32, demi_cone: f32) -> Option<u64> {
    let mut v: Vec<&Candidat> = candidats.iter().filter(|c| c.distance <= portee && c.ecart.abs() <= demi_cone).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.guid.cmp(&b.guid)));
    let n = v.len();
    let i = match actuelle.and_then(|g| v.iter().position(|c| c.guid == g)) {
        Some(i) if sens < 0 => (i + n - 1) % n,
        Some(i) => (i + 1) % n,
        None if sens < 0 => n - 1,
        None => 0,
    };
    Some(v[i].guid)
}

/// Ecart (radians, 0 a pi) entre l'axe horizontal de la camera de lacet `yaw` (meme repere que
/// [`deplacement_du_stick`] : avant = (-sin yaw, 0, -cos yaw)) et la direction `depuis` -> `vers`.
/// Une cible confondue avec l'avatar est dans l'axe.
pub fn ecart_a_la_camera(yaw: f32, depuis: Vec3, vers: Vec3) -> f32 {
    let d = Vec2::new(vers.x - depuis.x, vers.z - depuis.z);
    if d.length_squared() < 1e-6 {
        return 0.0;
    }
    let avant = Vec2::new(-yaw.sin(), -yaw.cos());
    avant.dot(d.normalize()).clamp(-1.0, 1.0).acos()
}

/// TSK-991 etape 9 : distance (yards) au-dela de laquelle un deplacement interrompt une incantation,
/// celle du joueur 1 (`spell_mechanics::update_player_casting_system`, TSK-781).
pub const SEUIL_D_INTERRUPTION: f32 = 0.35;

/// TSK-991 etape 9 : l'incantation du joueur 2 est-elle interrompue par son deplacement ? Meme regle
/// que pour le joueur 1 : incantation en cours, interruptible au mouvement, avatar a plus de
/// [`SEUIL_D_INTERRUPTION`] de sa position de depart.
pub fn incantation_interrompue(en_cours: bool, interruptible: bool, depart: Vec3, actuel: Vec3) -> bool {
    en_cours && interruptible && (actuel - depart).length() > SEUIL_D_INTERRUPTION
}

/// TSK-991 decision 22 : ce que Y (interagir) du joueur 2 envoie par sa session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    /// Cadavre : `CMSG_LOOT` (la fenetre de butin de sa VM s'ouvre a la reponse).
    Butin,
    /// Objet du monde (coffre, noeud, boite) : `CMSG_GAMEOBJ_USE`.
    Objet,
    /// PNJ : `CMSG_GOSSIP_HELLO` (dialogue ou quete de sa VM a la reponse).
    Dialogue,
}

/// Une entite proche de l'avatar 2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CandidatDInteraction {
    pub guid: u64,
    pub distance: f32,
    /// Mort ou marque pillable (la scene est commune : le droit de pillage vu est peut-etre celui du
    /// joueur 1 ; le serveur juge celui du joueur 2).
    pub cadavre: bool,
}

/// Portees de l'interaction, celles du joueur 1 (`gossip_ui::INTERACT_DISTANCE`, butin a 3,5).
pub const PORTEE_D_INTERACTION: f32 = 12.0;
pub const PORTEE_DU_BUTIN: f32 = 3.5;

/// Un joueur (guid haut nul) n'est jamais une cible d'interaction, comme chez le joueur 1.
fn interagissable(guid: u64) -> bool {
    guid >> 48 != 0
}

/// TSK-991 decision 22 : l'entite visee par Y du joueur 2 et ce qu'elle recoit, dans l'ordre de
/// `gossip_ui::interact_system` du joueur 1 : sa cible si elle est a portee (+4), sinon le cadavre
/// le plus proche a portee de butin, sinon l'entite la plus proche a portee d'interaction.
pub fn interaction_du_joueur_2(candidats: &[CandidatDInteraction], cible: Option<u64>) -> Option<(u64, Interaction)> {
    let plus_proche = |filtre: &dyn Fn(&CandidatDInteraction) -> bool| candidats.iter().filter(|c| interagissable(c.guid) && filtre(c)).min_by(|a, b| a.distance.total_cmp(&b.distance)).copied();
    let choisi = cible
        .and_then(|g| candidats.iter().find(|c| c.guid == g && interagissable(g) && c.distance <= PORTEE_D_INTERACTION + 4.0).copied())
        .or_else(|| plus_proche(&|c| c.cadavre && c.distance <= PORTEE_DU_BUTIN))
        .or_else(|| plus_proche(&|c| c.distance <= PORTEE_D_INTERACTION))?;
    let genre = if choisi.guid >> 48 == 0xF110 {
        Interaction::Objet
    } else if choisi.cadavre {
        Interaction::Butin
    } else {
        Interaction::Dialogue
    };
    Some((choisi.guid, genre))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deplace de `src/ecran_partage.rs` (meme nom, memes assertions).
    #[test]
    fn le_stick_deplace_relativement_a_la_camera_et_les_transitions_suivent() {
        assert!(deplacement_du_stick(Vec2::new(0.1, 0.1), 0.2, 0.0).is_none());
        let avant = deplacement_du_stick(Vec2::new(0.0, 1.0), 0.2, 0.0).unwrap();
        assert!((avant - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
        let droite = deplacement_du_stick(Vec2::new(1.0, 0.0), 0.2, 0.0).unwrap();
        assert!((droite - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5);
        let tourne = deplacement_du_stick(Vec2::new(0.0, 1.0), 0.2, std::f32::consts::FRAC_PI_2).unwrap();
        assert!((tourne - Vec3::new(-1.0, 0.0, 0.0)).length() < 1e-5);
        assert_eq!(transition(false, true), Some(opcodes::MSG_MOVE_START_FORWARD));
        assert_eq!(transition(true, false), Some(opcodes::MSG_MOVE_STOP));
        assert_eq!(transition(true, true), None);
    }

    /// La partie pure de `ecran_partage::tests::seule_la_manette_du_joueur_touche_vibre` (le test du
    /// binaire reste, il couvre aussi `manette::vibration_pour`).
    #[test]
    fn seule_la_manette_du_joueur_2_vibre_en_ecran_partage() {
        let manettes = [10, 11];
        assert_eq!(manettes_a_faire_vibrer(false, 0, &manettes), vec![10, 11], "a un joueur : toutes, comme avant");
        assert_eq!(manettes_a_faire_vibrer(true, 1, &manettes), vec![10], "joueur 2 : la premiere manette");
        assert!(manettes_a_faire_vibrer(true, 0, &manettes).is_empty(), "joueur 1 au clavier");
        assert!(manettes_a_faire_vibrer::<u8>(true, 1, &[]).is_empty());
    }

    /// TSK-991 etape 10 : la manette choisie au launcher, sinon la premiere.
    #[test]
    fn la_manette_du_joueur_2_est_celle_choisie_sinon_la_premiere() {
        assert_eq!(numero_de_manette(None), None);
        assert_eq!(numero_de_manette(Some("")), None);
        assert_eq!(numero_de_manette(Some("0")), None);
        assert_eq!(numero_de_manette(Some("x")), None);
        assert_eq!(numero_de_manette(Some(" 2 ")), Some(1));
        let manettes = [10, 11, 12];
        assert_eq!(manette_du_joueur_2(&manettes, None), Some(10));
        assert_eq!(manette_du_joueur_2(&manettes, Some(1)), Some(11));
        assert_eq!(manette_du_joueur_2(&manettes, Some(7)), Some(10), "absente : la premiere");
        assert_eq!(manette_du_joueur_2::<u8>(&[], Some(0)), None);
    }
    /// TSK-991 etape 8 : boutons -> emplacements de la barre du joueur 2 (memes correspondances que
    /// la manette du joueur 1 ; le test du binaire les compare a `actions_de`).
    #[test]
    fn tsk991_8_les_boutons_frappent_les_emplacements_de_la_barre() {
        assert_eq!(emplacement_du_bouton(GamepadButton::DPadUp, false), Some(1));
        assert_eq!(emplacement_du_bouton(GamepadButton::DPadLeft, false), Some(4));
        assert_eq!(emplacement_du_bouton(GamepadButton::DPadUp, true), Some(7));
        assert_eq!(emplacement_du_bouton(GamepadButton::DPadLeft, true), Some(10));
        assert_eq!(emplacement_du_bouton(GamepadButton::RightTrigger, true), Some(5), "RB ignore la gachette gauche");
        assert_eq!(emplacement_du_bouton(GamepadButton::RightTrigger2, false), Some(6));
        for autre in [GamepadButton::South, GamepadButton::East, GamepadButton::West, GamepadButton::North, GamepadButton::Start, GamepadButton::LeftTrigger2] {
            assert_eq!(emplacement_du_bouton(autre, false), None, "{autre:?}");
        }
        let m = masque_des_emplacements(|b| matches!(b, GamepadButton::DPadRight | GamepadButton::RightTrigger2), false);
        assert_eq!(emplacements_du_masque(m), vec![2, 6]);
        let m = masque_des_emplacements(|b| b == GamepadButton::DPadDown, true);
        assert_eq!(emplacements_du_masque(m), vec![9]);
        assert!(emplacements_du_masque(masque_des_emplacements(|_| false, false)).is_empty());
    }

    /// TSK-991 etape 8 (conception § 2.5) : cycle de cible, du plus proche au plus loin, dans la
    /// portee et le cone ; retour au debut ; sens inverse.
    #[test]
    fn tsk991_8_le_cycle_de_cible_va_du_plus_proche_au_plus_loin() {
        let c = |guid, distance, ecart| Candidat { guid, distance, ecart };
        let cands = [c(30, 20.0, 0.1), c(10, 5.0, 0.5), c(20, 12.0, -0.9), c(40, 50.0, 0.0), c(50, 8.0, 2.0), c(60, 12.0, 0.2)];
        let suivante = |a| cible_suivante(&cands, a, 1, PORTEE_DU_CYCLE, DEMI_CONE_DU_CYCLE);
        assert_eq!(suivante(None), Some(10), "sans cible : la plus proche");
        assert_eq!(suivante(Some(10)), Some(20));
        assert_eq!(suivante(Some(20)), Some(60), "egalite de distance : guid");
        assert_eq!(suivante(Some(60)), Some(30));
        assert_eq!(suivante(Some(30)), Some(10), "apres la derniere, la premiere");
        assert_eq!(suivante(Some(40)), Some(10), "hors portee : comme sans cible");
        assert_eq!(suivante(Some(50)), Some(10), "derriere la camera : comme sans cible");
        let precedente = |a| cible_suivante(&cands, a, -1, PORTEE_DU_CYCLE, DEMI_CONE_DU_CYCLE);
        assert_eq!(precedente(None), Some(30));
        assert_eq!(precedente(Some(10)), Some(30));
        assert_eq!(precedente(Some(30)), Some(60));
        assert_eq!(cible_suivante(&[], None, 1, PORTEE_DU_CYCLE, DEMI_CONE_DU_CYCLE), None);
        assert_eq!(cible_suivante(&[c(1, 41.0, 0.0)], None, 1, PORTEE_DU_CYCLE, DEMI_CONE_DU_CYCLE), None);
        assert_eq!(cible_suivante(&[c(1, 3.0, 0.0)], Some(1), 1, PORTEE_DU_CYCLE, DEMI_CONE_DU_CYCLE), Some(1), "seule : elle reste");
    }

    #[test]
    fn tsk991_8_l_ecart_a_la_camera_suit_son_lacet() {
        let o = Vec3::ZERO;
        assert!(ecart_a_la_camera(0.0, o, Vec3::new(0.0, 0.0, -10.0)) < 1e-5, "lacet 0 : avant = -z");
        assert!((ecart_a_la_camera(0.0, o, Vec3::new(0.0, 0.0, 10.0)) - std::f32::consts::PI).abs() < 1e-4, "derriere");
        assert!((ecart_a_la_camera(0.0, o, Vec3::new(10.0, 5.0, 0.0)) - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "a droite, hauteur ignoree");
        assert!(ecart_a_la_camera(std::f32::consts::FRAC_PI_2, o, Vec3::new(-10.0, 0.0, 0.0)) < 1e-5, "lacet pi/2 : avant = -x");
        assert_eq!(ecart_a_la_camera(1.0, o, o), 0.0);
    }

    /// TSK-991 etape 9 : l'incantation du joueur 2 s'interrompt comme celle du joueur 1.
    #[test]
    fn tsk991_9_l_incantation_s_interrompt_au_deplacement() {
        let depart = Vec3::new(10.0, 2.0, -4.0);
        assert!(!incantation_interrompue(true, true, depart, depart), "immobile");
        assert!(!incantation_interrompue(true, true, depart, depart + Vec3::new(0.3, 0.0, 0.0)), "sous le seuil");
        assert!(incantation_interrompue(true, true, depart, depart + Vec3::new(0.0, 0.0, 0.5)));
        assert!(!incantation_interrompue(true, false, depart, depart + Vec3::X * 5.0), "non interruptible (canalisation)");
        assert!(!incantation_interrompue(false, true, depart, depart + Vec3::X * 5.0), "pas d'incantation");
    }

    /// TSK-991 decision 22 : Y du joueur 2 vise sa cible a portee, sinon un cadavre tout proche, sinon
    /// l'entite la plus proche ; jamais un joueur ; objet du monde, cadavre ou PNJ selon le cas.
    #[test]
    fn tsk991_22_y_interagit_avec_l_entite_la_plus_pertinente() {
        let c = |guid: u64, distance: f32, cadavre: bool| CandidatDInteraction { guid, distance, cadavre };
        let pnj = 0xF130_0000_0000_0010;
        let cadavre = 0xF130_0000_0000_0020;
        let coffre = 0xF110_0000_0000_0030;
        let joueur = 0x0000_0000_0000_0005;
        assert_eq!(interaction_du_joueur_2(&[], None), None);
        assert_eq!(interaction_du_joueur_2(&[c(joueur, 1.0, false)], Some(joueur)), None, "jamais un joueur");
        let tous = [c(pnj, 2.0, false), c(cadavre, 3.0, true), c(coffre, 6.0, false), c(joueur, 0.5, false)];
        assert_eq!(interaction_du_joueur_2(&tous, None), Some((cadavre, Interaction::Butin)), "cadavre a portee de butin d'abord");
        assert_eq!(interaction_du_joueur_2(&tous, Some(coffre)), Some((coffre, Interaction::Objet)), "la cible a portee d'abord");
        assert_eq!(interaction_du_joueur_2(&[c(pnj, 2.0, false), c(cadavre, 5.0, true)], None), Some((pnj, Interaction::Dialogue)), "cadavre trop loin pour le butin");
        assert_eq!(interaction_du_joueur_2(&[c(pnj, 13.0, false)], None), None, "hors de portee");
        assert_eq!(interaction_du_joueur_2(&[c(pnj, 15.0, false)], Some(pnj)), Some((pnj, Interaction::Dialogue)), "cible : portee + 4");
    }
}
