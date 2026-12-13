//! TSK-1157 : interface du mode survie, en Bevy UI (bureau, interface native et telephone, sans
//! dependre du FrameXML) : choix du heros puis de la zone (TSK-1157 Q2/Q3), barre de partie (temps, niveau, vie, sorts, boss),
//! cartes de niveau, page des objets (partie, reserve, ce qu'on peut gagner), bilan de fin, et (TSK-1157
//! Q1) page des eclats et de l'arbre des sorts du heros.
//!
//! Le serveur parle par des lignes `Q3DS|...` (`quest3d_serveur::survie::interface`) que le chat
//! met de cote (`ChatLog::survie`) ; l'interface repond par les commandes `.survie ...`, dites au
//! serveur comme un message tape. Ouverture : `--survie` a l'entree en jeu, le bouton tactile
//! « Survie », la touche F7.

use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button};
use quest3d_serveur::survie::arbre::Noeud;
use quest3d_serveur::survie::archetypes::{archetype, nom_de_sort, ARCHETYPES};
use quest3d_serveur::survie::interface::{lire, Ligne, ETAT_ACQUIS, ETAT_DISPONIBLE, ETAT_VERROUILLE};
use quest3d_serveur::survie::partie::Carte;
use quest3d_serveur::survie::zones::{precedente, rang, zone, ZONES};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Ecran {
    #[default]
    Ferme,
    Archetypes,
    /// TSK-1157 Q3 : apres le heros, le choix de la zone (zones ouvertes pour le compte).
    Zones,
    Objets,
    /// TSK-1157 Q1 : eclats et arbre des sorts du heros de la page.
    Arbre,
}

/// Ce que l'interface sait de la partie.
#[derive(Resource, Default)]
pub struct Survie {
    pub ecran: Ecran,
    pub en_cours: bool,
    pub archetype: u32,
    pub duree_s: f32,
    pub boss_s: Vec<f32>,
    /// Derniere ligne `etat`.
    pub etat: Option<Ligne>,
    pub sorts: Vec<(u32, u32)>,
    pub cartes: Vec<Carte>,
    /// Annonce et instant (s, horloge de l'application) de son arrivee.
    pub annonce: Option<(String, f32)>,
    /// Page des objets : lignes de la derniere reponse a `.survie objets` (en cours de reception).
    pub page: Vec<Ligne>,
    reception: Vec<Ligne>,
    /// Objets trouves pendant la partie (lignes `objet` d'origine « partie »).
    pub trouves: Vec<Ligne>,
    pub fin: Option<Ligne>,
    /// Commandes a dire au serveur.
    pub a_dire: Vec<String>,
    /// Change quand l'affichage doit etre refait.
    version: u64,
    /// TSK-1189 C04 : archetype dont la page des objets montre le coffre et l'equipement (0 : celui joue).
    pub archetype_vu: u32,
    /// TSK-1157 Q3 : heros choisi, en attente du choix de la zone.
    pub heros_choisi: u32,
    /// TSK-1157 Q3 : derniere ligne `zones` (progression du compte) : zones ouvertes et finies.
    pub zones_ouvertes: Vec<u32>,
    pub zones_terminees: Vec<u32>,
    /// TSK-1157 Q1 : derniere ligne `arbre` (heros de la page), eclats de la partie finie (gagnes,
    /// solde) et relances de cartes restantes.
    pub arbre: Option<Ligne>,
    pub eclats_de_la_fin: Option<(u64, u64, u32)>,
    pub relances: u32,
}

impl Survie {
    /// TSK-1189 C04 : l'archetype de la page des objets.
    pub fn archetype_de_la_page(&self) -> u32 {
        [self.archetype_vu, self.archetype].into_iter().find(|a| *a != 0).unwrap_or(ARCHETYPES[0].id)
    }

    pub fn ouvrir(&mut self, ecran: Ecran) {
        // TSK-1446 C01/C05 : en partie, la page des objets (l'armurerie) met le combat en pause ; la quitter le reprend.
        if self.en_cours && (self.ecran == Ecran::Objets) != (ecran == Ecran::Objets) {
            self.a_dire.push(if ecran == Ecran::Objets { ".survie pause" } else { ".survie reprendre" }.into());
        }
        if ecran == Ecran::Objets {
            self.a_dire.push(format!(".survie objets {}", self.archetype_de_la_page()));
        }
        if ecran == Ecran::Arbre {
            self.a_dire.push(format!(".survie arbre {}", self.archetype_de_la_page()));
        }
        self.ecran = ecran;
        self.version += 1;
    }

    /// TSK-1157 Q3 : un heros choisi : la page des zones s'ouvre et demande la progression du compte.
    pub fn choisir_le_heros(&mut self, id: u32) {
        self.heros_choisi = id;
        self.fin = None;
        self.a_dire.push(".survie zones".into());
        self.ecran = Ecran::Zones;
        self.version += 1;
    }

    /// TSK-1157 Q3 : une zone ouverte choisie : la zone puis le heros, dans cet ordre, au serveur (qui
    /// refuse de toute facon une zone verrouillee). Une zone verrouillee ne fait rien.
    pub fn choisir_la_zone(&mut self, n: u32) {
        if self.heros_choisi == 0 || !self.zones_ouvertes.contains(&n) {
            return;
        }
        self.a_dire.push(format!(".survie zone {n}"));
        self.a_dire.push(format!(".survie archetype {}", self.heros_choisi));
        self.ecran = Ecran::Ferme;
        self.fin = None;
        self.version += 1;
    }

    /// Le bouton « Survie » : abandonner la partie en cours, sinon choisir un archetype.
    pub fn basculer(&mut self) {
        if self.en_cours {
            self.a_dire.push(".survie stop".into());
        } else {
            self.ouvrir(if self.ecran == Ecran::Archetypes { Ecran::Ferme } else { Ecran::Archetypes });
        }
    }

    /// Une ligne du serveur.
    pub fn recevoir(&mut self, l: Ligne, maintenant: f32) {
        self.version += 1;
        match l {
            Ligne::Debut { archetype, duree_s, boss_s } => {
                let (zones_ouvertes, zones_terminees) = (std::mem::take(&mut self.zones_ouvertes), std::mem::take(&mut self.zones_terminees));
                let arbre = self.arbre.take();
                *self = Survie { en_cours: true, archetype, duree_s, boss_s, version: self.version, zones_ouvertes, zones_terminees, arbre, ..Default::default() };
            }
            Ligne::Etat { .. } => {
                self.en_cours = true;
                self.etat = Some(l);
            }
            Ligne::Sorts(v) => self.sorts = v,
            Ligne::Cartes(c) => self.cartes = c,
            Ligne::Boss { final_, .. } => {
                let texte = if final_ { "Le boss final arrive !" } else { "Un boss arrive !" };
                self.annonce = Some((texte.into(), maintenant));
            }
            Ligne::Annonce(t) => self.annonce = Some((t, maintenant)),
            Ligne::Objet { ref origine, .. } if origine == "partie" && self.reception.is_empty() => {
                if let Ligne::Objet { nom, emplacement, .. } = &l {
                    let quoi = if nom.is_empty() { emplacement.clone() } else { nom.clone() };
                    self.annonce = Some((format!("Butin : {quoi}"), maintenant));
                }
                self.trouves.push(l);
            }
            Ligne::Fin { .. } => {
                self.en_cours = false;
                self.cartes.clear();
                self.fin = Some(l);
            }
            Ligne::ObjetsFin => self.page = std::mem::take(&mut self.reception),
            Ligne::Zones { ouvertes, terminees } => {
                self.zones_ouvertes = ouvertes;
                self.zones_terminees = terminees;
            }
            Ligne::Eclats { gagnes, solde, niveau } => self.eclats_de_la_fin = Some((gagnes, solde, niveau)),
            Ligne::Arbre { .. } => self.arbre = Some(l),
            Ligne::Relances(n) => self.relances = n,
            // Profil, objets de la reserve, catalogue : la reponse a `.survie objets`.
            autre => self.reception.push(autre),
        }
    }
}

