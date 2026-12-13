//! TSK-992 -- le familier du serveur local : un loup accompagne tout chasseur (classe 3) des son
//! entree en jeu. Il apparait comme une creature `HIGHGUID_PET` rattachee a son maitre
//! (`UNIT_FIELD_SUMMONEDBY`, `UNIT_FIELD_CREATEDBY`, `UNIT_FIELD_PETNUMBER`), le maitre porte son GUID
//! dans `UNIT_FIELD_SUMMON`, la barre `SMSG_PET_SPELLS` propose les ordres (attaquer, suivre, rester)
//! et les postures. Il suit son maitre par `SMSG_MONSTER_MOVE`, repond a `CMSG_PET_NAME_QUERY`,
//! `CMSG_PET_RENAME` (`SMSG_PET_NAME_INVALID` si le nom est refuse), `CMSG_PET_ACTION`
//! (`SMSG_PET_MODE`, `SMSG_PET_ACTION_SOUND`, `SMSG_PET_ACTION_FEEDBACK`) et `CMSG_PET_ABANDON`
//! (`SMSG_PET_DISMISS_SOUND`, destruction, barre videe).

use std::time::Instant;

use quest3d_net::packet::Packet;
use quest3d_net::world::familier::{self as net, ACT_COMMAND, ACT_ENABLED, ACT_REACTION, COMMANDE_ATTAQUER, COMMANDE_RESTER, COMMANDE_SUIVRE, REACTION_AGRESSIF, REACTION_DEFENSIF, REACTION_PASSIF};
use quest3d_net::world::opcodes;

use crate::peuplement::{champs::*, paquet_de_deplacement, paquet_de_valeurs, Champs};
use crate::personnages::Personnage;
use crate::quetes::Envoi;

pub const HIGHGUID_PET: u64 = 0xF140;
const TYPEID_UNIT: u8 = 3;
const TYPEMASK_UNIT: u32 = 0x01 | 0x08;
const UPDATETYPE_CREATE_OBJECT: u8 = 0x02;
const UPDATEFLAG_LIVING: u16 = 0x0020;
const UNIT_FIELD_SUMMON: u32 = 8;
const UNIT_FIELD_SUMMONEDBY: u32 = 14;
const UNIT_FIELD_CREATEDBY: u32 = 16;
const UNIT_FIELD_PETNUMBER: u32 = 75;
const UNIT_FLAG_PLAYER_CONTROLLED: u32 = 0x0008;
const UNIT_FLAG_PET_IN_COMBAT: u32 = 0x0800;
/// `CLASS_HUNTER`.
const CLASSE_CHASSEUR: u8 = 3;
/// Loup des bois malade (`creature_template` 299) : le compagnon de depart du chasseur humain.
const ENTREE_DU_LOUP: u32 = 299;
const MODELE_DU_LOUP: u32 = 31049;
const FAMILLE_LOUP: u16 = 1;
/// Morsure (sort 17253), le seul sort du loup de depart.
const SORT_MORSURE: u32 = 17253;
/// Distance de suivi : le familier se place a `RAYON_DE_SUIVI` yards derriere son maitre.
const RAYON_DE_SUIVI: f32 = 2.5;
const SEUIL_DE_SUIVI: f32 = 4.0;
const VITESSE_DE_COURSE: f32 = 8.0;
const CADENCE_DE_MORSURE: std::time::Duration = std::time::Duration::from_millis(2000);
/// TSK-992 suite 2 : Apprivoiser une bete (sort 1515) et `PetTameFailureReason`.
pub const SORT_APPRIVOISER: u32 = 1515;
pub const APPRIVOISEMENT_PAS_APPRIVOISABLE: u8 = 4;
pub const APPRIVOISEMENT_DEJA_UN_FAMILIER: u8 = 5;
pub const APPRIVOISEMENT_PAS_CHASSEUR: u8 = 6;
pub const APPRIVOISEMENT_NIVEAU_TROP_HAUT: u8 = 9;
pub const APPRIVOISEMENT_MORTE: u8 = 10;
const TYPE_BETE: u32 = 1;
/// `SoundEntries` du loup qui s'en va (`PetDismissSound`).
const SON_DE_RENVOI: u32 = 8565;
/// Codes `PET_NAME_*` (`PetNameInvalidReason`).
const NOM_INVALIDE: u32 = 1;
const NOM_TROP_COURT: u32 = 3;
const NOM_TROP_LONG: u32 = 4;
/// Messages `SMSG_PET_ACTION_FEEDBACK`.
const RETOUR_CIBLE_MORTE: u8 = 1;
const RETOUR_PAS_DE_CHEMIN: u8 = 2;

