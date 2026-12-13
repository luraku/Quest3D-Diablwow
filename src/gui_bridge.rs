//! Pont d'intégration entre le moteur de layout/rendu 2D `quest3d-gui` (TSK-440),
//! le runtime de scripting Lua 5.1 `quest3d-lua` (TSK-439), et le client Quest3D (TSK-441).
//!
//! Assure :
//! 1. L'injection de la source de fichiers client `GuiFileSource` (MPQ + filesystem local).
//! 2. Le spawn de la caméra 2D d'interface (`GuiCamera`, overlay Z-order 10).
//! 3. Le routage des événements de hit-test (`GuiInputEvent`) vers les scripts Lua correspondants.
//! 4. La synchronisation bidirectionnelle de l'état de jeu (`LuaGameState`) et des événements Blizzard.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::Path;
use std::sync::{Arc, RwLock};
use bevy::app::AppExit;
use bevy::prelude::*;

use quest3d_gui::{
    GuiCamera, GuiFileSource, GuiInputEvent, GuiState,
};
use quest3d_lua::{LuaEngine, Touche, UnitData};
use crate::net_movement::LocalPlayerGuid;
use crate::net_entities::PlayerStats;
use crate::combat_target::CurrentTarget;
use crate::sound_system::SoundEvent;


/// Ressource Bevy encapsulant l'instance principale de la VM Lua 5.1.
#[derive(Resource, Clone)]
pub struct LuaRuntime(pub Arc<RwLock<LuaEngine>>);

impl Default for LuaRuntime {
    fn default() -> Self {
        let engine = LuaEngine::new().expect("Échec d'initialisation de LuaEngine");
        Self(Arc::new(RwLock::new(engine)))
    }
}

/// Dossiers locaux d'assets client extraits, dans l'ordre de préférence -- partagés
/// entre `create_gui_file_source` (textures/polices, lues en octets) et
/// `read_real_client_xml` (fichiers FrameXML réels, lus en texte).
/// TSK-708 : `QUEST3D_INTERFACE_DIR` (dossier d'une extraction du client) prime.
fn local_client_asset_dirs() -> Vec<String> {
    let mut dirs = Vec::new();
    if let Ok(v) = quest3d_plateforme::env::var("QUEST3D_INTERFACE_DIR") {
        if !v.trim().is_empty() {
            dirs.push(format!("{v}/Interface"));
            dirs.push(v);
        }
    }
    dirs.push("Interface".to_string());
    dirs.push("assets/interface".to_string());
    dirs
}

/// Lit le contenu texte d'un vrai fichier FrameXML Blizzard (ex.
/// `Interface\FrameXML\PlayerFrame.xml`) depuis les dossiers d'assets extraits
/// locaux (TSK-476/TSK-475 : chargement du vrai FrameXML plutôt que de
/// l'approximer à la main). Contrairement à `GuiFileSource`, ne cherche pas dans
/// les archives MPQ : les fichiers `.xml`/`.lua` de `Interface\FrameXML` ne sont
/// utiles ici que sous forme extraite (dossier `ascension-extract`).
pub fn read_real_client_xml(client_path: &str) -> Option<String> {
    let clean_path = client_path
        .trim_start_matches("Interface/")
        .trim_start_matches("Interface\\")
        .trim_start_matches("interface/")
        .trim_start_matches("interface\\")
        .replace('\\', "/");

    for base in &local_client_asset_dirs() {
        let p1 = Path::new(base).join(&clean_path);
        if p1.est_fichier() {
            if let Ok(text) = quest3d_plateforme::fs::read_to_string(&p1) {
                return Some(text);
            }
        }
        let p2 = Path::new(base).join(client_path.replace('\\', "/"));
        if p2.est_fichier() {
            if let Ok(text) = quest3d_plateforme::fs::read_to_string(&p2) {
                return Some(text);
            }
        }
    }
    None
}

/// Initialise la source de lecture des fichiers UI (BLP, XML, LUA, TTF...)
/// en combinant les archives MPQ du client et le dossier d'assets extraits.
/// `SetTexture(fileDataID)` des addons recents : chemin 3.3.5a de l'identifiant.
// shortcut: seuls ceux de LibDBIcon (bouton de minicarte, present dans presque tous les addons) ;
// passer a la liste communautaire (`QUEST3D_CASC_LISTFILE`) si d'autres identifiants apparaissent.
fn chemin_d_un_fdid(fdid: u32) -> Option<&'static str> {
    Some(match fdid {
        136430 => "Interface\\Minimap\\MiniMap-TrackingBorder",
        136467 => "Interface\\Minimap\\UI-Minimap-Background",
        136477 => "Interface\\Minimap\\UI-Minimap-ZoomButton-Highlight",
        _ => return None,
    })
}

pub fn create_gui_file_source(mpq_set: Option<Arc<quest3d_mpq::MpqSet>>) -> GuiFileSource {
    GuiFileSource(Arc::new(move |path: &str| -> Option<Vec<u8>> {
        let path = path.parse::<u32>().ok().and_then(chemin_d_un_fdid).unwrap_or(path);
        // TSK-1301 : identifiant de fichier 4.4, seul (`SetTexture(132282)`) ou dans un chemin construit
        // (`Interface\Icons\fdid:132282`) : lu par son identifiant dans le CASC.
        if let Some(mpq) = &mpq_set {
            let fdid = path.rsplit_once("fdid:").map(|(_, n)| n).or_else(|| path.parse::<u32>().ok().map(|_| path));
            if let Some(n) = fdid.and_then(|n| n.trim_end_matches(".blp").parse::<u32>().ok()) {
                if let Some(octets) = mpq.read(&format!("fdid:{n}")) {
                    return Some(octets);
                }
            }
        }
        let mut candidates = vec![path.to_string()];
        if !path.contains('.') {
            candidates.push(format!("{path}.blp"));
            candidates.push(format!("{path}.tga"));
            candidates.push(format!("{path}.png"));
            candidates.push(format!("{path}.BLP"));
        }

        let local_dirs = local_client_asset_dirs();

        for cand in &candidates {
            let normalized = cand.replace('/', "\\");

            // 1. Tente la lecture directe dans les archives MPQ
            if let Some(ref mpq) = mpq_set {
                if let Some(bytes) = mpq.read(&normalized) {
                    return Some(bytes);
                }
                if let Some(bytes) = mpq.read(cand) {
                    return Some(bytes);
                }
            }

            // 2. Repli vers les dossiers extraits locaux (Ascension / Interface)
            let clean_path = cand
                .trim_start_matches("Interface/")
                .trim_start_matches("Interface\\")
                .trim_start_matches("interface/")
                .trim_start_matches("interface\\")
                .replace('\\', "/");

            // Les addons charges depuis `QUEST3D_ADDONS_DIR` y gardent leurs textures.
            if clean_path.len() > 7 && clean_path[..7].eq_ignore_ascii_case("AddOns/") {
                if let Ok(bytes) = quest3d_plateforme::fs::read(crate::chemins::dossier_des_addons().join(&clean_path[7..])) {
                    return Some(bytes);
                }
            }
            for base in &local_dirs {
                let p1 = Path::new(base).join(&clean_path);
                if p1.est_fichier() {
                    if let Ok(bytes) = quest3d_plateforme::fs::read(&p1) {
                        return Some(bytes);
                    }
                }
                let p2 = Path::new(base).join(cand.replace('\\', "/"));
                if p2.est_fichier() {
                    if let Ok(bytes) = quest3d_plateforme::fs::read(&p2) {
                        return Some(bytes);
                    }
                }
            }
        }

        None
    }))
}

/// Spawne la caméra 2D dédiée à l'UI FrameXML (overlay orthographique).
pub fn setup_gui_camera_system(
    mut commands: Commands,
    camera_q: Query<Entity, With<GuiCamera>>,
) {
    if camera_q.is_empty() {
        commands.spawn((
            Camera2d,
            Camera {
                order: 1,
                clear_color: ClearColorConfig::None,
                ..default()
            },
            // TSK-594 -- l'interface est composée dans l'espace virtuel du
            // client (hauteur fixe, cf. `quest3d_gui::ui_scale`) : la caméra
            // en montre toujours exactement la hauteur, quelle que soit la
            // taille de la fenêtre. Sans cela une fenêtre plus petite que cet
            // espace rognait l'interface au lieu de la réduire.
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: bevy::camera::ScalingMode::FixedVertical {
                    viewport_height: quest3d_gui::ui_scale::hauteur_virtuelle(),
                },
                ..OrthographicProjection::default_2d()
            }),
            GuiCamera,
        ));
    }
}

/// Pont d'interaction : consomme les `GuiInputEvent` émis par `quest3d-gui`
/// et déclenche les scripts associés dans `LuaEngine`.
use quest3d_lua::mlua::prelude::*;

pub fn bridge_gui_input_system(
    mut events: MessageReader<GuiInputEvent>,
    gui_state: Res<GuiState>,
    lua_runtime: Res<LuaRuntime>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("bridge_gui_input_system");
    let Ok(engine) = lua_runtime.0.read() else { return };
    let mut bouton_pose = false;
    for ev in events.read() {
        // TSK-1420 : le bouton du clic en cours, que lit `IsModifiedClick` (`CTRL-BUTTON1` : essayage).
        if let Some(b) = ev.button.as_deref() {
            let _ = engine.lua.globals().set("__QUEST3D_BOUTON__", b);
            bouton_pose = true;
        }
        // TSK-652 : glissiere tenue a la souris -> `SetValue`, arrondie au pas
        // de la glissiere ; c'est `SetValue` qui annonce `OnValueChanged`.
        if ev.script == quest3d_gui::SCRIPT_GLISSIERE {
            let Some(f) = ev.delta else { continue };
            let script = r#"
                local nom, f = ...
                local g = _G[nom]
                if not (g and g.SetValue) then return end
                local min, max = g:GetMinMaxValues()
                local pas = g.GetValueStep and g:GetValueStep() or 0
                local v = min + (max - min) * f
                if pas and pas > 0 then v = min + math.floor((v - min) / pas + 0.5) * pas end
                g:SetValue(v)
            "#;
            if let Err(e) = engine.lua.load(script).call::<()>((ev.widget_name.clone(), f)) {
                warn!("[gui_bridge] glissiere '{}' : {e}", ev.widget_name);
            }
            continue;
        }
        // TSK-929 : un clic dans une fenetre de messages sur un lien `|H...|h` part en
        // `OnHyperlinkClick(self, lien, texte, bouton)`, comme dans le client ; sans gestionnaire,
        // `SetItemRef` (ItemRef.lua) ouvre `ItemRefTooltip`.
        if ev.script == "OnMouseUp" {
            if let (Some(position), Some(node)) = (ev.position, gui_state.arena.nodes.get(ev.widget)) {
                if matches!(node.kind, Some(quest3d_gui::WidgetKind::ScrollingMessageFrame | quest3d_gui::WidgetKind::MessageFrame)) {
                    if let Some(lien) = quest3d_gui::lien_sous_le_curseur(&gui_state, ev.widget, position) {
                        let bouton = ev.button.clone().unwrap_or_else(|| "LeftButton".to_string());
                        info!("[gui_bridge] lien clique dans '{}' : {} ({})", ev.widget_name, lien.cible, lien.texte);
                        let script = r#"
                            local nom, lien, texte, bouton = ...
                            local cadre = _G[nom]
                            local f = cadre and cadre.GetScript and cadre:GetScript("OnHyperlinkClick")
                            if f then return f(cadre, lien, texte, bouton) end
                            if SetItemRef then return SetItemRef(lien, texte, bouton, cadre) end
                        "#;
                        if let Err(e) = engine.lua.load(script).call::<()>((ev.widget_name.clone(), lien.cible.clone(), lien.texte.clone(), bouton)) {
                            warn!("[gui_bridge] OnHyperlinkClick sur '{}' : {e}", ev.widget_name);
                        }
                    }
                }
            }
        }
        let inline_code = gui_state
            .arena
            .nodes
            .get(ev.widget)
            .and_then(|node| node.scripts.get(ev.script).map(|s| s.as_str()));

        // TSK-670 : `OnMouseWheel` recoit un cran, pas un nom de bouton --
        // `FloatingChatFrame_OnMouseScroll` le compare a 1 et -1.
        let extra_args = if let Some(delta) = ev.delta {
            LuaMultiValue::from_vec(vec![LuaValue::Number(delta as f64)])
        } else if let Some(ref btn) = ev.button {
            if let Ok(btn_val) = engine.lua.create_string(btn) {
                LuaMultiValue::from_vec(vec![LuaValue::String(btn_val)])
            } else {
                LuaMultiValue::new()
            }
        } else {
            LuaMultiValue::new()
        };

        match engine.fire_frame_script_with_args(&ev.widget_name, ev.script, extra_args, inline_code) {
            Ok(handled) => {
                if handled {
                    trace!(
                        "[gui_bridge] Événement {} (bouton {:?}) sur cadre '{}' exécuté avec succès en Lua",
                        ev.script, ev.button, ev.widget_name
                    );
                }
            }
            Err(e) => {
                warn!(
                    "[gui_bridge] Erreur lors de l'exécution du script {} sur '{}': {:?}",
                    ev.script, ev.widget_name, e
                );
            }
        }
    }
    if bouton_pose {
        let _ = engine.lua.globals().set("__QUEST3D_BOUTON__", LuaValue::Nil);
    }
}

