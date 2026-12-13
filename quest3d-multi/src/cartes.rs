//! Deux cartes reellement jouees (TSK-991 etape 4 ter, decision 6 du 2026-12-02 : « on pourrait ne
//! pas etre au meme endroit en meme temps »). Quand les deux joueurs sont sur deux cartes
//! differentes (continent et autre continent, continent et instance, deux instances), la carte du
//! joueur 2 est chargee a cote de celle du joueur 1, dans la meme scene Bevy :
//! - **position** : son origine de scene est decalee de [`DECALAGE_CARTE_2`] unites en X : ses
//!   colliders Avian ne croisent jamais ceux de la carte 1 (une carte WotLK tient dans +/- 17 067
//!   yards de son centre, la carte 1 dans +/- 34 134 yards de son origine ; il reste plus de
//!   48 000 yards entre les deux) ;
//! - **rendu** : tout ce qui appartient a la carte 2 (racines de tuiles et de WMO globaux, terrain,
//!   eau, placements, entites reseau de la session 2) porte [`DeLaCarte2`] et la couche
//!   [`COUCHE_CARTE_2`], propagee a la descendance ; la camera du joueur 2 ne voit que cette couche,
//!   celle du joueur 1 ne la voit pas ;
//! - **entites** : ce que voit la session 2 sur sa carte passe par sa propre file et est applique
//!   avec l'origine de la carte 2 ; sa [`MemoireDeLaSession`] permet de rejouer ce qu'elle voit
//!   quand les cartes se separent ou se rejoignent (le serveur ne renvoie rien a une session qui
//!   ne change pas de carte).
//!
//! Ce module porte les fonctions pures et les types ; le branchement a l'application (passe de la
//! carte 2, echange des ressources du binaire) est dans `src/carte_2.rs`.

use std::collections::{HashMap, VecDeque};

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::Component;
use quest3d_net::world::update_object::{ObjectUpdate, Position, UpdateFields};

use crate::monde::rayon_par_joueur;
use crate::routage::HORS_CARTE_MAX;

/// Couche de rendu de la carte du joueur 2. Libres a ce jour : 4 a 6 et 8 a 15 (0 monde, 1 et 2
/// mode `Dual`, 3 eau, 7 voile de cinematique, 16 et plus portraits, 28 a 63 apercus de modeles).
pub const COUCHE_CARTE_2: usize = 10;

/// Decalage (unites de scene, en X) de l'origine de la carte du joueur 2.
pub const DECALAGE_CARTE_2: f32 = 100_000.0;

/// Decalage des tuiles de la carte 2 pour la couture des normales (`couture_terrain`) : deux
/// tuiles de meme numero sur deux cartes ne sont jamais voisines.
pub const DECALAGE_DE_COUTURE: i32 = 1 << 20;

/// Entite de la carte du joueur 2 (racine de tuile ou de WMO global, terrain, entite reseau).
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeLaCarte2;

/// Les couches de rendu de la carte 2.
pub fn couches_de_la_carte_2() -> RenderLayers {
    RenderLayers::layer(COUCHE_CARTE_2)
}

/// L'origine (x, y monde WoW) de la carte 2 : `to_scene` y donne `scene.x = -(wy - y)`, donc une
/// origine en `y = DECALAGE` pousse toute la carte de `+DECALAGE` en X de scene. Fixe : la carte 2
/// entiere y tient sans rebasage.
pub fn origine_de_la_carte_2() -> (f32, f32) {
    (0.0, DECALAGE_CARTE_2)
}

/// La carte a charger pour le joueur 2 : la sienne, si l'ecran partage est actif et qu'elle differe
/// de celle du joueur 1. Une carte inconnue d'un cote : aucune (comportement d'avant).
pub fn carte_2_voulue(partage: bool, carte_1: Option<u32>, carte_2: Option<u32>) -> Option<u32> {
    match (partage, carte_1, carte_2) {
        (true, Some(a), Some(b)) if a != b => Some(b),
        _ => None,
    }
}

/// Le passage d'un etat a l'autre, d'une image a la suivante.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passage {
    Aucun,
    /// Les cartes se separent (le joueur 2 part, ou le joueur 1 le quitte) : la carte 2 se monte,
    /// ce que voit la session 2 y est rejoue.
    Separation(u32),
    /// Le joueur 2 passe d'une carte separee a une autre (toujours pas celle du joueur 1) : la
    /// carte 2 est remplacee ; la session 2 a deja rendu ce qu'elle voyait (`SMSG_NEW_WORLD`).
    Changement(u32),
    /// La carte 2 se demonte. `rejouer` : la session 2 est restee sur sa carte (c'est le joueur 1
    /// qui l'a rejointe) ; ce qu'elle voit doit etre rejoue dans la scene du joueur 1, une fois son
    /// origine posee. Sinon (la session 2 a change de carte, est tombee, ou l'ecran partage
    /// s'arrete), rien a rejouer.
    Reunion { rejouer: bool },
}