#[derive(Debug, Clone)]
pub struct Familier {
    pub guid: u64,
    pub numero: u32,
    pub nom: String,
    /// TSK-992 suite 2 : entree et modele de la bete (le loup de depart par defaut).
    pub entree: u32,
    pub modele: u32,
    pub position: (f32, f32, f32),
    pub niveau: u8,
    pub vie: u32,
    pub commande: u8,
    pub posture: u8,
    /// Cible de l'ordre d'attaque en cours, s'il y en a une.
    pub cible: Option<u64>,
    /// TSK-997 : les dix cases de la barre, modifiables par `CMSG_PET_SET_ACTION`.
    pub boutons: [u32; 10],
    numero_de_deplacement: u32,
    arrivee: Instant,
    /// TSK-992 suite : prochain coup sur la cible.
    prochaine_morsure: Instant,
}

impl Familier {
    /// Le compagnon du personnage s'il en a un (chasseur), place a cote de lui.
    pub fn pour(perso: &Personnage) -> Option<Familier> {
        let (entree, modele) = if perso.familier_entree != 0 && perso.familier_modele != 0 { (perso.familier_entree, perso.familier_modele) } else { (ENTREE_DU_LOUP, MODELE_DU_LOUP) };
        (perso.classe == CLASSE_CHASSEUR).then(|| Familier {
            guid: HIGHGUID_PET << 48 | (entree as u64) << 24 | (perso.guid & 0xFF_FFFF),
            numero: (perso.guid & 0xFFFF_FFFF) as u32,
            nom: if perso.nom_du_familier.is_empty() { "Loup".into() } else { perso.nom_du_familier.clone() },
            entree,
            modele,
            position: (perso.x - RAYON_DE_SUIVI, perso.y, perso.z),
            niveau: perso.niveau,
            vie: 20 + 8 * perso.niveau as u32,
            commande: COMMANDE_SUIVRE as u8,
            posture: REACTION_DEFENSIF as u8,
            cible: None,
            boutons: boutons_de_depart(),
            numero_de_deplacement: 0,
            arrivee: Instant::now(),
            prochaine_morsure: Instant::now(),
        })
    }

    /// TSK-992 suite 2 : Apprivoiser une bete sur `c` : la bete devient le familier (son entree, son
    /// modele, son nom), ou la raison du refus (`SMSG_PET_TAME_FAILURE`).
    pub fn apprivoiser(perso: &Personnage, c: &crate::base::CreaturePosee, nom: &str, deja_un_familier: bool, vivante: bool) -> Result<Familier, u8> {
        if perso.classe != CLASSE_CHASSEUR {
            return Err(APPRIVOISEMENT_PAS_CHASSEUR);
        }
        if deja_un_familier {
            return Err(APPRIVOISEMENT_DEJA_UN_FAMILIER);
        }
        if c.type_de_creature != TYPE_BETE {
            return Err(APPRIVOISEMENT_PAS_APPRIVOISABLE);
        }
        if !vivante {
            return Err(APPRIVOISEMENT_MORTE);
        }
        if c.niveau_min > perso.niveau {
            return Err(APPRIVOISEMENT_NIVEAU_TROP_HAUT);
        }
        let mut f = Familier::pour(perso).ok_or(APPRIVOISEMENT_PAS_CHASSEUR)?;
        f.entree = c.entree;
        f.modele = c.modele;
        f.guid = HIGHGUID_PET << 48 | (c.entree as u64) << 24 | (perso.guid & 0xFF_FFFF);
        f.nom = if nom.is_empty() { "Bete".into() } else { nom.to_string() };
        f.position = (c.x, c.y, c.z);
        f.niveau = c.niveau_min.max(1);
        f.vie = 20 + 8 * f.niveau as u32;
        Ok(f)
    }

