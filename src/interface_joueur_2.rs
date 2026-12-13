//! TSK-991 etapes 7 et 8 -- l'interface FrameXML du joueur 2 a l'ecran et a la manette (conception
//! `docs/audits/TSK-991/2026-11-30-conception/CONCEPTION.md` § 2.3, § 2.5, § 2.6, § 3).
//!
//! Etape 7 : l'arene de la VM 2 reduite (`GuiState` du contexte 2, etapes 5 et 6) est dessinee dans
//! la moitie droite par une camera d'interface propre (`CameraInterfaceJoueur2`, couche
//! `COUCHE_INTERFACE_2`) et par la copie du rendu de `quest3d-gui` du crate `quest3d-multi`
//! (`interface::rendu`), sur des entites `WidgetDuJoueur2` que le rendu du joueur 1 ne voit pas
//! (`quest3d-gui` inchange, decision 5). Le rendu, l'ecran virtuel de la moitie et les entrees de
//! l'interface tournent dans la pile du joueur 2 (`pile_joueur_2.rs`), sous son contexte. Le HUD
//! natif (etape 2) se cache quand l'interface est dessinee, et reste le repli sinon (VM 2 en echec).
//!
//! Etape 8 : la manette du joueur 2 sur son interface. Croix (1 a 4, 7 a 10 gachette gauche tenue),
//! RB (5) et RT (6) = `UseAction` de sa VM ; B = cible suivante (gachette gauche + B : precedente),
//! triee par distance dans le cone de sa camera ; clic du stick droit = curseur virtuel borne a sa
//! moitie (stick droit le deplace, A clic gauche, B clic droit) ; Start = son menu du jeu (natif,
//! dans sa vue : reprendre, curseur, quitter la partie a deux). Les actions que sa VM demande
//! (`UseAction`, clic sur un bouton de barre) partent par sa session (`execute_action_slot` sous son
//! contexte : sa cible, son grimoire, sa connexion).
//!
//! Rien de ce module n'existe a un joueur : `ajouter` n'est appele que si l'ecran partage est demande
//! au lancement (`ecran_partage::EcranPartagePlugin`), et ses systemes attendent la vue du joueur 2.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use quest3d_lua::mlua::prelude::*;
use quest3d_multi::entrees::{cible_suivante, ecart_a_la_camera, emplacements_du_masque, Candidat, DEMI_CONE_DU_CYCLE, PORTEE_DU_CYCLE};
use quest3d_multi::interface::joueur_2::{
    camera_d_interface_2, ecran_de_la_vue_2, entrees_de_l_interface_2, pile_voulue, point_vers_scene, zone_de_la_moitie_droite, CameraInterfaceJoueur2,
    ChoixDuMenu2, CurseurDuJoueur2, InterfaceJoueur2, MenuDuJoueur2, MenuFrameXmlDuJoueur2, TouchesDuMenu, CHOIX_DU_MENU_2,
};
use quest3d_multi::interface::rendu::{retirer_l_interface_2, EntreesInterface2, WidgetDuJoueur2, COUCHE_INTERFACE_2};

use crate::ecran_partage::{CameraJoueur2, EcranPartage, EntreesJoueur2, EtatJoueur2, HudJoueur2, VueCouranteDuJoueur2, VueJoueur2};
use crate::gui_bridge::LuaRuntime;
use crate::hud_joueur_2::PieceDuHud;
use crate::sessions::{AvatarSecondaire, Sessions};

/// Le curseur virtuel du joueur 2 dessine dans sa moitie.
#[derive(Component)]
pub struct CurseurVisibleDuJoueur2;

/// La racine du menu du jeu du joueur 2.
#[derive(Component)]
pub struct MenuVisibleDuJoueur2;

/// Une ligne du menu du joueur 2 (indice dans `CHOIX_DU_MENU_2`).
#[derive(Component)]
pub struct LigneDuMenu2(pub usize);

/// Monte la camera d'interface 2, le curseur virtuel et le menu du joueur 2 des que sa vue existe.
pub fn monter_l_interface_2_system(
    mut commands: Commands,
    cameras_2: Query<Entity, With<CameraJoueur2>>,
    deja: Query<(), With<CameraInterfaceJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:monter_l_interface_2");
    let Some(camera_3d) = cameras_2.iter().next() else { return };
    if !deja.is_empty() {
        return;
    }
    commands.spawn(camera_d_interface_2());
    commands.spawn((
        Sprite::from_color(Color::srgb(1.0, 0.85, 0.2), Vec2::splat(12.0)),
        Transform::from_xyz(0.0, 0.0, 900.0).with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_4)),
        Visibility::Hidden,
        bevy::camera::visibility::RenderLayers::layer(COUCHE_INTERFACE_2),
        CurseurVisibleDuJoueur2,
        Name::new("curseur joueur 2"),
    ));
    // Le menu va dans la vue 3D du joueur 2 (comme son HUD natif) : il reste joignable si son
    // interface FrameXML n'est pas la (repli).
    commands
        .spawn((
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
            UiTargetCamera(camera_3d),
            GlobalZIndex(20),
            Visibility::Hidden,
            MenuVisibleDuJoueur2,
            Name::new("menu joueur 2"),
        ))
        .with_children(|racine| {
            racine
                .spawn((
                    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(8.0), padding: UiRect::all(Val::Px(18.0)), ..default() },
                    BackgroundColor(Color::srgba(0.02, 0.02, 0.05, 0.85)),
                    BorderColor::all(Color::srgb(0.6, 0.5, 0.3)),
                ))
                .with_children(|menu| {
                    menu.spawn((Text::new("Menu du joueur 2"), TextFont::from_font_size(20.0), TextColor(Color::srgb(1.0, 0.82, 0.0))));
                    for (i, choix) in CHOIX_DU_MENU_2.iter().enumerate() {
                        menu.spawn((Text::new(choix.libelle()), TextFont::from_font_size(17.0), TextColor(Color::WHITE), LigneDuMenu2(i)));
                    }
                    menu.spawn((Text::new("Croix : choisir    A : valider    B / Start : fermer"), TextFont::from_font_size(12.0), TextColor(Color::srgb(0.7, 0.7, 0.7))));
                });
        });
    info!("[ecran partage] camera d'interface du joueur 2 montee (moitie droite, couche {COUCHE_INTERFACE_2})");
}

