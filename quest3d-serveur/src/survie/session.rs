//! TSK-1044 C02 : une partie de survie tenue par la session du joueur. `lancer` choisit les
//! ennemis autour du joueur et le modele de sa classe, `pas` fait avancer la partie et rend les
//! paquets a envoyer, `arreter` retire de la vue ce que la partie y avait pose.
//!
//! Le choix des ennemis et des boss reste simple ici (creatures de la carte proches du joueur) ;
//! TSK-1046 l'etendra a n'importe quelle zone.

use std::collections::HashMap;

use quest3d_net::world::opcodes;

use super::adaptateur::Adaptateur;
use super::butin::{EtatDuButin, TablesDeButin};
use super::evenements::EvenementPrevu;
use super::archetypes::Archetype;
use super::interface::{self, Ligne};
use super::partie::{Evenement, Partie, Phase, Point, Zone};
use super::profil::Profil;
use super::regles::{Armure, ModeleDeClasse, Regles, Role};
use crate::base::{Base, CreaturePosee};
use crate::peuplement::{self, champs, Champs, Peuplement};
use crate::quetes::Envoi;

/// Rayon de recherche des ennemis communs et des boss autour du joueur (yards).
pub const RAYON_DES_ENNEMIS: f32 = 150.0;
pub const RAYON_DES_BOSS: f32 = 400.0;
/// Ennemis communs retenus (les plus nombreux autour du joueur).
pub const NOMBRE_D_ENNEMIS: usize = 4;

/// `creature_template.type` des bestioles (« Critter »).
const TYPE_BESTIOLE: u32 = 8;

/// Le modele de la classe du personnage (`ChrClasses` 1 a 11) : role, armure, sort de depart
/// (lance automatiquement) et sorts que les cartes apprennent. Sorts de rang 1 de 3.3.5a.
pub fn modele_de_classe(classe: u8) -> ModeleDeClasse {
    let (role, armure, depart, sorts, portee): (Role, Armure, u32, &[u32], f32) = match classe {
        1 => (Role::Tank, Armure::Plaques, 78, &[772, 6343, 845], 2.5),
        2 => (Role::Melee, Armure::Plaques, 20271, &[26573, 879, 35395], 2.5),
        3 => (Role::Distance, Armure::Mailles, 3044, &[1978, 2643, 19434], 30.0),
        4 => (Role::Melee, Armure::Cuir, 1752, &[2098, 1776, 1329], 2.5),
        5 => (Role::Soigneur, Armure::Tissu, 585, &[589, 8092, 15407], 30.0),
        6 => (Role::Melee, Armure::Plaques, 45477, &[45462, 49998, 43265], 2.5),
        7 => (Role::Distance, Armure::Mailles, 403, &[8042, 421, 8050], 30.0),
        9 => (Role::Distance, Armure::Tissu, 686, &[172, 348, 5740], 30.0),
        11 => (Role::Distance, Armure::Cuir, 5176, &[8921, 2912, 16914], 30.0),
        // 8 mage, et toute classe inconnue.
        _ => (Role::Distance, Armure::Tissu, 133, &[116, 2136, 120, 10], 30.0),
    };
    ModeleDeClasse { classe: classe as u32, role, armure, sort_de_depart: depart, sorts: sorts.to_vec(), portee }
}

fn distance(a: Point, b: Point) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Ennemis et boss autour de `centre` : les creatures sans service (`npcflag` 0) de niveau au plus
/// `niveau + 3`, hors bestioles (type 8 : rats, insectes ; TSK-1427 suite, vus dans les Mortemines avec la
/// base complete), les plus nombreuses d'abord ; boss : celles de rang elite ou plus (`rank` >= 1)
/// dans un rayon plus large, sinon l'ennemi le plus nombreux. Rend aussi un modele par entree.
pub fn ennemis_autour(creatures: &[CreaturePosee], base: Option<&Base>, carte: u32, centre: Point, niveau: u8) -> Option<(Zone, HashMap<u32, CreaturePosee>)> {
    let candidates = |rayon: f32| creatures.iter().filter(move |c| c.carte == carte && c.drapeaux_pnj == 0 && c.type_de_creature != TYPE_BESTIOLE && distance((c.x, c.y), centre) <= rayon);
    let mut comptes: HashMap<u32, (usize, &CreaturePosee)> = HashMap::new();
    for c in candidates(RAYON_DES_ENNEMIS).filter(|c| c.niveau_max <= niveau.saturating_add(3)) {
        comptes.entry(c.entree).or_insert((0, c)).0 += 1;
    }
    if comptes.is_empty() {
        return None;
    }
    let mut tries: Vec<(u32, usize)> = comptes.iter().map(|(e, (n, _))| (*e, *n)).collect();
    tries.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let ennemis: Vec<u32> = tries.iter().take(NOMBRE_D_ENNEMIS).map(|(e, _)| *e).collect();
    let mut modeles: HashMap<u32, CreaturePosee> = ennemis.iter().map(|e| (*e, comptes[e].1.clone())).collect();

    let mut boss: Vec<u32> = Vec::new();
    if let Some(base) = base {
        for c in candidates(RAYON_DES_BOSS) {
            if !boss.contains(&c.entree) && base.gabarit(c.entree).is_some_and(|g| g.rang >= 1) {
                boss.push(c.entree);
                modeles.entry(c.entree).or_insert_with(|| c.clone());
            }
        }
    }
    boss.sort_unstable();
    if boss.is_empty() {
        boss.push(ennemis[0]);
    }
    Some((Zone { centre, palier: 1, ennemis, boss, praticable: Vec::new() }, modeles))
}

/// TSK-1427 suite : ecart horizontal et vertical au plus entre une creature et un point de l'aire
/// praticable (grille de 3 m) pour qu'elle compte comme posee dans l'aire.
const PRES_DE_L_AIRE: (f32, f32) = (4.5, 6.0);

/// TSK-1427 suite (base complete) : les creatures de `carte` posees dans l'aire praticable d'une
/// instance (`Sol::aire_de_jeu`) : a moins de 4,5 m d'un point de l'aire et 6 m de sa hauteur. Les
/// ennemis d'une partie en instance sont pris parmi elles : ceux des salles atteintes a pied depuis le
/// depart, pas ceux d'un autre etage ou de l'autre cote d'un mur.
pub fn creatures_dans_l_aire(creatures: &[CreaturePosee], carte: u32, aire: &[(f32, f32, f32)]) -> Vec<CreaturePosee> {
    let cellule = |x: f32, y: f32| ((x / 3.0).floor() as i32, (y / 3.0).floor() as i32);
    type PointDeSol = (f32, f32, f32);
    let mut grille: HashMap<(i32, i32), Vec<PointDeSol>> = HashMap::new();
    for p in aire {
        grille.entry(cellule(p.0, p.1)).or_default().push(*p);
    }
    let (dh, dz) = PRES_DE_L_AIRE;
    creatures
        .iter()
        .filter(|c| c.carte == carte)
        .filter(|c| {
            let (i, j) = cellule(c.x, c.y);
            (-2..=2).any(|di| (-2..=2).any(|dj| grille.get(&(i + di, j + dj)).is_some_and(|v| v.iter().any(|p| (p.0 - c.x).hypot(p.1 - c.y) <= dh && (p.2 - c.z).abs() <= dz))))
        })
        .cloned()
        .collect()
}

