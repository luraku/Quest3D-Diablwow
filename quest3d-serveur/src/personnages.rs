//! TSK-984 : les personnages du serveur local, un fichier JSON par serveur
//! (`WTF/serveur/personnages.json` par defaut). Aucune autre persistance.

use std::path::{Path, PathBuf};

use quest3d_net::packet::Packet;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Personnage {
    pub guid: u64,
    pub nom: String,
    pub race: u8,
    pub classe: u8,
    pub genre: u8,
    pub peau: u8,
    pub visage: u8,
    pub coiffure: u8,
    pub couleur_des_cheveux: u8,
    pub pilosite: u8,
    pub niveau: u8,
    pub carte: u32,
    pub zone: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub orientation: f32,
    #[serde(default)]
    pub xp: u32,
    /// Cuivre.
    #[serde(default)]
    pub argent: u32,
    /// Journal : 25 emplacements au plus, dans l'ordre des emplacements du client.
    #[serde(default)]
    pub quetes: Vec<QueteEnCours>,
    #[serde(default)]
    pub quetes_terminees: Vec<u32>,
    /// Etape 5 (social) : amis et ignores (guids), guilde du serveur, courriers recus, temps joue.
    #[serde(default)]
    pub amis: Vec<u64>,
    #[serde(default)]
    pub ignores: Vec<u64>,
    #[serde(default)]
    pub guilde: bool,
    #[serde(default)]
    pub courriers: Vec<Courrier>,
    #[serde(default)]
    pub temps_joue: u32,
    /// TSK-993 : tutoriels vus (`CMSG_TUTORIAL_FLAG`), 256 bits.
    #[serde(default)]
    pub tutoriels: [u32; 8],
    /// TSK-995 : aires decouvertes (`CMSG_ZONEUPDATE`), pour l'experience d'exploration.
    #[serde(default)]
    pub aires_explorees: Vec<u32>,
    /// TSK-984 suite 3 : le sac a dos (seize cases), dans l'ordre des cases.
    #[serde(default)]
    pub sac: Vec<ObjetPossede>,
    /// TSK-999 : munitions choisies (`CMSG_SET_AMMO`, `PLAYER_AMMO_ID`), 0 si aucune.
    #[serde(default)]
    pub munitions: u32,
    /// TSK-990 : compte proprietaire (en majuscules) ; vide pour les sauvegardes anterieures,
    /// visibles de tous les comptes.
    #[serde(default)]
    pub compte: String,
    /// TSK-992 suite : nom donne au familier (vide : « Loup »), sauve avec le personnage.
    #[serde(default)]
    pub nom_du_familier: String,
    /// TSK-992 suite 2 : bete apprivoisee (entree et modele de `creature_template`, 0 : le loup de depart).
    #[serde(default)]
    pub familier_entree: u32,
    #[serde(default)]
    pub familier_modele: u32,
    /// TSK-998 : services demandes pour la prochaine selection (`AT_LOGIN_*` : 1 renommage,
    /// 8 personnalisation, 0x40 faction, 0x80 race) et les cinq declinaisons du nom.
    #[serde(default)]
    pub a_la_connexion: u32,
    #[serde(default)]
    pub noms_declines: Vec<String>,
    /// TSK-1082 : les 28 cases de banque (cases 39..66 du client), index = case - 39.
    #[serde(default)]
    pub banque: Vec<ObjetPossede>,
    /// TSK-1082 : sacs poses dans les emplacements de banque (cases 67..73), index = case - 67.
    #[serde(default)]
    pub sacs_de_banque: Vec<ObjetPossede>,
    /// TSK-1082 : emplacements de sac de banque achetes (0..7, octet 2 de `PLAYER_BYTES_2`).
    #[serde(default)]
    pub sacs_de_banque_achetes: u8,
}

/// TSK-998 : `AT_LOGIN_*` d'AzerothCore.
pub const A_LA_CONNEXION_RENOMMER: u32 = 0x01;
pub const A_LA_CONNEXION_PERSONNALISER: u32 = 0x08;
pub const A_LA_CONNEXION_FACTION: u32 = 0x40;
pub const A_LA_CONNEXION_RACE: u32 = 0x80;