/// Le passage de `avant` (carte 2 montee) a `apres` (`carte_2_voulue`). `carte_session` : la
/// carte de la session 2 a cette image, `partage` : ecran partage actif.
pub fn passage(avant: Option<u32>, apres: Option<u32>, carte_session: Option<u32>, partage: bool) -> Passage {
    match (avant, apres) {
        (None, None) => Passage::Aucun,
        (None, Some(c)) => Passage::Separation(c),
        (Some(a), Some(b)) if a == b => Passage::Aucun,
        (Some(_), Some(b)) => Passage::Changement(b),
        (Some(a), None) => Passage::Reunion { rejouer: partage && carte_session == Some(a) },
    }
}

/// Rayon de vue de chaque carte quand deux cartes sont chargees : celui de deux joueurs eloignes
/// sur une meme carte (`monde::rayon_par_joueur`), pour que la memoire tienne (rayon 3 -> 2, soit
/// 2 x 25 = 50 tuiles au lieu de 49 ; rayon 2 -> 1, 2 x 9 = 18 tuiles au lieu de 25).
pub fn rayon_a_deux_cartes(radius: i32) -> i32 {
    let loin = 4 * radius.max(1) + 4;
    rayon_par_joueur(radius, &[(0, 0), (loin, 0)])
}

/// Les couches de la camera du joueur 2 : celles de la camera 1 (meme carte, comme avant), ou la
/// seule couche de la carte 2 quand deux cartes sont chargees ; TSK-991 decision 17 : jamais le ciel
/// du joueur 1, toujours le sien (`ciel::avec_le_ciel_du_joueur_2`).
pub fn couches_de_la_camera_2(deux_cartes: bool, camera_1: Option<&RenderLayers>) -> Option<RenderLayers> {
    let couches = if deux_cartes { couches_de_la_carte_2() } else { camera_1.cloned().unwrap_or_default() };
    Some(crate::ciel::avec_le_ciel_du_joueur_2(couches))
}

/// La tuile vue par la couture des normales : decalee pour la carte 2.
pub fn tuile_de_couture(tuile: (i32, i32), carte_2: bool) -> (i32, i32) {
    if carte_2 {
        (tuile.0 + DECALAGE_DE_COUTURE, tuile.1)
    } else {
        tuile
    }
}

/// Valeurs gardees par objet apres sa creation.
pub const VALEURS_GARDEES: usize = 8;

#[derive(Debug, Clone)]
struct Souvenir {
    creation: ObjectUpdate,
    valeurs: VecDeque<UpdateFields>,
}

/// TSK-991 etape 4 ter : ce que la session 2 voit sur sa carte (creation, derniere position connue,
/// dernieres valeurs), pour le rejouer dans l'autre espace de scene quand les cartes se separent ou
/// se rejoignent. Bornee a `HORS_CARTE_MAX` objets et `VALEURS_GARDEES` valeurs par objet.
#[derive(Debug, Clone, Default)]
pub struct MemoireDeLaSession {
    objets: HashMap<u64, Souvenir>,
}

fn poser(creation: &mut ObjectUpdate, x: f32, y: f32, z: f32, orientation: Option<f32>) {
    if let ObjectUpdate::Create { position, .. } = creation {
        match position {
            Some(p) => {
                p.x = x;
                p.y = y;
                p.z = z;
                p.transport = None;
                if let Some(o) = orientation {
                    p.orientation = o;
                }
            }
            None => *position = Some(Position { x, y, z, orientation: orientation.unwrap_or(0.0), transport: None }),
        }
    }
}

impl MemoireDeLaSession {
    /// Retient un bloc recu par la session (avant arbitrage).
    pub fn retenir(&mut self, update: &ObjectUpdate) {
        match update {
            ObjectUpdate::Create { guid, .. } => {
                if self.objets.len() < HORS_CARTE_MAX || self.objets.contains_key(guid) {
                    self.objets.insert(*guid, Souvenir { creation: update.clone(), valeurs: VecDeque::new() });
                }
            }
            ObjectUpdate::Movement { guid, position } => {
                if let Some(s) = self.objets.get_mut(guid) {
                    if let ObjectUpdate::Create { position: p, .. } = &mut s.creation {
                        *p = Some(*position);
                    }
                }
            }
            ObjectUpdate::Spline { guid, points, .. } => {
                if let (Some(s), Some(fin)) = (self.objets.get_mut(guid), points.last()) {
                    poser(&mut s.creation, fin.x, fin.y, fin.z, None);
                }
            }
            ObjectUpdate::Values { guid, fields } => {
                if let Some(s) = self.objets.get_mut(guid) {
                    if s.valeurs.len() >= VALEURS_GARDEES {
                        s.valeurs.pop_front();
                    }
                    s.valeurs.push_back(fields.clone());
                }
            }
            ObjectUpdate::OutOfRange(guids) => {
                for g in guids {
                    self.objets.remove(g);
                }
            }
            ObjectUpdate::SplineSurTransport { .. } | ObjectUpdate::TransportProgress { .. } => {}
        }
    }

