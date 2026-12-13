//! TSK-984 etape 4 : combat simplifie. Le joueur attaque en melee une creature attaquable (sans
//! drapeau PNJ ni immunite ; pas de table des factions), elle riposte et le poursuit, meurt a zero
//! point de vie (drapeaux « morte » et « pillable »), rapporte de l'experience et le credit des
//! quetes, se pille (argent du gabarit) et reapparait a sa pose apres un delai. Le joueur a zero
//! point de vie est releve sur place apres quelques secondes. Formats 3.3.5a tels que
//! `quest3d-net` les relit (`SMSG_ATTACKSTART`, `SMSG_ATTACKSTOP`, `SMSG_ATTACKERSTATEUPDATE`,
//! `SMSG_LOG_XPGAIN`, `SMSG_LOOT_RESPONSE`...). Un etat par session, comme la simulation.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;
use rand::RngExt;

use crate::base::CreaturePosee;
use crate::peuplement::{champs, guid_de_creature, niveau_de, paquet_de_valeurs, vie_de, Champs, Peuplement, Simulation};
use crate::quetes::Envoi;

/// Portee de la melee (yards).
pub const PORTEE_DE_MELEE: f32 = 6.0;
/// Une creature morte disparait puis reapparait a sa pose apres ce delai.
pub const DELAI_DE_REAPPARITION: Duration = Duration::from_secs(30);
/// Une creature en combat qui ne touche plus le joueur depuis ce delai abandonne.
const DELAI_D_ABANDON: Duration = Duration::from_secs(12);
/// Le joueur a zero point de vie est releve apres ce delai.
/// TSK-995 suite 3 : un mort qui ne libere pas son esprit est releve sur place apres ce delai.
const DELAI_DE_RELEVE: Duration = Duration::from_secs(60);
const PLAYER_FLAGS_GHOST: u32 = 0x10;
/// Identifiant `CameraShakes.dbc` joue a la mort du joueur.
const SECOUSSE_DE_MORT: u32 = 1;
const CADENCE_DU_JOUEUR: Duration = Duration::from_millis(2000);
const UNIT_FLAG_NON_ATTACKABLE: u32 = 0x0000_0002;
const UNIT_FLAG_IMMUNE_TO_PC: u32 = 0x0000_0100;
const DYNFLAG_LOOTABLE: u32 = 0x01;
const DYNFLAG_DEAD: u32 = 0x20;
const HITINFO_NORMALSWING: u32 = 0x0000_0002;
const HITINFO_CRITICALHIT: u32 = 0x0000_0200;
const STAND_STATE_DEAD: u32 = 7;
// TSK-984 lot C : les lanceurs (classe 8, mages) jettent une boule de feu.
const SORT_DE_LANCEUR: u32 = 20793; // Fireball (rang des creatures)
const INCANTATION_MS: u32 = 1500;
const PORTEE_DE_SORT: f32 = 30.0;
const CADENCE_DES_SORTS: Duration = Duration::from_secs(6);
const SPELL_FAILED_INTERRUPTED: u8 = 40;
const SPELL_FAILED_OUT_OF_RANGE: u8 = 97;
const AI_REACTION_HOSTILE: u32 = 2;
const ECOLE_FEU: u8 = 0x04;
const ECOLE_PHYSIQUE: u8 = 0x01;
/// Sorts a repetition du joueur : Tir automatique, Tir de baguette, Lancer.
pub const SORTS_A_REPETITION: [u32; 3] = [75, 5019, 2764];
const PORTEE_DE_TIR: f32 = 35.0;
const CADENCE_DE_TIR: Duration = Duration::from_millis(2000);

pub struct EtatDeCreature {
    pub vie: u32,
    pub vie_max: u32,
    pub en_combat: bool,
    pub prochain_coup: Instant,
    pub dernier_contact: Instant,
    pub morte_depuis: Option<Instant>,
    pub pillable: bool,
    pub argent: u32,
    /// TSK-984 suite 3 : objets du cadavre, dans l'ordre des cases du butin.
    pub objets: Vec<crate::objets::ObjetDeButin>,
    pub position: (f32, f32, f32),
    /// Lanceur : fin de l'incantation en cours, et prochain sort.
    pub incantation: Option<Instant>,
    pub prochain_sort: Option<Instant>,
    /// TSK-990 suite 2 : le joueur que la creature combat (le premier a l'avoir engagee) ; les
    /// joueurs qui l'ont blessee ; ceux deja credites de sa mort.
    pub cible: Option<u64>,
    pub attaquants: Vec<u64>,
    pub credites: Vec<u64>,
}

/// Une creature tuee par le joueur : a crediter (experience, quetes).
pub struct Victoire {
    pub guid: u64,
    pub entree: u32,
    pub niveau: u8,
}

/// TSK-1063 : incantation en cours d'un sort du joueur.
#[derive(Debug, Clone)]
pub struct IncantationDuJoueur {
    pub sort: u32,
    pub cible: u64,
    pub fin: Instant,
    pub fiche: Option<crate::sorts::FicheDeSort>,
}

/// TSK-1063 : degats d'un sort du joueur, appliques a l'arrivee du projectile.
#[derive(Debug, Clone)]
struct Impact {
    quand: Instant,
    sort: u32,
    cible: u64,
    degats: (u32, u32),
    d_arme: bool,
    ecole: u8,
}

const SPELL_FAILED_BAD_TARGETS: u8 = 12;
const SPELL_FAILED_TARGETS_DEAD: u8 = 105;
/// Marge de portee : le client mesure depuis les bords des modeles.
const MARGE_DE_PORTEE: f32 = 3.0;

pub struct Combat {
    /// TSK-1063 : sort du joueur en cours d'incantation, et degats en vol.
    pub incantation_du_joueur: Option<IncantationDuJoueur>,
    impacts: Vec<Impact>,
    pub cible: Option<u64>,
    pub attaque: bool,
    prochain_coup_du_joueur: Instant,
    /// TSK-984 suite : tir automatique du joueur (sort, cible) et prochain tir.
    pub tir: Option<(u32, u64)>,
    prochain_tir: Instant,
    /// TSK-990 : etat des creatures, partage entre toutes les sessions du monde.
    pub creatures: Arc<Mutex<HashMap<u64, EtatDeCreature>>>,
    pub vie_du_joueur: u32,
    pub vie_max_du_joueur: u32,
    pub mort_du_joueur: Option<Instant>,
    /// TSK-995 : ou le joueur est mort (son cadavre, pour `MSG_CORPSE_QUERY`).
    pub lieu_de_la_mort: Option<(f32, f32, f32)>,
    /// TSK-995 suite 3 : l'esprit est libere (fantome au cimetiere) ; compteur des teleportations.
    pub fantome: bool,
    pub teleportations: u32,
    /// TSK-984 suite 3 : classe du joueur, pour ses caracteristiques et son arme de depart.
    pub classe_du_joueur: u8,
}

impl Combat {
    pub fn nouveau(vie_max: u32) -> Self {
        Self::partage(vie_max, Arc::new(Mutex::new(HashMap::new())))
    }

    /// TSK-990 : un combat dont les creatures sont celles du monde partage.
    pub fn partage(vie_max: u32, creatures: Arc<Mutex<HashMap<u64, EtatDeCreature>>>) -> Self {
        Self {
            incantation_du_joueur: None,
            impacts: Vec::new(),
            classe_du_joueur: 1,
            cible: None,
            attaque: false,
            prochain_coup_du_joueur: Instant::now(),
            tir: None,
            prochain_tir: Instant::now(),
            creatures,
            vie_du_joueur: vie_max,
            vie_max_du_joueur: vie_max,
            mort_du_joueur: None,
            lieu_de_la_mort: None,
            fantome: false,
            teleportations: 0,
        }
    }

    pub fn soigner(&mut self, vie_max: u32) {
        self.vie_max_du_joueur = vie_max;
        self.vie_du_joueur = vie_max;
    }

    /// Une creature est attaquable si elle n'est ni PNJ de service ni immunisee.
    pub fn attaquable(c: &CreaturePosee) -> bool {
        c.drapeaux_pnj == 0 && c.drapeaux_d_unite & (UNIT_FLAG_NON_ATTACKABLE | UNIT_FLAG_IMMUNE_TO_PC) == 0
    }