fn mm_ss(s: f32) -> String {
    let s = s.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

fn libelle_de_carte(c: &Carte) -> (String, String) {
    let nom = |s: &u32| nom_de_sort(*s).map_or(format!("Sort {s}"), str::to_string);
    match c {
        Carte::Apprendre(s) => (format!("Nouveau sort : {}", nom(s)), "Un sort de plus dans la rotation.".into()),
        Carte::Ameliorer(s) => (format!("{} +1", nom(s)), "Plus de dégâts, de cibles, recharge plus courte.".into()),
        Carte::Vie => ("Vigueur".into(), "+10 % de vie maximale.".into()),
        Carte::Vitesse => ("Célérité".into(), "+8 % de vitesse de course.".into()),
        Carte::Ramassage => ("Magnetisme".into(), "+25 % de rayon de ramassage.".into()),
        Carte::Critique => ("Précision".into(), "+3 % de chances de critique.".into()),
    }
}

/// Couleurs de rarete WoW (commun ... legendaire).
fn couleur_de_rarete(r: u32) -> Color {
    match r {
        1 => Color::srgb(0.12, 1.0, 0.0),
        2 => Color::srgb(0.0, 0.44, 0.87),
        3 => Color::srgb(0.64, 0.21, 0.93),
        4 => Color::srgb(1.0, 0.5, 0.0),
        _ => Color::srgb(0.9, 0.9, 0.9),
    }
}

const FOND_PAGE: Color = Color::srgba(0.02, 0.02, 0.04, 0.82);
const PANNEAU: Color = Color::srgba(0.08, 0.08, 0.12, 0.92);
const BORD: Color = Color::srgba(0.85, 0.68, 0.30, 0.65);
const OR: Color = Color::srgb(1.0, 0.82, 0.35);
const GRIS: Color = Color::srgb(0.75, 0.75, 0.8);
const BOUTON: Color = Color::srgba(0.16, 0.14, 0.10, 0.95);

#[derive(Component)]
struct RacineSurvie;

/// TSK-1430 : une page plein écran du mode survie (choix du héros, de la zone, objets, arbre, cartes, bilan) ; sous
/// Android, un doigt posé dessus fait la souris (`tactile.rs`).
#[derive(Component)]
pub struct PageSurvie;

/// Ce que fait un bouton.
#[derive(Component, Clone)]
enum Clic {
    Dire(String),
    /// TSK-1189 C04 : archetype precedent (-1) ou suivant (+1) sur la page des objets.
    Archetype(i32),
    Ecran(Ecran),
    FermerLeBilan,
    /// TSK-1157 Q3 : heros puis zone.
    Heros(u32),
    Zone(u32),
}

/// Police du jeu : celle de Bevy par defaut n'a que l'ASCII (accents en carres).
static POLICE: std::sync::OnceLock<Handle<Font>> = std::sync::OnceLock::new();

fn texte(t: impl Into<String>, taille: f32, couleur: Color) -> impl Bundle {
    let mut police = TextFont { font_size: bevy::text::FontSize::Px(taille), ..default() };
    if let Some(p) = POLICE.get() {
        police.font = p.clone().into();
    }
    (Text::new(t), police, TextColor(couleur))
}

fn panneau(largeur: Val) -> impl Bundle {
    (
        Node {
            width: largeur,
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(18.0)),
            row_gap: Val::Px(10.0),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(10.0)),
            ..default()
        },
        BackgroundColor(PANNEAU),
        BorderColor::all(BORD),
    )
}

fn bouton(c: &mut ChildSpawnerCommands, libelle: &str, clic: Clic) {
    c.spawn((
        Button,
        Node {
            padding: UiRect::axes(Val::Px(16.0), Val::Px(8.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(6.0)),
            justify_content: JustifyContent::Center,
            ..default()
        },
        BackgroundColor(BOUTON),
        BorderColor::all(BORD),
        clic,
    ))
    .with_child(texte(libelle, 16.0, OR));
}

/// TSK-1430 : agrandissement des pages (dessin et zones de clic) : 1,8 sous Android, où elles étaient illisibles,
/// 1 ailleurs ; `QUEST3D_ECHELLE_SURVIE` pour régler.
fn echelle_des_pages() -> f32 {
    let defaut = if cfg!(target_os = "android") { 1.8 } else { 1.0 };
    quest3d_plateforme::env::var("QUEST3D_ECHELLE_SURVIE").ok().and_then(|v| v.parse().ok()).unwrap_or(defaut)
}

/// Fond plein ecran centre (pages modales).
fn page(commands: &mut Commands, contenu: impl FnOnce(&mut ChildSpawnerCommands)) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(FOND_PAGE),
            GlobalZIndex(950),
            RacineSurvie,
            PageSurvie,
            UiTransform::from_scale(Vec2::splat(echelle_des_pages())),
        ))
        .with_children(contenu);
}

fn page_des_archetypes(commands: &mut Commands) {
    page(commands, |c| {
        c.spawn(panneau(Val::Px(860.0))).with_children(|p| {
            p.spawn(texte("Mode survie", 30.0, OR));
            p.spawn(texte("Choisissez votre héros (un par classe), puis la zone. Ses sorts partent seuls, à tour de rôle ; chaque niveau propose trois cartes.", 15.0, GRIS));
            p.spawn(Node { flex_wrap: FlexWrap::Wrap, column_gap: Val::Px(10.0), row_gap: Val::Px(10.0), ..default() }).with_children(|grille| {
                for a in ARCHETYPES {
                    let m = quest3d_serveur::survie::session::modele_de_classe(a.classe);
                    let sorts: Vec<&str> = std::iter::once(m.sort_de_depart).chain(m.sorts.iter().copied()).filter_map(nom_de_sort).collect();
                    grille
                        .spawn((
                            Button,
                            Node {
                                width: Val::Px(260.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::all(Val::Px(10.0)),
                                row_gap: Val::Px(4.0),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(8.0)),
                                ..default()
                            },
                            BackgroundColor(BOUTON),
                            BorderColor::all(BORD),
                            Clic::Heros(a.id),
                        ))
                        .with_children(|carte| {
                            carte.spawn(texte(a.nom, 18.0, OR));
                            carte.spawn(texte(a.description, 13.0, GRIS));
                            carte.spawn(texte(sorts.join(", "), 12.0, Color::srgb(0.6, 0.8, 1.0)));
                        });
                }
            });
            p.spawn(Node { column_gap: Val::Px(10.0), ..default() }).with_children(|b| {
                bouton(b, "Objets et récompenses", Clic::Ecran(Ecran::Objets));
                bouton(b, "Éclats et arbre des sorts", Clic::Ecran(Ecran::Arbre));
                bouton(b, "Fermer", Clic::Ecran(Ecran::Ferme));
            });
        });
    });
}

