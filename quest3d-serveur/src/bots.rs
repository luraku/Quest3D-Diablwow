//! TSK-984 etape 4 : des bots, joueurs factices qui courent autour du joueur et parlent, pour
//! charger le reseau et verifier les plaques et la discussion. Ils sont des objets `Player`
//! ordinaires pour le client (bloc CREATE, `MSG_MOVE_*` a chaque pas de simulation,
//! `SMSG_MESSAGECHAT`), crees par session a l'entree en jeu (`--bots N`).

use std::time::{Duration, Instant};

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;
use rand::RngExt;

use crate::personnages::{position_de_depart, Personnage};
use crate::quetes::Envoi;

/// Les guids des bots sont des guids de joueur (type haut 0) a partir de ce nombre.
pub const PREMIER_GUID_DE_BOT: u64 = 0x0010_0000;
const RAYON_AUTOUR_DU_JOUEUR: f32 = 40.0;
const VITESSE_DE_COURSE: f32 = 7.0;
const MOVEMENTFLAG_FORWARD: u32 = 0x0000_0001;

const PRENOMS: [&str; 12] = ["Aldric", "Brenna", "Corwin", "Dara", "Elric", "Fiona", "Garen", "Hilde", "Ivo", "Jorun", "Kael", "Lysa"];
const PAROLES: [&str; 8] = [
    "Anyone up for Hogger later?",
    "Where is the nearest vendor?",
    "LFG Deadmines, have tank.",
    "Nice weather in Northshire today.",
    "Selling linen cloth, cheap!",
    "Does anyone know where Garrick Padfoot hides?",
    "First time here, this place is huge.",
    "Brb, need to turn in a quest.",
];

pub struct Bot {
    pub perso: Personnage,
    pub position: (f32, f32, f32),
    pub orientation: f32,
    destination: Option<(f32, f32, f32)>,
    prochain_depart: Instant,
    prochaine_parole: Instant,
    parole: usize,
}

#[derive(Default)]
pub struct Bots {
    pub liste: Vec<Bot>,
    /// Hauteur du sol : les bots suivent le terrain (sinon la hauteur du joueur).
    pub sol: Option<std::sync::Arc<crate::sol::Sol>>,
    pub carte: u32,
}

/// Ecart maximal entre le terrain et la hauteur du joueur pour poser un bot sur le terrain : au-dela,
/// le joueur est sur un pont ou un etage, que le serveur local ne connait pas.
const ECART_AU_TERRAIN: f32 = 6.0;

impl Bots {
    /// `n` bots places au hasard autour du joueur, de sa race (meme camp), de niveaux voisins.
    pub fn autour_de(n: u32, joueur: &Personnage, maintenant: Instant) -> Self {
        Self::autour_de_sur(n, joueur, maintenant, None)
    }

