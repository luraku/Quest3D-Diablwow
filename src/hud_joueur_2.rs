//! TSK-991 etape 2 -- HUD natif (`bevy_ui`) du joueur 2 en ecran partage : nom et niveau, vie,
//! ressource, cible et sa vie, six boutons de barre avec leur recharge. Rendu dans la vue du
//! joueur 2 seulement (`UiTargetCamera` sur sa camera 3D). Option C de la conception
//! (`docs/audits/TSK-991/2026-11-30-conception/CONCEPTION.md` § 2.1) : l'interface FrameXML du
//! joueur 2 viendra d'un crate dedie (decision de l'utilisateur du 2026-12-02), ce HUD reste le
//! repli des machines modestes.
//!
//! Le modele affiche est calcule par une fonction pure (`modele_du_hud`) depuis les
//! caracteristiques du joueur 2 (contexte 2, remplies par le routage de sa session, etape 3 ;
//! a defaut la vie de son avatar vue par le monde), sa cible, ses boutons et ses recharges.

use bevy::prelude::*;
use quest3d_net::world::spell::ActionButton;

use crate::net_entities::{NameplateStats, PlayerStats};

// TSK-991 (2026-12-02, « multi c'est a part ») : le modele du HUD est dans `quest3d-multi::hud`.
pub use quest3d_multi::hud::{couleur_de_ressource, pourcentage, six_premiers, Caracteristiques, CibleHud, ModeleHud, Recharge, BOUTONS};
#[cfg(test)]
use quest3d_multi::hud::{abreger, BoutonHud};

/// Les champs de `PlayerStats` que le HUD lit.
pub fn caracteristiques_du_joueur(s: &PlayerStats) -> Caracteristiques {
    Caracteristiques { health: s.health, max_health: s.max_health, level: s.level, power: s.power, max_power: s.max_power, power_type: s.power_type }
}

/// Les champs de `NameplateStats` que le HUD lit.
pub fn caracteristiques_de_l_avatar(s: &NameplateStats) -> Caracteristiques {
    Caracteristiques { health: s.health, max_health: s.max_health, level: s.level, power: s.power, max_power: s.max_power, power_type: s.power_type }
}

/// Le modele du HUD (`quest3d_multi::hud::modele_du_hud`) depuis les types du client. `stats` :
/// caracteristiques propres du joueur 2 (champs prives fusionnes) ; `avatar` : ce que le monde voit
/// de son avatar (repli tant que `stats` est vide).
pub fn modele_du_hud(
    nom: &str,
    stats: &PlayerStats,
    avatar: Option<&NameplateStats>,
    cible: Option<CibleHud>,
    boutons: &[Option<ActionButton>; BOUTONS],
    nom_du_sort: &dyn Fn(u32) -> Option<String>,
    recharge: Recharge<'_>,
) -> ModeleHud {
    let avatar = avatar.map(caracteristiques_de_l_avatar);
    quest3d_multi::hud::modele_du_hud(nom, &caracteristiques_du_joueur(stats), avatar.as_ref(), cible, boutons, nom_du_sort, recharge)
}

/// Les pieces du HUD a mettre a jour.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceDuHud {
    Titre,
    VieRemplie,
    VieTexte,
    Ressource,
    RessourceRemplie,
    RessourceTexte,
    Cible,
    CibleTitre,
    CibleVieRemplie,
    BoutonTexte(usize),
    BoutonRecharge(usize),
    BoutonDecompte(usize),
    /// TSK-991 etape 4 : ecran d'attente (joueur 2 sur une autre carte, ou sans personnage),
    /// opaque, par-dessus toute sa vue ; gere par `ecran_partage::vue_du_joueur_2_system`.
    Attente,
    AttenteTexte,
}

fn barre(parent: &mut ChildSpawnerCommands, remplie: PieceDuHud, texte: PieceDuHud, couleur: Color) {
    parent
        .spawn((
            Node { width: Val::Percent(100.0), height: Val::Px(16.0), margin: UiRect::top(Val::Px(3.0)), ..default() },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
        ))
        .with_children(|b| {
            b.spawn((Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(couleur), remplie));
            b.spawn((
                Node { position_type: PositionType::Absolute, left: Val::Px(6.0), ..default() },
                Text::new(""),
                TextFont::from_font_size(12.0),
                TextColor(Color::WHITE),
                texte,
            ));
        });
}

