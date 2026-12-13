//! TSK-1044 C02 : traduit les `Evenement` d'une partie de survie en paquets WoW pour la session
//! du joueur. Pur (ni reseau, ni horloge) : la session appelle `traduire` a chaque pas de
//! simulation et envoie ce qui en sort.
//!
//! - `Apparu` : bloc CREATE d'une copie de la creature de la zone (`modeles`), hostile, a la vie
//!   de la partie, posee sur le sol ;
//! - `Deplace` : `SMSG_MONSTER_MOVE` lineaire depuis la derniere position connue, sur la duree du pas ;
//! - `Degats` : `SMSG_SPELL_GO` puis `SMSG_SPELLNONMELEEDAMAGELOG` du joueur vers la cible, et la
//!   vie de la cible (VALUES) ;
//! - `Tic` (TSK-1157 Q4 : effet durable, Epines) : `SMSG_SPELLNONMELEEDAMAGELOG` et vie, sans lancer ;
//! - `HerosTouche`, `NiveauGagne` : vie et niveau du joueur (VALUES) ;
//! - `Mort` : vie a 0 et drapeau de mort (VALUES), `SMSG_LOG_XPGAIN` ; le corps sort de la vue
//!   apres `DUREE_DU_CORPS_S` ;
//! - le reste (boss annonce, cartes, coffres, fin) : messages systeme, en attendant l'interface du
//!   mode (TSK-1045, messages d'addon).

use std::collections::HashMap;

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;

use super::partie::{Carte, Evenement, Point};
use crate::base::{CreaturePosee, ObjetPose};
use crate::combat::{message_systeme, paquet_d_xp_de_combat, paquet_de_degats_de_sort, paquet_de_sort_au_sol, paquet_de_sort_lance, paquet_de_sort_lance_sur};
use crate::peuplement::{self, champs, guid_de_creature, Champs};
use crate::quetes::Envoi;

/// Le corps d'un ennemi reste visible ce temps avant de sortir de la vue.
pub const DUREE_DU_CORPS_S: f32 = 3.0;
/// Faction hostile a tous (`FactionTemplate` 14, « Monster »).
pub const FACTION_HOSTILE: u32 = 14;
/// Les ennemis de la partie prennent des guids bas au-dela de ceux de la base.
pub const BASE_DES_GUIDS: u32 = 0x00E0_0000;
const DYNFLAG_DEAD: u32 = 0x20;
/// Ecole des degats des sorts du heros (feu) : l'ecole exacte du sort n'est pas lue ici.
const ECOLE_DES_SORTS: u8 = 4;
const SPELL_DAMAGE_FLAG_CRIT: u32 = 0x02;

/// TSK-1189 C01 : coffres poses dans le monde (`gameobject_template` : 2843 « Battered Chest »,
/// 185220 « Massive Treasure Chest ») ; ils restent ce temps puis sortent de la vue.
const COFFRE_DE_GARDIEN: (u32, u32) = (2843, 259);
const GRAND_COFFRE: (u32, u32) = (185220, 1387);
pub const DUREE_DU_COFFRE_S: f32 = 60.0;
/// Guids bas des coffres, au-dela de ceux des ennemis de la partie.
const BASE_DES_COFFRES: u32 = BASE_DES_GUIDS + 0x0010_0000;

struct CoffrePose {
    objet: ObjetPose,
    contenu: usize,
    ouvert: bool,
    reste_s: f32,
}

struct Suivi {
    guid: u64,
    position: (f32, f32, f32),
    vie: u32,
}

pub struct Adaptateur {
    pub joueur: u64,
    pub carte: u32,
    /// Une creature de la zone par entree, copiee a chaque apparition.
    pub modeles: HashMap<u32, CreaturePosee>,
    sol: Option<std::sync::Arc<crate::sol::Sol>>,
    /// Hauteur de reference (celle du joueur au lancement) quand le sol n'est pas lu.
    hauteur: f32,
    ennemis: HashMap<u32, Suivi>,
    /// TSK-1188 : sort lance a chaque tic d'un sort de zone (Blizzard -> 42208), dont l'impact porte
    /// les eclats ou les flammes sur chaque cible touchee.
    pub tics: HashMap<u32, u32>,
    corps: Vec<(u64, f32)>,
    numero: u32,
    coffres: Vec<CoffrePose>,
    coffres_poses: u32,
    /// TSK-1427 : points praticables de l'aire d'une instance, avec leur sol (vide sur un continent),
    /// ranges par position au decimetre (`poser_le_praticable`).
    praticable: HashMap<(i32, i32), f32>,
}