    /// Verrou sur les creatures partagees (un Arc clone, pour emprunter `self` a cote).
    pub fn creatures(&self) -> std::sync::MutexGuard<'_, HashMap<u64, EtatDeCreature>> {
        self.creatures.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn etat<'a>(creatures: &'a mut HashMap<u64, EtatDeCreature>, c: &CreaturePosee, position: (f32, f32, f32), maintenant: Instant) -> &'a mut EtatDeCreature {
        creatures.entry(guid_de_creature(c)).or_insert_with(|| EtatDeCreature {
            vie: vie_de(c),
            vie_max: vie_de(c),
            en_combat: false,
            prochain_coup: maintenant + Duration::from_millis(1000),
            dernier_contact: maintenant,
            morte_depuis: None,
            pillable: false,
            argent: 0,
            objets: Vec::new(),
            position,
            incantation: None,
            prochain_sort: (c.classe == 8).then(|| maintenant + Duration::from_millis(500)),
            cible: None,
            attaquants: Vec::new(),
            credites: Vec::new(),
        })
    }

    /// TSK-992 suite 2 : la creature quitte le monde sans mourir (apprivoisee) : elle reapparaitra
    /// comme un cadavre non pillable, sans butin ni victoire.
    pub fn retirer_la_creature(&mut self, c: &CreaturePosee, position: (f32, f32, f32), simulation: &mut Simulation, maintenant: Instant) {
        let partage = self.creatures.clone();
        let mut creatures = partage.lock().unwrap_or_else(|e| e.into_inner());
        let etat = Self::etat(&mut creatures, c, position, maintenant);
        etat.morte_depuis = Some(maintenant);
        etat.en_combat = false;
        etat.pillable = false;
        etat.vie = 0;
        etat.incantation = None;
        simulation.oublier(guid_de_creature(c));
    }

    /// TSK-990 suite 2 : `joueur` quitte le monde (ou meurt) : les creatures qui le visaient le
    /// lachent et sortent du combat.
    pub fn oublier_le_joueur(creatures: &mut HashMap<u64, EtatDeCreature>, joueur: u64) {
        for e in creatures.values_mut() {
            if e.cible == Some(joueur) {
                e.cible = None;
                e.en_combat = false;
                e.incantation = None;
            }
        }
    }

    /// Vie courante d'une creature, pour son bloc de creation.
    pub fn vie_de(&self, guid: u64) -> Option<(u32, u32)> {
        self.creatures().get(&guid).map(|e| (e.vie, e.vie_max))
    }

    /// `CMSG_ATTACKSWING` : le joueur attaque une creature.
    pub fn commencer(&mut self, joueur: u64, c: &CreaturePosee, position: (f32, f32, f32), maintenant: Instant) -> Vec<Envoi> {
        if !Self::attaquable(c) || self.mort_du_joueur.is_some() {
            return Vec::new();
        }
        let guid = guid_de_creature(c);
        let partage = self.creatures.clone();
        let mut creatures = partage.lock().unwrap_or_else(|e| e.into_inner());
        let etat = Self::etat(&mut creatures, c, position, maintenant);
        if etat.morte_depuis.is_some() {
            return Vec::new();
        }
        let riposte = !etat.en_combat;
        etat.en_combat = true;
        etat.dernier_contact = maintenant;
        // TSK-990 suite 2 : la creature ne riposte que contre le premier joueur qui l'engage.
        let visee = etat.cible.get_or_insert(joueur) == &joueur;
        self.cible = Some(guid);
        self.attaque = true;
        let mut envois = vec![paquet_d_attaque(joueur, guid)];
        if riposte && visee {
            envois.push(paquet_d_ai_reaction(guid));
            envois.push(paquet_d_attaque(guid, joueur));
        }
        envois
    }

    /// `CMSG_ATTACKSTOP`.
    pub fn arreter(&mut self, joueur: u64) -> Vec<Envoi> {
        self.attaque = false;
        match self.cible {
            Some(cible) => vec![paquet_d_arret(joueur, cible)],
            None => Vec::new(),
        }
    }

    /// `CMSG_CAST_SPELL` d'un sort a repetition sur une creature : le tir commence (la creature
    /// riposte comme pour la melee), `false` si le sort ou la cible ne s'y pretent pas.
    pub fn commencer_le_tir(&mut self, joueur: u64, sort: u32, c: &CreaturePosee, position: (f32, f32, f32), maintenant: Instant) -> Option<Vec<Envoi>> {
        if !SORTS_A_REPETITION.contains(&sort) || !Self::attaquable(c) || self.mort_du_joueur.is_some() {
            return None;
        }
        let guid = guid_de_creature(c);
        let partage = self.creatures.clone();
        let mut creatures = partage.lock().unwrap_or_else(|e| e.into_inner());
        let etat = Self::etat(&mut creatures, c, position, maintenant);
        if etat.morte_depuis.is_some() {
            return None;
        }
        let riposte = !etat.en_combat && etat.cible.get_or_insert(joueur) == &joueur;
        etat.en_combat = true;
        etat.dernier_contact = maintenant;
        self.cible = Some(guid);
        self.tir = Some((sort, guid));
        self.prochain_tir = maintenant;
        let mut envois = Vec::new();
        if riposte {
            envois.push(paquet_d_ai_reaction(guid));
            envois.push(paquet_d_attaque(guid, joueur));
        }
        Some(envois)
    }

    /// TSK-1063 : `CMSG_CAST_SPELL` d'un sort quelconque du joueur. `cible` : la creature visee et
    /// sa position, s'il y en a une. Un sort a incantation commence (`SMSG_SPELL_START`) et part a
    /// la fin (`avancer`) ; un sort instantane part tout de suite. `Err(raison)` : le lancement
    /// echoue (`SMSG_CAST_FAILED`).
    pub fn lancer_un_sort(
        &mut self,
        joueur: u64,
        sort: u32,
        fiche: Option<&crate::sorts::FicheDeSort>,
        cible: Option<(&CreaturePosee, (f32, f32, f32))>,
        position_du_joueur: (f32, f32, f32),
        maintenant: Instant,
    ) -> Result<Vec<Envoi>, u8> {
        if self.mort_du_joueur.is_some() {
            return Err(SPELL_FAILED_BAD_TARGETS);
        }
        let blesse = fiche.is_some_and(|f| f.blesse() || f.vise_un_ennemi);
        let mut envois = Vec::new();
        let guid_cible = match cible {
            Some((c, position)) if Self::attaquable(c) && (blesse || fiche.is_none()) => {
                let portee = fiche.map_or(PORTEE_DE_SORT, |f| if f.portee > 0.0 { f.portee } else { PORTEE_DE_MELEE });
                if distance(position_du_joueur, position) > portee + MARGE_DE_PORTEE {
                    return Err(SPELL_FAILED_OUT_OF_RANGE);
                }
                let guid = guid_de_creature(c);
                let partage = self.creatures.clone();
                let mut creatures = partage.lock().unwrap_or_else(|e| e.into_inner());
                let etat = Self::etat(&mut creatures, c, position, maintenant);
                if etat.morte_depuis.is_some() {
                    return Err(SPELL_FAILED_TARGETS_DEAD);
                }
                if blesse {
                    let riposte = !etat.en_combat && etat.cible.get_or_insert(joueur) == &joueur;
                    etat.en_combat = true;
                    etat.dernier_contact = maintenant;
                    self.cible = Some(guid);
                    if riposte {
                        envois.push(paquet_d_ai_reaction(guid));
                        envois.push(paquet_d_attaque(guid, joueur));
                    }
                }
                guid
            }
            // Un sort hostile sans creature attaquable visee n'a pas de cible.
            _ if blesse && fiche.is_some_and(|f| f.vise_un_ennemi) => return Err(SPELL_FAILED_BAD_TARGETS),
            _ => joueur,
        };
        let incantation = fiche.map_or(0, |f| f.incantation_ms);
        let inc = IncantationDuJoueur { sort, cible: guid_cible, fin: maintenant + Duration::from_millis(u64::from(incantation)), fiche: fiche.cloned() };
        if incantation > 0 {
            envois.push(paquet_de_debut_de_sort(joueur, guid_cible, sort, incantation));
            self.incantation_du_joueur = Some(inc);
        } else {
            self.incantation_du_joueur = None;
            envois.extend(self.achever(joueur, inc, position_du_joueur, maintenant));
        }
        Ok(envois)
    }

    /// `CMSG_CANCEL_CAST` : l'incantation en cours s'arrete (le client l'a deja effacee).
    pub fn annuler_l_incantation(&mut self, joueur: u64) -> Vec<Envoi> {
        match self.incantation_du_joueur.take() {
            Some(inc) => vec![paquet_d_interruption(joueur, inc.sort)],
            None => Vec::new(),
        }
    }

    /// Le sort part : `SMSG_SPELL_GO`, puis soin immediat ou degats a l'arrivee du projectile.
    fn achever(&mut self, joueur: u64, inc: IncantationDuJoueur, position_du_joueur: (f32, f32, f32), maintenant: Instant) -> Vec<Envoi> {
        let mut envois = vec![paquet_de_sort_lance(joueur, inc.cible, inc.sort)];
        let Some(f) = inc.fiche else { return envois };
        if f.soigne() && inc.cible == joueur {
            let soin = tirer(f.soin);
            let avant = self.vie_du_joueur;
            self.vie_du_joueur = (self.vie_du_joueur + soin).min(self.vie_max_du_joueur);
            let surplus = soin - (self.vie_du_joueur - avant);
            envois.push(paquet_de_soin(joueur, joueur, inc.sort, soin, surplus));
            let mut champs = Champs::nouveau();
            champs.poser(champs::UNIT_FIELD_HEALTH, self.vie_du_joueur);
            envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(joueur, &champs)));
        }
        if f.blesse() && inc.cible != joueur {
            let position = self.creatures().get(&inc.cible).map(|e| e.position).unwrap_or(position_du_joueur);
            let vol = if f.vitesse > 0.0 { distance(position_du_joueur, position) / f.vitesse } else { 0.0 };
            self.impacts.push(Impact {
                quand: maintenant + Duration::from_secs_f32(vol.min(5.0)),
                sort: inc.sort,
                cible: inc.cible,
                degats: f.degats,
                d_arme: f.degats_d_arme,
                ecole: f.ecole.max(1),
            });
        }
        envois
    }

    /// `CMSG_CANCEL_AUTO_REPEAT_SPELL` : le tir s'arrete, `SMSG_CANCEL_AUTO_REPEAT` le confirme.
    pub fn arreter_le_tir(&mut self, joueur: u64) -> Vec<Envoi> {
        match self.tir.take() {
            Some(_) => vec![paquet_d_annulation_du_tir(joueur)],
            None => Vec::new(),
        }
    }

    /// Degats du joueur sur une creature deja en combat : vie, interruption de son incantation,
    /// mort (butin, partykill, arrets, victoire).
    #[allow(clippy::too_many_arguments)]
    fn blesser(&mut self, creatures: &mut HashMap<u64, EtatDeCreature>, joueur: u64, c: &CreaturePosee, degats: u32, maintenant: Instant, simulation: &mut Simulation, butins: &crate::objets::Butins, envois: &mut Vec<Envoi>, victoires: &mut Vec<Victoire>) {
        let cible = guid_de_creature(c);
        let Some(etat) = creatures.get_mut(&cible) else { return };
        etat.vie = etat.vie.saturating_sub(degats);
        etat.dernier_contact = maintenant;
        if !etat.attaquants.contains(&joueur) {
            etat.attaquants.push(joueur);
        }
        etat.cible.get_or_insert(joueur);
        // Un coup recu pendant une incantation la repousse d'une demi-seconde.
        if let Some(fin) = etat.incantation.as_mut().filter(|_| etat.vie > 0) {
            *fin += Duration::from_millis(500);
            envois.push(paquet_de_sort_retarde(cible, 500));
        }
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_HEALTH, etat.vie);
        if etat.vie == 0 {
            if etat.incantation.take().is_some() {
                envois.push(paquet_d_echec_de_sort(cible, SPELL_FAILED_INTERRUPTED));
            }
            envois.push(paquet_de_partykill(joueur, cible));
            etat.morte_depuis = Some(maintenant);
            etat.en_combat = false;
            etat.pillable = true;
            etat.argent = if c.argent_max > c.argent_min { rand::rng().random_range(c.argent_min..=c.argent_max) } else { c.argent_min };
            etat.objets = butins.tirer(c.butin);
            champs.poser(champs::UNIT_DYNAMIC_FLAGS, DYNFLAG_DEAD | DYNFLAG_LOOTABLE);
            champs.poser(champs::UNIT_FIELD_BYTES_1, STAND_STATE_DEAD);
            self.attaque = false;
            envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(cible, &champs)));
            envois.push(paquet_d_arret(joueur, cible));
            envois.push(paquet_d_arret(cible, joueur));
            if self.tir.take().is_some() {
                envois.push(paquet_d_annulation_du_tir(joueur));
            }
            simulation.oublier(cible);
            etat.credites.push(joueur);
            victoires.push(Victoire { guid: cible, entree: c.entree, niveau: niveau_de(c) });
        } else {
            envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(cible, &champs)));
        }
    }

    /// TSK-992 suite : le familier court vers sa cible et la mord toutes les deux secondes ; le
    /// maitre est credite (partykill, victoire). Une cible morte ou disparue le fait revenir.
    pub fn coup_du_familier(
        &mut self,
        joueur: u64,
        familier: &mut crate::familier::Familier,
        peuplement: &Peuplement,
        simulation: &mut Simulation,
        maintenant: Instant,
    ) -> (Vec<Envoi>, Vec<Victoire>) {
        let mut envois = Vec::new();
        let mut victoires = Vec::new();
        let Some(cible) = familier.cible else { return (envois, victoires) };
        if self.mort_du_joueur.is_some() {
            envois.extend(familier.arreter());
            return (envois, victoires);
        }
        let partage = self.creatures.clone();
        let mut creatures = partage.lock().unwrap_or_else(|e| e.into_inner());
        let Some(c) = peuplement.creature(cible).filter(|c| Self::attaquable(c)) else {
            envois.extend(familier.arreter());
            return (envois, victoires);
        };
        let position = simulation.position_de(c);
        let etat = Self::etat(&mut creatures, c, position, maintenant);
        if etat.morte_depuis.is_some() {
            envois.extend(familier.arreter());
            return (envois, victoires);
        }
        if !etat.en_combat {
            etat.en_combat = true;
            envois.push(paquet_d_ai_reaction(cible));
            envois.push(paquet_d_attaque(familier.guid, cible));
        }
        etat.cible.get_or_insert(joueur);
        etat.dernier_contact = maintenant;
        let position = etat.position;
        if let Some(course) = familier.rejoindre(position, PORTEE_DE_MELEE, maintenant) {
            envois.push(course);
        } else if let Some(degats) = familier.mordre(maintenant) {
            envois.push(paquet_de_coup(familier.guid, cible, degats, false));
            self.blesser(&mut creatures, joueur, c, degats, maintenant, simulation, &peuplement.butins, &mut envois, &mut victoires);
            if creatures.get(&cible).is_none_or(|e| e.morte_depuis.is_some()) {
                envois.extend(familier.arreter());
            }
        }
        (envois, victoires)
    }

    /// Un pas de simulation : coups du joueur et des creatures, poursuite, abandons, releve du
    /// joueur, reapparitions. Renvoie les paquets, les victoires a crediter et les creatures a
    /// faire reapparaitre (a retirer de la vue).
    pub fn avancer(
        &mut self,
        joueur: u64,
        niveau_du_joueur: u8,
        position_du_joueur: (f32, f32, f32),
        peuplement: &Peuplement,
        simulation: &mut Simulation,
        maintenant: Instant,
    ) -> (Vec<Envoi>, Vec<Victoire>, Vec<u64>) {
        let mut envois = Vec::new();
        let mut victoires = Vec::new();
        let mut reapparitions = Vec::new();
        let partage = self.creatures.clone();
        let mut creatures = partage.lock().unwrap_or_else(|e| e.into_inner());

        if let Some(depuis) = self.mort_du_joueur {
            // Sans liberation d'esprit, la releve sur place reste le filet de securite.
            if !self.fantome && maintenant >= depuis + DELAI_DE_RELEVE {
                envois.extend(self.relever(joueur));
                envois.push(message_systeme("You come back to your senses."));
            }
            return (envois, victoires, reapparitions);
        }

        // Coup du joueur.
        if self.attaque && maintenant >= self.prochain_coup_du_joueur {
            if let Some(cible) = self.cible {
                if let (Some(c), Some(etat)) = (peuplement.creature(cible), creatures.get_mut(&cible)) {
                    if etat.morte_depuis.is_none() && distance(position_du_joueur, etat.position) > PORTEE_DE_MELEE {
                        // Trop loin : le client d'origine affiche « You are too far away! » a chaque tentative.
                        self.prochain_coup_du_joueur = maintenant + Duration::from_millis(1000);
                        envois.push((opcodes::SMSG_ATTACKSWING_NOTINRANGE, Vec::new()));
                    } else if etat.morte_depuis.is_none() {
                        self.prochain_coup_du_joueur = maintenant + CADENCE_DU_JOUEUR;
                        let (degats, critique) = degats_du_joueur(self.classe_du_joueur, niveau_du_joueur);
                        envois.push(paquet_de_coup(joueur, cible, degats, critique));
                        self.blesser(&mut creatures, joueur, c, degats, maintenant, simulation, &peuplement.butins, &mut envois, &mut victoires);
                    }
                }
            }
        }

        // TSK-984 suite : tir automatique du joueur, un tir toutes les deux secondes a 35 yards.
        if let Some((sort, cible)) = self.tir {
            if maintenant >= self.prochain_tir {
                match (peuplement.creature(cible), creatures.get(&cible)) {
                    (Some(c), Some(etat)) if etat.morte_depuis.is_none() => {
                        if distance(position_du_joueur, etat.position) > PORTEE_DE_TIR {
                            self.prochain_tir = maintenant + Duration::from_millis(1000);
                            envois.push(paquet_d_echec_de_lancement(sort, SPELL_FAILED_OUT_OF_RANGE));
                        } else {
                            self.prochain_tir = maintenant + CADENCE_DE_TIR;
                            let (degats, _) = degats_du_joueur(self.classe_du_joueur, niveau_du_joueur);
                            envois.push(paquet_de_sort_lance(joueur, cible, sort));
                            envois.push(paquet_de_degats_de_sort(joueur, cible, sort, degats, ECOLE_PHYSIQUE));
                            self.blesser(&mut creatures, joueur, c, degats, maintenant, simulation, &peuplement.butins, &mut envois, &mut victoires);
                        }
                    }
                    _ => {
                        self.tir = None;
                        envois.push(paquet_d_annulation_du_tir(joueur));
                    }
                }
            }
        }

        // TSK-1063 : fin d'incantation, puis degats arrives.
        if self.incantation_du_joueur.as_ref().is_some_and(|i| maintenant >= i.fin) {
            let inc = self.incantation_du_joueur.take().expect("incantation");
            drop(creatures);
            envois.extend(self.achever(joueur, inc, position_du_joueur, maintenant));
            creatures = partage.lock().unwrap_or_else(|e| e.into_inner());
        }
        let (arrives, en_vol): (Vec<Impact>, Vec<Impact>) = std::mem::take(&mut self.impacts).into_iter().partition(|i| maintenant >= i.quand);
        self.impacts = en_vol;
        for i in arrives {
            let (Some(c), Some(etat)) = (peuplement.creature(i.cible), creatures.get(&i.cible)) else { continue };
            if etat.morte_depuis.is_some() {
                continue;
            }
            let mut degats = tirer(i.degats);
            if i.d_arme {
                degats += degats_du_joueur(self.classe_du_joueur, niveau_du_joueur).0;
            }
            envois.push(paquet_de_degats_de_sort(joueur, i.cible, i.sort, degats.max(1), i.ecole));
            self.blesser(&mut creatures, joueur, c, degats.max(1), maintenant, simulation, &peuplement.butins, &mut envois, &mut victoires);
        }

        // Ripostes, poursuites, abandons, reapparitions.
        let guids: Vec<u64> = creatures.keys().copied().collect();
        for guid in guids {
            let Some(c) = peuplement.creature(guid) else { continue };
            let Some(etat) = creatures.get_mut(&guid) else { continue };
            if let Some(depuis) = etat.morte_depuis {
                // TSK-990 suite 2 : chaque joueur qui l'a blessee est credite une fois de sa mort.
                if etat.attaquants.contains(&joueur) && !etat.credites.contains(&joueur) {
                    etat.credites.push(joueur);
                    envois.push(paquet_de_partykill(joueur, guid));
                    victoires.push(Victoire { guid, entree: c.entree, niveau: niveau_de(c) });
                }
                if maintenant >= depuis + DELAI_DE_REAPPARITION {
                    creatures.remove(&guid);
                    reapparitions.push(guid);
                }
                continue;
            }
            // TSK-990 suite 2 : une creature ne poursuit et ne frappe que le joueur qu'elle vise.
            if !etat.en_combat || etat.cible != Some(joueur) {
                continue;
            }
            let distance_au_joueur = distance(position_du_joueur, etat.position);
            // Lanceur : boule de feu a portee de sort, sans poursuivre tant que la cible est a portee.
            if let Some(prochain) = etat.prochain_sort {
                if distance_au_joueur <= PORTEE_DE_SORT {
                    etat.dernier_contact = maintenant;
                    match etat.incantation {
                        Some(fin) if maintenant >= fin => {
                            etat.incantation = None;
                            etat.prochain_sort = Some(maintenant + CADENCE_DES_SORTS);
                            let degats = degats_de_sort(niveau_de(c));
                            self.vie_du_joueur = self.vie_du_joueur.saturating_sub(degats);
                            envois.push(paquet_de_sort_lance(guid, joueur, SORT_DE_LANCEUR));
                            envois.push(paquet_de_degats_de_sort(guid, joueur, SORT_DE_LANCEUR, degats, ECOLE_FEU));
                            let mut champs = Champs::nouveau();
                            champs.poser(champs::UNIT_FIELD_HEALTH, self.vie_du_joueur);
                            envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(joueur, &champs)));
                            if self.vie_du_joueur == 0 {
                                self.mort_du_joueur = Some(maintenant);
                                self.attaque = false;
                                Self::oublier_le_joueur(&mut creatures, joueur);
                                envois.push(message_systeme("You have been defeated. You will come back to your senses in a moment."));
                                envois.extend(self.paquets_de_mort(position_du_joueur));
                                break;
                            }
                        }
                        Some(_) => {}
                        None if maintenant >= prochain => {
                            etat.incantation = Some(maintenant + Duration::from_millis(u64::from(INCANTATION_MS)));
                            envois.push(paquet_de_debut_de_sort(guid, joueur, SORT_DE_LANCEUR, INCANTATION_MS));
                        }
                        None => {}
                    }
                    if distance_au_joueur > PORTEE_DE_MELEE {
                        continue;
                    }
                }
            }
            if distance_au_joueur > PORTEE_DE_MELEE {
                if maintenant >= etat.dernier_contact + DELAI_D_ABANDON || distance_au_joueur > 60.0 {
                    etat.en_combat = false;
                    etat.cible = None;
                    if etat.incantation.take().is_some() {
                        envois.push(paquet_d_echec_de_sort(guid, SPELL_FAILED_INTERRUPTED));
                    }
                    envois.push(paquet_d_arret(guid, joueur));
                    simulation.oublier(guid);
                    continue;
                }
                // Poursuite : un pas vers le joueur, a la vitesse de course.
                let vitesse = 7.0 * c.vitesse_de_course.max(0.1);
                let pas = (vitesse * 0.25).min(distance_au_joueur - PORTEE_DE_MELEE * 0.5);
                let (dx, dy, dz) = (
                    position_du_joueur.0 - etat.position.0,
                    position_du_joueur.1 - etat.position.1,
                    position_du_joueur.2 - etat.position.2,
                );
                let depart = etat.position;
                etat.position = (
                    depart.0 + dx / distance_au_joueur * pas,
                    depart.1 + dy / distance_au_joueur * pas,
                    depart.2 + dz / distance_au_joueur * pas,
                );
                simulation.placer(guid, etat.position, maintenant);
                let duree_ms = (pas / vitesse * 1000.0) as u32;
                envois.push((opcodes::SMSG_MONSTER_MOVE, crate::peuplement::paquet_de_deplacement(guid, depart, etat.position, duree_ms, 0)));
                continue;
            }
            etat.dernier_contact = maintenant;
            if maintenant >= etat.prochain_coup {
                etat.prochain_coup = maintenant + Duration::from_millis(2000);
                let degats = degats_de_creature(niveau_de(c));
                self.vie_du_joueur = self.vie_du_joueur.saturating_sub(degats);
                envois.push(paquet_de_coup(guid, joueur, degats, false));
                let mut champs = Champs::nouveau();
                champs.poser(champs::UNIT_FIELD_HEALTH, self.vie_du_joueur);
                envois.push((opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(joueur, &champs)));
                if self.vie_du_joueur == 0 {
                    self.mort_du_joueur = Some(maintenant);
                    self.attaque = false;
                    Self::oublier_le_joueur(&mut creatures, joueur);
                    envois.push(message_systeme("You have been defeated. You will come back to your senses in a moment."));
                    envois.extend(self.paquets_de_mort(position_du_joueur));
                    break;
                }
            }
        }
        (envois, victoires, reapparitions)
    }

    /// `CMSG_LOOT` : le butin d'une creature morte et pillable.
    pub fn piller(&self, guid: u64) -> Option<Envoi> {
        let creatures = self.creatures();
        let etat = creatures.get(&guid)?;
        if etat.morte_depuis.is_none() || !etat.pillable {
            return None;
        }
        let mut p = Packet::new(0);
        p.write_u64(guid);
        p.write_u8(1); // butin de cadavre
        p.write_u32(etat.argent);
        let restants: Vec<(usize, &crate::objets::ObjetDeButin)> = etat.objets.iter().enumerate().filter(|(_, o)| !o.pris).collect();
        p.write_u8(restants.len() as u8);
        for (case, o) in restants {
            p.write_u8(case as u8);
            p.write_u32(o.entree);
            p.write_u32(o.nombre);
            p.write_u32(o.modele);
            p.write_u32(0); // suffixe aleatoire
            p.write_u32(0); // propriete aleatoire
            p.write_u8(0); // LOOT_SLOT_TYPE_ALLOW_LOOT
        }
        Some((opcodes::SMSG_LOOT_RESPONSE, p.data))
    }

    /// Le cadavre pillable qui a encore des objets : la cible, sinon le seul qui en ait.
    pub fn cadavre_a_piller(&self) -> Option<u64> {
        let creatures = self.creatures();
        let a_des_objets = |g: &u64| creatures.get(g).is_some_and(|e| e.pillable && e.objets.iter().any(|o| !o.pris));
        self.cible.filter(a_des_objets).or_else(|| creatures.keys().copied().find(a_des_objets))
    }

    /// Les cadavres pillables qui ont encore de l'argent.
    pub fn cadavres_avec_argent(&self) -> Vec<u64> {
        self.creatures().iter().filter(|(_, e)| e.pillable && e.argent > 0).map(|(g, _)| *g).collect()
    }

    /// `CMSG_AUTOSTORE_LOOT_ITEM` : prend l'objet de la case ; rend (entree, nombre) et
    /// `SMSG_LOOT_REMOVED`.
    pub fn prendre_l_objet(&mut self, guid: u64, case: u8) -> Option<((u32, u32), Envoi)> {
        let mut creatures = self.creatures();
        let etat = creatures.get_mut(&guid)?;
        if !etat.pillable {
            return None;
        }
        let o = etat.objets.get_mut(case as usize).filter(|o| !o.pris)?;
        o.pris = true;
        Some(((o.entree, o.nombre), (opcodes::SMSG_LOOT_REMOVED, vec![case])))
    }

    /// `CMSG_LOOT_MONEY` : l'argent du butin ouvert ; renvoie la somme prise.
    pub fn prendre_l_argent(&mut self, guid: u64) -> (u32, Vec<Envoi>) {
        let mut creatures = self.creatures();
        let Some(etat) = creatures.get_mut(&guid) else { return (0, Vec::new()) };
        let argent = std::mem::take(&mut etat.argent);
        if argent == 0 {
            return (0, Vec::new());
        }
        let mut p = Packet::new(0);
        p.write_u32(argent);
        p.write_u8(1); // seul
        (argent, vec![(opcodes::SMSG_LOOT_MONEY_NOTIFY, p.data), (opcodes::SMSG_LOOT_CLEAR_MONEY, Vec::new())])
    }

    /// `CMSG_LOOT_RELEASE` : ferme le butin ; le cadavre n'est plus pillable.
    pub fn relacher(&mut self, guid: u64) -> Vec<Envoi> {
        let mut creatures = self.creatures();
        let Some(etat) = creatures.get_mut(&guid) else { return Vec::new() };
        etat.pillable = false;
        let mut p = Packet::new(0);
        p.write_u64(guid);
        p.write_u8(1);
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_DYNAMIC_FLAGS, DYNFLAG_DEAD);
        vec![(opcodes::SMSG_LOOT_RELEASE_RESPONSE, p.data), (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(guid, &champs))]
    }
}

