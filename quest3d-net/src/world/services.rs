//! TSK-955 -- services du personnage : sertissage de gemmes, gestionnaire d'equipement,
//! barbier, donnees de compte (macros, reglages), avis de courrier, posture, heaume et
//! cape, fourreau, reparation, drapeau JcJ. Formats d'AzerothCore (`ItemHandler.cpp`,
//! `CharacterHandler.cpp`, `MiscHandler.cpp`, `MailHandler.cpp`, `WorldSession.cpp`).

use crate::packet::Packet;
use crate::world::opcodes::*;

/// Un jeu d'equipement (`SMSG_EQUIPMENT_SET_LIST` / `CMSG_EQUIPMENT_SET_SAVE`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JeuDEquipement {
    /// Guid du jeu (0 : nouveau).
    pub guid: u64,
    /// Indice 0..=9.
    pub index: u32,
    pub nom: String,
    pub icone: String,
    /// Objets par emplacement 0..=18 : guid, 1 pour un emplacement ignore, 0 pour vide.
    pub objets: [u64; 19],
}

/// Un courrier en attente (`MSG_QUERY_NEXT_MAIL_TIME`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CourrierEnAttente {
    pub expediteur: u64,
    /// Entree de la creature ou de l'hotel pour un courrier qui n'est pas d'un joueur.
    pub entree: u32,
    pub genre: u32,
    pub papeterie: u32,
    /// Secondes avant la livraison (negatif : deja livre).
    pub delai: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementService {
    /// `SMSG_SOCKET_GEMS_RESULT` : l'objet et ses trois enchantements de chasse.
    GemmesSerties { objet: u64, enchantements: [u32; 3] },
    /// `SMSG_EQUIPMENT_SET_LIST`.
    JeuxDEquipement(Vec<JeuDEquipement>),
    /// `SMSG_EQUIPMENT_SET_SAVED` : indice et guid attribue.
    JeuDEquipementEnregistre { index: u32, guid: u64 },
    /// `SMSG_EQUIPMENT_SET_USE_RESULT` : 0 reussi, sinon une erreur.
    JeuDEquipementUtilise(u8),
    /// `SMSG_ENABLE_BARBER_SHOP` : le joueur est assis sur la chaise.
    BarbierOuvert,
    /// `SMSG_BARBER_SHOP_RESULT` : 0 reussi, 1 pas assez d'argent, 2 pas sur la chaise.
    BarbierResultat(u32),
    /// `SMSG_ACCOUNT_DATA_TIMES` : heure du serveur, masque et horodatage par type (0..=7).
    HorodatagesDeCompte { heure: u32, masque: u32, heures: [u32; 8] },
    /// `SMSG_UPDATE_ACCOUNT_DATA` : un bloc, decompresse.
    DonneesDeCompte { genre: u32, heure: u32, texte: String },
    /// `SMSG_UPDATE_ACCOUNT_DATA_COMPLETE`.
    DonneesDeCompteEnregistrees(u32),
    /// `SMSG_RECEIVED_MAIL`.
    CourrierRecu,
    /// `MSG_QUERY_NEXT_MAIL_TIME` : delai du prochain, puis les courriers non lus.
    ProchainCourrier { delai: f32, courriers: Vec<CourrierEnAttente> },
    /// `SMSG_STANDSTATE_UPDATE` : 0 debout, 1 assis, 3 endormi, 7 agenouille.
    Posture(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrdreService {
    /// `CMSG_SOCKET_GEMS` : l'objet et les trois gemmes (0 : chasse inchangee).
    SertirGemmes { objet: u64, gemmes: [u64; 3] },
    EnregistrerJeuDEquipement(JeuDEquipement),
    /// `CMSG_EQUIPMENT_SET_USE` : par emplacement, (guid de l'objet, sac source, case source).
    UtiliserJeuDEquipement(Vec<(u64, u8, u8)>),
    SupprimerJeuDEquipement(u64),
    /// `CMSG_ALTER_APPEARANCE` : coiffure, couleur, pilosite, peau.
    Coiffer { coiffure: u32, couleur: u32, pilosite: u32, peau: u32 },
    DemanderDonneesDeCompte(u32),
    /// `CMSG_UPDATE_ACCOUNT_DATA` : type, heure, texte (compresse ici).
    EnvoyerDonneesDeCompte { genre: u32, heure: u32, texte: String },
    PretPourLesHorodatages,
    DemanderProchainCourrier,
    /// `CMSG_STANDSTATECHANGE`.
    Posture(u32),
    BasculerHeaume,
    BasculerCape,
    /// `CMSG_SET_SHEATHED` : 0 range, 1 melee, 2 distance.
    Fourreau(u32),
    /// `CMSG_REPAIR_ITEM` : le marchand, l'objet (0 : tout), banque de guilde.
    Reparer { marchand: u64, objet: u64, banque_de_guilde: bool },
    /// `CMSG_TOGGLE_PVP` : sans valeur, bascule.
    BasculerJcJ(Option<bool>),
}

/// Les opcodes que `parse_service` comprend.
pub const OPCODES_SERVICE: [u16; 12] = [
    SMSG_SOCKET_GEMS_RESULT,
    SMSG_EQUIPMENT_SET_LIST,
    SMSG_EQUIPMENT_SET_SAVED,
    SMSG_EQUIPMENT_SET_USE_RESULT,
    SMSG_ENABLE_BARBER_SHOP,
    SMSG_BARBER_SHOP_RESULT,
    SMSG_ACCOUNT_DATA_TIMES,
    SMSG_UPDATE_ACCOUNT_DATA,
    SMSG_UPDATE_ACCOUNT_DATA_COMPLETE,
    SMSG_RECEIVED_MAIL,
    MSG_QUERY_NEXT_MAIL_TIME,
    SMSG_STANDSTATE_UPDATE,
];

pub fn parse_service(opcode: u16, mut p: Packet) -> Option<EvenementService> {
    match opcode {
        SMSG_SOCKET_GEMS_RESULT => p.has_remaining(20).then(|| EvenementService::GemmesSerties {
            objet: p.read_u64(),
            enchantements: [p.read_u32(), p.read_u32(), p.read_u32()],
        }),
        SMSG_EQUIPMENT_SET_LIST => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut jeux = Vec::with_capacity(n.min(10));
            for _ in 0..n {
                if !p.has_full_packed_guid() {
                    break;
                }
                let guid = p.read_packed_guid();
                if !p.has_remaining(4) {
                    break;
                }
                let index = p.read_u32();
                let nom = p.read_string();
                let icone = p.read_string();
                let mut objets = [0u64; 19];
                for o in objets.iter_mut() {
                    if !p.has_full_packed_guid() {
                        break;
                    }
                    *o = p.read_packed_guid();
                }
                jeux.push(JeuDEquipement { guid, index, nom, icone, objets });
            }
            Some(EvenementService::JeuxDEquipement(jeux))
        }
        SMSG_EQUIPMENT_SET_SAVED => {
            if !p.has_remaining(5) {
                return None;
            }
            let index = p.read_u32();
            let guid = p.read_packed_guid();
            Some(EvenementService::JeuDEquipementEnregistre { index, guid })
        }
        SMSG_EQUIPMENT_SET_USE_RESULT => p.has_remaining(1).then(|| EvenementService::JeuDEquipementUtilise(p.read_u8())),
        SMSG_ENABLE_BARBER_SHOP => Some(EvenementService::BarbierOuvert),
        SMSG_BARBER_SHOP_RESULT => p.has_remaining(4).then(|| EvenementService::BarbierResultat(p.read_u32())),
        SMSG_ACCOUNT_DATA_TIMES => {
            if !p.has_remaining(9) {
                return None;
            }
            let heure = p.read_u32();
            p.read_u8();
            let masque = p.read_u32();
            let mut heures = [0u32; 8];
            for (i, h) in heures.iter_mut().enumerate() {
                if masque & (1 << i) != 0 && p.has_remaining(4) {
                    *h = p.read_u32();
                }
            }
            Some(EvenementService::HorodatagesDeCompte { heure, masque, heures })
        }
        SMSG_UPDATE_ACCOUNT_DATA => {
            if !p.has_remaining(20) {
                return None;
            }
            p.read_u64();
            let genre = p.read_u32();
            let heure = p.read_u32();
            let taille = p.read_u32() as usize;
            let comprime = p.read_bytes(p.remaining());
            let texte = if taille == 0 { String::new() } else { decompresser(&comprime, taille)? };
            Some(EvenementService::DonneesDeCompte { genre, heure, texte })
        }
        SMSG_UPDATE_ACCOUNT_DATA_COMPLETE => p.has_remaining(4).then(|| EvenementService::DonneesDeCompteEnregistrees(p.read_u32())),
        SMSG_RECEIVED_MAIL => Some(EvenementService::CourrierRecu),
        MSG_QUERY_NEXT_MAIL_TIME => {
            if !p.has_remaining(8) {
                return None;
            }
            let delai = p.read_f32();
            let n = p.read_u32() as usize;
            let mut courriers = Vec::with_capacity(n.min(50));
            for _ in 0..n {
                if !p.has_remaining(24) {
                    break;
                }
                courriers.push(CourrierEnAttente { expediteur: p.read_u64(), entree: p.read_u32(), genre: p.read_u32(), papeterie: p.read_u32(), delai: p.read_f32() });
            }
            Some(EvenementService::ProchainCourrier { delai, courriers })
        }
        SMSG_STANDSTATE_UPDATE => p.has_remaining(1).then(|| EvenementService::Posture(p.read_u8())),
        _ => None,
    }
}

fn decompresser(comprime: &[u8], taille: usize) -> Option<String> {
    use std::io::Read;
    let mut texte = Vec::with_capacity(taille.min(1 << 20));
    flate2::read::ZlibDecoder::new(comprime).take(1 << 20).read_to_end(&mut texte).ok()?;
    Some(String::from_utf8_lossy(&texte).into_owned())
}

fn compresser(texte: &str) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(texte.as_bytes());
    e.finish().unwrap_or_default()
}

