//! Connexion du joueur 2 (TSK-991 etape 4 bis, decision 2 du 2026-12-02 : « etendre vite a
//! AzerothCore ») : erreurs lisibles dans sa moitie d'ecran, choix de son personnage, reconnexion.
//!
//! La session 2 suit le chemin de la session 1 (authentification SRP6 sur l'hote et le port de
//! l'ecran de connexion, royaume de la session 1, monde) : rien n'y est propre au serveur local.
//! Ce module donne, en fonctions pures, ce que le binaire (`src/sessions.rs`) affiche et decide :
//! - [`ErreurJoueur2`] : le refus ou la coupure, classe depuis les erreurs de `quest3d-net` (lues
//!   sans modifier le crate : codes de `AuthError`, textes de `WorldError`), et son texte ;
//! - [`choisir_le_personnage`] : un nom demande et absent est une erreur (plus de repli muet sur le
//!   premier personnage du compte, qui faisait jouer le mauvais personnage) ;
//! - [`action_du_joueur_2`] : apres une erreur, Start reconnecte, B rend la fenetre au joueur 1.
//!
//! Les textes affiches restent sans accents, comme le reste du HUD natif du joueur 2.

/// Pourquoi la session 2 n'est pas (ou plus) en jeu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErreurJoueur2 {
    /// Le meme compte que le joueur 1 : AzerothCore et le serveur local refusent un compte deux fois.
    MemeCompteQueLeJoueur1,
    /// Aucun mot de passe transmis (launcher relance sans le ressaisir : il n'est jamais enregistre).
    MotDePasseManquant,
    /// Refus du serveur d'authentification (`LOGON_CHALLENGE` / `LOGON_PROOF`, codes `WOW_FAIL_*`).
    Authentification(u8),
    /// Serveur injoignable ou connexion fermee avant l'entree en jeu.
    Injoignable(String),
    AucunRoyaume,
    /// Refus de la poignee de main du monde (`SMSG_AUTH_RESPONSE`, codes `AUTH_*`).
    SessionRefusee(u8),
    /// Refus de l'entree en jeu (`SMSG_CHARACTER_LOGIN_FAILED`, codes `CHAR_LOGIN_*`).
    EntreeRefusee(u8),
    AucunPersonnage,
    PersonnageAbsent { voulu: String, disponibles: Vec<String> },
    /// Perte de la connexion de la session 2 en jeu (le joueur 1 continue).
    Coupure(String),
    Autre(String),
}

/// `WOW_FAIL_ALREADY_ONLINE` (serveur d'authentification).
pub const WOW_FAIL_ALREADY_ONLINE: u8 = 0x06;
/// `AUTH_ALREADY_ONLINE` (`SMSG_AUTH_RESPONSE`).
pub const AUTH_ALREADY_ONLINE: u8 = 0x1D;
/// `CHAR_LOGIN_DUPLICATE_CHARACTER` (`SMSG_CHARACTER_LOGIN_FAILED`) : un personnage du compte est deja en jeu.
pub const CHAR_LOGIN_DUPLICATE_CHARACTER: u8 = 0x42;

impl ErreurJoueur2 {
    /// Le compte (ou un de ses personnages) est deja connecte : `ALREADY_ONLINE` sous ses trois formes.
    pub fn deja_en_ligne(&self) -> bool {
        matches!(
            self,
            ErreurJoueur2::Authentification(WOW_FAIL_ALREADY_ONLINE) | ErreurJoueur2::SessionRefusee(AUTH_ALREADY_ONLINE) | ErreurJoueur2::EntreeRefusee(CHAR_LOGIN_DUPLICATE_CHARACTER)
        )
    }

