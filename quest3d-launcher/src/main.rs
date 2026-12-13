//! TSK-988 : launcher Quest3D. `cargo run -p quest3d-launcher`.
//!
//! Fenetre native (eframe / egui). TSK-1288 : deux parcours, WotLK 3.3.5a et Cataclysm Classic 4.4.x,
//! choisis en haut du panneau central ; chacun a ses onglets (Essentiel, Compte, Jeu et affichage, Donnees
//! du client, Avance) ou ne paraissent que ses reglages et les reglages communs (`reglages::rattachement`).
//! A gauche : « Jouer WotLK », « Jouer Cata » (chacun lance sa version, desactive sans son client), puis la
//! partie solo et le mode survie (WotLK seulement : le monde local est 3.3.5). Profils nommes, ecriture des reglages
//! la ou le client les lit (`quest3d/cvars.json`, `connection.json`, `WTF/*`), variables
//! d'environnement et options passees au processus, lancement du client, du serveur local
//! (`quest3d-serveur`), d'un replay ou d'un scenario, journal des processus. Onglet GenAssets
//! (TSK-1010) : generation des assets derives du client choisi (TSK-1009).

mod gen_assets;
mod installation;
mod lancement;
mod profils;
mod reglages;
mod serveurs;

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};

use gen_assets::GenAssets;
use lancement::{Detection, Processus, Programme};
use profils::{Emplacements, Profil};
use reglages::{Categorie, Cible, Genre, Reglage, Section, Version, REGLAGES};

const OR: Color32 = Color32::from_rgb(222, 178, 70);
const FOND: Color32 = Color32::from_rgb(22, 20, 28);
const PANNEAU: Color32 = Color32::from_rgb(34, 31, 42);
const VERT: Color32 = Color32::from_rgb(120, 200, 120);
const ROUGE: Color32 = Color32::from_rgb(220, 90, 90);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1040.0, 720.0]).with_min_inner_size([820.0, 560.0]).with_title("Quest3D"),
        ..Default::default()
    };
    // TSK-1048 : `--solo` demarre tout de suite une partie solo.
    let solo = std::env::args().any(|a| a == "--solo");
    eframe::run_native(
        "Quest3D",
        options,
        Box::new(move |cc| {
            let mut launcher = Launcher::nouveau(&cc.egui_ctx);
            if solo {
                launcher.jouer_en_solo();
            }
            Ok(Box::new(launcher))
        }),
    )
}

struct Launcher {
    emplacements: Emplacements,
    profils: Vec<Profil>,
    courant: Profil,
    nouveau_nom: String,
    /// TSK-1048 : l'onglet affiche (quatre au lieu des neuf categories).
    section: Section,
    detection: Detection,
    processus: Vec<Processus>,
    message: Option<(String, bool)>,
    chemin_import: String,
    filtre: String,
    gen_assets: GenAssets,
    /// Diagnostic des assets du profil courant (relu a la detection et apres une generation).
    diagnostic_assets: quest3d_assets::Diagnostic,
    /// TSK-1048 C04 : captures des quatre onglets (`QUEST3D_LAUNCHER_CAPTURE=<dossier>`).
    capture: Option<Capture>,
    /// TSK-1233 : serveurs proposes (WotLK, Cata, `serveurs.json`).
    serveurs: Vec<serveurs::Serveur>,
    /// TSK-1450 lot 7 : le parcours « Installation » est affiche a la place des onglets.
    installation: bool,
    /// Outils detectes a l'ouverture du parcours (`None` : pas encore).
    outils: Option<installation::Outils>,
    execution: Option<installation::Execution>,
    /// Place libre du telephone, mesuree par l'action « df ».
    place_libre: Option<u64>,
}

/// Capture du rendu du lanceur, onglet par onglet, puis fermeture.
struct Capture {
    dossier: PathBuf,
    etape: usize,
    images: u32,
    demandee: bool,
}