/// TSK-671 -- porte le focus et la frappe jusqu'aux `EditBox` du FrameXML.
///
/// Deux mecaniques de saisie existaient sans passerelle : `focus.rs` (TSK-442)
/// ecrit dans `WidgetNode::text`, tandis que le FrameXML garde son texte sur la
/// table Lua et le relit par `editBox:GetText()`. Pour ne pas avoir deux etats
/// d'une meme saisie, la table Lua est la source des `EditBox` venus de l'arene
/// Lua, et ce systeme leve `ClavierInterface::consommee` pour faire taire
/// l'autre moitie.
///
/// Le sens Lua -> hote passe par la globale `__focus_demande`, posee par
/// `SetFocus`/`ClearFocus`. Le sens hote -> Lua remet `__focus` sur la table
/// quand le focus a ete pris au clic, sans quoi `ChatEdit_GetActiveWindow`
/// (`ChatFrame.lua:3470`) rendrait nil sur un champ pourtant actif.
pub fn clavier_lua_system(
    mut touches: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut gui_state: ResMut<GuiState>,
    mut focus: ResMut<quest3d_gui::GuiFocusState>,
    mut clavier: ResMut<quest3d_gui::ClavierInterface>,
    lua_runtime: Option<Res<LuaRuntime>>,
    mut nom_du_focus: Local<Option<String>>,
) {
    clavier.consommee = false;
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let globals = engine.lua.globals();
    let evenements: Vec<bevy::input::keyboard::KeyboardInput> = touches.read().cloned().collect();

    let sans_focus_avant = nom_du_focus.is_none();
    let focus_avant = nom_du_focus.clone();
    // 1. Le Lua a-t-il demande un focus depuis le tour precedent ?
    if let Ok(Some(demande)) = globals.get::<Option<String>>("__focus_demande") {
        let _ = globals.set("__focus_demande", LuaValue::Nil);
        if demande.is_empty() {
            focus.focused = None;
        }
        *nom_du_focus = (!demande.is_empty()).then_some(demande);
    } else if let Some(idx) = focus.focused {
        // Focus pris au clic : on retient le nom du champ -- d'une zone de
        // saisie seulement. Un indice perime pouvait designer n'importe quel
        // noeud, et une texture des options video recevait le focus.
        if let Some(n) = gui_state.arena.nodes.get(idx).filter(|n| n.kind == Some(quest3d_gui::WidgetKind::EditBox)).map(|n| n.name.clone()) {
            if nom_du_focus.as_deref() != Some(n.as_str()) && globals.get::<LuaTable>(n.as_str()).is_ok() {
                *nom_du_focus = Some(n);
            }
        }
    }
    // TSK-660 : le focus suit le champ par son nom. Une arene reexportee
    // renumerote ses noeuds : l'indice garde designait alors un autre widget,
    // la frappe etait jetee, et Echap restait bloque comme pendant une saisie
    // (l'aide ne se refermait plus).
    if let Some(n) = nom_du_focus.as_deref() {
        focus.focused = gui_state.arena.by_name.get(n).copied();
        if focus.focused.is_none() {
            *nom_du_focus = None;
        }
    }
    // Un focus qui ne designe pas une zone de saisie n'en est pas un.
    if focus.focused.is_some_and(|i| gui_state.arena.nodes.get(i).is_none_or(|n| n.kind != Some(quest3d_gui::WidgetKind::EditBox))) {
        focus.focused = None;
        *nom_du_focus = None;
    }

    // TSK-547 : comme le client, le champ qui perd le focus et celui qui le prend tirent leurs
    // scripts (le champ de recherche des metiers efface son « Search » a la prise du focus).
    if *nom_du_focus != focus_avant {
        if let Err(e) = quest3d_lua::clavier::changement_de_focus(&engine.lua, focus_avant.as_deref(), nom_du_focus.as_deref()) {
            warn!("[clavier] changement de focus : {e}");
        }
    }

    let Some(idx) = focus.focused else {
        return;
    };
    let Some(nom) = gui_state.arena.nodes.get(idx).map(|n| n.name.clone()) else {
        return;
    };
    // Un cadre absent des globales Lua est un `EditBox` natif (ecran de
    // connexion) : il garde l'ancienne mecanique.
    let Ok(cadre) = globals.get::<LuaTable>(nom.as_str()) else {
        return;
    };
    clavier.consommee = true;
    // Les touches de l'image ou le focus vient d'etre pris sont celles qui
    // l'ont fait prendre (l'Entree qui ouvre la discussion) : le client ne
    // les livre pas a la saisie. Livree, l'Entree d'ouverture validait la
    // saisie vide et la refermait aussitot -- selon l'ordre, non fixe, de ce
    // systeme et de `lua_chat_open_system` (TSK-544, 1 run sur 4 environ).
    if sans_focus_avant {
        return;
    }

    // 2. Le focus pris au clic n'est pas encore connu du Lua.
    if !cadre.get::<Option<bool>>("__focus").ok().flatten().unwrap_or(false) {
        let _ = cadre.set("__focus", true);
    }

    let mut texte_change = false;
    for ev in &evenements {
        if ev.state != bevy::input::ButtonState::Pressed {
            continue;
        }
        // La regle de frappe vit dans `quest3d-lua` (TSK-672) : le harnais
        // scripte de `gui_preview` est un autre binaire et rejouerait sinon sa
        // propre copie, ce qui ne prouverait rien du code livre.
        // TSK-1002 : Retour arriere et Tab arrivent en caracteres de controle sous Android.
        let touche = match &quest3d_gui::touche_normalisee(ev) {
            bevy::input::keyboard::Key::Escape => Touche::Echap,
            bevy::input::keyboard::Key::Enter => Touche::Entree,
            bevy::input::keyboard::Key::Backspace => Touche::RetourArriere,
            bevy::input::keyboard::Key::Space => Touche::Espace,
            bevy::input::keyboard::Key::Character(saisi) => Touche::Caractere(saisi.to_string()),
            _ => continue,
        };
        match quest3d_lua::appliquer_touche(&engine.lua, &nom, &touche) {
            Ok(effet) => texte_change |= effet.texte_change,
            Err(e) => {
                warn!("[gui_bridge] touche {touche:?} sur '{nom}' a echoue : {e:?}");
                // TSK-779 : une commande « / » dont le gestionnaire plante ne
                // doit pas laisser la saisie ouverte avec son texte -- chaque
                // Entree suivante rejouait la meme erreur.
                if touche == Touche::Entree && nom.starts_with("ChatFrame") {
                    let _ = engine.lua.load(
                        "local b = _G[...]; if b then b:SetText(''); if ChatEdit_DeactivateChat then ChatEdit_DeactivateChat(b) end end",
                    ).call::<()>(nom.as_str());
                    texte_change = true;
                }
            }
        }
    }

    // Le texte vit en Lua ; l'arene n'en recoit qu'une copie pour le dessin.
    if texte_change {
        let courant = quest3d_lua::clavier::lire_texte(&cadre);
        if let Some(node) = gui_state.arena.nodes.get_mut(idx) {
            if node.text.as_deref() != Some(courant.as_str()) {
                node.text = Some(courant);
                gui_state.dirty = true;
            }
        }
    }
}

/// TSK-623/624 -- porte le double-clic jusqu'au Lua.
///
/// `bridge_gui_input_system` ne tire que les scripts qu'un cadre porte, et
/// aucun cadre du FrameXML ne declare `OnDoubleClick` : ce geste n'existe pas
/// dans le client de 3.3.5a. L'aiguillage est donc appele explicitement, et la
/// decision de ce qu'il faut faire reste en Lua (`Quest3D_DoubleClicObjet`).
pub fn double_clic_objet_system(
    mut events: MessageReader<GuiInputEvent>,
    lua_runtime: Res<LuaRuntime>,
) {
    let mut noms: Vec<String> = Vec::new();
    for ev in events.read() {
        if ev.script == "OnDoubleClick" {
            noms.push(ev.widget_name.clone());
        }
    }
    if noms.is_empty() {
        return;
    }
    let Ok(engine) = lua_runtime.0.read() else { return };
    let Ok(aiguillage) = engine.lua.globals().get::<LuaFunction>("Quest3D_DoubleClicObjet") else {
        return;
    };
    for nom in noms {
        match aiguillage.call::<bool>(nom.clone()) {
            Ok(true) => info!("[gui_bridge] Double-clic sur '{nom}' routé vers la voie d'utilisation"),
            Ok(false) => trace!("[gui_bridge] Double-clic sur '{nom}' sans effet (widget non concerné)"),
            Err(e) => warn!("[gui_bridge] Double-clic sur '{nom}' en échec : {e:?}"),
        }
    }
}

/// Synchronise l'état Bevy du joueur et de la cible vers `LuaGameState`,
/// et relaie les commandes/sons émis depuis Lua vers les canaux de jeu.
/// TSK-624 -- GUID de l'objet d'une case, numerotee comme le FrameXML : sac a
/// dos `(0, 1..16)`, conteneurs `(1..4, 1..36)`.
///
/// Le sac a dos vit dans `PlayerStats`, les conteneurs dans `NameCache` : sans
/// ce detour, seul le sac a dos savait dire quel objet une case porte, et les
/// quatre autres rendaient zero.
/// « Nourrir le familier » (TSK-807), un rang chacun : le sort se lance sur un objet du sac.
const SORTS_NOURRIR: [u32; 2] = [1539, 6991];

/// TSK-1434 : Attaque (6603), le premier bouton de la barre d'un guerrier.
const SORT_ATTAQUE: u32 = 6603;

/// TSK-1434 : Attaque ne se lance pas, le client bascule l'auto-attaque (WoWee `SpellHandler::castSpell`) :
/// envoye en `CMSG_CAST_SPELL`, son effet `SPELL_EFFECT_ATTACK` (78) est `EffectUnused` chez AzerothCore,
/// l'auto-attaque ne partait jamais et le guerrier ne gagnait aucune rage. Sans cible, rien.
fn basculer_l_attaque(cible: Option<u64>, auto: &mut bool) -> Option<quest3d_net::world::WorldCommand> {
    if *auto {
        *auto = false;
        Some(quest3d_net::world::WorldCommand::AttackStop)
    } else {
        let guid = cible?;
        *auto = true;
        Some(quest3d_net::world::WorldCommand::AttackSwing(guid))
    }
}
const SORT_NOURRIR_LE_FAMILIER: u32 = 6991;