pub fn construire_ordre_service(ordre: &OrdreService) -> Packet {
    match ordre {
        OrdreService::SertirGemmes { objet, gemmes } => {
            let mut p = Packet::new(CMSG_SOCKET_GEMS);
            p.write_u64(*objet);
            for g in gemmes {
                p.write_u64(*g);
            }
            p
        }
        OrdreService::EnregistrerJeuDEquipement(jeu) => {
            let mut p = Packet::new(CMSG_EQUIPMENT_SET_SAVE);
            p.write_packed_guid(jeu.guid);
            p.write_u32(jeu.index);
            p.write_string(&jeu.nom);
            p.write_string(&jeu.icone);
            for o in jeu.objets {
                p.write_packed_guid(o);
            }
            p
        }
        OrdreService::UtiliserJeuDEquipement(objets) => {
            let mut p = Packet::new(CMSG_EQUIPMENT_SET_USE);
            for i in 0..19 {
                let (guid, sac, case) = objets.get(i).copied().unwrap_or((0, 0xFF, 0xFF));
                p.write_packed_guid(guid);
                p.write_u8(sac);
                p.write_u8(case);
            }
            p
        }
        OrdreService::SupprimerJeuDEquipement(guid) => {
            let mut p = Packet::new(CMSG_EQUIPMENT_SET_DELETE);
            p.write_packed_guid(*guid);
            p
        }
        OrdreService::Coiffer { coiffure, couleur, pilosite, peau } => {
            let mut p = Packet::new(CMSG_ALTER_APPEARANCE);
            p.write_u32(*coiffure);
            p.write_u32(*couleur);
            p.write_u32(*pilosite);
            p.write_u32(*peau);
            p
        }
        OrdreService::DemanderDonneesDeCompte(genre) => {
            let mut p = Packet::new(CMSG_REQUEST_ACCOUNT_DATA);
            p.write_u32(*genre);
            p
        }
        OrdreService::EnvoyerDonneesDeCompte { genre, heure, texte } => {
            let mut p = Packet::new(CMSG_UPDATE_ACCOUNT_DATA);
            p.write_u32(*genre);
            p.write_u32(*heure);
            p.write_u32(texte.len() as u32);
            if !texte.is_empty() {
                p.write_bytes(&compresser(texte));
            }
            p
        }
        OrdreService::PretPourLesHorodatages => Packet::new(CMSG_READY_FOR_ACCOUNT_DATA_TIMES),
        OrdreService::DemanderProchainCourrier => Packet::new(MSG_QUERY_NEXT_MAIL_TIME),
        OrdreService::Posture(etat) => {
            let mut p = Packet::new(CMSG_STANDSTATECHANGE);
            p.write_u32(*etat);
            p
        }
        OrdreService::BasculerHeaume => Packet::new(CMSG_SHOWING_HELM),
        OrdreService::BasculerCape => Packet::new(CMSG_SHOWING_CLOAK),
        OrdreService::Fourreau(etat) => {
            let mut p = Packet::new(CMSG_SET_SHEATHED);
            p.write_u32(*etat);
            p
        }
        OrdreService::Reparer { marchand, objet, banque_de_guilde } => {
            let mut p = Packet::new(CMSG_REPAIR_ITEM);
            p.write_u64(*marchand);
            p.write_u64(*objet);
            p.write_u8(u8::from(*banque_de_guilde));
            p
        }
        OrdreService::BasculerJcJ(valeur) => {
            let mut p = Packet::new(CMSG_TOGGLE_PVP);
            if let Some(v) = valeur {
                p.write_u8(u8::from(*v));
            }
            p
        }
    }
}