/// Fin de l'ecran partage (plus de vue 2) : interface, curseur et menu du joueur 2 retires. Le
/// `GuiState` du contexte 2 est marque a redessiner (au prochain montage, tout revient).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy, un parametre par ressource ou requete
pub fn demonter_l_interface_2_system(
    mut commands: Commands,
    cameras_2: Query<(), With<CameraJoueur2>>,
    cameras_i: Query<Entity, With<CameraInterfaceJoueur2>>,
    widgets: Query<Entity, With<WidgetDuJoueur2>>,
    autres: Query<Entity, Or<(With<CurseurVisibleDuJoueur2>, With<MenuVisibleDuJoueur2>)>>,
    mut curseur: ResMut<CurseurDuJoueur2>,
    mut menu: ResMut<MenuDuJoueur2>,
    mut entrees: ResMut<EntreesInterface2>,
    mut etat: ResMut<InterfaceJoueur2>,
    contextes: Option<ResMut<crate::contexte_joueur::Contextes>>,
    menu_xml: Option<ResMut<MenuFrameXmlDuJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:demonter_l_interface_2");
    if !cameras_2.is_empty() || (cameras_i.is_empty() && widgets.is_empty() && autres.is_empty()) {
        return;
    }
    for e in cameras_i.iter().chain(autres.iter()) {
        commands.entity(e).try_despawn();
    }
    let n = retirer_l_interface_2(&mut commands, &widgets);
    *curseur = CurseurDuJoueur2::default();
    *menu = MenuDuJoueur2::default();
    if let Some(mut m) = menu_xml {
        *m = MenuFrameXmlDuJoueur2::default();
    }
    *entrees = EntreesInterface2::default();
    *etat = InterfaceJoueur2::default();
    if let Some(c) = contextes.and_then(|c| c.into_inner().du_joueur_mut(1).map(|c| &mut c.gui)) {
        c.dirty = true;
    }
    info!("[ecran partage] interface du joueur 2 retiree ({n} entites)");
}

/// L'interface du joueur 2 est voulue (VM 2 chargee, pile du joueur 2 voulue, vue de jeu) et/ou
/// dessinee (au moins une entite).
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn etat_de_l_interface_2_system(
    ecran: Res<EcranPartage>,
    sessions: Res<Sessions>,
    contextes: Res<crate::contexte_joueur::Contextes>,
    vm: Res<crate::pile_joueur_2::VmJoueur2>,
    vue: Res<VueCouranteDuJoueur2>,
    widgets: Query<(), With<WidgetDuJoueur2>>,
    mut etat: ResMut<InterfaceJoueur2>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:etat_de_l_interface_2");
    let pile = pile_voulue(ecran.actif, sessions.guid_de(1).is_some(), contextes.a_le_joueur(1), vm.prete);
    let en_jeu = ecran.actif && vue.0 == Some(VueJoueur2::Jeu);
    let voulu = InterfaceJoueur2 { voulue: pile && en_jeu, dessinee: !widgets.is_empty(), vue_en_jeu: en_jeu };
    if *etat != voulu {
        if voulu.remplace_le_hud_natif() != etat.remplace_le_hud_natif() {
            info!(
                "[ecran partage] joueur 2 : {}",
                if voulu.remplace_le_hud_natif() { "interface FrameXML affichee, HUD natif cache" } else { "HUD natif (repli)" }
            );
        }
        *etat = voulu;
    }
}

/// Etape 7 : le HUD natif du joueur 2 se cache quand son interface FrameXML est affichee (l'ecran
/// d'attente, piece du meme HUD, reste gere par `vue_du_joueur_2_system`) et revient sinon.
pub fn hud_natif_du_joueur_2_system(
    etat: Res<InterfaceJoueur2>,
    racines: Query<&Children, With<HudJoueur2>>,
    pieces: Query<&PieceDuHud>,
    mut visibilites: Query<&mut Visibility>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:hud_natif_du_joueur_2");
    let cache = etat.remplace_le_hud_natif();
    for enfants in &racines {
        for e in enfants.iter() {
            let piece = pieces.get(e).ok();
            if piece == Some(&PieceDuHud::Attente) {
                continue;
            }
            // La cible a sa propre visibilite (cible ou non), posee par le HUD natif quand il tourne.
            if !cache && piece == Some(&PieceDuHud::Cible) {
                continue;
            }
            let Ok(mut v) = visibilites.get_mut(e) else { continue };
            let voulu = if cache { Visibility::Hidden } else { Visibility::Inherited };
            if *v != voulu {
                *v = voulu;
            }
        }
    }
}