/// TSK-1157 Q3 : le choix de la zone, apres le heros. Les zones ouvertes (pour tout le compte) sont des
/// boutons, quel que soit le niveau du heros ; les autres sont grisees avec ce qui les ouvre.
fn page_des_zones(commands: &mut Commands, s: &Survie) {
    let (ouvertes, terminees, heros) = (s.zones_ouvertes.clone(), s.zones_terminees.clone(), s.heros_choisi);
    let nom = archetype(heros).map_or("?", |a| a.nom);
    page(commands, move |c| {
        c.spawn(panneau(Val::Px(900.0))).with_children(|p| {
            p.spawn(texte(format!("{nom} : choisissez la zone"), 26.0, OR));
            p.spawn(texte("Finir une zone (vaincre son boss final) avec n'importe quel héros ouvre la suivante à tous. Chaque zone est plus difficile que la précédente.", 14.0, GRIS));
            if ouvertes.is_empty() {
                p.spawn(texte("Chargement...", 14.0, GRIS));
            }
            p.spawn(Node { flex_wrap: FlexWrap::Wrap, column_gap: Val::Px(8.0), row_gap: Val::Px(8.0), ..default() }).with_children(|grille| {
                for z in ZONES.iter() {
                    let ouverte = ouvertes.contains(&z.n);
                    let finie = terminees.contains(&z.n);
                    // TSK-1427 : les donjons et raids sont dans la progression (teleportation sur leur carte).
                    let lieu = if z.instance() { " - instance" } else { "" };
                    let detail = if finie {
                        format!("Difficulté {}{lieu} - finie", z.difficulte)
                    } else if ouverte {
                        format!("Difficulté {}{lieu}", z.difficulte)
                    } else {
                        format!("Verrouillée : finir {}", precedente(z.n).map_or("?", |p| p.nom))
                    };
                    let mut carte = grille.spawn((
                        Node {
                            // TSK-1427 : 31 zones, cinq par ligne (sept lignes).
                            width: Val::Px(160.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(8.0)),
                            row_gap: Val::Px(2.0),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: BorderRadius::all(Val::Px(6.0)),
                            ..default()
                        },
                        BackgroundColor(if ouverte { BOUTON } else { Color::srgba(0.06, 0.06, 0.07, 0.9) }),
                        BorderColor::all(if ouverte { BORD } else { Color::srgba(0.4, 0.4, 0.4, 0.4) }),
                    ));
                    if ouverte {
                        carte.insert((Button, Clic::Zone(z.n)));
                    }
                    carte.with_children(|b| {
                        b.spawn(texte(format!("{}. {}", rang(z.n).unwrap_or(z.n), z.nom), 15.0, if ouverte { OR } else { GRIS }));
                        b.spawn(texte(detail, 12.0, GRIS));
                    });
                }
            });
            p.spawn(Node { column_gap: Val::Px(10.0), ..default() }).with_children(|b| {
                bouton(b, "Retour", Clic::Ecran(Ecran::Archetypes));
                bouton(b, "Fermer", Clic::Ecran(Ecran::Ferme));
            });
        });
    });
}

/// TSK-1189 C03 : icone du client par emplacement (toutes presentes dans les MPQ 3.3.5a).
const ICONES_D_EMPLACEMENT: [(&str, &str); 11] = [
    ("Arme", "INV_Sword_04"),
    ("Main gauche", "INV_Shield_06"),
    ("Tête", "INV_Helmet_01"),
    ("Épaules", "INV_Shoulder_02"),
    ("Torse", "INV_Chest_Chain"),
    ("Mains", "INV_Gauntlets_04"),
    ("Taille", "INV_Belt_03"),
    ("Jambes", "INV_Pants_03"),
    ("Pieds", "INV_Boots_01"),
    ("Anneau", "INV_Jewelry_Ring_03"),
    ("Bijou", "INV_Jewelry_Talisman_07"),
];

fn icone_d_emplacement(emplacement: &str) -> Option<&'static str> {
    ICONES_D_EMPLACEMENT.iter().find(|(e, _)| *e == emplacement).map(|(_, i)| *i)
}

/// Icones chargees par nom (`None` : introuvable dans les MPQ).
type Icones = std::collections::HashMap<&'static str, Option<Handle<Image>>>;

fn ligne_d_objet(p: &mut ChildSpawnerCommands, l: &Ligne, icones: &Icones) {
    ligne_d_objet_avec(p, l, icones, None);
}

/// TSK-1189 C04 : la ligne d'un objet, avec un petit bouton d'action a droite (Equiper, Retirer).
fn ligne_d_objet_avec(p: &mut ChildSpawnerCommands, l: &Ligne, icones: &Icones, action: Option<(&str, Clic)>) {
    if let Ligne::Objet { rarete, emplacement, niveau, nom, affixes, .. } = l {
        let titre = if nom.is_empty() { format!("{emplacement} (niv. {niveau})") } else { format!("{nom} - {emplacement} (niv. {niveau})") };
        let icone = icone_d_emplacement(emplacement).and_then(|i| icones.get(i).cloned().flatten());
        p.spawn(Node { column_gap: Val::Px(6.0), align_items: AlignItems::Center, ..default() }).with_children(|r| {
            if let Some(h) = icone {
                r.spawn((
                    ImageNode::new(h),
                    Node { width: Val::Px(26.0), height: Val::Px(26.0), border: UiRect::all(Val::Px(1.0)), ..default() },
                    BorderColor::all(couleur_de_rarete(*rarete)),
                ));
            }
            r.spawn(Node { flex_direction: FlexDirection::Column, ..default() }).with_children(|t| {
                t.spawn(texte(titre, 14.0, couleur_de_rarete(*rarete)));
                if !affixes.is_empty() {
                    t.spawn(texte(affixes.clone(), 12.0, GRIS));
                }
                // TSK-1446 C03 : face a l'objet porte, gains en vert, pertes en rouge (affiche sans survol : au doigt aussi).
                if let Ligne::Objet { ecart, .. } = l {
                    if !ecart.is_empty() {
                        t.spawn(Node { flex_wrap: FlexWrap::Wrap, column_gap: Val::Px(8.0), max_width: Val::Px(340.0), ..default() }).with_children(|e| {
                            for morceau in ecart.split(", ") {
                                let gain = morceau.starts_with('+') || morceau.starts_with("Gagne");
                                e.spawn(texte(morceau, 12.0, if gain { Color::srgb(0.3, 0.9, 0.3) } else { Color::srgb(0.95, 0.3, 0.3) }));
                            }
                        });
                    }
                }
            });
            if let Some((libelle, clic)) = action {
                r.spawn((
                    Button,
                    Node { padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)), border: UiRect::all(Val::Px(1.0)), border_radius: BorderRadius::all(Val::Px(4.0)), ..default() },
                    BackgroundColor(BOUTON),
                    BorderColor::all(BORD),
                    clic,
                ))
                .with_child(texte(libelle, 12.0, OR));
            }
        });
    }
}