/// Monte le HUD du joueur 2 dans la vue de `camera` (sa camera 3D) ; rend la racine.
pub fn monter_le_hud(commands: &mut Commands, camera: Entity) -> Entity {
    commands
        .spawn((
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            UiTargetCamera(camera),
            crate::ecran_partage::HudJoueur2,
            Name::new("HUD joueur 2"),
        ))
        .with_children(|racine| {
            // Cadre du joueur, en haut a gauche de sa vue.
            racine
                .spawn((
                    Node { position_type: PositionType::Absolute, left: Val::Px(12.0), top: Val::Px(12.0), width: Val::Px(220.0), flex_direction: FlexDirection::Column, padding: UiRect::all(Val::Px(6.0)), ..default() },
                    BackgroundColor(Color::srgba(0.05, 0.05, 0.1, 0.55)),
                ))
                .with_children(|cadre| {
                    cadre.spawn((Text::new("Joueur 2"), TextFont::from_font_size(15.0), TextColor(Color::srgb(1.0, 0.82, 0.0)), PieceDuHud::Titre));
                    barre(cadre, PieceDuHud::VieRemplie, PieceDuHud::VieTexte, Color::srgb(0.1, 0.75, 0.1));
                    cadre.spawn((Node { width: Val::Percent(100.0), ..default() }, PieceDuHud::Ressource)).with_children(|r| {
                        barre(r, PieceDuHud::RessourceRemplie, PieceDuHud::RessourceTexte, couleur_de_ressource(0));
                    });
                });
            // Cadre de la cible, a droite du cadre du joueur.
            racine
                .spawn((
                    Node { position_type: PositionType::Absolute, left: Val::Px(248.0), top: Val::Px(12.0), width: Val::Px(200.0), flex_direction: FlexDirection::Column, padding: UiRect::all(Val::Px(6.0)), ..default() },
                    BackgroundColor(Color::srgba(0.1, 0.05, 0.05, 0.55)),
                    Visibility::Hidden,
                    PieceDuHud::Cible,
                ))
                .with_children(|cadre| {
                    cadre.spawn((Text::new(""), TextFont::from_font_size(14.0), TextColor(Color::srgb(1.0, 0.9, 0.6)), PieceDuHud::CibleTitre));
                    cadre
                        .spawn((
                            Node { width: Val::Percent(100.0), height: Val::Px(12.0), margin: UiRect::top(Val::Px(3.0)), ..default() },
                            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
                        ))
                        .with_children(|b| {
                            b.spawn((Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(Color::srgb(0.8, 0.15, 0.1)), PieceDuHud::CibleVieRemplie));
                        });
                });
            // Six boutons en bas, au centre de sa vue.
            racine
                .spawn(Node { position_type: PositionType::Absolute, bottom: Val::Px(16.0), width: Val::Percent(100.0), justify_content: JustifyContent::Center, column_gap: Val::Px(6.0), ..default() })
                .with_children(|rangee| {
                    for i in 0..BOUTONS {
                        rangee
                            .spawn((
                                Node { width: Val::Px(64.0), height: Val::Px(52.0), border: UiRect::all(Val::Px(1.0)), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
                                BackgroundColor(Color::srgba(0.08, 0.08, 0.08, 0.75)),
                                BorderColor::all(Color::srgb(0.6, 0.5, 0.3)),
                            ))
                            .with_children(|bouton| {
                                bouton.spawn((
                                    Node { position_type: PositionType::Absolute, bottom: Val::Px(0.0), left: Val::Px(0.0), width: Val::Percent(100.0), height: Val::Percent(0.0), ..default() },
                                    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.65)),
                                    PieceDuHud::BoutonRecharge(i),
                                ));
                                bouton.spawn((Text::new(""), TextFont::from_font_size(10.0), TextColor(Color::WHITE), PieceDuHud::BoutonTexte(i)));
                                bouton.spawn((
                                    Node { position_type: PositionType::Absolute, top: Val::Px(2.0), right: Val::Px(4.0), ..default() },
                                    Text::new(""),
                                    TextFont::from_font_size(13.0),
                                    TextColor(Color::srgb(1.0, 0.95, 0.4)),
                                    PieceDuHud::BoutonDecompte(i),
                                ));
                            });
                    }
                });
            // Ecran d'attente, dernier enfant : dessine par-dessus le reste.
            racine
                .spawn((
                    Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), justify_content: JustifyContent::Center, align_items: AlignItems::Center, padding: UiRect::all(Val::Px(32.0)), ..default() },
                    BackgroundColor(Color::srgb(0.03, 0.03, 0.05)),
                    Visibility::Hidden,
                    PieceDuHud::Attente,
                ))
                .with_children(|attente| {
                    attente.spawn((Text::new(""), TextFont::from_font_size(20.0), TextColor(Color::srgb(1.0, 0.82, 0.0)), TextLayout::justify(bevy::text::Justify::Center), PieceDuHud::AttenteTexte));
                });
        })
        .id()
}