/// Etape 8 : aiguille la manette du joueur 2 (apres `manette::lire_la_manette_system`) : son menu
/// (Start) prend toute la manette quand il est ouvert ; en mode curseur (clic du stick droit), le
/// stick droit deplace le curseur virtuel dans sa moitie et A / B en sont les clics (ni camera, ni
/// cible, ni retour pendant ce temps).
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn aiguiller_la_manette_du_joueur_2_system(
    reglages: Res<crate::manette::Manette>,
    time: Res<Time<Real>>,
    ecran: Option<Res<EcranPartage>>,
    mut entrees: ResMut<EntreesJoueur2>,
    mut menu: ResMut<MenuDuJoueur2>,
    mut curseur: ResMut<CurseurDuJoueur2>,
    mut interface: ResMut<EntreesInterface2>,
    mut sessions: ResMut<Sessions>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2: Query<(), With<CameraJoueur2>>,
    mut tenus_avant: Local<(bool, bool)>,
    (etat_interface, menu_xml): (Option<Res<InterfaceJoueur2>>, Option<ResMut<MenuFrameXmlDuJoueur2>>),
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:aiguiller_la_manette_du_joueur_2");
    // Fronts des boutons du curseur effaces a chaque image (comme `InputPlugin` pour la souris).
    interface.boutons.clear();
    let mut tenus = (entrees.a_tenu, entrees.b_tenu);
    let avant = std::mem::replace(&mut *tenus_avant, tenus);
    let vue = ecran.is_some_and(|e| e.actif) && !cameras_2.is_empty();
    let en_jeu = sessions.guid_de(1).is_some();
    if !vue || !en_jeu {
        if curseur.actif {
            curseur.actif = false;
        }
        if menu.ouvert {
            menu.ouvert = false;
        }
        interface.boutons.release_all();
        return;
    }
    let Ok(window) = windows.single() else { return };
    let zone = zone_de_la_moitie_droite(window);
    // TSK-991 decision 21 : interface FrameXML affichee, Start ouvre son `GameMenuFrame` (a la place du
    // menu natif, qui reste le repli sans VM 2) ; B le ferme ; le curseur virtuel s'active a
    // l'ouverture pour naviguer (stick droit, A) et se retire a la fermeture ; l'avatar s'arrete.
    if let (true, Some(mut xml)) = (etat_interface.is_some_and(|i| i.remplace_le_hud_natif()), menu_xml) {
        if menu.ouvert {
            menu.ouvert = false;
        }
        let pris = xml.appuyer(entrees.menu, entrees.retour);
        if let Some(voulu) = xml.curseur_voulu(curseur.actif) {
            if voulu != curseur.actif {
                curseur.basculer(zone);
                info!("[ecran partage] joueur 2 : curseur {} par le menu du jeu", if curseur.actif { "active" } else { "retire" });
            }
        }
        if pris {
            // B ferme le menu, ce n'est pas un clic droit ; le reste de la manette ne joue pas.
            tenus.1 = false;
            *entrees = EntreesJoueur2 { stick_droit: entrees.stick_droit, a_tenu: entrees.a_tenu, bascule_curseur: entrees.bascule_curseur, ..Default::default() };
        }
    } else {
    // Le menu.
    let etait_ouvert = menu.ouvert;
    let choix = menu.appuyer(TouchesDuMenu { start: entrees.menu, haut: entrees.croix_haut, bas: entrees.croix_bas, valider: entrees.saut, fermer: entrees.retour });
    if etait_ouvert || menu.ouvert {
        // Le menu prend la manette a cette image : l'avatar s'arrete, rien d'autre ne part.
        *entrees = EntreesJoueur2::default();
        interface.boutons.release_all();
    }
    match choix {
        Some(ChoixDuMenu2::Curseur) => curseur.basculer(zone),
        Some(ChoixDuMenu2::Quitter) => {
            crate::familles_joueur_2::quitter_la_partie_a_deux(&mut sessions, "menu natif");
            return;
        }
        Some(ChoixDuMenu2::Reprendre) | None => {}
    }
    if menu.ouvert || etait_ouvert {
        return;
    }
    }
    // Le curseur virtuel.
    if entrees.bascule_curseur {
        curseur.basculer(zone);
        info!("[ecran partage] joueur 2 : mode {}", if curseur.actif { "curseur" } else { "jeu" });
    }
    if !curseur.actif {
        interface.boutons.release_all();
        return;
    }
    curseur.deplacer(entrees.stick_droit, reglages.vitesse_curseur, time.delta_secs(), zone);
    // Un bouton deja tenu avant le mode curseur (ou a la fermeture du menu) ne clique pas : seul un
    // nouvel appui compte.
    for (tenu, avant, bouton) in [(tenus.0, avant.0, MouseButton::Left), (tenus.1, avant.1, MouseButton::Right)] {
        if tenu && !avant {
            interface.boutons.press(bouton);
        } else if !tenu && interface.boutons.pressed(bouton) {
            interface.boutons.release(bouton);
        }
    }
    entrees.stick_droit = Vec2::ZERO;
    entrees.saut = false;
    entrees.retour = false;
    entrees.cible = 0;
}

/// Le curseur virtuel dessine a sa position, dans la vue d'interface du joueur 2.
pub fn curseur_visible_du_joueur_2_system(
    curseur: Res<CurseurDuJoueur2>,
    etat: Res<InterfaceJoueur2>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut sprites: Query<(&mut Transform, &mut Visibility), With<CurseurVisibleDuJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:curseur_visible_du_joueur_2");
    let Ok(window) = windows.single() else { return };
    let zone = zone_de_la_moitie_droite(window);
    let point = curseur.point_d_interface(zone).filter(|_| etat.voulue);
    for (mut t, mut v) in &mut sprites {
        let voulu = if point.is_some() { Visibility::Visible } else { Visibility::Hidden };
        if *v != voulu {
            *v = voulu;
        }
        if let Some(p) = point {
            let scene = point_vers_scene(p, ecran_de_la_vue_2(zone.taille));
            if t.translation.truncate() != scene {
                t.translation.x = scene.x;
                t.translation.y = scene.y;
            }
        }
    }
}