fn cle_du_point(x: f32, y: f32) -> (i32, i32) {
    ((x * 10.0).round() as i32, (y * 10.0).round() as i32)
}

impl Adaptateur {
    pub fn new(joueur: u64, carte: u32, hauteur: f32, modeles: HashMap<u32, CreaturePosee>, sol: Option<std::sync::Arc<crate::sol::Sol>>) -> Self {
        Self { joueur, carte, modeles, sol, hauteur, ennemis: HashMap::new(), tics: HashMap::new(), corps: Vec::new(), numero: 1, coffres: Vec::new(), coffres_poses: 0, praticable: HashMap::new() }
    }

    /// TSK-1427 : l'aire praticable d'une instance (points et leur sol) : un ennemi pose sur l'un de ces
    /// points prend sa hauteur.
    pub fn poser_le_praticable(&mut self, points: &[(f32, f32, f32)]) {
        self.praticable = points.iter().map(|p| (cle_du_point(p.0, p.1), p.2)).collect();
    }

    /// Les guids des ennemis encore suivis (vivants ou corps visibles), oublies : la fin de partie
    /// les retire de la vue une fois, pas deux.
    pub fn oublier_tout(&mut self) -> Vec<u64> {
        let mut g: Vec<u64> = self.ennemis.drain().map(|(_, s)| s.guid).collect();
        g.extend(self.corps.drain(..).map(|(g, _)| g));
        g.extend(self.coffres.drain(..).map(|c| peuplement::guid_d_objet(&c.objet)));
        g
    }

    fn z(&self, p: Point) -> f32 {
        self.z_pres(p, self.hauteur)
    }

    /// TSK-1427 : le sol sous `p` pres de `reference` : un point de l'aire praticable (son sol), sinon le
    /// sol lu (terrain, ou WMO d'une instance sous la reference), sinon la reference.
    fn z_pres(&self, (x, y): Point, reference: f32) -> f32 {
        if let Some(&h) = self.praticable.get(&cle_du_point(x, y)) {
            return h;
        }
        match &self.sol {
            Some(sol) => sol.poser(self.carte, x, y, reference, 40.0),
            None => self.hauteur,
        }
    }

    /// TSK-1189 C01 : le joueur ouvre le coffre `guid` (`CMSG_GAMEOBJ_USE`) : il s'ouvre et dit son
    /// contenu (les objets sont deja au butin de la partie). `None` si ce n'est pas un coffre de la partie.
    pub fn ouvrir_le_coffre(&mut self, guid: u64) -> Option<Vec<Envoi>> {
        let c = self.coffres.iter_mut().find(|c| peuplement::guid_d_objet(&c.objet) == guid)?;
        if std::mem::replace(&mut c.ouvert, true) {
            return Some(vec![message_systeme("[Survie] Ce coffre est vide.")]);
        }
        let (_, ouverture) = peuplement::bascule_d_etat(&c.objet, 1)?;
        c.reste_s = c.reste_s.min(8.0);
        Some(vec![ouverture, message_systeme(&format!("[Survie] Coffre ouvert : {} objet(s) ajoute(s) au butin.", c.contenu))])
    }

