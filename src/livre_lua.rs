//! Livres et lettres sous le FrameXML (TSK-688) : `ItemTextFrame.xml` s'ouvre sur les pages
//! que le serveur renvoie (`SMSG_PAGE_TEXT_QUERY_RESPONSE`, `SMSG_ITEM_TEXT_QUERY_RESPONSE`).
//!
//! Le geste de lecture (`UseContainerItem` sur un objet qui porte un `PageText`) part de
//! `gui_bridge` ; ici on range les pages, on enchaine celles que le serveur n'a pas envoyees,
//! et on annonce `ITEM_TEXT_BEGIN` / `ITEM_TEXT_READY` / `ITEM_TEXT_CLOSED`.
//! Hors perimetre : les objets de jeu (panneaux, steles ; types 9 et 10).

use std::collections::{HashSet, VecDeque};

use bevy::prelude::*;
use quest3d_lua::state::IntentionLivre;
use quest3d_net::world::livre::PageDeTexte;
use quest3d_net::world::WorldCommand;

use crate::gui_host::{UiFamily, UiFamilyRegistry};
use crate::social::NomsDuClient;

/// Ce que le reseau apprend d'un livre.
pub enum EvenementLivre {
    Page(PageDeTexte),
    Lettre(String),
    /// `SMSG_READ_ITEM_FAILED` : le serveur ne laisse pas lire.
    Refusee(u64),
}

/// File remplie par `net_movement::world_events_system`, et suivi de la lecture en cours.
#[derive(Resource, Default)]
pub struct LivreHote {
    pub evenements: VecDeque<EvenementLivre>,
    /// Une lecture est en attente de ses pages : sans cela, une page tardive rouvrirait le cadre
    /// apres sa fermeture.
    attend: bool,
    pages_vues: HashSet<u32>,
}