    /// Le texte montre au joueur 2 (sans l'invite de reconnexion).
    pub fn texte(&self) -> String {
        if self.deja_en_ligne() {
            return "Compte du joueur 2 deja connecte (ALREADY_ONLINE).\nDeux comptes differents sont obligatoires ; si la session\nprecedente vient de tomber, le serveur la garde quelques secondes.".into();
        }
        match self {
            ErreurJoueur2::MemeCompteQueLeJoueur1 => "Le joueur 2 utilise le meme compte que le joueur 1.\nDeux comptes differents sont obligatoires (launcher : Deux joueurs).".into(),
            ErreurJoueur2::MotDePasseManquant => "Mot de passe du joueur 2 absent.\nSaisissez-le dans le launcher (Deux joueurs) : il n'est jamais enregistre.".into(),
            ErreurJoueur2::Authentification(code) => format!("Connexion du joueur 2 refusee : {}.", motif_d_authentification(*code)),
            ErreurJoueur2::Injoignable(detail) => format!("Serveur injoignable pour le joueur 2.\n({detail})"),
            ErreurJoueur2::AucunRoyaume => "Aucun royaume annonce pour le compte du joueur 2.".into(),
            ErreurJoueur2::SessionRefusee(code) => format!("Monde refuse au joueur 2 : {}.", motif_de_session(*code)),
            ErreurJoueur2::EntreeRefusee(code) => format!("Entree en jeu du joueur 2 refusee : {}.", motif_d_entree(*code)),
            ErreurJoueur2::AucunPersonnage => "Aucun personnage sur le compte du joueur 2 pour ce royaume.\nCreez-en un (en vous connectant avec ce compte), puis relancez.".into(),
            ErreurJoueur2::PersonnageAbsent { voulu, disponibles } => {
                let liste = if disponibles.is_empty() { "aucun".to_string() } else { disponibles.join(", ") };
                format!("Personnage \"{voulu}\" absent du compte du joueur 2.\nPersonnages du compte : {liste}.")
            }
            ErreurJoueur2::Coupure(detail) => format!("Connexion du joueur 2 perdue.\n({detail})"),
            ErreurJoueur2::Autre(detail) => format!("Joueur 2 : {detail}"),
        }
    }

    /// Le texte de l'ecran du joueur 2 : l'erreur et ce qu'il peut faire.
    pub fn texte_avec_invite(&self) -> String {
        format!("{}\n\n{INVITE_DE_RECONNEXION}", self.texte())
    }
}

/// Ce que le joueur 2 peut faire apres une erreur (manette).
pub const INVITE_DE_RECONNEXION: &str = "Start : se reconnecter    B : rendre l'ecran au joueur 1";

fn motif_d_authentification(code: u8) -> String {
    match code {
        0x03 => "compte banni".into(),
        // AzerothCore rend 0x04 pour un mot de passe faux comme pour un compte inconnu.
        0x04 => "compte inconnu ou mot de passe incorrect".into(),
        0x05 => "mot de passe incorrect".into(),
        0x07 => "plus de temps de jeu".into(),
        0x08 => "base de donnees du serveur occupee".into(),
        0x09 => "version du client refusee".into(),
        0x0C => "compte suspendu".into(),
        c => format!("code 0x{c:02X}"),
    }
}

fn motif_de_session(code: u8) -> String {
    match code {
        0x0D => "echec de la session".into(),
        0x14 => "version du client refusee".into(),
        0x15 => "compte inconnu".into(),
        0x18 => "serveur en cours d'arret".into(),
        0x1C => "compte banni".into(),
        c => format!("code 0x{c:02X}"),
    }
}

fn motif_d_entree(code: u8) -> String {
    match code {
        0x44 => "personnage introuvable sur ce compte".into(),
        c => format!("code 0x{c:02X}"),
    }
}