    /// Paquets d'un pas de `dt` secondes.
    pub fn traduire(&mut self, evenements: &[Evenement], dt: f32) -> Vec<Envoi> {
        let mut envois = Vec::new();
        // Corps qui sortent de la vue.
        for c in self.corps.iter_mut() {
            c.1 -= dt;
        }
        let mut partis: Vec<u64> = self.corps.iter().filter(|c| c.1 <= 0.0).map(|c| c.0).collect();
        for c in self.coffres.iter_mut() {
            c.reste_s -= dt;
        }
        partis.extend(self.coffres.iter().filter(|c| c.reste_s <= 0.0).map(|c| peuplement::guid_d_objet(&c.objet)));
        self.coffres.retain(|c| c.reste_s > 0.0);
        if !partis.is_empty() {
            self.corps.retain(|c| c.1 > 0.0);
            envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_hors_de_portee(&partis)));
        }

        let mut creations = Packet::new(0);
        let mut blocs = 0u32;
        let mut au_sol = std::collections::HashSet::new();
        // TSK-1313 : un sort qui touche plusieurs ennemis dans le pas part en un seul `SMSG_SPELL_GO`
        // (toutes ses cibles), et son tic de zone aussi : un paquet par cible faisait jouer N fois
        // l'effet de lancement sur le heros (nuage du chasseur, 3 images/s).
        let mut lances = std::collections::HashSet::new();
        let cibles_du_sort = |ennemis: &HashMap<u32, Suivi>, sort: u32| -> Vec<u64> {
            let mut vus = std::collections::HashSet::new();
            evenements
                .iter()
                .filter_map(|e| match e {
                    Evenement::Degats { cible, sort: s, .. } if *s == sort && vus.insert(*cible) => ennemis.get(cible).map(|x| x.guid),
                    _ => None,
                })
                .collect()
        };
        for e in evenements {
            match e {
                Evenement::Apparu { id, entree, position, vie, .. } => {
                    let Some(modele) = self.modeles.get(entree) else { continue };
                    let mut c = modele.clone();
                    c.carte = self.carte;
                    c.guid_bas = BASE_DES_GUIDS + id;
                    c.faction = FACTION_HOSTILE;
                    c.drapeaux_pnj = 0;
                    let z = self.z(*position);
                    c.x = position.0;
                    c.y = position.1;
                    c.z = z;
                    let guid = guid_de_creature(&c);
                    peuplement::ecrire_la_creature(&mut creations, &c, (position.0, position.1, z, 0.0), Some((*vie, *vie)));
                    blocs += 1;
                    self.ennemis.insert(*id, Suivi { guid, position: (position.0, position.1, z), vie: *vie });
                }
                Evenement::Deplace { id, position } => {
                    // TSK-1427 : le sol suivi depuis la hauteur de l'ennemi (rampes, etages d'une instance).
                    let reference = self.ennemis.get(id).map_or(self.hauteur, |s| s.position.2);
                    let z = self.z_pres(*position, reference);
                    let Some(s) = self.ennemis.get_mut(id) else { continue };
                    let arrivee = (position.0, position.1, z);
                    let duree = (dt * 1000.0).round().max(1.0) as u32;
                    envois.push((opcodes::SMSG_MONSTER_MOVE, peuplement::paquet_de_deplacement(s.guid, s.position, arrivee, duree, self.numero)));
                    self.numero = self.numero.wrapping_add(1);
                    s.position = arrivee;
                }
                // TSK-1427 suite : un chemin autour des murs part en un seul `SMSG_MONSTER_MOVE` a
                // plusieurs points, chacun sur son sol (point de l'aire), sur la duree du parcours.
                Evenement::Trajet { id, points, vitesse } => {
                    let Some(depart) = points.first() else { continue };
                    let reference = self.ennemis.get(id).map_or(self.hauteur, |s| s.position.2);
                    let z0 = self.z_pres(*depart, reference);
                    let mut h = z0;
                    let mut longueur = 0.0;
                    let mut suite = Vec::with_capacity(points.len());
                    for w in points.windows(2) {
                        longueur += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
                        h = self.z_pres(w[1], h);
                        suite.push((w[1].0, w[1].1, h));
                    }
                    let Some(s) = self.ennemis.get_mut(id) else { continue };
                    let debut = (depart.0, depart.1, z0);
                    let duree = (longueur / vitesse.max(0.1) * 1000.0).round().max(1.0) as u32;
                    envois.push((opcodes::SMSG_MONSTER_MOVE, peuplement::paquet_de_trajet(s.guid, debut, &suite, duree, self.numero)));
                    self.numero = self.numero.wrapping_add(1);
                    s.position = debut;
                }
                Evenement::Suit { id, position } => {
                    let reference = self.ennemis.get(id).map_or(self.hauteur, |s| s.position.2);
                    let z = self.z_pres(*position, reference);
                    if let Some(s) = self.ennemis.get_mut(id) {
                        s.position = (position.0, position.1, z);
                    }
                }
                Evenement::Degats { cible, montant, critique, sort } => {
                    let premier_du_sort = self.ennemis.contains_key(cible) && lances.insert(*sort);
                    let cibles = if premier_du_sort { cibles_du_sort(&self.ennemis, *sort) } else { Vec::new() };
                    let Some(s) = self.ennemis.get_mut(cible) else { continue };
                    s.vie = s.vie.saturating_sub(*montant);
                    // TSK-1188 : un sort de zone au sol part une fois, vers le sol sous sa premiere cible
                    // (sans destination, le client ne pose pas la zone : Ouragan restait invisible).
                    // shortcut: Consecration (portee 0) se pose sous la cible, pas sous le heros ; a revoir si l'ecart se voit.
                    if matches!(quest3d_combat::classify_spell_archetype(*sort), quest3d_combat::SpellVisualArchetype::GroundAreaOfEffect { .. }) {
                        if au_sol.insert(*sort) {
                            envois.push(paquet_de_sort_au_sol(self.joueur, s.guid, *sort, s.position));
                        }
                        if let Some(&tic) = self.tics.get(sort).filter(|t| **t != 0 && premier_du_sort) {
                            envois.push(paquet_de_sort_lance_sur(self.joueur, &cibles, tic));
                        }
                    } else if premier_du_sort {
                        envois.push(paquet_de_sort_lance_sur(self.joueur, &cibles, *sort));
                    }
                    let (op, mut corps) = paquet_de_degats_de_sort(self.joueur, s.guid, *sort, *montant, ECOLE_DES_SORTS);
                    if *critique {
                        // Drapeaux : les 4 octets avant le dernier.
                        let n = corps.len();
                        corps[n - 5..n - 1].copy_from_slice(&SPELL_DAMAGE_FLAG_CRIT.to_le_bytes());
                    }
                    envois.push((op, corps));
                    let mut ch = Champs::nouveau();
                    ch.poser(champs::UNIT_FIELD_HEALTH, s.vie);
                    envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(s.guid, &ch)));
                }
                // TSK-1157 Q4 : tic d'un effet durable ou renvoi des Epines : journal de degats et vie, sans
                // relancer le sort (pas de `SMSG_SPELL_GO`).
                Evenement::Tic { cible, montant, sort } => {
                    let Some(s) = self.ennemis.get_mut(cible) else { continue };
                    s.vie = s.vie.saturating_sub(*montant);
                    envois.push(paquet_de_degats_de_sort(self.joueur, s.guid, *sort, *montant, ECOLE_DES_SORTS));
                    let mut ch = Champs::nouveau();
                    ch.poser(champs::UNIT_FIELD_HEALTH, s.vie);
                    envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(s.guid, &ch)));
                }
                Evenement::HerosTouche { vie, .. } => {
                    let mut ch = Champs::nouveau();
                    ch.poser(champs::UNIT_FIELD_HEALTH, *vie);
                    envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(self.joueur, &ch)));
                }
                Evenement::Mort { id, xp } => {
                    let Some(s) = self.ennemis.remove(id) else { continue };
                    let mut ch = Champs::nouveau();
                    ch.poser(champs::UNIT_FIELD_HEALTH, 0);
                    ch.poser(champs::UNIT_DYNAMIC_FLAGS, DYNFLAG_DEAD);
                    envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(s.guid, &ch)));
                    envois.push(paquet_d_xp_de_combat(s.guid, *xp));
                    self.corps.push((s.guid, DUREE_DU_CORPS_S));
                }
                Evenement::NiveauGagne { niveau, cartes } => {
                    let mut ch = Champs::nouveau();
                    ch.poser(champs::UNIT_FIELD_LEVEL, *niveau);
                    envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(self.joueur, &ch)));
                    if !cartes.is_empty() {
                        let liste: Vec<String> = cartes.iter().enumerate().map(|(i, c)| format!("{} {}", i + 1, libelle(c))).collect();
                        envois.push(message_systeme(&format!("[Survie] Niveau {niveau} : choisissez une carte avec .survie carte <n> -- {}", liste.join(" | "))));
                    }
                }
                Evenement::BossAnnonce { entree, a_s, final_ } => {
                    let genre = if *final_ { "Boss final" } else { "Boss" };
                    envois.push(message_systeme(&format!("[Survie] {genre} (creature {entree}) a {:.0} s", a_s)));
                }
                Evenement::Coffre { objets, position, grand } => {
                    let (entree, modele) = if *grand { GRAND_COFFRE } else { COFFRE_DE_GARDIEN };
                    self.coffres_poses += 1;
                    let objet = ObjetPose {
                        guid_bas: BASE_DES_COFFRES + self.coffres_poses,
                        entree,
                        carte: self.carte,
                        x: position.0,
                        y: position.1,
                        z: self.z(*position),
                        orientation: 0.0,
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        etat: 1,
                        genre: 3,
                        modele,
                        taille: 1.0,
                    };
                    peuplement::ecrire_l_objet(&mut creations, &objet, 1);
                    blocs += 1;
                    self.coffres.push(CoffrePose { objet, contenu: objets.len(), ouvert: false, reste_s: DUREE_DU_COFFRE_S });
                    envois.push(message_systeme(&format!("[Survie] Un coffre est apparu ({} objet(s)) : ouvrez-le.", objets.len())));
                }
                Evenement::SortEnnemi { id, sort } => {
                    if let Some(s) = self.ennemis.get(id) {
                        envois.push(paquet_de_sort_lance(s.guid, self.joueur, *sort));
                    }
                }
                Evenement::SortieRefusee => envois.push(message_systeme("[Survie] Vous ne pouvez pas quitter l'aire de jeu.")),
                Evenement::Annonce { texte } => envois.push(message_systeme(&format!("[Survie] {texte}"))),
                Evenement::Fin { victoire, temps_s, niveau, tues } => {
                    let issue = if *victoire { "Victoire" } else { "Defaite" };
                    envois.push(message_systeme(&format!("[Survie] {issue} : {:.0} s, niveau {niveau}, {tues} ennemi(s) vaincu(s).", temps_s)));
                }
            }
        }
        if blocs > 0 {
            let mut complet = blocs.to_le_bytes().to_vec();
            complet.extend_from_slice(&creations.data);
            // Les creations passent avant ce qui les concerne (deplacements, degats du meme pas).
            envois.insert(0, (opcodes::SMSG_UPDATE_OBJECT, complet));
        }
        envois
    }
}

