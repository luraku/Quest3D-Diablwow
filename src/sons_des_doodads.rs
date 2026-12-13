//! TSK-984 suite : les sons que les decors M2 jouent eux-memes (feu de camp qui crepite, forge,
//! moulin, cloche), portes par les evenements `$SND` de leurs sequences d'animation.
//!
//! Chaque doodad M2 pose recoit `ModeleDeDoodad` (son chemin). Un systeme lit une fois par modele
//! les evenements `$SND` de la sequence 0 (`Stand`, celle que joue un decor au repos) et attache
//! `SonsDeDoodad` aux decors qui en ont. A portee de la camera, une horloge par decor parcourt la
//! sequence en boucle et declenche chaque date avec un volume lineaire par distance ; hors de
//! portee l'horloge s'arrete (pas de son, pas de travail).

use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_formats::m2::{evenements_sonores, SonsDeSequence};

use crate::ambiance_sonore::{volume_par_distance, PORTEE_D_EMETTEUR};
use crate::sound_system::SoundEvent;

/// Chemin du `.m2` d'un decor pose (TSK-984 suite), pour retrouver ses evenements.
#[derive(Component, Debug, Clone)]
// TSK-1161 : pose une fois, jamais modifie, lu a chaque image : resume par table.
#[component(summary_tick)]
pub struct ModeleDeDoodad(pub String);

/// Sons de la sequence `Stand` d'un decor, avec l'horloge de lecture.
#[derive(Component, Debug, Clone)]
pub struct SonsDeDoodad {
    pub duree_ms: u32,
    pub dates: Vec<(u32, u32)>,
    pub phase_ms: f32,
}

impl SonsDeDoodad {
    /// Avance l'horloge de `dt_ms` et rend les sons dont la date a ete franchie (boucle comprise).
    pub fn avancer(&mut self, dt_ms: f32) -> Vec<u32> {
        if self.duree_ms == 0 || self.dates.is_empty() {
            return Vec::new();
        }
        let apres = self.phase_ms + dt_ms.max(0.0);
        // Un pas trop long (retour a portee) ne rejoue pas des dizaines de boucles.
        if dt_ms >= self.duree_ms as f32 {
            self.phase_ms = apres % self.duree_ms as f32;
            return Vec::new();
        }
        self.caler(apres)
    }

    /// TSK-989 suite 2 : cale l'horloge sur la phase du lecteur d'animation du decor (en ms,
    /// eventuellement au-dela de la duree : la boucle est faite ici) et rend les sons franchis.
    pub fn caler(&mut self, phase_ms: f32) -> Vec<u32> {
        if self.duree_ms == 0 || self.dates.is_empty() {
            return Vec::new();
        }
        let avant = self.phase_ms;
        let duree = self.duree_ms as f32;
        let mut apres = phase_ms.max(0.0);
        if apres < avant {
            // La boucle a tourne : on ramene l'arrivee au-dela du depart pour franchir la fin.
            apres += duree * ((avant - apres) / duree).floor().max(0.0) + duree;
        }
        if apres - avant >= duree {
            self.phase_ms = apres % duree;
            return Vec::new();
        }
        let mut sons = Vec::new();
        for &(date, son) in &self.dates {
            let d = date as f32;
            let franchie = if apres < duree { d > avant && d <= apres } else { d > avant || d <= apres - duree };
            if franchie {
                sons.push(son);
            }
        }
        if apres >= duree {
            apres -= duree;
        }
        self.phase_ms = apres;
        sons
    }
}

/// Evenements deja lus, par chemin de modele (`None` : pas de `$SND` dans `Stand`).
#[derive(Resource, Default)]
pub struct CacheDeSonsM2(pub HashMap<String, Option<SonsDeSequence>>);

/// La sequence `Stand` d'un M2, lue dans les archives, `None` sans son.
pub fn sons_du_modele(mpq: &quest3d_mpq::MpqSet, chemin: &str) -> Option<SonsDeSequence> {
    let octets = mpq.read(&crate::m2_loader::normalize_m2_path(chemin))?;
    evenements_sonores(&octets).into_iter().find(|s| s.sequence == 0 && s.duree_ms > 0 && !s.dates.is_empty())
}