    /// `SMSG_PET_TAME_FAILURE` : la raison du refus.
    pub fn paquet_d_echec_d_apprivoisement(raison: u8) -> Envoi {
        (opcodes::SMSG_PET_TAME_FAILURE, vec![raison])
    }

    /// `SMSG_UPDATE_OBJECT` : le familier et, dans le meme paquet, le `UNIT_FIELD_SUMMON` du maitre.
    pub fn bloc_de_creation(&self, maitre: u64) -> Vec<u8> {
        let mut p = Packet::new(0);
        p.write_u32(2);
        p.write_u8(UPDATETYPE_CREATE_OBJECT);
        p.write_packed_guid(self.guid);
        p.write_u8(TYPEID_UNIT);
        p.write_u16(UPDATEFLAG_LIVING);
        p.write_u32(0);
        p.write_u16(0);
        p.write_u32(0);
        p.write_f32(self.position.0);
        p.write_f32(self.position.1);
        p.write_f32(self.position.2);
        p.write_f32(0.0);
        p.write_u32(0);
        for vitesse in [2.5, VITESSE_DE_COURSE, 4.5, 4.722, 2.5, 7.0, 4.5, std::f32::consts::PI, std::f32::consts::PI] {
            p.write_f32(vitesse);
        }
        let mut champs = Champs::nouveau();
        champs.poser(OBJECT_FIELD_GUID, self.guid as u32);
        champs.poser(OBJECT_FIELD_GUID + 1, (self.guid >> 32) as u32);
        champs.poser(OBJECT_FIELD_TYPE, TYPEMASK_UNIT);
        champs.poser(OBJECT_FIELD_ENTRY, self.entree);
        champs.poser_f32(OBJECT_FIELD_SCALE_X, 1.0);
        champs.poser(UNIT_FIELD_SUMMONEDBY, maitre as u32);
        champs.poser(UNIT_FIELD_SUMMONEDBY + 1, (maitre >> 32) as u32);
        champs.poser(UNIT_FIELD_CREATEDBY, maitre as u32);
        champs.poser(UNIT_FIELD_CREATEDBY + 1, (maitre >> 32) as u32);
        // Classe guerrier, ressource concentration (2).
        champs.poser(UNIT_FIELD_BYTES_0, 1 << 8 | 2 << 24);
        champs.poser(UNIT_FIELD_HEALTH, self.vie);
        champs.poser(UNIT_FIELD_MAXHEALTH, self.vie);
        champs.poser(UNIT_FIELD_POWER1, 100);
        champs.poser(UNIT_FIELD_MAXPOWER1, 100);
        champs.poser(UNIT_FIELD_LEVEL, self.niveau as u32);
        champs.poser(UNIT_FIELD_FACTIONTEMPLATE, 1);
        champs.poser(UNIT_FIELD_FLAGS, UNIT_FLAG_PLAYER_CONTROLLED);
        champs.poser(UNIT_FIELD_BASEATTACKTIME, 2000);
        champs.poser_f32(UNIT_FIELD_BOUNDINGRADIUS, 0.389);
        champs.poser_f32(UNIT_FIELD_COMBATREACH, 1.5);
        champs.poser(UNIT_FIELD_DISPLAYID, self.modele);
        champs.poser(UNIT_FIELD_NATIVEDISPLAYID, self.modele);
        champs.poser(UNIT_FIELD_PETNUMBER, self.numero);
        champs.poser(UNIT_DYNAMIC_FLAGS, 0);
        champs.poser(UNIT_NPC_FLAGS, 0);
        champs.ecrire(&mut p);
        // Le maitre : son `UNIT_FIELD_SUMMON`.
        let mut maitre_champs = Champs::nouveau();
        maitre_champs.poser(UNIT_FIELD_SUMMON, self.guid as u32);
        maitre_champs.poser(UNIT_FIELD_SUMMON + 1, (self.guid >> 32) as u32);
        let valeurs = paquet_de_valeurs(maitre, &maitre_champs);
        p.write_bytes(&valeurs[4..]);
        p.data
    }

