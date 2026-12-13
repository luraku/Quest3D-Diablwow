//! TSK-988 : la table des reglages du launcher, rangee par categorie.
//!
//! Chaque reglage sait ou il vit : CVar Quest3D (`quest3d/cvars.json`, relue par le client au
//! lancement), variable d'environnement du processus du client, option de ligne de commande,
//! `connection.json` (ecran de connexion), fichier `WTF/*`, ou parametre du serveur local.
//! Les 68 CVars reprennent `src/options_quest3d.rs` du client : un test verifie que la liste y
//! est complete, pour qu'une CVar ajoutee d'un cote apparaisse de l'autre.

/// Les onglets du launcher, dans l'ordre d'affichage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Categorie {
    CompteEtServeur,
    /// TSK-991 etape 10 : ecran partage, deux comptes, deux personnages, manette du joueur 2 (WotLK).
    DeuxJoueurs,
    ClientEtDonnees,
    Affichage,
    Qualite,
    Son,
    Jeu,
    Outils,
    Direct,
    Addons,
}

impl Categorie {
    #[cfg(test)]
    pub const TOUTES: [Categorie; 10] = [
        Categorie::CompteEtServeur,
        Categorie::DeuxJoueurs,
        Categorie::ClientEtDonnees,
        Categorie::Affichage,
        Categorie::Qualite,
        Categorie::Son,
        Categorie::Jeu,
        Categorie::Outils,
        Categorie::Direct,
        Categorie::Addons,
    ];

    pub fn libelle(self) -> &'static str {
        match self {
            Categorie::CompteEtServeur => "Compte et serveur",
            Categorie::DeuxJoueurs => "Deux joueurs (ecran partage)",
            Categorie::ClientEtDonnees => "Client et donnees",
            Categorie::Affichage => "Affichage",
            Categorie::Qualite => "Qualite graphique",
            Categorie::Son => "Son",
            Categorie::Jeu => "Jeu",
            Categorie::Outils => "Outils",
            Categorie::Direct => "Direct (Twitch)",
            Categorie::Addons => "Addons",
        }
    }
}

/// TSK-1048 : les quatre onglets du lanceur. Les categories y sont rangees ; dans chaque onglet,
/// les reglages courants sont visibles et les autres sous un groupe replie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    /// TSK-1158 : les reglages simples (qualite globale, personnages, donnees) ; le detail ailleurs.
    Essentiel,
    Compte,
    JeuEtAffichage,
    DonneesDuClient,
    Avance,
}

impl Section {
    pub const TOUTES: [Section; 5] = [Section::Essentiel, Section::Compte, Section::JeuEtAffichage, Section::DonneesDuClient, Section::Avance];

    pub fn libelle(self) -> &'static str {
        match self {
            Section::Essentiel => "Essentiel",
            Section::Compte => "Compte",
            Section::JeuEtAffichage => "Jeu et affichage",
            Section::DonneesDuClient => "Donnees du client",
            Section::Avance => "Avance",
        }
    }
}

/// Les reglages de « Compte et serveur » qui restent visibles : le serveur distant et la partie
/// solo. Le reste (ports, royaume, comptes, seconde session) part sous Avance.
const COMPTE_COURANTS: &[(Cible, &str)] = &[(Cible::Connexion, "host"), (Cible::Connexion, "port"), (Cible::Connexion, "username"), (Cible::Serveur, "zone"), (Cible::Serveur, "bots")];

/// L'onglet d'un reglage.
pub fn section(r: &Reglage) -> Section {
    match r.categorie {
        Categorie::CompteEtServeur if COMPTE_COURANTS.contains(&(r.cible, r.cle)) => Section::Compte,
        // TSK-991 etape 10 : « Deux joueurs » est un groupe de l'onglet Compte (parcours WotLK).
        Categorie::DeuxJoueurs => Section::Compte,
        Categorie::CompteEtServeur | Categorie::Outils | Categorie::Direct | Categorie::Addons => Section::Avance,
        Categorie::ClientEtDonnees => Section::DonneesDuClient,
        Categorie::Affichage | Categorie::Qualite | Categorie::Son | Categorie::Jeu => Section::JeuEtAffichage,
    }
}

/// TSK-1288 : les deux parcours du launcher. WotLK reste le defaut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Version {
    #[default]
    Wotlk,
    Cata,
}

impl Version {
    #[cfg(feature = "cata")]
    pub const TOUTES: [Version; 2] = [Version::Wotlk, Version::Cata];
    /// TSK-1308 : launcher compile sans Cata : WotLK seul.
    #[cfg(not(feature = "cata"))]
    pub const TOUTES: [Version; 1] = [Version::Wotlk];

    pub fn libelle(self) -> &'static str {
        match self {
            Version::Wotlk => "WotLK 3.3.5a",
            Version::Cata => "Cataclysm Classic 4.4.x",
        }
    }

    /// La valeur de `QUEST3D_PROTOCOLE` de la version.
    pub fn protocole(self) -> &'static str {
        match self {
            Version::Wotlk => "3.3.5",
            Version::Cata => "4.4.2",
        }
    }

    /// La version d'un protocole (vide ou inconnu : WotLK).
    pub fn du_protocole(p: &str) -> Self {
        if p.trim() == "4.4.2" { Version::Cata } else { Version::Wotlk }
    }
}

/// TSK-1288 : a quel parcours appartient un reglage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rattachement {
    /// Le meme pour les deux versions (affichage, qualite, son, jeu, outils...).
    Commun,
    /// Propre a une version : affiche et transmis au client seulement pour elle.
    Seul(Version),
    /// Present dans les deux, mais une valeur par version (adresse du serveur, port, compte).
    ParVersion,
    /// Pose par le choix de la version, jamais affiche (`QUEST3D_PROTOCOLE`).
    Version,
}