fn page_des_objets(commands: &mut Commands, s: &Survie, icones: Icones) {
    let lignes = s.page.clone();
    let trouves = s.trouves.clone();
    let (a, en_cours) = (s.archetype_de_la_page(), s.en_cours);
    let etat = s.etat.clone();
    let nom_a = archetype(a).map_or("?", |x| x.nom);
    page(commands, move |c| {
        c.spawn(panneau(Val::Px(960.0))).with_children(|p| {
            p.spawn(texte(if en_cours { "Armurerie (partie en pause)" } else { "Objets et récompenses" }, 28.0, OR));
            // TSK-1189 C04 : le coffre et l'equipement sont ceux d'un archetype.
            p.spawn(Node { column_gap: Val::Px(10.0), align_items: AlignItems::Center, ..default() }).with_children(|b| {
                if !en_cours {
                    bouton(b, "<", Clic::Archetype(-1));
                }
                b.spawn(texte(nom_a, 20.0, Color::WHITE));
                if !en_cours {
                    bouton(b, ">", Clic::Archetype(1));
                }
            });
            if let Some(Ligne::Profil { parties, victoires, meilleur_temps_s, meilleur_niveau, reserve, or_ }) = lignes.iter().find(|l| matches!(l, Ligne::Profil { .. })) {
                p.spawn(texte(
                    format!("{parties} partie(s), {victoires} victoire(s), record {} au niveau {meilleur_niveau}, {reserve} objet(s) en réserve, {} gagné(s)", mm_ss(*meilleur_temps_s), monnaie(*or_)),
                    14.0,
                    GRIS,
                ));
            } else {
                p.spawn(texte("Chargement...", 14.0, GRIS));
            }
            // TSK-1446 C02 : la fiche du heros a gauche, l'equipement et le coffre a droite.
            p.spawn(Node { column_gap: Val::Px(24.0), flex_direction: FlexDirection::RowReverse, ..default() }).with_children(|colonnes| {
                // Droite : partie en cours, equipement et coffre.
                colonnes.spawn(Node { width: Val::Px(440.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(3.0), ..default() }).with_children(|g| {
                    g.spawn(texte("Trouvés dans cette partie", 18.0, OR));
                    if trouves.is_empty() {
                        g.spawn(texte("Rien encore : les coffres des gardiens et des boss donnent du butin.", 13.0, GRIS));
                    }
                    for l in trouves.iter().rev().take(4) {
                        ligne_d_objet(g, l, &icones);
                    }
                    // TSK-1189 C04 : equipement (retirer) et coffre (equiper), entre les parties.
                    let de = |o: &str| lignes.iter().filter(|l| matches!(l, Ligne::Objet { origine, .. } if origine == o)).collect::<Vec<&Ligne>>();
                    let (equipe, coffre) = (de("equipe"), de("coffre"));
                    g.spawn(texte(if en_cours { "Équipement porté (s'applique aussitôt)" } else { "Équipement (s'applique à la prochaine partie)" }, 18.0, OR));
                    if equipe.is_empty() {
                        g.spawn(texte("Rien d'équipé.", 13.0, GRIS));
                    }
                    for (i, l) in equipe.iter().enumerate() {
                        ligne_d_objet_avec(g, l, &icones, Some(("Retirer", Clic::Dire(format!(".survie retirer {a} {i}")))));
                    }
                    g.spawn(texte(format!("Coffre ({} objet(s))", coffre.len()), 18.0, OR));
                    if coffre.is_empty() {
                        g.spawn(texte("Vide : les coffres des parties le remplissent.", 13.0, GRIS));
                    }
                    for (i, l) in coffre.iter().enumerate().rev().take(8) {
                        ligne_d_objet_avec(g, l, &icones, Some(("Equiper", Clic::Dire(format!(".survie equiper {a} {i}")))));
                    }
                });
                // Gauche : fiche du heros et ce qu'on peut gagner.
                colonnes.spawn(Node { width: Val::Px(440.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(3.0), ..default() }).with_children(|d| {
                    // TSK-1190 C06 : fiche de l'archetype : suivi, pouvoirs, zones.
                    d.spawn(texte("Fiche", 18.0, OR));
                    if let (true, Some(Ligne::Etat { niveau, vie, vie_max, tues, .. })) = (en_cours, &etat) {
                        d.spawn(texte(format!("En partie : niveau {niveau}, {vie} / {vie_max} points de vie, {tues} vaincus"), 14.0, Color::WHITE));
                    }
                    if let Some(Ligne::Archetype { xp, niveau, parties, victoires, or_, zones, boss, .. }) = lignes.iter().find(|l| matches!(l, Ligne::Archetype { .. })) {
                        d.spawn(texte(format!("Niveau du héros {niveau} ({xp} XP, la sienne) - {parties} partie(s), {victoires} victoire(s) - {}", monnaie(*or_)), 13.0, Color::WHITE));
                        let nom_de_zone = |n: &u32| zone(*n).map_or(format!("zone {n}"), |z| format!("{}. {}", rang(*n).unwrap_or(*n), z.nom));
                        d.spawn(texte(format!("Zones ouvertes (tous les héros) : {}", zones.iter().map(nom_de_zone).collect::<Vec<_>>().join(", ")), 12.0, GRIS));
                        let battus = if boss.is_empty() { "aucune".to_string() } else { boss.iter().map(nom_de_zone).collect::<Vec<_>>().join(", ") };
                        d.spawn(texte(format!("Zones finies par ce héros : {battus}"), 12.0, GRIS));
                    }
                    if let Some(x) = archetype(a) {
                        let m = quest3d_serveur::survie::session::modele_de_classe(x.classe);
                        let sorts: Vec<&str> = std::iter::once(m.sort_de_depart).chain(m.sorts.iter().copied()).filter_map(nom_de_sort).collect();
                        d.spawn(texte(format!("Pouvoirs : {}", sorts.join(", ")), 12.0, Color::srgb(0.6, 0.8, 1.0)));
                        d.spawn(texte(format!("Caractéristiques de départ : {:.0} points de vie, portée {:.0} m (plus l'équipement)", m.vie_de_base(), m.portee), 12.0, GRIS));
                    }
                    d.spawn(texte("À gagner : ensembles", 18.0, OR));
                    let ensembles: Vec<String> = lignes.iter().filter_map(|l| if let Ligne::Ensemble { nom, .. } = l { Some(nom.clone()) } else { None }).collect();
                    d.spawn(texte(ensembles.join(", "), 12.0, couleur_de_rarete(2)));
                    d.spawn(texte("À gagner : légendaires", 18.0, OR));
                    for l in &lignes {
                        // Une ligne chacun : sur deux, les neuf debordaient d'un ecran de 720 px.
                        if let Ligne::Legendaire { nom, emplacement, effet } = l {
                            d.spawn(texte(format!("{nom} ({emplacement}) : {effet}"), 12.0, couleur_de_rarete(4)));
                        }
                    }
                });
            });
            p.spawn(Node { column_gap: Val::Px(10.0), ..default() }).with_children(|b| {
                if !en_cours {
                    bouton(b, "Retour", Clic::Ecran(Ecran::Archetypes));
                    bouton(b, "Arbre des sorts", Clic::Ecran(Ecran::Arbre));
                }
                bouton(b, if en_cours { "Reprendre" } else { "Fermer" }, Clic::Ecran(Ecran::Ferme));
            });
        });
    });
}

/// TSK-1157 Q1 : libelle d'un noeud de l'arbre (nom, effet) d'apres son code.
fn libelle_de_noeud(code: &str) -> (&'static str, &'static str) {
    Noeud::lire(code).map_or(("?", ""), |n| (n.nom(), n.effet()))
}

/// TSK-1157 Q1 : la page des eclats et de l'arbre des sorts d'un heros : solde, une ligne par branche de
/// sort (Maitrise, Eveil, Apogee) puis la branche Heros ; un noeud disponible et payable est un bouton
/// d'achat (`.survie bonus <a> <code>`), les autres sont grises (acquis, prerequis manquant, trop cher).
fn page_de_l_arbre(commands: &mut Commands, s: &Survie) {
    let a = s.archetype_de_la_page();
    let en_cours = s.en_cours;
    let nom_a = archetype(a).map_or("?", |x| x.nom);
    let arbre = s.arbre.clone().filter(|l| matches!(l, Ligne::Arbre { archetype, .. } if *archetype == a));
    page(commands, move |c| {
        c.spawn(panneau(Val::Px(960.0))).with_children(|p| {
            p.spawn(texte("Éclats et arbre des sorts", 28.0, OR));
            p.spawn(Node { column_gap: Val::Px(10.0), align_items: AlignItems::Center, ..default() }).with_children(|b| {
                bouton(b, "<", Clic::Archetype(-1));
                b.spawn(texte(nom_a, 20.0, Color::WHITE));
                bouton(b, ">", Clic::Archetype(1));
            });
            p.spawn(texte("Éclats : 1 par minute tenue, 5 par boss, 15 pour le boss final, 25 à la première fin d'une zone ; × (1 + 0,1 × (rang de la zone − 1)), même en défaite. Chaque branche s'achète dans l'ordre.", 13.0, GRIS));
            let Some(Ligne::Arbre { eclats, sorts, noeuds, .. }) = arbre else {
                p.spawn(texte("Chargement...", 14.0, GRIS));
                return;
            };
            p.spawn(texte(format!("Solde : {eclats} éclat(s)"), 20.0, Color::srgb(0.55, 0.85, 1.0)));
            let rangee = |p: &mut ChildSpawnerCommands, titre: String, codes: Vec<(String, u64, u8)>| {
                p.spawn(Node { column_gap: Val::Px(8.0), align_items: AlignItems::Center, ..default() }).with_children(|r| {
                    r.spawn((Node { width: Val::Px(190.0), ..default() },)).with_child(texte(titre, 15.0, OR));
                    for (code, cout, etat) in codes {
                        let (nom, effet) = libelle_de_noeud(&code);
                        let payable = etat == ETAT_DISPONIBLE && eclats >= cout;
                        let etiquette = match etat {
                            ETAT_ACQUIS => "acquis".to_string(),
                            ETAT_VERROUILLE => format!("{cout} - après le précédent"),
                            _ => format!("{cout} éclats"),
                        };
                        let mut n = r.spawn((
                            Node {
                                width: Val::Px(230.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::all(Val::Px(6.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(6.0)),
                                ..default()
                            },
                            BackgroundColor(if payable { BOUTON } else { Color::srgba(0.06, 0.06, 0.07, 0.9) }),
                            BorderColor::all(if etat == ETAT_ACQUIS { Color::srgb(0.3, 0.9, 0.4) } else if payable { BORD } else { Color::srgba(0.4, 0.4, 0.4, 0.4) }),
                        ));
                        if payable && !en_cours {
                            n.insert((Button, Clic::Dire(format!(".survie bonus {a} {code}"))));
                        }
                        n.with_children(|b| {
                            b.spawn(texte(format!("{nom} ({etiquette})"), 14.0, if etat == ETAT_ACQUIS { Color::srgb(0.5, 1.0, 0.6) } else if payable { OR } else { GRIS }));
                            b.spawn(texte(effet, 11.0, GRIS));
                        });
                    }
                });
            };
            for (b, sort) in sorts.iter().enumerate() {
                let codes = noeuds.iter().filter(|(c, _, _)| Noeud::lire(c).and_then(Noeud::branche) == Some(b as u8)).cloned().collect();
                rangee(p, nom_de_sort(*sort).map_or(format!("Sort {sort}"), str::to_string), codes);
            }
            let heros = noeuds.iter().filter(|(c, _, _)| Noeud::lire(c).is_some_and(|n| n.branche().is_none())).cloned().collect();
            rangee(p, "Héros".to_string(), heros);
            if en_cours {
                p.spawn(texte("Achats et remboursement entre les parties.", 13.0, GRIS));
            }
            p.spawn(Node { column_gap: Val::Px(10.0), ..default() }).with_children(|b| {
                bouton(b, "Retour", Clic::Ecran(Ecran::Archetypes));
                if !en_cours {
                    bouton(b, "Tout rembourser", Clic::Dire(format!(".survie rembourser {a}")));
                }
                bouton(b, "Objets", Clic::Ecran(Ecran::Objets));
                bouton(b, "Fermer", Clic::Ecran(Ecran::Ferme));
            });
        });
    });
}

fn page_des_cartes(commands: &mut Commands, s: &Survie) {
    let cartes = s.cartes.clone();
    let relances = s.relances;
    page(commands, move |c| {
        c.spawn(panneau(Val::Auto)).with_children(|p| {
            p.spawn(texte("Niveau supérieur ! Choisissez une carte", 26.0, OR));
            p.spawn(Node { column_gap: Val::Px(14.0), ..default() }).with_children(|rang| {
                for (i, carte) in cartes.iter().enumerate() {
                    let (titre, detail) = libelle_de_carte(carte);
                    rang.spawn((
                        Button,
                        Node {
                            width: Val::Px(220.0),
                            height: Val::Px(150.0),
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            row_gap: Val::Px(8.0),
                            padding: UiRect::all(Val::Px(10.0)),
                            border: UiRect::all(Val::Px(2.0)),
                            border_radius: BorderRadius::all(Val::Px(10.0)),
                            ..default()
                        },
                        BackgroundColor(BOUTON),
                        BorderColor::all(BORD),
                        Clic::Dire(format!(".survie carte {}", i + 1)),
                    ))
                    .with_children(|b| {
                        b.spawn(texte(titre, 18.0, OR));
                        b.spawn(texte(detail, 13.0, GRIS));
                    });
                }
            });
            // TSK-1157 Q1 : noeud Relance de l'arbre.
            if relances > 0 {
                p.spawn(Node { column_gap: Val::Px(10.0), ..default() }).with_children(|b| {
                    bouton(b, &format!("Relancer les cartes ({relances})"), Clic::Dire(".survie relance".into()));
                });
            }
        });
    });
}

/// TSK-1189 C02 : montant en pieces du jeu (« 1 po 23 pa 45 pc »).
fn monnaie(cuivre: u64) -> String {
    let (po, pa, pc) = (cuivre / 10_000, cuivre / 100 % 100, cuivre % 100);
    match (po, pa) {
        (0, 0) => format!("{pc} pc"),
        (0, _) => format!("{pa} pa {pc} pc"),
        _ => format!("{po} po {pa} pa {pc} pc"),
    }
}

fn bilan(commands: &mut Commands, fin: &Ligne, eclats: Option<(u64, u64, u32)>) {
    let Ligne::Fin { victoire, temps_s, niveau, tues, objets, or_ } = fin.clone() else { return };
    page(commands, move |c| {
        c.spawn(panneau(Val::Px(520.0))).with_children(|p| {
            p.spawn(texte(if victoire { "Victoire !" } else { "Défaite" }, 34.0, if victoire { OR } else { Color::srgb(1.0, 0.35, 0.3) }));
            p.spawn(texte(format!("Tenu {} - niveau {niveau} - {tues} ennemi(s) vaincu(s) - {objets} objet(s) et {} gagné(s)", mm_ss(temps_s), monnaie(u64::from(or_))), 16.0, GRIS));
            // TSK-1157 Q1 : eclats de la partie (ligne `eclats`, juste apres `fin`).
            if let Some((gagnes, solde, niveau)) = eclats {
                p.spawn(texte(format!("Éclats gagnés : +{gagnes} (solde {solde})"), 18.0, Color::srgb(0.55, 0.85, 1.0)));
                // TSK-1157 (« Donne un bonus ») : le bonus de niveau du heros, compris dans le gain.
                if niveau > 0 {
                    p.spawn(texte(bonus_de_niveau(niveau), 14.0, GRIS));
                }
            }
            p.spawn(Node { column_gap: Val::Px(10.0), ..default() }).with_children(|b| {
                bouton(b, "Rejouer", Clic::Ecran(Ecran::Archetypes));
                bouton(b, "Objets", Clic::Ecran(Ecran::Objets));
                bouton(b, "Arbre", Clic::Ecran(Ecran::Arbre));
                bouton(b, "Fermer", Clic::FermerLeBilan);
            });
        });
    });
}

/// TSK-1157 : la ligne du bilan qui dit le bonus de niveau du heros.
fn bonus_de_niveau(niveau: u32) -> String {
    format!("dont bonus de niveau du héros : +{niveau} (niveau {niveau}, avant le multiplicateur de zone)")
}

fn barre(c: &mut ChildSpawnerCommands, part: f32, couleur: Color, libelle: String) {
    c.spawn((
        Node { width: Val::Px(420.0), height: Val::Px(16.0), border: UiRect::all(Val::Px(1.0)), border_radius: BorderRadius::all(Val::Px(4.0)), ..default() },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
        BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.3)),
    ))
    .with_children(|b| {
        b.spawn((Node { width: Val::Percent(100.0 * part.clamp(0.0, 1.0)), height: Val::Percent(100.0), border_radius: BorderRadius::all(Val::Px(3.0)), ..default() }, BackgroundColor(couleur)));
        b.spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), justify_content: JustifyContent::Center, ..default() },)).with_child(texte(libelle, 12.0, Color::WHITE));
    });
}