/// Le menu du joueur 2 affiche s'il est ouvert, la ligne choisie en jaune.
pub fn menu_visible_du_joueur_2_system(
    menu: Res<MenuDuJoueur2>,
    mut racines: Query<&mut Visibility, With<MenuVisibleDuJoueur2>>,
    mut lignes: Query<(&LigneDuMenu2, &mut TextColor)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:menu_visible_du_joueur_2");
    if !menu.is_changed() {
        return;
    }
    for mut v in &mut racines {
        let voulu = if menu.ouvert { Visibility::Visible } else { Visibility::Hidden };
        if *v != voulu {
            *v = voulu;
        }
    }
    for (ligne, mut couleur) in &mut lignes {
        let voulu = if ligne.0 == menu.choix { Color::srgb(1.0, 0.85, 0.2) } else { Color::WHITE };
        if couleur.0 != voulu {
            couleur.0 = voulu;
        }
    }
}

/// Etape 8 (conception § 2.5) : B (gachette gauche + B) donne au joueur 2 la cible suivante
/// (precedente) parmi les creatures vivantes dans la portee et le cone de sa camera, du plus proche au
/// plus loin ; elle va a son contexte (cadre de cible de sa VM, `UseAction`) et a sa session
/// (`SetSelection`).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy, un parametre par ressource ou requete
pub fn cible_du_joueur_2_system(
    entrees: Res<EntreesJoueur2>,
    sessions: Res<Sessions>,
    mut etat: ResMut<EtatJoueur2>,
    mut contextes: ResMut<crate::contexte_joueur::Contextes>,
    cameras: Query<&CameraJoueur2>,
    avatars: Query<&Transform, With<AvatarSecondaire>>,
    creatures: Query<(&crate::net_entities::RemoteEntity, &GlobalTransform, Option<&crate::net_entities::NameplateStats>), Without<AvatarSecondaire>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:cible_du_joueur_2");
    if entrees.cible == 0 {
        return;
    }
    let Some(guid_2) = sessions.guid_de(1) else { return };
    let (Some(avatar), Ok(camera)) = (avatars.iter().next(), cameras.single()) else { return };
    let candidats: Vec<Candidat> = creatures
        .iter()
        .filter(|(r, _, s)| r.guid != guid_2 && matches!(r.name_key, Some(crate::net_entities::NameKey::Creature(_))) && s.and_then(|s| s.health) != Some(0))
        .map(|(r, t, _)| Candidat { guid: r.guid, distance: t.translation().distance(avatar.translation), ecart: ecart_a_la_camera(camera.yaw, avatar.translation, t.translation()) })
        .collect();
    let actuelle = contextes.du_joueur(1).and_then(|c| c.cible.0).or(etat.cible);
    let Some(cible) = cible_suivante(&candidats, actuelle, entrees.cible, PORTEE_DU_CYCLE, DEMI_CONE_DU_CYCLE) else { return };
    etat.cible = Some(cible);
    if let Some(c) = contextes.du_joueur_mut(1) {
        c.cible.0 = Some(cible);
    }
    if let Some(session) = sessions.secondaires.iter().find(|s| s.indice == 1) {
        if let Some(h) = session.handle.lock().ok().as_ref().and_then(|h| h.as_ref()) {
            let _ = h.commands_tx.send(quest3d_net::world::WorldCommand::SetSelection(cible));
        }
    }
    info!("[ecran partage] joueur 2 : cible 0x{cible:X} ({} candidate(s))", candidats.len());
}

// ---------------------------------------------------------------------------------------------
// Systemes de la pile du joueur 2 (contexte du joueur 2 en place : `GuiState`, `LuaRuntime`,
// cible, grimoire, connexion sont les siens).
// ---------------------------------------------------------------------------------------------

/// Dans la pile : le curseur virtuel sur l'interface du joueur 2 (survol, appui, clic, glisser) ;
/// les evenements vont a sa VM, comme le pont du joueur 1 (`gui_bridge::bridge_gui_input_system`)
/// les envoie a la sienne.
pub fn entrees_de_l_interface_2_system(
    windows: Query<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
    curseur: Option<Res<CurseurDuJoueur2>>,
    mut entrees: ResMut<EntreesInterface2>,
    mut state: ResMut<quest3d_gui::GuiState>,
    lua: Res<LuaRuntime>,
    mut file: MessageWriter<quest3d_gui::input::GuiInputEvent>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:entrees_de_l_interface_2");
    let Ok(window) = windows.single() else { return };
    let point = curseur.and_then(|c| c.point_d_interface(zone_de_la_moitie_droite(window)));
    let evenements = entrees_de_l_interface_2(&mut state, &mut entrees, point, time.elapsed_secs());
    if evenements.is_empty() {
        return;
    }
    // TSK-991 decision 22 : comme chez le joueur 1, les synchronisations de sa pile lisent aussi ces
    // evenements (clic sur le sac a dos ou la croix d'un sac : `sync_lua_bags_system`) ; la file est
    // celle de son contexte, jamais celle du joueur 1.
    file.write_batch(evenements.iter().cloned());
    let Ok(engine) = lua.0.read() else { return };
    for ev in evenements {
        // TSK-1420 (comme le pont du joueur 1) : le bouton du clic, lu par `IsModifiedClick`.
        if let Some(b) = ev.button.as_deref() {
            let _ = engine.lua.globals().set("__QUEST3D_BOUTON__", b);
        }
        let inline = state.arena.nodes.get(ev.widget).and_then(|n| n.scripts.get(ev.script)).map(|s| s.as_str());
        let args = match ev.button.as_deref().and_then(|b| engine.lua.create_string(b).ok()) {
            Some(b) => LuaMultiValue::from_vec(vec![LuaValue::String(b)]),
            None => LuaMultiValue::new(),
        };
        if let Err(e) = engine.fire_frame_script_with_args(&ev.widget_name, ev.script, args, inline) {
            warn!("[vm2] {} sur '{}' : {e:?}", ev.script, ev.widget_name);
        }
        let _ = engine.lua.globals().set("__QUEST3D_BOUTON__", LuaValue::Nil);
    }
}

