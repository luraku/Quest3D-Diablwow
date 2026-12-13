//! TSK-991 etape 9 -- le son en ecran partage (conception § 2.7).
//!
//! Une seule sortie audio. Les sons localises du client sont attenues par la distance a un auditeur
//! la ou leur volume est fixe : pas des creatures et des autres joueurs (`footsteps`, distance a
//! l'avatar), sons des decors (`sons_des_doodads`, distance a la camera). En ecran partage, le joueur 2
//! est un second auditeur (son avatar, sa camera) : la distance retenue est celle du plus proche
//! (`quest3d_multi::son`). Un son de la carte du joueur 2 (posee a +100 000 unites quand elle differe)
//! n'est donc entendu que pres de lui, un son de la carte 1 que pres du joueur 1.
//!
//! Hors ecran partage (ou sans avatar 2), il n'y a qu'un auditeur : la distance est celle d'avant.
//! Musique de zone, ambiance (`zone_music`, `ambiance_sonore`) et emotes restent ceux du joueur 1 : une
//! seule sortie, deux musiques melangees seraient inaudibles (limite documentee dans TSK-991).
//!
//! TSK-991 decision 19 (2026-12-03) : le joueur 2 entend ses propres sons de combat
//! ([`sons_du_joueur_2_system`] : coups portes et recus, incantation, sorts lances et recus, visuels de
//! sort, d'apres les evenements de sa session, dedoublonnes avec ceux de la session 1 par
//! `quest3d_multi::son::dedoublonner`) et ceux de son interface ([`sons_de_l_interface_2_system`] :
//! `PlaySound` de sa VM, clic de sa barre, une fois par image). Son tonnerre est joue par son orage
//! (`ciel_joueur_2`).

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use bevy::ecs::message::{MessageCursor, Messages};
use quest3d_multi::son::{cle_de_combat, dedoublonner, une_fois_par_image, JournalDesCombats, SonDeCombat};

use crate::ecran_partage::{CameraJoueur2, EcranPartage};
use crate::sessions::AvatarSecondaire;
use crate::sound_system::SoundEvent;

/// Le second auditeur, en ecran partage : l'avatar et la camera du joueur 2.
#[derive(SystemParam)]
pub struct AuditeurDuJoueur2<'w, 's> {
    ecran: Option<Res<'w, EcranPartage>>,
    avatars: Query<'w, 's, &'static Transform, (With<AvatarSecondaire>, Without<CameraJoueur2>)>,
    cameras: Query<'w, 's, &'static Transform, (With<CameraJoueur2>, Without<AvatarSecondaire>)>,
}

impl AuditeurDuJoueur2<'_, '_> {
    fn actif(&self) -> bool {
        self.ecran.as_deref().is_some_and(|e| e.actif)
    }

    /// Les auditeurs pour les sons attenues a l'avatar : celui du joueur 1, plus l'avatar 2 en ecran
    /// partage.
    pub fn avec_l_avatar(&self, avatar_1: Vec3) -> Vec<Vec3> {
        let mut a = vec![avatar_1];
        if self.actif() {
            a.extend(self.avatars.iter().next().map(|t| t.translation));
        }
        a
    }

    /// Les auditeurs pour les sons attenues a la camera : la camera 1, plus la camera 2 en ecran partage.
    pub fn avec_la_camera(&self, camera_1: Vec3) -> Vec<Vec3> {
        let mut a = vec![camera_1];
        if self.actif() {
            a.extend(self.cameras.iter().next().map(|t| t.translation));
        }
        a
    }
}

/// Distance d'un son a l'auditeur le plus proche (au moins un auditeur : celui du joueur 1).
pub fn distance(source: Vec3, auditeurs: &[Vec3]) -> f32 {
    quest3d_multi::son::distance_au_plus_proche(source, auditeurs).unwrap_or(f32::INFINITY)
}

/// Les evenements de combat recus par la session 1 dans la derniere demi-seconde.
#[derive(Resource, Default)]
pub struct JournalDeLaSession1(pub JournalDesCombats);