    /// Comme `autour_de`, poses sur le terrain de `sol`.
    pub fn autour_de_sur(n: u32, joueur: &Personnage, maintenant: Instant, sol: Option<std::sync::Arc<crate::sol::Sol>>) -> Self {
        let mut rng = rand::rng();
        let poser = |x: f32, y: f32| sol.as_ref().map_or(joueur.z, |s| s.poser(joueur.carte, x, y, joueur.z, ECART_AU_TERRAIN));
        let liste = (0..n)
            .map(|i| {
                let angle: f32 = rng.random_range(0.0..std::f32::consts::TAU);
                let rayon: f32 = rng.random_range(5.0..RAYON_AUTOUR_DU_JOUEUR);
                let (x, y) = (joueur.x + rayon * angle.cos(), joueur.y + rayon * angle.sin());
                let position = (x, y, poser(x, y));
                let (carte, zone, ..) = position_de_depart(joueur.race);
                let perso = Personnage {
                    guid: PREMIER_GUID_DE_BOT + i as u64,
                    nom: format!("{}{}", PRENOMS[i as usize % PRENOMS.len()], if i >= PRENOMS.len() as u32 { (i / PRENOMS.len() as u32).to_string() } else { String::new() }),
                    race: joueur.race,
                    classe: [1u8, 4, 5, 8][i as usize % 4],
                    genre: (i % 2) as u8,
                    peau: (i % 5) as u8,
                    visage: (i % 7) as u8,
                    coiffure: (i % 6) as u8,
                    couleur_des_cheveux: (i % 8) as u8,
                    pilosite: 0,
                    niveau: 1 + (i % 10) as u8,
                    carte,
                    zone,
                    x: position.0,
                    y: position.1,
                    z: position.2,
                    orientation: 0.0,
                    xp: 0,
                    argent: 0,
                    quetes: Vec::new(),
                    quetes_terminees: Vec::new(),
                    ..Personnage::vide()
                };
                Bot {
                    perso,
                    position,
                    orientation: angle,
                    destination: None,
                    prochain_depart: maintenant + Duration::from_millis(rng.random_range(200..2000)),
                    prochaine_parole: maintenant + Duration::from_millis(rng.random_range(1000..3000)),
                    parole: i as usize % PAROLES.len(),
                }
            })
            .collect();
        Self { liste, sol, carte: joueur.carte }
    }

    pub fn par_guid(&self, guid: u64) -> Option<&Bot> {
        self.liste.iter().find(|b| b.perso.guid == guid)
    }

    /// Un pas : departs, pas de course (`MSG_MOVE_HEARTBEAT`), arrivees, paroles.
    pub fn avancer(&mut self, centre: (f32, f32, f32), maintenant: Instant, pas: Duration) -> Vec<Envoi> {
        let mut envois = Vec::new();
        let mut rng = rand::rng();
        for bot in &mut self.liste {
            match bot.destination {
                Some(destination) => {
                    let (dx, dy, dz) = (destination.0 - bot.position.0, destination.1 - bot.position.1, destination.2 - bot.position.2);
                    let distance = (dx * dx + dy * dy + dz * dz).sqrt();
                    let longueur = VITESSE_DE_COURSE * pas.as_secs_f32();
                    if distance <= longueur {
                        bot.position = destination;
                        bot.destination = None;
                        bot.prochain_depart = maintenant + Duration::from_millis(rng.random_range(1000..6000));
                        envois.push(mouvement(opcodes::MSG_MOVE_STOP, bot, 0));
                    } else {
                        let (x, y) = (bot.position.0 + dx / distance * longueur, bot.position.1 + dy / distance * longueur);
                        let z = match &self.sol {
                            Some(sol) => sol.poser(self.carte, x, y, centre.2, ECART_AU_TERRAIN),
                            None => bot.position.2 + dz / distance * longueur,
                        };
                        bot.position = (x, y, z);
                        bot.orientation = dy.atan2(dx);
                        envois.push(mouvement(opcodes::MSG_MOVE_HEARTBEAT, bot, MOVEMENTFLAG_FORWARD));
                    }
                }
                None if maintenant >= bot.prochain_depart => {
                    let angle: f32 = rng.random_range(0.0..std::f32::consts::TAU);
                    let rayon: f32 = rng.random_range(3.0..RAYON_AUTOUR_DU_JOUEUR);
                    let (x, y) = (centre.0 + rayon * angle.cos(), centre.1 + rayon * angle.sin());
                    let z = self.sol.as_ref().map_or(centre.2, |s| s.poser(self.carte, x, y, centre.2, ECART_AU_TERRAIN));
                    let destination = (x, y, z);
                    bot.orientation = (destination.1 - bot.position.1).atan2(destination.0 - bot.position.0);
                    bot.destination = Some(destination);
                    envois.push(mouvement(opcodes::MSG_MOVE_START_FORWARD, bot, MOVEMENTFLAG_FORWARD));
                }
                None => {}
            }
            if maintenant >= bot.prochaine_parole {
                bot.prochaine_parole = maintenant + Duration::from_millis(rng.random_range(15_000..40_000));
                let texte = PAROLES[bot.parole % PAROLES.len()];
                bot.parole += 1;
                envois.push(parole(bot.perso.guid, texte));
            }
        }
        envois
    }
}