/// Dans la pile : les boutons de barre de la manette du joueur 2 deviennent des `UseAction` de sa VM.
pub fn boutons_du_joueur_2_system(entrees: Option<Res<EntreesJoueur2>>, lua: Res<LuaRuntime>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:boutons_du_joueur_2");
    let Some(entrees) = entrees else { return };
    if entrees.emplacements == 0 {
        return;
    }
    let Ok(engine) = lua.0.read() else { return };
    for n in emplacements_du_masque(entrees.emplacements) {
        match engine.lua.load(format!("return UseAction({n})")).eval::<Option<bool>>() {
            Ok(Some(true)) => {}
            Ok(_) => debug!("[vm2] UseAction({n}) : emplacement vide"),
            Err(e) => warn!("[vm2] UseAction({n}) : {e}"),
        }
    }
}

/// Dans la pile : les actions demandees par la VM du joueur 2 (`UseAction` de sa manette ou d'un clic
/// sur sa barre) partent comme celles du joueur 1 (`spell_ui::spell_input_system`), avec ses
/// ressources : sa cible, son statut, sa connexion (session 2), son grimoire, ses recharges, son
/// incantation, ses auras. Rien de ce qui deplacerait l'avatar du joueur 1 (ruee, visee au sol) ni
/// son combat (attaque automatique, journal) n'est passe.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn actions_du_joueur_2_system(
    lua: Res<LuaRuntime>,
    grimoire: Res<crate::spell_ui::Spellbook>,
    cible: Res<crate::combat_target::CurrentTarget>,
    statut: Res<crate::net_shared::WorldStatusRes>,
    connexion: Res<crate::net_shared::WorldConnection>,
    noms: Option<Res<crate::net_entities::NameCache>>,
    mut incantation: ResMut<crate::spell_mechanics::PlayerCastingState>,
    mut recharges: ResMut<crate::spell_mechanics::SpellCooldowns>,
    mut auras: ResMut<crate::auras::PlayerAuras>,
    (avatars, mut donnees): (Query<&Transform, With<AvatarSecondaire>>, Option<ResMut<crate::ecran_partage::DonneesJoueur2>>),
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:actions_du_joueur_2");
    let Ok(engine) = lua.0.read() else { return };
    let demandes: Vec<u32> = std::mem::take(&mut engine.state.write().pending_actions);
    // TSK-991 etape 9 : la position de l'avatar 2, pour le depart de son incantation (interruption au
    // mouvement). Une copie : ce que le lancement ferait a l'avatar (transfert) ne le deplace pas, la
    // marche du joueur 2 reste au stick.
    let avatar = avatars.iter().next().copied();
    for slot in demandes {
        let i = slot.saturating_sub(1) as usize;
        let Some(action) = grimoire.bars.first().and_then(|b| b.slots.get(i).copied().flatten()) else { continue };
        recharges.trigger_flash(0, i);
        let mut copie = avatar;
        let avant = (incantation.is_casting, incantation.spell_id, incantation.elapsed);
        crate::spell_ui::execute_action_slot(
            action,
            &cible,
            &statut,
            &connexion,
            None,
            None,
            noms.as_deref(),
            None,
            copie.as_mut(),
            None,
            Some(&mut *incantation),
            None,
            None,
            None,
            Some(&mut *recharges),
            None,
            Some(&mut *auras),
        );
        // Sans avatar 2 dans la scene (passage d'une carte a l'autre), le depart sera pose a son retour.
        let lancee = incantation.is_casting && avant != (incantation.is_casting, incantation.spell_id, incantation.elapsed);
        if lancee && avatar.is_none() {
            if let Some(d) = donnees.as_deref_mut() {
                d.depart_a_poser = true;
            }
        }
    }
}