    /// `SMSG_PET_SPELLS` : barre d'ordres (attaquer, suivre, rester), Morsure, postures.
    pub fn barre(&self) -> Envoi {
        let mut p = Packet::new(0);
        p.write_u64(self.guid);
        p.write_u16(FAMILLE_LOUP);
        p.write_u32(0);
        p.write_u8(self.posture);
        p.write_u8(self.commande);
        p.write_u16(0);
        for b in self.boutons {
            p.write_u32(b);
        }
        p.write_u8(1);
        p.write_u32(SORT_MORSURE | (ACT_ENABLED as u32) << 24);
        p.write_u8(0);
        (opcodes::SMSG_PET_SPELLS, p.data)
    }

    /// TSK-997 : `CMSG_PET_SET_ACTION` : chaque paire `(position, bouton)` remplace une case (un sort
    /// inconnu du loup est refuse) ; la barre est renvoyee.
    pub fn placer(&mut self, paquet: &mut Packet) -> Vec<Envoi> {
        let Some((guid, cases)) = net::parse_pet_set_action(paquet) else { return Vec::new() };
        if guid != self.guid {
            return Vec::new();
        }
        for (position, bouton) in cases {
            let Some(case) = self.boutons.get_mut(position as usize) else { continue };
            let connu = bouton == 0 || matches!(net::bouton_type(bouton), ACT_COMMAND | ACT_REACTION) || net::bouton_id(bouton) == SORT_MORSURE;
            if connu {
                *case = bouton;
            }
        }
        vec![self.barre()]
    }

    /// TSK-997 : `CMSG_PET_STOP_ATTACK` : le familier lache sa cible et revient.
    pub fn arreter(&mut self) -> Vec<Envoi> {
        self.cible = None;
        self.commande = COMMANDE_SUIVRE as u8;
        let mut champs = Champs::nouveau();
        champs.poser(UNIT_FIELD_FLAGS, UNIT_FLAG_PLAYER_CONTROLLED);
        vec![(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(self.guid, &champs)), self.mode()]
    }

    /// Barre videe (familier renvoye) : le paquet court de 8 octets.
    pub fn barre_vide(&self) -> Envoi {
        (opcodes::SMSG_PET_SPELLS, self.guid.to_le_bytes().to_vec())
    }

    /// Ce que le maitre recoit a l'entree en jeu ; le bloc de creation est aussi diffuse aux autres.
    pub fn a_l_entree(&self, maitre: u64) -> Vec<Envoi> {
        vec![(opcodes::SMSG_UPDATE_OBJECT, self.bloc_de_creation(maitre)), self.barre(), self.mode()]
    }

    pub fn mode(&self) -> Envoi {
        let mut p = Packet::new(0);
        p.write_u64(self.guid);
        p.write_u32(self.commande as u32 | (self.posture as u32) << 8);
        (opcodes::SMSG_PET_MODE, p.data)
    }

    /// Le familier court vers son maitre quand il s'en eloigne (ordre « suivre » seulement).
    pub fn suivre(&mut self, maitre: (f32, f32, f32), maintenant: Instant) -> Option<Envoi> {
        if self.commande != COMMANDE_SUIVRE as u8 || maintenant < self.arrivee {
            return None;
        }
        let (dx, dy) = (maitre.0 - self.position.0, maitre.1 - self.position.1);
        let distance = (dx * dx + dy * dy).sqrt();
        if distance < SEUIL_DE_SUIVI {
            return None;
        }
        let rapport = (distance - RAYON_DE_SUIVI) / distance;
        let arrivee = (self.position.0 + dx * rapport, self.position.1 + dy * rapport, maitre.2);
        let duree_ms = ((distance - RAYON_DE_SUIVI) / VITESSE_DE_COURSE * 1000.0).max(1.0) as u32;
        self.numero_de_deplacement = self.numero_de_deplacement.wrapping_add(1);
        let paquet = paquet_de_deplacement(self.guid, self.position, arrivee, duree_ms, self.numero_de_deplacement);
        self.position = arrivee;
        self.arrivee = maintenant + std::time::Duration::from_millis(duree_ms as u64);
        Some((opcodes::SMSG_MONSTER_MOVE, paquet))
    }