pub(crate) fn guid_de_la_case(
    player_stats: &PlayerStats,
    name_cache: &crate::net_entities::NameCache,
    bag: u32,
    slot: u32,
) -> u64 {
    if bag == 0 {
        if (1..=16).contains(&slot) {
            return player_stats.backpack_items.get((slot - 1) as usize).copied().flatten().unwrap_or(0);
        }
        return 0;
    }
    if !(1..=4).contains(&bag) || !(1..=36).contains(&slot) {
        return 0;
    }
    let porteur = player_stats.bag_items.get((bag - 1) as usize).copied().flatten().unwrap_or(0);
    if porteur == 0 {
        return 0;
    }
    name_cache
        .container_slots
        .get(&porteur)
        .and_then(|cases| cases.get((slot - 1) as usize))
        .copied()
        .flatten()
        .unwrap_or(0)
}

/// TSK-591 : ou est, au moment de l'usage, un objet pose sur une barre d'action (la barre ne garde que son
/// entree, comme le client) : `(sac, case)` reseau de `CMSG_USE_ITEM` et GUID. Equipement d'abord (bijou,
/// sac 255 et emplacement 0 a 18), puis sac a dos et sacs 1 a 4. `None` si le joueur ne l'a plus.
pub(crate) fn position_de_l_objet(stats: &PlayerStats, noms: &crate::net_entities::NameCache, entry: u32) -> Option<(u8, u8, u64)> {
    let est_lui = |guid: u64| {
        guid != 0 && noms.item_guid_to_entry.get(&guid).or_else(|| noms.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF))) == Some(&entry)
    };
    if let Some(i) = stats.equipped_items.iter().position(|g| g.is_some_and(est_lui)) {
        return Some((255, i as u8, stats.equipped_items[i].unwrap_or(0)));
    }
    (0..=4u32)
        .flat_map(|sac| (1..=if sac == 0 { 16 } else { 36 }).map(move |case| (sac, case)))
        .find_map(|(sac, case)| {
            let guid = guid_de_la_case(stats, noms, sac, case);
            est_lui(guid).then(|| crate::gui_host::lua_bag_slot_to_network(sac, case).map(|(b, c)| (b, c, guid))).flatten()
        })
}

/// TSK-624 -- l'objet designe par ce GUID se porte-t-il ?
///
/// `inventory_type` non nul veut dire que l'objet occupe un emplacement
/// d'equipement. Un objet que le serveur n'a pas encore decrit rend faux : il
/// part alors en `UseItem`, ce qui ne detruit rien et reste corrigible, la ou
/// un `AutoEquipItem` sur un objet inconnu serait un pari.
/// TSK-688 : `(premiere page, titre, support)` de l'objet de cette case s'il se lit.
/// Comme `objet_se_porte`, un objet que le serveur n'a pas decrit ne se lit pas
/// (WoWee, `readItemBySlot` : « no page text », rien n'est envoye).
fn page_lisible(name_cache: &crate::net_entities::NameCache, guid: u64) -> Option<(u32, String, u32)> {
    name_cache
        .item_guid_to_entry
        .get(&guid)
        .or_else(|| name_cache.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF)))
        .and_then(|entry| name_cache.items.get(entry))
        .filter(|info| info.page_text != 0)
        .map(|info| (info.page_text, info.name.clone(), info.page_material))
}

pub(crate) fn objet_se_porte(name_cache: &crate::net_entities::NameCache, guid: u64) -> bool {
    name_cache
        .item_guid_to_entry
        .get(&guid)
        .or_else(|| name_cache.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF)))
        .and_then(|entry| name_cache.items.get(entry))
        .is_some_and(|info| info.inventory_type != 0)
}

/// TSK-675 -- traduit un `SendChatMessage(texte, type, langue, cible)` du
/// FrameXML, range en `(texte, "TYPE:cible")`, en commande reseau.
///
/// `langue` est celle que parle le personnage (`chat_ui::langue_parlee`) : le
/// serveur refuse la langue universelle a un joueur. Une commande de MJ
/// (`.npc ...`) part comme un message dit : c'est le serveur qui la reconnait.
pub fn commande_de_chat(texte: &str, genre: &str, langue: u32) -> Option<quest3d_net::world::WorldCommand> {
    use quest3d_net::world::chat::*;
    let (type_lu, cible) = genre.split_once(':').unwrap_or((genre, ""));
    let chat_type = match type_lu {
        "SAY" => CHAT_MSG_SAY,
        "PARTY" => CHAT_MSG_PARTY,
        "RAID" => CHAT_MSG_RAID,
        "GUILD" => CHAT_MSG_GUILD,
        "OFFICER" => CHAT_MSG_OFFICER,
        "YELL" => CHAT_MSG_YELL,
        "WHISPER" => CHAT_MSG_WHISPER,
        "EMOTE" => CHAT_MSG_EMOTE,
        "CHANNEL" => CHAT_MSG_CHANNEL,
        // TSK-1185 : `/afk`, `/dnd`, `/rw`, `/bg` (AzerothCore `HandleMessagechatOpcode`).
        "AFK" => CHAT_MSG_AFK,
        "DND" => CHAT_MSG_DND,
        "RAID_WARNING" => CHAT_MSG_RAID_WARNING,
        "BATTLEGROUND" => CHAT_MSG_BATTLEGROUND,
        _ => return None,
    };
    let avec_cible = matches!(type_lu, "WHISPER" | "CHANNEL");
    if avec_cible && cible.is_empty() {
        return None;
    }
    Some(quest3d_net::world::WorldCommand::SendChatMessage {
        chat_type: chat_type as u32,
        language: langue,
        target: avec_cible.then(|| cible.to_string()),
        text: texte.to_string(),
    })
}

/// Messages de l'hote vers l'interface Lua : erreurs rouges, informations jaunes, totems (TSK-984 lot C).
/// Regroupes pour rester sous les seize parametres d'un systeme Bevy.
#[derive(bevy::ecs::system::SystemParam)]
pub struct MessagesVersLua<'w> {
    pub erreurs_ui: ResMut<'w, crate::echecs_de_sort::ErreursUi>,
    pub infos_ui: ResMut<'w, crate::echecs_de_sort::InfosUi>,
    pub totems_du_serveur: Option<ResMut<'w, crate::net_entities::TotemsDuServeur>>,
    /// TSK-984 suite : tir automatique, vers `IsAutoRepeatAction` et ses evenements.
    pub tir_auto: Option<ResMut<'w, crate::spell_mechanics::TirAutomatique>>,
    /// TSK-522 : lecteur de musique, cible de `PauseMusic` / `ResumeMusic` / `StopMusic`.
    pub musique: Option<ResMut<'w, crate::music::MusicPlaylist>>,
}

/// TSK-1001 : point de vue a distance (`PLAYER_FARSIGHT`), regroupe (limite de 16 parametres).
#[derive(bevy::ecs::system::SystemParam)]
pub struct PointDeVueParams<'w, 's> {
    pub distante: ResMut<'w, crate::net_entities::VueDistante>,
    pub precedent: Local<'s, Option<u64>>,
}