fn distance(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}

/// TSK-984 suite 3 : degats d'un coup du joueur, entre les degats de son arme de depart
/// augmentes de sa puissance d'attaque ; 5 % de critiques doubles.
fn degats_du_joueur(classe: u8, niveau: u8) -> (u32, bool) {
    let stats = crate::personnages::statistiques(classe, niveau);
    let (min, max) = (stats.degats_min.round() as u32, stats.degats_max.round() as u32);
    let critique = rand::rng().random_range(0..100) < 5;
    let degats = rand::rng().random_range(min.max(1)..=max.max(min.max(1)));
    (if critique { degats * 2 } else { degats }, critique)
}

fn degats_de_creature(niveau: u8) -> u32 {
    let base = 1 + niveau as u32;
    rand::rng().random_range(base..=base + 2)
}

/// Experience d'une creature tuee : rien si elle est grise, davantage si elle est plus haute.
pub fn xp_de_la_victoire(niveau_du_joueur: u8, niveau_de_la_creature: u8) -> u32 {
    let (j, c) = (niveau_du_joueur as i32, niveau_de_la_creature as i32);
    let gris = if j <= 5 { 0 } else if j <= 39 { j - 5 - j / 10 } else if j <= 59 { j - 1 - j / 5 } else { j - 9 };
    if c <= gris {
        return 0;
    }
    let base = 45.0 + 5.0 * c as f32;
    let facteur = if c >= j { 1.0 + 0.05 * (c - j) as f32 } else { 1.0 - (j - c) as f32 / (5 + j / 10).max(5) as f32 };
    (base * facteur.max(0.0)).round() as u32
}