/// Les reglages propres a WotLK : client MPQ et ce qui en derive, Forever (personnages HD derriere les MPQ),
/// serveur local et sessions (monde 3.3.5), profil d'interface 3.3.5.
const SEULS_WOTLK: &[(Cible, &str)] = &[
    (Cible::Env, "QUEST3D_MPQ_CLIENT"),
    (Cible::Env, "QUEST3D_FOREVER"),
    (Cible::Env, "QUEST3D_TACT_KEYS"),
    (Cible::Env, "QUEST3D_INTERFACE_DIR"),
    (Cible::Env, "QUEST3D_OBJECTS_DIR"),
    (Cible::Env, "QUEST3D_SESSION2_COMPTE"),
    (Cible::Env, "QUEST3D_SESSION2_MDP"),
    (Cible::Env, "QUEST3D_SESSION2_PERSONNAGE"),
    (Cible::Env, "QUEST3D_ECRAN_PARTAGE"),
    (Cible::Env, "QUEST3D_MANETTE_JOUEUR2"),
    (Cible::Connexion, "pipeline_mode"),
    (Cible::Arg, "data-source"),
    (Cible::Arg, "profile"),
    (Cible::Wtf, "texturepack"),
    (Cible::Cvar, "quest3dPersonnagesHd"),
];

/// Les reglages propres a Cata : le client CASC 4.4.x et Battle.net REST.
const SEULS_CATA: &[(Cible, &str)] = &[(Cible::Env, "QUEST3D_CASC_CLIENT"), (Cible::Env, "QUEST3D_CASC_MODE"), (Cible::Env, "QUEST3D_REST_PORT")];

/// Le rattachement d'un reglage.
pub fn rattachement(r: &Reglage) -> Rattachement {
    let id = (r.cible, r.cle);
    if id == (Cible::Env, "QUEST3D_PROTOCOLE") {
        Rattachement::Version
    } else if r.cible == Cible::Connexion && matches!(r.cle, "host" | "port" | "username") {
        Rattachement::ParVersion
    } else if r.cible == Cible::Serveur || SEULS_WOTLK.contains(&id) {
        Rattachement::Seul(Version::Wotlk)
    } else if SEULS_CATA.contains(&id) {
        Rattachement::Seul(Version::Cata)
    } else {
        Rattachement::Commun
    }
}

/// TSK-991 etape 4 bis / 10 : les reglages jamais ecrits dans un fichier de profil (ni a l'export) :
/// le mot de passe du joueur 2 reste en memoire du launcher et ne part qu'a l'environnement du client,
/// comme celui du joueur 1, qui se saisit sur l'ecran de connexion et n'est jamais enregistre.
pub const NON_ENREGISTRES: &[(Cible, &str)] = &[(Cible::Env, "QUEST3D_SESSION2_MDP")];

/// Vrai si le reglage s'affiche (et part au client) dans le parcours `v`.
pub fn pour_la_version(r: &Reglage, v: Version) -> bool {
    match rattachement(r) {
        Rattachement::Commun | Rattachement::ParVersion => true,
        Rattachement::Seul(w) => w == v,
        Rattachement::Version => false,
    }
}

/// Vrai si le groupe de la categorie est replie a l'ouverture de son onglet : la qualite fine
/// (aussi reglable dans le jeu, Video > Quest3D) et tout ce qui est sous Avance.
pub fn replie_par_defaut(c: Categorie) -> bool {
    matches!(c, Categorie::Qualite | Categorie::CompteEtServeur | Categorie::DeuxJoueurs | Categorie::Outils | Categorie::Direct | Categorie::Addons)
}

/// Comment un reglage se saisit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Genre {
    /// « 0 » / « 1 ».
    Booleen,
    /// Glissiere : bornes, pas, libelles des deux bouts.
    Curseur { min: f32, max: f32, pas: f32, bas: &'static str, haut: &'static str },
    /// Liste de valeurs (la valeur enregistree est l'une d'elles).
    Choix(&'static [&'static str]),
    Texte,
    /// Texte masque (mot de passe, cle).
    Secret,
    Dossier,
    Fichier,
    Entier { min: i64, max: i64 },
}

/// Ou le reglage est ecrit et relu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cible {
    /// `quest3d/cvars.json`, cle = nom de la CVar.
    Cvar,
    /// Variable d'environnement du client (nom = cle).
    Env,
    /// Option de ligne de commande du client (`--nom valeur`, ou `--nom` seul pour un booleen).
    Arg,
    /// Champ de `quest3d/connection.json` (`host`, `port`, `username`, `pipeline_mode`, `mpq_dir`...).
    Connexion,
    /// Fichier sous `WTF/` : `texturepack.txt` (valeur brute) ou `stream.json` (champ).
    Wtf,
    /// Parametre du serveur local (`--zone`, `--bots`...), et `actif` pour le lancer avec le client.
    Serveur,
}

#[derive(Debug, Clone, Copy)]
pub struct Reglage {
    pub cle: &'static str,
    pub libelle: &'static str,
    pub categorie: Categorie,
    pub genre: Genre,
    pub cible: Cible,
    pub defaut: &'static str,
}

const fn curseur(min: f32, max: f32, pas: f32, bas: &'static str, haut: &'static str) -> Genre {
    Genre::Curseur { min, max, pas, bas, haut }
}

const fn cvar(cle: &'static str, libelle: &'static str, categorie: Categorie, genre: Genre, defaut: &'static str) -> Reglage {
    Reglage { cle, libelle, categorie, genre, cible: Cible::Cvar, defaut }
}

