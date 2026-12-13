//! Le son en ecran partage (TSK-991 etape 9, conception § 2.7).
//!
//! Une seule sortie audio pour deux joueurs. Le client n'a pas d'ecouteur spatial Bevy : chaque son
//! localise (pas des creatures et des autres joueurs, sons des decors) est attenue par la distance a
//! un auditeur, calculee la ou le volume est fixe (`footsteps::pas_des_autres_system`,
//! `sons_des_doodads::sons_des_doodads_system`). En ecran partage, il y a deux auditeurs (le joueur 1
//! et le joueur 2) : la distance retenue est celle du **plus proche** des deux, donc un son est entendu
//! des qu'il est pres de l'un des joueurs, au volume qu'il aurait pour celui-la.
//!
//! La carte du joueur 2, quand elle differe de celle du joueur 1, est posee a +100 000 unites
//! (`cartes::origine_de_la_carte_2`) : ses sons sont loin du joueur 1 et ne sont entendus que s'ils
//! sont pres du joueur 2 ; inversement, ceux de la carte 1 ne le sont que pres du joueur 1. Rien de
//! plus n'est a ecrire pour cela.
//!
//! A un joueur, la liste des auditeurs n'a qu'un element : la distance est celle d'avant, bit pour
//! bit (test). Musique et ambiance de zone restent celles du joueur 1 (une seule sortie : deux
//! musiques melangees seraient inaudibles ; documente).
//!
//! **Sons de combat du joueur 2** (decision 19 du 2026-12-03 : il entend les siens). La session 1 joue
//! deja les sons de tous les evenements de combat qu'elle recoit, y compris ceux du joueur 2 quand il
//! est dans son rayon de visibilite. La session 2 ajoute ceux de ses propres evenements (coups portes ou
//! recus, sorts lances, incantation, sorts recus) [`sons_du_joueur_2`], sans doublon
//! ([`dedoublonner`]) : rien si la session 1 voit le joueur 2 (elle recoit et joue les memes
//! evenements), rien pour un evenement que la session 1 a recu dans la derniere demi-seconde (meme
//! cle [`cle_de_combat`]), et un meme son n'est joue qu'une fois par image (deux coups identiques dans
//! la meme image, ou un son deja emis par le joueur 1).

use std::collections::VecDeque;

use bevy::math::Vec3;
use quest3d_net::world::combat::CombatEvent;

/// Distance de `source` a l'auditeur le plus proche, `None` sans auditeur.
pub fn distance_au_plus_proche(source: Vec3, auditeurs: &[Vec3]) -> Option<f32> {
    auditeurs.iter().map(|a| source.distance(*a)).min_by(f32::total_cmp)
}

/// Volume d'un son localise en `source`, d'apres la courbe d'attenuation `volume(distance)` du lecteur
/// appliquee a la distance au plus proche des auditeurs. `None` sans auditeur.
pub fn volume_au_plus_proche(source: Vec3, auditeurs: &[Vec3], volume: impl Fn(f32) -> f32) -> Option<f32> {
    distance_au_plus_proche(source, auditeurs).map(volume)
}

/// Un son de combat, independant du lecteur du binaire (`sound_system::SoundEvent`, ou il est
/// traduit : `Melee`, `SpellCast`, `SpellGo`, `SpellImpact`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SonDeCombat {
    /// Coup de melee (swing, et impact si `coup_porte`). L'arme du joueur 2 n'est pas celle du joueur
    /// local : son generique, comme pour les autres joueurs.
    Melee { coup_porte: bool, crit: bool },
    /// Debut d'incantation.
    Incantation { sort: u32 },
    /// Lancement.
    Lancement { sort: u32 },
    /// Impact (sort recu).
    Impact { sort: u32 },
    /// Visuel de sort annonce par le serveur (kit traduit en sort par le binaire, `sons_des_sorts`).
    Visuel { kit: u32, impact: bool },
}

/// L'identite d'un evenement de combat, la meme quelle que soit la session qui le recoit : genre,
/// source, cible, sort, marque (degats et drapeaux, numero de lancement ou horodatage).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CleDeCombat {
    pub genre: u8,
    pub source: u64,
    pub cible: u64,
    pub sort: u32,
    pub marque: u32,
}

/// La cle d'un evenement qui peut faire un son de combat (`None` pour les autres).
pub fn cle_de_combat(ev: &CombatEvent) -> Option<CleDeCombat> {
    let cle = |genre, source, cible, sort, marque| Some(CleDeCombat { genre, source, cible, sort, marque });
    match ev {
        CombatEvent::Damage { attacker_guid, victim_guid, total_damage, crit, miss } => {
            cle(0, *attacker_guid, *victim_guid, 0, (*total_damage as u32) ^ ((*crit as u32) << 30) ^ ((*miss as u32) << 31))
        }
        CombatEvent::SpellStart { caster_guid, spell_id, cast_count, .. } => cle(1, *caster_guid, 0, *spell_id, *cast_count as u32),
        CombatEvent::SpellGo { caster_guid, spell_id, timestamp, .. } => cle(2, *caster_guid, 0, *spell_id, *timestamp),
        CombatEvent::VisuelDeSort { guid, kit, impact } => cle(3, *guid, 0, *kit, *impact as u32),
        _ => None,
    }
}