/// Branche l'interface du joueur 2 (appele seulement si l'ecran partage est demande au lancement).
pub fn ajouter(app: &mut App) {
    use quest3d_multi::interface::joueur_2::poser_la_camera_d_interface_2_system;
    app.init_resource::<InterfaceJoueur2>()
        .init_resource::<CurseurDuJoueur2>()
        .init_resource::<MenuDuJoueur2>()
        .init_resource::<MenuFrameXmlDuJoueur2>()
        .init_resource::<EntreesInterface2>()
        .init_resource::<quest3d_gui::GuiTextureCache>()
        .add_systems(PreUpdate, aiguiller_la_manette_du_joueur_2_system.after(crate::manette::lire_la_manette_system))
        .add_systems(
            Update,
            (
                monter_l_interface_2_system.after(crate::ecran_partage::monter_la_camera_2_system),
                (etat_de_l_interface_2_system, poser_la_camera_d_interface_2_system, curseur_visible_du_joueur_2_system, menu_visible_du_joueur_2_system)
                    .chain()
                    .after(crate::ecran_partage::vue_du_joueur_2_system),
                hud_natif_du_joueur_2_system.after(crate::hud_joueur_2::hud_joueur_2_system).after(etat_de_l_interface_2_system),
                cible_du_joueur_2_system,
                // TSK-991 decision 22 : Y interagit (butin, objet, PNJ) par sa session.
                crate::familles_joueur_2::interaction_du_joueur_2_system,
            )
                .run_if(in_state(crate::AppState::InGame)),
        )
        // Hors `InGame` aussi, apres le demontage de la vue 2.
        .add_systems(Update, demonter_l_interface_2_system.after(crate::ecran_partage::demonter_l_ecran_partage_system));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSecondaire, StatutDeSession};

    const L: f32 = 1920.0;
    const H: f32 = 1080.0;

    fn session_en_jeu() -> Sessions {
        let mut s = Sessions::default();
        s.secondaires.push(SessionSecondaire::nouvelle(1, "deux".into(), None, StatutDeSession::EnJeu { guid: 2 }, None));
        s
    }

    /// Une `App` sans rendu : fenetre 1920x1080, vue 2 montee, session 2 en jeu, aiguillage de la manette.
    fn app_manette(ecran_partage: bool) -> App {
        let mut app = App::new();
        app.init_resource::<crate::manette::Manette>()
            .init_resource::<Time<Real>>()
            .insert_resource(EcranPartage { actif: ecran_partage })
            .init_resource::<EntreesJoueur2>()
            .init_resource::<MenuDuJoueur2>()
            .init_resource::<CurseurDuJoueur2>()
            .init_resource::<EntreesInterface2>()
            .insert_resource(session_en_jeu())
            .add_systems(Update, aiguiller_la_manette_du_joueur_2_system);
        let mut w = Window::default();
        w.resolution.set(L, H);
        w.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn((w, PrimaryWindow));
        app.world_mut().spawn(CameraJoueur2::default());
        app
    }

    fn image(app: &mut App, f: impl FnOnce(&mut EntreesJoueur2)) -> EntreesJoueur2 {
        let mut e = EntreesJoueur2::default();
        f(&mut e);
        app.insert_resource(e);
        app.update();
        *app.world().resource::<EntreesJoueur2>()
    }

    /// TSK-991 etape 8 : Start ouvre le menu du joueur 2, qui prend la manette (rien ne part : ni
    /// emplacement, ni deplacement) ; « Curseur » active le curseur virtuel au centre de sa moitie ; en
    /// mode curseur, le stick droit le deplace (plus la camera), A en est le clic gauche (un appui
    /// tenu d'avant ne clique pas), B ne cible pas ; « Quitter » ferme la session 2.
    #[test]
    fn tsk991_8_menu_et_curseur_virtuel_a_la_manette() {
        let mut app = app_manette(true);
        // Un emplacement hors menu passe tel quel.
        assert_eq!(image(&mut app, |e| e.emplacements = 0b1).emplacements, 0b1);
        // Start : le menu s'ouvre et prend la manette.
        let e = image(&mut app, |e| {
            e.menu = true;
            e.emplacements = 0b11;
            e.stick_gauche = Vec2::Y;
        });
        assert!(app.world().resource::<MenuDuJoueur2>().ouvert);
        assert_eq!((e.emplacements, e.stick_gauche), (0, Vec2::ZERO), "le menu ouvert ne laisse rien partir");
        // Croix bas, puis A : « Curseur ».
        image(&mut app, |e| e.croix_bas = true);
        image(&mut app, |e| {
            e.saut = true;
            e.a_tenu = true;
        });
        assert!(!app.world().resource::<MenuDuJoueur2>().ouvert);
        let c = *app.world().resource::<CurseurDuJoueur2>();
        assert!(c.actif);
        assert_eq!(c.position, Some(Vec2::new(1440.0, 540.0)), "centre de la moitie droite");
        // A encore tenu depuis la validation : pas de clic.
        image(&mut app, |e| e.a_tenu = true);
        assert!(!app.world().resource::<EntreesInterface2>().boutons.pressed(MouseButton::Left));
        image(&mut app, |_| {});
        // Nouvel appui sur A : clic gauche ; B : ni cible ni retour ; stick droit : le curseur, pas la camera.
        // Deux pas d'horloge : le premier ne donne pas de delta.
        for _ in 0..2 {
            app.world_mut().resource_mut::<Time<Real>>().update_with_duration(std::time::Duration::from_millis(100));
        }
        let e = image(&mut app, |e| {
            e.a_tenu = true;
            e.saut = true;
            e.cible = 1;
            e.retour = true;
            e.stick_droit = Vec2::new(-1.0, 0.0);
        });
        assert!(app.world().resource::<EntreesInterface2>().boutons.just_pressed(MouseButton::Left));
        assert_eq!((e.cible, e.retour, e.saut, e.stick_droit), (0, false, false, Vec2::ZERO));
        let x = app.world().resource::<CurseurDuJoueur2>().position.unwrap().x;
        assert!((960.0..1440.0).contains(&x), "deplace vers la gauche, sans quitter la moitie droite : {x}");
        image(&mut app, |_| {});
        assert!(!app.world().resource::<EntreesInterface2>().boutons.pressed(MouseButton::Left), "A relache");
        // Clic du stick droit : retour au jeu (la camera reprend le stick, B cible).
        let e = image(&mut app, |e| {
            e.bascule_curseur = true;
            e.cible = 1;
        });
        assert!(!app.world().resource::<CurseurDuJoueur2>().actif);
        assert_eq!(e.cible, 1);
        // Menu, bas, bas, A : « Quitter » ferme la session 2.
        image(&mut app, |e| e.menu = true);
        image(&mut app, |e| e.croix_bas = true);
        image(&mut app, |e| e.croix_bas = true);
        image(&mut app, |e| e.saut = true);
        assert!(app.world().resource::<Sessions>().secondaires.is_empty(), "le joueur 2 a quitte");
    }

    /// TSK-991 etape 8 : sans ecran partage (ou sans session 2 en jeu), l'aiguillage ne touche a rien.
    #[test]
    fn tsk991_8_a_un_joueur_l_aiguillage_ne_fait_rien() {
        let mut app = app_manette(false);
        let e = image(&mut app, |e| {
            e.menu = true;
            e.bascule_curseur = true;
            e.emplacements = 0b101;
        });
        assert_eq!(e.emplacements, 0b101);
        assert!(!app.world().resource::<MenuDuJoueur2>().ouvert);
        assert!(!app.world().resource::<CurseurDuJoueur2>().actif);
        // Session 2 en erreur : Start reste a la reconnexion (sessions.rs), pas au menu.
        let mut app = app_manette(true);
        app.world_mut().resource_mut::<Sessions>().secondaires[0].statut = StatutDeSession::Echec("x".into());
        let e = image(&mut app, |e| {
            e.menu = true;
            e.retour = true;
        });
        assert!(e.menu && e.retour);
        assert!(!app.world().resource::<MenuDuJoueur2>().ouvert);
    }

    /// TSK-991 etape 8 (conception § 2.5) : B donne au joueur 2 la creature la plus proche devant sa
    /// camera, puis la suivante, en ignorant celles derriere lui, les mortes et les joueurs ; la cible
    /// va a son contexte et part par sa session (`SetSelection`).
    #[test]
    fn tsk991_8_le_cycle_de_cible_du_joueur_2() {
        use crate::net_entities::{NameKey, NameplateStats, RemoteEntity};
        let mut app = App::new();
        let mut contextes = crate::contexte_joueur::Contextes::default();
        contextes.ajouter(1, crate::contexte_joueur::ContexteJoueur::neuf(LuaRuntime::default()));
        app.insert_resource(session_en_jeu())
            .init_resource::<EntreesJoueur2>()
            .init_resource::<EtatJoueur2>()
            .insert_resource(contextes)
            .add_systems(Update, cible_du_joueur_2_system);
        let (tx, rx) = std::sync::mpsc::channel();
        let (_tx_ev, rx_ev) = std::sync::mpsc::channel();
        *app.world_mut().resource_mut::<Sessions>().secondaires[0].handle.get_mut().unwrap() = Some(quest3d_net::world::WorldHandle { events_rx: rx_ev, commands_tx: tx });
        app.world_mut().spawn(CameraJoueur2 { yaw: 0.0, ..Default::default() });
        app.world_mut().spawn((Transform::default(), AvatarSecondaire));
        let creature = |guid: u64, z: f32| (RemoteEntity { guid, base_color: Color::WHITE, name_key: Some(NameKey::Creature(1)) }, GlobalTransform::from_translation(Vec3::new(0.0, 0.0, z)));
        app.world_mut().spawn(creature(0xA, -5.0));
        app.world_mut().spawn(creature(0xB, -10.0));
        app.world_mut().spawn(creature(0xC, 5.0)); // derriere la camera
        let morte = app.world_mut().spawn(creature(0xD, -3.0)).id();
        app.world_mut().entity_mut(morte).insert(NameplateStats { health: Some(0), ..Default::default() });
        app.world_mut().spawn((RemoteEntity { guid: 0xE, base_color: Color::WHITE, name_key: Some(NameKey::Player(0xE)) }, GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -1.0))));
        let mut cibles = Vec::new();
        for sens in [1, 1, 1, -1] {
            app.world_mut().resource_mut::<EntreesJoueur2>().cible = sens;
            app.update();
            cibles.push(app.world().resource::<crate::contexte_joueur::Contextes>().du_joueur(1).unwrap().cible.0);
        }
        assert_eq!(cibles, [Some(0xA), Some(0xB), Some(0xA), Some(0xB)]);
        assert_eq!(app.world().resource::<EtatJoueur2>().cible, Some(0xB));
        let envoyees: Vec<u64> = rx.try_iter().filter_map(|c| if let quest3d_net::world::WorldCommand::SetSelection(g) = c { Some(g) } else { None }).collect();
        assert_eq!(envoyees, [0xA, 0xB, 0xA, 0xB], "par la session 2");
        // Sans appui : rien.
        app.world_mut().resource_mut::<EntreesJoueur2>().cible = 0;
        app.update();
        assert!(rx.try_recv().is_err());
    }

    /// TSK-991 etape 8 : les emplacements de la manette du joueur 2 sont ceux de la manette du joueur 1
    /// (`manette::actions_de`) : memes boutons, memes cases.
    #[test]
    fn tsk991_8_les_emplacements_du_joueur_2_sont_ceux_du_joueur_1() {
        use bevy::input::gamepad::GamepadButton;
        use crate::keybindings::Action;
        let barre = [Action::ActionBar1, Action::ActionBar2, Action::ActionBar3, Action::ActionBar4, Action::ActionBar5, Action::ActionBar6, Action::ActionBar7, Action::ActionBar8, Action::ActionBar9, Action::ActionBar10];
        for modificateur in [false, true] {
            for b in quest3d_multi::entrees::BOUTONS_DE_BARRE {
                let actions = crate::manette::actions_de(Vec2::ZERO, 0.2, |x| x == b || (modificateur && x == GamepadButton::LeftTrigger2), false);
                let joueur_1: Vec<u32> = barre.iter().enumerate().filter(|(_, a)| actions.contains(a)).map(|(i, _)| i as u32 + 1).collect();
                let joueur_2 = quest3d_multi::entrees::emplacement_du_bouton(b, modificateur);
                assert_eq!(joueur_1, joueur_2.into_iter().collect::<Vec<_>>(), "{b:?} gachette {modificateur}");
            }
        }
    }

    /// TSK-991 etape 7 : le HUD natif se cache quand l'interface FrameXML est affichee (sauf l'ecran
    /// d'attente), et revient en repli.
    #[test]
    fn tsk991_7_le_hud_natif_cede_la_place_puis_revient() {
        let mut app = App::new();
        app.init_resource::<InterfaceJoueur2>().add_systems(Update, hud_natif_du_joueur_2_system);
        let camera = app.world_mut().spawn_empty().id();
        let racine = {
            let mut commands = app.world_mut().commands();
            crate::hud_joueur_2::monter_le_hud(&mut commands, camera)
        };
        app.world_mut().flush();
        let enfants: Vec<Entity> = app.world().get::<Children>(racine).unwrap().iter().collect();
        let visibilites = |app: &App| enfants.iter().map(|e| (app.world().get::<PieceDuHud>(*e).copied(), *app.world().get::<Visibility>(*e).unwrap())).collect::<Vec<_>>();
        app.update();
        let avant = visibilites(&app);
        app.insert_resource(InterfaceJoueur2 { voulue: true, dessinee: true, vue_en_jeu: true });
        app.update();
        for (piece, v) in visibilites(&app) {
            if piece == Some(PieceDuHud::Attente) {
                assert_eq!(v, Visibility::Hidden, "l'ecran d'attente garde sa propre visibilite (cache a son montage)");
            } else {
                assert_eq!(v, Visibility::Hidden, "{piece:?} cache");
            }
        }
        // Repli : tout revient comme avant (la cible garde la sienne, posee par le HUD natif).
        app.insert_resource(InterfaceJoueur2 { voulue: false, dessinee: true, vue_en_jeu: true });
        app.update();
        for ((piece, v), (_, v_avant)) in visibilites(&app).into_iter().zip(avant) {
            if piece == Some(PieceDuHud::Cible) || piece == Some(PieceDuHud::Attente) {
                continue;
            }
            assert_eq!(v, v_avant, "{piece:?}");
        }
    }

    /// TSK-991 decision 21 : interface FrameXML affichee, Start demande le menu FrameXML (pas le menu
    /// natif), l'avatar s'arrete ; menu ouvert, le curseur virtuel s'active, A clique, B ferme le menu
    /// (sans clic droit ni cible) ; menu ferme, le curseur se retire. En repli (HUD natif), Start ouvre
    /// toujours le menu natif.
    #[test]
    fn tsk991_21_start_ouvre_le_menu_framexml_du_joueur_2() {
        use quest3d_multi::interface::joueur_2::DemandeAuMenu2;
        let mut app = app_manette(true);
        app.insert_resource(InterfaceJoueur2 { voulue: true, dessinee: true, vue_en_jeu: true }).init_resource::<MenuFrameXmlDuJoueur2>();
        let e = image(&mut app, |e| {
            e.menu = true;
            e.stick_gauche = Vec2::Y;
            e.emplacements = 0b1;
        });
        assert_eq!(app.world().resource::<MenuFrameXmlDuJoueur2>().demande, Some(DemandeAuMenu2::Basculer));
        assert!(!app.world().resource::<MenuDuJoueur2>().ouvert, "pas de menu natif");
        assert_eq!((e.stick_gauche, e.emplacements), (Vec2::ZERO, 0), "l'avatar s'arrete");
        // La pile a ouvert `GameMenuFrame` : le curseur s'active au centre de la moitie droite.
        {
            let mut m = app.world_mut().resource_mut::<MenuFrameXmlDuJoueur2>();
            m.demande = None;
            m.ouvert = true;
        }
        image(&mut app, |_| {});
        let c = *app.world().resource::<CurseurDuJoueur2>();
        assert!(c.actif && c.position == Some(Vec2::new(1440.0, 540.0)));
        // A : clic gauche sur un bouton du menu.
        image(&mut app, |e| {
            e.a_tenu = true;
            e.saut = true;
        });
        assert!(app.world().resource::<EntreesInterface2>().boutons.just_pressed(MouseButton::Left));
        image(&mut app, |_| {});
        // B : ferme le menu, pas de clic droit, pas de cible.
        let e = image(&mut app, |e| {
            e.retour = true;
            e.b_tenu = true;
            e.cible = 1;
        });
        assert_eq!(app.world().resource::<MenuFrameXmlDuJoueur2>().demande, Some(DemandeAuMenu2::Fermer));
        assert!(!app.world().resource::<EntreesInterface2>().boutons.pressed(MouseButton::Right));
        assert_eq!(e.cible, 0);
        {
            let mut m = app.world_mut().resource_mut::<MenuFrameXmlDuJoueur2>();
            m.demande = None;
            m.ouvert = false;
        }
        image(&mut app, |_| {});
        assert!(!app.world().resource::<CurseurDuJoueur2>().actif, "le curseur pose par le menu se retire");
        // Repli : sans interface FrameXML, Start ouvre le menu natif.
        app.insert_resource(InterfaceJoueur2 { voulue: false, dessinee: false, vue_en_jeu: true });
        image(&mut app, |e| e.menu = true);
        assert!(app.world().resource::<MenuDuJoueur2>().ouvert, "menu natif en repli");
        assert_eq!(app.world().resource::<MenuFrameXmlDuJoueur2>().demande, None);
    }
}