fn barre_de_partie(commands: &mut Commands, s: &Survie, maintenant: f32) {
    let Some(Ligne::Etat { temps_s, niveau, xp, xp_suivant, vie, vie_max, tues, or_ }) = s.etat.clone() else { return };
    let nom = archetype(s.archetype).map_or("Héros", |a| a.nom).to_string();
    let prochain = s.boss_s.iter().copied().find(|t| *t > temps_s);
    let sorts: Vec<String> = s.sorts.iter().map(|(id, r)| format!("{} {r}", nom_de_sort(*id).unwrap_or("?"))).collect();
    let annonce = s.annonce.clone().filter(|(_, t)| maintenant - t < 4.0).map(|(a, _)| a);
    let duree = s.duree_s;
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(8.0),
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(4.0),
                ..default()
            },
            GlobalZIndex(940),
            RacineSurvie,
        ))
        .with_children(|c| {
            c.spawn(texte(format!("{nom} - niveau {niveau} - {} / {} - {tues} vaincus - {}", mm_ss(temps_s), mm_ss(duree), monnaie(u64::from(or_))), 18.0, OR));
            barre(c, vie as f32 / vie_max.max(1) as f32, Color::srgb(0.75, 0.12, 0.12), format!("{vie} / {vie_max}"));
            barre(c, xp as f32 / xp_suivant.max(1) as f32, Color::srgb(0.55, 0.25, 0.85), format!("Expérience {xp} / {xp_suivant}"));
            c.spawn(texte(sorts.join("  |  "), 13.0, Color::srgb(0.6, 0.8, 1.0)));
            if let Some(t) = prochain {
                c.spawn(texte(format!("Prochain boss dans {}", mm_ss(t - temps_s)), 13.0, GRIS));
            }
            if let Some(a) = annonce {
                c.spawn(texte(a, 22.0, Color::srgb(1.0, 0.55, 0.2)));
            }
            c.spawn(Node { column_gap: Val::Px(8.0), ..default() }).with_children(|b| {
                bouton(b, "Objets", Clic::Ecran(Ecran::Objets));
                bouton(b, "Abandonner", Clic::Dire(".survie stop".into()));
            });
        });
}