    /// TSK-992 suite : le familier court vers la cible qu'il attaque, jusqu'a la portee de melee.
    pub fn rejoindre(&mut self, cible: (f32, f32, f32), portee: f32, maintenant: Instant) -> Option<Envoi> {
        if maintenant < self.arrivee {
            return None;
        }
        let (dx, dy) = (cible.0 - self.position.0, cible.1 - self.position.1);
        let distance = (dx * dx + dy * dy).sqrt();
        if distance <= portee {
            return None;
        }
        let rapport = (distance - portee * 0.5) / distance;
        let arrivee = (self.position.0 + dx * rapport, self.position.1 + dy * rapport, cible.2);
        let duree_ms = ((distance - portee * 0.5) / VITESSE_DE_COURSE * 1000.0).max(1.0) as u32;
        self.numero_de_deplacement = self.numero_de_deplacement.wrapping_add(1);
        let paquet = paquet_de_deplacement(self.guid, self.position, arrivee, duree_ms, self.numero_de_deplacement);
        self.position = arrivee;
        self.arrivee = maintenant + std::time::Duration::from_millis(duree_ms as u64);
        Some((opcodes::SMSG_MONSTER_MOVE, paquet))
    }

    /// TSK-992 suite : degats d'une morsure si la cadence le permet (une toutes les deux secondes).
    pub fn mordre(&mut self, maintenant: Instant) -> Option<u32> {
        if maintenant < self.prochaine_morsure {
            return None;
        }
        self.prochaine_morsure = maintenant + CADENCE_DE_MORSURE;
        let base = 2 + 2 * self.niveau as u32;
        Some(base + (self.numero_de_deplacement % 3))
    }

    /// `CMSG_PET_NAME_QUERY` (numero, GUID) : le nom du familier.
    pub fn repondre_au_nom(&self, paquet: &mut Packet) -> Option<Envoi> {
        let numero = paquet.read_u32();
        let guid = paquet.read_u64();
        (numero == self.numero || guid == self.guid).then(|| {
            let r = net::build_pet_name_query_response(self.numero, &self.nom, 0);
            (r.opcode, r.data)
        })
    }