pub fn sync_lua_livre_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut hote: ResMut<LivreHote>,
    noms: Option<Res<NomsDuClient>>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    player_guid: Res<crate::net_movement::LocalPlayerGuid>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::ItemText)) {
        hote.evenements.clear();
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // Une nouvelle lecture : on repart d'un livre vide ; titre et support attendent la
    // premiere page pour s'annoncer.
    let ouvertures = std::mem::take(&mut engine.state.write().ouvertures_livre);
    for o in ouvertures {
        let mut s = engine.state.write();
        s.livre_pages.clear();
        s.livre_page = 0;
        s.livre_titre = (!o.titre.is_empty()).then_some(o.titre);
        // Nil pour un support inconnu : le cadre prend alors Parchment.
        s.livre_matiere = noms.as_ref().and_then(|n| n.matiere_de_page(o.matiere)).map(str::to_owned);
        hote.attend = true;
        hote.pages_vues.clear();
    }

    let mut a_annoncer: Vec<&'static str> = Vec::new();
    while let Some(ev) = hote.evenements.pop_front() {
        match ev {
            EvenementLivre::Refusee(guid) => {
                warn!("[livre] lecture refusee par le serveur (objet 0x{guid:016X})");
                hote.attend = false;
                let mut s = engine.state.write();
                s.livre_pages.clear();
                s.livre_titre = None;
                s.livre_matiere = None;
                s.livre_page = 0;
            }
            _ if !hote.attend => {}
            EvenementLivre::Lettre(texte) => {
                let mut s = engine.state.write();
                if s.livre_pages.is_empty() {
                    a_annoncer.push("ITEM_TEXT_BEGIN");
                }
                s.livre_pages = vec![texte];
                s.livre_page = 0;
                a_annoncer.push("ITEM_TEXT_READY");
            }
            EvenementLivre::Page(page) => {
                if !hote.pages_vues.insert(page.page_id) {
                    continue;
                }
                {
                    let mut s = engine.state.write();
                    if s.livre_pages.is_empty() {
                        a_annoncer.push("ITEM_TEXT_BEGIN");
                    }
                    s.livre_pages.push(page.texte);
                }
                a_annoncer.push("ITEM_TEXT_READY");
                // Un serveur qui ne renvoie qu'une page par requete : on suit la chaine
                // (WoWee, `handlePageTextQueryResponse`). Un serveur qui renvoie tout enverra
                // des doublons, que `pages_vues` ecarte.
                if page.page_suivante != 0 && !hote.pages_vues.contains(&page.page_suivante) {
                    world_conn.send(WorldCommand::QueryPageText { page_id: page.page_suivante, guid: player_guid.0 });
                }
            }
        }
    }

    // `ITEM_TEXT_BEGIN` doit preceder `ITEM_TEXT_READY` : il masque les boutons que READY remontre.
    for ev in a_annoncer {
        info!("[livre] {ev}");
        if let Err(e) = engine.fire_event(ev, &[]) {
            warn!("[livre] {ev} en echec : {e}");
        }
    }

    // Gestes du cadre : page tournee (redessin), fermeture.
    let gestes = std::mem::take(&mut engine.state.write().intentions_livre);
    for geste in gestes {
        let ev = match geste {
            IntentionLivre::PageTournee => "ITEM_TEXT_READY",
            IntentionLivre::Fermer => {
                hote.attend = false;
                "ITEM_TEXT_CLOSED"
            }
        };
        info!("[livre] {ev}");
        if let Err(e) = engine.fire_event(ev, &[]) {
            warn!("[livre] {ev} en echec : {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_host::{init_livre_lua, mount_ui_family};
    use quest3d_gui::{GuiState, Rect};
    use quest3d_lua::LuaEngine;

    fn texte_de(engine: &LuaEngine, cadre: &str) -> String {
        engine.lua.load(format!("return {cadre}:GetText() or ''")).eval().unwrap()
    }

    /// Le vrai `ItemTextFrame` du client : BEGIN le prepare, READY l'affiche et montre ou cache
    /// les boutons de page, CLOSED le ferme. Livre de deux pages sur marbre.
    #[test]
    fn le_cadre_de_lecture_suit_les_evenements() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        init_livre_lua(&engine, "wotlk-hd").expect("init livre");
        let mut gui = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        mount_ui_family(&engine.lua, &mut gui, UiFamily::ItemText, screen).expect("montage");
        assert!(gui.arena.by_name.contains_key("ItemTextFrame"));
        assert!(gui.arena.by_name.contains_key("ItemTextNextPageButton"));

        {
            let mut s = engine.state.write();
            s.livre_titre = Some("Journal d'un mage".into());
            s.livre_matiere = Some("Marble".into());
            s.livre_pages = vec!["Premiere page".into()];
        }
        engine.fire_event("ITEM_TEXT_BEGIN", &[]).unwrap();
        engine.fire_event("ITEM_TEXT_READY", &[]).unwrap();
        assert_eq!(texte_de(&engine, "ItemTextTitleText"), "Journal d'un mage");
        assert!(texte_de(&engine, "ItemTextPageText").contains("Premiere page"));
        let visible = |nom: &str| -> bool { engine.lua.load(format!("return {nom}:IsShown() and true or false")).eval().unwrap() };
        assert!(visible("ItemTextFrame"), "le cadre s'ouvre sur ITEM_TEXT_READY");
        assert!(!visible("ItemTextNextPageButton"), "une seule page : pas de bouton suivant");

        // Deuxieme page recue : le bouton suivant apparait, et tourner la page redessine.
        engine.state.write().livre_pages.push("Seconde page".into());
        engine.fire_event("ITEM_TEXT_READY", &[]).unwrap();
        assert!(visible("ItemTextNextPageButton"));
        engine.lua.load("ItemTextNextPageButton:GetScript('OnClick')(ItemTextNextPageButton)").exec().unwrap();
        assert_eq!(engine.state.write().intentions_livre.pop(), Some(IntentionLivre::PageTournee));
        engine.fire_event("ITEM_TEXT_READY", &[]).unwrap();
        assert!(texte_de(&engine, "ItemTextPageText").contains("Seconde page"));
        assert_eq!(texte_de(&engine, "ItemTextCurrentPage"), "2");
        assert!(visible("ItemTextPrevPageButton") && !visible("ItemTextNextPageButton"));

        // Fermeture par le cadre lui-meme (OnHide -> CloseItemText) : le livre se vide.
        engine.lua.load("HideUIPanel(ItemTextFrame)").exec().unwrap();
        let s = engine.state.read();
        assert!(s.livre_pages.is_empty() && s.livre_titre.is_none());
        assert!(s.intentions_livre.contains(&IntentionLivre::Fermer));
    }

    /// Les sept supports de `PageTextMaterial.dbc`, lus dans le vrai client WotLK.
    #[test]
    fn les_supports_viennent_du_client() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") else { return };
        let dir = std::path::PathBuf::from(dir);
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]) else { return };
        let noms = NomsDuClient::load(&mpq);
        let mut tous: Vec<_> = (1..=12).filter_map(|i| noms.matiere_de_page(i)).collect();
        tous.sort();
        println!("PageTextMaterial.dbc : {tous:?}");
        assert_eq!(tous.len(), 7, "{tous:?}");
        assert!(tous.contains(&"Parchment") && tous.contains(&"Marble"));
        assert_eq!(noms.matiere_de_page(0), None);
    }
}