const fn env(cle: &'static str, libelle: &'static str, categorie: Categorie, genre: Genre, defaut: &'static str) -> Reglage {
    Reglage { cle, libelle, categorie, genre, cible: Cible::Env, defaut }
}

/// La table complete.
pub const REGLAGES: &[Reglage] = &[
    // --- Compte et serveur ---------------------------------------------------------------------
    Reglage { cle: "host", libelle: "Serveur (adresse)", categorie: Categorie::CompteEtServeur, genre: Genre::Texte, cible: Cible::Connexion, defaut: "127.0.0.1" },
    Reglage { cle: "port", libelle: "Port d'authentification", categorie: Categorie::CompteEtServeur, genre: Genre::Entier { min: 1, max: 65535 }, cible: Cible::Connexion, defaut: "3724" },
    Reglage { cle: "username", libelle: "Compte memorise (sans mot de passe)", categorie: Categorie::CompteEtServeur, genre: Genre::Texte, cible: Cible::Connexion, defaut: "" },
    Reglage { cle: "actif", libelle: "Serveur local : lancer avec le client", categorie: Categorie::CompteEtServeur, genre: Genre::Booleen, cible: Cible::Serveur, defaut: "0" },
    Reglage { cle: "zone", libelle: "Serveur local : zone", categorie: Categorie::CompteEtServeur, genre: Genre::Choix(&["elwynn", "durotar"]), cible: Cible::Serveur, defaut: "elwynn" },
    Reglage { cle: "bots", libelle: "Serveur local : bots", categorie: Categorie::CompteEtServeur, genre: Genre::Entier { min: 0, max: 200 }, cible: Cible::Serveur, defaut: "4" },
    Reglage { cle: "port-auth", libelle: "Serveur local : port d'authentification", categorie: Categorie::CompteEtServeur, genre: Genre::Entier { min: 1, max: 65535 }, cible: Cible::Serveur, defaut: "3724" },
    Reglage { cle: "port-monde", libelle: "Serveur local : port du monde", categorie: Categorie::CompteEtServeur, genre: Genre::Entier { min: 1, max: 65535 }, cible: Cible::Serveur, defaut: "8085" },
    Reglage { cle: "royaume", libelle: "Serveur local : nom du royaume", categorie: Categorie::CompteEtServeur, genre: Genre::Texte, cible: Cible::Serveur, defaut: "Quest3D" },
    Reglage { cle: "compte", libelle: "Serveur local : compte (nom:motdepasse)", categorie: Categorie::CompteEtServeur, genre: Genre::Secret, cible: Cible::Serveur, defaut: "quest3d:quest3d" },
    // TSK-990 : deuxieme session dans le meme client (deux comptes, deux personnages).
    Reglage { cle: "compte2", libelle: "Serveur local : second compte (nom:motdepasse, vide : aucun)", categorie: Categorie::CompteEtServeur, genre: Genre::Secret, cible: Cible::Serveur, defaut: "" },
    // TSK-991 etape 10 : « Deux joueurs » (ecran partage). Ne partent au client que par « Jouer a deux »
    // (`Profil::projete_a_deux`) ; le mot de passe n'est jamais enregistre (`NON_ENREGISTRES`).
    env("QUEST3D_SESSION2_COMPTE", "Joueur 2 : compte (un autre que celui du joueur 1)", Categorie::DeuxJoueurs, Genre::Texte, ""),
    env("QUEST3D_SESSION2_MDP", "Joueur 2 : mot de passe (garde le temps du launcher, jamais enregistre)", Categorie::DeuxJoueurs, Genre::Secret, ""),
    env("QUEST3D_SESSION2_PERSONNAGE", "Joueur 2 : personnage (vide : le premier du compte)", Categorie::DeuxJoueurs, Genre::Texte, ""),
    env("QUEST3D_MANETTE_JOUEUR2", "Joueur 2 : manette (vide : la premiere branchee)", Categorie::DeuxJoueurs, Genre::Choix(&["", "1", "2", "3", "4"]), ""),
    env("QUEST3D_ECRAN_PARTAGE", "Disposition (vide : verticale, joueur 1 a gauche au clavier et a la souris)", Categorie::DeuxJoueurs, Genre::Choix(&["", "verticale"]), ""),
    // --- Client et donnees -----------------------------------------------------------------------
    env("QUEST3D_MPQ_CLIENT", "Dossier Data du client WotLK (MPQ)", Categorie::ClientEtDonnees, Genre::Dossier, ""),
    env("QUEST3D_CASC_CLIENT", "Dossier d'un client CASC (Cataclysm et apres)", Categorie::ClientEtDonnees, Genre::Dossier, ""),
    // TSK-1233 : mode Cataclysm Classic 4.4.x. Vide : automatique (WotLK sauf client 4.4.x detecte ou choix de l'ecran de connexion).
    env("QUEST3D_PROTOCOLE", "Protocole reseau (vide : automatique ; 3.3.5 WotLK, 4.4.2 Cataclysm Classic)", Categorie::ClientEtDonnees, Genre::Choix(&["", "3.3.5", "4.4.2"]), ""),
    env("QUEST3D_CASC_MODE", "Place du client CASC (vide : automatique ; derriere, devant, seul)", Categorie::ClientEtDonnees, Genre::Choix(&["", "derriere", "devant", "seul"]), ""),
    env("QUEST3D_REST_PORT", "Port REST Battle.net du serveur 4.4.x (vide : 8081)", Categorie::ClientEtDonnees, Genre::Texte, ""),
    // TSK-1153 / TSK-1158 : personnages HD de Forever (dossier `_forever_`, detecte s'il est vide).
    env("QUEST3D_FOREVER", "Dossier _forever_ de WoW Classic (personnages HD)", Categorie::ClientEtDonnees, Genre::Dossier, ""),
    env("QUEST3D_TACT_KEYS", "Cles TACT des fichiers chiffres de Forever (facultatif)", Categorie::ClientEtDonnees, Genre::Fichier, ""),
    Reglage { cle: "pipeline_mode", libelle: "Source des donnees", categorie: Categorie::ClientEtDonnees, genre: Genre::Choix(&["mpq", "bake", "dual", "cdn", "auto"]), cible: Cible::Connexion, defaut: "mpq" },
    Reglage { cle: "data-source", libelle: "Source forcee au lancement (vide : choix de l'ecran de connexion)", categorie: Categorie::ClientEtDonnees, genre: Genre::Choix(&["", "mpq", "bake", "dual", "cdn"]), cible: Cible::Arg, defaut: "" },
    Reglage { cle: "texturepack", libelle: "Pack de textures (dossier, vide : aucun)", categorie: Categorie::ClientEtDonnees, genre: Genre::Dossier, cible: Cible::Wtf, defaut: "" },
    env("QUEST3D_INTERFACE_DIR", "Dossier Interface (FrameXML extrait)", Categorie::ClientEtDonnees, Genre::Dossier, ""),
    env("QUEST3D_OBJECTS_DIR", "Dossier des objets bakes", Categorie::ClientEtDonnees, Genre::Dossier, ""),
    env("QUEST3D_LOGS_DIR", "Dossier des journaux", Categorie::ClientEtDonnees, Genre::Dossier, ""),
    Reglage { cle: "decor-avant-jeu", libelle: "Decor des ecrans d'avant-jeu (origine : scenes du client ; quest3d : decor sur mesure)", categorie: Categorie::ClientEtDonnees, genre: Genre::Choix(&["origine", "quest3d"]), cible: Cible::Arg, defaut: "origine" },
    Reglage { cle: "profile", libelle: "Profil d'interface", categorie: Categorie::ClientEtDonnees, genre: Genre::Choix(&["wotlk-stock", "wotlk-hd", "ascension"]), cible: Cible::Arg, defaut: "wotlk-stock" },
    env("QUEST3D_TEXTURES_BC", "Textures compressees (BC) sur le GPU", Categorie::ClientEtDonnees, Genre::Booleen, "1"),
    // --- Affichage -------------------------------------------------------------------------------
    Reglage { cle: "hidden-window", libelle: "Fenetre cachee (rendu sans affichage)", categorie: Categorie::Affichage, genre: Genre::Booleen, cible: Cible::Arg, defaut: "0" },
    cvar("quest3dVSync", "Synchronisation verticale (non, oui, adaptative)", Categorie::Affichage, curseur(0.0, 2.0, 1.0, "Non", "Adaptative"), "1"),
    cvar("quest3dMaxFps", "Images par seconde au plus (0 : sans limite)", Categorie::Affichage, curseur(0.0, 240.0, 10.0, "0", "240"), "0"),
    cvar("quest3dBackgroundFps", "Images par seconde en arriere-plan (0 : comme au premier plan)", Categorie::Affichage, curseur(0.0, 60.0, 5.0, "0", "60"), "0"),
    cvar("quest3dRenderScale", "Echelle de rendu de la scene", Categorie::Affichage, curseur(0.5, 1.0, 0.05, "50 %", "100 %"), "1"),
    cvar("quest3dSharpness", "Nettete (RCAS)", Categorie::Affichage, curseur(0.0, 1.0, 0.1, "0", "1"), "0"),
    cvar("quest3dAntiAliasing", "Anticrenelage", Categorie::Affichage, curseur(0.0, 5.0, 1.0, "Aucun", "SMAA"), "0"),
    cvar("quest3dFov", "Champ de vision", Categorie::Affichage, curseur(30.0, 120.0, 5.0, "30", "120"), "70"),
    cvar("quest3dFovMode", "Champ de vision mesure a l'horizontale", Categorie::Affichage, Genre::Booleen, "0"),
    cvar("quest3dUIAspect", "Interface : format au plus (fenetre, 16:9, 16:10)", Categorie::Affichage, curseur(0.0, 2.0, 1.0, "Fenetre", "16:10"), "0"),
    cvar("quest3dUIScale", "Echelle de l'interface", Categorie::Affichage, curseur(0.5, 2.0, 0.1, "50 %", "200 %"), "1"),
    cvar("quest3dChatFontSize", "Taille des polices du chat et des bulles", Categorie::Affichage, curseur(10.0, 24.0, 1.0, "10", "24"), "14"),
    cvar("quest3dViewDistance", "Distance de vue (tuiles)", Categorie::Affichage, curseur(1.0, 16.0, 1.0, "1", "16"), "3"),
    cvar("quest3dDetailRadius", "Rayon du terrain fin (tuiles)", Categorie::Affichage, curseur(0.0, 16.0, 1.0, "0 = tout fin", "16"), "1"),
    cvar("quest3dPlacementRadius", "Rayon des batiments et doodads (tuiles)", Categorie::Affichage, curseur(1.0, 16.0, 1.0, "1", "16"), "2"),
    cvar("quest3dDecorsAnimes", "Decors animes (moulins, drapeaux)", Categorie::Affichage, Genre::Booleen, "1"),
    cvar("quest3dDecorsAnimesMax", "Decors animes a la fois", Categorie::Affichage, curseur(0.0, 128.0, 8.0, "0", "128"), "48"),
    // --- Qualite graphique -----------------------------------------------------------------------
    cvar("quest3dShadows", "Ombres", Categorie::Qualite, Genre::Booleen, "1"),
    // TSK-1060 : prereglage classique (rendu du jeu d origine) ; TSK-1152 : moderne (tous les effets).
    cvar("quest3dGraphicsPreset", "Prereglage (libre, classique : jeu d origine et fluide, moderne : tous les effets)", Categorie::Qualite, curseur(0.0, 2.0, 1.0, "Libre", "Moderne"), "0"),
    // TSK-1158 : personnages joueurs HD de Forever quand ils existent (sinon ceux du client 3.3.5a).
    cvar("quest3dPersonnagesHd", "Personnages HD de Forever (sinon ceux du client 3.3.5a)", Categorie::Qualite, Genre::Booleen, "0"),
    // TSK-1167 : variante pc-rt et carte a ray queries (RTX, RDNA2+) ; sinon sans effet.
    // TSK-1168 : variante pc-rt-dlss, NVIDIA RTX sous Vulkan ; sinon sans effet.
    cvar("quest3dDlss", "DLSS (coupe, auto, DLAA, qualite, equilibre, performance)", Categorie::Qualite, curseur(0.0, 5.0, 1.0, "Coupe", "Performance"), "0"),
    cvar("quest3dSolari", "Lumiere RT (lancer de rayons, Solari)", Categorie::Qualite, Genre::Booleen, "0"),
    cvar("quest3dStaticPass", "Passe statique des decors (fusion des maillages, moins d entites)", Categorie::Qualite, Genre::Booleen, "0"),
    cvar("quest3dSoftShadows", "Ombres douces", Categorie::Qualite, Genre::Booleen, "1"),
    cvar("quest3dSSAO", "Occlusion ambiante (SSAO)", Categorie::Qualite, curseur(0.0, 2.0, 1.0, "Off", "Eleve"), "0"),
    cvar("quest3dBloom", "Halo lumineux (bloom)", Categorie::Qualite, curseur(0.0, 2.0, 1.0, "Off", "Marque"), "0"),
    cvar("quest3dTonemapping", "Rendu des couleurs (fidele, AgX, Tony, epaule)", Categorie::Qualite, curseur(0.0, 3.0, 1.0, "Fidele", "Epaule"), "0"),
    cvar("quest3dFilter", "Filtre graphique", Categorie::Qualite, curseur(0.0, 5.0, 1.0, "Standard", "Ombres"), "0"),
    cvar("quest3dColorFilter", "Filtre de couleur (daltonisme : correction, simulation)", Categorie::Qualite, curseur(0.0, 6.0, 1.0, "Aucun", "Simulation"), "0"),
    cvar("quest3dWaterQuality", "Eau (plate, vagues, profondeur, reflets)", Categorie::Qualite, curseur(0.0, 3.0, 1.0, "Plate", "Reflets"), "2"),
    // TSK-1323 : eau econome, sans miroir des decors (par defaut).
    cvar("quest3dWaterReflectionLite", "Eau econome : sans miroir des decors (plus fluide)", Categorie::Qualite, Genre::Booleen, "1"),
    cvar("quest3dVolumetric", "Eclairage volumetrique", Categorie::Qualite, Genre::Booleen, "0"),
    cvar("quest3dVolumetricDensity", "Brouillard en volume : densite", Categorie::Qualite, curseur(0.0, 2.0, 0.1, "Aucun", "Dense"), "0.5"),
    cvar("quest3dVolumetricAuto", "Volumetrique : coupe sous 60 i/s", Categorie::Qualite, Genre::Booleen, "1"),
    cvar("quest3dVolumetricClouds", "Nuages volumetriques", Categorie::Qualite, Genre::Booleen, "0"),
    cvar("quest3dVolumetricLights", "Volumetrique : flammes proches", Categorie::Qualite, curseur(0.0, 6.0, 1.0, "Aucune", "6"), "0"),
    cvar("quest3dVolumetricLightShadows", "Volumetrique : ombres des flammes", Categorie::Qualite, Genre::Booleen, "0"),
    cvar("quest3dCloudCover", "Couverture nuageuse", Categorie::Qualite, curseur(0.0, 1.0, 0.1, "Ciel clair", "Couvert"), "0.4"),
    cvar("quest3dDayNight", "Cycle jour/nuit", Categorie::Qualite, Genre::Booleen, "1"),
    cvar("quest3dTimeOfDay", "Heure du jour", Categorie::Qualite, curseur(0.0, 23.0, 1.0, "0h", "23h"), "12"),
    cvar("quest3dWeather", "Particules de meteo", Categorie::Qualite, Genre::Booleen, "1"),
    cvar("quest3dWeatherForce", "Meteo forcee", Categorie::Qualite, curseur(0.0, 10.0, 1.0, "Serveur", "Tempete blanche"), "0"),
    env("QUEST3D_OCCLUSION", "Occlusion culling GPU", Categorie::Qualite, Genre::Booleen, "0"),
    // --- Son -------------------------------------------------------------------------------------
    cvar("quest3dMusic", "Musique d'ambiance", Categorie::Son, Genre::Booleen, "1"),
    cvar("quest3dMusicShuffle", "Lecture aleatoire", Categorie::Son, Genre::Booleen, "1"),
    cvar("quest3dMusicVolume", "Volume de la musique", Categorie::Son, curseur(0.0, 100.0, 5.0, "0", "100"), "40"),
    cvar("quest3dTTS", "Synthese vocale (arret, voix du systeme, piper)", Categorie::Son, curseur(0.0, 2.0, 1.0, "Arret", "Piper"), "0"),
    cvar("quest3dTTSRate", "Synthese vocale : debit", Categorie::Son, curseur(0.5, 2.0, 0.1, "Lent", "Rapide"), "1"),
    env("QUEST3D_PIPER_MODEL", "Modele piper (.onnx)", Categorie::Son, Genre::Fichier, ""),
    env("QUEST3D_STREAM_GAME_DEVICE", "Peripherique de capture du son du jeu (direct)", Categorie::Son, Genre::Texte, ""),
    env("QUEST3D_RECORD_AUDIO", "Peripherique de capture du son (video)", Categorie::Son, Genre::Texte, ""),
    // --- Jeu -------------------------------------------------------------------------------------
    cvar("quest3dRunSpeed", "Vitesse de course", Categorie::Jeu, curseur(7.0, 80.0, 1.0, "7", "80"), "7"),
    cvar("quest3dNameplateMode", "Plaques de nom", Categorie::Jeu, curseur(0.0, 2.0, 1.0, "Client", "Aucune"), "0"),
    cvar("quest3dNameplateEnriched", "Plaques enrichies (menace, incantation, debuffs)", Categorie::Jeu, Genre::Booleen, "1"),
    cvar("quest3dActionCamera", "Camera d'action", Categorie::Jeu, Genre::Booleen, "0"),
    cvar("quest3dCameraLock", "Camera d'action : verrouillage sur la cible", Categorie::Jeu, Genre::Booleen, "0"),
    cvar("quest3dCameraShoulder", "Camera d'action : decalage d'epaule", Categorie::Jeu, curseur(-1.0, 1.0, 0.1, "Gauche", "Droite"), "0"),
    cvar("quest3dCameraAutoRotate", "Camera d'action : retour derriere l'avatar", Categorie::Jeu, Genre::Booleen, "1"),
    // TSK-1148 : coupe par defaut (absent du client d'origine).
    cvar("quest3dQuestTrail", "Fil d'Ariane des quetes", Categorie::Jeu, Genre::Booleen, "0"),
    cvar("quest3dNpcRoleIcons", "Icones de role des PNJ", Categorie::Jeu, Genre::Booleen, "1"),
    cvar("quest3dGatherArrows", "Fleches sur les noeuds de recolte", Categorie::Jeu, Genre::Booleen, "1"),
    cvar("quest3dStatueYawFlip", "Demi-tour des statues (heuristique)", Categorie::Jeu, Genre::Booleen, "0"),
    cvar("quest3dGamepad", "Manette", Categorie::Jeu, Genre::Booleen, "0"),
    cvar("quest3dGamepadCameraSpeed", "Manette : vitesse de la camera", Categorie::Jeu, curseur(0.5, 6.0, 0.5, "Lente", "Rapide"), "2"),
    cvar("quest3dGamepadRumble", "Manette : vibration sur les degats recus", Categorie::Jeu, Genre::Booleen, "1"),
    // TSK-1439 : vue du dessus facon Diablo (survie : 1 par defaut dans le client, sauf Steam Deck et Android).
    cvar("quest3dVueDessus", "Vue du dessus facon Diablo (jeu libre, touche F6)", Categorie::Jeu, Genre::Booleen, "0"),
    cvar("quest3dVueDessusSurvie", "Vue du dessus facon Diablo (survie)", Categorie::Jeu, Genre::Booleen, "1"),
    cvar("quest3dVueDessusVisee", "Vue du dessus : visee assistee a la manette", Categorie::Jeu, Genre::Booleen, "1"),
    cvar("quest3dColorPalette", "Couleurs de reaction (standard, bleu/orange, rouge/vert vif)", Categorie::Jeu, curseur(0.0, 2.0, 1.0, "Standard", "Rouge/vert"), "0"),
    cvar("quest3dReduceFlashing", "Reduire les clignotements", Categorie::Jeu, Genre::Booleen, "0"),
    cvar("quest3dTranslate", "Traduction des textes du serveur (arret, glossaire, service)", Categorie::Jeu, curseur(0.0, 2.0, 1.0, "Arret", "Service"), "0"),
    env("QUEST3D_TRANSLATE_URL", "Service de traduction (URL)", Categorie::Jeu, Genre::Texte, ""),
    // --- Outils ----------------------------------------------------------------------------------
    Reglage { cle: "replay", libelle: "Replay a ouvrir (.q3p)", categorie: Categorie::Outils, genre: Genre::Fichier, cible: Cible::Arg, defaut: "" },
    Reglage { cle: "scenario-lua", libelle: "Scenario Lua a jouer", categorie: Categorie::Outils, genre: Genre::Fichier, cible: Cible::Arg, defaut: "" },
    // TSK-1404 : mode QA du client (panneau `/qa` en jeu, criteres du manifeste filtres par version et serveur).
    env("QUEST3D_QA", "Mode QA (panneau /qa en jeu)", Categorie::Outils, Genre::Booleen, "0"),
    env("QUEST3D_QA_MANIFEST", "Manifeste QA (.json ; vide : logs\\qa\\manifest.json)", Categorie::Outils, Genre::Fichier, ""),
    env("QUEST3D_PROFIL_SYSTEMES", "Profileur des systemes", Categorie::Outils, Genre::Booleen, "0"),
    env("QUEST3D_LOG", "Niveau de journal (info, debug, trace)", Categorie::Outils, Genre::Choix(&["", "info", "debug", "trace"]), ""),
    env("QUEST3D_PAQUETS", "Enregistrer les paquets (replay)", Categorie::Outils, Genre::Booleen, "1"),
    env("QUEST3D_SHADERS_WATCH", "Rechargement a chaud des shaders", Categorie::Outils, Genre::Booleen, "0"),
    env("QUEST3D_UI_LEGACY", "Ancienne interface native", Categorie::Outils, Genre::Booleen, "0"),
    cvar("quest3dRecordFps", "Video : images par seconde", Categorie::Outils, curseur(15.0, 60.0, 15.0, "15", "60"), "30"),
    cvar("quest3dRecordQuality", "Video : qualite (crf, 0 = sans perte)", Categorie::Outils, curseur(0.0, 51.0, 1.0, "0", "51"), "23"),
    cvar("quest3dRecordEncoder", "Video : encodeur (auto, logiciel, materiel)", Categorie::Outils, curseur(0.0, 2.0, 1.0, "Auto", "Materiel"), "0"),
    cvar("quest3dRecordResolution", "Video : resolution (fenetre, 720p, 1080p)", Categorie::Outils, curseur(0.0, 2.0, 1.0, "Fenetre", "1080p"), "0"),
    cvar("quest3dRecordAudio", "Video : son", Categorie::Outils, Genre::Booleen, "0"),
    // --- Direct ----------------------------------------------------------------------------------
    Reglage { cle: "url", libelle: "Destination RTMP(S)", categorie: Categorie::Direct, genre: Genre::Texte, cible: Cible::Wtf, defaut: "" },
    Reglage { cle: "cle", libelle: "Cle de diffusion", categorie: Categorie::Direct, genre: Genre::Secret, cible: Cible::Wtf, defaut: "" },
    Reglage { cle: "pseudo", libelle: "Chat Twitch : pseudo", categorie: Categorie::Direct, genre: Genre::Texte, cible: Cible::Wtf, defaut: "" },
    Reglage { cle: "jeton_chat", libelle: "Chat Twitch : jeton (oauth:...)", categorie: Categorie::Direct, genre: Genre::Secret, cible: Cible::Wtf, defaut: "" },
    Reglage { cle: "chaine", libelle: "Chat Twitch : salon", categorie: Categorie::Direct, genre: Genre::Texte, cible: Cible::Wtf, defaut: "" },
    Reglage { cle: "client_id", libelle: "EventSub : Client-Id", categorie: Categorie::Direct, genre: Genre::Texte, cible: Cible::Wtf, defaut: "" },
    // TSK-1428 : prereglage du direct (0 leger 540p 1 800 kbit/s, 1 equilibre 720p 3 000 kbit/s, 2 qualite
    // 1080p 6 000 kbit/s, 3 personnalise) ; les reglages fins suivants l'emportent s'ils sont poses.
    cvar("quest3dStreamPreset", "Direct : prereglage (leger, equilibre, qualite, personnalise)", Categorie::Direct, curseur(0.0, 3.0, 1.0, "Leger", "Perso"), "1"),
    cvar("quest3dStreamFps", "Direct : images par seconde", Categorie::Direct, curseur(15.0, 60.0, 15.0, "15", "60"), "30"),
    cvar("quest3dStreamResolution", "Direct : hauteur de l'image (p)", Categorie::Direct, curseur(360.0, 1080.0, 120.0, "360p", "1080p"), "720"),
    cvar("quest3dStreamBitrate", "Direct : debit video (kbit/s)", Categorie::Direct, curseur(500.0, 8000.0, 250.0, "500", "8000"), "3000"),
    cvar("quest3dStreamAudio", "Direct : son (aucun, silence, capture)", Categorie::Direct, curseur(0.0, 2.0, 1.0, "Aucun", "Capture"), "1"),
    cvar("quest3dStreamMic", "Direct : micro", Categorie::Direct, Genre::Booleen, "0"),
    cvar("quest3dStreamGameAudio", "Direct : son du jeu", Categorie::Direct, Genre::Booleen, "1"),
    cvar("quest3dStreamMicVolume", "Direct : volume du micro", Categorie::Direct, curseur(0.0, 2.0, 0.1, "0", "200 %"), "1"),
    cvar("quest3dStreamGameVolume", "Direct : volume du jeu", Categorie::Direct, curseur(0.0, 2.0, 0.1, "0", "200 %"), "1"),
    cvar("quest3dStreamEncoder", "Direct : encodeur (auto, logiciel, materiel)", Categorie::Direct, curseur(0.0, 2.0, 1.0, "Auto", "Materiel"), "0"),
    // --- Addons ----------------------------------------------------------------------------------
    env("QUEST3D_ADDONS_EXTERNES", "Dossier d'addons tiers", Categorie::Addons, Genre::Dossier, ""),
    cvar("quest3dAddonWatch", "Recharger un addon des que ses fichiers changent", Categorie::Addons, Genre::Booleen, "0"),
    env("QUEST3D_FRAMEXML_COMPILER", "Compilateur FrameXML (rust, lua)", Categorie::Addons, Genre::Choix(&["", "rust", "lua"]), ""),
];