/// TSK-1067 : `autoUnshift` : le sort de forme est annule avant un sort que la forme interdit, sur le
/// meme canal, pour que le serveur recoive l'annulation d'abord.
fn quitter_la_forme_si_besoin(st: &quest3d_lua::LuaGameState, sort: u32, tx: &std::sync::mpsc::Sender<quest3d_net::world::WorldCommand>) {
    if let Some(forme) = st.forme_a_quitter(sort) {
        info!("[gui_bridge] sort {sort} interdit en forme : annulation de la forme {forme}");
        let _ = tx.send(quest3d_net::world::WorldCommand::AnnulerAura(forme));
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_lua_game_state_system(
    time: Res<Time>,
    player_guid: Res<LocalPlayerGuid>,
    player_stats: Res<PlayerStats>,
    name_cache: Res<crate::net_entities::NameCache>,
    current_target: Res<CurrentTarget>,
    registre: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    lua_runtime: Res<LuaRuntime>,
    mut sound_events: MessageWriter<SoundEvent>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    mut app_exit: MessageWriter<AppExit>,
    apparence: Option<Res<crate::net_movement::LocalPlayerAppearance>>,
    mut auto_attacking: ResMut<crate::combat_target::AutoAttacking>,
    mut messages: MessagesVersLua,
    mut zone_annoncee: Local<Option<u32>>,
    mut macros_locales_lues: Local<bool>,
    mut vue: PointDeVueParams,
) {
    // TSK-1001 : `PLAYER_FARSIGHT` change : `CMSG_FAR_SIGHT` part et la camera suit (ou revient).
    let farsight = match (player_stats.farsight_lo, player_stats.farsight_hi) {
        (Some(lo), hi) => u64::from(lo) | (u64::from(hi.unwrap_or(0)) << 32),
        _ => 0,
    };
    let nouveau = (farsight != 0).then_some(farsight);
    if *vue.precedent != nouveau {
        *vue.precedent = nouveau;
        vue.distante.0 = nouveau;
        if let Some(Ok(guard)) = world_conn.as_ref().map(|c| c.handle.lock()) {
            if let Some(handle) = guard.as_ref() {
                info!("[gui_bridge] point de vue a distance : {farsight:#X}");
                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::FarSight(nouveau.is_some()));
            }
        }
    }
    let MessagesVersLua { erreurs_ui, infos_ui, totems_du_serveur, tir_auto, musique } = &mut messages;
    let _chrono = crate::profil_systemes::Chrono::demarrer("sync_lua_game_state_system");
    let cible_pilotee_en_lua = registre
        .as_ref()
        .is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::TargetFrame));
    let Ok(mut engine) = lua_runtime.0.write() else { return };
    let _ = engine.update(time.delta_secs());

    // TSK-951 : informations (progression de quete...) : `UI_INFO_MESSAGE` et le cadre jaune.
    for texte in infos_ui.0.drain(..) {
        if let Err(e) = engine.fire_event("UI_INFO_MESSAGE", &[texte.as_str()]) {
            warn!("[gui_bridge] UI_INFO_MESSAGE en echec : {e}");
        }
        let _ = engine.lua.load(format!(
            "if UIErrorsFrame and UIErrorsFrame.AddMessage then UIErrorsFrame:AddMessage({}, 1.0, 1.0, 0.0, 1.0) end",
            quest3d_lua::framexml::chaine_lua(&texte)
        )).exec();
    }
    // TSK-984 lot C : totems annonces par le serveur, et leur expiration, vers `GetTotemInfo` et `PLAYER_TOTEM_UPDATE`.
    if let Some(totems) = totems_du_serveur.as_mut() {
        let mut changes: Vec<u8> = std::mem::take(&mut totems.a_annoncer);
        for (i, case) in totems.emplacements.iter_mut().enumerate() {
            if case.as_ref().is_some_and(|t| t.pose.elapsed().as_millis() > u128::from(t.duree_ms)) {
                *case = None;
                changes.push(i as u8);
            }
        }
        if !changes.is_empty() {
            let maintenant = f64::from(engine.state.read().current_time);
            for i in changes {
                let totem = totems.emplacements.get(i as usize).cloned().flatten().map(|t| quest3d_lua::state::TotemLua {
                    guid: t.guid,
                    spell_id: t.spell_id,
                    nom: t.nom,
                    icone: t.icone,
                    debut: maintenant - t.pose.elapsed().as_secs_f64(),
                    duree_s: f64::from(t.duree_ms) / 1000.0,
                });
                if let Some(case) = engine.state.write().totems.get_mut(i as usize) {
                    *case = totem;
                }
                let _ = engine.fire_event("PLAYER_TOTEM_UPDATE", &[(i + 1).to_string().as_str()]);
            }
        }
    }
    // TSK-984 suite : tir automatique -> etat Lua et `START_AUTOREPEAT_SPELL` / `STOP_AUTOREPEAT_SPELL`.
    if let Some(t) = tir_auto.as_mut() {
        if t.annonce != t.sort {
            t.annonce = t.sort;
            engine.state.write().tir_automatique = t.sort;
            let _ = engine.fire_event(if t.sort.is_some() { "START_AUTOREPEAT_SPELL" } else { "STOP_AUTOREPEAT_SPELL" }, &[]);
        }
    }
    for entree in erreurs_ui.0.drain(..) {
        // `_G[nom]` : chaine localisee du client (`SPELL_FAILED_OUT_OF_RANGE` = « Out of range. ») ;
        // l'argument remplit son `%s` (`SPELL_FAILED_REAGENTS` = « Missing reagent: %s »).
        let (nom, argument) = match entree.split_once(crate::echecs_de_sort::SEPARATEUR_ARGUMENT) {
            Some((n, a)) => (n.to_string(), Some(a.to_string())),
            None => (entree, None),
        };
        if let Err(e) = engine.lua.load(crate::echecs_de_sort::LUA_ERREUR_UI).call::<()>((nom.clone(), argument)) {
            warn!("[erreurs] {nom} : {e}");
        }
    }

    let mut evenements_xp: Vec<&str> = Vec::new();
    let mut drapeaux_changes = false;
    // 1. Mise à jour de l'état de l'unité joueur
    {
        let mut st = engine.state.write();
        if let Some(h) = player_stats.health { st.player.health = h; }
        // TSK-1001 : sort de resurrection propre et mascotte invoquee (GUID complet).
        st.self_res_spell = player_stats.self_res_spell.unwrap_or(0);
        st.mascotte_guid = match (player_stats.critter_lo, player_stats.critter_hi) {
            (Some(lo), hi) => u64::from(lo) | (u64::from(hi.unwrap_or(0)) << 32),
            _ => 0,
        };
        if let Some(mh) = player_stats.max_health { st.player.max_health = mh; }
        // TSK-727 : `UnitIsCharmed('player')` (charme ou possession subis, `UNIT_FIELD_CHARMEDBY`).
        st.player.charme = player_stats.charmed_by_lo.unwrap_or(0) != 0 || player_stats.charmed_by_hi.unwrap_or(0) != 0;
        if let Some(p) = player_stats.power { st.player.power = p; }
        if let Some(mp) = player_stats.max_power { st.player.max_power = mp; }
        if let Some(lvl) = player_stats.level { st.player.level = lvl; }
        // TSK-953 : titres connus et titre choisi (champs du joueur), table `CharTitles.dbc`.
        st.titres_connus = player_stats.titres_connus;
        if let Some(t) = player_stats.titre_choisi { st.titre_choisi = t; }
        if st.titres.is_empty() {
            st.titres = crate::titres::liste();
        }
        // TSK-955 : guids equipes et de sac (jeux d'equipement, sertissage), gemmes serties, drapeaux
        // du joueur (JcJ, heaume, cape), apparence pour le barbier, tables de gemmes et de barbier.
        for (k, g) in player_stats.equipped_items.iter().enumerate() {
            st.guids_equipes[k] = g.unwrap_or(0);
        }
        st.guids_de_sac.clear();
        for case in 1..=16u32 {
            let g = guid_de_la_case(&player_stats, &name_cache, 0, case);
            if g != 0 {
                st.guids_de_sac.insert((0, case), g);
            }
        }
        for sac in 1..=4u32 {
            for case in 1..=36u32 {
                let g = guid_de_la_case(&player_stats, &name_cache, sac, case);
                if g != 0 {
                    st.guids_de_sac.insert((sac, case), g);
                }
            }
        }
        if st.gemmes_par_guid.len() != name_cache.item_guid_to_gemmes.len() {
            st.gemmes_par_guid = name_cache.item_guid_to_gemmes.clone();
        }
        if let Some(f) = player_stats.player_flags {
            if st.drapeaux_joueur != f {
                st.drapeaux_joueur = f;
                drapeaux_changes = true;
            }
        }
        // TSK-666 : pendant la seance, le modele porte le choix (`barbier_wotlk`) : l'apparence ne dit plus ce qui est
        // porte, `actuel` reste celle d'avant (cout et `isCurrent` en dependent).
        if let Some(a) = apparence.as_deref().filter(|_| !st.barbier.ouvert) {
            st.barbier.actuel = [u32::from(a.hair_style), u32::from(a.hair_color), u32::from(a.facial_hair), u32::from(a.skin)];
            st.barbier.choix = st.barbier.actuel;
        }
        if st.styles_de_barbier.is_empty() && crate::gemmes::pretes() {
            let t = crate::gemmes::tables();
            st.proprietes_de_gemme = t.proprietes;
            st.enchantements_de_gemme = t.enchantements;
            st.styles_de_barbier = t.styles;
            st.barbier.cout_de_base = t.couts.get((st.player.level as usize).saturating_sub(1)).copied().unwrap_or(0);
        } else if let Some(c) = crate::gemmes::tables().couts.get((st.player.level as usize).saturating_sub(1)) {
            st.barbier.cout_de_base = *c;
        }
        // Macros locales (`macros-cache.txt`) : lues une fois, en attendant celles du serveur.
        if !*macros_locales_lues {
            *macros_locales_lues = true;
            if let Ok(texte) = quest3d_plateforme::fs::read_to_string(crate::chemins::dossier_des_saved_variables().join("macros-cache.txt")) {
                if st.macros_de_compte.is_empty() {
                    st.macros_de_compte = quest3d_lua::api::services::macros_du_texte(&texte);
                }
            }
        }
        if std::mem::take(&mut st.macros_a_ecrire) {
            let dossier = crate::chemins::dossier_des_saved_variables();
            let _ = quest3d_plateforme::fs::create_dir_all(&dossier);
            if let Err(e) = quest3d_plateforme::fs::write(dossier.join("macros-cache.txt"), quest3d_lua::api::services::texte_des_macros(&st.macros_de_compte)) {
                warn!("[gui_bridge] macros-cache.txt : {e}");
            }
        }
        // TSK-954 : equipes d'arene d'apres `PLAYER_FIELD_ARENA_TEAM_INFO` (7 mots par case) ; une equipe
        // nouvelle est demandee au serveur (identite + stats, puis effectif), une case a 0 est videe.
        for place in 0..3 {
            let mots = &player_stats.equipes_d_arene[place * 7..place * 7 + 7];
            let id = mots[0];
            if id == 0 {
                if st.arena_teams[place].take().is_some() {
                    evenements_xp.push("ARENA_TEAM_UPDATE");
                }
                continue;
            }
            if st.arena_teams[place].as_ref().is_none_or(|t| t.team_id != id) && st.equipes_d_arene_demandees[place] != id {
                st.equipes_d_arene_demandees[place] = id;
                st.intentions_pvp.push(quest3d_lua::state::IntentionPvp::AreneDemanderEquipe(id));
                st.intentions_pvp.push(quest3d_lua::state::IntentionPvp::AreneDemanderEffectif(id));
            }
            if let Some(t) = st.arena_teams[place].as_mut().filter(|t| t.team_id == id) {
                t.player_played = mots[3];
                t.player_season_played = mots[4];
                t.player_rating = mots[6];
            }
        }
        st.player.exists = player_guid.0 != 0;
        // Retour du 27/09 : la barre d'experience restait vide.
        let xp = (player_stats.xp.unwrap_or(0), player_stats.next_level_xp.unwrap_or(0));
        let repos = player_stats.rested_xp.unwrap_or(0);
        let xp_change = (st.xp, st.xp_max) != xp;
        let repos_change = st.xp_repos != repos;
        (st.xp, st.xp_max) = xp;
        st.xp_repos = repos;
        if xp_change || repos_change {
            evenements_xp.push(if xp_change { "PLAYER_XP_UPDATE" } else { "UPDATE_EXHAUSTION" });
            if xp_change && repos_change {
                evenements_xp.push("UPDATE_EXHAUSTION");
            }
        }

        // 2. Mise a jour de la cible courante
        //
        // TSK-584 : uniquement quand le TargetFrame n'est pas piloté en Lua.
        // Sinon deux systemes ecrivent `st.target` dans la meme frame : celui-ci
        // en silence, `gui_host::sync_lua_target_frame_system` avec les
        // evenements du FrameXML. A la perte de cible, ce bloc mettait `None`
        // en premier, l'autre ne voyait plus aucun changement et
        // `TargetFrame_Update` n'etait jamais appele : le cadre restait affiche
        // sur une cible inexistante. Leur desaccord permanent sur le contenu de
        // `UnitData` rejouait aussi tout l'evenementiel de ciblage a chaque
        // frame (mesure : 76 `TargetFrame:Show()` par seconde).
        if cible_pilotee_en_lua {
            // rien ici : `gui_host` est seul proprietaire
        } else if let Some(target_guid) = current_target.0 {
            if let Some(target_unit) = st.units_by_guid.get(&target_guid).cloned() {
                st.target = Some(target_unit);
            } else {
                st.target = Some(UnitData {
                    guid: target_guid,
                    name: "Target".into(),
                    exists: true,
                    ..default()
                });
            }
        } else {
            st.target = None;
        }

        // TSK-1151 : `PlaySoundFile` / `StopSound` : le fichier lui-meme est joue, ou arrete.
        for intention in std::mem::take(&mut st.intentions_son) {
            match intention {
                quest3d_lua::state::IntentionSon::Jouer { poignee, chemin, disque, canal } => {
                    sound_events.write(SoundEvent::Fichier { poignee, chemin, disque, canal });
                }
                quest3d_lua::state::IntentionSon::Arreter { poignee, fondu_ms } => {
                    sound_events.write(SoundEvent::ArretFichier { poignee, fondu_ms });
                }
            }
        }

        // 3. Consommation des sons demandés en Lua (PlaySound / PlaySoundFile / Music)
        for sound_name in st.pending_played_sounds.drain(..) {
            let sound_lower = sound_name.to_lowercase();
            // TSK-522 : les commandes de musique (Play/Stop/Pause/Resume/volume) vont au lecteur
            // reel (`music::MusicPlaylist`), qui suspend son `AudioSink` sans perdre la position.
            let est_musique = sound_lower.starts_with("music:")
                || sound_lower.starts_with("set_music_vol:")
                || matches!(sound_lower.as_str(), "music_stop" | "music_pause" | "music_resume");
            if est_musique {
                if let Some(musique) = musique.as_mut() {
                    musique.appliquer_commande_lua(&sound_name);
                }
                continue;
            } else {
                // TSK-730 : `PlaySound(nom)` joue l'entree de ce nom dans SoundEntries.dbc (plus de
                // tri par mot-cle qui rendait le meme clic pour tous les autres noms).
                sound_events.write(SoundEvent::Nom { nom: sound_name });
            }
        }

        // 4. Consommation des intentions d'inventaire Lua (TSK-529 / DEC-030)
        if let Some(conn) = world_conn.as_ref() {
            if let Ok(guard) = conn.handle.lock() {
                if let Some(handle) = guard.as_ref() {
                    // TSK-949 : la zone (`AreaTable` racine, posee par la minicarte) part au serveur
                    // a chaque changement (`CMSG_ZONEUPDATE` : canaux de zone, musique, PvP).
                    // TSK-950 : canaux du serveur, demandes de canal, emotes.
                    if st.canaux_du_serveur.is_empty() {
                        st.canaux_du_serveur = crate::canaux_du_serveur::liste();
                    }
                    let zone_texte = st.zone_courante.zone.clone();
                    for intention in std::mem::take(&mut st.intentions_canal) {
                        use quest3d_lua::state::IntentionCanal as I;
                        use quest3d_net::world::canaux::OrdreCanal as O;
                        let complet = |nom: &str| crate::canaux_du_serveur::resoudre(nom, &zone_texte).1;
                        let ordre = match intention {
                            I::Rejoindre { nom, mot_de_passe } => {
                                let (id, nom) = crate::canaux_du_serveur::resoudre(&nom, &zone_texte);
                                O::Rejoindre { id, nom, mot_de_passe }
                            }
                            I::Quitter(n) => O::Quitter(complet(&n)),
                            I::Lister(n) => O::Lister(complet(&n)),
                            I::MotDePasse { canal, mot_de_passe } => O::MotDePasse { canal: complet(&canal), mot_de_passe },
                            I::Proprietaire(n) => O::Proprietaire(complet(&n)),
                            I::DefinirProprietaire { canal, joueur } => O::DefinirProprietaire { canal: complet(&canal), joueur },
                            I::Moderateur { canal, joueur } => O::Moderateur { canal: complet(&canal), joueur },
                            I::Demoderateur { canal, joueur } => O::Demoderateur { canal: complet(&canal), joueur },
                            I::Muet { canal, joueur } => O::Muet { canal: complet(&canal), joueur },
                            I::NonMuet { canal, joueur } => O::NonMuet { canal: complet(&canal), joueur },
                            I::Inviter { canal, joueur } => O::Inviter { canal: complet(&canal), joueur },
                            I::Expulser { canal, joueur } => O::Expulser { canal: complet(&canal), joueur },
                            I::Bannir { canal, joueur } => O::Bannir { canal: complet(&canal), joueur },
                            I::Debannir { canal, joueur } => O::Debannir { canal: complet(&canal), joueur },
                            I::Annonces(n) => O::Annonces(complet(&n)),
                            I::Moderer(n) => O::Moderer(complet(&n)),
                        };
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::Canal(ordre));
                    }
                    for (jeton, unite) in std::mem::take(&mut st.intentions_emote) {
                        match crate::ambiance_serveur::id_de_l_emote(&jeton) {
                            Some(emote_texte) => {
                                let cible = if unite.eq_ignore_ascii_case("target") { st.target.as_ref().map_or(0, |t| t.guid) } else { 0 };
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::EmoteTexte { emote_texte, emote: u32::MAX, cible });
                            }
                            None => warn!("[gui_bridge] emote inconnue : {jeton}"),
                        }
                    }
                    let zone = st.zone_courante.aire_racine;
                    if zone != 0 && *zone_annoncee != Some(zone) {
                        *zone_annoncee = Some(zone);
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::ZoneUpdate(zone));
                        // TSK-951 : les statuts de tous les donneurs visibles, a chaque zone.
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::Quete(quest3d_net::world::suivi_de_quete::OrdreDeQuete::StatutsMultiples));
                    }
                    // TSK-951 : la carte du monde veut les points d'interet des quetes du journal.
                    if std::mem::take(&mut st.demande_de_pois) {
                        let ids: Vec<u32> = st.journal.iter().map(|q| q.quest_id).filter(|id| *id != 0).collect();
                        if !ids.is_empty() {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::Quete(quest3d_net::world::suivi_de_quete::OrdreDeQuete::PointsDInteret(ids)));
                        }
                    }
                    // TSK-675 : `SendChatMessage` remplissait cette file et
                    // personne ne la vidait -- le chat du FrameXML ne pouvait
                    // rien envoyer, ni message ni commande de MJ.
                    let noms_des_canaux: Vec<String> = st.canaux.iter().map(|c| c.nom.clone()).collect();
                    for (texte, genre) in st.pending_chat_messages.drain(..) {
                        let langue = crate::chat_ui::langue_parlee(apparence.as_deref());
                        // TSK-950 : `SendChatMessage(texte, "CHANNEL", langue, numero)` : le numero devient le nom.
                        let genre = match genre.strip_prefix("CHANNEL:") {
                            Some(cible) => match cible.trim().parse::<usize>().ok().and_then(|n| noms_des_canaux.get(n.wrapping_sub(1))) {
                                Some(nom) => format!("CHANNEL:{nom}"),
                                None => genre.clone(),
                            },
                            None => genre.clone(),
                        };
                        match commande_de_chat(&texte, &genre, langue) {
                            Some(commande) => {
                                let _ = handle.commands_tx.send(commande);
                                info!("[gui_bridge] Message du chat envoye ({genre})");
                            }
                            None => warn!("[gui_bridge] Type de message non pris en charge : {genre}"),
                        }
                    }
                    for (from_bag, from_slot, to_bag, to_slot) in st.pending_item_moves.drain(..) {
                        if let (Some((src_bag, src_slot)), Some((dst_bag, dst_slot))) = (
                            crate::gui_host::lua_bag_slot_to_network(from_bag, from_slot),
                            crate::gui_host::lua_bag_slot_to_network(to_bag, to_slot),
                        ) {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SwapItem {
                                dst_bag,
                                dst_slot,
                                src_bag,
                                src_slot,
                            });
                            info!("[gui_bridge] Intention Lua exécutée: SwapItem ({from_bag},{from_slot})->({to_bag},{to_slot}) -> Net ({src_bag},{src_slot})->({dst_bag},{dst_slot})");
                        }
                    }
                    // Équiper un sac : la destination n'est pas une case de
                    // conteneur mais un emplacement d'équipement, donc le sac 255
                    // de WoW aux cases 19 à 22.
                    for (from_bag, from_slot, equip_index) in st.pending_bag_equips.drain(..) {
                        if let Some((src_bag, src_slot)) =
                            crate::gui_host::lua_bag_slot_to_network(from_bag, from_slot)
                        {
                            let dst_slot = 19 + equip_index as u8;
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SwapItem {
                                dst_bag: 255,
                                dst_slot,
                                src_bag,
                                src_slot,
                            });
                            info!("[gui_bridge] Intention Lua exécutée: équipement d'un sac ({from_bag},{from_slot}) -> emplacement {dst_slot}");
                        }
                    }
                    // Échanger deux sacs équipés : les deux extrémités sont des
                    // emplacements d'équipement, donc le sac 255 des deux côtés.
                    for (from_equip, to_equip) in st.pending_bag_swaps.drain(..) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SwapItem {
                            dst_bag: 255,
                            dst_slot: 19 + to_equip as u8,
                            src_bag: 255,
                            src_slot: 19 + from_equip as u8,
                        });
                        info!("[gui_bridge] Intention Lua exécutée: échange de sacs équipés {from_equip} -> {to_equip}");
                    }
                    // TSK-622 : retrait d'une piece portee vers une case de
                    // sac. L'emplacement d'equipement se compte a partir de 1
                    // dans le FrameXML et de 0 sur le reseau, d'ou le -1 ; le
                    // sac 255 designe l'inventaire du personnage.
                    for (inventory_slot, to_bag, to_slot) in st.pending_item_unequips.drain(..) {
                        if let Some((dst_bag, dst_slot)) =
                            crate::gui_host::lua_bag_slot_to_network(to_bag, to_slot)
                        {
                            let src_slot = (inventory_slot - 1) as u8;
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SwapItem {
                                dst_bag,
                                dst_slot,
                                src_bag: 255,
                                src_slot,
                            });
                            info!("[gui_bridge] Intention Lua exécutée: retrait de l'emplacement {inventory_slot} -> ({to_bag},{to_slot}) -> Net (255,{src_slot})->({dst_bag},{dst_slot})");
                        }
                    }
                    // Geste inverse : une case de sac vers un emplacement porte.
                    for (from_bag, from_slot, inventory_slot) in st.pending_item_equips.drain(..) {
                        if let Some((src_bag, src_slot)) =
                            crate::gui_host::lua_bag_slot_to_network(from_bag, from_slot)
                        {
                            let dst_slot = (inventory_slot - 1) as u8;
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SwapItem {
                                dst_bag: 255,
                                dst_slot,
                                src_bag,
                                src_slot,
                            });
                            info!("[gui_bridge] Intention Lua exécutée: équipement ({from_bag},{from_slot}) -> emplacement {inventory_slot} -> Net ({src_bag},{src_slot})->(255,{dst_slot})");
                        }
                    }
                    // Echange de deux pieces portees : TSK-999, l'opcode dedie aux deux
                    // emplacements du sac 255 (`CMSG_SWAP_INV_ITEM`), comme le client.
                    for (from_slot, to_slot) in st.pending_equip_swaps.drain(..) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SwapInvItem {
                            depuis: (from_slot - 1) as u8,
                            vers: (to_slot - 1) as u8,
                        });
                        info!("[gui_bridge] Intention Lua exécutée: échange des emplacements portés {from_slot} -> {to_slot}");
                    }
                    // TSK-999 : un objet ordinaire lache sur un emplacement de sac y est range.
                    for (from_bag, from_slot, equip_index) in st.pending_autostore_bag.drain(..) {
                        if let Some((sac, case)) = crate::gui_host::lua_bag_slot_to_network(from_bag, from_slot) {
                            let sac_d_arrivee = 19 + equip_index as u8;
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::AutoStoreBagItem { sac, case, sac_d_arrivee });
                            info!("[gui_bridge] Intention Lua exécutée: rangement de ({from_bag},{from_slot}) dans le sac {sac_d_arrivee}");
                        }
                    }
                    // TSK-999 : `EquipCursorItem(slot)` -- l'objet (par son GUID) va a l'emplacement demande.
                    for (from_bag, from_slot, inventory_slot) in st.pending_equip_to_slot.drain(..) {
                        let guid = guid_de_la_case(&player_stats, &name_cache, from_bag, from_slot);
                        if guid != 0 {
                            let emplacement = (inventory_slot - 1) as u8;
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::AutoEquipItemSlot { guid, emplacement });
                            info!("[gui_bridge] Intention Lua exécutée: équipement de ({from_bag},{from_slot}) vers l'emplacement {inventory_slot}");
                        }
                    }
                    // TSK-999 : clic droit avec la banque ouverte -> un objet de la banque revient dans les sacs.
                    for (bag, slot) in st.pending_autostore_bank.drain(..) {
                        if let Some((sac, case)) = crate::gui_host::lua_bag_slot_to_network(bag, slot) {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::AutoStoreBankItem { sac, case });
                        }
                    }
                    // TSK-1001 : un objet d'un sac part a la banque (`CMSG_AUTOBANK_ITEM`).
                    for (bag, slot) in st.pending_autobank.drain(..) {
                        if let Some((sac, case)) = crate::gui_host::lua_bag_slot_to_network(bag, slot) {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::AutoBankItem { sac, case });
                        }
                    }
                    // TSK-999 : ouverture d'un cadeau ou d'un objet a butin, emballage, munitions.
                    for (bag, slot) in st.ouvertures_d_objet.drain(..) {
                        if let Some((sac, case)) = crate::gui_host::lua_bag_slot_to_network(bag, slot) {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::OpenItem { sac, case });
                        }
                    }
                    for (pb, ps, b, s) in st.pending_wrap.drain(..) {
                        if let (Some((sac_du_papier, case_du_papier)), Some((sac, case))) =
                            (crate::gui_host::lua_bag_slot_to_network(pb, ps), crate::gui_host::lua_bag_slot_to_network(b, s))
                        {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::WrapItem { sac_du_papier, case_du_papier, sac, case });
                        }
                    }
                    for entree in st.munitions_a_poser.drain(..) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SetAmmo(entree));
                    }
                    for (from_bag, from_slot, to_bag, to_slot, count) in st.pending_item_splits.drain(..) {
                        if let (Some((src_bag, src_slot)), Some((dst_bag, dst_slot))) = (
                            crate::gui_host::lua_bag_slot_to_network(from_bag, from_slot),
                            crate::gui_host::lua_bag_slot_to_network(to_bag, to_slot),
                        ) {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SplitItem {
                                src_bag,
                                src_slot,
                                dst_bag,
                                dst_slot,
                                count,
                            });
                            info!("[gui_bridge] Intention Lua exécutée: SplitItem ({from_bag},{from_slot})->({to_bag},{to_slot}) count={count} -> Net ({src_bag},{src_slot})->({dst_bag},{dst_slot})");
                        }
                    }
                    for (bag, slot, count) in st.pending_item_destroys.drain(..) {
                        if let Some((net_bag, net_slot)) = crate::gui_host::lua_bag_slot_to_network(bag, slot) {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::DestroyItem {
                                bag: net_bag,
                                slot: net_slot,
                                count,
                            });
                            info!("[gui_bridge] Intention Lua exécutée: DestroyItem ({bag},{slot}) -> Net ({net_bag},{net_slot}) count={count}");
                        }
                    }
                    // TSK-953 : choix de titre, hauts faits d'un autre joueur.
                    if let Some(index) = st.intention_titre.take() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::ChoisirTitre(index));
                    }
                    if let Some(guid) = st.hauts_faits.inspection_demandee.take() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::InspecterHautsFaits(guid));
                    }
                    // TSK-952 : compagnons et montures (un sort), descente de monture, glyphe pose.
                    for sort in std::mem::take(&mut st.intentions_compagnon) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CastSpell { spell_id: sort, target_guid: 0 });
                    }
                    if std::mem::take(&mut st.descente_demandee) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::Descendre);
                    }
                    if let (Some(socket), Some((bag, slot))) = (st.pending_glyph_socket.take(), st.glyphe_en_main) {
                        if let Some((net_bag, net_slot)) = crate::gui_host::lua_bag_slot_to_network(bag, slot) {
                            let guid = guid_de_la_case(&player_stats, &name_cache, bag, slot);
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::UseItemGlyphe {
                                bag: net_bag,
                                slot: net_slot,
                                item_guid: guid,
                                spell_id: name_cache.sort_d_utilisation_du_guid(guid),
                                glyph_index: socket.saturating_sub(1),
                            });
                            info!("[gui_bridge] glyphe ({bag},{slot}) pose dans l'emplacement {socket}");
                        }
                        st.glyphe_en_main = None;
                    }
                    let utilisations: Vec<_> = std::mem::take(&mut st.pending_item_uses);
                    for (bag, slot) in utilisations {
                        if let Some((net_bag, net_slot)) = crate::gui_host::lua_bag_slot_to_network(bag, slot) {
                            let guid = guid_de_la_case(&player_stats, &name_cache, bag, slot);
                            // TSK-952 : un glyphe (classe d'objet 16) se prend en main ; `PlaceGlyphInSocket` l'envoie.
                            let est_un_glyphe = name_cache.item_guid_to_entry.get(&guid).and_then(|e| name_cache.items.get(e)).is_some_and(|i| i.class == 16);
                            if est_un_glyphe {
                                st.glyphe_en_main = Some((bag, slot));
                                info!("[gui_bridge] glyphe ({bag},{slot}) pris en main");
                                continue;
                            }
                            // TSK-807 : « Nourrir le familier » attendait un objet : le sort part sur lui.
                            if std::mem::replace(&mut st.nourrissage_attendu, false) {
                                if guid != 0 {
                                    let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CastSpellItem { spell_id: SORT_NOURRIR_LE_FAMILIER, item_guid: guid });
                                    info!("[gui_bridge] Intention Lua exécutée: Nourrir le familier avec ({bag},{slot}) guid={guid}");
                                }
                                continue;
                            }
                            // TSK-624 : « utiliser » une piece d'equipement, c'est
                            // l'equiper, et le client original ne passe pas par le
                            // meme opcode pour les deux. `inventory_type` non nul
                            // dit que l'objet se porte ; c'est un aiguillage, pas
                            // une autorisation — le serveur reste seul juge du
                            // niveau, de la classe ou du type d'armure, et c'est
                            // lui qui remplace la piece deja portee le cas echeant.
                            // TSK-688 : un livre ou une lettre se lit (CMSG_READ_ITEM, puis
                            // sa page de texte) au lieu de se « porter » ou de s'utiliser.
                            if let Some((page, titre, matiere)) = page_lisible(&name_cache, guid) {
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::ReadItem {
                                    bag: net_bag,
                                    slot: net_slot,
                                });
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::QueryPageText {
                                    page_id: page,
                                    guid: if guid != 0 { guid } else { player_guid.0 },
                                });
                                st.ouvertures_livre.push(quest3d_lua::state::OuvertureLivre { titre, matiere });
                                info!("[gui_bridge] Intention Lua exécutée: lecture ({bag},{slot}) -> ReadItem ({net_bag},{net_slot}) page={page} guid={guid}");
                            } else if objet_se_porte(&name_cache, guid) {
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::AutoEquipItem {
                                    bag: net_bag,
                                    slot: net_slot,
                                });
                                info!("[gui_bridge] Intention Lua exécutée: AutoEquipItem ({bag},{slot}) -> Net ({net_bag},{net_slot}) guid={guid}");
                            } else {
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::UseItem {
                                    bag: net_bag,
                                    slot: net_slot,
                                    item_guid: guid,
                                    spell_id: name_cache.sort_d_utilisation_du_guid(guid),
                                });
                                info!("[gui_bridge] Intention Lua exécutée: UseItem ({bag},{slot}) -> Net ({net_bag},{net_slot}) guid={guid} sort={}", name_cache.sort_d_utilisation_du_guid(guid));
                            }
                        }
                    }

                    // 4b. Auto-attaque demandee par le Lua (`AttackTarget`, `StartAttack`, `StopAttack`).
                    for demarre in std::mem::take(&mut st.pending_attaques) {
                        match (demarre, current_target.0) {
                            (true, Some(guid)) if !auto_attacking.0 => {
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::AttackSwing(guid));
                                auto_attacking.0 = true;
                                info!("[gui_bridge] Intention Lua exécutée: auto-attaque sur 0x{guid:X}");
                            }
                            (false, _) if auto_attacking.0 => {
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::AttackStop);
                                auto_attacking.0 = false;
                                info!("[gui_bridge] Intention Lua exécutée: arrêt de l'auto-attaque");
                            }
                            _ => {}
                        }
                    }

                    // 4c. Ordres au familier (`PetAttack`, `CastPetAction`...) : `CMSG_PET_ACTION` (TSK-807).
                    let pet_guid = st.pet.as_ref().map(|u| u.guid);
                    for action in std::mem::take(&mut st.pending_pet_actions) {
                        if let Some(pet_guid) = pet_guid {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::PetAction {
                                pet_guid,
                                action,
                                target_guid: current_target.0.unwrap_or(0),
                            });
                            info!("[gui_bridge] Intention Lua exécutée: ordre au familier 0x{action:08X} cible={:?}", current_target.0);
                        }
                    }

                    // TSK-997 : cases de la barre deplacees, arret d'attaque, totems detruits, refus de butin.
                    let cases: Vec<(u32, u32)> = std::mem::take(&mut st.pending_pet_set_actions);
                    if let (Some(pet_guid), false) = (pet_guid, cases.is_empty()) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::PetSetAction { pet_guid, cases });
                    }
                    if std::mem::take(&mut st.pet_stop_attack) {
                        if let Some(pet_guid) = pet_guid {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::PetStopAttack(pet_guid));
                        }
                    }
                    for emplacement in std::mem::take(&mut st.totems_a_detruire) {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::TotemDestroyed(emplacement));
                        if let Some(t) = totems_du_serveur.as_mut() {
                            if let Some(case) = t.emplacements.get_mut(emplacement as usize) {
                                *case = None;
                            }
                        }
                    }
                    if let Some(refuse) = st.refus_de_butin_a_envoyer.take() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::OptOutOfLoot(refuse));
                    }
                    for (spell, actif) in std::mem::take(&mut st.pending_pet_autocast) {
                        if let Some(pet_guid) = pet_guid {
                            let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::PetAutocast { pet_guid, spell, actif });
                            info!("[gui_bridge] Intention Lua exécutée: autocast du familier sort={spell} actif={actif}");
                        }
                    }

                    // 4d. Ecurie du chasseur et abandon/renommage du familier (TSK-807).
                    {
                        use quest3d_lua::state::IntentionEcurie as I;
                        use quest3d_net::world::dispatch::OrdreEcurie as O;
                        use quest3d_net::world::WorldCommand::Ecurie;
                        let maitre = st.ecurie.as_ref().map(|e| e.maitre);
                        let mut ordres: Vec<O> = Vec::new();
                        for geste in std::mem::take(&mut st.pending_ecurie) {
                            match (geste, maitre, pet_guid) {
                                (I::Lister, Some(m), _) => ordres.push(O::Lister(m)),
                                (I::MettreEnEcurie, Some(m), _) => ordres.push(O::MettreEnEcurie(m)),
                                (I::Rappeler(n), Some(m), _) => ordres.push(O::Rappeler(m, n)),
                                (I::Echanger(n), Some(m), _) => ordres.push(O::Echanger(m, n)),
                                (I::AcheterEmplacement, Some(m), _) => ordres.push(O::AcheterEmplacement(m)),
                                (I::Abandonner, _, Some(p)) => ordres.push(O::Abandonner(p)),
                                (I::Renommer(nom), _, Some(p)) => ordres.push(O::Renommer(p, nom)),
                                _ => {}
                            }
                        }
                        if let Some(m) = st.pending_ecurie_maitre_a_relister.take() {
                            ordres.push(O::Lister(m));
                        }
                        for o in ordres {
                            info!("[gui_bridge] Intention Lua exécutée: écurie {o:?}");
                            let _ = handle.commands_tx.send(Ecurie(o));
                        }
                    }

                    // 5. Consommation des intentions de lancement de sorts Lua (TSK-540 / TSK-551)
                    let pending_casts = std::mem::take(&mut st.pending_casts);
                    for (spell_id, target_str) in pending_casts {
                        // TSK-807 : Nourrir le familier attend un objet, choisi ensuite dans un sac.
                        if SORTS_NOURRIR.contains(&spell_id) {
                            st.nourrissage_attendu = true;
                            info!("[gui_bridge] Nourrir le familier : choisir un objet dans un sac");
                            continue;
                        }
                        if spell_id == SORT_ATTAQUE {
                            if let Some(c) = basculer_l_attaque(current_target.0, &mut auto_attacking.0) {
                                let _ = handle.commands_tx.send(c);
                            }
                            info!("[gui_bridge] Intention Lua exécutée: Attaque -> auto-attaque {}", auto_attacking.0);
                            continue;
                        }
                        // TSK-700 : `autoSelfCast` quand le sort ne nomme pas sa cible.
                        let auto_soi = crate::cvars_moteur::cvar_vraie(&engine.lua, "autoSelfCast");
                        let attaquable = st.target.as_ref().is_some_and(|t| t.can_attack);
                        let target_guid = match target_str.as_deref() {
                            Some("target") => current_target.0.unwrap_or(player_guid.0),
                            Some("player") => player_guid.0,
                            _ => crate::cvars_moteur::cible_du_sort(crate::cvars_moteur::sort_amical(spell_id), auto_soi, current_target.0, attaquable, player_guid.0),
                        };
                        quitter_la_forme_si_besoin(&st, spell_id, &handle.commands_tx);
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CastSpell {
                            spell_id,
                            target_guid,
                        });
                        info!("[gui_bridge] Intention Lua exécutée: CastSpellByID id={spell_id} target=0x{target_guid:016X}");
                    }

                    // 6. Consommation des clics de barre d'action Lua (TSK-540 / TSK-551)
                    let pending_actions = std::mem::take(&mut st.pending_actions);
                    for action_slot in pending_actions {
                        if let Some(action) = st.action_slots.get(&action_slot) {
                            if !(action.action_type == "spell" && action.id > 0 && action.is_usable) {
                                info!("[gui_bridge] UseAction slot={action_slot} ignoree : type={} id={} utilisable={}", action.action_type, action.id, action.is_usable);
                            }
                            if action.action_type == "spell" && SORTS_NOURRIR.contains(&action.id) {
                                st.nourrissage_attendu = true;
                            } else if action.action_type == "item" && action.is_usable {
                                // TSK-591 : un objet de la barre part avec sa position du moment dans les sacs.
                                match position_de_l_objet(&player_stats, &name_cache, action.id) {
                                    Some((bag, slot, item_guid)) => {
                                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::UseItem {
                                            bag,
                                            slot,
                                            item_guid,
                                            spell_id: name_cache.sort_d_utilisation(action.id),
                                        });
                                        info!("[gui_bridge] Intention Lua exécutée: UseAction slot={action_slot} objet {} -> UseItem ({bag},{slot}) guid=0x{item_guid:X}", action.id);
                                    }
                                    None => info!("[gui_bridge] UseAction slot={action_slot} : objet {} absent des sacs", action.id),
                                }
                            } else if action.action_type == "spell" && action.id == SORT_ATTAQUE && action.is_usable {
                                if let Some(c) = basculer_l_attaque(current_target.0, &mut auto_attacking.0) {
                                    let _ = handle.commands_tx.send(c);
                                }
                                info!("[gui_bridge] Intention Lua exécutée: UseAction slot={action_slot} Attaque -> auto-attaque {}", auto_attacking.0);
                            } else if action.action_type == "spell" && tir_auto.as_ref().is_some_and(|t| t.sort == Some(action.id)) {
                                // TSK-984 suite : un second clic sur le sort qui se repete l'arrete.
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CancelAutoRepeat);
                                if let Some(t) = tir_auto.as_mut() {
                                    t.sort = None;
                                }
                                info!("[gui_bridge] Intention Lua exécutée: arret du tir automatique {}", action.id);
                            } else if action.action_type == "spell" && action.id > 0 && action.is_usable {
                                // TSK-700 : `autoSelfCast` (sort amical sur une cible attaquable ou sans cible : sur soi).
                                let auto_soi = crate::cvars_moteur::cvar_vraie(&engine.lua, "autoSelfCast");
                                let attaquable = st.target.as_ref().is_some_and(|t| t.can_attack);
                                let target_guid = crate::cvars_moteur::cible_du_sort(crate::cvars_moteur::sort_amical(action.id), auto_soi, current_target.0, attaquable, player_guid.0);
                                quitter_la_forme_si_besoin(&st, action.id, &handle.commands_tx);
                                let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::CastSpell {
                                    spell_id: action.id,
                                    target_guid,
                                });
                                info!("[gui_bridge] Intention Lua exécutée: UseAction slot={action_slot} spell_id={} target=0x{target_guid:016X}", action.id);
                            }
                        }
                    }

                    // 6 bis. Onglet « Réputation » (TSK-628). La guerre, le
                    // sommeil et la faction suivie appartiennent au serveur :
                    // l'API Lua a deja coche la case pour que l'ecran reponde
                    // au clic, mais sans ces paquets le prochain
                    // SMSG_INITIALIZE_FACTIONS la decocherait.
                    let demandes = std::mem::take(&mut st.pending_faction_requests);
                    for demande in demandes {
                        let commande = match demande {
                            quest3d_lua::FactionRequest::AtWar { rep_list_id, at_war } => {
                                quest3d_net::world::WorldCommand::SetFactionAtWar { rep_list_id, at_war }
                            }
                            quest3d_lua::FactionRequest::Inactive { rep_list_id, inactive } => {
                                quest3d_net::world::WorldCommand::SetFactionInactive { rep_list_id, inactive }
                            }
                            quest3d_lua::FactionRequest::Watched(rep_list_id) => {
                                quest3d_net::world::WorldCommand::SetWatchedFaction(rep_list_id)
                            }
                        };
                        let _ = handle.commands_tx.send(commande);
                        info!("[gui_bridge] Intention Lua exécutée: réputation {demande:?}");
                    }
                }
            }
        }

        // 7. Consommation des intentions de sortie / déconnexion (TSK-552)
        if st.pending_quit {
            st.pending_quit = false;
            info!("[gui_bridge] Intention Lua Quit() reçue : fermeture complète du moteur et retour au shell");
            app_exit.write(AppExit::Success);
        }
        if st.pending_binder_confirm {
            st.pending_binder_confirm = false;
            let guid = st.binder_guid;
            info!("[gui_bridge] ConfirmBinder() : CMSG_BINDER_ACTIVATE vers l'aubergiste {guid:#x}");
            if let Some(conn) = world_conn.as_ref() {
                if let Ok(guard) = conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::BinderActivate(guid));
                    }
                }
            }
        }
        if let Some((guid, accepter)) = st.pending_resurrect_response.take() {
            info!("[gui_bridge] StaticPopup RESURRECT : {} (CMSG_RESURRECT_RESPONSE)", if accepter { "acceptee" } else { "refusee" });
            if let Some(conn) = world_conn.as_ref() {
                if let Ok(guard) = conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::ResurrectResponse { guid, accepter });
                    }
                }
            }
        }
        if let Some(guid) = st.pending_spirit_healer.take() {
            info!("[gui_bridge] AcceptXPLoss() : resurrection par le gardien des ames 0x{guid:X} (CMSG_SPIRIT_HEALER_ACTIVATE)");
            if let Some(conn) = world_conn.as_ref() {
                if let Ok(guard) = conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::SpiritHealerActivate(guid));
                    }
                }
            }
        }
        if st.pending_repop {
            st.pending_repop = false;
            info!("[gui_bridge] Intention Lua RepopMe() reçue : libération de l'esprit (CMSG_REPOP_REQUEST)");
            if let Some(conn) = world_conn.as_ref() {
                if let Ok(guard) = conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::RepopRequest);
                    }
                }
            }
        }
        if st.pending_logout {
            st.pending_logout = false;
            info!("[gui_bridge] Intention Lua Logout() reçue : demande de déconnexion");
            if let Some(conn) = world_conn.as_ref() {
                if let Ok(guard) = conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        let _ = handle.commands_tx.send(quest3d_net::world::WorldCommand::LogoutRequest);
                    }
                }
            }
        }
    }
    for evenement in evenements_xp {
        if let Err(e) = engine.fire_event(evenement, &[]) {
            warn!("[gui_bridge] {evenement} en echec : {e}");
        }
    }
    // TSK-955 : `PLAYER_FLAGS_CHANGED("player")` (JcJ, heaume, cape).
    if drapeaux_changes {
        if let Err(e) = engine.fire_event("PLAYER_FLAGS_CHANGED", &["player"]) {
            warn!("[gui_bridge] PLAYER_FLAGS_CHANGED en echec : {e}");
        }
    }
}