/// Les sons de combat du joueur 2 (`moi`) pour un evenement recu par sa session : ses coups portes et
/// recus, ses incantations et lancements, les sorts qui le touchent, ses visuels de sort. Les sons du
/// combat des autres (que sa session recoit aussi) ne sont pas les siens : rien.
pub fn sons_du_joueur_2(ev: &CombatEvent, moi: u64) -> Vec<SonDeCombat> {
    if moi == 0 {
        return Vec::new();
    }
    match ev {
        CombatEvent::Damage { attacker_guid, victim_guid, crit, miss, .. } if *attacker_guid == moi || *victim_guid == moi => {
            vec![SonDeCombat::Melee { coup_porte: !miss, crit: *crit }]
        }
        CombatEvent::SpellStart { caster_guid, spell_id, .. } if *caster_guid == moi => vec![SonDeCombat::Incantation { sort: *spell_id }],
        CombatEvent::SpellGo { caster_guid, spell_id, .. } if *caster_guid == moi => vec![SonDeCombat::Lancement { sort: *spell_id }],
        CombatEvent::SpellGo { spell_id, hits, .. } if hits.contains(&moi) => vec![SonDeCombat::Impact { sort: *spell_id }],
        CombatEvent::VisuelDeSort { guid, kit, impact } if *guid == moi => vec![SonDeCombat::Visuel { kit: *kit, impact: *impact }],
        _ => Vec::new(),
    }
}

/// Duree (secondes) pendant laquelle un evenement recu par la session 1 masque le meme recu par la
/// session 2 (les deux sessions le recoivent du meme serveur, a quelques images d'ecart au plus).
pub const FENETRE_DE_DOUBLON: f32 = 0.5;
/// Plafond du journal des evenements de la session 1.
pub const JOURNAL_MAX: usize = 256;

/// Les evenements de combat recus par la session 1 recemment (cle, instant en secondes).
#[derive(Default, Debug, Clone)]
pub struct JournalDesCombats(pub VecDeque<(CleDeCombat, f32)>);

impl JournalDesCombats {
    /// Note un evenement recu par la session 1 a l'instant `t` ; oublie ce qui sort de la fenetre.
    pub fn noter(&mut self, cle: CleDeCombat, t: f32) {
        self.oublier(t);
        if self.0.len() >= JOURNAL_MAX {
            self.0.pop_front();
        }
        self.0.push_back((cle, t));
    }

    /// Retire ce qui est plus vieux que la fenetre.
    pub fn oublier(&mut self, t: f32) {
        while self.0.front().is_some_and(|(_, v)| t - v > FENETRE_DE_DOUBLON) {
            self.0.pop_front();
        }
    }

    /// La session 1 a-t-elle recu cet evenement dans la fenetre ?
    pub fn contient(&self, cle: &CleDeCombat, t: f32) -> bool {
        self.0.iter().any(|(c, v)| c == cle && t - v <= FENETRE_DE_DOUBLON)
    }
}

/// Les sons du joueur 2 a jouer cette image (fonction pure). `candidats` : (cle de l'evenement, son)
/// dans l'ordre de reception ; `session_1_voit_le_joueur_2` : la session 1 a le joueur 2 dans son rayon
/// de visibilite (elle recoit ses evenements et en joue les sons) ; `journal` : les evenements de la
/// session 1 ; `deja_dans_l_image` : les sons de combat deja emis cette image (joueur 1). Un son n'est
/// rendu qu'une fois par image.
pub fn dedoublonner(
    candidats: &[(CleDeCombat, SonDeCombat)],
    session_1_voit_le_joueur_2: bool,
    journal: &JournalDesCombats,
    maintenant: f32,
    deja_dans_l_image: &[SonDeCombat],
) -> Vec<SonDeCombat> {
    if session_1_voit_le_joueur_2 {
        return Vec::new();
    }
    let restants: Vec<SonDeCombat> = candidats.iter().filter(|(cle, _)| !journal.contient(cle, maintenant)).map(|(_, son)| *son).collect();
    une_fois_par_image(&restants, deja_dans_l_image)
}