/// Note les evenements de combat de la session 1 avant que `apply_combat_events_system` ne les consomme.
pub fn noter_les_combats_de_la_session_1_system(time: Res<Time>, ecran: Option<Res<EcranPartage>>, file: Res<crate::net_entities::PendingCombatEvents>, mut journal: ResMut<JournalDeLaSession1>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:noter_les_combats_de_la_session_1");
    if !ecran.is_some_and(|e| e.actif) {
        return;
    }
    let t = time.elapsed_secs();
    journal.0.oublier(t);
    for ev in &file.0 {
        if let Some(cle) = cle_de_combat(ev) {
            journal.0.noter(cle, t);
        }
    }
}

/// Le son de combat d'un evenement sonore du joueur 1 (pour ne pas le rejouer dans la meme image).
fn son_de_combat(e: &SoundEvent) -> Option<SonDeCombat> {
    match e {
        SoundEvent::Melee { coup_porte, crit, .. } => Some(SonDeCombat::Melee { coup_porte: *coup_porte, crit: *crit }),
        SoundEvent::SpellCast { spell_id } => Some(SonDeCombat::Incantation { sort: *spell_id }),
        SoundEvent::SpellGo { spell_id } => Some(SonDeCombat::Lancement { sort: *spell_id }),
        SoundEvent::SpellImpact { spell_id } => Some(SonDeCombat::Impact { sort: *spell_id }),
        _ => None,
    }
}

/// Decision 19 : joue les sons de combat du joueur 2 de l'image (ranges par `routage_joueur_2::traiter`),
/// sans doublon : rien si la session 1 voit le joueur 2 (elle recoit ses evenements et en joue les
/// sons), rien pour un evenement deja recu par la session 1, un meme son une fois par image (joueur 1
/// compris).
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource
pub fn sons_du_joueur_2_system(
    time: Res<Time>,
    ecran: Option<Res<EcranPartage>>,
    mut donnees: ResMut<crate::ecran_partage::DonneesJoueur2>,
    journal: Res<JournalDeLaSession1>,
    sessions: Option<Res<crate::sessions::Sessions>>,
    possession: Option<Res<crate::sessions::Possession>>,
    sons_des_sorts: Option<Res<crate::spell_sounds::SonsDesSorts>>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    mut messages: ResMut<Messages<SoundEvent>>,
    mut curseur: Local<MessageCursor<SoundEvent>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:sons_du_joueur_2");
    let deja: Vec<SonDeCombat> = curseur.read(&messages).filter_map(son_de_combat).collect();
    let candidats = std::mem::take(&mut donnees.sons_de_combat);
    if !ecran.is_some_and(|e| e.actif) || candidats.is_empty() {
        return;
    }
    let guid_2 = sessions.as_ref().and_then(|s| s.guid_de(1));
    let voit = guid_2.is_some_and(|g| possession.as_ref().and_then(|p| p.0.get(&g)).is_some_and(|m| m & 1 != 0));
    for son in dedoublonner(&candidats, voit, &journal.0, time.elapsed_secs(), &deja) {
        let evenement = match son {
            SonDeCombat::Melee { coup_porte, crit } => Some(SoundEvent::Melee { joueur: false, coup_porte, crit }),
            SonDeCombat::Incantation { sort } => Some(SoundEvent::SpellCast { spell_id: sort }),
            SonDeCombat::Lancement { sort } => Some(SoundEvent::SpellGo { spell_id: sort }),
            SonDeCombat::Impact { sort } => Some(SoundEvent::SpellImpact { spell_id: sort }),
            // Comme la session 1 (`net_entities`, `VisuelDeSort`) : kit -> visuel -> sort du catalogue.
            SonDeCombat::Visuel { kit, impact } => sons_des_sorts
                .as_ref()
                .and_then(|s| s.visuel_du_kit(kit))
                .and_then(|(visuel, _)| icones.as_ref()?.sort_du_visuel(visuel))
                .map(|spell_id| if impact { SoundEvent::SpellImpact { spell_id } } else { SoundEvent::SpellGo { spell_id } }),
        };
        if let Some(e) = evenement {
            messages.write(e);
        }
    }
}