#[cfg(test)]
mod tests_tsk955 {
    use super::*;

    #[test]
    fn jeux_d_equipement_aller_retour() {
        let jeu = JeuDEquipement { guid: 7, index: 2, nom: "Tank".into(), icone: "INV_Shield_04".into(), objets: [3; 19] };
        let ordre = construire_ordre_service(&OrdreService::EnregistrerJeuDEquipement(jeu.clone()));
        assert_eq!(ordre.opcode, CMSG_EQUIPMENT_SET_SAVE);
        let mut p = Packet::new(SMSG_EQUIPMENT_SET_LIST);
        p.write_u32(1);
        p.write_bytes(&ordre.data);
        assert_eq!(parse_service(SMSG_EQUIPMENT_SET_LIST, p), Some(EvenementService::JeuxDEquipement(vec![jeu])));
        let ordre = construire_ordre_service(&OrdreService::UtiliserJeuDEquipement(vec![(5, 0xFF, 3)]));
        assert_eq!(ordre.data.len(), 19 * 3 + 1);
        let mut p = Packet::new(SMSG_EQUIPMENT_SET_SAVED);
        p.write_u32(2);
        p.write_packed_guid(7);
        assert_eq!(parse_service(SMSG_EQUIPMENT_SET_SAVED, p), Some(EvenementService::JeuDEquipementEnregistre { index: 2, guid: 7 }));
    }