#[cfg(test)]
mod tsk611_habillage_du_cadre_joueur {
    use super::*;

    /// Chemin declare par `PlayerFrame.xml`, sans extension — c'est exactement
    /// ce que la VM Lua pose dans le widget.
    const HABILLAGE: &str = r"Interface\TargetingFrame\UI-TargetingFrame";

    fn donnees() -> &'static str {
        quest3d_mpq::chemin_du_client_de_test()
    }

    /// Compte les pixels opaques, et parmi eux ceux qui ne sont pas sombres.
    fn mesurer(octets: &[u8]) -> (usize, usize) {
        let (rgba, _, _) = quest3d_formats::blp::decode_blp(octets).expect("decodage BLP");
        let opaques: Vec<&[u8; 4]> = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 16).collect();
        let clairs = opaques.iter().filter(|p| p[0].max(p[1]).max(p[2]) > 80).count();
        (opaques.len(), clairs)
    }

    fn archive(nom: &str) -> Option<quest3d_mpq::MpqArchive> {
        let chemin = Path::new(donnees()).join(nom);
        if !chemin.existe() {
            eprintln!("client WotLK absent de ce poste, test ignore");
            return None;
        }
        quest3d_mpq::MpqArchive::open(chemin).ok()
    }

    /// TSK-611 : a l'ecran, une plaque sombre unie tient lieu d'habillage alors
    /// que la sonde Lua montre le widget visible, opaque, au bon rectangle, avec
    /// son chemin de texture. Deux explications restaient ouvertes : le rendu
    /// abime la texture, ou la texture est deja ainsi.
    ///
    /// Temoin : la copie d'origine (`locale-enUS.MPQ`), decodee par la meme
    /// routine, sort bien le metal clair et l'anneau dore. Le decodeur n'est
    /// donc pas en cause.
    #[test]
    fn le_decodeur_rend_bien_l_habillage_d_origine() {
        let Some(arch) = archive("enUS/locale-enUS.MPQ") else { return };
        let octets = arch
            .read_file(&format!("{HABILLAGE}.blp"))
            .expect("lecture")
            .expect("l'habillage d'origine doit exister dans locale-enUS.MPQ");
        let (opaques, clairs) = mesurer(&octets);
        println!("[TSK-611] locale-enUS : {opaques} pixels opaques, {clairs} clairs");
        assert!(
            clairs > opaques / 10,
            "la copie d'origine doit sortir claire : {clairs} clairs sur {opaques} opaques"
        );
    }

    /// Ce que le client charge reellement n'est pas cette copie. `patch-O.mpq`
    /// — 564 Ko, 197 fichiers, tous des textures d'interface — reskinne l'UI en
    /// sombre et, comme tout patch, prime sur l'archive de locale. La plaque
    /// sombre vue en jeu est donc l'habillage de ce pack, fidelement rendu.
    ///
    /// Ce test fige la mesure : s'il echoue, c'est que la priorite des archives
    /// a change — ce qui est precisement la correction a envisager.
    #[test]
    fn l_habillage_servi_au_client_vient_du_reskin_sombre() {
        if !Path::new(donnees()).existe() {
            eprintln!("client WotLK absent de ce poste, test ignore");
            return;
        }
        let enus = format!("{}/enUS", donnees());
        let Some(mpq) = quest3d_mpq::MpqSet::open(donnees(), &[enus.as_str()]).ok().map(Arc::new) else {
            return;
        };
        let source = create_gui_file_source(Some(mpq));
        let octets = (source.0)(HABILLAGE).expect("la source doit trouver l'habillage");

        let (opaques, clairs) = mesurer(&octets);
        println!("[TSK-611] servi au client : {opaques} pixels opaques, {clairs} clairs");
        assert!(
            clairs < opaques / 50,
            "mesure du 21/09/2026 : la texture servie est quasi noire ({clairs} clairs sur \
             {opaques} opaques). Si elle ne l'est plus, la priorite des archives a change"
        );

        let depuis_patch = archive("patch-O.mpq")
            .and_then(|a| a.read_file(&format!("{HABILLAGE}.blp")).ok().flatten())
            .expect("patch-O.mpq doit fournir l'habillage");
        assert_eq!(
            octets.len(),
            depuis_patch.len(),
            "la texture servie doit etre celle de patch-O.mpq"
        );
    }
}