/// Lit les lignes du serveur, ouvre la page au lancement (`--survie`) ou a F7.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn reception_system(
    mut s: ResMut<Survie>,
    chat: Option<ResMut<crate::chat_ui::ChatLog>>,
    time: Res<Time>,
    clavier: Res<ButtonInput<KeyCode>>,
    etat: Option<Res<State<crate::AppState>>>,
    mut ouverte_au_lancement: Local<bool>,
    grimoire: Option<ResMut<crate::spell_ui::Spellbook>>,
    mut barre_du_personnage: Local<Option<(crate::spell_ui::ActionBarState, bool)>>,
    manettes: Query<&Gamepad>,
) {
    let jeu = etat.as_ref().is_some_and(|e| *e.get() == crate::AppState::InGame);
    if !jeu {
        return;
    }
    if !*ouverte_au_lancement {
        *ouverte_au_lancement = true;
        if crate::arguments::args().any(|a| a == "--survie") {
            s.ouvrir(Ecran::Archetypes);
        }
    }
    if clavier.just_pressed(KeyCode::F7) {
        s.basculer();
    }
    // TSK-1446 C01 : l'armurerie a tout moment (F8, stick gauche enfonce, seul bouton libre de la manette ; bouton
    // « Objets » de la barre, au doigt aussi).
    if s.en_cours && (clavier.just_pressed(KeyCode::F8) || manettes.iter().any(|m| m.just_pressed(GamepadButton::LeftThumb))) {
        let ecran = if s.ecran == Ecran::Objets { Ecran::Ferme } else { Ecran::Objets };
        s.ouvrir(ecran);
    }
    if let Some(mut chat) = chat {
        let maintenant = time.elapsed_secs();
        for t in std::mem::take(&mut chat.survie) {
            match lire(&t) {
                Some(l) => {
                    if matches!(l, Ligne::Debut { .. }) && matches!(s.ecran, Ecran::Archetypes | Ecran::Zones) {
                        s.ecran = Ecran::Ferme;
                    }
                    s.recevoir(l, maintenant);
                }
                None => warn!("[survie] ligne illisible : {t}"),
            }
        }
    }
    if let Some(mut grimoire) = grimoire {
        barre_de_partie_sur_l_action(&s, &mut grimoire, &mut barre_du_personnage);
    }
}

/// TSK-1177 : pendant la partie, la barre principale montre les sorts de l'archetype (ceux du
/// personnage n'ont pas cours) ; elle est rendue telle quelle a la fin ou a l'abandon.
fn barre_de_partie_sur_l_action(s: &Survie, grimoire: &mut crate::spell_ui::Spellbook, sauvee: &mut Option<(crate::spell_ui::ActionBarState, bool)>) {
    use crate::spell_ui::{ActionBarState, ActionSlot};
    if !s.en_cours {
        if let Some((barre, boutons_du_serveur)) = sauvee.take() {
            if let Some(b) = grimoire.bars.first_mut() {
                *b = barre;
            }
            grimoire.server_buttons_received = boutons_du_serveur;
        }
        return;
    }
    if grimoire.bars.is_empty() {
        grimoire.bars.push(ActionBarState::default());
    }
    let voulue: Vec<Option<ActionSlot>> =
        (0..grimoire.bars[0].slots.len()).map(|i| s.sorts.get(i).map(|&(sort, _)| ActionSlot::Spell(sort))).collect();
    if grimoire.bars[0].slots[..] != voulue[..] {
        sauvee.get_or_insert_with(|| (grimoire.bars[0].clone(), grimoire.server_buttons_received));
        info!("[survie] barre d'action : sorts de la partie {:?}", s.sorts);
        grimoire.bars[0].slots.clone_from_slice(&voulue);
        // Sans boutons du serveur (solo), `spell_ui` regarnit sinon la barre des sorts de la classe
        // du personnage des que les cases 2 a 4 sont vides.
        grimoire.server_buttons_received = true;
    }
}

/// TSK-1430 : doigt levé sur une page de la survie (position dans la fenêtre logique), posé par `tactile.rs`. Le
/// picking de Bevy ne reçoit pas ces touchers sous Android : le bouton touché est cherché ici et activé.
#[derive(Resource, Default)]
pub struct ToucherDeSurvie(pub Option<Vec2>);

fn toucher_system(
    mut toucher: ResMut<ToucherDeSurvie>,
    fenetres: Query<&Window>,
    boutons: Query<(Entity, &ComputedNode, &UiGlobalTransform, &InheritedVisibility), With<Clic>>,
    mut commands: Commands,
) {
    let Some(p) = toucher.0.take() else { return };
    // Les nœuds sont en pixels physiques de la fenêtre (surface réduite sous Android).
    let facteur = fenetres.iter().next().map_or(1.0, |f| f.scale_factor());
    let point = p * facteur;
    if let Some((e, ..)) = boutons.iter().find(|(_, n, t, v)| v.get() && n.contains_point(**t, point)) {
        commands.trigger(Activate { entity: e });
    }
}

/// TSK-1430 : l'agrandissement d'une page est borné pour qu'elle tienne dans l'écran (la page des zones est haute).
fn ajuster_les_pages_system(mut pages: Query<(&ComputedNode, &Children, &mut UiTransform), With<PageSurvie>>, noeuds: Query<&ComputedNode>) {
    for (racine, enfants, mut transformation) in &mut pages {
        let Some(contenu) = enfants.first().and_then(|e| noeuds.get(*e).ok()) else { continue };
        if contenu.size.min_element() <= 0.0 {
            continue;
        }
        let place = racine.size * 0.96 / contenu.size;
        let voulue = echelle_des_pages().min(place.min_element()).max(0.3);
        if (transformation.scale.x - voulue).abs() > 0.01 {
            transformation.scale = Vec2::splat(voulue);
        }
    }
}