pub fn libelle(c: &Carte) -> String {
    match c {
        Carte::Apprendre(s) => format!("apprendre le sort {s}"),
        Carte::Ameliorer(s) => format!("ameliorer le sort {s}"),
        Carte::Vie => "vie +".into(),
        Carte::Vitesse => "vitesse +".into(),
        Carte::Ramassage => "ramassage +".into(),
        Carte::Critique => "critique +".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::combat::{parse_spell_damage_log, parse_spell_go, CombatEvent};
    use quest3d_net::world::monster_move::parse_monster_move;
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};

    const JOUEUR: u64 = 0x42;

    fn loup() -> CreaturePosee {
        CreaturePosee {
            guid_bas: 7,
            entree: 299,
            carte: 0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            orientation: 0.0,
            type_de_mouvement: 1,
            rayon_d_errance: 5.0,
            chemin: None,
            niveau_min: 2,
            niveau_max: 3,
            faction: 32,
            drapeaux_pnj: 0,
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

    fn adaptateur() -> Adaptateur {
        Adaptateur::new(JOUEUR, 0, 60.0, HashMap::from([(299, loup())]), None)
    }

    fn updates(envois: &[Envoi]) -> Vec<ObjectUpdate> {
        envois
            .iter()
            .filter(|(op, _)| *op == opcodes::SMSG_UPDATE_OBJECT)
            .flat_map(|(_, c)| parse_update_object(Packet::with_data(opcodes::SMSG_UPDATE_OBJECT, c.clone())))
            .collect()
    }

    /// TSK-1189 C01 : un coffre est pose dans le monde (objet de jeu) ; il s'ouvre une fois, puis
    /// sort de la vue quelques secondes apres.
    #[test]
    fn le_coffre_est_pose_s_ouvre_et_disparait() {
        let mut a = adaptateur();
        let envois = a.traduire(&[Evenement::Coffre { objets: vec![], position: (3.0, 4.0), grand: true }], 0.1);
        let guid = updates(&envois)
            .into_iter()
            .find_map(|u| match u {
                ObjectUpdate::Create { guid, object_type: quest3d_net::world::update_object::ObjectType::GameObject, position: Some(p), .. } => {
                    assert_eq!((p.x, p.y), (3.0, 4.0));
                    Some(guid)
                }
                _ => None,
            })
            .expect("coffre cree");
        assert!(a.ouvrir_le_coffre(guid + 1).is_none(), "pas un coffre de la partie");
        let ouverture = a.ouvrir_le_coffre(guid).unwrap();
        assert!(updates(&ouverture).iter().any(|u| matches!(u, ObjectUpdate::Values { guid: g, .. } if *g == guid)));
        assert_eq!(a.ouvrir_le_coffre(guid).unwrap().len(), 1, "deja vide : un message seul");
        let fin = a.traduire(&[], 9.0);
        assert!(updates(&fin).iter().any(|u| matches!(u, ObjectUpdate::OutOfRange(g) if g.contains(&guid))));
        assert!(a.ouvrir_le_coffre(guid).is_none());
    }

    /// TSK-1188 : Ouragan sur trois cibles : un seul lancement, avec une destination au sol que le client
    /// lit (sans elle, pas de zone au sol a l'ecran), et trois journaux de degats.
    #[test]
    fn un_sort_de_zone_au_sol_part_une_fois_vers_le_sol() {
        let mut a = adaptateur();
        let apparitions: Vec<Evenement> = (1..=3).map(|id| Evenement::Apparu { id, entree: 299, position: (10.0 * id as f32, 5.0), boss: false, vie: 50 }).collect();
        a.traduire(&apparitions, 0.25);
        let degats: Vec<Evenement> = (1..=3).map(|cible| Evenement::Degats { cible, montant: 5, critique: false, sort: 16914 }).collect();
        let e = a.traduire(&degats, 0.25);
        let lancements: Vec<_> = e.iter().filter(|(op, _)| *op == opcodes::SMSG_SPELL_GO).collect();
        assert_eq!(lancements.len(), 1, "un lancement par sort de zone");
        assert_eq!(e.iter().filter(|(op, _)| *op == opcodes::SMSG_SPELLNONMELEEDAMAGELOG).count(), 3);
        let Some(CombatEvent::SpellGo { spell_id, targets, .. }) = parse_spell_go(&mut Packet::with_data(lancements[0].0, lancements[0].1.clone())) else {
            panic!("lancement illisible")
        };
        assert_eq!(spell_id, 16914);
        let d = targets.destination.expect("destination au sol");
        assert_eq!((d.transport, d.position[0], d.position[1], d.position[2]), (0, 10.0, 5.0, 60.0));

        // Avec le sort de tic connu (Ouragan -> 42231), les cibles recoivent aussi le tic (impact a l'ecran),
        // en un seul lancement qui les touche toutes (TSK-1313).
        a.tics.insert(16914, 42231);
        let e = a.traduire(&degats, 0.25);
        let sorts: Vec<(u32, usize)> = e.iter().filter(|(op, _)| *op == opcodes::SMSG_SPELL_GO).filter_map(|(op, c)| match parse_spell_go(&mut Packet::with_data(*op, c.clone())) {
            Some(CombatEvent::SpellGo { spell_id, hits, .. }) => Some((spell_id, hits.len())),
            _ => None,
        }).collect();
        assert_eq!(sorts, vec![(16914, 1), (42231, 3)]);
    }

    /// TSK-1313 : Fleches multiples sur quatre ennemis : un seul `SMSG_SPELL_GO` qui les touche tous (le
    /// client joue une fois l'effet de lancement sur le heros, puis un impact par cible), et quatre
    /// journaux de degats. Un sort different dans le meme pas garde son propre lancement.
    #[test]
    fn un_sort_a_plusieurs_cibles_part_en_un_seul_lancement() {
        let mut a = adaptateur();
        let apparitions: Vec<Evenement> = (1..=5).map(|id| Evenement::Apparu { id, entree: 299, position: (3.0 * id as f32, 5.0), boss: false, vie: 50 }).collect();
        a.traduire(&apparitions, 0.25);
        let mut degats: Vec<Evenement> = (1..=4).map(|cible| Evenement::Degats { cible, montant: 5, critique: false, sort: 2643 }).collect();
        degats.push(Evenement::Degats { cible: 5, montant: 9, critique: false, sort: 3044 });
        let e = a.traduire(&degats, 0.25);
        let lancements: Vec<(u32, Vec<u64>)> = e.iter().filter(|(op, _)| *op == opcodes::SMSG_SPELL_GO).filter_map(|(op, c)| match parse_spell_go(&mut Packet::with_data(*op, c.clone())) {
            Some(CombatEvent::SpellGo { spell_id, hits, .. }) => Some((spell_id, hits)),
            _ => None,
        }).collect();
        assert_eq!(lancements.len(), 2, "{lancements:?}");
        assert_eq!(lancements[0], (2643, (1..=4).map(|i| HIGHGUID(BASE_DES_GUIDS + i)).collect::<Vec<_>>()));
        assert_eq!(lancements[1], (3044, vec![HIGHGUID(BASE_DES_GUIDS + 5)]));
        assert_eq!(e.iter().filter(|(op, _)| *op == opcodes::SMSG_SPELLNONMELEEDAMAGELOG).count(), 5);
    }

    /// TSK-1427 suite (« Oui contourner ») : un `Trajet` part en un seul `SMSG_MONSTER_MOVE` a plusieurs
    /// points (chemin lineaire compresse), que le client relit point par point, sur la duree du parcours ;
    /// un `Suit` ne part pas (deja dans le trajet) mais sert de depart au deplacement suivant.
    #[test]
    fn un_trajet_part_en_un_seul_deplacement_a_plusieurs_points() {
        let mut a = adaptateur();
        a.poser_le_praticable(&[(10.0, 20.0, 61.0), (16.0, 20.0, 62.0), (16.0, 32.0, 64.5), (40.0, 32.0, 63.25)]);
        a.traduire(&[Evenement::Apparu { id: 1, entree: 299, position: (10.0, 20.0), boss: false, vie: 18 }], 0.25);
        let points = vec![(10.0, 20.0), (16.0, 20.0), (16.0, 32.0), (40.0, 32.0)];
        let e = a.traduire(&[Evenement::Trajet { id: 1, points, vitesse: 7.0 }], 0.25);
        assert_eq!(e.len(), 1);
        let (op, corps) = &e[0];
        assert_eq!(*op, opcodes::SMSG_MONSTER_MOVE);
        let m = quest3d_net::world::monster_move::decode_monster_move(&mut Packet::with_data(*op, corps.clone()), false).expect("lisible");
        assert_eq!(m.start, (10.0, 20.0, 61.0));
        let relus: Vec<(f32, f32, f32)> = m.points.iter().map(|p| (p.x, p.y, p.z)).collect();
        assert_eq!(relus.len(), 3, "{relus:?}");
        for (r, attendu) in relus.iter().zip([(16.0, 20.0, 62.0), (16.0, 32.0, 64.5), (40.0, 32.0, 63.25)]) {
            assert!((r.0 - attendu.0).abs() <= 0.125 && (r.1 - attendu.1).abs() <= 0.125 && (r.2 - attendu.2).abs() <= 0.125, "{r:?} / {attendu:?}");
        }
        // 6 + 12 + 24 = 42 m a 7 m/s.
        assert_eq!(m.duration_ms, 6000);
        assert!(a.traduire(&[Evenement::Suit { id: 1, position: (16.0, 26.0) }], 0.25).is_empty());
        let e = a.traduire(&[Evenement::Deplace { id: 1, position: (16.0, 27.0) }], 0.25);
        let m = quest3d_net::world::monster_move::decode_monster_move(&mut Packet::with_data(e[0].0, e[0].1.clone()), false).unwrap();
        assert_eq!((m.start.0, m.start.1), (16.0, 26.0), "le deplacement repart de la position suivie");
    }

    #[test]
    fn apparition_deplacement_degats_et_mort_sont_relus_par_le_client() {
        let mut a = adaptateur();
        let guid = HIGHGUID(BASE_DES_GUIDS + 1);

        // Apparition : un CREATE hostile, a la vie de la partie, a la hauteur de reference.
        let e = a.traduire(&[Evenement::Apparu { id: 1, entree: 299, position: (10.0, 20.0), boss: false, vie: 18 }], 0.25);
        let u = updates(&e);
        let Some(ObjectUpdate::Create { guid: g, position: Some(p), fields, .. }) = u.first() else { panic!("pas de creation : {u:?}") };
        assert_eq!(*g, guid);
        assert_eq!((p.x, p.y, p.z), (10.0, 20.0, 60.0));
        assert_eq!(fields.health, Some(18));
        assert_eq!(fields.entry, Some(299));

        // Deplacement : un SMSG_MONSTER_MOVE de l'ancienne a la nouvelle position, sur la duree du pas.
        let e = a.traduire(&[Evenement::Deplace { id: 1, position: (12.0, 20.0) }], 0.25);
        let (op, corps) = &e[0];
        assert_eq!(*op, opcodes::SMSG_MONSTER_MOVE);
        let Some(ObjectUpdate::Spline { guid: g, points, duration_ms }) = parse_monster_move(Packet::with_data(*op, corps.clone())) else { panic!("deplacement illisible") };
        assert_eq!(g, guid);
        assert_eq!(duration_ms, 250);
        let fin = points.last().expect("point d'arrivee");
        assert_eq!((fin.x, fin.y), (12.0, 20.0));

        // Degats critiques : sort lance, journal de degats, vie restante.
        let e = a.traduire(&[Evenement::Degats { cible: 1, montant: 11, critique: true, sort: 133 }], 0.25);
        assert_eq!(e.iter().map(|(op, _)| *op).collect::<Vec<_>>(), vec![opcodes::SMSG_SPELL_GO, opcodes::SMSG_SPELLNONMELEEDAMAGELOG, opcodes::SMSG_UPDATE_OBJECT]);
        let Some(CombatEvent::SpellDamage { attacker_guid, victim_guid, spell_id, damage, crit, .. }) =
            parse_spell_damage_log(&mut Packet::with_data(e[1].0, e[1].1.clone()))
        else {
            panic!("journal de degats illisible")
        };
        assert_eq!((attacker_guid, victim_guid, spell_id, damage, crit), (JOUEUR, guid, 133, 11, true));
        assert!(matches!(updates(&e).as_slice(), [ObjectUpdate::Values { guid: g, fields }] if *g == guid && fields.health == Some(7)));

        // Mort : vie 0 et drapeau de mort, experience, puis le corps quitte la vue.
        let e = a.traduire(&[Evenement::Mort { id: 1, xp: 5 }], 0.25);
        assert!(matches!(updates(&e).as_slice(), [ObjectUpdate::Values { guid: g, fields }] if *g == guid && fields.health == Some(0) && fields.dynamic_flags == Some(DYNFLAG_DEAD)));
        assert!(e.iter().any(|(op, _)| *op == opcodes::SMSG_LOG_XPGAIN));
        assert!(a.traduire(&[], 1.0).is_empty(), "le corps reste un moment");
        let e = a.traduire(&[], DUREE_DU_CORPS_S);
        assert!(matches!(updates(&e).as_slice(), [ObjectUpdate::OutOfRange(g)] if g == &vec![guid]));
    }

    #[test]
    fn le_heros_touche_gagne_un_niveau_et_les_annonces_sont_dites() {
        let mut a = adaptateur();
        let e = a.traduire(
            &[
                Evenement::HerosTouche { montant: 9, vie: 181 },
                Evenement::NiveauGagne { niveau: 2, cartes: vec![Carte::Vie, Carte::Apprendre(116)] },
                Evenement::BossAnnonce { entree: 448, a_s: 300.0, final_: false },
                Evenement::Fin { victoire: true, temps_s: 900.0, niveau: 12, tues: 340 },
            ],
            0.25,
        );
        let u = updates(&e);
        assert!(u.iter().any(|x| matches!(x, ObjectUpdate::Values { guid, fields } if *guid == JOUEUR && fields.health == Some(181))));
        assert!(u.iter().any(|x| matches!(x, ObjectUpdate::Values { guid, fields } if *guid == JOUEUR && fields.level == Some(2))));
        let textes: Vec<String> = e.iter().filter(|(op, _)| *op == opcodes::SMSG_MESSAGECHAT).map(|(_, c)| String::from_utf8_lossy(c).into_owned()).collect();
        assert!(textes.iter().any(|t| t.contains("2 apprendre le sort 116")), "{textes:?}");
        assert!(textes.iter().any(|t| t.contains("Boss (creature 448)")));
        assert!(textes.iter().any(|t| t.contains("Victoire : 900 s, niveau 12, 340")));
    }

    #[test]
    fn une_entree_sans_modele_ou_un_ennemi_inconnu_ne_produit_rien() {
        let mut a = adaptateur();
        assert!(a.traduire(&[Evenement::Apparu { id: 1, entree: 9999, position: (0.0, 0.0), boss: false, vie: 1 }], 0.25).is_empty());
        assert!(a.traduire(&[Evenement::Deplace { id: 5, position: (0.0, 0.0) }, Evenement::Mort { id: 5, xp: 1 }], 0.25).is_empty());
    }

    #[allow(non_snake_case)]
    fn HIGHGUID(bas: u32) -> u64 {
        peuplement::HIGHGUID_UNIT << 48 | 299u64 << 24 | bas as u64
    }
}