/// Attache `SonsDeDoodad` aux decors nouvellement poses dont le modele a des `$SND`.
pub fn attacher_les_sons_des_doodads_system(
    mut commands: Commands,
    nouveaux: Query<(Entity, Ref<ModeleDeDoodad>)>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    mut cache: ResMut<CacheDeSonsM2>,
) {
    let Some(mpq) = m2_cache.as_ref().and_then(|c| c.mpq_set.clone()) else { return };
    for entite in crate::ajouts_rapides::ajoutes(&nouveaux) {
        let Ok((_, modele)) = nouveaux.get(entite) else { continue };
        let sons = cache.0.entry(modele.0.clone()).or_insert_with(|| sons_du_modele(&mpq, &modele.0)).clone();
        if let Some(s) = sons {
            debug!("[sons] decor {} : {} son(s) sur {} ms", modele.0, s.dates.len(), s.duree_ms);
            commands.entity(entite).insert(SonsDeDoodad { duree_ms: s.duree_ms, dates: s.dates, phase_ms: 0.0 });
        }
    }
}

/// Joue les sons des decors a portee de la camera, attenues par la distance (TSK-991 etape 9 : au plus
/// proche des deux cameras en ecran partage).
pub fn sons_des_doodads_system(
    time: Res<Time>,
    camera: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut decors: Query<(&GlobalTransform, &mut SonsDeDoodad, Option<&crate::decors_animes::DecorAnime>)>,
    lecteurs: Query<&bevy::animation::AnimationPlayer>,
    ambiance: Option<Res<crate::ambiance_sonore::EtatDesAmbiances>>,
    mut sons: MessageWriter<SoundEvent>,
    joueur_2: crate::son_a_deux::AuditeurDuJoueur2,
) {
    let Ok(cam) = camera.single() else { return };
    if ambiance.as_ref().is_some_and(|a| !a.active) {
        return;
    }
    let dt_ms = time.delta_secs() * 1000.0;
    // TSK-991 etape 9 : en ecran partage, au plus proche des deux cameras (un decor de la carte du
    // joueur 2 n'est entendu que pres de lui) ; a un joueur, la camera 1 seule, comme avant.
    let auditeurs = joueur_2.avec_la_camera(cam.translation);
    for (gt, mut s, anime) in &mut decors {
        let distance = crate::son_a_deux::distance(gt.translation(), &auditeurs);
        if distance > PORTEE_D_EMETTEUR {
            continue;
        }
        let volume = volume_par_distance(distance, PORTEE_D_EMETTEUR);
        // TSK-989 suite 2 : un decor anime cale ses sons sur son lecteur (fige : silence) ; les
        // autres gardent leur propre horloge.
        let franchis = match anime {
            Some(d) if d.en_pause => Vec::new(),
            Some(d) => match d.joueurs.first().and_then(|j| lecteurs.get(*j).ok()).and_then(|l| l.animation(d.noeud)).map(|a| a.seek_time() * 1000.0) {
                Some(phase) => s.caler(phase),
                None => s.avancer(dt_ms),
            },
            None => s.avancer(dt_ms),
        };
        for id in franchis {
            sons.write(SoundEvent::EntreeAttenuee { id, volume });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_horloge_declenche_les_dates_et_boucle() {
        let mut s = SonsDeDoodad { duree_ms: 4000, dates: vec![(500, 7), (3000, 8)], phase_ms: 0.0 };
        assert!(s.avancer(400.0).is_empty());
        assert_eq!(s.avancer(200.0), vec![7], "500 ms franchie");
        assert_eq!(s.avancer(2500.0), vec![8]);
        // 3100 -> 4100 : boucle, la date 500 n'est pas encore atteinte ; puis 4100 -> 4600 la declenche.
        assert!(s.avancer(1000.0).is_empty());
        assert!((s.phase_ms - 100.0).abs() < 1e-3);
        // TSK-989 suite 2 : calee sur le lecteur : 100 -> 600 franchit 500 ; 3500 -> 200 (boucle) franchit la fin et rien d'autre... 3000 oui.
        assert_eq!(s.caler(600.0), vec![7]);
        assert_eq!(s.caler(3500.0), vec![8]);
        assert!(s.caler(200.0).is_empty(), "3500 -> 4200 : aucune date entre");
        assert!((s.phase_ms - 200.0).abs() < 1e-3);
        assert_eq!(s.avancer(500.0), vec![7]);
        // Un pas de plus d'une boucle (retour a portee) ne rejoue rien.
        assert!(s.avancer(9000.0).is_empty());
        assert!(SonsDeDoodad { duree_ms: 0, dates: vec![(1, 1)], phase_ms: 0.0 }.avancer(10.0).is_empty());
    }
}