fn paquet_d_attaque(attaquant: u64, cible: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(attaquant);
    p.write_u64(cible);
    (opcodes::SMSG_ATTACKSTART, p.data)
}

fn paquet_d_arret(attaquant: u64, cible: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(attaquant);
    p.write_packed_guid(cible);
    p.write_u32(0);
    (opcodes::SMSG_ATTACKSTOP, p.data)
}

/// `SMSG_ATTACKERSTATEUPDATE` d'un coup de melee physique.
fn paquet_de_coup(attaquant: u64, cible: u64, degats: u32, critique: bool) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(HITINFO_NORMALSWING | if critique { HITINFO_CRITICALHIT } else { 0 });
    p.write_packed_guid(attaquant);
    p.write_packed_guid(cible);
    p.write_u32(degats);
    p.write_u32(0); // depassement
    p.write_u8(1); // une ecole
    p.write_u32(1); // physique
    p.write_f32(degats as f32);
    p.write_u32(degats);
    p.write_u8(1); // etat de la victime : touchee
    p.write_u32(0);
    p.write_u32(0);
    (opcodes::SMSG_ATTACKERSTATEUPDATE, p.data)
}

/// Degats de la boule de feu d'une creature de ce niveau.
fn degats_de_sort(niveau: u8) -> u32 {
    rand::rng().random_range(4 + 2 * u32::from(niveau)..=8 + 3 * u32::from(niveau))
}

/// `SMSG_AI_REACTION` : la creature devient hostile au joueur.
fn paquet_d_ai_reaction(guid: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u32(AI_REACTION_HOSTILE);
    (opcodes::SMSG_AI_REACTION, p.data)
}

/// `SMSG_PARTYKILLLOG` : le joueur a tue la creature.
fn paquet_de_partykill(tueur: u64, victime: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(tueur);
    p.write_u64(victime);
    (opcodes::SMSG_PARTYKILLLOG, p.data)
}

/// `SMSG_SPELL_FAILED_OTHER` : l'incantation de la creature s'arrete (mort, abandon).
fn paquet_d_echec_de_sort(lanceur: u64, raison: u8) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(lanceur);
    p.write_u8(0);
    p.write_u32(SORT_DE_LANCEUR);
    p.write_u8(raison);
    (opcodes::SMSG_SPELL_FAILED_OTHER, p.data)
}

/// `SMSG_SPELL_DELAYED` : l'incantation est repoussee par un coup.
fn paquet_de_sort_retarde(lanceur: u64, delai_ms: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(lanceur);
    p.write_u32(delai_ms);
    (opcodes::SMSG_SPELL_DELAYED, p.data)
}