    /// `CMSG_PET_RENAME` (GUID, nom, declinaisons) : 2 a 12 lettres, sinon `SMSG_PET_NAME_INVALID`.
    pub fn renommer(&mut self, paquet: &mut Packet, maitre: u64) -> Vec<Envoi> {
        let guid = paquet.read_u64();
        let nom = paquet.read_string();
        if guid != self.guid {
            return Vec::new();
        }
        let raison = match nom.chars().count() {
            0 => Some(NOM_INVALIDE),
            1 => Some(NOM_TROP_COURT),
            n if n > 12 => Some(NOM_TROP_LONG),
            _ if !nom.chars().all(char::is_alphabetic) => Some(NOM_INVALIDE),
            _ => None,
        };
        if let Some(raison) = raison {
            let r = net::build_pet_name_invalid(raison);
            return vec![(r.opcode, r.data)];
        }
        let mut lettres = nom.chars();
        self.nom = lettres.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default() + &lettres.as_str().to_lowercase();
        // Le nom change : les clients le redemandent apres `UNIT_FIELD_PETNUMBER` reecrit.
        let mut champs = Champs::nouveau();
        champs.poser(UNIT_FIELD_PETNUMBER, self.numero);
        let r = net::build_pet_name_query_response(self.numero, &self.nom, 0);
        let _ = maitre;
        vec![(r.opcode, r.data), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(self.guid, &champs))]
    }

    /// `CMSG_PET_ACTION` (GUID, `id | type << 24`, cible) : ordres, postures, sort.
    /// `cible_vivante` dit si la cible est connue et vivante (`None` : inconnue).
    pub fn ordonner(&mut self, paquet: &mut Packet, cible_vivante: impl Fn(u64) -> Option<bool>) -> Vec<Envoi> {
        let guid = paquet.read_u64();
        let bouton = paquet.read_u32();
        let cible = paquet.read_u64();
        if guid != self.guid {
            return Vec::new();
        }
        let (id, type_) = (net::bouton_id(bouton), net::bouton_type(bouton));
        match type_ {
            ACT_COMMAND => match id {
                COMMANDE_ATTAQUER => match cible_vivante(cible) {
                    Some(true) => {
                        self.cible = Some(cible);
                        let son = net::build_pet_action_sound(self.guid, 1);
                        let mut champs = Champs::nouveau();
                        champs.poser(UNIT_FIELD_FLAGS, UNIT_FLAG_PLAYER_CONTROLLED | UNIT_FLAG_PET_IN_COMBAT);
                        vec![(son.opcode, son.data), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(self.guid, &champs))]
                    }
                    Some(false) => {
                        let r = net::build_pet_action_feedback(RETOUR_CIBLE_MORTE, 0);
                        vec![(r.opcode, r.data)]
                    }
                    None => {
                        let r = net::build_pet_action_feedback(RETOUR_PAS_DE_CHEMIN, 0);
                        vec![(r.opcode, r.data)]
                    }
                },
                COMMANDE_SUIVRE | COMMANDE_RESTER => {
                    self.commande = id as u8;
                    self.cible = None;
                    let son = net::build_pet_action_sound(self.guid, 0);
                    vec![(son.opcode, son.data), self.mode()]
                }
                _ => Vec::new(),
            },
            ACT_REACTION if id <= REACTION_AGRESSIF => {
                self.posture = id as u8;
                vec![self.mode()]
            }
            ACT_ENABLED | net::ACT_DISABLED | net::ACT_PASSIVE if id == SORT_MORSURE => match cible_vivante(cible) {
                Some(true) => {
                    self.cible = Some(cible);
                    let son = net::build_pet_action_sound(self.guid, 1);
                    vec![(son.opcode, son.data)]
                }
                _ => {
                    let r = net::build_pet_action_feedback(RETOUR_CIBLE_MORTE, SORT_MORSURE);
                    vec![(r.opcode, r.data)]
                }
            },
            _ => Vec::new(),
        }
    }

    /// `CMSG_PET_ABANDON` : son de renvoi, destruction, barre videe, maitre sans familier.
    pub fn abandonner(&self, maitre: u64) -> Vec<Envoi> {
        let son = net::build_pet_dismiss_sound(SON_DE_RENVOI, self.position);
        let mut champs = Champs::nouveau();
        champs.poser(UNIT_FIELD_SUMMON, 0);
        champs.poser(UNIT_FIELD_SUMMON + 1, 0);
        vec![(son.opcode, son.data), self.destruction(), self.barre_vide(), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(maitre, &champs))]
    }

    pub fn destruction(&self) -> Envoi {
        let mut p = Packet::new(0);
        p.write_u64(self.guid);
        p.write_u8(0);
        (opcodes::SMSG_DESTROY_OBJECT, p.data)
    }
}