/// Une creature posee de `entree` sur la carte, modele des apparitions des evenements.
fn modele_sur_la_carte(peuplement: &Peuplement, carte: u32, entree: u32) -> Result<CreaturePosee, String> {
    peuplement
        .creatures
        .iter()
        .find(|c| c.carte == carte && c.entree == entree)
        .cloned()
        .ok_or_else(|| format!("evenement : la creature {entree} n'est pas sur cette carte"))
}

pub struct PartieEnCours {
    pub partie: Partie,
    pub adaptateur: Adaptateur,
    /// TSK-1157 : affichage du joueur a rendre a la fin, quand un archetype l'a habille.
    pub affichage_natif: Option<u32>,
    /// TSK-1157 : profil a mettre a jour a la fin (reserve, records).
    pub chemin_du_profil: Option<std::path::PathBuf>,
    /// TSK-1190 : archetype joue (0 : aucun) et zone de survie (1 a 20) si elle a ete choisie.
    pub archetype: u32,
    pub zone: Option<u32>,
    /// TSK-1427 : position du joueur (carte, x, y, z, orientation) avant la teleportation vers la zone :
    /// la fin de partie (victoire, defaite, abandon) l'y ramene.
    pub origine: Option<(u32, f32, f32, f32, f32)>,
    depuis_l_etat: f32,
    sorts_annonces: Vec<(u32, u32)>,
    close: bool,
    /// TSK-1446 C01 : armurerie ouverte : la partie ne s'avance plus (ennemis, sorts, minuterie, coffres).
    pub pause: bool,
}

/// TSK-1157 : cadence des lignes `etat` de l'interface.
const PERIODE_DE_L_ETAT_S: f32 = 0.5;

fn ligne(l: &Ligne) -> Envoi {
    crate::combat::message_systeme(&interface::ecrire(l))
}

impl PartieEnCours {
    /// Partie autour du joueur (`position` : carte, x, y, z). Rend la partie et les paquets du
    /// depart (vie du heros sur le joueur, annonce).
    /// TSK-1047 : `evenements` est la liste de la zone du joueur (`Evenements::pour_la_zone`).
    #[allow(clippy::too_many_arguments)]
    pub fn lancer(peuplement: &Peuplement, base: Option<&Base>, joueur: u64, classe: u8, niveau: u8, position: (u32, f32, f32, f32), graine: u64, evenements: Vec<EvenementPrevu>) -> Result<(Self, Vec<Envoi>), String> {
        Self::lancer_avec_secours(peuplement, None, base, joueur, classe, niveau, position, graine, evenements)
    }