fn poser_texte(texte: &mut Text, valeur: String) {
    if texte.0 != valeur {
        texte.0 = valeur;
    }
}

fn poser_largeur(node: &mut Node, pourcent: f32) {
    if node.width != Val::Percent(pourcent) {
        node.width = Val::Percent(pourcent);
    }
}

/// Applique le modele aux pieces du HUD (seules les valeurs qui changent sont ecrites).
#[allow(clippy::type_complexity)]
pub fn appliquer_le_modele(
    modele: &ModeleHud,
    pieces: &mut Query<(&PieceDuHud, Option<&mut Text>, Option<&mut Node>, Option<&mut Visibility>, Option<&mut BackgroundColor>)>,
) {
    for (piece, texte, node, visibilite, fond) in pieces.iter_mut() {
        match *piece {
            PieceDuHud::Titre => {
                if let Some(mut t) = texte {
                    let niveau = modele.niveau.map(|n| format!("  niv. {n}")).unwrap_or_default();
                    poser_texte(&mut t, format!("{}{niveau}", modele.nom));
                }
            }
            PieceDuHud::VieRemplie => {
                if let Some(mut n) = node {
                    poser_largeur(&mut n, pourcentage(modele.vie.0, modele.vie.1));
                }
            }
            PieceDuHud::VieTexte => {
                if let Some(mut t) = texte {
                    poser_texte(&mut t, format!("{} / {}", modele.vie.0, modele.vie.1));
                }
            }
            PieceDuHud::Ressource => {
                if let Some(mut v) = visibilite {
                    let voulu = if modele.ressource.is_some() { Visibility::Inherited } else { Visibility::Hidden };
                    if *v != voulu {
                        *v = voulu;
                    }
                }
            }
            PieceDuHud::RessourceRemplie => {
                let (v, m, genre) = modele.ressource.unwrap_or((0, 0, 0));
                if let Some(mut n) = node {
                    poser_largeur(&mut n, pourcentage(v, m));
                }
                if let Some(mut f) = fond {
                    let c = couleur_de_ressource(genre);
                    if f.0 != c {
                        f.0 = c;
                    }
                }
            }
            PieceDuHud::RessourceTexte => {
                if let (Some(mut t), Some((v, m, _))) = (texte, modele.ressource) {
                    poser_texte(&mut t, format!("{v} / {m}"));
                }
            }
            PieceDuHud::Cible => {
                if let Some(mut v) = visibilite {
                    let voulu = if modele.cible.is_some() { Visibility::Inherited } else { Visibility::Hidden };
                    if *v != voulu {
                        *v = voulu;
                    }
                }
            }
            PieceDuHud::CibleTitre => {
                if let (Some(mut t), Some(c)) = (texte, modele.cible.as_ref()) {
                    let vie = c.vie.map(|(v, m)| format!("  {v} / {m}")).unwrap_or_default();
                    poser_texte(&mut t, format!("{}{vie}", c.nom));
                }
            }
            PieceDuHud::CibleVieRemplie => {
                if let Some(mut n) = node {
                    let (v, m) = modele.cible.as_ref().and_then(|c| c.vie).unwrap_or((0, 0));
                    poser_largeur(&mut n, pourcentage(v, m));
                }
            }
            PieceDuHud::BoutonTexte(i) => {
                if let Some(mut t) = texte {
                    poser_texte(&mut t, modele.boutons[i].libelle.clone());
                }
            }
            PieceDuHud::BoutonRecharge(i) => {
                if let Some(mut n) = node {
                    let h = Val::Percent(modele.boutons[i].fraction * 100.0);
                    if n.height != h {
                        n.height = h;
                    }
                }
            }
            PieceDuHud::BoutonDecompte(i) => {
                if let Some(mut t) = texte {
                    let r = modele.boutons[i].restant;
                    poser_texte(&mut t, if r > 0.0 { format!("{}", r.ceil() as u32) } else { String::new() });
                }
            }
            PieceDuHud::Attente | PieceDuHud::AttenteTexte => {}
        }
    }
}