    /// Oublie tout (changement de carte de la session, fin de session).
    pub fn vider(&mut self) {
        self.objets.clear();
    }

    /// Pose la position (monde WoW) d'un objet connu : l'avatar du joueur 2, pilote localement,
    /// dont le serveur ne renvoie pas les pas a sa propre session.
    pub fn placer(&mut self, guid: u64, x: f32, y: f32, z: f32, orientation: f32) {
        if let Some(s) = self.objets.get_mut(&guid) {
            poser(&mut s.creation, x, y, z, Some(orientation));
        }
    }

    pub fn contient(&self, guid: u64) -> bool {
        self.objets.contains_key(&guid)
    }

    pub fn len(&self) -> usize {
        self.objets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objets.is_empty()
    }

    /// Les blocs a rejouer : pour chaque objet (par guid croissant), sa creation a sa derniere
    /// position connue, puis ses dernieres valeurs dans l'ordre.
    pub fn rejouer(&self) -> Vec<ObjectUpdate> {
        let mut guids: Vec<u64> = self.objets.keys().copied().collect();
        guids.sort_unstable();
        let mut blocs = Vec::new();
        for g in guids {
            let s = &self.objets[&g];
            blocs.push(s.creation.clone());
            blocs.extend(s.valeurs.iter().map(|f| ObjectUpdate::Values { guid: g, fields: f.clone() }));
        }
        blocs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::update_object::{ObjectType, SplinePoint};

    fn position(x: f32) -> Position {
        Position { x, y: 2.0, z: 3.0, orientation: 0.5, transport: None }
    }

    fn creation(guid: u64, x: f32) -> ObjectUpdate {
        ObjectUpdate::Create { guid, object_type: ObjectType::Unit, position: Some(position(x)), fields: UpdateFields::default() }
    }

    fn x_de(u: &ObjectUpdate) -> Option<f32> {
        match u {
            ObjectUpdate::Create { position, .. } => position.map(|p| p.x),
            _ => None,
        }
    }

    #[test]
    fn la_carte_2_n_existe_que_sur_deux_cartes_differentes_en_ecran_partage() {
        assert_eq!(carte_2_voulue(true, Some(0), Some(1)), Some(1));
        assert_eq!(carte_2_voulue(true, Some(0), Some(36)), Some(36), "continent et instance");
        assert_eq!(carte_2_voulue(true, Some(36), Some(43)), Some(43), "deux instances");
        assert_eq!(carte_2_voulue(true, Some(0), Some(0)), None, "meme carte : une seule scene");
        assert_eq!(carte_2_voulue(false, Some(0), Some(1)), None, "sans ecran partage : comme avant");
        assert_eq!(carte_2_voulue(true, None, Some(1)), None);
        assert_eq!(carte_2_voulue(true, Some(0), None), None);
    }

    #[test]
    fn les_passages_d_une_carte_a_l_autre() {
        assert_eq!(passage(None, None, Some(0), true), Passage::Aucun);
        assert_eq!(passage(None, Some(1), Some(1), true), Passage::Separation(1));
        assert_eq!(passage(Some(1), Some(1), Some(1), true), Passage::Aucun);
        assert_eq!(passage(Some(1), Some(530), Some(530), true), Passage::Changement(530));
        // Le joueur 1 rejoint le joueur 2 : la session 2 n'a pas bouge, ce qu'elle voit est rejoue.
        assert_eq!(passage(Some(1), None, Some(1), true), Passage::Reunion { rejouer: true });
        // Le joueur 2 rejoint le joueur 1 : sa session a deja tout rendu et recoit tout a nouveau.
        assert_eq!(passage(Some(1), None, Some(0), true), Passage::Reunion { rejouer: false });
        // Session tombee, ou ecran partage arrete.
        assert_eq!(passage(Some(1), None, None, true), Passage::Reunion { rejouer: false });
        assert_eq!(passage(Some(1), None, Some(1), false), Passage::Reunion { rejouer: false });
    }

    #[test]
    fn les_deux_cartes_sont_loin_l_une_de_l_autre() {
        let (ox, oy) = origine_de_la_carte_2();
        // `to_scene` : scene.x = -(wy - oy), scene.z = -(wx - ox).
        let scene_x = |wy: f32| -(wy - oy);
        let _ = ox;
        // Une carte WotLK : +/- 17 066,7 yards (32 tuiles de 533,33) autour de son centre.
        let bord = 32.0 * 533.333_3;
        let carte_2_min = scene_x(bord).min(scene_x(-bord));
        let carte_1_max = 2.0 * bord;
        assert!(carte_2_min - carte_1_max > 40_000.0, "{carte_2_min} / {carte_1_max}");
        // Precision des flottants au bout de la carte 2 : sous le centimetre.
        let loin = scene_x(-bord);
        assert!(f32::EPSILON * loin < 0.02, "{}", f32::EPSILON * loin);
    }

    #[test]
    fn le_rayon_de_deux_cartes_tient_dans_la_memoire_d_un_joueur_et_une_rangee() {
        assert_eq!(rayon_a_deux_cartes(3), 2);
        assert_eq!(rayon_a_deux_cartes(2), 1);
        assert_eq!(rayon_a_deux_cartes(1), 1, "jamais sous 1");
        for r in 1..=6 {
            let r2 = rayon_a_deux_cartes(r);
            let deux = 2 * (2 * r2 + 1) * (2 * r2 + 1);
            assert!(r2 == 1 || deux <= (2 * r + 1) * (2 * r + 2), "rayon {r} -> {r2}");
        }
    }

    #[test]
    fn la_camera_2_ne_voit_que_la_carte_2_quand_deux_cartes_sont_chargees() {
        let c1 = RenderLayers::from_layers(&[0, 3]);
        // TSK-991 decision 17 : plus la couche de son ciel (et jamais celle du ciel du joueur 1).
        let ciel_2 = crate::ciel::COUCHE_CIEL_2;
        assert_eq!(couches_de_la_camera_2(false, Some(&c1)), Some(c1.clone().with(ciel_2)), "meme carte : comme la camera 1");
        assert_eq!(couches_de_la_camera_2(false, None), Some(RenderLayers::from_layers(&[0, ciel_2])));
        let avec_ciel_1 = c1.clone().with(crate::ciel::COUCHE_CIEL_1);
        assert_eq!(couches_de_la_camera_2(false, Some(&avec_ciel_1)), Some(c1.clone().with(ciel_2)));
        let c2 = couches_de_la_camera_2(true, Some(&c1)).unwrap();
        assert_eq!(c2, RenderLayers::from_layers(&[COUCHE_CARTE_2, ciel_2]));
        assert!(!c2.intersects(&c1), "la camera 2 ne voit rien de la carte 1");
        assert!(!c1.intersects(&couches_de_la_carte_2()), "la camera 1 ne voit rien de la carte 2");
        assert_eq!(tuile_de_couture((32, 48), false), (32, 48));
        assert_ne!(tuile_de_couture((32, 48), true), (32, 48));
    }

    #[test]
    fn la_memoire_rejoue_creations_positions_et_valeurs() {
        let mut m = MemoireDeLaSession::default();
        m.retenir(&creation(7, 1.0));
        m.retenir(&creation(8, 1.0));
        m.retenir(&ObjectUpdate::Movement { guid: 7, position: position(50.0) });
        m.retenir(&ObjectUpdate::Spline { guid: 8, points: vec![SplinePoint { x: 9.0, y: 0.0, z: 0.0 }, SplinePoint { x: 60.0, y: 0.0, z: 0.0 }], duration_ms: 1000 });
        for _ in 0..VALEURS_GARDEES + 3 {
            m.retenir(&ObjectUpdate::Values { guid: 7, fields: UpdateFields::default() });
        }
        m.retenir(&ObjectUpdate::Values { guid: 99, fields: UpdateFields::default() });
        let blocs = m.rejouer();
        assert_eq!(blocs.len(), 2 + VALEURS_GARDEES, "deux creations et les valeurs gardees de 7");
        assert_eq!(x_de(&blocs[0]), Some(50.0), "derniere position de 7");
        assert!(blocs[1..=VALEURS_GARDEES].iter().all(|b| matches!(b, ObjectUpdate::Values { guid: 7, .. })));
        assert_eq!(x_de(&blocs[VALEURS_GARDEES + 1]), Some(60.0), "fin de la trajectoire de 8");
        // L'avatar pilote localement : sa position vient du client.
        m.placer(8, 123.0, 4.0, 5.0, 1.0);
        assert_eq!(x_de(m.rejouer().last().unwrap()), Some(123.0));
        m.retenir(&ObjectUpdate::OutOfRange(vec![7]));
        assert!(!m.contient(7) && m.contient(8) && m.len() == 1);
        for g in 0..(HORS_CARTE_MAX as u64 + 10) {
            m.retenir(&creation(1000 + g, 0.0));
        }
        assert_eq!(m.len(), HORS_CARTE_MAX, "borne");
        m.vider();
        assert!(m.is_empty() && m.rejouer().is_empty());
    }
}
