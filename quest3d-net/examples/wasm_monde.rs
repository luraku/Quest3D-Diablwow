//! TSK-1202 : essai sans fenetre du chemin reseau du navigateur. Construit en cdylib wasm32, passe par
//! wasm-bindgen et lance par Node contre un vrai AzerothCore, a travers `quest3d-relais`
//! (`docs/audits/TSK-1202/monde.sh` de quest-manager). Meme code que le client Bevy du navigateur :
//! `authenticate_wasm` puis `world::spawn` (dispatch_wasm), selection du personnage, entree en jeu,
//! ping -> pong (ecrivain, lecteur et messages de session).

#[cfg(target_arch = "wasm32")]
mod essai {
    use std::collections::BTreeMap;

    use quest3d_net::auth::handler_wasm::authenticate_wasm;
    use quest3d_net::relais_web::url_du_relais;
    use quest3d_net::wasm_transport::yield_now;
    use quest3d_net::world::{spawn, WorldCommand, WorldEvent};
    use wasm_bindgen::prelude::*;
    use web_time::{Duration, Instant};

    #[wasm_bindgen]
    pub async fn essai_monde(hote: String, port_auth: u16, compte: String, mdp: String, perso: String) -> String {
        let mut lignes = Vec::new();
        let session = match authenticate_wasm(&url_du_relais(&hote, port_auth), &compte, &mdp).await {
            Ok(s) => s,
            Err(e) => return format!("ERREUR authentification : {e}"),
        };
        let Some(royaume) = session.realms.first() else { return "ERREUR aucun royaume".into() };
        lignes.push(format!("authentification : {} royaume(s), {} a {}", session.realms.len(), royaume.name, royaume.address));
        let Some((h, p)) = royaume.address.rsplit_once(':') else { return format!("ERREUR adresse {}", royaume.address) };
        let handle = spawn(h.to_string(), p.parse().unwrap_or(8085), compte, session.session_key.clone(), royaume.id as u32);

        let debut = Instant::now();
        let mut en_jeu: Option<Instant> = None;
        let mut pong = false;
        let mut evenements = 0u32;
        let mut objets = BTreeMap::new();
        while debut.elapsed() < Duration::from_secs(30) {
            while let Ok(ev) = handle.events_rx.try_recv() {
                match ev {
                    WorldEvent::Characters(liste) => {
                        lignes.push(format!("personnages : {}", liste.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")));
                        let Some(c) = liste.iter().find(|c| c.name == perso) else { return format!("ERREUR {perso} absent") };
                        let _ = handle.commands_tx.send(WorldCommand::SelectCharacter(c.guid));
                    }
                    WorldEvent::Connected { entry, player_guid, .. } => {
                        lignes.push(format!(
                            "en jeu : guid {player_guid}, carte {} ({:.0}, {:.0}, {:.0})",
                            entry.map_id, entry.x, entry.y, entry.z
                        ));
                        en_jeu = Some(Instant::now());
                        let _ = handle.commands_tx.send(WorldCommand::Ping { counter: 77 });
                    }
                    WorldEvent::Pong { counter, latency_ms } => {
                        lignes.push(format!("pong : compteur {counter}, latence {latency_ms} ms"));
                        pong = counter == 77;
                    }
                    WorldEvent::ConnectFailed(e) => return format!("ERREUR connexion : {e}\n{}", lignes.join("\n")),
                    WorldEvent::Disconnected(e) => return format!("ERREUR deconnexion : {e}\n{}", lignes.join("\n")),
                    WorldEvent::Object(_) => *objets.entry("objets").or_insert(0) += 1,
                    _ => {}
                }
                evenements += 1;
            }
            if en_jeu.is_some_and(|t| t.elapsed() > Duration::from_secs(6)) && pong {
                break;
            }
            yield_now().await;
        }
        lignes.push(format!("evenements du monde : {evenements} ; {objets:?}"));
        if !pong {
            return format!("ERREUR pas de pong\n{}", lignes.join("\n"));
        }
        lignes.join("\n")
    }

    /// Attend le prochain evenement qui repond `garder`, 10 s au plus.
    async fn attendre(handle: &quest3d_net::world::WorldHandle, garder: impl Fn(&WorldEvent) -> bool) -> Option<WorldEvent> {
        let debut = Instant::now();
        while debut.elapsed() < Duration::from_secs(10) {
            while let Ok(ev) = handle.events_rx.try_recv() {
                if garder(&ev) {
                    return Some(ev);
                }
            }
            yield_now().await;
        }
        None
    }

    fn noms(ev: &Option<WorldEvent>) -> String {
        match ev {
            Some(WorldEvent::Characters(l)) => l.iter().map(|c| format!("{} (race {})", c.name, c.race)).collect::<Vec<_>>().join(", "),
            _ => "?".into(),
        }
    }

    /// TSK-1202 : services de personnage par le relais, sur l'ecran de selection. Phase `creer` : cree
    /// `Webessai` (guerrier humain). Phase `services` (apres `at_login` = renommer|personnaliser|faction
    /// pose en base par le script) : renommer en `Webrenomme`, personnaliser, passer orc, supprimer.
    #[wasm_bindgen]
    pub async fn essai_personnages(hote: String, port_auth: u16, compte: String, mdp: String, phase: String) -> String {
        use quest3d_net::world::personnage::{Apparence, EvenementPersonnage as E};
        use quest3d_net::world::socket::{CharCreateRequest, CharDeleteResult};
        let session = match authenticate_wasm(&url_du_relais(&hote, port_auth), &compte, &mdp).await {
            Ok(s) => s,
            Err(e) => return format!("ERREUR authentification : {e}"),
        };
        let Some(royaume) = session.realms.first() else { return "ERREUR aucun royaume".into() };
        let Some((h, p)) = royaume.address.rsplit_once(':') else { return format!("ERREUR adresse {}", royaume.address) };
        let handle = spawn(h.to_string(), p.parse().unwrap_or(8085), compte, session.session_key.clone(), royaume.id as u32);
        let est_liste = |e: &WorldEvent| matches!(e, WorldEvent::Characters(_));
        let liste = attendre(&handle, est_liste).await;
        let mut lignes = vec![format!("liste : {}", noms(&liste))];
        let guid_de = |ev: &Option<WorldEvent>, nom: &str| match ev {
            Some(WorldEvent::Characters(l)) => l.iter().find(|c| c.name == nom).map(|c| c.guid),
            _ => None,
        };
        let reponse = |e: &WorldEvent| matches!(e, WorldEvent::Personnage(_) | WorldEvent::ConnectFailed(_));
        if phase == "creer" {
            if guid_de(&liste, "Webessai").is_some() {
                lignes.push("Webessai existe deja".into());
                return lignes.join("\n");
            }
            let req = CharCreateRequest { name: "Webessai".into(), race: 1, class: 1, gender: 0, skin: 0, face: 0, hair_style: 0, hair_color: 0, facial_hair: 0 };
            let _ = handle.commands_tx.send(WorldCommand::CreateCharacter(req));
            let r = attendre(&handle, |e| matches!(e, WorldEvent::CharCreateResult(_) | WorldEvent::ConnectFailed(_))).await;
            lignes.push(format!("creation : {}", if matches!(r, Some(WorldEvent::CharCreateResult(_))) { "reponse recue" } else { "ERREUR" }));
            let l = attendre(&handle, est_liste).await;
            lignes.push(format!("liste : {}", noms(&l)));
            if guid_de(&l, "Webessai").is_none() {
                return format!("ERREUR creation\n{}", lignes.join("\n"));
            }
            return lignes.join("\n");
        }
        let Some(guid) = guid_de(&liste, "Webessai") else { return format!("ERREUR Webessai absent\n{}", lignes.join("\n")) };
        let mut echecs = 0;
        let mut verifier = |etape: &str, ev: Option<WorldEvent>, lignes: &mut Vec<String>| {
            let ok = matches!(&ev, Some(WorldEvent::Personnage(E::Renomme { code: 0, .. } | E::Personnalise { code: 0, .. } | E::FactionOuRaceChangee { code: 0, .. })));
            if !ok {
                echecs += 1;
            }
            lignes.push(format!("{etape} : {}", match ev {
                Some(WorldEvent::Personnage(e)) => format!("{e:?}"),
                Some(WorldEvent::ConnectFailed(e)) => format!("erreur {e}"),
                _ => "pas de reponse".into(),
            }));
        };
        let _ = handle.commands_tx.send(WorldCommand::RenameCharacter { guid, nom: "Webrenomme".into() });
        verifier("renommer", attendre(&handle, reponse).await, &mut lignes);
        lignes.push(format!("liste : {}", noms(&attendre(&handle, est_liste).await)));
        let apparence = Apparence { sexe: 0, peau: 1, visage: 1, coiffure: 2, couleur: 1, pilosite: 1 };
        let _ = handle.commands_tx.send(WorldCommand::CustomizeCharacter { guid, nom: "Webrenomme".into(), apparence: apparence.clone() });
        verifier("personnaliser", attendre(&handle, reponse).await, &mut lignes);
        lignes.push(format!("liste : {}", noms(&attendre(&handle, est_liste).await)));
        let orc = Apparence { sexe: 0, peau: 0, visage: 0, coiffure: 0, couleur: 0, pilosite: 0 };
        let _ = handle.commands_tx.send(WorldCommand::ChangeFactionOrRace { faction: true, guid, nom: "Webrenomme".into(), apparence: orc, race: 2 });
        verifier("changer de faction (orc)", attendre(&handle, reponse).await, &mut lignes);
        lignes.push(format!("liste : {}", noms(&attendre(&handle, est_liste).await)));
        let _ = handle.commands_tx.send(WorldCommand::DeleteCharacter(guid));
        let r = attendre(&handle, |e| matches!(e, WorldEvent::CharDeleteResult(_) | WorldEvent::ConnectFailed(_))).await;
        let supprime = matches!(r, Some(WorldEvent::CharDeleteResult(CharDeleteResult::Success)));
        lignes.push(format!("supprimer : {}", if supprime { "succes" } else { "ECHEC" }));
        let l = attendre(&handle, est_liste).await;
        lignes.push(format!("liste : {}", noms(&l)));
        if echecs > 0 || !supprime || guid_de(&l, "Webrenomme").is_some() {
            return format!("ERREUR\n{}", lignes.join("\n"));
        }
        lignes.join("\n")
    }
}