/// Un `MSG_MOVE_*` d'un autre joueur : guid packe puis `MovementInfo` minimal.
fn mouvement(opcode: u16, bot: &Bot, drapeaux: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(bot.perso.guid);
    p.write_u32(drapeaux);
    p.write_u16(0);
    p.write_u32(0);
    p.write_f32(bot.position.0);
    p.write_f32(bot.position.1);
    p.write_f32(bot.position.2);
    p.write_f32(bot.orientation);
    p.write_u32(0); // temps de chute
    (opcode, p.data)
}

/// Un `SMSG_MESSAGECHAT` de type « dire ».
fn parole(guid: u64, texte: &str) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(1);
    p.write_u32(7); // langue commune
    p.write_u64(guid);
    p.write_u32(0);
    p.write_u64(guid);
    p.write_u32(texte.len() as u32 + 1);
    p.write_string(texte);
    p.write_u8(0);
    (opcodes::SMSG_MESSAGECHAT, p.data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::chat::parse_message_chat;
    use quest3d_net::world::update_object::parse_incoming_movement;

    fn joueur() -> Personnage {
        Personnage {
            guid: 1, nom: "Garde".into(), race: 1, classe: 1, genre: 0, peau: 0, visage: 0, coiffure: 0, couleur_des_cheveux: 0,
            pilosite: 0, niveau: 1, carte: 0, zone: 12, x: 100.0, y: 200.0, z: 10.0, orientation: 0.0, xp: 0, argent: 0,
            quetes: Vec::new(), quetes_terminees: Vec::new(), ..Personnage::vide()
        }
    }

    #[test]
    fn les_bots_courent_autour_du_joueur_et_parlent() {
        let t0 = Instant::now();
        let mut bots = Bots::autour_de(3, &joueur(), t0);
        assert_eq!(bots.liste.len(), 3);
        assert_eq!(bots.liste[0].perso.nom, "Aldric");
        assert!(bots.par_guid(PREMIER_GUID_DE_BOT + 2).is_some());
        let (mut departs, mut pas, mut arrets, mut paroles) = (0, 0, 0, 0);
        let mut t = t0;
        for _ in 0..240 {
            t += Duration::from_millis(250);
            for (opcode, corps) in bots.avancer((100.0, 200.0, 10.0), t, Duration::from_millis(250)) {
                match opcode {
                    opcodes::MSG_MOVE_START_FORWARD => departs += 1,
                    opcodes::MSG_MOVE_HEARTBEAT => {
                        let (guid, position) = parse_incoming_movement(&mut Packet::with_data(opcode, corps)).expect("mouvement relu");
                        assert!(guid >= PREMIER_GUID_DE_BOT);
                        assert!((position.x - 100.0).abs() <= RAYON_AUTOUR_DU_JOUEUR + 1.0);
                        pas += 1;
                    }
                    opcodes::MSG_MOVE_STOP => arrets += 1,
                    opcodes::SMSG_MESSAGECHAT => {
                        let message = parse_message_chat(&Packet::with_data(opcode, corps)).expect("parole relue");
                        assert_eq!(message.chat_type, 1);
                        assert!(message.sender_guid >= PREMIER_GUID_DE_BOT);
                        assert!(!message.text.is_empty());
                        paroles += 1;
                    }
                    autre => panic!("opcode inattendu 0x{autre:04X}"),
                }
            }
        }
        assert!(departs >= 3 && pas >= 10 && arrets >= 3 && paroles >= 3, "{departs} departs, {pas} pas, {arrets} arrets, {paroles} paroles");
    }
}