    #[test]
    fn donnees_de_compte_compressees() {
        let ordre = construire_ordre_service(&OrdreService::EnvoyerDonneesDeCompte { genre: 4, heure: 10, texte: "MACRO 1 \"Test\" INV_Misc_QuestionMark\n/say coucou\nEND\n".into() });
        assert_eq!(ordre.opcode, CMSG_UPDATE_ACCOUNT_DATA);
        let mut p = Packet::new(SMSG_UPDATE_ACCOUNT_DATA);
        p.write_u64(0x42);
        p.write_bytes(&ordre.data);
        let Some(EvenementService::DonneesDeCompte { genre, heure, texte }) = parse_service(SMSG_UPDATE_ACCOUNT_DATA, p) else { panic!() };
        assert_eq!((genre, heure), (4, 10));
        assert!(texte.starts_with("MACRO 1 \"Test\""));
        let mut p = Packet::new(SMSG_ACCOUNT_DATA_TIMES);
        p.write_u32(1000);
        p.write_u8(1);
        p.write_u32(0x15);
        for h in [11, 12, 13] {
            p.write_u32(h);
        }
        assert_eq!(parse_service(SMSG_ACCOUNT_DATA_TIMES, p), Some(EvenementService::HorodatagesDeCompte { heure: 1000, masque: 0x15, heures: [11, 0, 12, 0, 13, 0, 0, 0] }));
    }

    #[test]
    fn gemmes_courrier_et_divers() {
        let mut p = Packet::new(SMSG_SOCKET_GEMS_RESULT);
        p.write_u64(9);
        for e in [3521, 0, 3520] {
            p.write_u32(e);
        }
        assert_eq!(parse_service(SMSG_SOCKET_GEMS_RESULT, p), Some(EvenementService::GemmesSerties { objet: 9, enchantements: [3521, 0, 3520] }));
        let o = construire_ordre_service(&OrdreService::SertirGemmes { objet: 9, gemmes: [1, 0, 2] });
        assert_eq!((o.opcode, o.data.len()), (CMSG_SOCKET_GEMS, 32));
        let mut p = Packet::new(MSG_QUERY_NEXT_MAIL_TIME);
        p.write_f32(0.0);
        p.write_u32(1);
        p.write_u64(0x42);
        p.write_u32(0);
        p.write_u32(0);
        p.write_u32(41);
        p.write_f32(-5.0);
        let Some(EvenementService::ProchainCourrier { courriers, .. }) = parse_service(MSG_QUERY_NEXT_MAIL_TIME, p) else { panic!() };
        assert_eq!((courriers.len(), courriers[0].expediteur, courriers[0].papeterie), (1, 0x42, 41));
        let o = construire_ordre_service(&OrdreService::Reparer { marchand: 1, objet: 0, banque_de_guilde: false });
        assert_eq!((o.opcode, o.data.len()), (CMSG_REPAIR_ITEM, 17));
        assert_eq!(construire_ordre_service(&OrdreService::BasculerJcJ(None)).data.len(), 0);
        assert_eq!(construire_ordre_service(&OrdreService::Posture(1)).data, vec![1, 0, 0, 0]);
    }
}