/// Les sons `candidats` sans doublon dans l'image : ni deux fois le meme, ni un son `deja` emis (par
/// l'autre joueur). Sert aussi aux sons d'interface du joueur 2 (`PlaySound` de sa VM).
pub fn une_fois_par_image<T: PartialEq + Clone>(candidats: &[T], deja: &[T]) -> Vec<T> {
    let mut rendus: Vec<T> = Vec::new();
    for son in candidats {
        if deja.contains(son) || rendus.contains(son) {
            continue;
        }
        rendus.push(son.clone());
    }
    rendus
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La courbe des sons de decor (`ambiance_sonore::volume_par_distance`) sur 40 yd.
    fn lineaire(d: f32) -> f32 {
        (1.0 - d / 40.0).clamp(0.0, 1.0)
    }

    /// A un auditeur, la distance et le volume sont exactement ceux d'avant.
    #[test]
    fn tsk991_9_un_seul_auditeur_donne_le_calcul_d_avant() {
        let joueur_1 = Vec3::new(3.0, 0.5, -7.0);
        for source in [Vec3::ZERO, Vec3::new(10.0, 2.0, 4.0), Vec3::new(-35.0, 0.0, 12.0), Vec3::new(1.0e5, 0.0, 0.0)] {
            assert_eq!(distance_au_plus_proche(source, &[joueur_1]), Some(source.distance(joueur_1)));
            assert_eq!(volume_au_plus_proche(source, &[joueur_1], lineaire), Some(lineaire(source.distance(joueur_1))));
        }
        assert_eq!(distance_au_plus_proche(Vec3::ZERO, &[]), None, "sans auditeur : rien");
    }

    /// A deux, le son prend le volume du joueur le plus proche ; l'ordre des auditeurs n'y fait rien.
    #[test]
    fn tsk991_9_l_attenuation_se_calcule_au_plus_proche() {
        let (j1, j2) = (Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0));
        let pres_du_2 = Vec3::new(90.0, 0.0, 0.0);
        assert_eq!(distance_au_plus_proche(pres_du_2, &[j1, j2]), Some(10.0));
        assert_eq!(distance_au_plus_proche(pres_du_2, &[j2, j1]), Some(10.0));
        assert!((volume_au_plus_proche(pres_du_2, &[j1, j2], lineaire).unwrap() - 0.75).abs() < 1e-6);
        assert_eq!(volume_au_plus_proche(pres_du_2, &[j1], lineaire), Some(0.0), "pour le joueur 1 seul, trop loin");
        // A mi-chemin, hors de portee des deux : silence.
        assert_eq!(volume_au_plus_proche(Vec3::new(50.0, 0.0, 0.0), &[j1, j2], lineaire), Some(0.0));
    }

    /// Deux cartes : la carte du joueur 2 est a +100 000 unites. Un son de la carte 2 pres du joueur 2
    /// est entendu, pas par le joueur 1 ; un son de la carte 1 pres du joueur 1 l'est, quel que soit
    /// le joueur 2.
    #[test]
    fn tsk991_9_les_sons_de_la_carte_2_ne_s_entendent_que_pres_du_joueur_2() {
        let origine_2 = crate::cartes::origine_de_la_carte_2();
        let decalage = Vec3::new(origine_2.1, 0.0, 0.0);
        let j1 = Vec3::new(120.0, 40.0, -300.0);
        let j2 = decalage + Vec3::new(-250.0, 15.0, 800.0);
        let decor_carte_2 = j2 + Vec3::new(5.0, 0.0, 5.0);
        let decor_carte_1 = j1 + Vec3::new(-6.0, 0.0, 2.0);
        assert!(volume_au_plus_proche(decor_carte_2, &[j1, j2], lineaire).unwrap() > 0.7);
        assert_eq!(volume_au_plus_proche(decor_carte_2, &[j1], lineaire), Some(0.0));
        assert!(volume_au_plus_proche(decor_carte_1, &[j1, j2], lineaire).unwrap() > 0.7);
        assert_eq!(volume_au_plus_proche(decor_carte_1, &[j2], lineaire), Some(0.0));
    }

    fn coup(attaquant: u64, victime: u64, degats: i32) -> CombatEvent {
        CombatEvent::Damage { attacker_guid: attaquant, victim_guid: victime, total_damage: degats, crit: false, miss: false }
    }

    fn sort_lance(lanceur: u64, sort: u32, touches: Vec<u64>) -> CombatEvent {
        CombatEvent::SpellGo { caster_guid: lanceur, spell_id: sort, cast_count: 1, timestamp: 77, targets: Default::default(), hits: touches, misses: vec![] }
    }

    /// Decision 19 : les sons du joueur 2 sont ceux de ses coups portes et recus, de ses sorts lances et
    /// recus et de son incantation ; rien pour le combat des autres.
    #[test]
    fn tsk991_19_les_sons_du_joueur_2_sont_les_siens() {
        let moi = 0x2;
        assert_eq!(sons_du_joueur_2(&coup(moi, 0xF1, 12), moi), vec![SonDeCombat::Melee { coup_porte: true, crit: false }]);
        assert_eq!(sons_du_joueur_2(&coup(0xF1, moi, 5), moi), vec![SonDeCombat::Melee { coup_porte: true, crit: false }], "coup recu");
        assert!(sons_du_joueur_2(&coup(0x1, 0xF1, 12), moi).is_empty(), "le joueur 1 frappe : pas un son du joueur 2");
        let debut = CombatEvent::SpellStart { caster_guid: moi, spell_id: 133, cast_time: 2500, cast_count: 1, targets: Default::default() };
        assert_eq!(sons_du_joueur_2(&debut, moi), vec![SonDeCombat::Incantation { sort: 133 }]);
        assert_eq!(sons_du_joueur_2(&sort_lance(moi, 133, vec![0xF1]), moi), vec![SonDeCombat::Lancement { sort: 133 }]);
        assert_eq!(sons_du_joueur_2(&sort_lance(0xF1, 5, vec![moi]), moi), vec![SonDeCombat::Impact { sort: 5 }], "sort recu");
        assert!(sons_du_joueur_2(&sort_lance(0xF1, 5, vec![0x1]), moi).is_empty());
        assert!(sons_du_joueur_2(&coup(moi, 0xF1, 12), 0).is_empty(), "sans guid : rien");
        assert!(cle_de_combat(&CombatEvent::UniteMorte { guid: 3 }).is_none());
    }

    /// Les doublons : la session 1 voit le joueur 2 (elle joue deja ses sons), le meme evenement recu
    /// par la session 1 dans la fenetre, et le meme son deux fois dans une image (les deux joueurs
    /// frappent la meme creature, ou deux coups identiques).
    #[test]
    fn tsk991_19_les_sons_du_joueur_2_sont_dedoublonnes() {
        let moi = 0x2;
        let ev = coup(moi, 0xF1, 12);
        let cle = cle_de_combat(&ev).unwrap();
        let candidats: Vec<_> = sons_du_joueur_2(&ev, moi).into_iter().map(|s| (cle, s)).collect();
        let vide = JournalDesCombats::default();
        assert_eq!(dedoublonner(&candidats, false, &vide, 10.0, &[]).len(), 1, "loin du joueur 1 : le son du joueur 2 est joue");
        assert!(dedoublonner(&candidats, true, &vide, 10.0, &[]).is_empty(), "la session 1 le voit : elle le joue deja");
        // Le meme evenement recu par la session 1 un peu avant : masque ; apres la fenetre : joue.
        let mut journal = JournalDesCombats::default();
        journal.noter(cle, 9.8);
        assert!(dedoublonner(&candidats, false, &journal, 10.0, &[]).is_empty());
        assert_eq!(dedoublonner(&candidats, false, &journal, 9.8 + FENETRE_DE_DOUBLON + 0.1, &[]).len(), 1);
        // Un autre evenement (autres degats) n'est pas masque par celui-la.
        let autre = cle_de_combat(&coup(moi, 0xF1, 13)).unwrap();
        assert_ne!(autre, cle);
        assert_eq!(dedoublonner(&[(autre, candidats[0].1)], false, &journal, 10.0, &[]).len(), 1);
        // Les deux joueurs frappent la meme creature dans la meme image : un seul son de coup.
        let melee = SonDeCombat::Melee { coup_porte: true, crit: false };
        assert!(dedoublonner(&[(autre, melee)], false, &vide, 10.0, &[melee]).is_empty(), "deja emis par le joueur 1 cette image");
        let deux = [(cle, melee), (autre, melee), (cle, SonDeCombat::Lancement { sort: 133 })];
        assert_eq!(dedoublonner(&deux, false, &vide, 10.0, &[]), vec![melee, SonDeCombat::Lancement { sort: 133 }], "un meme son une fois par image");
        // Le journal oublie et reste borne.
        let mut j = JournalDesCombats::default();
        for i in 0..(JOURNAL_MAX as u32 + 20) {
            j.noter(CleDeCombat { genre: 0, source: 1, cible: 2, sort: 0, marque: i }, 1.0);
        }
        assert_eq!(j.0.len(), JOURNAL_MAX);
        j.oublier(1.0 + FENETRE_DE_DOUBLON + 0.01);
        assert!(j.0.is_empty());
        // Sons d'interface : un clic du joueur 2 deja joue par le joueur 1 dans l'image ne se double pas.
        let clic = "igMainMenuOptionCheckBoxOn".to_string();
        let autre = "igSpellBookOpen".to_string();
        assert_eq!(une_fois_par_image(&[clic.clone(), clic.clone(), autre.clone()], &[]), vec![clic.clone(), autre.clone()]);
        assert_eq!(une_fois_par_image(&[clic.clone(), autre.clone()], std::slice::from_ref(&clic)), vec![autre]);
    }
}