/// En-tete commun de `SMSG_SPELL_START` et `SMSG_SPELL_GO` : lanceur (objet et unite), compte, sort, drapeaux, temps.
fn en_tete_de_sort(p: &mut Packet, lanceur: u64, sort: u32, drapeaux: u32, temps: u32) {
    p.write_packed_guid(lanceur);
    p.write_packed_guid(lanceur);
    p.write_u8(0);
    p.write_u32(sort);
    p.write_u32(drapeaux);
    p.write_u32(temps);
}

/// `SMSG_SPELL_START` vers une unite (`TARGET_FLAG_UNIT` = 0x2).
fn paquet_de_debut_de_sort(lanceur: u64, cible: u64, sort: u32, duree_ms: u32) -> Envoi {
    let mut p = Packet::new(0);
    en_tete_de_sort(&mut p, lanceur, sort, 0, duree_ms);
    p.write_u32(0x2);
    p.write_packed_guid(cible);
    (opcodes::SMSG_SPELL_START, p.data)
}

/// `SMSG_SPELL_GO` : une cible touchee, aucune ratee.
/// Horodatage de `SMSG_SPELL_GO` (`getMSTime` d'AzerothCore), strictement croissant : le client
/// ecarte un lancement deja vu (lanceur, compteur, sort, horodatage) ; a 0, seul le premier lancement
/// d'un sort jouait son effet (survie, TSK-1177).
fn horodatage_de_sort() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static DERNIER: AtomicU32 = AtomicU32::new(0);
    static DEBUT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let maintenant = DEBUT.get_or_init(Instant::now).elapsed().as_millis() as u32;
    let precedent = DERNIER.try_update(Ordering::Relaxed, Ordering::Relaxed, |d| Some(maintenant.max(d.wrapping_add(1)))).unwrap();
    maintenant.max(precedent.wrapping_add(1))
}

/// TSK-1188 : `SMSG_SPELL_GO` d'un sort de zone au sol (Ouragan, Blizzard, Consecration...) : une cible
/// touchee et la destination (`TARGET_FLAG_DEST_LOCATION` = 0x40, sans transport), que le client lit
/// pour poser la zone au sol.
pub(crate) fn paquet_de_sort_au_sol(lanceur: u64, cible: u64, sort: u32, (x, y, z): (f32, f32, f32)) -> Envoi {
    let mut p = Packet::new(0);
    en_tete_de_sort(&mut p, lanceur, sort, 0, horodatage_de_sort());
    p.write_u8(1);
    p.write_u64(cible);
    p.write_u8(0);
    p.write_u32(0x40);
    p.write_packed_guid(0);
    p.write_f32(x);
    p.write_f32(y);
    p.write_f32(z);
    (opcodes::SMSG_SPELL_GO, p.data)
}

pub(crate) fn paquet_de_sort_lance(lanceur: u64, cible: u64, sort: u32) -> Envoi {
    paquet_de_sort_lance_sur(lanceur, &[cible], sort)
}

/// TSK-1313 : `SMSG_SPELL_GO` d'un lancement qui touche plusieurs cibles (Fleches multiples, tics de
/// Pluie de feu), comme le serveur d'origine : un seul paquet, toutes les cibles dans la liste des
/// touches, la premiere en cible du sort. Un paquet par cible faisait jouer au client l'effet de
/// lancement autant de fois sur le heros.
pub(crate) fn paquet_de_sort_lance_sur(lanceur: u64, cibles: &[u64], sort: u32) -> Envoi {
    let mut p = Packet::new(0);
    en_tete_de_sort(&mut p, lanceur, sort, 0, horodatage_de_sort());
    let cibles = &cibles[..cibles.len().min(255)];
    p.write_u8(cibles.len() as u8);
    for c in cibles {
        p.write_u64(*c);
    }
    p.write_u8(0);
    p.write_u32(0x2);
    p.write_packed_guid(cibles.first().copied().unwrap_or(0));
    (opcodes::SMSG_SPELL_GO, p.data)
}

/// `SMSG_SPELLNONMELEEDAMAGELOG` (`Unit::SendSpellNonMeleeDamageLog` d'AzerothCore) : feu, rien d'absorbe.
/// `SMSG_CANCEL_AUTO_REPEAT` : le tir automatique du joueur s'arrete.
fn paquet_d_annulation_du_tir(joueur: u64) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(joueur);
    (opcodes::SMSG_CANCEL_AUTO_REPEAT, p.data)
}

/// `SMSG_CAST_FAILED` du joueur : compte, sort, raison.
/// Un tirage dans `(min, max)`.
fn tirer((min, max): (u32, u32)) -> u32 {
    if max > min { rand::rng().random_range(min..=max) } else { min }
}

/// `SMSG_SPELLHEALLOG` : cible, lanceur, sort, soin, surplus, absorbe, critique (lu par
/// `quest3d_net::world::combat::parse_spell_heal_log`).
fn paquet_de_soin(cible: u64, lanceur: u64, sort: u32, soin: u32, surplus: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(cible);
    p.write_packed_guid(lanceur);
    p.write_u32(sort);
    p.write_u32(soin);
    p.write_u32(surplus);
    p.write_u32(0);
    p.write_u8(0);
    p.write_u8(0);
    (opcodes::SMSG_SPELLHEALLOG, p.data)
}

/// `SMSG_SPELL_FAILURE` (interrompu) pour le lanceur.
fn paquet_d_interruption(lanceur: u64, sort: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(lanceur);
    p.write_u8(0);
    p.write_u32(sort);
    p.write_u8(SPELL_FAILED_INTERRUPTED);
    (opcodes::SMSG_SPELL_FAILURE, p.data)
}

pub fn paquet_d_echec_de_lancement(sort: u32, raison: u8) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(0);
    p.write_u32(sort);
    p.write_u8(raison);
    (opcodes::SMSG_CAST_FAILED, p.data)
}

pub(crate) fn paquet_de_degats_de_sort(lanceur: u64, cible: u64, sort: u32, degats: u32, ecole: u8) -> Envoi {
    let mut p = Packet::new(0);
    p.write_packed_guid(cible);
    p.write_packed_guid(lanceur);
    p.write_u32(sort);
    p.write_u32(degats);
    p.write_u32(0); // depassement
    p.write_u8(ecole);
    p.write_u32(0); // absorbe
    p.write_u32(0); // resiste
    p.write_u8(0); // periodique
    p.write_u8(0);
    p.write_u32(0); // bloque
    p.write_u32(0); // drapeaux
    p.write_u8(0);
    (opcodes::SMSG_SPELLNONMELEEDAMAGELOG, p.data)
}

/// `SMSG_LOG_XPGAIN` d'un combat.
pub fn paquet_d_xp_de_combat(victime: u64, xp: u32) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(victime);
    p.write_u32(xp);
    p.write_u8(0);
    p.write_u32(xp);
    p.write_f32(1.0);
    p.write_u8(0);
    (opcodes::SMSG_LOG_XPGAIN, p.data)
}

/// Message systeme dans la fenetre de discussion.
/// TSK-995 : delai avant de reprendre son corps (AzerothCore : 30 s a la premiere mort).
pub const DELAI_DE_RECUPERATION_MS: u32 = 30_000;

impl Combat {
    /// TSK-995 : a la mort, le lieu de liberation (le cimetiere : ici l'abbaye de Comte-du-Nord,
    /// faute de `WorldSafeLocs`) et le delai de recuperation ; le cadavre reste ou le joueur est tombe.
    fn paquets_de_mort(&mut self, position: (f32, f32, f32)) -> Vec<Envoi> {
        self.lieu_de_la_mort = Some(position);
        self.fantome = false;
        let (carte, x, y, z) = crate::joueur::CIMETIERE;
        let lieu = quest3d_net::world::joueur::build_death_release_loc(carte, x, y, z);
        let delai = quest3d_net::world::joueur::build_corpse_reclaim_delay(DELAI_DE_RECUPERATION_MS);
        // TSK-995 suite 3 : la camera tremble au coup fatal.
        let secousse = quest3d_net::world::joueur::build_camera_shake(SECOUSSE_DE_MORT, 0);
        vec![(secousse.opcode, secousse.data), (lieu.opcode, lieu.data), (delai.opcode, delai.data)]
    }

    /// TSK-995 suite 3 : `CMSG_REPOP_REQUEST` : l'esprit se libere, le fantome (1 point de vie,
    /// `PLAYER_FLAGS_GHOST`) est teleporte au cimetiere. Rien si le joueur n'est pas mort.
    pub fn liberer_l_esprit(&mut self, joueur: u64, maintenant: Instant) -> Vec<Envoi> {
        let Some(depuis) = self.mort_du_joueur else { return Vec::new() };
        if self.fantome {
            return Vec::new();
        }
        self.fantome = true;
        self.teleportations = self.teleportations.wrapping_add(1);
        let (_, x, y, z) = crate::joueur::CIMETIERE;
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_HEALTH, 1);
        champs.poser(champs::PLAYER_FLAGS, PLAYER_FLAGS_GHOST);
        let ecoule = maintenant.saturating_duration_since(depuis).as_millis() as u32;
        let delai = quest3d_net::world::joueur::build_corpse_reclaim_delay(DELAI_DE_RECUPERATION_MS.saturating_sub(ecoule));
        vec![
            (opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(joueur, &champs)),
            crate::joueur::paquet_de_teleportation(joueur, self.teleportations, (x, y, z), 0.0),
            (delai.opcode, delai.data),
        ]
    }

    /// TSK-995 suite 3 : `CMSG_RECLAIM_CORPSE` : le fantome reprend son corps une fois le delai
    /// ecoule (sinon `Err(ms restants)`), releve a l'endroit de sa mort.
    pub fn reprendre_le_corps(&mut self, joueur: u64, maintenant: Instant) -> Result<Vec<Envoi>, u32> {
        let (Some(depuis), true) = (self.mort_du_joueur, self.fantome) else { return Ok(Vec::new()) };
        let ecoule = maintenant.saturating_duration_since(depuis).as_millis() as u32;
        if ecoule < DELAI_DE_RECUPERATION_MS {
            return Err(DELAI_DE_RECUPERATION_MS - ecoule);
        }
        let cadavre = self.lieu_de_la_mort;
        let mut envois = Vec::new();
        if let Some(position) = cadavre {
            self.teleportations = self.teleportations.wrapping_add(1);
            envois.push(crate::joueur::paquet_de_teleportation(joueur, self.teleportations, position, 0.0));
        }
        envois.extend(self.relever(joueur));
        Ok(envois)
    }

    /// TSK-1001 : `CMSG_SELF_RES` (pierre d'ame) : le joueur mort revient a la vie sur place, sans
    /// attendre le delai du cadavre ; vivant, rien.
    pub fn auto_resurrection(&mut self, joueur: u64) -> Vec<Envoi> {
        if self.mort_du_joueur.is_none() {
            return Vec::new();
        }
        let mut envois = Vec::new();
        if let (true, Some(position)) = (self.fantome, self.lieu_de_la_mort) {
            self.teleportations = self.teleportations.wrapping_add(1);
            envois.push(crate::joueur::paquet_de_teleportation(joueur, self.teleportations, position, 0.0));
        }
        envois.extend(self.relever(joueur));
        envois
    }

    /// Le joueur revient a la vie : vie pleine, plus de fantome ni de cadavre.
    fn relever(&mut self, joueur: u64) -> Vec<Envoi> {
        self.mort_du_joueur = None;
        self.lieu_de_la_mort = None;
        self.fantome = false;
        self.vie_du_joueur = self.vie_max_du_joueur;
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_HEALTH, self.vie_du_joueur);
        champs.poser(champs::PLAYER_FLAGS, 0);
        vec![(opcodes::SMSG_UPDATE_OBJECT, paquet_de_valeurs(joueur, &champs))]
    }
}