impl Launcher {
    fn nouveau(ctx: &egui::Context) -> Self {
        let mut visuels = egui::Visuals::dark();
        visuels.panel_fill = FOND;
        visuels.window_fill = PANNEAU;
        visuels.extreme_bg_color = Color32::from_rgb(16, 14, 20);
        visuels.selection.bg_fill = OR.gamma_multiply(0.35);
        visuels.hyperlink_color = OR;
        visuels.widgets.active.bg_fill = OR.gamma_multiply(0.6);
        visuels.widgets.hovered.bg_fill = OR.gamma_multiply(0.3);
        // TSK-1048 : le theme sombre impose ; sinon eframe suit le systeme (clair) et ces couleurs
        // ne s appliquent qu au theme sombre inutilise (libelles et champs clairs).
        ctx.set_theme(egui::ThemePreference::Dark);
        // TSK-1158 : style plus moderne : coins arrondis, boutons plus aeres, bordures discretes.
        visuels.window_corner_radius = egui::CornerRadius::same(10);
        visuels.widgets.noninteractive.corner_radius = egui::CornerRadius::same(8);
        visuels.widgets.inactive.corner_radius = egui::CornerRadius::same(8);
        visuels.widgets.hovered.corner_radius = egui::CornerRadius::same(8);
        visuels.widgets.active.corner_radius = egui::CornerRadius::same(8);
        visuels.widgets.inactive.bg_fill = Color32::from_rgb(44, 40, 54);
        visuels.widgets.inactive.weak_bg_fill = Color32::from_rgb(44, 40, 54);
        visuels.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, OR);
        ctx.set_visuals(visuels);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(12.0, 6.0);
            s.spacing.interact_size.y = 26.0;
        });
        let emplacements = Emplacements::detecter();
        let profils = profils::lister(&emplacements.dossier_des_profils());
        let courant = profils.first().cloned().unwrap_or_else(|| profils::relire(&emplacements));
        let detection = lancement::detecter(&courant, &emplacements.racine);
        let diagnostic_assets = gen_assets::diagnostic(&emplacements.racine, &profil_d_interface(&courant), detection.client_mpq.as_deref());
        let serveurs = serveurs::lister(&emplacements.config);
        let capture = std::env::var_os("QUEST3D_LAUNCHER_CAPTURE").map(|d| Capture { dossier: PathBuf::from(d), etape: 0, images: 0, demandee: false });
        let mut courant = courant;
        if capture.is_some() {
            courant.choisir_version(Version::Wotlk);
        }
        Self {
            emplacements,
            profils,
            courant,
            nouveau_nom: String::new(),
            section: Section::Essentiel,
            detection,
            processus: Vec::new(),
            message: None,
            chemin_import: String::new(),
            filtre: String::new(),
            gen_assets: GenAssets::default(),
            diagnostic_assets,
            capture,
            serveurs,
            installation: false,
            outils: None,
            execution: None,
            place_libre: None,
        }
    }

    /// Relit la detection et le diagnostic des assets (changement de profil, de client, fin de generation).
    fn redetecter(&mut self) {
        self.detection = lancement::detecter(&self.courant, &self.emplacements.racine);
        self.diagnostic_assets = gen_assets::diagnostic(&self.emplacements.racine, &profil_d_interface(&self.courant), self.detection.client_mpq.as_deref());
    }

    fn signaler(&mut self, texte: impl Into<String>, erreur: bool) {
        let texte = texte.into();
        // Aussi sur la sortie : trace d'un lancement sans regarder la fenetre.
        println!("[lanceur] {}{texte}", if erreur { "ERREUR " } else { "" });
        self.message = Some((texte, erreur));
    }

    fn enregistrer_le_profil(&mut self) {
        match profils::enregistrer(&self.emplacements.dossier_des_profils(), &self.courant) {
            Ok(()) => {
                self.profils = profils::lister(&self.emplacements.dossier_des_profils());
                self.signaler(format!("Profil « {} » enregistre.", self.courant.nom), false);
            }
            Err(e) => self.signaler(format!("Profil non enregistre : {e}"), true),
        }
    }

    /// TSK-1288 : rend `v` active, puis la lance.
    fn jouer_la_version(&mut self, v: Version) {
        self.courant.choisir_version(v);
        self.jouer(Vec::new());
    }

    /// Ecrit les reglages de la version active puis lance le client (et le serveur local s'il est demande,
    /// WotLK seulement).
    fn jouer(&mut self, args_en_plus: Vec<String>) {
        if let Some(r) = lancement::raison_d_indisponibilite(self.courant.version(), &self.detection) {
            self.signaler(r, true);
            return;
        }
        match profils::appliquer(&self.courant.projete(), &self.emplacements) {
            Ok(ecrits) => self.signaler(format!("{} fichier(s) ecrit(s).", ecrits.len()), false),
            Err(e) => {
                self.signaler(format!("Reglages non ecrits : {e}"), true);
                return;
            }
        }
        let serveur_voulu = self.courant.version() == Version::Wotlk && self.courant.valeur(reglages::reglage(Cible::Serveur, "actif").expect("actif")) == "1";
        if serveur_voulu && !self.processus.iter().any(|p| p.programme == Programme::Serveur) {
            self.lancer_le_serveur();
            let port = self.port_du_serveur_local();
            if !lancement::attendre_le_port("127.0.0.1", port, Duration::from_secs(10)) {
                self.signaler(format!("Le serveur local ne repond pas sur le port {port} : client lance quand meme."), true);
            }
        }
        self.lancer_le_client(args_en_plus);
    }

    /// TSK-991 etape 10 : « Jouer a deux » : WotLK, ecran partage, deux comptes ; le serveur local s'il
    /// est demande. Seul ce lancement transmet le groupe « Deux joueurs » (`Profil::projete_a_deux`).
    fn jouer_a_deux(&mut self) {
        if let Some(r) = lancement::raison_d_indisponibilite_a_deux(&self.courant, &self.detection) {
            self.signaler(r, true);
            return;
        }
        self.courant.choisir_version(Version::Wotlk);
        let projete = self.courant.projete_a_deux();
        if let Err(e) = profils::appliquer(&projete, &self.emplacements) {
            self.signaler(format!("Reglages non ecrits : {e}"), true);
            return;
        }
        let serveur_voulu = self.courant.valeur(reglages::reglage(Cible::Serveur, "actif").expect("actif")) == "1";
        if serveur_voulu && !self.processus.iter().any(|p| p.programme == Programme::Serveur) {
            self.lancer_le_serveur();
            let port = self.port_du_serveur_local();
            if !lancement::attendre_le_port("127.0.0.1", port, Duration::from_secs(10)) {
                self.signaler(format!("Le serveur local ne repond pas sur le port {port} : client lance quand meme."), true);
            }
        }
        self.lancer_le_client_projete(&projete, Vec::new());
    }

    fn lancer_le_client(&mut self, args_en_plus: Vec<String>) {
        // TSK-1288 : seuls les reglages de la version active et les communs partent au client.
        let projete = self.courant.projete();
        self.lancer_le_client_projete(&projete, args_en_plus);
    }

    fn lancer_le_client_projete(&mut self, projete: &Profil, args_en_plus: Vec<String>) {
        let mut args = lancement::arguments_du_client(projete);
        args.extend(args_en_plus);
        let env = lancement::environnement_avec_detection(projete, &self.detection);
        let exe = self.detection.executable_client.clone();
        match Processus::lancer(Programme::Client, &exe, &args, &env, &self.emplacements.racine) {
            Ok(p) => {
                self.processus.push(p);
                self.signaler("Client lance.", false);
            }
            Err(e) => self.signaler(format!("Client non lance ({}) : {e}", exe.display()), true),
        }
    }

    fn port_du_serveur_local(&self) -> u16 {
        self.courant.valeur(reglages::reglage(Cible::Serveur, "port-auth").expect("port-auth")).parse().unwrap_or(3724)
    }

    /// TSK-1050 : « Jouer en solo ». Le client heberge le monde et entre seul en jeu : ni serveur
    /// a lancer, ni port, ni ecran de connexion.
    fn jouer_en_solo(&mut self) {
        self.courant.choisir_version(Version::Wotlk);
        if let Err(e) = profils::appliquer(&self.courant.projete(), &self.emplacements) {
            self.signaler(format!("Reglages non ecrits : {e}"), true);
            return;
        }
        self.lancer_le_client(lancement::arguments_du_solo(&self.courant));
    }

    /// TSK-1157 : « Mode survie » : une partie solo qui ouvre le choix de l'archetype.
    fn jouer_en_survie(&mut self) {
        self.courant.choisir_version(Version::Wotlk);
        if let Err(e) = profils::appliquer(&self.courant.projete(), &self.emplacements) {
            self.signaler(format!("Reglages non ecrits : {e}"), true);
            return;
        }
        self.lancer_le_client(lancement::arguments_de_la_survie(&self.courant));
    }

    fn lancer_le_serveur(&mut self) {
        let args = lancement::arguments_du_serveur(&self.courant);
        let exe = self.detection.executable_serveur.clone();
        match Processus::lancer(Programme::Serveur, &exe, &args, &Default::default(), &self.emplacements.racine) {
            Ok(p) => {
                self.processus.push(p);
                self.signaler("Serveur local lance.", false);
            }
            Err(e) => self.signaler(format!("Serveur non lance ({}) : {e}", exe.display()), true),
        }
    }

    fn arreter(&mut self, programme: Programme) {
        lancement::arreter(&mut self.processus, programme);
    }

    fn entete(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            dessiner_le_logo(ui, 34.0);
            ui.label(RichText::new("QUEST3D").color(OR).size(26.0).strong());
            ui.add_space(16.0);
            ui.label("Profil");
            let mut choisi: Option<Profil> = None;
            egui::ComboBox::from_id_salt("profil").selected_text(self.courant.nom.clone()).show_ui(ui, |ui| {
                for p in &self.profils {
                    if ui.selectable_label(p.nom == self.courant.nom, &p.nom).clicked() {
                        choisi = Some(p.clone());
                    }
                }
            });
            if let Some(p) = choisi {
                self.courant = p;
                self.redetecter();
            }
            if ui.button("Enregistrer").on_hover_text("Enregistre le profil courant").clicked() {
                self.enregistrer_le_profil();
            }
            ui.menu_button("Gerer", |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.nouveau_nom).hint_text("nouveau profil").desired_width(160.0));
                if ui.button("Creer depuis le profil courant").clicked() && !self.nouveau_nom.trim().is_empty() {
                    let mut p = self.courant.clone();
                    p.nom = self.nouveau_nom.trim().to_string();
                    self.courant = p;
                    self.nouveau_nom.clear();
                    self.enregistrer_le_profil();
                    ui.close_menu();
                }
                if ui.button("Supprimer le profil courant").clicked() {
                    let nom = self.courant.nom.clone();
                    match profils::supprimer(&self.emplacements.dossier_des_profils(), &nom) {
                        Ok(()) => {
                            self.profils = profils::lister(&self.emplacements.dossier_des_profils());
                            self.courant = self.profils.first().cloned().unwrap_or_else(|| profils::relire(&self.emplacements));
                            self.signaler(format!("Profil « {nom} » supprime."), false);
                        }
                        Err(e) => self.signaler(format!("Suppression : {e}"), true),
                    }
                    ui.close_menu();
                }
                if ui.button("Relire le client").on_hover_text("Reprend les valeurs des fichiers du client").clicked() {
                    let nom = self.courant.nom.clone();
                    self.courant = profils::relire(&self.emplacements);
                    self.courant.nom = nom;
                    ui.close_menu();
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let etat = |ok: bool, texte: &str| RichText::new(format!("{} {texte}", if ok { "✔" } else { "×" })).color(if ok { VERT } else { ROUGE });
                ui.label(etat(self.diagnostic_assets.est_complet(), "Assets")).on_hover_text(self.diagnostic_assets.message(&profil_d_interface(&self.courant)));
                ui.label(etat(self.detection.client_casc.is_some(), "Client Cata"));
                ui.label(etat(self.detection.client_mpq.is_some(), "Client WotLK"));
            });
        });
    }

    /// TSK-1048 : la colonne de gauche, trois actions, l'etat, le journal replie.
    fn colonne_des_actions(&mut self, ui: &mut egui::Ui) {
        let client_actif = self.processus.iter().any(|p| p.programme == Programme::Client);
        let serveur_actif = self.processus.iter().any(|p| p.programme == Programme::Serveur);
        let occupe = client_actif;
        let host = reglages::reglage(Cible::Connexion, "host").expect("host");
        let zone = self.courant.valeur(reglages::reglage(Cible::Serveur, "zone").expect("zone"));
        let bots = self.courant.valeur(reglages::reglage(Cible::Serveur, "bots").expect("bots"));
        // TSK-1288 : un lancement rapide par version, desactive (avec la raison) sans son client.
        for (v, titre) in [(Version::Wotlk, "Jouer WotLK"), (Version::Cata, "Jouer Cata")].into_iter().filter(|(v, _)| Version::TOUTES.contains(v)) {
            let raison = lancement::raison_d_indisponibilite(v, &self.detection);
            let detail = format!("{} · {}", v.libelle(), self.courant.valeur_de(v, host));
            let reponse = carte(ui, titre, &detail, !occupe && raison.is_none());
            let reponse = match raison {
                Some(r) => reponse.on_disabled_hover_text(r),
                None => reponse.on_hover_text(format!("Lance le client en {} sur le serveur de son onglet Compte", v.libelle())),
            };
            if reponse.clicked() {
                self.jouer_la_version(v);
            }
            if let Some(r) = raison {
                ui.label(RichText::new(r).small().color(Color32::GRAY));
            }
            ui.add_space(8.0);
        }
        let wotlk = !occupe && lancement::raison_d_indisponibilite(Version::Wotlk, &self.detection).is_none();
        let detail_solo = format!("WotLK · {} · {bots} bot{}", nom_de_zone(&zone), if bots == "0" || bots == "1" { "" } else { "s" });
        if carte(ui, "Jouer en solo", &detail_solo, wotlk).on_hover_text("WotLK : le client heberge la partie et entre directement en jeu, sans serveur ni connexion (pas d'equivalent Cata)").clicked() {
            self.jouer_en_solo();
        }
        ui.add_space(8.0);
        // TSK-991 etape 10 : deux joueurs sur un ecran (WotLK) : deux comptes, manette au joueur 2.
        let compte_2 = self.courant.valeur(reglages::reglage(Cible::Env, "QUEST3D_SESSION2_COMPTE").expect("QUEST3D_SESSION2_COMPTE"));
        let raison_a_deux = lancement::raison_d_indisponibilite_a_deux(&self.courant, &self.detection);
        let detail_a_deux = format!("WotLK · {} · joueur 2 : {}", self.courant.valeur_de(Version::Wotlk, host), if compte_2.is_empty() { "a saisir" } else { &compte_2 });
        let reponse = carte(ui, "Jouer a deux", &detail_a_deux, !occupe && raison_a_deux.is_none());
        let reponse = match &raison_a_deux {
            Some(r) => reponse.on_disabled_hover_text(r.as_str()),
            None => reponse.on_hover_text("Ecran partage : joueur 1 a gauche (clavier et souris), joueur 2 a droite (manette), chacun son compte"),
        };
        if reponse.clicked() {
            self.jouer_a_deux();
        }
        if let (Some(r), false) = (&raison_a_deux, occupe) {
            ui.label(RichText::new(r.as_str()).small().color(Color32::GRAY));
        }
        ui.add_space(8.0);
        if carte(ui, "Mode survie", "WotLK · choix du heros, sorts automatiques, butin", wotlk).on_hover_text("Partie solo : choisissez un archetype, tenez 15 minutes face aux vagues et aux boss").clicked() {
            self.jouer_en_survie();
        }
        ui.add_space(10.0);
        if client_actif || serveur_actif {
            ui.horizontal(|ui| {
                if client_actif && ui.button("Arreter le client").clicked() {
                    self.arreter(Programme::Client);
                }
                if serveur_actif && ui.button("Arreter le serveur").clicked() {
                    self.arreter(Programme::Serveur);
                }
            });
        }
        if let Some((texte, erreur)) = &self.message {
            ui.label(RichText::new(texte).color(if *erreur { ROUGE } else { VERT }));
        }
        ui.add_space(6.0);
        egui::CollapsingHeader::new("Journal des processus").default_open(false).show(ui, |ui| self.journal(ui));
        egui::CollapsingHeader::new("Detection").default_open(false).show(ui, |ui| self.detection_detaillee(ui));
    }

    fn detection_detaillee(&mut self, ui: &mut egui::Ui) {
        let coche = |ok: bool| if ok { RichText::new("✔").color(VERT) } else { RichText::new("×").color(ROUGE) };
        let lignes = [
            (self.detection.client_mpq.is_some(), "client WotLK (Data)".to_string()),
            (self.detection.client_casc.is_some(), "client Cata (CASC 4.4.x)".to_string()),
            (self.diagnostic_assets.est_complet(), "assets generes".to_string()),
            (self.detection.ffmpeg, "ffmpeg (video, direct, films)".to_string()),
            (self.detection.piper, "piper (synthese vocale)".to_string()),
            (self.detection.executable_client.is_file(), format!("quest3d ({})", self.detection.executable_client.display())),
            (self.detection.executable_serveur.is_file(), format!("quest3d-serveur ({})", self.detection.executable_serveur.display())),
        ];
        for (ok, texte) in lignes {
            ui.horizontal(|ui| {
                ui.label(coche(ok));
                ui.label(texte);
            });
        }
        if ui.small_button("Redetecter").clicked() {
            self.redetecter();
        }
    }

    /// Les onglets et leur contenu.
    fn panneau_central(&mut self, ui: &mut egui::Ui) {
        // TSK-1288 : le parcours, memorise dans le profil (protocole de la version).
        ui.horizontal(|ui| {
            for v in Version::TOUTES {
                let choisi = self.courant.version() == v;
                let allume = choisi && !self.installation;
                let texte = RichText::new(v.libelle()).size(17.0).strong().color(if allume { Color32::BLACK } else { OR });
                let bouton = egui::Button::new(texte).fill(if allume { OR } else { PANNEAU }).stroke(egui::Stroke::new(1.5_f32, OR)).min_size([230.0, 34.0].into());
                let clic = ui.add(bouton).clicked();
                if clic {
                    self.installation = false;
                }
                if clic && !choisi {
                    self.courant.choisir_version(v);
                    if self.capture.is_none() {
                        self.enregistrer_le_profil();
                    }
                }
            }
            // TSK-1450 lot 7 : le parcours d'installation (WotLK seul).
            let texte = RichText::new("Installation").size(17.0).strong().color(if self.installation { Color32::BLACK } else { OR });
            let bouton = egui::Button::new(texte).fill(if self.installation { OR } else { PANNEAU }).stroke(egui::Stroke::new(1.5_f32, OR)).min_size([160.0, 34.0].into());
            if ui.add(bouton).clicked() {
                self.installation = true;
                if self.outils.is_none() {
                    self.outils = Some(installation::detecter_outils(&installation::Systeme));
                }
            }
        });
        ui.add_space(6.0);
        if self.installation {
            egui::Frame::new().fill(PANNEAU).corner_radius(6.0).inner_margin(14.0).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("installation").auto_shrink([false, false]).show(ui, |ui| self.parcours_installation(ui));
            });
            return;
        }
        ui.horizontal(|ui| {
            for s in Section::TOUTES {
                let choisi = self.section == s;
                let texte = RichText::new(s.libelle()).size(15.0).color(if choisi { Color32::BLACK } else { Color32::LIGHT_GRAY });
                let bouton = egui::Button::new(if choisi { texte.strong() } else { texte }).fill(if choisi { OR } else { PANNEAU }).min_size([0.0, 30.0].into());
                if ui.add(bouton).clicked() {
                    self.section = s;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.filtre).hint_text("chercher un reglage").desired_width(170.0));
            });
        });
        ui.add_space(8.0);
        egui::Frame::new().fill(PANNEAU).corner_radius(6.0).inner_margin(14.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("onglet").auto_shrink([false, false]).show(ui, |ui| {
                if !self.filtre.trim().is_empty() {
                    self.resultats_du_filtre(ui);
                    return;
                }
                match self.section {
                    Section::Essentiel => self.onglet_essentiel(ui),
                    Section::Compte => self.onglet_compte(ui),
                    Section::JeuEtAffichage => {
                        for c in [Categorie::Affichage, Categorie::Jeu, Categorie::Son, Categorie::Qualite] {
                            self.groupe(ui, c, None);
                        }
                        ui.label(RichText::new("La qualite graphique se regle aussi dans le jeu : Echap > Video > Quest3D.").color(Color32::GRAY));
                    }
                    Section::DonneesDuClient => self.grille(ui, "donnees", reglages::de_la_categorie(Categorie::ClientEtDonnees).collect()),
                    Section::Avance => self.onglet_avance(ui),
                }
            });
        });
    }

    /// TSK-1158 : les choix simples ; le detail de chaque reglage est dans les onglets suivants.
    fn onglet_essentiel(&mut self, ui: &mut egui::Ui) {
        let preset = reglages::reglage(Cible::Cvar, "quest3dGraphicsPreset").expect("quest3dGraphicsPreset");
        let hd = reglages::reglage(Cible::Cvar, "quest3dPersonnagesHd").expect("quest3dPersonnagesHd");
        let forever = reglages::reglage(Cible::Env, "QUEST3D_FOREVER").expect("QUEST3D_FOREVER");
        let mpq = reglages::reglage(Cible::Env, "QUEST3D_MPQ_CLIENT").expect("QUEST3D_MPQ_CLIENT");
        let casc = reglages::reglage(Cible::Env, "QUEST3D_CASC_CLIENT").expect("QUEST3D_CASC_CLIENT");

        ui.heading(RichText::new("Qualite graphique").color(OR));
        // TSK-1160 : carte vue au dernier lancement du client (socle.json) ; egui ne relit qu'aux evenements.
        match quest3d_socle::lire() {
            Some(s) => {
                let oui = |f| if s.exigences(f).is_ok() { "oui".to_string() } else { format!("non ({})", s.exigences(f).unwrap_err()) };
                ui.label(RichText::new(format!("Carte : {} — gamme {:?}", s.resume(), s.gamme)).color(VERT));
                ui.label(RichText::new(format!(
                    "Lancer de rayons : {} · DLSS : {} · MSAA x8 : {} · Mesh shaders : {} · Meshlets : {}",
                    oui(quest3d_socle::Fonctionnalite::Solari),
                    oui(quest3d_socle::Fonctionnalite::Dlss),
                    oui(quest3d_socle::Fonctionnalite::Msaa8),
                    oui(quest3d_socle::Fonctionnalite::MeshShaders),
                    oui(quest3d_socle::Fonctionnalite::Meshlets)
                )).color(Color32::GRAY));
            }
            None => {
                ui.label(RichText::new("Carte : inconnue tant que le jeu n'a pas ete lance une fois.").color(Color32::GRAY));
            }
        }
        let courant = self.courant.valeur(preset);
        let choix = [
            ("0", "Libre", "Vos reglages detailles (onglet Jeu et affichage)."),
            ("1", "Classique", "Le rendu du jeu d'origine, le plus fluide."),
            ("2", "Moderne", "Ombres douces, occlusion ambiante, eclairage volumetrique, reflets."),
        ];
        if let Some(v) = tuiles(ui, &courant, &choix, true) {
            self.courant.poser(preset, v);
        }
        ui.add_space(16.0);

        // TSK-1167 : lumiere RT, proposee seulement si le dernier lancement l'a jugee possible.
        let rt = reglages::reglage(Cible::Cvar, "quest3dSolari").expect("quest3dSolari");
        let socle = quest3d_socle::lire();
        let raison = match &socle {
            Some(s) => s.exigences(quest3d_socle::Fonctionnalite::Solari).err(),
            None => Some("carte inconnue : lancer le jeu une fois"),
        };
        ui.heading(RichText::new("Lumiere RT").color(OR));
        let courant = self.courant.valeur(rt);
        let choix = [("0", "Coupee", "Eclairage du jeu (cartes d'ombres)."), ("1", "Active", "Eclairage global par lancer de rayons (Solari). Coupe le MSAA et les cartes d'ombres.")];
        if let Some(v) = tuiles(ui, &courant, &choix, raison.is_none()) {
            self.courant.poser(rt, v);
        }
        if let Some(r) = raison {
            ui.label(RichText::new(format!("Indisponible : {r}.")).color(Color32::GRAY));
        }
        ui.add_space(16.0);

        // TSK-1168 : DLSS, propose seulement si le dernier lancement l'a juge possible.
        let dlss = reglages::reglage(Cible::Cvar, "quest3dDlss").expect("quest3dDlss");
        let raison = match &socle {
            Some(s) => s.exigences(quest3d_socle::Fonctionnalite::Dlss).err(),
            None => Some("carte inconnue : lancer le jeu une fois"),
        };
        ui.heading(RichText::new("DLSS").color(OR));
        let courant = self.courant.valeur(dlss);
        let choix = [
            ("0", "Coupe", "Anticrenelage du jeu."),
            ("1", "Auto", "DLSS choisit selon la definition."),
            ("2", "DLAA", "Anticrenelage seul, sans agrandissement."),
            ("3", "Qualite", "Agrandissement leger."),
            ("5", "Performance", "Le plus d'images par seconde."),
        ];
        if let Some(v) = tuiles(ui, &courant, &choix, raison.is_none()) {
            self.courant.poser(dlss, v);
        }
        if let Some(r) = raison {
            ui.label(RichText::new(format!("Indisponible : {r}.")).color(Color32::GRAY));
        }
        ui.add_space(16.0);

        if self.courant.version() == Version::Wotlk {
        ui.heading(RichText::new("Personnages").color(OR));
        let dispo = self.detection.forever.is_some();
        let courant = self.courant.valeur(hd);
        let choix = [
            ("0", "Client 3.3.5a", "Les modeles d'origine du client WotLK."),
            ("1", "HD Forever + 3.3.5a", "Modeles HD de WoW Classic pour les races qui les ont, 3.3.5a pour les autres."),
        ];
        if let Some(v) = tuiles(ui, &courant, &choix, dispo) {
            self.courant.poser(hd, v);
        }
        match &self.detection.forever {
            Some(p) => ui.label(RichText::new(format!("✔ Forever trouve : {}", p.display())).color(VERT)),
            None => ui.label(RichText::new("× WoW Classic (dossier _forever_) introuvable : indiquez-le ci-dessous pour les personnages HD.").color(OR)),
        };
        ui.add_space(16.0);
        }

        ui.heading(RichText::new("Donnees du jeu").color(OR));
        self.grille(ui, "essentiel_donnees", vec![mpq, forever, casc]);
        ui.add_space(8.0);
        ui.label(RichText::new("Le preregleur remplace au lancement les reglages de qualite qu'il couvre. Le detail de chaque reglage est dans les onglets suivants.").color(Color32::GRAY));
    }

    fn onglet_compte(&mut self, ui: &mut egui::Ui) {
        let v = self.courant.version();
        ui.heading(RichText::new(format!("Serveur distant ({})", v.libelle())).color(OR));
        // TSK-1233 / TSK-1288 : les serveurs de la version ; en choisir un pose adresse, port, compte (et port REST en Cata).
        let actuel = self.courant.valeur_de(v, reglages::reglage(Cible::Connexion, "host").expect("host"));
        let liste = serveurs::de_la_version(&self.serveurs, v);
        let choisi = liste.iter().find(|s| s.hote == actuel).map_or_else(|| actuel.clone(), serveurs::Serveur::libelle);
        let mut a_poser = None;
        egui::ComboBox::from_id_salt("serveur_choisi").width(420.0).selected_text(choisi).show_ui(ui, |ui| {
            for s in &liste {
                if ui.selectable_label(s.hote == actuel, s.libelle()).clicked() {
                    a_poser = Some(s.clone());
                }
            }
        });
        if let Some(s) = a_poser {
            serveurs::appliquer(&mut self.courant, &s);
            self.enregistrer_le_profil();
        }
        ui.label(RichText::new("Le mot de passe se saisit sur l'ecran de connexion du jeu. Autres serveurs : serveurs.json dans le dossier de configuration du launcher.").color(Color32::GRAY));
        let distants: Vec<&'static Reglage> = REGLAGES.iter().filter(|r| reglages::section(r) == Section::Compte && r.cible == Cible::Connexion).collect();
        self.grille(ui, "distant", distants);
        if v == Version::Cata {
            self.grille(ui, "distant_cata", vec![reglages::reglage(Cible::Env, "QUEST3D_REST_PORT").expect("QUEST3D_REST_PORT")]);
            ui.label(RichText::new("Pas de partie solo ni de serveur local en Cataclysm : le monde local de Quest3D est en 3.3.5 (parcours WotLK).").color(Color32::GRAY));
            return;
        }
        ui.add_space(10.0);
        ui.separator();
        ui.heading(RichText::new("Partie solo (serveur local)").color(OR));
        let solo: Vec<&'static Reglage> = REGLAGES.iter().filter(|r| reglages::section(r) == Section::Compte && r.cible == Cible::Serveur).collect();
        self.grille(ui, "solo", solo);
        ui.label(RichText::new("Le client heberge la partie et entre directement en jeu avec le premier personnage (sinon : ecran de creation). Le serveur local separe, pour plusieurs clients, est sous Avance.").color(Color32::GRAY));
        // TSK-991 etape 10 : le profil a deux joueurs (WotLK).
        ui.add_space(10.0);
        ui.separator();
        ui.heading(RichText::new("Deux joueurs (ecran partage)").color(OR));
        self.grille(ui, "deux_joueurs", reglages::de_la_categorie(Categorie::DeuxJoueurs).collect());
        ui.label(
            RichText::new(
                "Joueur 1 : le compte ci-dessus, mot de passe et personnage sur l'ecran de connexion du jeu. Joueur 2 : son compte (un autre), son personnage, sa manette ; \
                 son mot de passe reste dans le launcher tant qu'il est ouvert et n'est jamais enregistre. Meme serveur et meme royaume que le joueur 1 (AzerothCore ou serveur local, \
                 qui demande alors le second compte sous Avance). « Jouer a deux » est le seul lancement qui transmet ces reglages.",
            )
            .color(Color32::GRAY),
        );
    }

    fn onglet_avance(&mut self, ui: &mut egui::Ui) {
        if self.courant.version() == Version::Wotlk {
        egui::CollapsingHeader::new(RichText::new("Serveur local et sessions : ports, royaume, comptes").strong()).default_open(false).show(ui, |ui| {
            let reste: Vec<&'static Reglage> = reglages::de_la_categorie(Categorie::CompteEtServeur).filter(|r| reglages::section(r) == Section::Avance).collect();
            self.grille(ui, "serveur", reste);
            let serveur_actif = self.processus.iter().any(|p| p.programme == Programme::Serveur);
            if !serveur_actif {
                if ui.button("Lancer le serveur local seul").clicked() {
                    self.lancer_le_serveur();
                }
            } else if ui.button("Arreter le serveur").clicked() {
                self.arreter(Programme::Serveur);
            }
        });
        }
        egui::CollapsingHeader::new(RichText::new("Outils de developpement").strong()).default_open(false).show(ui, |ui| {
            self.grille(ui, "outils", reglages::de_la_categorie(Categorie::Outils).collect());
            let client_actif = self.processus.iter().any(|p| p.programme == Programme::Client);
            ui.horizontal(|ui| {
                let replay = self.courant.valeur(reglages::reglage(Cible::Arg, "replay").expect("replay"));
                if ui.add_enabled(!client_actif && !replay.is_empty(), egui::Button::new("Ouvrir le replay")).clicked() {
                    self.jouer(Vec::new());
                }
                let scenario = self.courant.valeur(reglages::reglage(Cible::Arg, "scenario-lua").expect("scenario-lua"));
                if ui.add_enabled(!client_actif && !scenario.is_empty(), egui::Button::new("Jouer le scenario")).clicked() {
                    self.jouer(Vec::new());
                }
                if ui.button("Ecrire les reglages").on_hover_text("Sans lancer le client").clicked() {
                    match profils::appliquer(&self.courant.projete(), &self.emplacements) {
                        Ok(e) => self.signaler(format!("{} fichier(s) ecrit(s).", e.len()), false),
                        Err(e) => self.signaler(format!("Reglages non ecrits : {e}"), true),
                    }
                }
            });
        });
        self.groupe(ui, Categorie::Direct, Some("Diffusion en direct (Twitch)"));
        self.groupe(ui, Categorie::Addons, None);
        egui::CollapsingHeader::new(RichText::new("Profils : importer, exporter").strong()).default_open(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.chemin_import).hint_text("fichier .json").desired_width(320.0));
                if ui.button("Importer").clicked() {
                    match profils::importer(&PathBuf::from(self.chemin_import.trim())) {
                        Some(p) => {
                            self.courant = p;
                            self.signaler("Profil importe.", false);
                        }
                        None => self.signaler("Fichier de profil illisible.", true),
                    }
                }
                if ui.button("Exporter").clicked() {
                    match profils::exporter(&self.courant, &PathBuf::from(self.chemin_import.trim())) {
                        Ok(()) => self.signaler("Profil exporte.", false),
                        Err(e) => self.signaler(format!("Export : {e}"), true),
                    }
                }
            });
        });
        egui::CollapsingHeader::new(RichText::new("Generation des assets (GenAssets)").strong()).default_open(false).show(ui, |ui| self.panneau_gen_assets(ui));
    }

    /// Un groupe repliable d'une categorie (replie ou non selon `replie_par_defaut`).
    fn groupe(&mut self, ui: &mut egui::Ui, c: Categorie, titre: Option<&str>) {
        let titre = RichText::new(titre.unwrap_or(c.libelle())).strong();
        egui::CollapsingHeader::new(titre).id_salt(c.libelle()).default_open(!reglages::replie_par_defaut(c)).show(ui, |ui| {
            self.grille(ui, c.libelle(), reglages::de_la_categorie(c).collect());
        });
    }

    fn resultats_du_filtre(&mut self, ui: &mut egui::Ui) {
        let filtre = self.filtre.trim().to_lowercase();
        let trouves: Vec<&'static Reglage> = REGLAGES.iter().filter(|r| r.libelle.to_lowercase().contains(&filtre) || r.cle.to_lowercase().contains(&filtre)).collect();
        ui.heading(RichText::new(format!("{} reglage(s) pour « {} »", trouves.len(), self.filtre.trim())).color(OR));
        self.grille(ui, "filtre", trouves);
    }

    /// Les reglages de `liste` qui appartiennent a la version active (TSK-1288 : rien de l'autre version).
    fn grille(&mut self, ui: &mut egui::Ui, id: &str, liste: Vec<&'static Reglage>) {
        let v = self.courant.version();
        egui::Grid::new((id, v)).num_columns(2).spacing([16.0, 8.0]).striped(true).show(ui, |ui| {
            for r in liste.into_iter().filter(|r| reglages::pour_la_version(r, v)) {
                ui.label(r.libelle).on_hover_text(infobulle(r));
                let mut valeur = self.courant.valeur_de(v, r);
                if widget(ui, r, &mut valeur) {
                    let mpq = matches!(r.cle, "QUEST3D_MPQ_CLIENT" | "QUEST3D_CASC_CLIENT" | "profile");
                    self.courant.poser_de(v, r, valeur);
                    if mpq {
                        self.redetecter();
                    }
                }
                ui.end_row();
            }
        });
    }

    /// TSK-1450 lot 7 : les etapes de `installation::etapes()`, chacune avec ses outils, ses reglages
    /// (dans le profil : « Enregistrer » les garde), ses informations et ses actions. Une action a la fois.
    fn parcours_installation(&mut self, ui: &mut egui::Ui) {
        let outils = self.outils.clone().unwrap_or_default();
        ui.label(RichText::new("Installation de Quest3D WotLK 3.3.5a : outils, client, bases, APK Android, variante RTX/DLSS. Chaque action ne part que sur son bouton ; rien ne touche le telephone ni le reseau sans clic.").color(Color32::GRAY));
        if ui.small_button("Redetecter les outils").clicked() {
            self.outils = Some(installation::detecter_outils(&installation::Systeme));
            self.redetecter();
        }
        let occupe = self.execution.as_ref().is_some_and(|e| e.en_cours());
        let mut a_lancer: Option<(&'static str, Vec<installation::Commande>)> = None;
        for (i, etape) in installation::etapes().iter().enumerate() {
            let titre = format!("{}. {}{}", i + 1, etape.nom(), if etape.optionnelle() { " (optionnel)" } else { "" });
            egui::CollapsingHeader::new(RichText::new(titre).strong().color(OR)).default_open(i == 0).show(ui, |ui| {
                for nom in etape.prerequis() {
                    let trouve = outils.get(nom).cloned().flatten();
                    ui.horizontal_wrapped(|ui| match trouve {
                        Some(t) => {
                            ui.label(RichText::new("✔").color(VERT));
                            ui.label(format!("{nom} : {}", if t.detail.is_empty() { &t.chemin } else { &t.detail }));
                        }
                        None => {
                            ui.label(RichText::new("×").color(ROUGE));
                            ui.label(format!("{nom} : absent, voir"));
                            let lien = installation::outil(nom).lien;
                            let url = lien.split_whitespace().next().unwrap_or(lien);
                            ui.hyperlink_to(lien, url);
                        }
                    });
                }
                if !etape.reglages().is_empty() {
                    egui::Grid::new(("installation", etape.nom())).num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                        for r in etape.reglages() {
                            ui.label(r.libelle);
                            let mut valeur = self.courant.valeurs.get(r.cle).cloned().unwrap_or_else(|| r.defaut.to_string());
                            let semblant = Reglage { cle: r.cle, libelle: r.libelle, categorie: Categorie::ClientEtDonnees, genre: r.genre, cible: Cible::Env, defaut: r.defaut };
                            if widget(ui, &semblant, &mut valeur) {
                                if valeur == r.defaut {
                                    self.courant.valeurs.remove(r.cle);
                                } else {
                                    self.courant.valeurs.insert(r.cle.to_string(), valeur);
                                }
                                self.redetecter();
                            }
                            ui.end_row();
                        }
                    });
                }
                let ctx = installation::Contexte {
                    racine: &self.emplacements.racine,
                    config: &self.emplacements.config,
                    profil: &self.courant,
                    outils: &outils,
                    client_detecte: self.detection.client_mpq.as_deref(),
                    forever_detecte: self.detection.forever.as_deref(),
                    place_libre: self.place_libre,
                };
                for ligne in etape.informations(&ctx) {
                    ui.label(ligne);
                }
                for action in etape.actions(&ctx) {
                    ui.horizontal_wrapped(|ui| {
                        let mut texte = action.libelle.to_string();
                        if action.telephone {
                            texte.push_str("  (telephone)");
                        }
                        if action.reseau {
                            texte.push_str("  (reseau)");
                        }
                        let bouton = ui.add_enabled(!occupe && action.pret.is_ok(), egui::Button::new(texte));
                        let lignes: Vec<String> = action.commandes.iter().map(|c| c.ligne()).collect();
                        if bouton.on_hover_text(lignes.join("\n")).clicked() {
                            a_lancer = Some((action.id, action.commandes.clone()));
                        }
                        if let Err(raison) = &action.pret {
                            ui.label(RichText::new(raison).color(Color32::GRAY));
                        }
                    });
                }
            });
        }
        if let Some((id, commandes)) = a_lancer {
            self.execution = Some(installation::Execution::lancer(id, commandes));
        }
        if let Some(e) = &self.execution {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Action « {} »", e.action)).color(OR));
                match e.code {
                    _ if e.en_cours() => {
                        ui.spinner();
                    }
                    Some(c) => {
                        ui.label(RichText::new(format!("code {c}")).color(if c == 0 { VERT } else { ROUGE }));
                    }
                    None => {}
                }
            });
            egui::ScrollArea::vertical().id_salt("journal_installation").max_height(260.0).stick_to_bottom(true).show(ui, |ui| {
                for ligne in e.lignes() {
                    ui.label(RichText::new(ligne).monospace().size(12.0));
                }
            });
        }
    }

    /// Action d'installation finie : son code au message ; « df » donne la place libre du telephone.
    fn relever_l_installation(&mut self) {
        if self.execution.as_mut().is_some_and(|e| e.relever()) {
            let e = self.execution.as_ref().expect("execution");
            if e.action == "df" {
                self.place_libre = installation::place_libre_df(&e.lignes());
            }
            self.signaler(format!("Action « {} » terminee (code {}).", e.action, e.code.unwrap_or(-1)), e.code != Some(0));
        }
    }

    /// TSK-1010 : la generation des assets (sous Avance depuis TSK-1048).
    fn panneau_gen_assets(&mut self, ui: &mut egui::Ui) {
        if self.gen_assets.relever() {
            self.redetecter();
        }
        let profil = profil_d_interface(&self.courant);
        let racine = self.emplacements.racine.clone();
        ui.label(RichText::new("Produit depuis les MPQ du client ce que Quest3D en derive (interface compilee, polices, modeles, effets, amorces). Rien de cela n'est dans git : chaque machine le genere une fois. Client et profil d'interface : onglet Donnees du client.").color(Color32::GRAY));
        ui.add_space(8.0);
        egui::Grid::new("gen_assets").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("Sortie");
            ui.label(RichText::new(gen_assets::dossier_des_assets(&racine).display().to_string()).monospace());
            ui.end_row();
            ui.label("Etapes");
            ui.horizontal_wrapped(|ui| {
                for (i, e) in quest3d_assets::Etape::TOUTES.into_iter().enumerate() {
                    let texte = if e.indispensable() { format!("{} *", e.nom()) } else { e.nom().to_string() };
                    ui.checkbox(&mut self.gen_assets.cochees[i], texte);
                }
            });
            ui.end_row();
            ui.label("Refaire ce qui existe");
            ui.checkbox(&mut self.gen_assets.forcer, "").on_hover_text("Sinon une etape deja produite pour ce client et ce profil est sautee");
            ui.end_row();
            ui.label("Retouches").on_hover_text("Dossier des correctifs <profil>/<chemin>.patch rejoues apres la compilation de l'interface (depot prive)");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.gen_assets.retouches).desired_width(320.0).hint_text("aucune"));
                if ui.button("...").clicked() {
                    if let Some(c) = choisir_un_chemin(true, &self.gen_assets.retouches) {
                        self.gen_assets.retouches = c;
                    }
                }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        let etat = self.diagnostic_assets.message(&profil);
        ui.label(RichText::new(etat).color(if self.diagnostic_assets.est_complet() { VERT } else { OR }));
        ui.add_space(6.0);
        let en_cours = self.gen_assets.en_cours();
        let client = self.detection.client_mpq.clone();
        ui.horizontal(|ui| {
            let generer = egui::Button::new(RichText::new("⚒  Generer").size(16.0).color(Color32::BLACK)).fill(OR).min_size([120.0, 30.0].into());
            let pret = !en_cours && client.is_some() && !self.gen_assets.etapes().is_empty();
            if ui.add_enabled(pret, generer).clicked() {
                self.gen_assets.lancer(client.clone().expect("client"), profil.clone(), &racine, false);
            }
            if ui.add_enabled(pret, egui::Button::new("Constater")).on_hover_text("Enregistre les assets deja presents (copies d'une autre machine) sans rien produire").clicked() {
                self.gen_assets.lancer(client.clone().expect("client"), profil.clone(), &racine, true);
            }
            if en_cours {
                ui.spinner();
                ui.label("generation en cours...");
            }
            if client.is_none() {
                ui.label(RichText::new("Choisir d'abord le dossier Data du client WotLK.").color(ROUGE));
            }
        });
        if let Some((texte, ok)) = &self.gen_assets.resultat {
            ui.label(RichText::new(texte).color(if *ok { VERT } else { ROUGE }));
        }
        egui::ScrollArea::vertical().id_salt("journal_assets").max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
            if let Ok(j) = self.gen_assets.journal.lock() {
                for ligne in j.iter() {
                    ui.label(RichText::new(ligne).monospace().size(12.0));
                }
            }
        });
    }

    /// Processus finis : retires, avec leur code dans le message.
    fn relever_les_processus(&mut self) {
        let mut finis = Vec::new();
        for (i, p) in self.processus.iter_mut().enumerate() {
            if let Some(code) = p.termine() {
                finis.push((i, p.programme, code));
            }
        }
        for (i, programme, code) in finis.into_iter().rev() {
            self.processus.remove(i);
            self.signaler(format!("{} termine (code {code}).", programme.executable()), code != 0);
        }
    }

    fn journal(&mut self, ui: &mut egui::Ui) {
        if self.processus.is_empty() {
            ui.label(RichText::new("Aucun processus en cours.").color(Color32::GRAY));
            return;
        }
        egui::ScrollArea::vertical().id_salt("journal").max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
            for p in &self.processus {
                ui.label(RichText::new(format!("{} ({} s)", p.programme.executable(), p.depuis.elapsed().as_secs())).color(OR));
                if let Ok(j) = p.journal.lock() {
                    for ligne in j.iter().rev().take(40).rev() {
                        ui.label(RichText::new(ligne).monospace().size(12.0));
                    }
                }
            }
        });
    }

    /// TSK-1048 C04 : capture chaque onglet quelques images apres l'avoir affiche, puis ferme.
    fn capturer(&mut self, ctx: &egui::Context) {
        let Some(c) = self.capture.as_mut() else { return };
        ctx.request_repaint();
        let image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [l, h] = image.size;
            // Le tampon garde l alpha des widgets : opaque, sinon une visionneuse compose sur du blanc.
            let octets: Vec<u8> = image.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b(), 255]).collect();
            // TSK-1288 : chaque onglet des deux parcours.
            let (v, s) = (Version::TOUTES[c.etape / Section::TOUTES.len()], Section::TOUTES[c.etape % Section::TOUTES.len()]);
            let nom = c.dossier.join(format!("{}-onglet-{}-{}.png", if v == Version::Wotlk { "wotlk" } else { "cata" }, s as usize + 1, s.libelle().to_lowercase().replace(' ', "-")));
            let _ = std::fs::create_dir_all(&c.dossier);
            match image::RgbaImage::from_raw(l as u32, h as u32, octets).map(|i| i.save(&nom)) {
                Some(Ok(())) => println!("capture : {}", nom.display()),
                _ => eprintln!("capture non ecrite : {}", nom.display()),
            }
            c.etape += 1;
            c.images = 0;
            c.demandee = false;
            if c.etape >= Section::TOUTES.len() * Version::TOUTES.len() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            self.section = Section::TOUTES[c.etape % Section::TOUTES.len()];
            self.courant.choisir_version(Version::TOUTES[c.etape / Section::TOUTES.len()]);
            return;
        }
        if !c.demandee {
            c.images += 1;
            if c.images >= 8 {
                c.demandee = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
        }
    }
}