/// Chaque image : le modele du HUD du joueur 2, depuis son contexte (stats, cible, recharges),
/// ses boutons et, a defaut, ce que le monde voit de son avatar et de sa cible.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn hud_joueur_2_system(
    sessions: Res<crate::sessions::Sessions>,
    etat: Res<crate::ecran_partage::EtatJoueur2>,
    donnees: Res<crate::ecran_partage::DonneesJoueur2>,
    contextes: Res<crate::contexte_joueur::Contextes>,
    noms: Option<Res<crate::net_entities::NameCache>>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    suivis: Option<Res<crate::net_entities::TrackedEntities>>,
    avatars: Query<&NameplateStats>,
    mut pieces: Query<(&PieceDuHud, Option<&mut Text>, Option<&mut Node>, Option<&mut Visibility>, Option<&mut BackgroundColor>)>,
    interface: Option<Res<quest3d_multi::interface::joueur_2::InterfaceJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:hud_joueur_2");
    // TSK-991 etape 7 : l'interface FrameXML du joueur 2 le remplace (`interface_joueur_2.rs`).
    if pieces.is_empty() || interface.is_some_and(|i| i.remplace_le_hud_natif()) {
        return;
    }
    let Some(guid) = sessions.guid_de(1) else { return };
    let contexte = contextes.du_joueur(1);
    let vide = PlayerStats::default();
    let stats = contexte.map(|c| &c.stats).unwrap_or(&vide);
    let stats_de = |g: u64| suivis.as_ref().and_then(|s| s.0.get(&g).copied()).and_then(|e| avatars.get(e).ok());
    let nom = noms.as_ref().and_then(|n| n.players.get(&guid).cloned()).unwrap_or_else(|| "Joueur 2".into());
    // TSK-991 etape 4 bis : la latence de la session 2 (serveur distant), a cote de son nom.
    let latence = sessions.secondaires.iter().find(|s| s.indice == 1).and_then(|s| s.latence_ms);
    let nom = quest3d_multi::connexion::titre_avec_latence(&nom, latence);
    let cible_guid = contexte.and_then(|c| c.cible.0).or(etat.cible);
    let cible = cible_guid.map(|c| {
        let nom = noms
            .as_ref()
            .and_then(|n| n.players.get(&c).cloned().or_else(|| n.creatures.get(&(((c >> 24) & 0x00FF_FFFF) as u32)).cloned()))
            .unwrap_or_else(|| format!("0x{c:X}"));
        let vie = stats_de(c).and_then(|s| Some((s.health?, s.max_health?)));
        CibleHud { nom, vie }
    });
    let nom_du_sort = |id: u32| icones.as_ref().and_then(|i| i.get_spell_name(id).map(str::to_string));
    let recharge = |id: u32| contexte.and_then(|c| c.recharges.get_remaining(id));
    let modele = modele_du_hud(&nom, stats, stats_de(guid), cible, &donnees.boutons, &nom_du_sort, &recharge);
    appliquer_le_modele(&modele, &mut pieces);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sans_nom(_: u32) -> Option<String> {
        None
    }

    /// TSK-991 etape 2 : le modele du HUD depuis des caracteristiques et une cible synthetiques.
    #[test]
    fn le_modele_du_hud_suit_les_stats_la_cible_et_les_recharges() {
        let stats = PlayerStats { health: Some(80), max_health: Some(100), level: Some(7), power: Some(30), max_power: Some(120), power_type: Some(0), ..Default::default() };
        let boutons = six_premiers(&[(0, ActionButton::Spell(133)), (2, ActionButton::Item(6948)), (5, ActionButton::Macro(1)), (40, ActionButton::Spell(1))]);
        assert_eq!(boutons[1], None);
        assert_eq!(boutons[0], Some(ActionButton::Spell(133)));
        let noms = |id: u32| (id == 133).then(|| "Boule de feu".to_string());
        let recharge = |id: u32| (id == 133).then_some((2.0, 8.0));
        let cible = Some(CibleHud { nom: "Kobold".into(), vie: Some((40, 80)) });
        let m = modele_du_hud("Deux", &stats, None, cible.clone(), &boutons, &noms, &recharge);
        assert_eq!(m.nom, "Deux");
        assert_eq!(m.niveau, Some(7));
        assert_eq!(m.vie, (80, 100));
        assert_eq!(m.ressource, Some((30, 120, 0)));
        assert_eq!(m.cible, cible);
        assert_eq!(m.boutons[0], BoutonHud { libelle: "Boule de feu".into(), restant: 2.0, fraction: 0.25 });
        assert_eq!(m.boutons[2].libelle, "obj 6948");
        assert_eq!(m.boutons[5].libelle, "macro");
        assert_eq!(m.boutons[1], BoutonHud::default());
        // Sans stats propres (routage pas encore la) : la vie de l'avatar vue par le monde.
        let avatar = NameplateStats { health: Some(55), max_health: Some(60), level: Some(3), ..Default::default() };
        let m = modele_du_hud("Deux", &PlayerStats::default(), Some(&avatar), None, &[None; BOUTONS], &sans_nom, &|_| None);
        assert_eq!((m.vie, m.niveau, m.ressource, m.cible), ((55, 60), Some(3), None, None));
        assert_eq!(abreger("Eclair de givre ameliore"), "Eclair de gi.");
        assert_eq!(pourcentage(1, 0), 0.0);
    }
}