/// Un bouton active (souris, doigt ou clavier) : son `Clic`.
fn sur_activation(ev: On<Activate>, clics: Query<&Clic>, mut s: ResMut<Survie>) {
    let Ok(clic) = clics.get(ev.event().entity) else { return };
    match clic {
        Clic::Archetype(d) => {
            let ids: Vec<u32> = ARCHETYPES.iter().map(|a| a.id).collect();
            let i = ids.iter().position(|a| *a == s.archetype_de_la_page()).unwrap_or(0) as i32;
            s.archetype_vu = ids[(i + d).rem_euclid(ids.len() as i32) as usize];
            let ecran = if s.ecran == Ecran::Arbre { Ecran::Arbre } else { Ecran::Objets };
            s.ouvrir(ecran);
        }
        Clic::Dire(c) => {
            if c.starts_with(".survie equiper") || c.starts_with(".survie retirer") {
                s.a_dire.push(c.clone());
                let a = s.archetype_de_la_page();
                s.a_dire.push(format!(".survie objets {a}"));
                return;
            }
            if c.starts_with(".survie carte") {
                s.cartes.clear();
                s.version += 1;
            }
            if c.starts_with(".survie archetype") {
                s.ecran = Ecran::Ferme;
                s.fin = None;
                s.version += 1;
            }
            s.a_dire.push(c.clone());
        }
        Clic::Ecran(e) => {
            s.fin = None;
            s.ouvrir(*e);
        }
        Clic::FermerLeBilan => {
            s.fin = None;
            s.version += 1;
        }
        Clic::Heros(id) => s.choisir_le_heros(*id),
        Clic::Zone(n) => s.choisir_la_zone(*n),
    }
}

/// Dit au serveur les commandes de l'interface (comme un message tape).
fn envoi_system(
    mut s: ResMut<Survie>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    apparence: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
) {
    if s.a_dire.is_empty() {
        return;
    }
    let Some(conn) = world_conn.as_deref() else { return };
    for commande in std::mem::take(&mut s.a_dire) {
        info!("[survie] {commande}");
        conn.send(quest3d_net::world::WorldCommand::SendChatMessage {
            chat_type: quest3d_net::world::chat::CHAT_MSG_SAY as u32,
            language: crate::chat_ui::langue_parlee(apparence.as_deref()),
            target: None,
            text: commande,
        });
    }
}

/// Refait l'affichage quand l'etat change (quelques fois par seconde au plus).
#[allow(clippy::too_many_arguments)]
fn dessin_system(
    mut commands: Commands,
    s: Res<Survie>,
    time: Res<Time>,
    mut dessinee: Local<(u64, bool)>,
    polices: Option<Res<AssetServer>>,
    cache: Option<Res<crate::icon_cache::IconCache>>,
    mut images: ResMut<Assets<Image>>,
    mut icones: Local<Icones>,
) {
    if let Some(p) = polices {
        POLICE.get_or_init(|| p.load(quest3d_gui::render::chemin_de_police("fonts/frizqt__.ttf")));
    }
    let maintenant = time.elapsed_secs();
    // L'annonce s'efface d'elle-meme : un redessin quand elle expire.
    let annonce_vive = s.annonce.as_ref().is_some_and(|(_, t)| maintenant - t < 4.0);
    if dessinee.0 == s.version && dessinee.1 == annonce_vive {
        return;
    }
    *dessinee = (s.version, annonce_vive);
    // TSK-1163 : suppression en masse.
    commands.despawn_all::<With<RacineSurvie>>();
    if s.en_cours {
        barre_de_partie(&mut commands, &s, maintenant);
    }
    match (&s.fin, s.ecran) {
        (_, Ecran::Archetypes) => page_des_archetypes(&mut commands),
        (_, Ecran::Zones) => page_des_zones(&mut commands, &s),
        (_, Ecran::Objets) => {
            for (_, nom) in ICONES_D_EMPLACEMENT {
                if !icones.contains_key(nom) {
                    let h = crate::role_icons::icone_depuis_mpq(cache.as_deref(), &mut images, nom);
                    icones.insert(nom, h);
                }
            }
            page_des_objets(&mut commands, &s, icones.clone())
        }
        (_, Ecran::Arbre) => page_de_l_arbre(&mut commands, &s),
        (Some(fin), Ecran::Ferme) => bilan(&mut commands, fin, s.eclats_de_la_fin),
        (None, Ecran::Ferme) if !s.cartes.is_empty() => page_des_cartes(&mut commands, &s),
        _ => {}
    }
}

/// TSK-1445 : entrees des coffres poses par le serveur de survie (`survie::adaptateur`, gardien et grand coffre).
const COFFRES_DE_SURVIE: [u32; 2] = [2843, 185220];

/// TSK-1445 : l'etiquette du coffre le plus proche, sur lui a l'ecran, au bord de l'ecran (de son cote) quand il
/// est hors champ.
#[derive(Component)]
struct MarqueDuCoffre;

#[allow(clippy::type_complexity)] // systeme Bevy (filtres de requetes)
fn marque_du_coffre_system(
    mut commands: Commands,
    s: Res<Survie>,
    noms: Option<Res<crate::net_entities::NameCache>>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    avatar_q: Query<&GlobalTransform, With<crate::camera_follow::Avatar>>,
    objets: Query<(&crate::net_entities::RemoteEntity, &GlobalTransform)>,
    mut marque: Query<(Entity, &mut Node, &mut Text), With<MarqueDuCoffre>>,
) {
    let coffre = (|| {
        let noms = noms.as_ref().filter(|_| s.en_cours)?;
        let pieds = avatar_q.single().ok()?.translation();
        let (camera, global) = camera_q.single().ok()?;
        let p = objets
            .iter()
            .filter(|(r, _)| noms.gameobject_guid_to_entry.get(&r.guid).is_some_and(|e| COFFRES_DE_SURVIE.contains(e)))
            .map(|(_, t)| t.translation())
            .min_by(|a, b| a.distance(pieds).total_cmp(&b.distance(pieds)))?;
        let taille = camera.logical_viewport_size()?;
        let ecran = camera.world_to_viewport(global, p + Vec3::Y * 1.5).ok();
        // Derriere la camera ou hors champ : au bord, dans la direction du coffre vue du dessus.
        let ecran = ecran.filter(|e| e.x > 0.0 && e.y > 0.0 && e.x < taille.x && e.y < taille.y).unwrap_or_else(|| {
            let d = global.affine().inverse().transform_vector3(p - pieds);
            // Repere de la camera : x a droite, y en haut, -z devant ; devant et en haut montent a l'ecran.
            taille / 2.0 + Vec2::new(d.x, d.z - d.y).normalize_or_zero() * taille.length()
        });
        let ecran = ecran.clamp(Vec2::new(60.0, 40.0), taille - Vec2::new(200.0, 40.0));
        Some((ecran, p.distance(pieds)))
    })();
    match (coffre, marque.single_mut()) {
        (Some((e, d)), Ok((_, mut node, mut texte))) => {
            node.left = Val::Px(e.x - 60.0);
            node.top = Val::Px(e.y - 55.0);
            let t = format!("Coffre ({d:.0} m) : F, clic ou manette");
            if texte.0 != t {
                texte.0 = t;
            }
        }
        (Some((e, _)), Err(_)) => {
            commands.spawn((
                Node { position_type: PositionType::Absolute, left: Val::Px(e.x - 60.0), top: Val::Px(e.y - 55.0), ..default() },
                GlobalZIndex(930),
                MarqueDuCoffre,
                texte("Coffre", 18.0, Color::srgb(1.0, 0.85, 0.2)),
                TextShadow::default(),
            ));
        }
        (None, Ok((entite, ..))) => commands.entity(entite).despawn(),
        (None, Err(_)) => {}
    }
}

pub struct SurviePlugin;

impl Plugin for SurviePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Survie>().init_resource::<ToucherDeSurvie>().add_observer(sur_activation).add_systems(PreUpdate, toucher_system).add_systems(PostUpdate, ajuster_les_pages_system.after(bevy::ui::UiSystems::Layout)).add_systems(Update, (reception_system, envoi_system, dessin_system).chain()).add_systems(Update, marque_du_coffre_system);
    }
}

#[cfg(test)]
mod tests {

    /// TSK-1189 C03 : chaque emplacement du butin a son icone.
    #[test]
    fn chaque_emplacement_a_son_icone() {
        for e in quest3d_serveur::survie::butin::Emplacement::TOUS {
            assert!(icone_d_emplacement(e.libelle()).is_some(), "{}", e.libelle());
        }
    }

    /// TSK-1189 C02 : l'or s'affiche en pieces du jeu.
    #[test]
    fn la_monnaie_s_ecrit_en_pieces() {
        assert_eq!((monnaie(7), monnaie(1234), monnaie(1_002_003)), ("7 pc".to_string(), "12 pa 34 pc".to_string(), "100 po 20 pa 3 pc".to_string()));
    }