/// Camp d'une race (vrai : Alliance).
pub fn est_alliance(race: u8) -> bool {
    matches!(race, 1 | 3 | 4 | 7 | 11)
}

/// Un courrier recu, garde dans le JSON.
/// Cases du sac a dos.
pub const EMPLACEMENTS_DU_SAC: usize = 16;

/// Une pile d'objets dans une case du sac (TSK-984 suite 3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObjetPossede {
    pub entree: u32,
    pub nombre: u32,
    /// TSK-994 suite 3 : durabilite courante de l'exemplaire (`None` : au maximum du gabarit).
    #[serde(default)]
    pub durabilite: Option<u32>,
    /// TSK-999 : objet emballe dans ce cadeau (0 : aucun).
    #[serde(default)]
    pub contenu: u32,
}

/// TSK-984 suite 3 : caracteristiques du joueur, par classe et niveau (approximation des
/// tables 3.3.5 : base de niveau 1 et croissance lineaire).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Statistiques {
    pub force: u32,
    pub agilite: u32,
    pub endurance: u32,
    pub intelligence: u32,
    pub esprit: u32,
    pub armure: u32,
    pub puissance_d_attaque: u32,
    pub degats_min: f32,
    pub degats_max: f32,
    pub delai_ms: u32,
}

/// L'arme de depart d'une classe (entree 3.3.5, degats et delai approches).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmeDeDepart {
    pub entree: u32,
    pub degats_min: f32,
    pub degats_max: f32,
    pub delai_ms: u32,
}

pub fn arme_de_depart(classe: u8) -> ArmeDeDepart {
    let (entree, degats_min, degats_max, delai_ms) = match classe {
        1 => (25, 1.0, 3.0, 1900),    // Worn Shortsword
        2 => (2361, 2.0, 4.0, 2900),  // Battleworn Hammer
        3 => (37, 1.0, 3.0, 2000),    // Worn Axe
        4 | 9 => (2092, 1.0, 2.0, 1600), // Worn Dagger
        5 | 7 => (36, 1.0, 3.0, 1900), // Worn Mace
        6 => (38632, 171.0, 256.0, 3600), // Greatsword of the Ebon Blade
        8 => (35, 2.0, 4.0, 2900),    // Bent Staff
        11 => (3661, 3.0, 5.0, 3000), // Handcrafted Staff
        _ => (25, 1.0, 3.0, 1900),
    };
    ArmeDeDepart { entree, degats_min, degats_max, delai_ms }
}

