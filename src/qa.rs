//! TSK-1404/1405/1406 -- collecte QA opt-in entre Quest3D et le Studio.
//!
//! Le jeu ne contacte ni le Studio ni le serveur WoW pour ces fonctions. Le manifeste est lu
//! localement, filtré pour le protocole courant, puis les actions humaines sont déposées dans
//! une boîte atomique que le Studio peut ingérer de façon idempotente.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};
use quest3d_lua::parking_lot::RwLock;
use quest3d_lua::LuaEngine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SCHEMA_MANIFESTE: &str = "quest3d.qa.manifest.v1";
const SCHEMA_EVENEMENT: &str = "quest3d.qa.event.v1";
const TAILLE_MANIFESTE_MAX: usize = 4 * 1024 * 1024;
const ADDON_QA: &str = include_str!("../Interface/AddOns/Quest3D_QA/Quest3D_QA.lua");

#[cfg(test)]
fn vrai(valeur: Option<&str>) -> bool {
    valeur.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct PorteeQa {
    #[serde(default)]
    pub modes: Vec<String>,
    #[serde(default, alias = "serveurs", alias = "servers")]
    pub servers: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct CritereQa {
    pub id: String,
    pub titre: String,
    #[serde(default, alias = "expected")]
    pub attendu: String,
    #[serde(default, alias = "evidence_types")]
    pub preuves_exigees: Vec<String>,
    #[serde(default)]
    pub statut: String,
    #[serde(default, alias = "portee", rename = "scope")]
    pub portee: PorteeQa,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct TicketQa {
    pub id: String,
    pub titre: String,
    #[serde(default)]
    pub theme: String,
    #[serde(default, alias = "criteria")]
    pub criteres: Vec<CritereQa>,
    #[serde(default, alias = "portee", rename = "scope")]
    pub portee: PorteeQa,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ManifesteQa {
    pub schema: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub genere_le: String,
    #[serde(default, alias = "elements", rename = "tickets")]
    pub elements: Vec<TicketQa>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct DemandeQa {
    #[serde(rename = "type")]
    type_: String,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    critere: Option<String>,
    #[serde(default)]
    verdict: Option<String>,
    #[serde(default)]
    titre: Option<String>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    capture: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ContexteQa {
    mode: String,
    protocole: String,
    serveur: String,
    personnage: String,
    zone: String,
    position: Option<[f32; 3]>,
    build: String,
    journaux: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct PreuveQa {
    #[serde(rename = "type")]
    type_: String,
    chemin: String,
    meta: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    etat: String,
}

#[derive(Debug, Clone, Serialize)]
struct EvenementQa {
    schema: String,
    id: String,
    #[serde(rename = "type")]
    type_: String,
    cree_le_unix: u64,
    manifeste_revision: String,
    ticket: Option<String>,
    critere: Option<String>,
    verdict: Option<String>,
    titre: Option<String>,
    note: String,
    contexte: ContexteQa,
    #[serde(default)]
    preuves: Vec<PreuveQa>,
}

struct CaptureEnAttente {
    evenement: EvenementQa,
    image: PathBuf,
    delai: f64,
}

#[derive(Resource)]
pub struct ServiceQa {
    manifeste_chemin: PathBuf,
    boite: PathBuf,
    manifeste: Option<ManifesteQa>,
    manifeste_partage: Arc<RwLock<String>>,
    derniere_lecture: f64,
    dernier_moteur: Option<usize>,
    captures: Vec<CaptureEnAttente>,
}

impl ServiceQa {
    pub fn nouveau(chemin: Option<&str>) -> Self {
        let manifeste_chemin = chemin
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                quest3d_plateforme::env::var("QUEST3D_QA_MANIFEST")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| {
                crate::chemins::dossier_des_logs()
                    .join("qa")
                    .join("manifest.json")
            });
        let boite = quest3d_plateforme::env::var("QUEST3D_QA_OUTBOX")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| crate::chemins::dossier_des_logs().join("qa").join("outbox"));
        Self {
            manifeste_chemin,
            boite,
            manifeste: None,
            manifeste_partage: Arc::new(RwLock::new(
                manifeste_vide("manifeste QA non encore charge").to_string(),
            )),
            derniere_lecture: -10.0,
            dernier_moteur: None,
            captures: Vec::new(),
        }
    }

    fn recharger(&mut self, protocole: &str, serveur: &str) -> Result<(), String> {
        let octets = quest3d_plateforme::fs::read(&self.manifeste_chemin)
            .map_err(|e| format!("{} : {e}", self.manifeste_chemin.display()))?;
        if octets.len() > TAILLE_MANIFESTE_MAX {
            return Err(format!(
                "manifeste QA trop volumineux : {} octets",
                octets.len()
            ));
        }
        let texte = String::from_utf8(octets)
            .map_err(|_| "manifeste QA n'est pas un UTF-8 valide".to_string())?;
        let manifeste: ManifesteQa =
            serde_json::from_str(&texte).map_err(|e| format!("manifeste QA illisible : {e}"))?;
        if manifeste.schema != SCHEMA_MANIFESTE {
            return Err(format!("schéma QA inconnu : {}", manifeste.schema));
        }
        let filtre =
            filtrer_manifeste(&manifeste, famille_protocole(protocole), protocole, serveur);
        *self.manifeste_partage.write() =
            serde_json::to_string(&filtre).map_err(|e| e.to_string())?;
        self.manifeste = Some(filtre);
        Ok(())
    }
}

fn manifeste_vide(erreur: &str) -> serde_json::Value {
    serde_json::json!({
        "schema": SCHEMA_MANIFESTE,
        "revision": "",
        "genere_le": "",
        "tickets": [],
        "erreur": erreur,
    })
}

fn famille_protocole(protocole: &str) -> &'static str {
    if protocole.starts_with("12.") {
        "retail"
    } else if protocole.starts_with("4.4.") {
        "cata"
    } else {
        "wotlk"
    }
}

fn accepte(valeurs: &[String], actuels: &[&str]) -> bool {
    valeurs.is_empty()
        || valeurs.iter().any(|v| {
            let v = v.trim().to_ascii_lowercase();
            v == "*" || actuels.iter().any(|a| a.eq_ignore_ascii_case(&v))
        })
}

fn filtrer_manifeste(
    manifeste: &ManifesteQa,
    mode: &str,
    protocole: &str,
    serveur: &str,
) -> ManifesteQa {
    let mut resultat = manifeste.clone();
    resultat.elements.retain_mut(|ticket| {
        if !accepte(&ticket.portee.modes, &[mode, protocole, "all"])
            || !accepte(&ticket.portee.servers, &[serveur, "*"])
        {
            return false;
        }
        ticket.criteres.retain(|c| {
            accepte(&c.portee.modes, &[mode, protocole, "all"])
                && accepte(&c.portee.servers, &[serveur, "*"])
        });
        !ticket.criteres.is_empty()
    });
    resultat
}

fn installer_api_qa(
    engine: &LuaEngine,
    manifeste: Arc<RwLock<String>>,
) -> quest3d_lua::mlua::Result<()> {
    let globals = engine.lua.globals();
    globals.set(
        "Quest3D_QA_IsEnabled",
        engine.lua.create_function(|_, ()| Ok(true))?,
    )?;
    let manifest = manifeste.clone();
    globals.set(
        "Quest3D_QA_Manifest",
        engine.lua.create_function(move |lua, ()| {
            let valeur: serde_json::Value = serde_json::from_str(&manifest.read())
                .unwrap_or_else(|_| manifeste_vide("JSON interne QA invalide"));
            quest3d_lua::addon_loader::json_value_to_lua(lua, &valeur)
        })?,
    )?;

    let etat = engine.state.clone();
    globals.set(
        "Quest3D_QA_Validate",
        engine.lua.create_function(
            move |_,
                  (ticket, critere, verdict, note, capture): (
                String,
                String,
                String,
                String,
                Option<bool>,
            )| {
                if ticket.len() > 64
                    || critere.len() > 32
                    || verdict.len() > 24
                    || note.len() > 16 * 1024
                {
                    return Ok(false);
                }
                let demande = serde_json::json!({
                    "type": "validation",
                    "ticket": ticket,
                    "critere": critere,
                    "verdict": verdict,
                    "note": note,
                    "capture": capture.unwrap_or(false),
                });
                etat.write()
                    .intentions_quest3d
                    .push(("qa".into(), demande.to_string()));
                Ok(true)
            },
        )?,
    )?;

    let etat = engine.state.clone();
    globals.set(
        "Quest3D_QA_Bug",
        engine.lua.create_function(
            move |_,
                  (titre, note, ticket, capture): (
                String,
                String,
                Option<String>,
                Option<bool>,
            )| {
                if titre.trim().is_empty()
                    || titre.len() > 512
                    || note.len() > 16 * 1024
                    || ticket.as_deref().is_some_and(|v| v.len() > 64)
                {
                    return Ok(false);
                }
                let demande = serde_json::json!({
                    "type": "bug",
                    "titre": titre,
                    "ticket": ticket,
                    "note": note,
                    "capture": capture.unwrap_or(true),
                });
                etat.write()
                    .intentions_quest3d
                    .push(("qa".into(), demande.to_string()));
                Ok(true)
            },
        )?,
    )?;

    let etat = engine.state.clone();
    globals.set(
        "Quest3D_QA_Reload",
        engine.lua.create_function(move |_, ()| {
            etat.write()
                .intentions_quest3d
                .push(("qa_reload".into(), String::new()));
            Ok(true)
        })?,
    )?;
    engine
        .lua
        .load(ADDON_QA)
        .set_name("@Interface/AddOns/Quest3D_QA/Quest3D_QA.lua")
        .exec()
}

fn contexte(
    conn: &crate::connection::ConnectionParams,
    state: &quest3d_lua::state::LuaGameState,
    position: Option<Vec3>,
) -> ContexteQa {
    ContexteQa {
        mode: famille_protocole(&conn.protocole).to_string(),
        protocole: conn.protocole.clone(),
        serveur: format!("{}:{}", conn.host, conn.port),
        personnage: state.player.name.clone(),
        zone: state.zone_courante.zone.clone(),
        position: position.map(|p| [p.x, p.y, p.z]),
        build: env!("QUEST3D_BUILD").to_string(),
        journaux: [
            crate::chemins::fichier_de_log("quest3d.log"),
            crate::chemins::fichier_de_log("gui.log"),
            crate::chemins::fichier_de_log("lua.log"),
            crate::chemins::fichier_de_log("net.log"),
        ]
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect(),
    }
}

fn id_evenement(secondes: u64, nanos: u32, type_: &str) -> String {
    let mut h = Sha256::new();
    h.update(
        format!(
            "{secondes}:{nanos}:{type_}:{:?}",
            std::thread::current().id()
        )
        .as_bytes(),
    );
    format!(
        "{:016x}",
        u64::from_be_bytes(h.finalize()[..8].try_into().expect("8 octets"))
    )
}

fn critere_existe(manifeste: Option<&ManifesteQa>, ticket: &str, critere: &str) -> bool {
    manifeste.is_some_and(|m| {
        m.elements
            .iter()
            .find(|t| t.id == ticket)
            .is_some_and(|t| t.criteres.iter().any(|c| c.id == critere))
    })
}

fn ecrire_evenement(dossier: &Path, evenement: &EvenementQa) -> Result<PathBuf, String> {
    quest3d_plateforme::fs::create_dir_all(dossier)
        .map_err(|e| format!("dossier QA {} : {e}", dossier.display()))?;
    let destination = dossier.join(format!("{}.json", evenement.id));
    let temporaire = dossier.join(format!(".{}.json.tmp", evenement.id));
    let contenu = serde_json::to_string_pretty(evenement).map_err(|e| e.to_string())?;
    quest3d_plateforme::fs::write(&temporaire, contenu.as_bytes()).map_err(|e| e.to_string())?;
    quest3d_plateforme::fs::rename(&temporaire, &destination).map_err(|e| e.to_string())?;
    Ok(destination)
}

fn finaliser_capture(
    dossier: &Path,
    mut evenement: EvenementQa,
    image: &Path,
) -> Result<PathBuf, String> {
    if image.is_file() {
        let octets = quest3d_plateforme::fs::read(image).map_err(|e| e.to_string())?;
        let somme = format!("{:x}", Sha256::digest(&octets));
        if let Some(preuve) = evenement.preuves.first_mut() {
            preuve.sha256 = Some(somme);
            preuve.etat = "disponible".into();
        }
    } else if let Some(preuve) = evenement.preuves.first_mut() {
        preuve.etat = "indisponible".into();
    }
    ecrire_evenement(dossier, &evenement)
}

fn dire(chat: &mut Option<ResMut<crate::chat_ui::ChatLog>>, message: impl Into<String>) {
    let message = message.into();
    info!("[qa] {message}");
    if let Some(chat) = chat.as_deref_mut() {
        chat.push_system(&format!("QA : {message}"));
    }
}

#[allow(clippy::too_many_arguments)]
fn collecter_qa_system(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut service: ResMut<ServiceQa>,
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    connexion: Res<crate::connection::ConnectionParams>,
    position: Option<Res<crate::net_shared::PlayerWorldPos>>,
    mut toast: Option<ResMut<crate::screenshot::ScreenshotToast>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    let Some(runtime) = runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let maintenant = time.elapsed_secs_f64();

    let serveur = format!("{}:{}", connexion.host, connexion.port);
    let ptr = Arc::as_ptr(&engine.state) as usize;
    let recharge_demandee = {
        let mut state = engine.state.write();
        let mut recharge = false;
        state.intentions_quest3d.retain(|(commande, _)| {
            if commande == "qa_reload" {
                recharge = true;
                false
            } else {
                true
            }
        });
        recharge
    };
    if recharge_demandee || maintenant - service.derniere_lecture >= 2.0 {
        service.derniere_lecture = maintenant;
        if let Err(erreur) = service.recharger(&connexion.protocole, &serveur) {
            service.manifeste = None;
            *service.manifeste_partage.write() = manifeste_vide(&erreur).to_string();
            warn!("[qa] {erreur}");
        }
    }
    if service.dernier_moteur != Some(ptr) {
        match installer_api_qa(&engine, service.manifeste_partage.clone()) {
            Ok(()) => {
                service.dernier_moteur = Some(ptr);
                info!(
                    "[qa] API et addon installés pour {}",
                    famille_protocole(&connexion.protocole)
                );
            }
            Err(e) => warn!("[qa] installation Lua impossible : {e}"),
        }
    }

    let demandes = {
        let mut state = engine.state.write();
        let mut demandes = Vec::new();
        state.intentions_quest3d.retain(|(commande, argument)| {
            if commande == "qa" {
                demandes.push(argument.clone());
                false
            } else {
                true
            }
        });
        demandes
    };

    let pos = position.as_ref().and_then(|p| p.0);
    for brute in demandes {
        let Ok(demande): Result<DemandeQa, _> = serde_json::from_str(&brute) else {
            dire(&mut chat, "demande QA mal formée, ignorée");
            continue;
        };
        if demande.type_ == "validation" {
            let (Some(ticket), Some(critere), Some(verdict)) = (
                demande.ticket.as_deref(),
                demande.critere.as_deref(),
                demande.verdict.as_deref(),
            ) else {
                dire(&mut chat, "validation incomplète, ignorée");
                continue;
            };
            if !critere_existe(service.manifeste.as_ref(), ticket, critere) {
                dire(
                    &mut chat,
                    format!("{ticket}/{critere} absent du manifeste filtré"),
                );
                continue;
            }
            if !matches!(verdict, "CONFORME" | "ECHEC" | "NON_VERIFIE") {
                dire(&mut chat, format!("verdict QA inconnu : {verdict}"));
                continue;
            }
        } else if demande.type_ != "bug"
            || demande.titre.as_deref().is_none_or(|t| t.trim().is_empty())
        {
            dire(&mut chat, "type QA ou titre de bug invalide, ignoré");
            continue;
        }

        let date = quest3d_plateforme::time::SystemTime::now()
            .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
            .unwrap_or_default();
        let secondes = date.as_secs();
        let nanos = date.subsec_nanos();
        let id = id_evenement(secondes, nanos, &demande.type_);
        let image = PathBuf::from("screenshots").join(format!("qa_{id}.jpg"));
        let meta = image.with_extension("json");
        let mut preuves = Vec::new();
        if demande.capture {
            let state = engine.state.read();
            let _ = quest3d_plateforme::fs::create_dir_all(
                image.parent().unwrap_or(Path::new("screenshots")),
            );
            crate::nom_capture::ecrire_meta(
                &image,
                state.player.exists.then_some(state.player.name.as_str()),
                &state.zone_courante.zone,
                pos.map(|p| (p.x, p.y)),
            );
            drop(state);
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(image.clone()));
            if let Some(toast) = toast.as_deref_mut() {
                toast.trigger(&image.to_string_lossy());
            }
            preuves.push(PreuveQa {
                type_: "RENDU_REEL".into(),
                chemin: image.to_string_lossy().into_owned(),
                meta: meta.to_string_lossy().into_owned(),
                sha256: None,
                etat: "capture_demandee".into(),
            });
        }
        let state = engine.state.read();
        let evenement = EvenementQa {
            schema: SCHEMA_EVENEMENT.into(),
            id: id.clone(),
            type_: demande.type_.clone(),
            cree_le_unix: secondes,
            manifeste_revision: service
                .manifeste
                .as_ref()
                .map(|m| m.revision.clone())
                .unwrap_or_default(),
            ticket: demande.ticket,
            critere: demande.critere,
            verdict: demande.verdict,
            titre: demande.titre,
            note: demande.note,
            contexte: contexte(&connexion, &state, pos),
            preuves,
        };
        drop(state);
        if demande.capture {
            service.captures.push(CaptureEnAttente {
                evenement,
                image,
                delai: maintenant + 5.0,
            });
        } else {
            match ecrire_evenement(&service.boite, &evenement) {
                Ok(path) => dire(&mut chat, format!("événement écrit : {}", path.display())),
                Err(e) => dire(&mut chat, format!("écriture impossible : {e}")),
            }
        }
    }

    let boite = service.boite.clone();
    let mut restants = Vec::new();
    for attente in service.captures.drain(..) {
        if attente.image.is_file() || maintenant >= attente.delai {
            match finaliser_capture(&boite, attente.evenement, &attente.image) {
                Ok(path) => dire(
                    &mut chat,
                    format!("capture et événement écrits : {}", path.display()),
                ),
                Err(e) => dire(&mut chat, format!("finalisation QA impossible : {e}")),
            }
        } else {
            restants.push(attente);
        }
    }
    service.captures = restants;
}

pub struct QaPlugin;

impl Plugin for QaPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            collecter_qa_system.run_if(in_state(crate::AppState::InGame)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifeste() -> ManifesteQa {
        ManifesteQa {
            schema: SCHEMA_MANIFESTE.into(),
            revision: "r1".into(),
            genere_le: "2026-11-26".into(),
            elements: vec![
                TicketQa {
                    id: "TSK-1".into(),
                    titre: "Tous".into(),
                    theme: "qa".into(),
                    portee: PorteeQa::default(),
                    criteres: vec![
                        CritereQa {
                            id: "C01".into(),
                            titre: "WotLK".into(),
                            attendu: "".into(),
                            preuves_exigees: vec![],
                            statut: "NON_VERIFIE".into(),
                            portee: PorteeQa {
                                modes: vec!["wotlk".into()],
                                servers: vec![],
                            },
                        },
                        CritereQa {
                            id: "C02".into(),
                            titre: "Cata".into(),
                            attendu: "".into(),
                            preuves_exigees: vec![],
                            statut: "NON_VERIFIE".into(),
                            portee: PorteeQa {
                                modes: vec!["cata".into()],
                                servers: vec![],
                            },
                        },
                        CritereQa {
                            id: "C03".into(),
                            titre: "Partout".into(),
                            attendu: "".into(),
                            preuves_exigees: vec![],
                            statut: "NON_VERIFIE".into(),
                            portee: PorteeQa::default(),
                        },
                    ],
                },
                TicketQa {
                    id: "TSK-2".into(),
                    titre: "Serveur précis".into(),
                    theme: "qa".into(),
                    portee: PorteeQa {
                        modes: vec!["cata".into()],
                        servers: vec!["acore-cata:1119".into()],
                    },
                    criteres: vec![CritereQa {
                        id: "C01".into(),
                        titre: "Serveur".into(),
                        attendu: "".into(),
                        preuves_exigees: vec![],
                        statut: "NON_VERIFIE".into(),
                        portee: PorteeQa::default(),
                    }],
                },
            ],
        }
    }

    #[test]
    fn le_manifeste_est_filtre_par_mode_et_serveur() {
        let m = manifeste();
        assert_eq!(famille_protocole("3.3.5"), "wotlk");
        assert_eq!(famille_protocole("4.4.2"), "cata");
        assert_eq!(famille_protocole("12.1.5"), "retail");
        let w = filtrer_manifeste(&m, "wotlk", "3.3.5", "local:3724");
        assert_eq!(w.elements.len(), 1);
        assert_eq!(
            w.elements[0]
                .criteres
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["C01", "C03"]
        );
        let c = filtrer_manifeste(&m, "cata", "4.4.2", "acore-cata:1119");
        assert_eq!(c.elements.len(), 2);
        assert!(c.elements[0].criteres.iter().any(|c| c.id == "C02"));
        let autre = filtrer_manifeste(&m, "cata", "4.4.2", "autre:1119");
        assert_eq!(autre.elements.len(), 1);
    }

    #[test]
    fn l_evenement_est_ecrit_atomiquement_et_relisible() {
        let dossier = quest3d_plateforme::env::temp_dir()
            .join(format!("quest3d-qa-event-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        let evenement = EvenementQa {
            schema: SCHEMA_EVENEMENT.into(),
            id: "evt-test".into(),
            type_: "bug".into(),
            cree_le_unix: 1,
            manifeste_revision: "r1".into(),
            ticket: Some("TSK-1".into()),
            critere: None,
            verdict: None,
            titre: Some("Erreur".into()),
            note: "note".into(),
            contexte: ContexteQa {
                mode: "wotlk".into(),
                protocole: "3.3.5".into(),
                serveur: "local:3724".into(),
                personnage: "Test".into(),
                zone: "Elwynn".into(),
                position: Some([1.0, 2.0, 3.0]),
                build: "test".into(),
                journaux: vec![],
            },
            preuves: vec![],
        };
        let chemin = ecrire_evenement(&dossier, &evenement).unwrap();
        let lu: serde_json::Value =
            serde_json::from_str(&quest3d_plateforme::fs::read_to_string(&chemin).unwrap())
                .unwrap();
        assert_eq!(lu["schema"], SCHEMA_EVENEMENT);
        assert!(!dossier.join(".evt-test.json.tmp").exists());
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }

    #[test]
    fn les_verites_qa_sont_optees_et_jamais_implicites() {
        assert!(!vrai(None));
        assert!(!vrai(Some("0")));
        assert!(vrai(Some("1")));
        assert!(vrai(Some("true")));
    }

    #[test]
    fn l_addon_qa_s_installe_seulement_par_le_service_actif() {
        let engine = LuaEngine::new().unwrap();
        assert!(
            engine
                .eval::<bool>("Quest3D_QA_IsEnabled == nil and Quest3D_QA_Validate == nil")
                .unwrap(),
            "l'API QA ne doit exister qu'après activation du plugin"
        );
        let manifeste = Arc::new(RwLock::new(
            serde_json::to_string(&filtrer_manifeste(
                &manifeste(),
                "wotlk",
                "3.3.5",
                "local:3724",
            ))
            .unwrap(),
        ));
        installer_api_qa(&engine, manifeste).unwrap();
        assert!(engine.eval::<bool>("Quest3D_QA_IsEnabled()").unwrap());
        assert!(engine
            .eval::<bool>("Quest3D_QA_Frame ~= nil and not Quest3D_QA_Frame:IsShown()")
            .unwrap());
        engine
            .execute(
                "Quest3D_QA_Toggle() Quest3D_QA_Validate('TSK-1', 'C01', 'CONFORME', 'vu', false)",
            )
            .unwrap();
        assert!(engine.eval::<bool>("Quest3D_QA_Frame:IsShown()").unwrap());
        assert!(engine
            .state
            .read()
            .intentions_quest3d
            .last()
            .is_some_and(|(commande, argument)| commande == "qa" && argument.contains("CONFORME")));
    }
}