fn boutons_de_depart() -> [u32; 10] {
    [
        net::bouton(COMMANDE_ATTAQUER, ACT_COMMAND),
        net::bouton(COMMANDE_SUIVRE, ACT_COMMAND),
        net::bouton(COMMANDE_RESTER, ACT_COMMAND),
        net::bouton(SORT_MORSURE, ACT_ENABLED),
        0,
        0,
        0,
        net::bouton(REACTION_AGRESSIF, ACT_REACTION),
        net::bouton(REACTION_DEFENSIF, ACT_REACTION),
        net::bouton(REACTION_PASSIF, ACT_REACTION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-992 suite 2 : une bete vivante du niveau du chasseur s'apprivoise (entree, modele, nom) ;
    /// un humanoide, un familier deja la, une bete morte ou trop haute, un non-chasseur sont refuses.
    #[test]
    fn une_bete_s_apprivoise_et_les_refus_ont_leur_raison() {
        let perso = chasseur();
        let bete = crate::base::CreaturePosee {
            guid_bas: 5, entree: 32820, carte: 0, x: 1.0, y: 2.0, z: 3.0, orientation: 0.0, type_de_mouvement: 0, rayon_d_errance: 0.0,
            chemin: None, niveau_min: 1, niveau_max: 1, faction: 25, drapeaux_pnj: 0, drapeaux_d_unite: 0, vitesse_de_marche: 1.0,
            vitesse_de_course: 1.0, modif_vie: 1.0, classe: 1, modele: 21774, echelle: 1.0, menu: 0, argent_min: 0, argent_max: 0, type_de_creature: 1,
            equipement: [0; 3], butin: 0,
        };
        let f = Familier::apprivoiser(&perso, &bete, "Wild Turkey", false, true).expect("apprivoisee");
        assert_eq!((f.entree, f.modele, f.nom.as_str(), f.position), (32820, 21774, "Wild Turkey", (1.0, 2.0, 3.0)));
        assert_eq!(f.guid >> 24 & 0xFF_FFFF, 32820);
        let humanoide = crate::base::CreaturePosee { type_de_creature: 7, ..bete.clone() };
        assert_eq!(Familier::apprivoiser(&perso, &humanoide, "", false, true).err(), Some(APPRIVOISEMENT_PAS_APPRIVOISABLE));
        assert_eq!(Familier::apprivoiser(&perso, &bete, "", true, true).err(), Some(APPRIVOISEMENT_DEJA_UN_FAMILIER));
        assert_eq!(Familier::apprivoiser(&perso, &bete, "", false, false).err(), Some(APPRIVOISEMENT_MORTE));
        let haute = crate::base::CreaturePosee { niveau_min: 9, ..bete.clone() };
        assert_eq!(Familier::apprivoiser(&perso, &haute, "", false, true).err(), Some(APPRIVOISEMENT_NIVEAU_TROP_HAUT));
        let guerrier = Personnage { classe: 1, ..chasseur() };
        assert_eq!(Familier::apprivoiser(&guerrier, &bete, "", false, true).err(), Some(APPRIVOISEMENT_PAS_CHASSEUR));
        // Sauvee avec le personnage, la bete revient a l'entree suivante.
        let revenu = Personnage { familier_entree: 32820, familier_modele: 21774, nom_du_familier: "Dinde".into(), ..chasseur() };
        let f = Familier::pour(&revenu).unwrap();
        assert_eq!((f.entree, f.modele, f.nom.as_str()), (32820, 21774, "Dinde"));
    }

    #[test]
    fn tsk997_la_barre_se_reorganise_et_l_attaque_s_arrete() {
        let mut f = Familier::pour(&chasseur()).unwrap();
        let s = net::build_pet_set_action(f.guid, &[(4, net::bouton(SORT_MORSURE, ACT_ENABLED)), (3, 0), (5, net::bouton(9999, ACT_ENABLED))]);
        let envois = f.placer(&mut Packet::with_data(s.opcode, s.data));
        assert_eq!(envois[0].0, opcodes::SMSG_PET_SPELLS);
        assert_eq!((net::bouton_id(f.boutons[4]), f.boutons[3], f.boutons[5]), (SORT_MORSURE, 0, 0));
        let barre = net::parse_pet_spells(Packet::with_data(opcodes::SMSG_PET_SPELLS, envois[0].1.clone())).unwrap();
        assert_eq!(barre.boutons, f.boutons);
        f.cible = Some(9);
        f.commande = COMMANDE_RESTER as u8;
        let envois = f.arreter();
        assert_eq!((f.cible, f.commande, envois.len()), (None, COMMANDE_SUIVRE as u8, 2));
    }
    use quest3d_net::world::update_object::{parse_update_object, ObjectType, ObjectUpdate};

    fn chasseur() -> Personnage {
        Personnage { guid: 7, nom: "Nemrod".into(), classe: CLASSE_CHASSEUR, x: -8949.0, y: -132.0, z: 83.5, ..Personnage::vide() }
    }

    #[test]
    fn seul_le_chasseur_a_un_familier_et_son_bloc_le_rattache_au_maitre() {
        let mut guerrier = chasseur();
        guerrier.classe = 1;
        assert!(Familier::pour(&guerrier).is_none());
        let f = Familier::pour(&chasseur()).expect("loup");
        assert_eq!(f.guid >> 48, HIGHGUID_PET);
        let blocs = parse_update_object(Packet::with_data(opcodes::SMSG_UPDATE_OBJECT, f.bloc_de_creation(7)));
        assert_eq!(blocs.len(), 2);
        match &blocs[0] {
            ObjectUpdate::Create { guid, object_type: ObjectType::Unit, fields, .. } => {
                assert_eq!(*guid, f.guid);
                assert_eq!(fields.pet_number, Some(f.numero));
                assert_eq!(fields.summoned_by_lo, Some(7));
                assert_eq!(fields.display_id, Some(MODELE_DU_LOUP));
            }
            autre => panic!("{autre:?}"),
        }
        match &blocs[1] {
            ObjectUpdate::Values { guid, fields } => {
                assert_eq!(*guid, 7);
                assert_eq!(fields.summon_lo, Some(f.guid as u32));
            }
            autre => panic!("{autre:?}"),
        }
        let barre = net::parse_pet_spells(Packet::with_data(opcodes::SMSG_PET_SPELLS, f.barre().1)).unwrap();
        assert!(barre.active);
        assert_eq!(net::bouton_id(barre.boutons[0]), COMMANDE_ATTAQUER);
        assert_eq!(barre.posture, REACTION_DEFENSIF as u8);
    }

    #[test]
    fn le_familier_suit_repond_a_son_nom_se_renomme_et_s_abandonne() {
        let mut f = Familier::pour(&chasseur()).unwrap();
        let t0 = Instant::now();
        assert!(f.suivre((-8949.0, -132.0, 83.5), t0).is_none(), "deja a cote");
        let (op, _) = f.suivre((-8900.0, -132.0, 83.5), t0).expect("court");
        assert_eq!(op, opcodes::SMSG_MONSTER_MOVE);
        assert!((f.position.0 - (-8900.0 - RAYON_DE_SUIVI)).abs() < 0.01);
        f.commande = COMMANDE_RESTER as u8;
        assert!(f.suivre((-8800.0, -132.0, 83.5), t0 + std::time::Duration::from_secs(60)).is_none());

        let q = net::build_pet_name_query(f.numero, f.guid);
        let (op, corps) = f.repondre_au_nom(&mut Packet::with_data(q.opcode, q.data)).unwrap();
        assert_eq!(net::parse_familier(op, Packet::with_data(op, corps)), Some(net::EvenementFamilier::NomDuFamilier { numero: f.numero, nom: "Loup".into() }));

        let r = net::build_pet_rename(f.guid, "rex");
        let envois = f.renommer(&mut Packet::with_data(r.opcode, r.data), 7);
        assert_eq!(envois[0].0, opcodes::SMSG_PET_NAME_QUERY_RESPONSE);
        assert_eq!(f.nom, "Rex");
        let r = net::build_pet_rename(f.guid, "x");
        let envois = f.renommer(&mut Packet::with_data(r.opcode, r.data), 7);
        assert_eq!(envois[0].0, opcodes::SMSG_PET_NAME_INVALID);
        assert_eq!(f.nom, "Rex");

        let ordre = quest3d_net::world::spell::build_pet_action(f.guid, net::bouton(COMMANDE_ATTAQUER, ACT_COMMAND), 0xF130_0000_0001);
        let envois = f.ordonner(&mut Packet::with_data(ordre.opcode, ordre.data.clone()), |_| Some(true));
        assert_eq!(envois[0].0, opcodes::SMSG_PET_ACTION_SOUND);
        assert_eq!(f.cible, Some(0xF130_0000_0001));
        let envois = f.ordonner(&mut Packet::with_data(ordre.opcode, ordre.data), |_| Some(false));
        assert_eq!(envois[0].0, opcodes::SMSG_PET_ACTION_FEEDBACK);
        let ordre = quest3d_net::world::spell::build_pet_action(f.guid, net::bouton(REACTION_PASSIF, ACT_REACTION), 0);
        let envois = f.ordonner(&mut Packet::with_data(ordre.opcode, ordre.data), |_| None);
        assert_eq!(envois[0].0, opcodes::SMSG_PET_MODE);
        assert_eq!(f.posture, REACTION_PASSIF as u8);

        let envois = f.abandonner(7);
        let opcodes_envoyes: Vec<u16> = envois.iter().map(|(o, _)| *o).collect();
        assert_eq!(opcodes_envoyes, vec![opcodes::SMSG_PET_DISMISS_SOUND, opcodes::SMSG_DESTROY_OBJECT, opcodes::SMSG_PET_SPELLS, opcodes::SMSG_UPDATE_OBJECT]);
        assert!(!net::parse_pet_spells(Packet::with_data(opcodes::SMSG_PET_SPELLS, envois[2].1.clone())).unwrap().active);
    }
}