pub fn message_systeme(texte: &str) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(0); // CHAT_MSG_SYSTEM
    p.write_u32(0);
    p.write_u64(0);
    p.write_u32(0);
    p.write_u64(0);
    p.write_u32(texte.len() as u32 + 1);
    p.write_string(texte);
    p.write_u8(0);
    (opcodes::SMSG_MESSAGECHAT, p.data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::combat::{parse_attack_start, parse_attack_stop, parse_attacker_state_update, CombatEvent};
    use quest3d_net::world::loot::parse_loot_response;
    use quest3d_net::world::progression::parse_log_xpgain;
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};

    fn kobold() -> CreaturePosee {
        CreaturePosee {
            guid_bas: 5, entree: 6, carte: 0, x: 10.0, y: 0.0, z: 0.0, orientation: 0.0, type_de_mouvement: 0, rayon_d_errance: 0.0,
            chemin: None, niveau_min: 1, niveau_max: 1, faction: 25, drapeaux_pnj: 0, drapeaux_d_unite: 0, vitesse_de_marche: 1.0,
            vitesse_de_course: 1.0, modif_vie: 1.0, classe: 1, modele: 1, echelle: 1.0, menu: 0, argent_min: 2, argent_max: 2, type_de_creature: 7,
            equipement: [0; 3], butin: 0,
        }
    }

    fn peuplement(c: &CreaturePosee) -> Peuplement {
        let mut p = Peuplement::vide();
        p.index.insert(guid_de_creature(c), 0);
        p.creatures.push(c.clone());
        p
    }

    /// TSK-992 suite : le loup court vers le kobold, le mord toutes les deux secondes et son
    /// maitre est credite de la victoire ; la cible morte, le loup revient au suivi.
    #[test]
    fn le_familier_mord_sa_cible_et_son_maitre_est_credite() {
        use quest3d_net::world::familier::COMMANDE_SUIVRE;
        let c = kobold();
        let guid = guid_de_creature(&c);
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(60);
        let mut perso = crate::personnages::Personnage::vide();
        perso.classe = 3;
        perso.guid = 7;
        perso.niveau = 3;
        perso.nom_du_familier = "Rex".into();
        let mut loup = crate::familier::Familier::pour(&perso).expect("un loup");
        assert_eq!(loup.nom, "Rex");
        loup.position = (-20.0, 0.0, 0.0);
        let t0 = Instant::now();
        assert!(combat.coup_du_familier(7, &mut loup, &peuplement, &mut simulation, t0).0.is_empty(), "sans cible, rien");
        loup.cible = Some(guid);

        // Premier pas : la creature entre en combat et le loup court vers elle.
        let (envois, _) = combat.coup_du_familier(7, &mut loup, &peuplement, &mut simulation, t0);
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_AI_REACTION));
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_MONSTER_MOVE));
        assert!(distance(loup.position, (10.0, 0.0, 0.0)) <= PORTEE_DE_MELEE);

        let mut morsures = 0;
        let mut victoire = None;
        let mut t = t0 + Duration::from_secs(4);
        for _ in 0..200 {
            let (envois, victoires) = combat.coup_du_familier(7, &mut loup, &peuplement, &mut simulation, t);
            for (op, corps) in &envois {
                if *op == opcodes::SMSG_ATTACKERSTATEUPDATE {
                    match parse_attacker_state_update(&mut Packet::with_data(0, corps.clone())) {
                        Some(CombatEvent::Damage { attacker_guid, total_damage, .. }) => {
                            assert_eq!(attacker_guid, loup.guid);
                            assert!(total_damage >= 8, "{total_damage}");
                            morsures += 1;
                        }
                        autre => panic!("{autre:?}"),
                    }
                }
            }
            if let Some(v) = victoires.into_iter().next() {
                victoire = Some(v);
                assert!(envois.iter().any(|(op, corps)| *op == opcodes::SMSG_PARTYKILLLOG && corps[..8] == 7u64.to_le_bytes()), "le maitre est credite");
                assert_eq!((loup.cible, loup.commande), (None, COMMANDE_SUIVRE as u8));
                break;
            }
            t += Duration::from_millis(500);
        }
        assert_eq!(victoire.map(|v| v.guid), Some(guid));
        assert!(morsures >= 2, "{morsures}");
        assert_eq!(combat.vie_de(guid).map(|(vie, _)| vie), Some(0));
    }

    /// TSK-990 suite 2 : deux joueurs sur le meme kobold : il ne frappe que le premier, et les
    /// deux sont credites de sa mort (une fois chacun).
    #[test]
    fn un_kobold_attaque_par_deux_joueurs_vise_le_premier_et_credite_les_deux() {
        let c = kobold();
        let guid = guid_de_creature(&c);
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let partage = Arc::new(Mutex::new(HashMap::new()));
        let mut a = Combat::partage(60, partage.clone());
        let mut b = Combat::partage(60, partage.clone());
        let t0 = Instant::now();
        let position = (10.0, 0.0, 0.0);
        assert_eq!(a.commencer(7, &c, position, t0).len(), 3, "A engage : riposte");
        let envois_b = b.commencer(8, &c, position, t0);
        assert_eq!(envois_b.len(), 1, "B engage : pas de riposte, le kobold vise A");
        assert_eq!(partage.lock().unwrap()[&guid].cible, Some(7));
        let mut t = t0 + Duration::from_secs(2);
        let (mut coups_sur_a, mut coups_sur_b) = (0, 0);
        let (mut victoires_a, mut victoires_b) = (0, 0);
        for _ in 0..300 {
            let (ea, va, _) = a.avancer(7, 1, position, &peuplement, &mut simulation, t);
            let (eb, vb, _) = b.avancer(8, 1, position, &peuplement, &mut simulation, t);
            let recus = |envois: &[Envoi], joueur: u64| {
                envois
                    .iter()
                    .filter(|(op, corps)| *op == opcodes::SMSG_ATTACKERSTATEUPDATE && matches!(parse_attacker_state_update(&mut Packet::with_data(0, corps.clone())), Some(CombatEvent::Damage { attacker_guid, victim_guid, .. }) if attacker_guid == guid && victim_guid == joueur))
                    .count()
            };
            coups_sur_a += recus(&ea, 7);
            coups_sur_b += recus(&eb, 8);
            victoires_a += va.len();
            victoires_b += vb.len();
            if victoires_a > 0 && victoires_b > 0 {
                break;
            }
            t += Duration::from_millis(500);
        }
        assert!(coups_sur_a >= 1 && coups_sur_b == 0, "A={coups_sur_a} B={coups_sur_b}");
        assert_eq!((victoires_a, victoires_b), (1, 1));
        let (_, vb, _) = b.avancer(8, 1, position, &peuplement, &mut simulation, t + Duration::from_secs(1));
        assert!(vb.is_empty(), "pas deux fois");
        assert_eq!(partage.lock().unwrap()[&guid].credites.len(), 2);
    }

    #[test]
    fn un_kobold_est_tue_pille_et_reapparait() {
        let c = kobold();
        let guid = guid_de_creature(&c);
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(60);
        let t0 = Instant::now();
        let envois = combat.commencer(7, &c, (10.0, 0.0, 0.0), t0);
        assert_eq!(envois.len(), 3, "attaque, reaction hostile, riposte");
        assert!(matches!(parse_attack_start(Packet::with_data(0, envois[0].1.clone())), Some(CombatEvent::AttackStart { attacker_guid: 7, victim_guid }) if victim_guid == guid));

        // Hors de portee : la creature poursuit sans frapper.
        let (envois, _, _) = combat.avancer(7, 1, (30.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_secs(1));
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_MONSTER_MOVE));
        assert!(combat.creatures()[&guid].position.0 > 10.0);

        // A portee : coups echanges jusqu'a la mort du kobold.
        let mut t = t0 + Duration::from_secs(2);
        let mut victoire = None;
        let mut coups_recus = 0;
        for _ in 0..200 {
            let position = combat.creatures()[&guid].position;
            let (envois, victoires, _) = combat.avancer(7, 1, position, &peuplement, &mut simulation, t);
            for (op, corps) in &envois {
                if *op == opcodes::SMSG_ATTACKERSTATEUPDATE {
                    match parse_attacker_state_update(&mut Packet::with_data(0, corps.clone())) {
                        Some(CombatEvent::Damage { attacker_guid, total_damage, .. }) => {
                            assert!(total_damage > 0);
                            if attacker_guid == guid {
                                coups_recus += 1;
                            }
                        }
                        autre => panic!("{autre:?}"),
                    }
                }
            }
            if let Some(v) = victoires.into_iter().next() {
                victoire = Some(v);
                let arret = envois.iter().find(|(op, _)| *op == opcodes::SMSG_ATTACKSTOP).unwrap();
                assert!(matches!(parse_attack_stop(Packet::with_data(0, arret.1.clone())), Some(CombatEvent::AttackStop { attacker_guid: 7, .. })));
                let mort = envois.iter().find(|(op, _)| *op == opcodes::SMSG_UPDATE_OBJECT).unwrap();
                match parse_update_object(Packet::with_data(0xA9, mort.1.clone())).first() {
                    Some(ObjectUpdate::Values { fields, .. }) => {
                        assert_eq!(fields.health, Some(0));
                        assert_eq!(fields.dynamic_flags, Some(0x21));
                    }
                    autre => panic!("{autre:?}"),
                }
                break;
            }
            t += Duration::from_millis(250);
        }
        let victoire = victoire.expect("le kobold meurt");
        assert_eq!((victoire.entree, victoire.niveau), (6, 1));
        assert!(coups_recus > 0 && combat.vie_du_joueur < 60);

        let butin = combat.piller(guid).expect("pillable");
        let lu = parse_loot_response(&mut Packet::with_data(0, butin.1)).unwrap();
        assert_eq!(lu.money, 2);
        let (argent, envois) = combat.prendre_l_argent(guid);
        assert_eq!((argent, envois.len()), (2, 2));
        assert_eq!(combat.relacher(guid).len(), 2);
        assert!(combat.piller(guid).is_none());

        let (_, _, reapparitions) = combat.avancer(7, 1, (0.0, 0.0, 0.0), &peuplement, &mut simulation, t + DELAI_DE_REAPPARITION + Duration::from_secs(1));
        assert_eq!(reapparitions, vec![guid]);
        assert!(combat.creatures().is_empty());
    }

    /// TSK-984 suite 3 : un cadavre livre ses objets, pris un a un.
    #[test]
    fn le_cadavre_livre_ses_objets() {
        use crate::base::{EntreeDeButin, GabaritDItem};
        let c = CreaturePosee { butin: 6, ..kobold() };
        let guid = guid_de_creature(&c);
        let mut peuplement = peuplement(&c);
        peuplement.butins.gabarits.insert(2589, GabaritDItem {
            entree: 2589, classe: 7, sous_classe: 5, nom: "Linen Cloth".into(), modele: 7324, qualite: 1, drapeaux: 0, prix_d_achat: 65,
            prix_de_vente: 13, type_d_inventaire: 0, niveau_d_objet: 5, niveau_requis: 1, maximum: 0, empilable: 20, statistiques: vec![],
            degats_min: 0.0, degats_max: 0.0, ecole_de_degats: 0, armure: 0, delai_ms: 0, liaison: 0, description: String::new(),
            materiau: 0, fourreau: 0, durabilite: 0,
        });
        peuplement.butins.tables.insert(6, vec![EntreeDeButin { objet: 2589, reference: 0, chance: 0.0, quete: false, groupe: 0, min: 2, max: 2 }]);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(60);
        let t0 = Instant::now();
        combat.commencer(7, &c, (10.0, 0.0, 0.0), t0);
        let mut t = t0 + Duration::from_secs(2);
        for _ in 0..200 {
            let position = combat.creatures()[&guid].position;
            let (_, victoires, _) = combat.avancer(7, 1, position, &peuplement, &mut simulation, t);
            if !victoires.is_empty() {
                break;
            }
            t += Duration::from_millis(250);
        }
        assert_eq!(combat.cadavre_a_piller(), Some(guid));
        let butin = combat.piller(guid).expect("pillable");
        let lu = parse_loot_response(&mut Packet::with_data(0, butin.1)).unwrap();
        assert_eq!(lu.items.len(), 1);
        assert_eq!((lu.items[0].slot, lu.items[0].item_id, lu.items[0].count, lu.items[0].display_id), (0, 2589, 2, 7324));
        assert!(combat.prendre_l_objet(guid, 3).is_none());
        let ((entree, nombre), retire) = combat.prendre_l_objet(guid, 0).expect("pris");
        assert_eq!((entree, nombre, retire), (2589, 2, (opcodes::SMSG_LOOT_REMOVED, vec![0])));
        assert!(combat.prendre_l_objet(guid, 0).is_none(), "deja pris");
        assert_eq!(combat.cadavre_a_piller(), None);
        let butin = combat.piller(guid).expect("encore ouvert pour l'argent");
        assert!(parse_loot_response(&mut Packet::with_data(0, butin.1)).unwrap().items.is_empty());
    }

    #[test]
    fn le_joueur_vaincu_est_releve() {
        let c = kobold();
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(1);
        let t0 = Instant::now();
        combat.commencer(7, &c, (10.0, 0.0, 0.0), t0);
        combat.attaque = false;
        let (envois, _, _) = combat.avancer(7, 1, (10.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_secs(2));
        assert_eq!(combat.vie_du_joueur, 0);
        assert!(combat.mort_du_joueur.is_some());
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_MESSAGECHAT));
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_CAMERA_SHAKE), "la camera tremble");
        // TSK-995 suite 3 : mort, il le reste tant qu'il ne libere pas son esprit (filet a 60 s).
        let (envois, _, _) = combat.avancer(7, 1, (10.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_secs(8));
        assert_eq!((combat.vie_du_joueur, envois.len()), (0, 0));
        let (envois, _, _) = combat.avancer(7, 1, (10.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_secs(70));
        assert_eq!(combat.vie_du_joueur, 1);
        assert_eq!(envois.len(), 2);
    }

    /// TSK-995 suite 3 : liberation d'esprit au cimetiere, reprise du corps apres le delai.
    #[test]
    fn l_esprit_libere_va_au_cimetiere_et_reprend_son_corps() {
        let c = kobold();
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(1);
        let t0 = Instant::now();
        assert!(combat.liberer_l_esprit(7, t0).is_empty(), "vivant : rien");
        combat.commencer(7, &c, (10.0, 0.0, 0.0), t0);
        combat.attaque = false;
        combat.avancer(7, 1, (10.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_secs(2));
        assert!(combat.mort_du_joueur.is_some());
        let envois = combat.liberer_l_esprit(7, t0 + Duration::from_secs(3));
        assert_eq!((envois[0].0, envois[1].0, envois[2].0), (opcodes::SMSG_UPDATE_OBJECT, opcodes::MSG_MOVE_TELEPORT_ACK, opcodes::SMSG_CORPSE_RECLAIM_DELAY));
        assert!(combat.fantome);
        assert!(combat.liberer_l_esprit(7, t0 + Duration::from_secs(4)).is_empty(), "deja fantome");
        let (envois, _, _) = combat.avancer(7, 1, (10.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_secs(70));
        assert!(envois.is_empty() && combat.vie_du_joueur == 0, "le fantome n'est pas releve sur place");
        assert!(matches!(combat.reprendre_le_corps(7, t0 + Duration::from_secs(10)), Err(restant) if restant > 0 && restant <= DELAI_DE_RECUPERATION_MS));
        let envois = combat.reprendre_le_corps(7, t0 + Duration::from_secs(40)).expect("delai ecoule");
        assert_eq!((envois[0].0, envois[1].0), (opcodes::MSG_MOVE_TELEPORT_ACK, opcodes::SMSG_UPDATE_OBJECT));
        assert_eq!((combat.vie_du_joueur, combat.fantome, combat.mort_du_joueur), (1, false, None));
    }

    #[test]
    fn l_experience_de_combat_est_grise_puis_pleine() {
        assert_eq!(xp_de_la_victoire(1, 1), 50);
        assert_eq!(xp_de_la_victoire(1, 3), 66);
        assert_eq!(xp_de_la_victoire(20, 5), 0);
        let gain = parse_log_xpgain(&mut Packet::with_data(0, paquet_d_xp_de_combat(9, 50).1)).unwrap();
        assert!(gain.par_un_combat && gain.total == 50 && gain.victime == 9);
        assert!(!Combat::attaquable(&CreaturePosee { drapeaux_pnj: 3, ..kobold() }));
    }

    // TSK-984 lot C : un mage (classe 8) lance des boules de feu, interrompues par sa mort.
    #[test]
    fn un_mage_defias_lance_des_boules_de_feu_puis_meurt_en_incantant() {
        use quest3d_net::world::combat::{parse_combat_divers, parse_spell_damage_log, parse_spell_go, parse_spell_start};
        let mut c = kobold();
        c.entree = 474;
        c.classe = 8;
        c.x = 20.0;
        let guid = guid_de_creature(&c);
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(200);
        let t0 = Instant::now();
        let envois = combat.commencer(7, &c, (20.0, 0.0, 0.0), t0);
        assert!(envois.iter().any(|(op, corps)| *op == opcodes::SMSG_AI_REACTION && matches!(parse_combat_divers(*op, &mut Packet::with_data(*op, corps.clone())), Some(CombatEvent::AiReaction { reaction: 2, .. }))));
        // Le joueur a 20 yards : trop loin pour frapper, a portee du mage, qui ne poursuit pas.
        let mut t = t0 + Duration::from_millis(600);
        let (mut debuts, mut lances, mut degats_recus, mut trop_loin) = (0, 0, 0u32, 0);
        for _ in 0..40 {
            let (envois, _, _) = combat.avancer(7, 1, (0.0, 0.0, 0.0), &peuplement, &mut simulation, t);
            assert!(!envois.iter().any(|(op, _)| *op == opcodes::SMSG_MONSTER_MOVE), "un lanceur a portee ne poursuit pas");
            for (op, corps) in envois {
                let mut p = Packet::with_data(op, corps);
                match op {
                    opcodes::SMSG_SPELL_START => {
                        assert!(matches!(parse_spell_start(&mut p), Some(CombatEvent::SpellStart { caster_guid, spell_id: SORT_DE_LANCEUR, cast_time: INCANTATION_MS, targets, .. }) if caster_guid == guid && targets.object == Some(7)));
                        debuts += 1;
                    }
                    opcodes::SMSG_SPELL_GO => {
                        assert!(matches!(parse_spell_go(&mut p), Some(CombatEvent::SpellGo { hits, .. }) if hits == vec![7]));
                        lances += 1;
                    }
                    opcodes::SMSG_SPELLNONMELEEDAMAGELOG => {
                        let Some(CombatEvent::SpellDamage { attacker_guid, victim_guid: 7, damage, school_mask: 4, .. }) = parse_spell_damage_log(&mut p) else { panic!() };
                        assert_eq!(attacker_guid, guid);
                        degats_recus += damage;
                    }
                    opcodes::SMSG_ATTACKSWING_NOTINRANGE => trop_loin += 1,
                    _ => {}
                }
            }
            t += Duration::from_millis(250);
        }
        assert!(debuts >= 2 && lances >= 1 && degats_recus > 0 && trop_loin >= 3, "{debuts} debuts, {lances} lances, {degats_recus} degats, {trop_loin} trop loin");
        assert_eq!(combat.vie_du_joueur, 200 - degats_recus);
        // Au corps a corps : le mage meurt pendant une incantation -> SMSG_SPELL_FAILED_OTHER puis PARTYKILLLOG.
        combat.creatures().get_mut(&guid).unwrap().vie = 1;
        combat.creatures().get_mut(&guid).unwrap().incantation = Some(t + Duration::from_secs(1));
        combat.prochain_coup_du_joueur = t;
        let (envois, victoires, _) = combat.avancer(7, 1, (20.0, 0.0, 0.0), &peuplement, &mut simulation, t);
        assert_eq!(victoires.len(), 1);
        let ops: Vec<u16> = envois.iter().map(|(op, _)| *op).collect();
        assert!(ops.contains(&opcodes::SMSG_SPELL_FAILED_OTHER) && ops.contains(&opcodes::SMSG_PARTYKILLLOG), "{ops:X?}");
        let echec = envois.iter().find(|(op, _)| *op == opcodes::SMSG_SPELL_FAILED_OTHER).unwrap();
        assert!(matches!(parse_combat_divers(echec.0, &mut Packet::with_data(echec.0, echec.1.clone())), Some(CombatEvent::SpellFailure { result: 40, autres: true, .. })));
    }

    // TSK-984 suite : le tir automatique du joueur touche a distance, s'arrete a la mort ou sur demande.
    /// TSK-1063 : Boule de feu (3 s d'incantation, projectile) sur le kobold, puis Soins sur soi ;
    /// une boule de feu sans cible ou hors de portee echoue.
    #[test]
    fn un_sort_du_joueur_s_incante_part_et_touche_a_l_arrivee() {
        use quest3d_net::world::combat::{parse_spell_damage_log, parse_spell_go, parse_spell_heal_log, parse_spell_start};
        let catalogue = crate::sorts::tests::catalogue_de_test();
        let feu = catalogue.fiche(133);
        let c = kobold();
        let guid = guid_de_creature(&c);
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(100);
        let t0 = Instant::now();
        assert_eq!(combat.lancer_un_sort(7, 133, feu, None, (0.0, 0.0, 0.0), t0).unwrap_err(), SPELL_FAILED_BAD_TARGETS, "sans cible");
        assert_eq!(combat.lancer_un_sort(7, 133, feu, Some((&c, (40.0, 0.0, 0.0))), (0.0, 0.0, 0.0), t0).unwrap_err(), SPELL_FAILED_OUT_OF_RANGE);
        let envois = combat.lancer_un_sort(7, 133, feu, Some((&c, (24.0, 0.0, 0.0))), (0.0, 0.0, 0.0), t0).unwrap();
        let debut = envois.iter().find(|(op, _)| *op == opcodes::SMSG_SPELL_START).expect("debut");
        assert!(matches!(parse_spell_start(&mut Packet::with_data(debut.0, debut.1.clone())), Some(CombatEvent::SpellStart { caster_guid: 7, spell_id: 133, cast_time: 3000, .. })));
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_AI_REACTION), "le kobold riposte");
        // Avant la fin : rien ne part.
        let (envois, _, _) = combat.avancer(7, 1, (0.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_millis(2900));
        assert!(!envois.iter().any(|(op, _)| *op == opcodes::SMSG_SPELL_GO));
        // Fin de l'incantation : le sort part ; 24 yards a 24 yd/s, l'impact une seconde plus tard.
        let (envois, _, _) = combat.avancer(7, 1, (0.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_millis(3000));
        let go = envois.iter().find(|(op, _)| *op == opcodes::SMSG_SPELL_GO).expect("depart");
        assert!(matches!(parse_spell_go(&mut Packet::with_data(go.0, go.1.clone())), Some(CombatEvent::SpellGo { caster_guid: 7, spell_id: 133, hits, .. }) if hits == vec![guid]));
        assert!(!envois.iter().any(|(op, _)| *op == opcodes::SMSG_SPELLNONMELEEDAMAGELOG), "le projectile est en vol");
        let vie_avant = combat.vie_de(guid).unwrap().0;
        let (envois, _, _) = combat.avancer(7, 1, (0.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_millis(4050));
        let d = envois.iter().find(|(op, _)| *op == opcodes::SMSG_SPELLNONMELEEDAMAGELOG).expect("impact");
        let Some(CombatEvent::SpellDamage { spell_id: 133, damage, school_mask: 4, .. }) = parse_spell_damage_log(&mut Packet::with_data(d.0, d.1.clone())) else { panic!("degats de feu") };
        assert!((14..=22).contains(&damage) || vie_avant <= 22, "{damage}");
        assert!(combat.vie_de(guid).unwrap().0 < vie_avant);

        // Soins sur soi : 2,5 s, puis la vie remonte (plafonnee au maximum).
        combat.vie_du_joueur = 20;
        let envois = combat.lancer_un_sort(7, 2050, catalogue.fiche(2050), None, (0.0, 0.0, 0.0), t0).unwrap();
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_SPELL_START));
        let (envois, _, _) = combat.avancer(7, 1, (0.0, 0.0, 0.0), &peuplement, &mut simulation, t0 + Duration::from_millis(2500));
        let soin = envois.iter().find(|(op, _)| *op == opcodes::SMSG_SPELLHEALLOG).expect("soin");
        assert!(matches!(parse_spell_heal_log(&mut Packet::with_data(soin.0, soin.1.clone())), Some(CombatEvent::SpellHeal { spell_id: 2050, victim_guid: 7, .. })));
        assert!((66..=76).contains(&combat.vie_du_joueur), "{}", combat.vie_du_joueur);

        // Un sort inconnu du catalogue (pas de client) : visuel seul, tout de suite.
        let envois = combat.lancer_un_sort(7, 4242, None, None, (0.0, 0.0, 0.0), t0).unwrap();
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_SPELL_GO));
        // Annuler une incantation la retire.
        combat.lancer_un_sort(7, 2050, catalogue.fiche(2050), None, (0.0, 0.0, 0.0), t0).unwrap();
        assert!(combat.annuler_l_incantation(7).iter().any(|(op, _)| *op == opcodes::SMSG_SPELL_FAILURE));
        assert!(combat.incantation_du_joueur.is_none());
    }

    #[test]
    fn le_tir_automatique_touche_a_distance_et_s_arrete_a_la_mort() {
        use quest3d_net::world::combat::{parse_cast_failed, parse_combat_divers, parse_spell_damage_log, parse_spell_go};
        let c = kobold();
        let guid = guid_de_creature(&c);
        let peuplement = peuplement(&c);
        let mut simulation = Simulation::new();
        let mut combat = Combat::nouveau(100);
        let t0 = Instant::now();
        assert!(combat.commencer_le_tir(7, 133, &c, (10.0, 0.0, 0.0), t0).is_none(), "une boule de feu n'est pas un tir automatique");
        let envois = combat.commencer_le_tir(7, 75, &c, (10.0, 0.0, 0.0), t0).expect("tir");
        assert!(envois.iter().any(|(op, _)| *op == opcodes::SMSG_AI_REACTION));
        // A 50 yards : hors de portee, le serveur refuse le tir (SMSG_CAST_FAILED 97) et ne tire pas.
        let (envois, _, _) = combat.avancer(7, 1, (60.0, 0.0, 0.0), &peuplement, &mut simulation, t0);
        let echec = envois.iter().find(|(op, _)| *op == opcodes::SMSG_CAST_FAILED).expect("hors de portee");
        assert!(matches!(parse_cast_failed(&mut Packet::with_data(echec.0, echec.1.clone())), Some(CombatEvent::CastFailed { spell_id: 75, result: 97, .. })));
        assert!(!envois.iter().any(|(op, _)| *op == opcodes::SMSG_SPELL_GO));
        // A 20 yards : un tir toutes les deux secondes, jusqu'a la mort, puis SMSG_CANCEL_AUTO_REPEAT.
        let mut t = t0 + Duration::from_secs(1);
        let (mut tirs, mut degats_totaux, mut annule, mut victoire) = (0, 0u32, false, false);
        for _ in 0..80 {
            let (envois, victoires, _) = combat.avancer(7, 1, (0.0, 0.0, 0.0), &peuplement, &mut simulation, t);
            for (op, corps) in envois {
                let mut p = Packet::with_data(op, corps);
                match op {
                    opcodes::SMSG_SPELL_GO => {
                        assert!(matches!(parse_spell_go(&mut p), Some(CombatEvent::SpellGo { caster_guid: 7, spell_id: 75, hits, .. }) if hits == vec![guid]));
                        tirs += 1;
                    }
                    opcodes::SMSG_SPELLNONMELEEDAMAGELOG => {
                        let Some(CombatEvent::SpellDamage { attacker_guid: 7, spell_id: 75, damage, school_mask: 1, .. }) = parse_spell_damage_log(&mut p) else { panic!() };
                        degats_totaux += damage;
                    }
                    opcodes::SMSG_CANCEL_AUTO_REPEAT => {
                        assert!(matches!(parse_combat_divers(op, &mut p), Some(CombatEvent::AutoRepeatAnnule { guid: 7 })));
                        annule = true;
                    }
                    _ => {}
                }
            }
            if !victoires.is_empty() {
                victoire = true;
                break;
            }
            t += Duration::from_millis(500);
        }
        assert!(victoire && annule && tirs >= 2 && degats_totaux > 0, "victoire={victoire} annule={annule} tirs={tirs} degats={degats_totaux}");
        assert!(combat.tir.is_none());
        // L'arret a la demande : une annulation, puis plus rien.
        let c2 = CreaturePosee { guid_bas: 6, ..kobold() };
        combat.commencer_le_tir(7, 5019, &c2, (10.0, 0.0, 0.0), t).unwrap();
        assert_eq!(combat.arreter_le_tir(7).len(), 1);
        assert!(combat.arreter_le_tir(7).is_empty());
    }
}

#[cfg(test)]
mod tests_tsk1177 {
    use super::*;

    /// Deux lancements du meme sort sur la meme cible, dans la meme milliseconde : le client doit
    /// les voir comme deux lancements distincts.
    #[test]
    fn deux_lancements_du_meme_sort_ont_des_horodatages_distincts() {
        let lire = |(_, corps): Envoi| {
            let ev = quest3d_net::world::combat::parse_spell_go(&mut Packet::with_data(opcodes::SMSG_SPELL_GO, corps)).unwrap();
            let quest3d_net::world::combat::CombatEvent::SpellGo { timestamp, .. } = ev else { panic!() };
            timestamp
        };
        let a = lire(paquet_de_sort_lance(1, 2, 403));
        let b = lire(paquet_de_sort_lance(1, 2, 403));
        assert!(b > a, "{a} puis {b}");
    }
}