    /// TSK-1427 : comme `lancer` ; `secours` (peuplement, carte, point) fournit les ennemis quand la carte
    /// de la partie n'en a aucun dans la base (base d'une seule zone, instance non importee) : la partie a
    /// lieu a `position`, avec les ennemis trouves autour du point de secours.
    #[allow(clippy::too_many_arguments)]
    pub fn lancer_avec_secours(peuplement: &Peuplement, secours: Option<(&Peuplement, u32, Point)>, base: Option<&Base>, joueur: u64, classe: u8, niveau: u8, position: (u32, f32, f32, f32), graine: u64, evenements: Vec<EvenementPrevu>) -> Result<(Self, Vec<Envoi>), String> {
        let (carte, x, y, z) = position;
        let (zone, mut modeles, (source, carte_source), de_secours) = match ennemis_autour(&peuplement.creatures, base, carte, (x, y), niveau) {
            Some((zone, modeles)) => (zone, modeles, (peuplement, carte), false),
            None => {
                let (p, c, point) = secours.ok_or_else(|| "Aucune creature a combattre autour de vous.".to_string())?;
                let (mut zone, modeles) = ennemis_autour(&p.creatures, base, c, point, niveau).ok_or_else(|| "Aucune creature a combattre autour de vous.".to_string())?;
                zone.centre = (x, y);
                (zone, modeles, (p, c), true)
            }
        };
        let mut annonce = format!("[Survie] Partie lancee : {} ennemi(s) ({:?}), boss {:?}. Tenez 15 minutes.", zone.ennemis.len(), zone.ennemis, zone.boss);
        if de_secours {
            annonce.push_str(" (Ennemis de remplacement : la base du serveur n'a pas les creatures de cette carte.)");
        }
        let mut partie = Partie::nouvelle(Regles::default(), zone, modele_de_classe(classe), TablesDeButin::default(), EtatDuButin::default(), graine);
        partie.programmer(evenements);
        for entree in partie.entrees_prevues() {
            if let std::collections::hash_map::Entry::Vacant(e) = modeles.entry(entree) {
                e.insert(modele_sur_la_carte(source, carte_source, entree)?);
            }
        }
        let mut adaptateur = Adaptateur::new(joueur, carte, z, modeles, peuplement.sol.clone());
        let m = &partie.modele;
        adaptateur.tics = std::iter::once(m.sort_de_depart).chain(m.sorts.iter().copied()).filter_map(|s| peuplement.sorts.fiche(s).map(|f| (s, f.declenche))).collect();
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_HEALTH, partie.heros.vie.round() as u32);
        champs.poser(champs::UNIT_FIELD_MAXHEALTH, partie.heros.vie_max.round() as u32);
        let envois = vec![(opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(joueur, &champs)), crate::combat::message_systeme(&annonce)];
        let mut p = Self { partie, adaptateur, affichage_natif: None, chemin_du_profil: None, archetype: 0, zone: None, origine: None, depuis_l_etat: PERIODE_DE_L_ETAT_S, sorts_annonces: Vec::new(), close: false, pause: false };
        p.charger_les_sorts_des_boss(base);
        Ok((p, envois))
    }

    /// TSK-1157 : le joueur prend l'apparence de l'archetype (sa classe est passee a `lancer`) ;
    /// `natif` est l'affichage du personnage, rendu a la fin. Rend le paquet d'apparence.
    pub fn habiller(&mut self, archetype: &Archetype, natif: u32) -> Envoi {
        self.affichage_natif = Some(natif);
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_DISPLAYID, archetype.affichage);
        for (i, arme) in archetype.armes.iter().enumerate() {
            champs.poser(champs::UNIT_VIRTUAL_ITEM_SLOT_ID + i as u32, *arme);
        }
        (opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(self.adaptateur.joueur, &champs))
    }

    /// TSK-1427 : l'aire praticable d'une instance (`Sol::aire_de_jeu`) : les apparitions s'y posent, a la
    /// hauteur de leur sol.
    pub fn poser_l_aire(&mut self, points: Vec<(f32, f32, f32)>) {
        self.partie.zone.praticable = points.iter().map(|p| (p.0, p.1)).collect();
        self.adaptateur.poser_le_praticable(&points);
    }

    /// TSK-1427 suite (« Oui contourner ») : la grille de navigation de l'aire (`Sol::grille_de_jeu`) :
    /// les ennemis contournent les murs.
    pub fn poser_la_grille(&mut self, grille: super::chemin::Grille) {
        self.partie.navigation = (!grille.is_empty()).then(|| super::chemin::Navigation::nouvelle(grille));
    }

    /// TSK-1157 : le profil (reserve, compteur des legendaires) : son etat du butin sert la partie.
    pub fn suivre_le_profil(&mut self, chemin: std::path::PathBuf) {
        self.partie.etat_butin = Profil::charger(&chemin).etat_du_butin;
        self.chemin_du_profil = Some(chemin);
    }

    /// TSK-1190 C04 : les boss de la partie sont les elites de la zone de survie choisie (`zones.rs`),
    /// ceux qui sont poses sur cette carte ; sans aucun, ceux des environs restent. Rend les retenus.
    /// TSK-1190 C04 : les sorts du client des boss de la partie, lus dans la base.
    pub fn charger_les_sorts_des_boss(&mut self, base: Option<&Base>) {
        let Some(base) = base else { return };
        self.partie.sorts_de_boss = self.partie.zone.boss.iter().map(|&e| (e, base.sorts_de_creature(e))).filter(|(_, s)| !s.is_empty()).collect();
    }

    pub fn prendre_les_boss_de_la_zone(&mut self, peuplement: &Peuplement, boss: &[u32]) -> Vec<u32> {
        let carte = self.adaptateur.carte;
        let retenus: Vec<(u32, CreaturePosee)> = boss.iter().filter_map(|&e| modele_sur_la_carte(peuplement, carte, e).ok().map(|m| (e, m))).collect();
        if retenus.is_empty() {
            return Vec::new();
        }
        self.partie.zone.boss = retenus.iter().map(|(e, _)| *e).collect();
        for (e, m) in retenus {
            self.adaptateur.modeles.entry(e).or_insert(m);
        }
        self.partie.zone.boss.clone()
    }

    /// TSK-1157 : la ligne `debut` de l'interface.
    pub fn debut(&self, archetype: u32) -> Envoi {
        let boss_s = self.partie.calendrier_des_boss().into_iter().map(|(t, _)| t).collect();
        ligne(&Ligne::Debut { archetype, duree_s: self.partie.regles.duree_s, boss_s })
    }

    /// TSK-1189 C04 : l'equipement de l'archetype joue s'applique au heros au lancement : vie a jour
    /// et un message qui dit ce qui est porte (TSK-1157 Q4 : et les totaux de Zone, Duree, Epines).
    pub fn appliquer_l_equipement(&mut self) -> Vec<Envoi> {
        let (Some(chemin), true) = (self.chemin_du_profil.as_ref(), self.archetype != 0) else { return Vec::new() };
        let equipe = Profil::charger(chemin).archetypes.get(&self.archetype).map(|a| a.equipe.clone()).unwrap_or_default();
        if equipe.is_empty() {
            return Vec::new();
        }
        for o in &equipe {
            self.partie.equiper_le_heros(o);
        }
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_HEALTH, self.partie.heros.vie.round() as u32);
        champs.poser(champs::UNIT_FIELD_MAXHEALTH, self.partie.heros.vie_max.round() as u32);
        let mut texte = format!("[Survie] Equipement : {} objet(s) porte(s).", equipe.len());
        let h = &self.partie.heros;
        if h.zone + h.duree + h.epines > 0.0 {
            texte.push_str(&format!(" Zone +{:.0} %, duree +{:.0} %, epines {:.0} %.", h.zone, h.duree, h.epines));
        }
        vec![(opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(self.adaptateur.joueur, &champs)), crate::combat::message_systeme(&texte)]
    }

    /// TSK-1446 C04 : l'equipement de l'archetype joue a change en partie (`avant` -> `apres`) : le heros est
    /// recalcule, sa vie mise a jour sur le joueur.
    pub fn reequiper(&mut self, avant: &[super::butin::Objet], apres: &[super::butin::Objet]) -> Vec<Envoi> {
        self.partie.changer_d_equipement(avant, apres);
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_HEALTH, self.partie.heros.vie.round() as u32);
        champs.poser(champs::UNIT_FIELD_MAXHEALTH, self.partie.heros.vie_max.round() as u32);
        vec![(opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(self.adaptateur.joueur, &champs))]
    }

    /// TSK-1157 Q1 : l'arbre du heros joue s'applique au lancement, apres l'equipement : Maitrise,
    /// Eveil, Apogee, Choix, Relance, Second souffle. Rend la vie a jour, les relances et un message.
    pub fn appliquer_l_arbre(&mut self) -> Vec<Envoi> {
        let (Some(chemin), true) = (self.chemin_du_profil.as_ref(), self.archetype != 0) else { return Vec::new() };
        let achetes = Profil::charger(chemin).archetypes.get(&self.archetype).map(|a| a.arbre.clone()).unwrap_or_default();
        if achetes.is_empty() {
            return Vec::new();
        }
        let effets = super::arbre::effets(&achetes, &self.partie.modele);
        self.partie.appliquer_l_arbre(&effets);
        let mut champs = Champs::nouveau();
        champs.poser(champs::UNIT_FIELD_HEALTH, self.partie.heros.vie.round() as u32);
        champs.poser(champs::UNIT_FIELD_MAXHEALTH, self.partie.heros.vie_max.round() as u32);
        let mut v = vec![
            (opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(self.adaptateur.joueur, &champs)),
            crate::combat::message_systeme(&format!("[Survie] Arbre du heros : {} noeud(s) actif(s).", achetes.len())),
        ];
        if self.partie.relances > 0 {
            v.push(ligne(&Ligne::Relances(self.partie.relances)));
        }
        v
    }

    /// TSK-1157 Q1 : `.survie relance` : de nouvelles cartes (noeud Relance, une par partie).
    pub fn relancer(&mut self) -> Option<Vec<Envoi>> {
        let cartes = self.partie.relancer()?;
        Some(vec![ligne(&Ligne::Cartes(cartes)), ligne(&Ligne::Relances(self.partie.relances))])
    }

    /// TSK-1157 Q3 : la progression des zones du compte (`.survie zones`, et dans `.survie objets`).
    pub fn ligne_des_zones(profil: &Profil) -> Envoi {
        ligne(&Ligne::Zones { ouvertes: profil.zones_ouvertes(), terminees: profil.zones_terminees.iter().copied().collect() })
    }

    /// TSK-1157 : reponse a `.survie objets` : profil, reserve, objets de la partie, catalogue.
    /// TSK-1189 C04 : avec un archetype, son coffre (« coffre ») et son equipement (« equipe »), dans
    /// l'ordre que `.survie equiper` / `.survie retirer` numerotent.
    pub fn lignes_d_objets(partie: Option<&Partie>, profil: &Profil, archetype: Option<u32>) -> Vec<Envoi> {
        let tables = partie.map(|p| p.butin.clone()).unwrap_or_default();
        let mut v = vec![ligne(&Ligne::Profil {
            parties: profil.parties,
            victoires: profil.victoires,
            meilleur_temps_s: profil.meilleur_temps_s,
            meilleur_niveau: profil.meilleur_niveau,
            reserve: profil.reserve.len() as u32,
            or_: profil.or_,
        })];
        if let Some(id) = archetype {
            let a = profil.archetypes.get(&id).cloned().unwrap_or_default();
            let zones = profil.zones_ouvertes();
            v.push(ligne(&Ligne::Archetype { id, xp: a.xp, niveau: a.niveau(), parties: a.parties, victoires: a.victoires, or_: a.or_, zones, boss: a.boss_battus.iter().copied().collect() }));
        }
        v.push(Self::ligne_des_zones(profil));
        match archetype.and_then(|a| profil.archetypes.get(&a)) {
            Some(a) => {
                v.extend(a.equipe.iter().map(|o| ligne(&interface::ligne_d_objet(o, "equipe", &tables))));
                v.extend(a.coffre.iter().map(|o| {
                    let mut l = interface::ligne_d_objet(o, "coffre", &tables);
                    if let Ligne::Objet { ecart, .. } = &mut l {
                        *ecart = interface::ecart_d_objet(o, a.equipe.iter().find(|e| e.emplacement == o.emplacement), &tables);
                    }
                    ligne(&l)
                }));
            }
            None => v.extend(profil.reserve.iter().map(|o| ligne(&interface::ligne_d_objet(o, "reserve", &tables)))),
        }
        if let Some(p) = partie {
            v.extend(p.objets_trouves.iter().map(|o| ligne(&interface::ligne_d_objet(o, "partie", &tables))));
        }
        v.extend(interface::catalogue(&tables).iter().map(ligne));
        v.push(ligne(&Ligne::ObjetsFin));
        v
    }

    /// TSK-1157 : les lignes d'interface d'un pas : evenements notables, sorts quand ils changent,
    /// etat du heros toutes les `PERIODE_DE_L_ETAT_S`.
    fn lignes_d_interface(&mut self, evenements: &[Evenement], dt: f32) -> Vec<Envoi> {
        let mut v = Vec::new();
        for e in evenements {
            match e {
                Evenement::NiveauGagne { cartes, .. } => v.push(ligne(&Ligne::Cartes(cartes.clone()))),
                Evenement::BossAnnonce { entree, final_, .. } => v.push(ligne(&Ligne::Boss { entree: *entree, final_: *final_ })),
                Evenement::Annonce { texte } => v.push(ligne(&Ligne::Annonce(texte.clone()))),
                Evenement::Coffre { objets, .. } => v.extend(objets.iter().map(|o| ligne(&interface::ligne_d_objet(o, "partie", &self.partie.butin)))),
                Evenement::Fin { victoire, temps_s, niveau, tues } => {
                    v.push(ligne(&Ligne::Fin { victoire: *victoire, temps_s: *temps_s, niveau: *niveau, tues: *tues, objets: self.partie.objets_trouves.len() as u32, or_: self.partie.or_ }))
                }
                _ => {}
            }
        }
        let sorts: Vec<(u32, u32)> = self.partie.heros.sorts.iter().map(|s| (s.sort, s.rang)).collect();
        if sorts != self.sorts_annonces {
            v.push(ligne(&Ligne::Sorts(sorts.clone())));
            self.sorts_annonces = sorts;
        }
        self.depuis_l_etat += dt;
        if self.depuis_l_etat >= PERIODE_DE_L_ETAT_S {
            self.depuis_l_etat = 0.0;
            let h = &self.partie.heros;
            v.push(ligne(&Ligne::Etat {
                temps_s: self.partie.temps_s,
                niveau: h.niveau,
                xp: h.xp,
                xp_suivant: self.partie.regles.xp_pour_suivant(h.niveau),
                vie: h.vie.max(0.0).round() as u32,
                vie_max: h.vie_max.round() as u32,
                tues: self.partie.tues,
                or_: self.partie.or_,
            }));
        }
        v
    }

    /// TSK-1157 : une fois, a la fin ou a l'arret : reserve et records dans le profil.
    /// TSK-1157 Q1 : verse les eclats de la partie au heros (meme en defaite) ; rend la ligne `eclats`.
    fn clore(&mut self) -> Option<Envoi> {
        if std::mem::replace(&mut self.close, true) {
            return None;
        }
        let chemin = self.chemin_du_profil.clone()?;
        let mut profil = Profil::charger(&chemin);
        let p = &self.partie;
        let victoire = p.phase == Phase::Victoire;
        // Avant `clore_l_archetype`, qui marque la zone finie (prime de premiere fin) et ajoute l'XP de la
        // partie (le bonus de niveau est celui du debut de la partie).
        let niveau = profil.archetypes.get(&self.archetype).map_or(1, |a| a.niveau());
        let gagnes = profil.verser_les_eclats(self.archetype, self.zone, p.temps_s, p.boss_vaincus, victoire);
        let solde = profil.archetypes.get(&self.archetype).map_or(0, |a| a.eclats);
        profil.clore(&p.objets_trouves, &p.etat_butin, p.phase == Phase::Victoire, p.temps_s, p.heros.niveau);
        profil.clore_l_archetype(self.archetype, self.zone, &p.objets_trouves, p.phase == Phase::Victoire, p.tues, p.heros.niveau);
        profil.gagner_de_l_or(self.archetype, p.or_);
        if let Err(e) = profil.enregistrer(&chemin) {
            eprintln!("[survie] profil {} : {e}", chemin.display());
        }
        (self.archetype != 0).then(|| ligne(&Ligne::Eclats { gagnes, solde, niveau }))
    }

    /// Un pas de `dt` secondes, le heros a la position du joueur. Le booleen dit si la partie est finie.
    pub fn pas(&mut self, position: Point, dt: f32) -> (Vec<Envoi>, bool) {
        if self.pause {
            return (Vec::new(), false);
        }
        self.partie.heros.position = position;
        let evenements = self.partie.avancer(dt, (0.0, 0.0));
        let mut envois = self.adaptateur.traduire(&evenements, dt);
        envois.extend(self.lignes_d_interface(&evenements, dt));
        let finie = matches!(self.partie.phase, Phase::Victoire | Phase::Defaite);
        if finie {
            envois.extend(self.arreter());
        }
        (envois, finie)
    }

    /// TSK-1177 : `.survie stop` : la partie finit en defaite (ligne `fin`, sinon l'interface du
    /// client restait sur la partie, barre d'action comprise), puis `arreter`.
    pub fn abandonner(&mut self) -> Vec<Envoi> {
        let p = &self.partie;
        let mut v = vec![ligne(&Ligne::Fin { victoire: false, temps_s: p.temps_s, niveau: p.heros.niveau, tues: p.tues, objets: p.objets_trouves.len() as u32, or_: p.or_ })];
        v.extend(self.arreter());
        v
    }

    /// Retire de la vue les ennemis et corps encore visibles.
    pub fn arreter(&mut self) -> Vec<Envoi> {
        let mut v: Vec<Envoi> = self.clore().into_iter().collect();
        let guids = self.adaptateur.oublier_tout();
        if !guids.is_empty() {
            v.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_hors_de_portee(&guids)));
        }
        // TSK-1157 : le personnage reprend son apparence.
        if let Some(natif) = self.affichage_natif.take() {
            let mut champs = Champs::nouveau();
            champs.poser(champs::UNIT_FIELD_DISPLAYID, natif);
            for i in 0..3 {
                champs.poser(champs::UNIT_VIRTUAL_ITEM_SLOT_ID + i, 0);
            }
            v.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(self.adaptateur.joueur, &champs)));
        }
        v
    }

    /// TSK-1047 : `.survie evenement <json>` ; la creature nommee doit exister sur la carte.
    pub fn ajouter_evenement(&mut self, peuplement: &Peuplement, json: &str) -> Result<String, String> {
        let e = EvenementPrevu::lire(json)?;
        if let Some(entree) = e.entree {
            if !self.adaptateur.modeles.contains_key(&entree) {
                let m = modele_sur_la_carte(peuplement, self.adaptateur.carte, entree)?;
                self.adaptateur.modeles.insert(entree, m);
            }
        }
        let resume = format!("{:?} dans {:.0} s", e.genre, e.a);
        self.partie.ajouter(e);
        Ok(resume)
    }

    /// TSK-1043 : `.survie charge <n>` : `n` ennemis de la zone apparaissent tout de suite en cercles autour
    /// du heros et le chargent (nuees de 200 au plus) ; le plafond d'ennemis vivants passe a `n` s'il est plus bas.
    pub fn charge(&mut self, n: u32) {
        self.partie.regles.vivants_max = self.partie.regles.vivants_max.max(n as usize);
        let mut reste = n;
        while reste > 0 {
            let nombre = reste.min(super::evenements::NOMBRE_MAX);
            reste -= nombre;
            self.partie.ajouter(EvenementPrevu { a: 0.0, genre: super::evenements::Genre::Nuee, nombre: Some(nombre), toutes_les: None, entree: None, texte: None, final_: false });
        }
    }

    /// `.survie carte <n>` (1..). Reussi : la ligne `cartes|` vide qui ferme le choix chez le client, quel que soit le
    /// moyen du choix (clic, clavier, chat, bouton du telephone).
    pub fn choisir(&mut self, n: usize) -> Option<Envoi> {
        (n >= 1 && self.partie.choisir(n - 1)).then(|| ligne(&Ligne::Cartes(Vec::new())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survie::partie::Evenement;
    use quest3d_net::packet::Packet;
    use quest3d_net::world::monster_move::parse_monster_move;
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};
    use std::collections::HashSet;

    fn creature(guid_bas: u32, entree: u32, x: f32, y: f32, niveau: u8, pnj: u32) -> CreaturePosee {
        CreaturePosee {
            guid_bas,
            entree,
            carte: 0,
            x,
            y,
            z: 50.0,
            orientation: 0.0,
            type_de_mouvement: 0,
            rayon_d_errance: 0.0,
            chemin: None,
            niveau_min: niveau,
            niveau_max: niveau,
            faction: 32,
            drapeaux_pnj: pnj,
            drapeaux_d_unite: 0,
            vitesse_de_marche: 1.0,
            vitesse_de_course: 1.0,
            modif_vie: 1.0,
            classe: 1,
            modele: 903,
            echelle: 1.0,
            menu: 0,
            argent_min: 0,
            argent_max: 0,
            type_de_creature: 1,
            equipement: [0; 3],
            butin: 0,
        }
    }

    #[test]
    fn les_ennemis_sont_les_creatures_proches_sans_service_et_de_niveau_raisonnable() {
        let c = vec![
            creature(1, 299, 10.0, 0.0, 2, 0),
            creature(2, 299, 20.0, 0.0, 2, 0),
            creature(3, 113, 30.0, 0.0, 3, 0),
            creature(4, 1642, 5.0, 0.0, 30, 0),  // trop fort
            creature(5, 823, 5.0, 0.0, 20, 2),   // donneur de quete
            creature(6, 40, 500.0, 0.0, 2, 0),   // trop loin
            CreaturePosee { type_de_creature: TYPE_BESTIOLE, ..creature(7, 4075, 5.0, 0.0, 1, 0) }, // bestiole
            CreaturePosee { type_de_creature: TYPE_BESTIOLE, ..creature(8, 4075, 6.0, 0.0, 1, 0) },
            CreaturePosee { type_de_creature: TYPE_BESTIOLE, ..creature(9, 4075, 7.0, 0.0, 1, 0) },
        ];
        let (zone, modeles) = ennemis_autour(&c, None, 0, (0.0, 0.0), 1).expect("une zone");
        assert_eq!(zone.ennemis, vec![299, 113], "les plus nombreux d'abord");
        assert_eq!(zone.boss, vec![299], "sans base, le boss est l'ennemi le plus nombreux");
        assert!(modeles.contains_key(&299) && modeles.contains_key(&113));
        assert!(ennemis_autour(&c, None, 1, (0.0, 0.0), 1).is_none(), "rien sur une autre carte");
    }

    #[test]
    fn chaque_classe_a_un_modele_et_le_mage_par_defaut() {
        for classe in [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 11] {
            let m = modele_de_classe(classe);
            assert!(m.sort_de_depart != 0 && !m.sorts.is_empty(), "classe {classe}");
            assert_eq!(m.portee > 5.0, matches!(m.role, Role::Distance | Role::Soigneur), "classe {classe}");
        }
        assert_eq!(modele_de_classe(12).sort_de_depart, 133);
    }

    /// TSK-1046 C04 : dans la vallee des Epreuves (base Durotar), les sangliers et scorpides sont des
    /// ennemis (la base d'avant couvrait Mulgore : aucun).
    #[test]
    fn la_vallee_des_epreuves_a_ses_ennemis() {
        let chemin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests_data/acore/durotar.sqlite");
        let base = crate::base::Base::ouvrir(&chemin).unwrap();
        let peuplement = Peuplement::charger_avec_les_evenements(&base, 1, &[]);
        let (zone, _) = ennemis_autour(&peuplement.creatures, Some(&base), 1, (-618.5, -4251.7), 1).expect("des ennemis");
        assert!(zone.ennemis.len() >= 2, "{:?}", zone.ennemis);
        // Depart de la zone 2 (Durotar, pres de Tranchecolline), au niveau de la zone (3 x 3).
        let (x, y, _) = crate::survie::zones::zone(2).unwrap().depart;
        assert!(ennemis_autour(&peuplement.creatures, Some(&base), 1, (x, y), 9).is_some());
    }

    /// TSK-1190 C04 : les boss d'une zone choisie remplacent ceux des environs, s'ils sont sur la carte ;
    /// aucun sur la carte : les boss d'origine restent.
    #[test]
    fn les_boss_de_la_zone_remplacent_ceux_des_environs() {
        let mut peuplement = Peuplement::vide();
        peuplement.creatures = vec![creature(1, 299, 10.0, 0.0, 2, 0), creature(2, 448, 3000.0, 0.0, 11, 0)];
        let (mut p, _) = PartieEnCours::lancer(&peuplement, None, 0x42, 8, 1, (0, 0.0, 0.0, 50.0), 7, Vec::new()).unwrap();
        assert_eq!(p.partie.zone.boss, vec![299]);
        assert!(p.prendre_les_boss_de_la_zone(&peuplement, &[9999]).is_empty());
        assert_eq!(p.partie.zone.boss, vec![299], "aucun sur la carte : inchanges");
        assert_eq!(p.prendre_les_boss_de_la_zone(&peuplement, &[448, 9999]), vec![448]);
        assert_eq!(p.partie.zone.boss, vec![448]);
        assert!(p.adaptateur.modeles.contains_key(&448), "le boss a son modele pour apparaitre");
    }

    /// TSK-1047 : `.survie evenement` ; une creature absente de la carte est refusee, une banniere
    /// devient un message systeme, une meute nommee apparait avec son modele.
    #[test]
    fn un_evenement_du_mj_passe_jusqu_aux_paquets() {
        let mut peuplement = Peuplement::vide();
        peuplement.creatures = vec![creature(1, 299, 10.0, 0.0, 2, 0), creature(2, 113, 30.0, 0.0, 3, 0), creature(3, 1642, 900.0, 0.0, 30, 0)];
        let (mut p, _) = PartieEnCours::lancer(&peuplement, None, 0x42, 8, 1, (0, 0.0, 0.0, 50.0), 7, Vec::new()).unwrap();
        assert!(p.ajouter_evenement(&peuplement, r#"{ "a": 0, "type": "meute", "entree": 4242 }"#).unwrap_err().contains("4242"));
        assert!(p.ajouter_evenement(&peuplement, r#"{ "a": 0, "type": "dragon" }"#).is_err());
        // 1642 est trop loin pour etre un ennemi de la zone, mais il est sur la carte : son modele est pris.
        p.ajouter_evenement(&peuplement, r#"{ "a": 0, "type": "meute", "nombre": 3, "entree": 1642, "texte": "Renforts !" }"#).unwrap();
        let (envois, _) = p.pas((0.0, 0.0), 0.25);
        let creations: Vec<u32> = envois
            .iter()
            .filter(|(op, _)| *op == opcodes::SMSG_UPDATE_OBJECT)
            .flat_map(|(op, c)| parse_update_object(Packet::with_data(*op, c.clone())))
            .filter_map(|u| if let ObjectUpdate::Create { fields, .. } = u { fields.entry } else { None })
            .collect();
        assert_eq!(creations.iter().filter(|e| **e == 1642).count(), 3, "{creations:?}");
        assert!(envois.iter().any(|(op, c)| *op == opcodes::SMSG_MESSAGECHAT && String::from_utf8_lossy(c).contains("Renforts !")));
    }

    /// TSK-1043 : la charge fait apparaitre exactement `n` ennemis au pas suivant, au-dela du plafond par defaut.
    #[test]
    fn la_charge_fait_apparaitre_n_ennemis() {
        let mut peuplement = Peuplement::vide();
        peuplement.creatures = vec![creature(1, 299, 10.0, 0.0, 2, 0), creature(2, 113, 30.0, 0.0, 3, 0)];
        for n in [50u32, 400] {
            let (mut p, _) = PartieEnCours::lancer(&peuplement, None, 0x42, 8, 1, (0, 0.0, 0.0, 50.0), 7, Vec::new()).unwrap();
            p.charge(n);
            let (envois, _) = p.pas((0.0, 0.0), 0.01);
            let creees: usize = envois
                .iter()
                .filter(|(op, _)| *op == opcodes::SMSG_UPDATE_OBJECT)
                .flat_map(|(op, c)| parse_update_object(Packet::with_data(*op, c.clone())))
                .filter(|u| matches!(u, ObjectUpdate::Create { .. }))
                .count();
            // Le pas peut aussi faire apparaitre un ennemi courant.
            assert!(creees as u32 >= n && creees as u32 <= n + 1, "n = {n} : {creees} creations");
        }
    }

    /// TSK-1427 C02 sur les vraies donnees (`QUEST3D_MPQ_CLIENT`) : une partie dans les Mortemines
    /// (donjon a tuiles) et une dans le Coeur du Magma (raid a WMO global), avec l'aire praticable lue
    /// dans les WMO : une minute de partie, et chaque ennemi apparait sur un point de l'aire, a la hauteur
    /// d'un sol reel de l'instance (pas dans le vide ni dans un mur).
    #[test]
    fn les_ennemis_apparaissent_sur_le_sol_d_un_donjon_et_d_un_raid() {
        let Some(d) = std::env::var_os("QUEST3D_MPQ_CLIENT").map(std::path::PathBuf::from) else { return };
        let sol = std::sync::Arc::new(crate::sol::Sol::depuis_le_client(&d).expect("client"));
        for n in [22u32, 27] {
            let zs = crate::survie::zones::zone(n).unwrap();
            let (x, y, h) = sol.depart_de_survie(zs.carte, zs.depart).expect("depart");
            let mut peuplement = Peuplement::vide();
            peuplement.sol = Some(sol.clone());
            // Ennemis de remplacement (Elwynn) : seule compte ici leur position.
            let mut secours = Peuplement::vide();
            secours.creatures = vec![creature(1, 299, 10.0, 0.0, 2, 0), creature(2, 113, 30.0, 0.0, 3, 0)];
            let (mut p, _) = PartieEnCours::lancer_avec_secours(&peuplement, Some((&secours, 0, (0.0, 0.0))), None, 0x42, 8, 1, (zs.carte, x, y, h + 0.5), 11, Vec::new()).expect("lancement");
            let aire = sol.aire_de_jeu(zs.carte, (x, y, h + 0.5), p.partie.regles.rayon_aire);
            assert!(aire.len() >= 100, "{} : {} points", zs.nom, aire.len());
            p.poser_l_aire(aire.clone());
            p.partie.banc = true;
            let c = sol.collision(zs.carte).expect("collision");
            let mut apparus = 0;
            for _ in 0..240 {
                if matches!(p.partie.phase, Phase::ChoixDeCartes(_)) {
                    p.choisir(1);
                }
                let (envois, _) = p.pas((x, y), 0.25);
                for (op, corps) in envois.into_iter().filter(|(op, _)| *op == opcodes::SMSG_UPDATE_OBJECT) {
                    for u in parse_update_object(Packet::with_data(op, corps)) {
                        let ObjectUpdate::Create { position: Some(q), object_type, .. } = u else { continue };
                        if object_type != quest3d_net::world::update_object::ObjectType::Unit {
                            continue;
                        }
                        apparus += 1;
                        assert!(aire.iter().any(|a| (a.0 - q.x).abs() < 0.01 && (a.1 - q.y).abs() < 0.01 && (a.2 - q.z).abs() < 0.01), "{} : ({}, {}, {}) hors de l'aire", zs.nom, q.x, q.y, q.z);
                        let sols: Vec<f32> = c.sols(q.x, q.y).into_iter().chain(sol.hauteur(zs.carte, q.x, q.y)).collect();
                        assert!(sols.iter().any(|s| (s - q.z).abs() < 0.01), "{} : ({}, {}, {}) pas sur un sol {sols:?}", zs.nom, q.x, q.y, q.z);
                    }
                }
            }
            println!("[instances] {} : {apparus} ennemis apparus sur le sol ({} points praticables)", zs.nom, aire.len());
            assert!(apparus >= 20, "{} : {apparus} apparitions", zs.nom);
        }
    }

    /// TSK-1427 suite : seules les creatures posees dans l'aire (pres d'un point, a sa hauteur, sur la
    /// carte) sont retenues : pas celle d'un autre etage, ni celle d'une salle hors de l'aire.
    #[test]
    fn seules_les_creatures_posees_dans_l_aire_sont_retenues() {
        let aire = [(0.0, 0.0, 10.0), (3.0, 0.0, 10.0), (6.0, 0.0, 11.0)];
        let mut c = vec![creature(1, 299, 3.5, 1.0, 2, 0), creature(2, 113, 3.0, 0.0, 2, 0), creature(3, 40, 20.0, 0.0, 2, 0), creature(4, 41, 6.0, 4.0, 2, 0)];
        c[0].z = 10.5;
        c[1].z = 30.0; // etage du dessus
        c[3].z = 11.0;
        c[3].carte = 36;
        let gardees = creatures_dans_l_aire(&c, 0, &aire);
        assert_eq!(gardees.iter().map(|c| c.guid_bas).collect::<Vec<_>>(), vec![1]);
        assert_eq!(creatures_dans_l_aire(&c, 36, &aire).len(), 1, "l'autre carte");
        assert!(creatures_dans_l_aire(&c, 0, &[]).is_empty());
    }

    /// TSK-1427 suite, sur les vraies donnees (`QUEST3D_MPQ_CLIENT` et `QUEST3D_SERVEUR_BASE`, la base
    /// complete d'AzerothCore) : dans les Mortemines, le Coeur du Magma et Stratholme (et Uldaman,
    /// Onyxia), les ennemis sont les creatures de l'instance posees dans l'aire (aucun remplacement), les
    /// boss sont ceux de la zone, et sur une minute de partie (heros immobile au depart) chaque ennemi
    /// apparait sur l'aire et ses trajets autour des murs ne traversent aucun triangle des WMO.
    #[test]
    fn les_ennemis_des_instances_viennent_de_la_base_complete_et_contournent_les_murs() {
        let (Some(d), Some(b)) = (std::env::var_os("QUEST3D_MPQ_CLIENT"), std::env::var_os("QUEST3D_SERVEUR_BASE")) else { return };
        let base = crate::base::Base::ouvrir(std::path::Path::new(&b)).expect("base");
        assert!(base.complete() && base.indexee(), "base complete et indexee attendue");
        let sol = std::sync::Arc::new(crate::sol::Sol::depuis_le_client(std::path::Path::new(&d)).expect("client"));
        for n in [22u32, 27, 30, 29, 31] {
            let zs = crate::survie::zones::zone(n).unwrap();
            let t0 = std::time::Instant::now();
            let creatures = base.creatures_de_la_carte(zs.carte);
            let charge = t0.elapsed();
            let (x, y, h) = sol.depart_de_survie(zs.carte, zs.depart).expect("depart");
            let t1 = std::time::Instant::now();
            let (aire, grille) = sol.grille_de_jeu(zs.carte, (x, y, h + 0.5), 90.0).expect("aire");
            let calcul = t1.elapsed();
            let dans = creatures_dans_l_aire(&creatures, zs.carte, &aire);
            println!("[base complete] {} (carte {}) : {} creatures lues en {charge:?}, aire de {} points et grille en {calcul:?}, {} creatures dans l'aire", zs.nom, zs.carte, creatures.len(), aire.len(), dans.len());
            let mut de_la_carte = Peuplement::vide();
            de_la_carte.creatures = creatures;
            de_la_carte.sol = Some(sol.clone());
            let mut dans_l_aire = Peuplement::vide();
            dans_l_aire.creatures = if dans.is_empty() { de_la_carte.creatures.clone() } else { dans.clone() };
            dans_l_aire.sol = Some(sol.clone());
            let niveau = crate::survie::zones::niveau_des_ennemis(zs);
            let (mut p, envois) = PartieEnCours::lancer_avec_secours(&dans_l_aire, None, Some(&base), 0x42, 8, niveau, (zs.carte, x, y, h + 0.5), 11, Vec::new()).expect("ennemis de l'instance");
            assert!(!envois.iter().any(|(_, c)| String::from_utf8_lossy(c).contains("remplacement")));
            let entrees_de_l_aire: HashSet<u32> = dans_l_aire.creatures.iter().map(|c| c.entree).collect();
            assert!(p.partie.zone.ennemis.iter().all(|e| entrees_de_l_aire.contains(e)), "{:?}", p.partie.zone.ennemis);
            assert!(p.partie.zone.ennemis.iter().all(|e| base.gabarit(*e).is_some_and(|g| !g.nom.contains("Rat"))), "pas de bestiole");
            p.partie.zone.palier = crate::survie::zones::palier(zs);
            let retenus = p.prendre_les_boss_de_la_zone(&de_la_carte, zs.boss);
            assert!(!retenus.is_empty() && retenus.iter().all(|b| zs.boss.contains(b)), "{} : boss {retenus:?}", zs.nom);
            let noms: Vec<String> = p.partie.zone.ennemis.iter().chain(&retenus).map(|e| base.gabarit(*e).map_or(e.to_string(), |g| g.nom)).collect();
            println!("[base complete]   ennemis {:?} et boss {:?} : {noms:?}", p.partie.zone.ennemis, retenus);
            if [22, 27, 30].contains(&n) {
                assert!(!dans.is_empty(), "{} : des creatures de l'instance dans l'aire", zs.nom);
            }
            p.poser_l_aire(aire.clone());
            p.poser_la_grille(grille);
            p.partie.banc = true;
            let c = sol.collision(zs.carte).expect("collision");
            let attendues: HashSet<u32> = p.partie.zone.ennemis.iter().chain(&p.partie.zone.boss).copied().collect();
            let (mut apparus, mut trajets, mut segments, mut traverses) = (0, 0, 0, 0);
            // Le heros se tient a 30 m du depart, sur l'aire : les ennemis qui apparaissent de l'autre cote
            // d'un mur doivent le contourner.
            let (hx, hy, _) = *aire.iter().min_by(|a, b| ((a.0 - x).hypot(a.1 - y) - 30.0).abs().total_cmp(&((b.0 - x).hypot(b.1 - y) - 30.0).abs())).unwrap();
            for _ in 0..240 {
                if matches!(p.partie.phase, Phase::ChoixDeCartes(_)) {
                    p.choisir(1);
                }
                let (envois, _) = p.pas((hx, hy), 0.25);
                for (op, corps) in envois {
                    if op == opcodes::SMSG_MONSTER_MOVE {
                        let m = quest3d_net::world::monster_move::decode_monster_move(&mut Packet::with_data(op, corps), false).expect("deplacement lisible");
                        if m.points.len() > 1 {
                            trajets += 1;
                            let mut a = m.start;
                            for q in &m.points {
                                segments += 1;
                                if c.coupe([a.0, a.1, a.2 + 1.0], [q.x, q.y, q.z + 1.0]) {
                                    traverses += 1;
                                }
                                a = (q.x, q.y, q.z);
                            }
                        }
                        continue;
                    }
                    if op != opcodes::SMSG_UPDATE_OBJECT {
                        continue;
                    }
                    for u in parse_update_object(Packet::with_data(op, corps)) {
                        let ObjectUpdate::Create { position: Some(q), object_type, fields, .. } = u else { continue };
                        if object_type != quest3d_net::world::update_object::ObjectType::Unit {
                            continue;
                        }
                        apparus += 1;
                        assert!(fields.entry.is_some_and(|e| attendues.contains(&e)), "{} : entree {:?}", zs.nom, fields.entry);
                        assert!(aire.iter().any(|a| (a.0 - q.x).abs() < 0.01 && (a.1 - q.y).abs() < 0.01), "{} : ({}, {}) hors de l'aire", zs.nom, q.x, q.y);
                    }
                }
            }
            println!("[base complete]   {apparus} apparitions, {trajets} trajets autour des murs ({segments} segments, {traverses} a travers un triangle)");
            assert!(apparus >= 20, "{} : {apparus}", zs.nom);
            assert_eq!(traverses, 0, "{} : un trajet traverse un mur", zs.nom);
        }
    }

    /// TSK-1157 Q1 : au lancement, l'arbre du heros (profil) s'applique ; a l'abandon, la ligne `eclats`
    /// suit la ligne `fin`, et les eclats sont dans le profil (defaite comprise).
    #[test]
    fn l_arbre_s_applique_et_l_abandon_verse_les_eclats() {
        use crate::survie::arbre::Noeud;
        let dossier = std::env::temp_dir().join(format!("q3d_session_eclats_{}", std::process::id()));
        let chemin = dossier.join("survie_profil.json");
        let mut profil = Profil::default();
        let mage = profil.archetypes.entry(8).or_default();
        mage.eclats = 200;
        mage.acheter(Noeud::Maitrise(1), 5).unwrap();
        mage.acheter(Noeud::Eveil(1), 5).unwrap();
        mage.acheter(Noeud::Choix, 5).unwrap();
        mage.acheter(Noeud::Relance, 5).unwrap();
        assert_eq!(mage.eclats, 5);
        profil.enregistrer(&chemin).unwrap();

        let mut peuplement = Peuplement::vide();
        peuplement.creatures = vec![creature(1, 299, 10.0, 0.0, 2, 0)];
        let (mut p, _) = PartieEnCours::lancer(&peuplement, None, 0x42, 8, 1, (0, 0.0, 0.0, 50.0), 7, Vec::new()).unwrap();
        p.suivre_le_profil(chemin.clone());
        p.archetype = 8;
        p.zone = Some(1);
        let envois = p.appliquer_l_arbre();
        assert!(envois.iter().any(|(_, c)| String::from_utf8_lossy(c).contains("Q3DS|relances|1")));
        assert_eq!(p.partie.heros.sorts.iter().map(|s| s.sort).collect::<Vec<_>>(), vec![133, 116], "Eveil : Eclair de givre connu");
        assert_eq!((p.partie.regles.cartes_par_niveau, p.partie.maitrises.clone()), (4, vec![116]));
        p.partie.temps_s = 130.0;
        let fin = p.abandonner();
        let textes: Vec<String> = fin.iter().map(|(_, c)| String::from_utf8_lossy(c).into_owned()).collect();
        let i_fin = textes.iter().position(|t| t.contains("Q3DS|fin|0")).expect("fin");
        // Bonus de niveau (2026-11-30) : heros niveau 1, + 1.
        let i_eclats = textes.iter().position(|t| t.contains("Q3DS|eclats|3|8|1")).expect("eclats : 2 minutes + niveau 1, solde 5 + 3");
        assert!(i_fin < i_eclats);
        assert_eq!(Profil::charger(&chemin).archetypes[&8].eclats, 8);
        let _ = std::fs::remove_dir_all(dossier);
    }

    /// Deux minutes de partie : tout paquet se relit, et rien ne vise un ennemi que le client ne
    /// connait pas encore (cree plus tot) ou plus (sorti de la vue).
    #[test]
    fn une_partie_de_deux_minutes_reste_coherente_cote_client() {
        let mut peuplement = Peuplement::vide();
        peuplement.creatures = vec![creature(1, 299, 10.0, 0.0, 2, 0), creature(2, 299, 20.0, 5.0, 2, 0), creature(3, 113, 30.0, 0.0, 3, 0)];
        let joueur = 0x42;
        let (mut p, depart) = PartieEnCours::lancer(&peuplement, None, joueur, 8, 1, (0, 0.0, 0.0, 50.0), 7, Vec::new()).expect("lancement");
        assert_eq!(depart.len(), 2);

        let mut connus: HashSet<u64> = HashSet::new();
        let mut morts = 0;
        let mut creations = 0;
        let mut finie = false;
        for _ in 0..(120.0 / 0.25) as usize {
            // Le joueur choisit la premiere carte des qu'on la lui propose.
            if matches!(p.partie.phase, Phase::ChoixDeCartes(_)) {
                let (_, corps) = p.choisir(1).expect("carte choisie");
                // Le choix ferme la fenetre des cartes : `cartes|` sans carte.
                let ecrite = interface::ecrire(&Ligne::Cartes(Vec::new()));
                assert!(String::from_utf8_lossy(&corps).contains(&ecrite), "la ligne cartes vide part au client");
                assert!(matches!(interface::lire(&ecrite), Some(Ligne::Cartes(c)) if c.is_empty()));
                assert!(p.choisir(1).is_none(), "plus rien a choisir");
            }
            let (envois, fin) = p.pas((0.0, 0.0), 0.25);
            for (op, corps) in envois {
                match op {
                    opcodes::SMSG_UPDATE_OBJECT => {
                        for u in parse_update_object(Packet::with_data(op, corps)) {
                            match u {
                                ObjectUpdate::Create { guid, .. } => {
                                    assert!(connus.insert(guid), "creation en double");
                                    creations += 1;
                                }
                                ObjectUpdate::Values { guid, fields } if guid != joueur => {
                                    assert!(connus.contains(&guid), "VALUES pour un ennemi inconnu");
                                    if fields.health == Some(0) {
                                        morts += 1;
                                    }
                                }
                                ObjectUpdate::OutOfRange(guids) => {
                                    for g in guids {
                                        assert!(connus.remove(&g), "retrait d'un ennemi inconnu");
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    opcodes::SMSG_MONSTER_MOVE => {
                        let Some(ObjectUpdate::Spline { guid, .. }) = parse_monster_move(Packet::with_data(op, corps)) else { panic!("deplacement illisible") };
                        assert!(connus.contains(&guid), "deplacement d'un ennemi inconnu");
                    }
                    _ => {}
                }
            }
            if fin {
                finie = true;
                break;
            }
        }
        assert!(creations > 10, "des ennemis apparaissent ({creations})");
        assert!(morts > 0, "le heros en tue ({morts})");
        if finie {
            assert!(connus.is_empty(), "la fin retire tout de la vue");
        }
        let fin = p.arreter();
        let restants: usize = fin.iter().flat_map(|(op, c)| parse_update_object(Packet::with_data(*op, c.clone()))).map(|u| if let ObjectUpdate::OutOfRange(g) = u { g.len() } else { 0 }).sum();
        assert_eq!(restants, connus.len(), "arreter retire exactement ce qui reste");
        let _ = Evenement::SortieRefusee;
    }
}