/// Une grande action de la colonne de gauche : titre et detail.
fn carte(ui: &mut egui::Ui, titre: &str, detail: &str, actif: bool) -> egui::Response {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.append(titre, 0.0, TextFormat { font_id: egui::FontId::proportional(22.0), color: if actif { OR } else { Color32::GRAY }, ..Default::default() });
    job.append(&format!("\n{detail}"), 0.0, TextFormat { font_id: egui::FontId::proportional(13.0), color: Color32::GRAY, line_height: Some(24.0), ..Default::default() });
    let bouton = egui::Button::new(job)
        .fill(if actif { OR.gamma_multiply(0.12) } else { PANNEAU })
        .stroke(egui::Stroke::new(1.5_f32, if actif { OR } else { Color32::from_gray(70) }))
        .corner_radius(6.0)
        .min_size(egui::vec2(ui.available_width(), 78.0));
    ui.add_enabled(actif, bouton)
}

/// TSK-1158 : une rangee de tuiles a choix unique (valeur, titre, detail) ; rend la valeur choisie.
fn tuiles(ui: &mut egui::Ui, courant: &str, choix: &[(&str, &str, &str)], actif: bool) -> Option<String> {
    use egui::text::{LayoutJob, TextFormat};
    let mut clique = None;
    let ecart = 10.0;
    // La partie visible : une zone defilante verticale s'elargit a son contenu, et des tuiles
    // calculees sur `available_width` y entretenaient la largeur de la premiere image.
    let visible = (ui.clip_rect().right() - ui.max_rect().left()).min(ui.available_width());
    let largeur = (visible - ecart * (choix.len() as f32 - 1.0)) / choix.len() as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ecart;
        for (valeur, titre, detail) in choix {
            let choisi = courant == *valeur;
            let mut job = LayoutJob::default();
            job.wrap.max_width = largeur - 24.0;
            let couleur = if !actif { Color32::GRAY } else if choisi { Color32::BLACK } else { OR };
            job.append(titre, 0.0, TextFormat { font_id: egui::FontId::proportional(19.0), color: couleur, ..Default::default() });
            let gris = if choisi && actif { Color32::from_gray(30) } else { Color32::GRAY };
            job.append(&format!("\n{detail}"), 0.0, TextFormat { font_id: egui::FontId::proportional(13.0), color: gris, line_height: Some(20.0), ..Default::default() });
            let bouton = egui::Button::new(job)
                .fill(if choisi && actif { OR } else { PANNEAU })
                .stroke(egui::Stroke::new(1.5_f32, if choisi { OR } else { Color32::from_gray(70) }))
                .corner_radius(10.0)
                // Sans retour a la ligne, un bouton s'elargit a son texte : les longues descriptions
                // elargissaient tout le panneau (tuiles coupees a droite).
                .wrap_mode(egui::TextWrapMode::Wrap)
                .min_size(egui::vec2(largeur, 86.0));
            // Largeur fixe : le bouton passe a la ligne a la largeur qui lui reste, pas a celle du job.
            let reponse = ui.allocate_ui(egui::vec2(largeur, 86.0), |ui| {
                ui.set_width(largeur);
                ui.add_enabled(actif, bouton)
            });
            if reponse.inner.clicked() {
                clique = Some(valeur.to_string());
            }
        }
    });
    clique
}