/// TSK-624 -- l'aiguillage d'opcode, et la case qui porte l'objet.
///
/// Ces deux decisions precedent tout envoi reseau : si elles se trompent, le
/// serveur recoit une commande bien formee sur le mauvais objet, ce qu'aucun
/// message d'erreur ne viendra signaler.
#[cfg(test)]
mod tsk624_aiguillage_dopcode {
    use super::*;
    use crate::net_entities::{ItemInfo, NameCache, PlayerStats};

    fn cache_avec(guid: u64, entry: u32, inventory_type: u32) -> NameCache {
        let mut cache = NameCache::default();
        cache.item_guid_to_entry.insert(guid, entry);
        cache.items.insert(
            entry,
            ItemInfo {
                name: "Objet".into(),
                quality: 2,
                class: 4,
                subclass: 1,
                inventory_type,
                display_id: 0,
                ..Default::default()
            },
        );
        cache
    }

    #[test]
    fn une_piece_dequipement_part_en_auto_equip() {
        // 1 = INVTYPE_HEAD.
        assert!(objet_se_porte(&cache_avec(0x42, 12640, 1), 0x42));
    }

    #[test]
    fn un_consommable_reste_en_use_item() {
        assert!(!objet_se_porte(&cache_avec(0x42, 1710, 0), 0x42));
    }