    use super::*;

    #[test]
    fn la_barre_montre_les_sorts_de_la_partie_puis_revient() {
        use crate::spell_ui::{ActionSlot, Spellbook};
        let mut g = Spellbook::default();
        if g.bars.is_empty() {
            g.bars.push(Default::default());
        }
        g.bars[0].slots[0] = Some(ActionSlot::Spell(78));
        let avant = g.bars[0].slots;
        let mut sauvee = None;
        let mut s = Survie { en_cours: true, sorts: vec![(403, 1), (8042, 1)], ..Default::default() };
        barre_de_partie_sur_l_action(&s, &mut g, &mut sauvee);
        assert_eq!(g.bars[0].slots[0], Some(ActionSlot::Spell(403)));
        assert_eq!(g.bars[0].slots[1], Some(ActionSlot::Spell(8042)));
        assert_eq!(g.bars[0].slots[2], None);
        s.en_cours = false;
        barre_de_partie_sur_l_action(&s, &mut g, &mut sauvee);
        assert_eq!(g.bars[0].slots, avant);
        assert!(!g.server_buttons_received, "le regarnissage par defaut revient apres la partie");
    }

    /// TSK-1157 Q3 : heros, puis zone : le choix d'un heros ouvre les zones et demande la progression ;
    /// une zone verrouillee ne lance rien ; une zone ouverte dit la zone puis le heros. Toute zone
    /// ouverte est proposee au heros, sans regarder son niveau.
    #[test]
    fn le_heros_puis_la_zone() {
        let mut s = Survie::default();
        s.basculer();
        s.choisir_le_heros(7);
        assert_eq!((s.ecran, s.a_dire.clone()), (Ecran::Zones, vec![".survie zones".to_string()]));
        s.a_dire.clear();
        s.recevoir(Ligne::Zones { ouvertes: vec![1, 2, 3], terminees: vec![1, 2] }, 0.0);
        assert_eq!(s.zones_ouvertes, vec![1, 2, 3]);
        assert!(s.page.is_empty(), "la ligne zones n'entre pas dans la page des objets");
        s.choisir_la_zone(4);
        assert!(s.a_dire.is_empty() && s.ecran == Ecran::Zones, "zone 4 verrouillee");
        s.choisir_la_zone(3);
        assert_eq!(s.a_dire, vec![".survie zone 3".to_string(), ".survie archetype 7".to_string()]);
        assert_eq!(s.ecran, Ecran::Ferme);
        s.recevoir(Ligne::Debut { archetype: 7, duree_s: 900.0, boss_s: vec![] }, 1.0);
        assert_eq!(s.zones_ouvertes, vec![1, 2, 3], "la progression survit au debut de partie");
    }

    /// TSK-1446 C01/C05 : en partie, l'armurerie met en pause a l'ouverture et reprend a la fermeture ; hors partie,
    /// la page des objets ne dit ni l'un ni l'autre.
    #[test]
    fn l_armurerie_met_la_partie_en_pause() {
        let mut s = Survie::default();
        s.ouvrir(Ecran::Objets);
        s.ouvrir(Ecran::Ferme);
        assert!(!s.a_dire.iter().any(|c| c.contains("pause") || c.contains("reprendre")));
        s.recevoir(Ligne::Debut { archetype: 8, duree_s: 900.0, boss_s: vec![] }, 0.0);
        s.a_dire.clear();
        s.ouvrir(Ecran::Objets);
        assert_eq!(s.a_dire, vec![".survie pause".to_string(), ".survie objets 8".to_string()]);
        s.a_dire.clear();
        s.ouvrir(Ecran::Ferme);
        assert_eq!(s.a_dire, vec![".survie reprendre".to_string()]);
    }

    #[test]
    fn la_partie_suit_les_lignes_du_serveur() {
        let mut s = Survie::default();
        s.basculer();
        assert_eq!(s.ecran, Ecran::Archetypes);
        s.recevoir(Ligne::Debut { archetype: 8, duree_s: 900.0, boss_s: vec![180.0] }, 0.0);
        assert!(s.en_cours);
        s.basculer();
        assert_eq!(s.a_dire, vec![".survie stop".to_string()], "en partie, le bouton abandonne");
        s.recevoir(Ligne::Cartes(vec![Carte::Vie]), 1.0);
        assert_eq!(s.cartes.len(), 1);
        s.recevoir(Ligne::Objet { origine: "partie".into(), rarete: 2, emplacement: "Arme".into(), niveau: 12, nom: String::new(), affixes: String::new(), ecart: String::new() }, 2.0);
        assert_eq!(s.trouves.len(), 1);
        assert!(s.annonce.as_ref().is_some_and(|(a, _)| a.contains("Arme")));
        // Reponse a `.survie objets` : rassemblee jusqu'a `objets_fin`, sans compter comme butin.
        s.recevoir(Ligne::Profil { parties: 1, victoires: 0, meilleur_temps_s: 60.0, meilleur_niveau: 3, reserve: 1, or_: 0 }, 3.0);
        s.recevoir(Ligne::Objet { origine: "reserve".into(), rarete: 1, emplacement: "Tete".into(), niveau: 5, nom: String::new(), affixes: String::new(), ecart: String::new() }, 3.0);
        assert!(s.page.is_empty());
        s.recevoir(Ligne::ObjetsFin, 3.0);
        assert_eq!(s.page.len(), 2);
        assert_eq!(s.trouves.len(), 1);
        s.recevoir(Ligne::Fin { victoire: false, temps_s: 200.0, niveau: 4, tues: 50, objets: 1, or_: 0 }, 4.0);
        assert!(!s.en_cours && s.fin.is_some() && s.cartes.is_empty());
    }

    /// TSK-1157 Q1 : la page de l'arbre demande l'arbre du heros ; les lignes `arbre`, `relances` et
    /// `eclats` sont gardees (pas dans la page des objets) ; `debut` remet les relances et les eclats a
    /// zero, la ligne `relances` qui le suit les reprend.
    #[test]
    fn l_arbre_les_relances_et_les_eclats_du_bilan() {
        let mut s = Survie { archetype_vu: 8, ..Default::default() };
        s.ouvrir(Ecran::Arbre);
        assert_eq!(s.a_dire, vec![".survie arbre 8".to_string()]);
        let arbre = Ligne::Arbre { archetype: 8, eclats: 30, sorts: vec![133, 116], noeuds: vec![("m0".into(), 15, ETAT_ACQUIS), ("e0".into(), 40, ETAT_DISPONIBLE)] };
        s.recevoir(arbre.clone(), 0.0);
        assert_eq!(s.arbre, Some(arbre));
        assert!(s.reception.is_empty());
        s.recevoir(Ligne::Debut { archetype: 8, duree_s: 900.0, boss_s: vec![] }, 1.0);
        s.recevoir(Ligne::Relances(1), 1.0);
        assert_eq!(s.relances, 1);
        s.recevoir(Ligne::Fin { victoire: false, temps_s: 130.0, niveau: 3, tues: 9, objets: 0, or_: 0 }, 2.0);
        s.recevoir(Ligne::Eclats { gagnes: 2, solde: 32, niveau: 3 }, 2.0);
        assert_eq!(s.eclats_de_la_fin, Some((2, 32, 3)));
        assert_eq!(bonus_de_niveau(3), "dont bonus de niveau du héros : +3 (niveau 3, avant le multiplicateur de zone)");
        s.recevoir(Ligne::Debut { archetype: 8, duree_s: 900.0, boss_s: vec![] }, 3.0);
        assert_eq!((s.relances, s.eclats_de_la_fin), (0, None));
        assert!(s.arbre.is_some(), "l'arbre reste connu");
        assert_eq!(libelle_de_noeud("a2").0, "Apogée");
        assert_eq!(libelle_de_noeud("h3").0, "Second souffle");
    }
}