pub fn statistiques(classe: u8, niveau: u8) -> Statistiques {
    let n = niveau.max(1) as f32 - 1.0;
    let (base, croissance): ([f32; 5], [f32; 5]) = match classe {
        1 => ([23.0, 20.0, 22.0, 20.0, 20.0], [2.0, 1.0, 1.5, 0.3, 0.5]),
        2 => ([22.0, 20.0, 22.0, 20.0, 21.0], [1.8, 0.8, 1.4, 0.8, 1.0]),
        3 => ([20.0, 23.0, 21.0, 20.0, 20.0], [0.8, 2.0, 1.2, 0.6, 0.8]),
        4 => ([21.0, 23.0, 21.0, 20.0, 20.0], [1.2, 2.0, 1.1, 0.4, 0.6]),
        5 => ([20.0, 20.0, 20.0, 23.0, 22.0], [0.4, 0.5, 0.8, 1.8, 1.8]),
        6 => ([23.0, 20.0, 22.0, 20.0, 20.0], [2.2, 1.1, 1.6, 0.3, 0.5]),
        7 => ([21.0, 20.0, 21.0, 22.0, 21.0], [1.4, 0.8, 1.3, 1.4, 1.4]),
        8 => ([20.0, 20.0, 20.0, 23.0, 22.0], [0.3, 0.4, 0.7, 2.0, 1.6]),
        9 => ([20.0, 20.0, 21.0, 22.0, 22.0], [0.5, 0.6, 1.0, 1.8, 1.5]),
        _ => ([20.0, 20.0, 21.0, 22.0, 22.0], [1.0, 1.0, 1.2, 1.5, 1.5]),
    };
    let v = |i: usize| (base[i] + croissance[i] * n).round() as u32;
    let (force, agilite, endurance, intelligence, esprit) = (v(0), v(1), v(2), v(3), v(4));
    let niveau = niveau.max(1) as u32;
    let armure_de_classe = match classe {
        1 | 2 | 6 => 8 * niveau,
        3 | 7 => 5 * niveau,
        4 | 11 => 3 * niveau,
        _ => 2 * niveau,
    };
    let armure = 2 * agilite + armure_de_classe;
    let puissance_d_attaque = match classe {
        1 | 2 | 6 => (niveau * 3 + force * 2).saturating_sub(20),
        3 | 4 => (niveau * 2 + force + agilite).saturating_sub(20),
        7 | 11 => (niveau * 2 + force * 2).saturating_sub(20),
        _ => force.saturating_sub(10),
    };
    let arme = arme_de_depart(classe);
    let bonus = puissance_d_attaque as f32 / 14.0 * arme.delai_ms as f32 / 1000.0;
    Statistiques {
        force,
        agilite,
        endurance,
        intelligence,
        esprit,
        armure,
        puissance_d_attaque,
        degats_min: arme.degats_min + bonus,
        degats_max: arme.degats_max + bonus,
        delai_ms: arme.delai_ms,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Courrier {
    pub id: u32,
    pub expediteur: u64,
    pub sujet: String,
    pub corps: String,
    pub argent: u32,
    pub lu: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueteEnCours {
    pub id: u32,
    pub terminee: bool,
    /// Progression des quatre cibles.
    #[serde(default)]
    pub comptes: [u16; 4],
}

pub const EMPLACEMENTS_DE_JOURNAL: usize = 25;

/// Experience pour passer du niveau donne au suivant (formule du jeu jusqu'au niveau 59, arrondie
/// a la centaine ; prolongee telle quelle au-dela, ou les vraies tables different).
pub fn xp_pour_le_niveau(niveau: u32) -> u32 {
    let n = niveau.max(1);
    let difference = match n {
        0..=28 => 0,
        29 => 1,
        30 => 3,
        31 => 6,
        _ => 5 * (n - 30),
    };
    let brut = (8 * n + difference) * (45 + 5 * n);
    ((brut + 50) / 100) * 100
}

/// Points de vie d'un joueur a un niveau (approximation lineaire).
pub fn vie_du_joueur(niveau: u8) -> u32 {
    50 + 10 * niveau as u32
}

impl Personnage {
    /// Un personnage sans rien, pour les tests et les bots (`..Personnage::vide()`).
    pub fn vide() -> Self {
        Self {
            guid: 0, nom: String::new(), race: 1, classe: 1, genre: 0, peau: 0, visage: 0, coiffure: 0, couleur_des_cheveux: 0, pilosite: 0,
            niveau: 1, carte: 0, zone: 0, x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, xp: 0, argent: 0, quetes: Vec::new(), quetes_terminees: Vec::new(),
            amis: Vec::new(), ignores: Vec::new(), guilde: false, courriers: Vec::new(), temps_joue: 0, tutoriels: [0; 8], aires_explorees: Vec::new(), sac: Vec::new(), munitions: 0, compte: String::new(), nom_du_familier: String::new(), familier_entree: 0, familier_modele: 0, a_la_connexion: 0, noms_declines: Vec::new(),
            banque: Vec::new(), sacs_de_banque: Vec::new(), sacs_de_banque_achetes: 0,
        }
    }

    /// Ajoute de l'experience et monte de niveau tant qu'il le faut ; renvoie les niveaux gagnes.
    pub fn gagner_de_l_xp(&mut self, xp: u32) -> Vec<u8> {
        let mut niveaux = Vec::new();
        self.xp = self.xp.saturating_add(xp);
        while self.niveau < 80 && self.xp >= xp_pour_le_niveau(self.niveau as u32) {
            self.xp -= xp_pour_le_niveau(self.niveau as u32);
            self.niveau += 1;
            niveaux.push(self.niveau);
        }
        niveaux
    }

    pub fn emplacement_de_la_quete(&self, id: u32) -> Option<usize> {
        self.quetes.iter().position(|q| q.id == id)
    }
}

/// Position de depart d'une race (carte, zone, x, y, z, orientation), valeurs de `playercreateinfo`.
pub fn position_de_depart(race: u8) -> (u32, u32, f32, f32, f32, f32) {
    match race {
        2 | 8 => (1, 14, -618.518, -4251.67, 38.718, 0.0),      // orc, troll : Durotar
        3 | 7 => (0, 1, -6240.32, 331.033, 382.758, 6.17716),   // nain, gnome : Dun Morogh
        4 => (1, 141, 10311.3, 832.463, 1326.41, 5.69632),      // elfe de la nuit : Teldrassil
        5 => (0, 85, 1676.35, 1677.45, 121.67, 2.70526),        // mort-vivant : Tirisfal
        6 => (1, 215, -2917.58, -257.98, 52.9968, 0.0),         // tauren : Mulgore
        10 => (530, 3430, 10349.6, -6357.29, 33.4026, 5.31605), // elfe de sang : Eversong
        11 => (530, 3524, -3961.64, -13931.2, 100.615, 2.08364), // draenei : Azuremyst
        _ => (0, 12, -8949.95, -132.493, 83.5312, 0.0),         // humain : Elwynn
    }
}

/// `CreatureDisplayInfo` du corps nu par race et genre (0 masculin, 1 feminin).
pub fn modele_de_race(race: u8, genre: u8) -> u32 {
    let (masculin, feminin) = match race {
        2 => (51, 52),
        3 => (53, 54),
        4 => (55, 56),
        5 => (57, 58),
        6 => (59, 60),
        7 => (1563, 1564),
        8 => (1478, 1479),
        10 => (15476, 15475),
        11 => (16125, 16126),
        _ => (49, 50),
    };
    if genre == 1 { feminin } else { masculin }
}

/// `FactionTemplate` du joueur par race.
pub fn faction_de_race(race: u8) -> u32 {
    match race {
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 5,
        6 => 6,
        7 => 115,
        8 => 116,
        10 => 1610,
        11 => 1629,
        _ => 1,
    }
}

/// Type de ressource (octet haut de `UNIT_FIELD_BYTES_0`) par classe : 0 mana, 1 rage, 3 energie, 6 puissance runique.
pub fn ressource_de_classe(classe: u8) -> u8 {
    match classe {
        1 => 1,
        4 => 3,
        6 => 6,
        _ => 0,
    }
}

pub struct Personnages {
    chemin: PathBuf,
    pub liste: Vec<Personnage>,
}

impl Personnages {
    /// TSK-1157 : le profil du mode survie, a cote de ce fichier.
    pub fn chemin_du_profil_de_survie(&self) -> PathBuf {
        self.chemin.with_file_name("survie_profil.json")
    }

    /// Charge le fichier s'il existe, sinon une liste vide (le fichier est cree a la premiere sauvegarde).
    pub fn charger(chemin: &Path) -> Self {
        let liste = std::fs::read_to_string(chemin)
            .ok()
            .and_then(|texte| serde_json::from_str(&texte).ok())
            .unwrap_or_default();
        Self { chemin: chemin.to_path_buf(), liste }
    }

    pub fn sauver(&self) -> std::io::Result<()> {
        if let Some(parent) = self.chemin.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let texte = serde_json::to_string_pretty(&self.liste).map_err(std::io::Error::other)?;
        std::fs::write(&self.chemin, texte)
    }

    pub fn par_guid(&self, guid: u64) -> Option<&Personnage> {
        self.liste.iter().find(|p| p.guid == guid)
    }

    pub fn par_guid_mut(&mut self, guid: u64) -> Option<&mut Personnage> {
        self.liste.iter_mut().find(|p| p.guid == guid)
    }

    /// Cree un personnage au point de depart de sa race. Codes de `SMSG_CHAR_CREATE` :
    /// 0x2F succes, 0x32 nom deja pris, 0x31 echec (nom vide ou trop long).
    pub fn creer(&mut self, nom: &str, race: u8, classe: u8, genre: u8, apparence: [u8; 5]) -> Result<u64, u8> {
        self.creer_pour("", nom, race, classe, genre, apparence)
    }

    /// TSK-990 : creation pour un compte donne.
    /// TSK-998 : un nom valide (2 a 12 lettres), capitalise ; `Err(code ResponseCodes)` sinon ; un
    /// nom deja porte par un autre personnage que `sauf` est refuse.
    fn nom_propre(&self, nom: &str, sauf: Option<u64>) -> Result<String, u8> {
        let nom = nom.trim();
        if nom.is_empty() {
            return Err(0x59);
        }
        if nom.chars().count() < 2 {
            return Err(0x5A);
        }
        if nom.chars().count() > 12 {
            return Err(0x5B);
        }
        if !nom.chars().all(|c| c.is_alphabetic()) {
            return Err(0x5C);
        }
        if self.liste.iter().any(|p| p.nom.eq_ignore_ascii_case(nom) && Some(p.guid) != sauf) {
            return Err(0x32);
        }
        let mut lettres = nom.chars();
        Ok(lettres.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default() + &lettres.as_str().to_lowercase())
    }

    /// TSK-998 : `CMSG_CHAR_RENAME` : le personnage du compte marque a renommer prend `nom`.
    pub fn renommer(&mut self, compte: &str, guid: u64, nom: &str) -> Result<String, u8> {
        let autorise = self.du_compte(compte).any(|p| p.guid == guid && p.a_la_connexion & A_LA_CONNEXION_RENOMMER != 0);
        if !autorise {
            return Err(0x30);
        }
        let nom = self.nom_propre(nom, Some(guid))?;
        let p = self.par_guid_mut(guid).ok_or(0x30)?;
        p.nom = nom.clone();
        p.a_la_connexion &= !A_LA_CONNEXION_RENOMMER;
        Ok(nom)
    }

    /// TSK-998 : `CMSG_CHAR_CUSTOMIZE` : nouvelle apparence (sexe, peau, visage, coiffure, couleur,
    /// pilosite) et eventuellement nouveau nom, pour un personnage marque a personnaliser.
    pub fn personnaliser(&mut self, compte: &str, guid: u64, nom: &str, apparence: [u8; 6]) -> Result<String, u8> {
        let autorise = self.du_compte(compte).any(|p| p.guid == guid && p.a_la_connexion & A_LA_CONNEXION_PERSONNALISER != 0);
        if !autorise {
            return Err(0x30);
        }
        let nom = self.nom_propre(nom, Some(guid))?;
        let p = self.par_guid_mut(guid).ok_or(0x30)?;
        p.nom = nom.clone();
        p.genre = apparence[0].min(1);
        p.peau = apparence[1];
        p.visage = apparence[2];
        p.coiffure = apparence[3];
        p.couleur_des_cheveux = apparence[4];
        p.pilosite = apparence[5];
        p.a_la_connexion &= !A_LA_CONNEXION_PERSONNALISER;
        Ok(nom)
    }

    /// TSK-998 : changement de faction (`faction` vrai : la nouvelle race est de l'autre camp) ou
    /// de race (meme camp) : race, apparence et nom ; le personnage repart de son point de depart.
    pub fn changer_de_race(&mut self, compte: &str, guid: u64, faction: bool, nom: &str, apparence: [u8; 6], race: u8) -> Result<String, u8> {
        let service = if faction { A_LA_CONNEXION_FACTION } else { A_LA_CONNEXION_RACE };
        let Some(ancienne) = self.du_compte(compte).find(|p| p.guid == guid && p.a_la_connexion & service != 0).map(|p| p.race) else {
            return Err(0x30);
        };
        if !matches!(race, 1..=8 | 10 | 11) || race == ancienne || (est_alliance(race) != est_alliance(ancienne)) != faction {
            return Err(0x30);
        }
        let nom = self.nom_propre(nom, Some(guid))?;
        let p = self.par_guid_mut(guid).ok_or(0x30)?;
        p.nom = nom.clone();
        p.race = race;
        p.genre = apparence[0].min(1);
        p.peau = apparence[1];
        p.visage = apparence[2];
        p.coiffure = apparence[3];
        p.couleur_des_cheveux = apparence[4];
        p.pilosite = apparence[5];
        let (carte, zone, x, y, z, orientation) = position_de_depart(race);
        p.carte = carte;
        p.zone = zone;
        p.x = x;
        p.y = y;
        p.z = z;
        p.orientation = orientation;
        p.a_la_connexion &= !service;
        Ok(nom)
    }

    pub fn creer_pour(&mut self, compte: &str, nom: &str, race: u8, classe: u8, genre: u8, apparence: [u8; 5]) -> Result<u64, u8> {
        let nom = nom.trim();
        if nom.is_empty() || nom.len() > 12 || !nom.chars().all(|c| c.is_alphabetic()) {
            return Err(0x31);
        }
        if self.liste.iter().any(|p| p.nom.eq_ignore_ascii_case(nom)) {
            return Err(0x32);
        }
        let guid = self.liste.iter().map(|p| p.guid).max().unwrap_or(0) + 1;
        let (carte, zone, x, y, z, orientation) = position_de_depart(race);
        let mut lettres = nom.chars();
        let nom = match lettres.next() {
            Some(premiere) => premiere.to_uppercase().collect::<String>() + &lettres.as_str().to_lowercase(),
            None => return Err(0x31),
        };
        self.liste.push(Personnage {
            guid,
            nom,
            race,
            classe,
            genre,
            peau: apparence[0],
            visage: apparence[1],
            coiffure: apparence[2],
            couleur_des_cheveux: apparence[3],
            pilosite: apparence[4],
            niveau: 1,
            carte,
            zone,
            x,
            y,
            z,
            orientation,
            xp: 0,
            argent: 0,
            quetes: Vec::new(),
            quetes_terminees: Vec::new(),
            amis: Vec::new(),
            ignores: Vec::new(),
            guilde: false,
            courriers: Vec::new(),
            temps_joue: 0,
            tutoriels: [0; 8],
            aires_explorees: Vec::new(),
            sac: Vec::new(),
            munitions: 0,
            compte: String::new(),
            nom_du_familier: String::new(),
            familier_entree: 0,
            familier_modele: 0,
            a_la_connexion: 0,
            noms_declines: Vec::new(),
            banque: Vec::new(),
            sacs_de_banque: Vec::new(),
            sacs_de_banque_achetes: 0,
        });
        if let Some(dernier) = self.liste.last_mut() {
            dernier.compte = compte.to_uppercase();
        }
        let _ = self.sauver();
        Ok(guid)
    }

    pub fn supprimer(&mut self, guid: u64) -> bool {
        let avant = self.liste.len();
        self.liste.retain(|p| p.guid != guid);
        let supprime = self.liste.len() != avant;
        if supprime {
            let _ = self.sauver();
        }
        supprime
    }

    /// Corps de `SMSG_CHAR_ENUM` au format 3.3.5a lu par `parse_char_enum` du client.
    pub fn char_enum(&self) -> Vec<u8> {
        self.char_enum_du_compte("")
    }

    /// TSK-990 : les personnages d'un compte (ceux sans compte sont a tout le monde).
    pub fn du_compte(&self, compte: &str) -> impl Iterator<Item = &Personnage> {
        let compte = compte.to_uppercase();
        self.liste.iter().filter(move |p| compte.is_empty() || p.compte.is_empty() || p.compte == compte)
    }

    pub fn char_enum_du_compte(&self, compte: &str) -> Vec<u8> {
        let liste: Vec<&Personnage> = self.du_compte(compte).collect();
        let mut p = Packet::new(0);
        p.write_u8(liste.len() as u8);
        for perso in liste {
            p.write_u64(perso.guid);
            p.write_string(&perso.nom);
            p.write_u8(perso.race);
            p.write_u8(perso.classe);
            p.write_u8(perso.genre);
            p.write_u8(perso.peau);
            p.write_u8(perso.visage);
            p.write_u8(perso.coiffure);
            p.write_u8(perso.couleur_des_cheveux);
            p.write_u8(perso.pilosite);
            p.write_u8(perso.niveau);
            p.write_u32(perso.zone);
            p.write_u32(perso.carte);
            p.write_f32(perso.x);
            p.write_f32(perso.y);
            p.write_f32(perso.z);
            p.write_u32(0); // guilde
            // TSK-998 : a renommer ; services payants disponibles.
            p.write_u32(if perso.a_la_connexion & A_LA_CONNEXION_RENOMMER != 0 { 0x4000 } else { 0 });
            let mut personnalisation = 0;
            if perso.a_la_connexion & A_LA_CONNEXION_PERSONNALISER != 0 {
                personnalisation |= 0x0000_0001;
            }
            if perso.a_la_connexion & A_LA_CONNEXION_FACTION != 0 {
                personnalisation |= 0x0001_0000;
            }
            if perso.a_la_connexion & A_LA_CONNEXION_RACE != 0 {
                personnalisation |= 0x0010_0000;
            }
            p.write_u32(personnalisation);
            p.write_u8(1); // premiere connexion
            p.write_u32(0); // familier : modele
            p.write_u32(0); // familier : niveau
            p.write_u32(0); // familier : famille
            for _ in 0..23 {
                p.write_u32(0); // modele
                p.write_u8(0); // emplacement
                p.write_u32(0); // enchantement
            }
        }
        p.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creation_sauvegarde_et_rechargement() {
        let dossier = std::env::temp_dir().join(format!("quest3d-serveur-personnages-{}", std::process::id()));
        let chemin = dossier.join("personnages.json");
        let mut personnages = Personnages::charger(&chemin);
        assert!(personnages.liste.is_empty());
        let guid = personnages.creer("brasseur", 3, 1, 0, [1, 2, 3, 4, 5]).unwrap();
        assert_eq!(personnages.creer("Brasseur", 1, 1, 0, [0; 5]), Err(0x32));
        assert_eq!(personnages.creer("", 1, 1, 0, [0; 5]), Err(0x31));
        let relu = Personnages::charger(&chemin);
        let perso = relu.par_guid(guid).unwrap();
        assert_eq!(perso.nom, "Brasseur");
        assert_eq!((perso.carte, perso.zone), (0, 1));
        let _ = std::fs::remove_dir_all(&dossier);
    }

    #[test]
    fn l_experience_suit_la_table_du_jeu() {
        assert_eq!(xp_pour_le_niveau(1), 400);
        assert_eq!(xp_pour_le_niveau(2), 900);
        assert_eq!(xp_pour_le_niveau(3), 1400);
        assert_eq!(xp_pour_le_niveau(10), 7600);
        let mut perso = Personnage {
            guid: 1, nom: "A".into(), race: 1, classe: 1, genre: 0, peau: 0, visage: 0, coiffure: 0, couleur_des_cheveux: 0,
            pilosite: 0, niveau: 1, carte: 0, zone: 12, x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, xp: 0, argent: 0,
            quetes: Vec::new(), quetes_terminees: Vec::new(), ..Personnage::vide()
        };
        assert_eq!(perso.gagner_de_l_xp(1350), vec![2, 3]);
        assert_eq!((perso.niveau, perso.xp), (3, 50));
    }
}