/// Le nom affiche d'une zone du serveur local.
fn nom_de_zone(zone: &str) -> &str {
    match zone {
        "elwynn" => "Foret d'Elwynn",
        "durotar" => "Durotar",
        autre => autre,
    }
}

/// Le profil d'interface du profil courant (`--profile`), celui pour lequel on genere.
fn profil_d_interface(p: &Profil) -> String {
    p.valeur(reglages::reglage(Cible::Arg, "profile").expect("profile"))
}

fn infobulle(r: &Reglage) -> String {
    let ou = match r.cible {
        Cible::Cvar => "CVar Quest3D (quest3d/cvars.json)",
        Cible::Env => "variable d'environnement du client",
        Cible::Arg => "option de ligne de commande du client",
        Cible::Connexion => "ecran de connexion (connection.json)",
        Cible::Wtf => "fichier WTF/",
        Cible::Serveur => "serveur local",
    };
    format!("{} : {ou}, defaut « {} »", r.cle, r.defaut)
}

/// Le widget d'un reglage ; vrai si la valeur a change.
fn widget(ui: &mut egui::Ui, r: &Reglage, valeur: &mut String) -> bool {
    match r.genre {
        Genre::Booleen => {
            let mut b = *valeur == "1";
            let change = ui.checkbox(&mut b, "").changed();
            if change {
                *valeur = if b { "1".into() } else { "0".into() };
            }
            change
        }
        Genre::Curseur { min, max, pas, bas, haut } => {
            let mut v: f32 = valeur.parse().unwrap_or(min);
            let change = ui.horizontal(|ui| {
                ui.label(RichText::new(bas).small().color(Color32::GRAY));
                let c = ui.add(egui::Slider::new(&mut v, min..=max).step_by(f64::from(pas)).show_value(true)).changed();
                ui.label(RichText::new(haut).small().color(Color32::GRAY));
                c
            }).inner;
            if change {
                *valeur = format_nombre(v, pas);
            }
            change
        }
        Genre::Choix(valeurs) => {
            let mut change = false;
            egui::ComboBox::from_id_salt(r.cle).selected_text(if valeur.is_empty() { "(aucun)" } else { valeur.as_str() }).show_ui(ui, |ui| {
                for v in valeurs {
                    if ui.selectable_label(valeur == v, if v.is_empty() { "(aucun)" } else { v }).clicked() {
                        *valeur = v.to_string();
                        change = true;
                    }
                }
            });
            change
        }
        Genre::Texte => ui.add(egui::TextEdit::singleline(valeur).desired_width(360.0)).changed(),
        // Chemin saisi ou choisi par la boite de dialogue du systeme (bouton « ... »).
        Genre::Dossier | Genre::Fichier => {
            let dossier = matches!(r.genre, Genre::Dossier);
            let mut change = ui
                .add(egui::TextEdit::singleline(valeur).desired_width((ui.available_width() - 40.0).clamp(160.0, 320.0)).hint_text(if dossier { "chemin d'un dossier" } else { "chemin d'un fichier" }))
                .changed();
            if ui.button("...").on_hover_text(if dossier { "Choisir un dossier" } else { "Choisir un fichier" }).clicked() {
                if let Some(chemin) = choisir_un_chemin(dossier, valeur) {
                    *valeur = chemin;
                    change = true;
                }
            }
            change
        }
        Genre::Secret => ui.add(egui::TextEdit::singleline(valeur).password(true).desired_width(360.0)).changed(),
        Genre::Entier { min, max } => {
            let mut v: i64 = valeur.parse().unwrap_or(min);
            let change = ui.add(egui::DragValue::new(&mut v).range(min..=max)).changed();
            if change {
                *valeur = v.to_string();
            }
            change
        }
    }
}