/// Le code `0xNN` d'un texte d'erreur de `quest3d-net` (« ... (code 0x1D) »).
fn code_de(texte: &str) -> Option<u8> {
    let debut = texte.find("(code 0x")? + "(code 0x".len();
    let hex: String = texte[debut..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    u8::from_str_radix(&hex, 16).ok()
}

/// Une erreur d'authentification : `code` est celui de `AuthError::LogonChallengeFailed` ou
/// `LogonProofFailed` ; `None` pour une erreur de reseau ou de protocole (`texte` la decrit).
pub fn erreur_d_authentification(code: Option<u8>, texte: &str) -> ErreurJoueur2 {
    match code {
        Some(c) => ErreurJoueur2::Authentification(c),
        None => ErreurJoueur2::Injoignable(texte.to_string()),
    }
}

/// Une erreur de la connexion monde (`WorldEvent::ConnectFailed` / `Disconnected`, texte de
/// `WorldError` ou de la couche reseau). `en_jeu` : la session etait en jeu (coupure).
pub fn erreur_du_monde(texte: &str, en_jeu: bool) -> ErreurJoueur2 {
    if texte.contains("CMSG_AUTH_SESSION") {
        if let Some(c) = code_de(texte) {
            return ErreurJoueur2::SessionRefusee(c);
        }
    }
    if texte.contains("entrée en jeu refusée") || texte.contains("entree en jeu refusee") {
        if let Some(c) = code_de(texte) {
            return ErreurJoueur2::EntreeRefusee(c);
        }
    }
    if texte.contains("aucun personnage") {
        return ErreurJoueur2::AucunPersonnage;
    }
    if en_jeu {
        ErreurJoueur2::Coupure(texte.to_string())
    } else if texte.contains("réseau") || texte.contains("reseau") {
        ErreurJoueur2::Injoignable(texte.to_string())
    } else {
        ErreurJoueur2::Autre(texte.to_string())
    }
}

/// Le personnage du joueur 2 parmi ceux du compte : celui demande (sans casse), sinon le premier.
/// Un nom demande et absent est une erreur.
pub fn choisir_le_personnage(noms: &[&str], voulu: Option<&str>) -> Result<usize, ErreurJoueur2> {
    if noms.is_empty() {
        return Err(ErreurJoueur2::AucunPersonnage);
    }
    match voulu.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(0),
        Some(v) => noms.iter().position(|n| n.eq_ignore_ascii_case(v)).ok_or_else(|| ErreurJoueur2::PersonnageAbsent {
            voulu: v.to_string(),
            disponibles: noms.iter().map(|n| n.to_string()).collect(),
        }),
    }
}

/// Le joueur 2 a-t-il saisi le compte du joueur 1 ? (Refuse avant toute connexion.)
pub fn meme_compte(compte_1: &str, compte_2: &str) -> bool {
    let (a, b) = (compte_1.trim(), compte_2.trim());
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// Ce que demande le joueur 2 a la manette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionJoueur2 {
    Rien,
    /// Rouvrir la session 2 avec les memes identifiants.
    Reconnecter,
    /// Fermer la session 2 : le joueur 1 reprend toute la fenetre.
    Abandonner,
}

/// Apres une erreur seulement : Start reconnecte, B abandonne (Start l'emporte s'ils sont presses
/// a la meme image). En jeu ou pendant la connexion, ces boutons gardent leur role.
pub fn action_du_joueur_2(en_echec: bool, start: bool, retour: bool) -> ActionJoueur2 {
    match (en_echec, start, retour) {
        (false, _, _) => ActionJoueur2::Rien,
        (true, true, _) => ActionJoueur2::Reconnecter,
        (true, false, true) => ActionJoueur2::Abandonner,
        _ => ActionJoueur2::Rien,
    }
}

/// Le texte de l'ecran du joueur 2 pendant sa connexion.
pub fn texte_de_connexion(compte: &str, personnage: Option<&str>) -> String {
    match personnage.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => format!("Joueur 2 : connexion du compte {compte} ({p})..."),
        None => format!("Joueur 2 : connexion du compte {compte}..."),
    }
}

