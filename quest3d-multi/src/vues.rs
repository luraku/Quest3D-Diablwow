//! Partage de la fenetre entre les deux joueurs et vue du joueur 2 (TSK-991 etapes 1 et 4).
//! Deplace de `src/ecran_partage.rs` le 2026-12-02, sans changement.

use bevy::math::UVec2;

use crate::routage::meme_carte;

/// TSK-991 etape 1 : ordre de la camera 3D du joueur 2. Les autres cameras d'ordre negatif visent
/// des images (minicarte, portraits, reflet), pas la fenetre.
///
/// TSK-991 (essai du 2026-12-03, vue du joueur 2 bleu uni) : **apres** la camera 3D du joueur 1 (0),
/// son interface (`GuiCamera`, 1) et le voile de cinematique (2), **avant** la camera d'interface du
/// joueur 2 (`interface::joueur_2::ORDRE_CAMERA_INTERFACE_2`, 4). Bevy 0.20 (`prepare_view_targets`)
/// donne a toutes les cameras d'une meme fenetre (meme cible, memes usages, format et MSAA) la meme
/// texture principale ; chaque camera qui efface (`ClearColorConfig::Default`) l'efface **en entier**
/// a sa premiere passe, viewport ou non. A l'ordre -1, la camera 2 dessinait sa moitie, puis la camera
/// 1 effacait toute la texture (couleur du ciel, `sky::SKY_COLOR`) ; la camera d'interface du joueur 2,
/// sans effacement, composait ensuite son interface sur ce fond et recopiait la moitie droite a
/// l'ecran par-dessus l'image de la camera 2 : ne restaient que l'interface et les plaques. Voir
/// [`composer_la_fenetre`].
pub const ORDRE_CAMERA_2: isize = 3;

/// Une camera qui dessine dans la fenetre, pour [`composer_la_fenetre`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraDeLaFenetre {
    pub nom: &'static str,
    pub ordre: isize,
    /// Moitie de la fenetre (0 gauche, 1 droite), `None` : toute la fenetre.
    pub moitie: Option<u8>,
    /// Efface la texture principale a sa premiere passe (`ClearColorConfig` autre que `None`).
    pub efface: bool,
}