/// Decision 19 : les sons de l'interface du joueur 2 (`PlaySound` de sa VM : clic de sa barre, ouverture
/// de cadres, erreurs jouees par le FrameXML), une fois par image ; tourne dans sa pile (`PileJoueur2`),
/// VM 2 en place. Les commandes de musique de sa VM sont ignorees (la musique reste celle du joueur 1,
/// question ouverte) ; ses `PlaySoundFile` aussi (leurs poignees se confondraient avec celles de la VM 1
/// pour `StopSound`). Sans ce systeme, ces files de la VM 2 grossissaient sans etre lues.
pub fn sons_de_l_interface_2_system(lua: Res<crate::gui_bridge::LuaRuntime>, messages: Option<ResMut<Messages<SoundEvent>>>, mut curseur: Local<MessageCursor<SoundEvent>>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:sons_de_l_interface_2");
    let deja: Vec<String> = match messages.as_deref() {
        Some(m) => curseur.read(m).filter_map(|e| if let SoundEvent::Nom { nom } = e { Some(nom.clone()) } else { None }).collect(),
        None => Vec::new(),
    };
    let noms: Vec<String> = {
        let Ok(engine) = lua.0.read() else { return };
        let mut st = engine.state.write();
        st.intentions_son.clear();
        std::mem::take(&mut st.pending_played_sounds)
    };
    let Some(mut messages) = messages else { return };
    let noms: Vec<String> = noms.into_iter().filter(|n| !est_une_commande_de_musique(n)).collect();
    for nom in une_fois_par_image(&noms, &deja) {
        messages.write(SoundEvent::Nom { nom });
    }
}

/// Les commandes de musique passees par `PlaySound` (comme `gui_bridge`).
fn est_une_commande_de_musique(nom: &str) -> bool {
    let n = nom.to_lowercase();
    n.starts_with("music:") || n.starts_with("set_music_vol:") || matches!(n.as_str(), "music_stop" | "music_pause" | "music_resume")
}