/// Le titre du HUD du joueur 2, latence de sa session comprise quand elle est connue.
pub fn titre_avec_latence(nom: &str, latence_ms: Option<u32>) -> String {
    match latence_ms {
        Some(ms) => format!("{nom} - {ms} ms"),
        None => nom.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les refus du serveur, tels que `quest3d-net` les rend, donnent un texte lisible ; les trois
    /// formes d'`ALREADY_ONLINE` sont reconnues.
    #[test]
    fn les_refus_se_classent_et_s_expliquent() {
        assert_eq!(erreur_d_authentification(Some(0x05), "LOGON_PROOF refusé (code 0x05)"), ErreurJoueur2::Authentification(5));
        assert!(ErreurJoueur2::Authentification(5).texte().contains("mot de passe incorrect"));
        assert!(ErreurJoueur2::Authentification(4).texte().contains("compte inconnu ou mot de passe incorrect"));
        assert!(matches!(erreur_d_authentification(None, "erreur réseau: refusé"), ErreurJoueur2::Injoignable(_)));
        assert_eq!(erreur_du_monde("CMSG_AUTH_SESSION refusé (code 0x1D)", false), ErreurJoueur2::SessionRefusee(0x1D));
        assert_eq!(erreur_du_monde("entrée en jeu refusée (code 0x42)", false), ErreurJoueur2::EntreeRefusee(0x42));
        assert_eq!(erreur_du_monde("aucun personnage sur ce compte pour ce royaume", false), ErreurJoueur2::AucunPersonnage);
        assert!(matches!(erreur_du_monde("erreur réseau : connexion refusée", false), ErreurJoueur2::Injoignable(_)));
        assert!(matches!(erreur_du_monde("erreur réseau : fin de flux", true), ErreurJoueur2::Coupure(_)));
        assert!(matches!(erreur_du_monde("opcode inattendu : 0x0001", false), ErreurJoueur2::Autre(_)));
        for e in [ErreurJoueur2::Authentification(WOW_FAIL_ALREADY_ONLINE), ErreurJoueur2::SessionRefusee(AUTH_ALREADY_ONLINE), ErreurJoueur2::EntreeRefusee(CHAR_LOGIN_DUPLICATE_CHARACTER)] {
            assert!(e.deja_en_ligne(), "{e:?}");
            assert!(e.texte().contains("ALREADY_ONLINE"), "{e:?}");
        }
        assert!(!ErreurJoueur2::EntreeRefusee(0x44).deja_en_ligne());
        assert!(ErreurJoueur2::EntreeRefusee(0x44).texte().contains("introuvable"));
        assert!(ErreurJoueur2::SessionRefusee(0x77).texte().contains("code 0x77"));
        assert!(ErreurJoueur2::Coupure("x".into()).texte_avec_invite().ends_with(INVITE_DE_RECONNEXION));
    }

    #[test]
    fn un_personnage_demande_et_absent_est_une_erreur() {
        let noms = ["Mage", "Guerrier"];
        assert_eq!(choisir_le_personnage(&noms, None), Ok(0));
        assert_eq!(choisir_le_personnage(&noms, Some("  ")), Ok(0));
        assert_eq!(choisir_le_personnage(&noms, Some("guerrier")), Ok(1));
        let e = choisir_le_personnage(&noms, Some("Pretre")).unwrap_err();
        assert_eq!(e, ErreurJoueur2::PersonnageAbsent { voulu: "Pretre".into(), disponibles: vec!["Mage".into(), "Guerrier".into()] });
        assert!(e.texte().contains("\"Pretre\" absent") && e.texte().contains("Mage, Guerrier"), "{}", e.texte());
        assert_eq!(choisir_le_personnage(&[], Some("Mage")), Err(ErreurJoueur2::AucunPersonnage));
    }

    #[test]
    fn apres_une_erreur_start_reconnecte_et_b_rend_l_ecran() {
        assert_eq!(action_du_joueur_2(false, true, true), ActionJoueur2::Rien, "en jeu : les boutons gardent leur role");
        assert_eq!(action_du_joueur_2(true, true, false), ActionJoueur2::Reconnecter);
        assert_eq!(action_du_joueur_2(true, false, true), ActionJoueur2::Abandonner);
        assert_eq!(action_du_joueur_2(true, true, true), ActionJoueur2::Reconnecter);
        assert_eq!(action_du_joueur_2(true, false, false), ActionJoueur2::Rien);
        assert!(meme_compte("Un", " un ") && !meme_compte("un", "deux") && !meme_compte("", ""));
        assert_eq!(texte_de_connexion("deux", Some("Mage")), "Joueur 2 : connexion du compte deux (Mage)...");
        assert_eq!(texte_de_connexion("deux", None), "Joueur 2 : connexion du compte deux...");
        assert_eq!(titre_avec_latence("Mage (5)", Some(42)), "Mage (5) - 42 ms");
        assert_eq!(titre_avec_latence("Mage", None), "Mage");
    }
}