/// Le reglage d'une cle, pour une cible.
pub fn reglage(cible: Cible, cle: &str) -> Option<&'static Reglage> {
    REGLAGES.iter().find(|r| r.cible == cible && r.cle == cle)
}

/// Les reglages d'une categorie, dans l'ordre de la table.
pub fn de_la_categorie(c: Categorie) -> impl Iterator<Item = &'static Reglage> {
    REGLAGES.iter().filter(move |r| r.categorie == c)
}

/// Cle de stockage dans un profil : la cible et la cle, pour que « port » du serveur local et
/// « port » de la connexion ne se melangent pas.
pub fn cle_de_profil(r: &Reglage) -> String {
    let prefixe = match r.cible {
        Cible::Cvar => "cvar",
        Cible::Env => "env",
        Cible::Arg => "arg",
        Cible::Connexion => "connexion",
        Cible::Wtf => "wtf",
        Cible::Serveur => "serveur",
    };
    format!("{prefixe}:{}", r.cle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Toute CVar `quest3d*` du client (`src/options_quest3d.rs`) a sa ligne ici, et inversement.
    #[test]
    fn la_table_couvre_les_cvars_du_client() {
        let source = include_str!("../../src/options_quest3d.rs");
        let du_client: std::collections::BTreeSet<&str> = source
            .lines()
            .filter_map(|l| l.trim().strip_prefix("nom: \"").and_then(|r| r.split('"').next()))
            .filter(|n| n.starts_with("quest3d"))
            .collect();
        let du_launcher: std::collections::BTreeSet<&str> = REGLAGES.iter().filter(|r| r.cible == Cible::Cvar).map(|r| r.cle).collect();
        let manquantes: Vec<&&str> = du_client.difference(&du_launcher).collect();
        let en_trop: Vec<&&str> = du_launcher.difference(&du_client).collect();
        assert!(manquantes.is_empty(), "CVars du client absentes du launcher : {manquantes:?}");
        assert!(en_trop.is_empty(), "CVars du launcher inconnues du client : {en_trop:?}");
        assert!(du_client.len() >= 60);
    }

    #[test]
    fn les_cles_sont_uniques_par_cible_et_les_defauts_valides() {
        let mut vues = std::collections::HashSet::new();
        for r in REGLAGES {
            assert!(vues.insert(cle_de_profil(r)), "doublon {}", cle_de_profil(r));
            match r.genre {
                Genre::Booleen => assert!(matches!(r.defaut, "0" | "1"), "{} : defaut booleen", r.cle),
                Genre::Curseur { min, max, .. } => {
                    let v: f32 = r.defaut.parse().expect(r.cle);
                    assert!(v >= min && v <= max, "{} : {v} hors de [{min}, {max}]", r.cle);
                }
                Genre::Choix(valeurs) => assert!(valeurs.contains(&r.defaut), "{} : defaut hors liste", r.cle),
                Genre::Entier { min, max } => {
                    let v: i64 = r.defaut.parse().expect(r.cle);
                    assert!(v >= min && v <= max);
                }
                _ => {}
            }
        }
        for c in Categorie::TOUTES {
            assert!(de_la_categorie(c).next().is_some(), "{} vide", c.libelle());
        }
    }

    /// TSK-1288 C01 : chaque reglage a exactement un rattachement ; les listes ne citent que des reglages
    /// existants, sans recouvrement ; les reglages de version sont du bon cote.
    #[test]
    fn tsk1288_chaque_reglage_appartient_a_une_version_ou_au_partage() {
        for (cible, cle) in SEULS_WOTLK.iter().chain(SEULS_CATA) {
            assert!(reglage(*cible, cle).is_some(), "{cle} absent de la table");
        }
        assert!(SEULS_WOTLK.iter().all(|w| !SEULS_CATA.contains(w)));
        let de = |cle: &str| rattachement(REGLAGES.iter().find(|r| r.cle == cle).unwrap());
        assert_eq!(de("QUEST3D_MPQ_CLIENT"), Rattachement::Seul(Version::Wotlk));
        for cle in ["QUEST3D_CASC_CLIENT", "QUEST3D_CASC_MODE", "QUEST3D_REST_PORT"] {
            assert_eq!(de(cle), Rattachement::Seul(Version::Cata), "{cle}");
        }
        assert_eq!(de("QUEST3D_PROTOCOLE"), Rattachement::Version);
        for r in REGLAGES {
            let vu: Vec<Version> = [Version::Wotlk, Version::Cata].into_iter().filter(|v| pour_la_version(r, *v)).collect();
            match rattachement(r) {
                Rattachement::Seul(v) => assert_eq!(vu, [v], "{}", r.cle),
                Rattachement::Commun | Rattachement::ParVersion => assert_eq!(vu.len(), 2, "{}", r.cle),
                Rattachement::Version => assert!(vu.is_empty(), "{}", r.cle),
            }
        }
        assert_eq!((Version::du_protocole(""), Version::du_protocole("4.4.2"), Version::du_protocole("3.3.5")), (Version::Wotlk, Version::Cata, Version::Wotlk));
    }

    /// TSK-1048 C03 : Compte ne montre que le serveur distant et la partie solo ; outils,
    /// direct, addons et details du serveur local sont sous Avance ; chaque onglet a du contenu.
    #[test]
    fn tsk1048_les_reglages_se_rangent_en_quatre_onglets() {
        let compte: Vec<&str> = REGLAGES.iter().filter(|r| section(r) == Section::Compte && r.categorie == Categorie::CompteEtServeur).map(|r| r.cle).collect();
        assert_eq!(compte, ["host", "port", "username", "zone", "bots"]);
        // TSK-991 etape 10 : le groupe « Deux joueurs » est aussi dans Compte.
        assert!(de_la_categorie(Categorie::DeuxJoueurs).all(|r| section(r) == Section::Compte));
        for r in REGLAGES {
            match r.categorie {
                Categorie::Outils | Categorie::Direct | Categorie::Addons => assert_eq!(section(r), Section::Avance, "{}", r.cle),
                Categorie::CompteEtServeur if !compte.contains(&r.cle) => assert_eq!(section(r), Section::Avance, "{}", r.cle),
                _ => {}
            }
        }
        // TSK-1158 : Essentiel reprend des reglages des autres onglets, il n'en range aucun.
        for s in Section::TOUTES.into_iter().filter(|s| *s != Section::Essentiel) {
            assert!(REGLAGES.iter().any(|r| section(r) == s), "{} vide", s.libelle());
        }
        // Les groupes visibles a l'ouverture : Affichage, Son, Jeu, Client et donnees.
        let ouverts: Vec<Categorie> = Categorie::TOUTES.into_iter().filter(|c| !replie_par_defaut(*c)).collect();
        assert_eq!(ouverts, [Categorie::ClientEtDonnees, Categorie::Affichage, Categorie::Son, Categorie::Jeu]);
    }
}