    #[test]
    fn un_objet_que_le_serveur_na_pas_decrit_reste_en_use_item() {
        // Le pari le plus sur : ne pas equiper ce qu'on ne connait pas.
        assert!(!objet_se_porte(&NameCache::default(), 0x42));
    }

    #[test]
    fn le_guid_se_retrouve_aussi_sur_ses_trente_deux_bits_de_poids_faible() {
        let cache = cache_avec(0x1234, 12640, 1);
        assert!(objet_se_porte(&cache, 0xFFFF_FFFF_0000_0000 | 0x1234));
    }

    #[test]
    fn la_case_du_sac_a_dos_vient_de_player_stats() {
        let mut stats = PlayerStats::default();
        stats.backpack_items[2] = Some(0xABC);
        assert_eq!(guid_de_la_case(&stats, &NameCache::default(), 0, 3), 0xABC);
    }

    #[test]
    fn la_case_dun_conteneur_vient_du_cache_par_le_guid_de_son_porteur() {
        let mut stats = PlayerStats::default();
        // Le sac 2 est porte par le conteneur d'identifiant 0x2002.
        stats.bag_items[1] = Some(0x2002);
        let mut cache = NameCache::default();
        cache.container_slots.insert(0x2002, vec![None, Some(0xDEF)]);
        assert_eq!(guid_de_la_case(&stats, &cache, 2, 2), 0xDEF);
    }