/// « 2 » plutot que « 2.0 » quand le pas est entier, sinon une decimale.
fn format_nombre(v: f32, pas: f32) -> String {
    if pas.fract() == 0.0 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

impl eframe::App for Launcher {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.processus.is_empty() || self.gen_assets.en_cours() || self.execution.as_ref().is_some_and(|e| e.en_cours()) {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        self.relever_les_processus();
        self.relever_l_installation();
        self.capturer(ctx);
        egui::TopBottomPanel::top("entete").frame(egui::Frame::new().fill(FOND).inner_margin(egui::Margin::symmetric(18, 12))).show(ctx, |ui| self.entete(ui));
        egui::SidePanel::left("actions").exact_width(310.0).resizable(false).frame(egui::Frame::new().fill(FOND).inner_margin(egui::Margin::symmetric(18, 10))).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt("actions").show(ui, |ui| self.colonne_des_actions(ui));
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(FOND).inner_margin(egui::Margin { left: 4, right: 18, top: 10, bottom: 14 })).show(ctx, |ui| self.panneau_central(ui));
    }
}

/// Ouvre la boite de dialogue du systeme (dossier ou fichier), depuis le chemin courant s'il existe.
fn choisir_un_chemin(dossier: bool, courant: &str) -> Option<String> {
    let mut dialogue = rfd::FileDialog::new();
    let depart = PathBuf::from(courant);
    let depart = if depart.is_dir() { Some(depart) } else { depart.parent().filter(|p| p.is_dir()).map(PathBuf::from) };
    if let Some(d) = depart {
        dialogue = dialogue.set_directory(d);
    }
    let choisi = if dossier { dialogue.pick_folder() } else { dialogue.pick_file() };
    choisi.map(|p| p.to_string_lossy().into_owned())
}