/// Ce que chaque moitie de la fenetre montre a la fin de l'image (noms des cameras dont le dessin
/// arrive a l'ecran, dans l'ordre), selon le modele de composition de Bevy 0.20 : une texture
/// principale partagee par les cameras de la fenetre ; chaque camera, par ordre croissant, l'efface
/// en entier si elle efface, dessine dans son viewport, puis recopie son viewport de la texture vers
/// l'ecran (`upscaling`, sans melange : la recopie remplace).
pub fn composer_la_fenetre(cameras: &[CameraDeLaFenetre]) -> [Vec<&'static str>; 2] {
    let mut triees = cameras.to_vec();
    triees.sort_by_key(|c| c.ordre);
    let mut texture: [Vec<&'static str>; 2] = [Vec::new(), Vec::new()];
    let mut ecran: [Vec<&'static str>; 2] = [Vec::new(), Vec::new()];
    for c in triees {
        if c.efface {
            texture = [Vec::new(), Vec::new()];
        }
        let moities: &[usize] = match c.moitie {
            Some(0) => &[0],
            Some(_) => &[1],
            None => &[0, 1],
        };
        for &m in moities {
            texture[m].push(c.nom);
            ecran[m] = texture[m].clone();
        }
    }
    ecran
}

/// Le viewport de la moitie `moitie` (0 gauche, 1 droite) d'une fenetre de `taille` pixels.
pub fn viewport_de(moitie: u8, taille: UVec2) -> (UVec2, UVec2) {
    let gauche = taille.x / 2;
    if moitie == 0 {
        (UVec2::ZERO, UVec2::new(gauche.max(1), taille.y.max(1)))
    } else {
        (UVec2::new(gauche, 0), UVec2::new((taille.x - gauche).max(1), taille.y.max(1)))
    }
}

/// Le format de la moitie gauche d'une fenetre de `taille` pixels.
pub fn format_de_la_moitie(taille: UVec2) -> f32 {
    let (_, t) = viewport_de(0, taille);
    t.x as f32 / t.y.max(1) as f32
}

/// TSK-991 etape 4 : ce que montre la vue du joueur 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VueJoueur2 {
    /// Meme carte que le joueur 1, avatar dans la scene : le jeu.
    Jeu,
    /// Une autre carte que la scene ne montre pas (carte 2 non chargee : ecran partage sans
    /// donnees pour cette carte). Etape 4 ter : une autre carte chargee donne `Jeu`.
    AutreCarte(u32),
    /// Meme carte mais avatar pas encore dans la scene (entree en jeu, transfert).
    SansAvatar,
    /// TSK-991 etape 4 bis : session 2 en cours de connexion (texte de `connexion::texte_de_connexion`).
    Connexion(String),
    /// TSK-991 etape 4 bis : session 2 refusee ou coupee ; le texte explique et invite a se
    /// reconnecter (`connexion::ErreurJoueur2::texte_avec_invite`). Le joueur 1 continue.
    Erreur(String),
}

/// La vue du joueur 2 d'apres les cartes des deux sessions et la presence de son avatar.
/// `carte_2_chargee` (etape 4 ter) : la carte du joueur 2 est chargee a cote de celle du joueur 1
/// (`cartes`) ; sur une autre carte, il joue alors comme sur la meme.
pub fn etat_de_la_vue_2(carte_1: Option<u32>, carte_2: Option<u32>, avatar: bool, carte_2_chargee: bool) -> VueJoueur2 {
    match carte_2 {
        Some(c2) if !meme_carte(carte_1, Some(c2)) && !carte_2_chargee => VueJoueur2::AutreCarte(c2),
        _ if !avatar => VueJoueur2::SansAvatar,
        _ => VueJoueur2::Jeu,
    }
}

/// Le texte de l'ecran d'attente (vide en jeu).
pub fn texte_d_attente(vue: VueJoueur2) -> String {
    match vue {
        VueJoueur2::Jeu => String::new(),
        VueJoueur2::AutreCarte(c) => format!(
            "Joueur 2 sur une autre carte (carte {c}).\nL'ecran partage ne montre qu'une carte a la fois :\nrejoignez le joueur 1 (pierre de foyer, portail, vol)\nou attendez qu'il vous rejoigne."
        ),
        VueJoueur2::SansAvatar => "Joueur 2 : en attente de son personnage...".into(),
        VueJoueur2::Connexion(t) | VueJoueur2::Erreur(t) => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deplace de `src/ecran_partage.rs` (meme nom, memes assertions).
    #[test]
    fn les_deux_viewports_se_partagent_la_fenetre_sans_se_recouvrir() {
        let (p1, t1) = viewport_de(0, UVec2::new(1920, 1080));
        let (p2, t2) = viewport_de(1, UVec2::new(1920, 1080));
        assert_eq!((p1, t1), (UVec2::ZERO, UVec2::new(960, 1080)));
        assert_eq!((p2, t2), (UVec2::new(960, 0), UVec2::new(960, 1080)));
        let (p2, t2) = viewport_de(1, UVec2::new(1921, 1080));
        assert_eq!((p2.x, t2.x), (960, 961));
    }

    fn fenetre(ordre_camera_2: isize) -> [Vec<&'static str>; 2] {
        composer_la_fenetre(&[
            CameraDeLaFenetre { nom: "monde 1", ordre: 0, moitie: Some(0), efface: true },
            CameraDeLaFenetre { nom: "interface 1", ordre: 1, moitie: Some(0), efface: false },
            CameraDeLaFenetre { nom: "monde 2", ordre: ordre_camera_2, moitie: Some(1), efface: true },
            CameraDeLaFenetre { nom: "interface 2", ordre: crate::interface::joueur_2::ORDRE_CAMERA_INTERFACE_2, moitie: Some(1), efface: false },
        ])
    }

    /// TSK-991 (essai du 2026-12-03) : a l'ordre -1, la moitie droite ne montrait que l'interface du
    /// joueur 2 sur le fond efface par la camera 1 (bleu uni) ; a `ORDRE_CAMERA_2`, son monde dessous.
    #[test]
    fn tsk991_la_moitie_droite_montre_le_monde_du_joueur_2_sous_son_interface() {
        assert_eq!(fenetre(-1)[1], vec!["interface 2"], "defaut reproduit : le monde 2 efface par la camera 1");
        let ecran = fenetre(ORDRE_CAMERA_2);
        assert_eq!(ecran[1], vec!["monde 2", "interface 2"]);
        assert_eq!(ecran[0], vec!["monde 1", "interface 1"], "la moitie du joueur 1 ne change pas");
        // Voile de cinematique du joueur 1 (ordre 2, toute la fenetre, sans effacement) : la moitie
        // droite reste celle du joueur 2.
        let avec_voile = composer_la_fenetre(&[
            CameraDeLaFenetre { nom: "monde 1", ordre: 0, moitie: Some(0), efface: true },
            CameraDeLaFenetre { nom: "interface 1", ordre: 1, moitie: Some(0), efface: false },
            CameraDeLaFenetre { nom: "voile", ordre: 2, moitie: None, efface: false },
            CameraDeLaFenetre { nom: "monde 2", ordre: ORDRE_CAMERA_2, moitie: Some(1), efface: true },
            CameraDeLaFenetre { nom: "interface 2", ordre: crate::interface::joueur_2::ORDRE_CAMERA_INTERFACE_2, moitie: Some(1), efface: false },
        ]);
        assert_eq!(avec_voile[1], vec!["monde 2", "interface 2"]);
        assert_eq!(avec_voile[0], vec!["monde 1", "interface 1", "voile"]);
        // Ordres distincts de ceux des autres cameras de la fenetre (0, 1, 2 et 4).
        assert!(![0, 1, 2, crate::interface::joueur_2::ORDRE_CAMERA_INTERFACE_2].contains(&ORDRE_CAMERA_2));
    }

    #[test]
    fn la_vue_2_suit_les_cartes_et_l_avatar() {
        assert_eq!(etat_de_la_vue_2(Some(0), Some(0), true, false), VueJoueur2::Jeu);
        assert_eq!(etat_de_la_vue_2(Some(0), Some(1), true, false), VueJoueur2::AutreCarte(1));
        assert_eq!(etat_de_la_vue_2(Some(0), Some(0), false, false), VueJoueur2::SansAvatar);
        assert_eq!(etat_de_la_vue_2(None, Some(4), true, false), VueJoueur2::Jeu, "carte principale inconnue : comme avant");
        // TSK-991 etape 4 ter : la carte du joueur 2 chargee, plus d'ecran d'attente.
        assert_eq!(etat_de_la_vue_2(Some(0), Some(1), true, true), VueJoueur2::Jeu);
        assert_eq!(etat_de_la_vue_2(Some(0), Some(1), false, true), VueJoueur2::SansAvatar);
        assert!(texte_d_attente(VueJoueur2::AutreCarte(1)).contains("autre carte (carte 1)"));
        assert!(texte_d_attente(VueJoueur2::Jeu).is_empty());
        assert_eq!(format_de_la_moitie(UVec2::new(1920, 1080)), 960.0 / 1080.0);
        // TSK-991 etape 4 bis : connexion et erreur montrent leur texte tel quel.
        assert_eq!(texte_d_attente(VueJoueur2::Erreur("refus".into())), "refus");
        assert_eq!(texte_d_attente(VueJoueur2::Connexion("connexion".into())), "connexion");
    }
}