    /// TSK-591 : un objet de la barre se retrouve par son entree, au sac a dos, dans un sac ou equipe.
    #[test]
    fn tsk591_l_objet_de_la_barre_se_retrouve_dans_les_sacs() {
        let mut stats = PlayerStats::default();
        let mut cache = NameCache::default();
        assert_eq!(position_de_l_objet(&stats, &cache, 6948), None, "plus d'objet : rien a envoyer");
        // Pierre de foyer en case 5 du sac a dos : sac 255, case 22 + 5.
        stats.backpack_items[4] = Some(0x4000_0000_0000_00AE);
        cache.item_guid_to_entry.insert(0x4000_0000_0000_00AE & 0xFFFF_FFFF, 6948);
        assert_eq!(position_de_l_objet(&stats, &cache, 6948), Some((255, 27, 0x4000_0000_0000_00AE)));
        // Potion en case 3 du sac 2 (emplacement 20 du personnage), indice 2.
        stats.bag_items[1] = Some(0x2002);
        cache.container_slots.insert(0x2002, vec![None, None, Some(0x77)]);
        cache.item_guid_to_entry.insert(0x77, 118);
        assert_eq!(position_de_l_objet(&stats, &cache, 118), Some((20, 2, 0x77)));
        // Bijou porte (emplacement 12) : passe avant une copie dans les sacs.
        stats.equipped_items[12] = Some(0x88);
        cache.item_guid_to_entry.insert(0x88, 118);
        assert_eq!(position_de_l_objet(&stats, &cache, 118), Some((255, 12, 0x88)));
    }

    #[test]
    fn une_case_hors_bornes_ne_rend_aucun_objet() {
        let stats = PlayerStats::default();
        let cache = NameCache::default();
        assert_eq!(guid_de_la_case(&stats, &cache, 0, 17), 0);
        assert_eq!(guid_de_la_case(&stats, &cache, 5, 1), 0);
    }
}

#[cfg(test)]
mod tsk671_clavier {
    use super::*;
    use bevy::input::keyboard::{Key, KeyCode, KeyboardInput};
    use bevy::input::ButtonState;
    use quest3d_gui::{ClavierInterface, GuiFocusState, Rect};

    /// Monte la famille de discussion et place l'application prete a taper.
    fn app_de_discussion() -> App {
        let engine = LuaEngine::new().expect("moteur Lua");
        crate::gui_host::init_chat_lua(&engine, "wotlk-stock").expect("famille de discussion");
        let mut gui_state = GuiState::default();
        let screen = Rect { x: 0.0, y: 0.0, w: 1024.0, h: 768.0 };
        crate::gui_host::mount_ui_family_avec_geometrie(
            &engine,
            &mut gui_state,
            crate::gui_host::UiFamily::Chat,
            screen,
        )
        .expect("montage");

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<KeyboardInput>();
        app.insert_resource(gui_state);
        app.insert_resource(GuiFocusState::default());
        app.insert_resource(ClavierInterface::default());
        app.insert_resource(LuaRuntime(Arc::new(RwLock::new(engine))));
        app.add_systems(Update, clavier_lua_system);
        app
    }

    fn taper(app: &mut App, c: char) {
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyA,
            logical_key: Key::Character(c.to_string().into()),
            state: ButtonState::Pressed,
            text: Some(c.to_string().into()),
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    }

    fn touche(app: &mut App, key_code: KeyCode, logical_key: Key) {
        app.world_mut().write_message(KeyboardInput {
            key_code,
            logical_key,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    }

    fn lua<T: quest3d_lua::mlua::FromLuaMulti>(app: &App, code: &str) -> T {
        let runtime = app.world().resource::<LuaRuntime>();
        let engine = runtime.0.read().unwrap();
        engine.lua.load(code).eval().unwrap()
    }

    /// TSK-671 : `SetFocus` cote Lua atteint le focus de l'hote.
    ///
    /// `ChatEdit_ActivateChat` (`ChatFrame.lua:3382`) appelle `editBox:SetFocus()`,
    /// qui ne faisait que poser `__focus` sur la table : l'hote n'en savait rien
    /// et la frappe n'allait nulle part.
    #[test]
    fn le_focus_demande_en_lua_atteint_l_hote() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = app_de_discussion();
        assert_eq!(app.world().resource::<GuiFocusState>().focused, None);

        {
            let runtime = app.world().resource::<LuaRuntime>();
            let engine = runtime.0.read().unwrap();
            engine.lua.load("ChatEdit_ActivateChat(ChatFrame1EditBox)").exec().unwrap();
        }
        app.update();

        let focalise = app.world().resource::<GuiFocusState>().focused;
        let attendu = app
            .world()
            .resource::<GuiState>()
            .arena
            .by_name
            .get("ChatFrame1EditBox")
            .copied();
        assert_eq!(focalise, attendu, "le focus doit designer la boite de saisie");
        assert!(attendu.is_some(), "ChatFrame1EditBox doit exister dans l'arene");
    }

    /// TSK-671 : un message tape part vraiment par le FrameXML.
    ///
    /// Le test ne touche ni a `SendChatMessage` ni a `ChatEdit_SendText` : il
    /// tape des caracteres et presse Entree. Ce qui est verifie, c'est le
    /// chainage complet -- frappe physique, texte pose sur la table Lua,
    /// `OnEnterPressed` du FrameXML, file d'envoi reseau.
    #[test]
    fn un_message_tape_puis_entree_part_au_reseau() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = app_de_discussion();
        {
            let runtime = app.world().resource::<LuaRuntime>();
            let engine = runtime.0.read().unwrap();
            engine.lua.load("ChatEdit_ActivateChat(ChatFrame1EditBox)").exec().unwrap();
        }
        app.update();

        for c in "bonjour".chars() {
            taper(&mut app, c);
        }
        app.update();

        let saisi: String = lua(&app, "return ChatFrame1EditBox:GetText()");
        assert_eq!(saisi, "bonjour", "le texte doit vivre sur la table Lua");

        touche(&mut app, KeyCode::Enter, Key::Enter);
        app.update();

        let runtime = app.world().resource::<LuaRuntime>();
        let engine = runtime.0.read().unwrap();
        let envoyes = engine.state.read().pending_chat_messages.clone();
        assert_eq!(
            envoyes.len(),
            1,
            "un message doit etre en attente d'envoi, trouve {envoyes:?}"
        );
        assert_eq!(envoyes[0].0, "bonjour");
        drop(engine);

        // TSK-675 : une fois le message parti, la saisie rend la main. Sinon
        // toutes les touches restent retenues comme pendant une frappe.
        app.update();
        let focus = app.world().resource::<quest3d_gui::GuiFocusState>().focused;
        let lua_focus: bool = lua(&app, "return ChatFrame1EditBox:HasFocus() and true or false");
        assert!(!lua_focus, "la saisie cote Lua doit avoir rendu le focus");
        assert_eq!(focus, None, "le focus de l'hote doit etre rendu apres l'envoi");
    }

    /// TSK-675 : la file ne sert a rien si rien ne la traduit en paquet.
    #[test]
    fn un_message_du_chat_devient_une_commande_reseau() {
        use quest3d_net::world::WorldCommand;
        match commande_de_chat(".npc add temp 299", "SAY:", 7) {
            Some(WorldCommand::SendChatMessage { chat_type, target, text, .. }) => {
                assert_eq!(chat_type, quest3d_net::world::chat::CHAT_MSG_SAY as u32);
                assert_eq!(target, None);
                assert_eq!(text, ".npc add temp 299");
            }
            _ => panic!("attendu SendChatMessage"),
        }
        match commande_de_chat("salut", "WHISPER:Locki", 7) {
            Some(WorldCommand::SendChatMessage { target, .. }) => assert_eq!(target.as_deref(), Some("Locki")),
            _ => panic!("attendu SendChatMessage"),
        }
        assert!(commande_de_chat("salut", "WHISPER:", 7).is_none(), "un chuchotement sans destinataire");
        // TSK-1185 : `/afk` et `/dnd` partent (ils etaient refuses : le drapeau ne se posait jamais).
        for (genre, attendu) in [("AFK:", quest3d_net::world::chat::CHAT_MSG_AFK), ("DND:", quest3d_net::world::chat::CHAT_MSG_DND)] {
            match commande_de_chat("", genre, 7) {
                Some(WorldCommand::SendChatMessage { chat_type, target, .. }) => assert_eq!((chat_type, target), (attendu as u32, None)),
                _ => panic!("attendu SendChatMessage pour {genre}"),
            }
        }
    }

    /// TSK-779 / TSK-789 : `/follow` tape dans le chat du FrameXML atteint `FollowUnit`
    /// (`SlashCmdList["FOLLOW"]`), qui depose la cible a suivre pour l'hote (`suivi_d_unite`).
    /// TSK-721 : la saisie ouverte, `ChatEdit_OnInputLanguageChanged` passe (bouton « A ») et la
    /// langue parlee de la saisie est celle de la faction, au nom du client.
    #[test]
    fn tsk779_slash_follow_et_langue_de_la_saisie() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let mut app = app_de_discussion();
        {
            let runtime = app.world().resource::<LuaRuntime>();
            let engine = runtime.0.read().unwrap();
            {
                let mut st = engine.state.write();
                st.player = quest3d_lua::UnitData { guid: 1, name: "Moi".into(), race_id: 4, exists: true, ..Default::default() };
                st.target = Some(quest3d_lua::UnitData { guid: 0xF130_0000_0000_0042, name: "Loup".into(), exists: true, ..Default::default() });
                st.locale = "frFR".into();
            }
            engine.lua.load("ChatEdit_ActivateChat(ChatFrame1EditBox)").exec().unwrap();
            let (bouton, langue): (String, String) = engine
                .lua
                .load("ChatEdit_OnInputLanguageChanged(ChatFrame1EditBox) ChatEdit_ResetChatType(ChatFrame1EditBox) return ChatFrame1EditBoxLanguage:GetText(), tostring(GetDefaultLanguage())")
                .eval()
                .unwrap();
            assert_eq!(bouton, "A", "INPUT_ROMAN");
            assert_eq!(langue, "Commun");
        }
        app.update();
        for c in "/follow".chars() {
            taper(&mut app, c);
        }
        app.update();
        touche(&mut app, KeyCode::Enter, Key::Enter);
        app.update();
        let runtime = app.world().resource::<LuaRuntime>();
        let engine = runtime.0.read().unwrap();
        let demande = engine.state.read().suivi_demande.clone();
        assert_eq!(demande, Some((0xF130_0000_0000_0042, "Loup".into())), "/follow sans argument : la cible");
    }
}

#[cfg(test)]
mod tsk1434_attaque {
    use super::*;
    use quest3d_net::world::WorldCommand;

    /// Le bouton Attaque bascule l'auto-attaque : `ATTACKSWING`, puis `ATTACKSTOP` ; sans cible, rien.
    #[test]
    fn tsk1434_le_bouton_attaque_bascule_l_auto_attaque() {
        let mut auto = false;
        assert!(basculer_l_attaque(None, &mut auto).is_none());
        assert!(!auto);
        assert!(matches!(basculer_l_attaque(Some(0xF130_0000_0000_0001), &mut auto), Some(WorldCommand::AttackSwing(0xF130_0000_0000_0001))));
        assert!(auto);
        assert!(matches!(basculer_l_attaque(Some(0xF130_0000_0000_0001), &mut auto), Some(WorldCommand::AttackStop)));
        assert!(!auto);
    }
}