/// Branche les sons du joueur 2 (appele seulement si l'ecran partage est demande au lancement).
pub fn ajouter(app: &mut App) {
    app.init_resource::<JournalDeLaSession1>();
    app.add_systems(
        Update,
        (
            noter_les_combats_de_la_session_1_system
                .after(crate::net_movement::world_events_system)
                .before(crate::net_entities::apply_combat_events_system),
            sons_du_joueur_2_system
                .after(crate::net_entities::apply_combat_events_system)
                .after(crate::routage_joueur_2::gestionnaire_du_joueur_2_system),
        )
            .run_if(in_state(crate::AppState::InGame)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;

    fn monde(partage: bool) -> World {
        let mut w = World::new();
        w.insert_resource(EcranPartage { actif: partage });
        w.spawn((Transform::from_xyz(100.0, 0.0, 0.0), AvatarSecondaire));
        w.spawn((Transform::from_xyz(100.0, 3.0, 8.0), CameraJoueur2::default()));
        w
    }

    fn auditeurs(w: &mut World, j1: Vec3) -> (Vec<Vec3>, Vec<Vec3>) {
        let mut etat: SystemState<AuditeurDuJoueur2> = SystemState::new(w);
        let a = etat.get(w).unwrap();
        (a.avec_l_avatar(j1), a.avec_la_camera(j1))
    }

    /// A un joueur (pas d'ecran partage, ou ressource absente) : un seul auditeur, le joueur 1 ; la
    /// distance est celle d'avant.
    #[test]
    fn tsk991_9_a_un_joueur_un_seul_auditeur() {
        let j1 = Vec3::new(1.0, 2.0, 3.0);
        let mut w = monde(false);
        assert_eq!(auditeurs(&mut w, j1), (vec![j1], vec![j1]));
        let mut sans = World::new();
        assert_eq!(auditeurs(&mut sans, j1), (vec![j1], vec![j1]));
        for s in [Vec3::ZERO, Vec3::new(95.0, 0.0, 0.0), Vec3::splat(-40.0)] {
            assert_eq!(distance(s, &[j1]), s.distance(j1));
        }
    }

    /// En ecran partage : le joueur 2 ecoute aussi ; un pas pres de lui est entendu.
    #[test]
    fn tsk991_9_en_ecran_partage_le_joueur_2_ecoute_aussi() {
        let j1 = Vec3::ZERO;
        let mut w = monde(true);
        let (avatar, camera) = auditeurs(&mut w, j1);
        assert_eq!(avatar, vec![j1, Vec3::new(100.0, 0.0, 0.0)]);
        assert_eq!(camera, vec![j1, Vec3::new(100.0, 3.0, 8.0)]);
        assert_eq!(distance(Vec3::new(95.0, 0.0, 0.0), &avatar), 5.0);
    }

    use quest3d_net::world::combat::CombatEvent;

    /// Le joueur 1 frappe dans l'image (son ecrit avant les sons du joueur 2).
    #[derive(Resource, Default)]
    struct CoupDuJoueur1(bool);

    fn coup_du_joueur_1(coup: Res<CoupDuJoueur1>, mut sons: MessageWriter<SoundEvent>) {
        if coup.0 {
            sons.write(SoundEvent::Melee { joueur: true, coup_porte: true, crit: false });
        }
    }

    /// Une `App` sans rendu : ecran partage, session 2 en jeu (guid 2), file de combat de la session 1.
    fn app_sons(partage: bool) -> App {
        let mut app = App::new();
        app.add_plugins((bevy::state::app::StatesPlugin, bevy::time::TimePlugin)).insert_state(crate::AppState::InGame);
        app.add_message::<SoundEvent>()
            .insert_resource(EcranPartage { actif: partage })
            .init_resource::<crate::ecran_partage::DonneesJoueur2>()
            .init_resource::<crate::sessions::Possession>()
            .init_resource::<crate::net_entities::PendingCombatEvents>()
            .init_resource::<CoupDuJoueur1>();
        let mut sessions = crate::sessions::Sessions::default();
        sessions.secondaires.push(crate::sessions::SessionSecondaire::nouvelle(1, "deux".into(), None, crate::sessions::StatutDeSession::EnJeu { guid: 2 }, None));
        app.insert_resource(sessions);
        ajouter(&mut app);
        app.add_systems(Update, coup_du_joueur_1.before(sons_du_joueur_2_system));
        app
    }

    fn coup(attaquant: u64, victime: u64) -> CombatEvent {
        CombatEvent::Damage { attacker_guid: attaquant, victim_guid: victime, total_damage: 12, crit: false, miss: false }
    }

    /// Recoit `ev` par la session 2 (comme `routage_joueur_2::traiter`), et `par_la_session_1` aussi.
    fn recevoir(app: &mut App, ev: CombatEvent, par_la_session_1: bool) {
        let cle = cle_de_combat(&ev).unwrap();
        let sons: Vec<_> = quest3d_multi::son::sons_du_joueur_2(&ev, 2).into_iter().map(|s| (cle, s)).collect();
        app.world_mut().resource_mut::<crate::ecran_partage::DonneesJoueur2>().sons_de_combat.extend(sons);
        if par_la_session_1 {
            app.world_mut().resource_mut::<crate::net_entities::PendingCombatEvents>().0.push_back(ev);
        }
    }

    /// Les sons de combat emis dans l'image (joueur 1 compris).
    fn sons_de_l_image(app: &App) -> Vec<SoundEvent> {
        app.world()
            .resource::<Messages<SoundEvent>>()
            .iter_current_update_messages()
            .filter(|e| matches!(e, SoundEvent::Melee { .. } | SoundEvent::SpellCast { .. } | SoundEvent::SpellGo { .. } | SoundEvent::SpellImpact { .. }))
            .cloned()
            .collect()
    }

    fn melee_du_joueur_2(e: &SoundEvent) -> bool {
        matches!(e, SoundEvent::Melee { joueur: false, .. })
    }

    /// Decision 19 : le joueur 2 entend ses coups et ses sorts quand la session 1 ne les recoit pas.
    #[test]
    fn tsk991_19_les_sons_de_combat_du_joueur_2_sont_emis() {
        let mut app = app_sons(true);
        app.update();
        recevoir(&mut app, coup(2, 0xF1), false);
        recevoir(&mut app, CombatEvent::SpellStart { caster_guid: 2, spell_id: 133, cast_time: 2500, cast_count: 1, targets: Default::default() }, false);
        app.update();
        let sons = sons_de_l_image(&app);
        assert_eq!(sons.len(), 2, "{sons:?}");
        assert!(matches!(sons[0], SoundEvent::Melee { joueur: false, coup_porte: true, .. }));
        assert!(matches!(sons[1], SoundEvent::SpellCast { spell_id: 133 }));
        assert!(app.world().resource::<crate::ecran_partage::DonneesJoueur2>().sons_de_combat.is_empty(), "file videe");
        // Hors ecran partage : rien, la file est videe quand meme.
        let mut seul = app_sons(false);
        seul.update();
        recevoir(&mut seul, coup(2, 0xF1), false);
        seul.update();
        assert!(sons_de_l_image(&seul).is_empty());
        assert!(seul.world().resource::<crate::ecran_partage::DonneesJoueur2>().sons_de_combat.is_empty());
    }

    /// Decision 19 : pas de doublon. La session 1 voit le joueur 2 (elle joue deja ses sons) ; la session 1
    /// a recu le meme evenement ; le joueur 1 a deja emis le meme son dans l'image (les deux frappent la
    /// meme creature) ; deux coups identiques du joueur 2 dans l'image.
    #[test]
    fn tsk991_19_les_sons_de_combat_du_joueur_2_sont_dedoublonnes() {
        // Session 1 voyant le joueur 2.
        let mut app = app_sons(true);
        app.world_mut().resource_mut::<crate::sessions::Possession>().0.insert(2, 0b11);
        app.update();
        recevoir(&mut app, coup(2, 0xF1), false);
        app.update();
        assert!(sons_de_l_image(&app).is_empty());
        // Le meme evenement recu par la session 1 dans l'image (journal note avant le combat du joueur 1).
        let mut app = app_sons(true);
        app.update();
        recevoir(&mut app, coup(2, 0xF1), true);
        app.update();
        assert!(!sons_de_l_image(&app).iter().any(melee_du_joueur_2), "pas de son du joueur 2");
        // Recu par la session 1 une image plus tot : toujours masque (fenetre d'une demi-seconde).
        let mut app = app_sons(true);
        app.update();
        app.world_mut().resource_mut::<crate::net_entities::PendingCombatEvents>().0.push_back(coup(2, 0xF1));
        app.update();
        app.world_mut().resource_mut::<crate::net_entities::PendingCombatEvents>().0.clear();
        recevoir(&mut app, coup(2, 0xF1), false);
        app.update();
        assert!(sons_de_l_image(&app).is_empty());
        // Le joueur 1 frappe la meme creature dans la meme image : un seul son de coup.
        let mut app = app_sons(true);
        app.update();
        app.world_mut().resource_mut::<CoupDuJoueur1>().0 = true;
        recevoir(&mut app, coup(2, 0xF1), false);
        recevoir(&mut app, coup(2, 0xF2), false);
        app.update();
        let sons = sons_de_l_image(&app);
        assert_eq!(sons.len(), 1, "le coup du joueur 1 seul : {sons:?}");
        // Sans coup du joueur 1 : deux coups identiques du joueur 2 dans l'image, un seul son.
        let mut app = app_sons(true);
        app.update();
        recevoir(&mut app, coup(2, 0xF1), false);
        recevoir(&mut app, coup(0xF3, 2), false);
        app.update();
        let sons = sons_de_l_image(&app);
        assert!(sons.len() == 1 && melee_du_joueur_2(&sons[0]), "{sons:?}");
    }

    /// Decision 19 : les `PlaySound` de la VM 2 (clic de sa barre...) sont joues une fois par image, sans
    /// les commandes de musique ; la file de la VM 2 est videe.
    #[test]
    fn tsk991_19_les_sons_de_l_interface_2_une_fois_par_image() {
        let lua = crate::gui_bridge::LuaRuntime::default();
        {
            let engine = lua.0.read().unwrap();
            let mut st = engine.state.write();
            st.pending_played_sounds.extend(["igMainMenuOptionCheckBoxOn".to_string(), "igMainMenuOptionCheckBoxOn".into(), "MUSIC_STOP".into(), "igSpellBookOpen".into()]);
        }
        let mut w = World::new();
        w.init_resource::<Messages<SoundEvent>>();
        w.insert_resource(lua.clone());
        // Le joueur 1 a deja joue le livre de sorts dans l'image.
        w.resource_mut::<Messages<SoundEvent>>().write(SoundEvent::Nom { nom: "igSpellBookOpen".into() });
        w.run_system_cached(sons_de_l_interface_2_system).unwrap();
        let noms: Vec<String> = w
            .resource::<Messages<SoundEvent>>()
            .iter_current_update_messages()
            .filter_map(|e| if let SoundEvent::Nom { nom } = e { Some(nom.clone()) } else { None })
            .collect();
        assert_eq!(noms, vec!["igSpellBookOpen".to_string(), "igMainMenuOptionCheckBoxOn".to_string()]);
        assert!(lua.0.read().unwrap().state.read().pending_played_sounds.is_empty(), "file de la VM 2 videe");
    }
}