/// Logo peint par egui : un losange dore sur un disque sombre, un « Q » au centre.
fn dessiner_le_logo(ui: &mut egui::Ui, taille: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(taille, taille), egui::Sense::hover());
    let peintre = ui.painter();
    let centre = rect.center();
    let r = taille * 0.5;
    peintre.circle_filled(centre, r, PANNEAU);
    peintre.circle_stroke(centre, r - 1.0, egui::Stroke::new(1.5_f32, OR));
    let losange = vec![
        centre + egui::vec2(0.0, -r * 0.72),
        centre + egui::vec2(r * 0.72, 0.0),
        centre + egui::vec2(0.0, r * 0.72),
        centre + egui::vec2(-r * 0.72, 0.0),
    ];
    peintre.add(egui::Shape::convex_polygon(losange, OR.gamma_multiply(0.35), egui::Stroke::new(1.0_f32, OR)));
    peintre.text(centre, egui::Align2::CENTER_CENTER, "Q", egui::FontId::proportional(taille * 0.55), OR);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_nombres_s_ecrivent_comme_le_client_les_lit() {
        assert_eq!(format_nombre(2.0, 1.0), "2");
        assert_eq!(format_nombre(0.5, 0.1), "0.5");
        assert_eq!(format_nombre(0.85, 0.05), "0.85");
        assert_eq!(format_nombre(1.0, 0.1), "1");
    }
}
