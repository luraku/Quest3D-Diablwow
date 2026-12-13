//! TSK-1295 (lot 0b) : en mode Cata, l'interface de jeu 4.4 du client (lue en memoire dans son CASC, TSK-1280) remplace
//! les familles du FrameXML 3.3.5 (`montage_lua`), qui n'existent pas sans client WotLK. Montage a l'entree en jeu,
//! puis reexport de l'arene quand l'affichage change, comme l'avant-jeu 4.4 (`glue_lua`). Rien ici ne tourne en WotLK.

use bevy::prelude::*;
use quest3d_gui::GuiState;

/// Racines de l'interface de jeu 4.4 : presque tout vit sous `UIParent` ; `WorldFrame` porte les plaques de nom.
pub const RACINES_JEU_CATA: [&str; 2] = ["UIParent", "WorldFrame"];

/// Vrai une fois l'interface 4.4 montee dans le moteur du jeu.
#[derive(Resource, Default)]
pub struct HudCataMonte(pub bool);

pub fn cata_actif() -> bool {
    crate::mode_cata::actif()
}

/// TSK-1296 (run avec fenetre) : une fois l'interface 4.4 montee en jeu, l'arene ne contient qu'elle. Les
/// familles 3.3.5 (natives ou Lua, 47 points d'export) continuaient d'ajouter leurs cadres sans textures sous le
/// HUD 4.4 (cadre de discussion blanc, boutons « Entrer/Cacher », barres doublees). Leve par le montage, baisse a
/// la sortie du jeu ; l'avant-jeu n'est pas concerne.
pub static SEULE_L_INTERFACE_4_4: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Les racines qu'une fusion peut apporter dans l'arene : toutes, sauf en jeu une fois l'interface 4.4 montee.
pub fn fusion_admise(racines: &[&str]) -> bool {
    !SEULE_L_INTERFACE_4_4.load(std::sync::atomic::Ordering::Relaxed) || racines.iter().all(|r| RACINES_JEU_CATA.contains(r))
}

/// Monte l'interface de jeu 4.4 dans le moteur Lua du jeu et l'exporte dans l'arene.
pub fn monter_le_hud_cata_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut monte: ResMut<HudCataMonte>,
) {
    let (Some(runtime), Ok(window)) = (lua_runtime, windows.single()) else { return };
    let ecran = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let Ok(engine) = runtime.0.read() else { return };
    let (Some(dossier), Some(set)) = (crate::mode_cata::client_cata(), crate::world_source::open_world_mpq_set(true)) else {
        error!("[hud cata] client Cata (QUEST3D_CASC_CLIENT) introuvable : pas d'interface de jeu");
        return;
    };
    let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
    match crate::mode_cata::monter_l_interface(&engine, &dossier, &lire, false) {
        Ok(i) => {
            let erreurs: usize = i.bilans.iter().map(|(_, b)| b.erreurs.len()).sum();
            info!("[hud cata] interface de jeu 4.4 : {} addons sur {} du client, {erreurs} erreur(s)", i.bilans.len(), i.addons);
        }
        Err(e) => {
            error!("[hud cata] interface de jeu 4.4 : {e}");
            return;
        }
    }
    // Le client diffuse ces evenements une fois l'interface chargee. TSK-1301 : `UPDATE_CHAT_WINDOWS` pose la
    // couleur et la transparence des fenetres de discussion (sinon fond blanc opaque).
    for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD", "UPDATE_CHAT_WINDOWS", "UPDATE_FLOATING_CHAT_WINDOWS"] {
        if let Err(err) = engine.fire_event(e, &[]) {
            warn!("[hud cata] {e} : {err}");
        }
    }
    if let Err(err) = engine.lua.load(FIN_DU_CHARGEMENT).exec() {
        warn!("[hud cata] fin du chargement : {err}");
    }
    if let Err(err) = installer_le_barbier(&engine.lua) {
        warn!("[hud cata] barbier : {err}");
    }
    // Seule l'interface 4.4 : l'arene repart de zero (le HUD natif 3.3.5 n'est pas construit en Cata).
    gui_state.arena = Default::default();
    gui_state.rects.clear();
    gui_state.decoupes.clear();
    SEULE_L_INTERFACE_4_4.store(true, std::sync::atomic::Ordering::Relaxed);
    // TSK-1352 : regle du client 4.4 : un cadre sans ancre n'est pas dessine.
    quest3d_gui::layout::cacher_les_cadres_sans_ancre(true);
    let arene = arene_du_jeu(&engine.lua);
    crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, arene, &RACINES_JEU_CATA, ecran);
    monte.0 = true;
}

/// TSK-1301 : le client masque `UIParent` pendant l'ecran de chargement et le remontre a l'entree en jeu ; l'`OnShow`
/// de `MainMenuBar` y prend le micro-menu sous son decor (`UpdateMicroButtonsParent`). Seul cet `OnShow` est rejoue :
/// masquer puis remontrer `UIParent` declenchait l'`OnHide` de cadres jamais montres (Communautes, carte...).
/// TSK-1297 : on y rend aussi a `StaticPopupDialogs` les fenetres declarees avant `Blizzard_StaticPopup`.
/// Le journal de quetes est rattache a la carte (`WorldMapMixin:AttachQuestLog`, fin de l'`OnLoad` de la carte) ; si cet
/// `OnLoad` s'est arrete avant, le journal restait sans parent et chaque evenement de quete y echouait.
/// TSK-1299 : une tuile de la carte du monde n'a pas de taille (le client prend celle de l'image, 256 px) : la mise en
/// page la faisait nulle. shortcut: taille de tuile de la couche posee apres `RefreshDetailTiles` ; a remplacer par la
/// taille de l'image dans la mise en page si d'autres textures sans taille apparaissent.
/// TSK-1298 : les textures `UI-MicroButton-GuildCommunities-*` du bouton Guilde ne sont pas dans le client 4.4 (absentes
/// de la racine CASC) ; celles des `Socials` y sont et portent la meme icone.
pub const FIN_DU_CHARGEMENT: &str = "if MapCanvasDetailLayerMixin and not __QUEST3D_TUILES__ then __QUEST3D_TUILES__ = MapCanvasDetailLayerMixin.RefreshDetailTiles \
MapCanvasDetailLayerMixin.RefreshDetailTiles = function(self, ...) __QUEST3D_TUILES__(self, ...) local l = (C_Map.GetMapArtLayers(self.mapID) or {})[self.layerIndex] \
if l then for t in self.detailTilePool:EnumerateActive() do t:SetSize(l.tileWidth, l.tileHeight) end end end end \
if LoadMicroButtonTextures and not __QUEST3D_LMBT__ then __QUEST3D_LMBT__ = LoadMicroButtonTextures \
LoadMicroButtonTextures = function(self, nom, ...) if type(nom) == 'string' and nom:find('^GuildCommunities') then nom = 'Socials' end return __QUEST3D_LMBT__(self, nom, ...) end \
if GuildMicroButton and GuildMicroButton.UpdateTabard then pcall(GuildMicroButton.UpdateTabard, GuildMicroButton, true) end end \
for k, v in pairs(__QUEST3D_POPUPS_PRECOCES__ or {}) do if StaticPopupDialogs[k] == nil then StaticPopupDialogs[k] = v end end \
if WorldMapFrame and WorldMapFrame:GetAttribute('UIPanelLayout-defined') and not WorldMapFrame:GetAttribute('UIPanelLayout-maximizePoint') then WorldMapFrame:SetAttribute('UIPanelLayout-maximizePoint', 'TOP') end \
if QuestMapFrame and WorldMapFrame and WorldMapFrame.AttachQuestLog and not QuestMapFrame:GetParent() then pcall(WorldMapFrame.AttachQuestLog, WorldMapFrame) end \
local f = MainMenuBar and MainMenuBar:GetScript('OnShow') if f then f(MainMenuBar) end";

/// L'arene de l'interface de jeu 4.4. TSK-1301 : dans le client, un cadre sans point d'ancrage n'a pas de position
/// et n'est pas dessine ; l'interface 4.4 s'en sert (`PVPReadyDialog` n'est place que par
/// `StaticPopup_SetUpPosition` au moment de s'afficher). La mise en page commune le placerait en haut a gauche
/// (convention des enfants de defilement 3.3.5) : ici, un cadre direct de `UIParent` sans ancre est cache.
pub fn arene_du_jeu(lua: &quest3d_lua::mlua::Lua) -> quest3d_gui::widget::WidgetArena {
    use quest3d_gui::widget::WidgetKind;
    crate::gui_host::ELAGUER_LES_CACHES.with(|e| e.set(true));
    let mut arene = crate::gui_host::build_widget_arena_from_lua(lua, &RACINES_JEU_CATA);
    crate::gui_host::ELAGUER_LES_CACHES.with(|e| e.set(false));
    let racines: Vec<usize> = arene.roots.clone();
    for r in racines {
        for e in arene.nodes[r].children.clone() {
            let n = &mut arene.nodes[e];
            if n.anchors.is_empty() && matches!(n.kind, Some(WidgetKind::Frame | WidgetKind::Button)) {
                n.visible = false;
            }
        }
    }
    // TSK-1297 : la fiche 4.4 montre l'avatar dans `CharacterModelScene` (`<ModelScene>`, un cadre pour l'hote) ;
    // en `PlayerModel`, l'apercu du personnage (`model_widget`) s'y dessine comme dans la fiche 3.3.5.
    if let Some(&i) = arene.by_name.get("CharacterModelScene") {
        arene.nodes[i].kind = Some(WidgetKind::PlayerModel);
    }
    arene
}

/// Reexporte l'arene quand l'affichage a change (`Show`/`Hide`, generation) ou qu'un fondu court.
pub fn reexporter_le_hud_cata_system(
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    monte: Res<HudCataMonte>,
    mut derniere: Local<(i64, bool)>,
) {
    if !monte.0 {
        return;
    }
    let (Some(runtime), Ok(window)) = (lua_runtime, windows.single()) else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let generation = engine.lua.globals().get::<Option<i64>>(quest3d_lua::api::frame::GENERATION_AFFICHAGE).ok().flatten().unwrap_or(0);
    let fondu = crate::glue_lua::fondu_en_cours(&engine, true);
    let (avant, fondu_avant) = *derniere;
    *derniere = (generation, fondu);
    if generation == avant && !fondu && !fondu_avant {
        return;
    }
    let ecran = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let arene = arene_du_jeu(&engine.lua);
    crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, arene, &RACINES_JEU_CATA, ecran);
}

/// TSK-1301 : la touche des sacs (B) pilote en 3.3.5 le sac natif, absent en Cata ; ici elle suit le raccourci
/// `OPENALLBAGS` du client 4.4 (`ToggleAllBags`).
pub fn basculer_les_sacs_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    monte: Res<HudCataMonte>,
) {
    if !monte.0 || !crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::ToggleInventory) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    if let Err(e) = engine.lua.load("if ToggleAllBags then ToggleAllBags() end").exec() {
        warn!("[hud cata] sacs : {e}");
    }
}

/// TSK-1301 : la page de forme (`GetBonusBarOffset`) depend de la forme du joueur et de la table des formes, qui
/// arrivent separement ; la barre 4.4 ne change de page que sur `UPDATE_BONUS_ACTIONBAR`. Diffuse a chaque
/// changement de la page effective (guerrier en posture de combat a l'entree en jeu : page 7).
pub fn suivre_la_page_de_forme_system(lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>, monte: Res<HudCataMonte>, mut derniere: Local<Option<u32>>) {
    if !monte.0 {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let page = {
        let s = engine.state.read();
        s.barres_de_forme.get(&s.contexte_de_cout.forme).copied().unwrap_or(0)
    };
    if *derniere == Some(page) {
        return;
    }
    *derniere = Some(page);
    if let Err(e) = engine.fire_event("UPDATE_BONUS_ACTIONBAR", &[]) {
        warn!("[hud cata] UPDATE_BONUS_ACTIONBAR : {e}");
    }
}

/// TSK-1300 : monnaies Cata recues du serveur (identifiant -> quantite).
#[derive(Resource, Default)]
pub struct MonnaiesCata(pub std::collections::BTreeMap<u32, i32>);

/// Publie les monnaies vers l'interface 4.4 (`GetCurrencyListInfo`), noms et icones de `CurrencyTypes` du client.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn publier_les_monnaies_system(
    monnaies: Res<MonnaiesCata>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut table: Local<Option<std::collections::HashMap<u32, (String, u32, u32)>>>,
) {
    if !monnaies.is_changed() {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let table = table.get_or_insert_with(|| {
        crate::world_source::open_world_mpq_set(true)
            .map(|set| quest3d_donnees_cata::dbc_cata::monnaies_du_client(|t| set.read(&format!("DBFilesClient\\{t}.db2"))))
            .unwrap_or_default()
    });
    engine.state.write().currencies = monnaies
        .0
        .iter()
        .map(|(id, q)| {
            let (nom, icone, _) = table.get(id).cloned().unwrap_or_else(|| (format!("Monnaie {id}"), 0, 0));
            quest3d_lua::state::CurrencyData { name: nom, count: (*q).max(0) as u32, icon: if icone == 0 { String::new() } else { format!("fdid:{icone}") }, item_id: *id, ..Default::default() }
        })
        .collect();
    let _ = engine.fire_event("CURRENCY_DISPLAY_UPDATE", &[]);
}

/// A la sortie du jeu, l'interface sera remontee a la prochaine entree.
pub fn oublier_le_hud_cata_system(mut monte: ResMut<HudCataMonte>) {
    monte.0 = false;
    SEULE_L_INTERFACE_4_4.store(false, std::sync::atomic::Ordering::Relaxed);
    quest3d_gui::layout::cacher_les_cadres_sans_ancre(false);
}


/// TSK-1410 : `C_BarberShop` du barbier 4.4, sur deux fonctions de l'hote : l'apparence actuelle et le nombre de choix
/// de chaque type (`Enum.CharCustomizationType` 0 a 4 : peau, visage, coiffure, couleur, pilosite, l'ordre des octets
/// d'apparence), et l'application (ordre `Coiffer` de la session Cata, `CMSG_ALTER_APPEARANCE`). Ouverture, fermeture
/// et resultat passent par les evenements du barbier de l'hote (`BARBER_SHOP_OPEN`, `BARBER_SHOP_CLOSE`,
/// `BARBER_SHOP_SUCCESS`, rendu ici en `BARBER_SHOP_RESULT`). Le cout est celui du serveur (affiche 0).
fn installer_le_barbier(lua: &quest3d_lua::mlua::Lua) -> quest3d_lua::mlua::Result<()> {
    let actuelle = || *crate::char_composite::APPARENCE_MODERNE.lock().unwrap_or_else(|e| e.into_inner());
    lua.globals().set(
        "Quest3D_BarbierCata_Etat",
        lua.create_function(move |_, ()| {
            let (race, sexe, _, o) = actuelle().unwrap_or((1, 0, 1, [0; 5]));
            let n = quest3d_client_cata::nombres_de_choix(race.into(), sexe.into());
            Ok((o[0], o[1], o[2], o[3], o[4], n[0], n[1], n[2], n[3], n[4], sexe))
        })?,
    )?;
    lua.globals().set(
        "Quest3D_BarbierCata_Appliquer",
        lua.create_function(move |_, o: (u8, u8, u8, u8, u8)| {
            let Some((race, sexe, classe, _)) = actuelle() else { return Ok(false) };
            info!("[barbier] appliquer {o:?}");
            quest3d_client_cata::ordonner(quest3d_client_cata::OrdreCata::Coiffer { race: race.into(), sexe: sexe.into(), classe: classe.into(), octets: [o.0, o.1, o.2, o.3, o.4] });
            Ok(true)
        })?,
    )?;
    lua.load(BARBIER_CATA).set_name("quest3d_barbier_cata").exec()
}

const BARBIER_CATA: &str = r#"
C_BarberShop = C_BarberShop or {}
local choix
local function texte(nom, repli) local v = _G[nom] if type(v) == "string" and v ~= "" then return v end return repli end
-- Octets d'apparence : 0 peau, 1 visage, 2 coiffure, 3 couleur, 4 pilosite. Le type d'option vient de
-- `Enum.CharCustomizationType`, dont les valeurs different selon le socle : on passe par ses noms.
local E = Enum and Enum.CharCustomizationType or {}
local OCTET = {}
for nom, octet in pairs({ Skin = 0, Face = 1, Hair = 2, HairColor = 3, FacialHair = 4 }) do
  if E[nom] then OCTET[E[nom]] = octet end
end
-- Options personnalisees (tatouages, cornes...) : premiere `CustomOptionTattoo`, quatre jusqu'a `CustomOptionTattooColor`
-- (doc d'API 4.4). Le socle pose 0 et 3 : `BarberShop_UpdateCustomizationOptions` cachait alors visage, coiffure et couleur.
local CC = Constants and Constants.CharCustomizationConstants
if CC and E.CustomOptionTattoo and E.CustomOptionTattooColor then
  CC.CHAR_CUSTOMIZE_CUSTOM_DISPLAY_OPTION_FIRST = E.CustomOptionTattoo
  CC.CHAR_CUSTOMIZE_CUSTOM_DISPLAY_OPTION_LAST = E.CustomOptionTattooColor
  CC.NUM_CUSTOM_DISPLAY = E.CustomOptionTattooColor - E.CustomOptionTattoo + 1
end
local LIBELLES = { [0] = texte("SKIN_COLOR", "Peau"), [1] = texte("FACE", "Visage"), [2] = texte("HAIR", "Coiffure"), [3] = texte("HAIR_COLOR", "Couleur des cheveux"), [4] = texte("FACIAL_HAIR", "Pilosité") }
local function etat()
  local a0, a1, a2, a3, a4, n0, n1, n2, n3, n4, sexe = Quest3D_BarbierCata_Etat()
  return { [0] = a0, a1, a2, a3, a4 }, { [0] = n0, n1, n2, n3, n4 }, sexe
end
local function courant()
  local a, n = etat()
  if not choix then choix = { [0] = a[0], a[1], a[2], a[3], a[4] } end
  return a, n
end
function C_BarberShop.IsValidCustomizationType(t)
  local _, n = etat()
  local o = OCTET[t]
  return o ~= nil and (n[o] or 0) > 1
end
function C_BarberShop.GetCustomizationTypeInfo(t)
  local a, n = courant()
  local o = OCTET[t]
  if not o then return "", "", false end
  local libelle = LIBELLES[o]
  if (n[o] or 0) == 0 then return libelle, "", false end
  -- Troisieme valeur : le choix differe de l'apparence actuelle (l'interface active alors Accepter).
  return libelle, libelle .. " " .. tostring(choix[o] + 1), choix[o] ~= a[o]
end
function C_BarberShop.CycleCharCustomization(t, avant)
  local _, n = courant()
  local o = OCTET[t]
  local k = o and n[o] or 0
  if k <= 1 then return end
  choix[o] = (choix[o] + (avant and 1 or -1)) % k
  -- Le client rafraichit la fenetre (banniere, couleurs, boutons Accepter et Reinitialiser) apres un changement.
  if BarberShopFrame and BarberShop_Update then BarberShop_Update(BarberShopFrame) end
end
function C_BarberShop.HasAnyChanges()
  local a = courant()
  for t = 0, 4 do if choix[t] ~= a[t] then return true end end
  return false
end
function C_BarberShop.ResetCustomizationChoices() choix = nil courant() end
function C_BarberShop.ClearPreviewChoices() choix = nil end
function C_BarberShop.ApplyCustomizationChoices()
  courant()
  return Quest3D_BarbierCata_Appliquer(choix[0], choix[1], choix[2], choix[3], choix[4])
end
-- Se lever ; l'etat 3.3.5 du barbier se ferme aussitot, sans `BARBER_SHOP_CLOSE` au retour de la posture : la fenetre
-- se ferme ici comme le fait `UIParent` sur cet evenement.
function C_BarberShop.Cancel()
  choix = nil
  if CancelBarberShop then CancelBarberShop() end
  if BarberShopFrame then HideUIPanel(BarberShopFrame) end
end
function C_BarberShop.GetCurrentCost() return 0 end
function C_BarberShop.GetBarbersChoiceCost() return 0 end
function C_BarberShop.BarbersChoice() end
function C_BarberShop.HasAlteredForm() return false end
function C_BarberShop.IsViewingAlteredForm() return false end
function C_BarberShop.SetViewingAlteredForm() end
function C_BarberShop.IsViewingNativeSex() return true end
function C_BarberShop.IsViewingVisibleSex(s) local _, _, sexe = etat() return s == sexe end
function C_BarberShop.SetSelectedSex() end
function C_BarberShop.SetPortraitTexture() end
function C_BarberShop.GetCurrentCharacterData() return {} end
function C_BarberShop.GetAvailableCustomizations() return {} end
function C_BarberShop.GetCurrentCameraZoom() return 0 end
local relais = CreateFrame("Frame")
relais:RegisterEvent("BARBER_SHOP_OPEN")
relais:RegisterEvent("BARBER_SHOP_SUCCESS")
relais:SetScript("OnEvent", function(_, evenement)
  choix = nil
  if evenement == "BARBER_SHOP_SUCCESS" and BarberShopFrame and BarberShopFrame:GetScript("OnEvent") then
    BarberShopFrame:GetScript("OnEvent")(BarberShopFrame, "BARBER_SHOP_RESULT", true)
  end
end)
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1295 : l'interface de jeu 4.4, montee depuis le CASC puis exportee comme le fait l'hote, donne les cadres du
    /// HUD (joueur, barres d'action, minicarte, discussion) dans l'arene affichee.
    #[test]
    fn tsk1295_le_hud_4_4_s_exporte_dans_l_arene() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let arene = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, &RACINES_JEU_CATA);
        let present = |n: &str| arene.by_name.contains_key(n);
        let attendus = ["UIParent", "PlayerFrame", "TargetFrame", "MainMenuBar", "ActionButton1", "MinimapCluster", "ChatFrame1", "GameTooltip"];
        let manquants: Vec<&str> = attendus.iter().copied().filter(|n| !present(n)).collect();
        let montres: Vec<&str> = attendus.iter().copied().filter(|n| moteur.lua.load(format!("return {n} and {n}:IsShown() or false")).eval::<bool>().unwrap_or(false)).collect();
        println!("arene : {} widgets ; manquants {manquants:?} ; montres {montres:?}", arene.nodes.len());
        for n in &manquants {
            let p: String = moteur.lua.load(format!("local f = {n} if not f then return 'absent' end local p = f:GetParent() return 'parent=' .. tostring(p and p.GetName and p:GetName()) .. ' type=' .. tostring(f.GetObjectType and f:GetObjectType())")).eval().unwrap_or_default();
            println!("{n} : {p}");
        }
        assert!(manquants.is_empty(), "cadres absents de l'arene : {manquants:?}");
        assert!(arene.nodes.len() > 500, "{} widgets", arene.nodes.len());
    }

    /// TSK-1301 : le micro-menu (personnage, sorts, talents...) passe sous la barre principale, au-dessus de son decor.
    #[test]
    fn tsk1301_le_micro_menu_est_porte_par_la_barre() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            let _ = moteur.fire_event(e, &[]);
        }
        moteur.lua.load(FIN_DU_CHARGEMENT).exec().unwrap();
        let parent: String = moteur.lua.load("return CharacterMicroButton:GetParent():GetName()").eval().unwrap();
        assert_eq!(parent, "MainMenuBarArtFrame");
        let arene = arene_du_jeu(&moteur.lua);
        for n in ["CharacterMicroButton", "SpellbookMicroButton", "MainMenuMicroButton"] {
            let i = arene.by_name[n];
            assert!(arene.nodes[i].visible, "{n} visible");
            let p = arene.nodes[i].parent.map(|p| arene.nodes[p].name.clone());
            assert_eq!(p.as_deref(), Some("MainMenuBarArtFrame"), "{n} sous la barre");
        }
    }

    /// TSK-1301 : les fonctions C_* qu'appelle le gestionnaire de discussion 4.4 existent toutes.
    #[test]
    fn tsk1301_la_discussion_a_ses_fonctions() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        let noms = ["C_AddOns.DisableAllAddOns","C_AddOns.EnableAllAddOns","C_AddOns.GetScriptsDisallowedForBeta","C_AddOns.IsAddOnLoaded","C_ChatInfo.GetNumActiveChannels","C_ChatInfo.IsChatLineCensored","C_ChatInfo.ReportServerLag","C_Club.AddClubStreamChatChannel","C_Club.GetClubInfo","C_Club.GetInfoFromLastCommunityChatLine","C_Club.GetStreamInfo","C_Club.IsEnabled","C_Commentator.AddPlayerOverrideName","C_Commentator.AssignPlayersToTeamInCurrentInstance","C_Commentator.AssignPlayerToTeam","C_Commentator.IsSpectating","C_Commentator.ResetSettings","C_Container.GetContainerItemLink","C_Container.UseContainerItem","C_EquipmentSet.GetEquipmentSetID","C_EquipmentSet.UseEquipmentSet","C_FriendList.AddOrDelIgnore","C_FriendList.AddOrRemoveFriend","C_FriendList.DelIgnore","C_FriendList.RemoveFriend","C_FriendList.SendWho","C_GameRules.IsHardcoreActive","C_Glue.IsOnGlueScreen","C_GuildInfo.Demote","C_GuildInfo.Invite","C_GuildInfo.Leave","C_GuildInfo.Promote","C_GuildInfo.SetLeader","C_GuildInfo.SetMOTD","C_GuildInfo.Uninvite","C_Item.EquipItemByName","C_Item.GetItemInfo","C_Item.GetItemSpell","C_Item.IsEquippableItem","C_Item.IsEquippedItem","C_Item.UseItemByName","C_Macro.SetMacroExecuteLineCallback","C_PartyInfo.DoCountdown","C_PvP.TogglePVP","C_Spell.GetSpellSubtext","C_Texture.GetTitleIconTexture","C_VoiceChat.DeactivateChannel","C_VoiceChat.GetActiveChannelID","C_VoiceChat.GetActiveChannelType","C_VoiceChat.GetChannelForCommunityStream"];
        let manquants: Vec<&str> = noms.iter().copied().filter(|n| !moteur.lua.load(format!("return type({n}) == 'function'")).eval::<bool>().unwrap_or(false)).collect();
        assert!(manquants.is_empty(), "fonctions absentes : {manquants:?}");
    }

    /// TSK-1301 : les sacs 4.4 lisent le nombre de cases par `C_Container` (un nombre, pas le faux du bouchon) ;
    /// `ToggleAllBags` ouvre puis ferme le sac a dos.
    #[test]
    fn tsk1301_la_touche_des_sacs_ouvre_le_sac_a_dos() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let (genre, ouvert, ferme): (String, bool, bool) = moteur
            .lua
            .load("local g = type(C_Container.GetContainerNumSlots(1)) ToggleAllBags() local o = ContainerFrame1:IsShown() and ContainerFrame1:GetNumPoints() > 0 ToggleAllBags() return g, o, ContainerFrame1:IsShown()")
            .eval()
            .unwrap();
        // ouvert = affiche ET place (l'`OnShow` va jusqu'a `UpdateContainerFrameAnchors` sans erreur)
        assert_eq!((genre.as_str(), ouvert, ferme), ("number", true, false));
    }

    thread_local! {
        /// Echecs de scripts pendant les evenements d'entree en jeu de `moteur_4_4`.
        static ENTREE_EN_JEU: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// TSK-1296 : les evenements d'entree en jeu (VARIABLES_LOADED, PLAYER_LOGIN, PLAYER_ENTERING_WORLD) passent
    /// sans erreur de script (le journal en jeu en montrait sur les plaques, le JcJ, l'heure, la file d'attente...).
    #[test]
    fn tsk1296_l_entree_en_jeu_4_4_sans_erreur() {
        if moteur_4_4().is_none() {
            return;
        }
        let e: Vec<String> = ENTREE_EN_JEU.with(|v| v.borrow().iter().map(|m| m.lines().take(12).collect::<Vec<_>>().join(" / ").chars().take(1400).collect()).collect());
        assert!(e.is_empty(), "{e:#?}");
    }

    /// Le moteur du jeu avec l'interface 4.4 montee et les evenements d'entree en jeu diffuses (`None` sans client).
    fn moteur_4_4() -> Option<quest3d_lua::LuaEngine> {
        let d = quest3d_donnees_cata::client_cata_de_test()?;
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        let i = crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        if std::env::var("QUEST3D_SONDE_FENETRES").is_ok() {
            for (addon, b) in &i.bilans {
                for e in &b.erreurs {
                    println!("[montage] {addon} : {}", e.lines().next().unwrap_or("").chars().take(200).collect::<String>());
                }
            }
        }
        quest3d_lua::releve::commencer();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD", "UPDATE_CHAT_WINDOWS"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let entree = quest3d_lua::releve::terminer();
        ENTREE_EN_JEU.with(|v| *v.borrow_mut() = entree);
        // Ecran virtuel d'une fenetre 16/10 en jeu (1228,8 x 768), et non les 1024 x 768 du moteur nu.
        moteur.lua.load("UIParent:SetWidth(1228.8) UIParent:SetHeight(768)").exec().unwrap();
        moteur.lua.load(FIN_DU_CHARGEMENT).exec().unwrap();
        Some(moteur)
    }

    /// Ouvre une fenetre (ou diffuse un evenement) et rend les echecs de scripts, appel compris.
    fn echecs(moteur: &mut quest3d_lua::LuaEngine, code: &str) -> Vec<String> {
        let onload = |m: &quest3d_lua::LuaEngine| m.lua.load("return __framexml_onload_echecs and #__framexml_onload_echecs or 0").eval::<usize>().unwrap_or(0);
        let avant = onload(moteur);
        quest3d_lua::releve::commencer();
        let appel = moteur.lua.load(code).exec();
        let _ = moteur.update(0.05);
        let mut v = quest3d_lua::releve::terminer();
        // Les `OnLoad` des cadres XML charges par l'appel (addon a la demande) ne passent pas par le releve.
        for i in avant + 1..=onload(moteur) {
            let e = moteur.lua.load(format!("local e = __framexml_onload_echecs[{i}] return tostring(e.name) .. ' : ' .. e.err")).eval::<String>();
            v.push(format!("OnLoad {}", e.unwrap_or_default()));
        }
        if let Err(e) = appel {
            v.insert(0, format!("appel : {e}"));
        }
        let lignes = if std::env::var("QUEST3D_SONDE_DETAIL").is_ok() { 30 } else { 1 };
        v.into_iter().map(|m| m.lines().take(lignes).collect::<Vec<_>>().join(" / ").chars().take(220 * lignes).collect()).collect()
    }

    /// Fenetres et evenements de l'interface 4.4 releves dans le journal de l'utilisateur (2026-11-20) : chaque
    /// ouverture se fait sans erreur de script. `QUEST3D_SONDE_FENETRES=1` affiche tout sans echouer.
    const FENETRES: &[(&str, &str, &str)] = &[
        ("TSK-1297", "personnage", "ToggleCharacter('PaperDollFrame')"),
        ("TSK-1296", "stats de la fiche (hote)", "ToggleCharacter('PaperDollFrame') PaperDollFrame_UpdateStats() ToggleCharacter('PaperDollFrame')"),
        ("TSK-1297", "grimoire", "ToggleSpellBook(BOOKTYPE_SPELL)"),
        ("TSK-1297", "metiers", "SpellBookFrameTabButton2:Click()"),
        ("TSK-1297", "talents", "ToggleTalentFrame()"),
        ("TSK-1297", "quetes", "ToggleQuestLog()"),
        ("TSK-1297", "hauts faits", "ToggleAchievementFrame()"),
        ("TSK-1297", "evenements de quete", "for _, e in ipairs({'QUEST_LOG_UPDATE','QUEST_POI_UPDATE','ZONE_CHANGED_NEW_AREA','SKILL_LINES_CHANGED','GOSSIP_SHOW'}) do __QUEST3D_DIFFUSER__(e) end"),
        ("TSK-1296", "evenements d'unite", "for _, e in ipairs({{'UNIT_MAXHEALTH','player'},{'UNIT_AURA','player'},{'PLAYER_TARGET_CHANGED'},{'UNIT_SPELLCAST_START','player'},{'UPDATE_BONUS_ACTIONBAR'},{'ACTIONBAR_PAGE_CHANGED'}}) do __QUEST3D_DIFFUSER__(unpack(e)) end"),
        ("TSK-1298", "amis", "ToggleFriendsFrame(1) __QUEST3D_DIFFUSER__('IGNORELIST_UPDATE')"),
        ("TSK-1298", "ignores et qui", "ToggleFriendsFrame(1) FriendsFrameTab2:Click() FriendsFrameTab3:Click() __QUEST3D_DIFFUSER__('WHO_LIST_UPDATE')"),
        ("TSK-1298", "guilde et communautes", "ToggleGuildFrame() if CommunitiesFrame then CommunitiesFrame:Hide() end __QUEST3D_DIFFUSER__('GUILD_ROSTER_UPDATE')"),
        ("TSK-1298", "micro-bouton guilde", "GuildMicroButton:Click() UpdateMicroButtons() local t = GuildMicroButton:GetNormalTexture() t = t and t:GetTexture() if not tostring(t):find('Socials') then error('texture du bouton Guilde : ' .. tostring(t)) end"),
        ("TSK-1298", "echange et inspection", "__QUEST3D_DIFFUSER__('TRADE_SHOW') __QUEST3D_DIFFUSER__('TRADE_CLOSED') if InspectUnit then InspectUnit('player') end"),
        ("TSK-1299", "JcJ", "TogglePVPFrame() __QUEST3D_DIFFUSER__('PVPQUEUE_ANYWHERE_SHOW')"),
        ("TSK-1299", "recherche de donjon", "if ToggleLFDParentFrame then ToggleLFDParentFrame() elseif PVEFrame_ToggleFrame then PVEFrame_ToggleFrame() end"),
        ("TSK-1299", "journal des rencontres", "ToggleEncounterJournal()"),
        ("TSK-1299", "calendrier", "ToggleCalendar() if CalendarDayButton1PendingInviteTexture:IsShown() then error('invitation affichee sans invitation') end if CalendarMassInviteFrame_OnLoad then CalendarMassInviteFrame_OnLoad(CalendarMassInviteFrame) end"),
        ("TSK-1299", "recherche de groupe", "if PVEFrame_ShowFrame then PVEFrame_ShowFrame('LFGListPVEStub') elseif LFGListFrame then LFGListFrame:Show() end"),
        ("TSK-1297", "collections", "ToggleCollectionsJournal(1) for i = 2, 5 do if CollectionsJournal_SetTab then CollectionsJournal_SetTab(CollectionsJournal, i) end end"),
        ("TSK-1297", "resume des hauts faits", "ToggleAchievementFrame() if AchievementFrameSummary then AchievementFrameSummary:Show() end"),
        ("TSK-1299", "carte", "ToggleWorldMap()"),
        ("TSK-1299", "evenements d'instance", "__QUEST3D_DIFFUSER__('UPDATE_INSTANCE_INFO')"),
        ("TSK-1300", "retouche", "__QUEST3D_DIFFUSER__('BARBER_SHOP_OPEN') __QUEST3D_DIFFUSER__('BARBER_SHOP_CLOSE')"),
        ("TSK-1300", "transmogrification et chambre du vide", "__QUEST3D_DIFFUSER__('TRANSMOGRIFY_OPEN') __QUEST3D_DIFFUSER__('TRANSMOGRIFY_CLOSE') __QUEST3D_DIFFUSER__('VOID_STORAGE_OPEN') __QUEST3D_DIFFUSER__('VOID_STORAGE_CLOSE')"),
        ("TSK-1300", "monnaies", "ToggleCharacter('TokenFrame') __QUEST3D_DIFFUSER__('CURRENCY_DISPLAY_UPDATE')"),
        ("TSK-1284", "aide", "HelpMicroButton:Click()"),
        ("TSK-1284", "menu du jeu", "ToggleGameMenu()"),
        ("TSK-1284", "options", "ToggleGameMenu() SettingsPanel:Open() if not SettingsPanel:IsShown() then error('options fermees') end SettingsPanel:Close(true)"),
        ("TSK-1284", "raccourcis", "Settings.OpenToCategory(Settings.KEYBINDINGS_CATEGORY_ID) if not SettingsPanel:IsShown() then error('raccourcis fermes') end"),
    ];

    /// Diagnostic : `QUEST3D_ENUMS_CANDIDATS` (un `Enum.X` par ligne) -> ceux qui manquent, dans /tmp/enums_absents.txt.
    #[test]
    fn tsk1300_sonde_des_enums_absents() {
        let Ok(f) = std::env::var("QUEST3D_ENUMS_CANDIDATS") else { return };
        let Some(moteur) = moteur_4_4() else { return };
        let noms = std::fs::read_to_string(f).unwrap();
        let absents: Vec<&str> = noms.lines().filter(|n| moteur.lua.load(format!("return {n} == nil")).eval::<bool>().unwrap_or(true)).collect();
        std::fs::write("/tmp/enums_absents.txt", absents.join("\n")).unwrap();
        println!("{} enums absents", absents.len());
    }

    /// Diagnostic : parmi les noms de `QUEST3D_GLOBALES_CANDIDATES` (fichier, un par ligne), ceux qui restent nil.
    #[test]
    fn tsk1297_sonde_des_globales_absentes() {
        let Ok(f) = std::env::var("QUEST3D_GLOBALES_CANDIDATES") else { return };
        let Some(moteur) = moteur_4_4() else { return };
        let noms = std::fs::read_to_string(f).unwrap();
        let absents: Vec<&str> = noms.lines().filter(|n| moteur.lua.load(format!("return rawget(_G, '{n}') == nil")).eval::<bool>().unwrap_or(false)).collect();
        std::fs::write("/tmp/globales_absentes.txt", absents.join("\n")).unwrap();
        println!("{} absentes", absents.len());
    }

    /// TSK-1296 : incantation et aura en cours, comme les donne l'hote ; la barre d'incantation et le cadre des buffs 4.4
    /// les lisent dans l'ordre de l'API 4.4 (sans `nameSubtext` ni `rank`), sans erreur et avec les bonnes valeurs.
    #[test]
    fn tsk1296_incantation_et_auras_dans_l_ordre_4_4() {
        use quest3d_lua::state::{AuraLua, CastingInfo};
        let Some(mut moteur) = moteur_4_4() else { return };
        {
            let mut s = moteur.state.write();
            s.player.casting = Some(CastingInfo { name: "Frappe heroique".into(), name_subtext: "Rang 3".into(), text: "Frappe heroique".into(), texture: "Interface\\Icons\\Ability_Rogue_Ambush".into(), start_time: 1000.0, end_time: 2500.0, cast_id: 4, ..Default::default() });
            s.player.auras.push(AuraLua { spell_id: 6673, nom: "Cri de guerre".into(), rang: "Rang 1".into(), icone: "Interface\\Icons\\Ability_Warrior_BattleShout".into(), empilement: 1, duree: 120.0, expiration: 500.0, lanceur: Some("player".into()), ..Default::default() });
        }
        let (debut, fin, duree, sort): (f64, f64, f64, u32) = moteur.lua.load("local _, _, _, d, f = UnitCastingInfo('player') local _, _, _, _, du, _, _, _, _, so = UnitBuff('player', 1) return d, f, du, so").eval().unwrap();
        assert_eq!((debut, fin, duree, sort), (1000.0, 2500.0, 120.0, 6673), "ordre 4.4 des retours");
        let e = echecs(&mut moteur, "");
        quest3d_lua::releve::commencer();
        let _ = moteur.fire_event("UNIT_SPELLCAST_START", &["player"]);
        let _ = moteur.fire_event("UNIT_AURA", &["player"]);
        let e: Vec<String> = e.into_iter().chain(quest3d_lua::releve::terminer()).collect();
        assert!(e.is_empty(), "{e:#?}");
    }

    /// Diagnostic : `QUEST3D_EXTRAIRE=<chemin du client>;<fichier de sortie>` copie un fichier du client 4.4.
    #[test]
    fn extraire_un_fichier_du_client() {
        let Ok(v) = std::env::var("QUEST3D_EXTRAIRE") else { return };
        let (chemin, sortie) = v.split_once(';').unwrap();
        let d = quest3d_donnees_cata::client_cata_de_test().unwrap();
        let set = quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap();
        std::fs::write(sortie, set.read(chemin).expect("absent")).unwrap();
    }

    const EN_COURS: &[&str] = &[];

    /// TSK-1291 : dans l'avant-jeu 4.4, ce qu'appelle l'hote apres une creation existe et marche : retour de la
    /// creation a la liste (`GlueParent_SetScreen`), boite de refus (`GlueDialog_Show`).
    #[test]
    fn tsk1291_apres_creation_retour_a_la_liste_4_4() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, true).unwrap();
        let (creation, liste, boite): (bool, bool, bool) = moteur
            .lua
            .load("GlueParent_SetScreen('charcreate') local c = CharacterCreateFrame:IsShown() GlueParent_SetScreen('charselect') GlueDialog_Show('OKAY', 'refus') return c, CharacterSelect:IsShown(), GlueDialog:IsShown()")
            .eval()
            .unwrap();
        assert_eq!((creation, liste, boite), (true, true, true));
    }

    /// TSK-1297 : le grimoire 4.4 montre les sorts que l'hote a ranges (nom et icone `fdid:` du client 4.4). Les boutons
    /// impairs portent les emplacements 1 a 6 (colonne de gauche) : le 2e sort est sur le bouton 3.
    #[test]
    fn tsk1297_le_grimoire_4_4_montre_les_sorts() {
        use quest3d_lua::state::{OngletGrimoire, SortDuGrimoire};
        let Some(mut moteur) = moteur_4_4() else { return };
        {
            let mut s = moteur.state.write();
            s.grimoire = vec![OngletGrimoire { nom: "General".into(), icone: "Interface\\Icons\\INV_Misc_Book_09".into(), sorts: vec![6603, 78] }];
            s.grimoire_sorts.insert(6603, SortDuGrimoire { nom: "Attaque".into(), icone: "fdid:135641".into(), ..Default::default() });
            s.grimoire_sorts.insert(78, SortDuGrimoire { nom: "Frappe heroique".into(), icone: "fdid:132282".into(), ..Default::default() });
        }
        let e = echecs(&mut moteur, "ToggleSpellBook(BOOKTYPE_SPELL)");
        let _ = moteur.fire_event("SPELLS_CHANGED", &[]);
        assert!(e.is_empty(), "{e:#?}");
        let (nom1, nom2, icone): (String, String, String) = moteur
            .lua
            .load("return tostring(SpellButton1SpellName:GetText()), tostring(SpellButton3SpellName:GetText()), tostring(SpellButton1IconTexture:GetTexture())")
            .eval()
            .unwrap();
        assert_eq!((nom1.as_str(), nom2.as_str(), icone.as_str()), ("Attaque", "Frappe heroique", "fdid:135641"));
    }

    /// TSK-1300 : la Justice (395) recue du serveur s'affiche dans l'onglet Monnaies 4.4, nom, quantite et icone.
    #[test]
    fn tsk1300_une_monnaie_s_affiche_dans_l_onglet_4_4() {
        use quest3d_lua::state::CurrencyData;
        let Some(mut moteur) = moteur_4_4() else { return };
        moteur.state.write().currencies = vec![CurrencyData { name: "Points de justice".into(), count: 220, icon: "fdid:463446".into(), item_id: 395, ..Default::default() }];
        let e = echecs(&mut moteur, "ToggleCharacter('TokenFrame') TokenFrame_Update()");
        assert!(e.is_empty(), "{e:#?}");
        let (nom, quantite, icone): (String, String, String) = moteur
            .lua
            .load("local b = TokenFrameContainer.buttons[1] return b.name:GetText(), b.count:GetText(), tostring(b.icon:GetTexture())")
            .eval()
            .unwrap();
        assert_eq!((nom.as_str(), quantite.as_str(), icone.as_str()), ("Points de justice", "220", "fdid:463446"));
    }

    /// TSK-1298 : un ami en ligne et un resultat « Qui » de l'hote s'affichent dans la fenetre des amis 4.4.
    #[test]
    fn tsk1298_amis_et_qui_dans_la_fenetre_4_4() {
        use quest3d_lua::state::{AmiLua, JoueurQuiLua};
        let Some(mut moteur) = moteur_4_4() else { return };
        {
            let mut s = moteur.state.write();
            s.amis.push(AmiLua { guid: 5, nom: "Questdeux".into(), niveau: 12, classe: "Guerrier".into(), zone: "Hurlevent".into(), en_ligne: true, ..Default::default() });
            s.qui.push(JoueurQuiLua { nom: "Questdemo".into(), niveau: 20, classe: "Demoniste".into(), zone: "Hurlevent".into(), jeton_classe: "WARLOCK".into(), ..Default::default() });
            s.qui_total = 1;
        }
        let e = echecs(&mut moteur, "ToggleFriendsFrame(1) FriendsList_Update(true)");
        assert!(e.is_empty(), "{e:#?}");
        let (nom, connecte, en_ligne, qui): (String, bool, u32, String) = moteur
            .lua
            .load("local i = C_FriendList.GetFriendInfoByIndex(1) return i.name, i.connected, C_FriendList.GetNumOnlineFriends(), C_FriendList.GetWhoInfo(1).fullName")
            .eval()
            .unwrap();
        assert_eq!((nom.as_str(), connecte, en_ligne, qui.as_str()), ("Questdeux", true, 1, "Questdemo"));
        let e = echecs(&mut moteur, "FriendsFrameTab2:Click() WhoList_Update()");
        assert!(e.is_empty(), "{e:#?}");
        let affiche: bool = moteur.lua.load("for i = 1, 20 do local b = _G['WhoFrameButton' .. i .. 'Name'] if b and b:GetText() == 'Questdemo' then return true end end return false").eval().unwrap();
        assert!(affiche, "Questdemo absent de la liste Qui");
    }

    /// TSK-1299 : la carte du monde 4.4 lit les tables du client. Le joueur aux Canaux est sur la carte de Hurlevent,
    /// a sa position ; la carte ouverte y affiche ses tuiles d'art (`fdid:`).
    #[test]
    fn tsk1299_la_carte_du_monde_montre_hurlevent() {
        let Some(mut moteur) = moteur_4_4() else { return };
        {
            let mut s = moteur.state.write();
            s.position_joueur_monde = Some((-8841.7, 652.7));
            s.map_id_joueur = 0;
        }
        let (carte, nom, x, y): (u32, String, f32, f32) = moteur
            .lua
            .load("local m = C_Map.GetBestMapForUnit('player') local p = C_Map.GetPlayerMapPosition(m, 'player') return m, C_Map.GetMapInfo(m).name, p:GetXY()")
            .eval()
            .unwrap();
        println!("carte {carte} {nom} a ({x:.2}, {y:.2})");
        assert_eq!(carte, 1453);
        assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
        let e = echecs(&mut moteur, "ToggleWorldMap() WorldMapFrame:SetMapID(1453)");
        assert!(e.is_empty(), "{e:#?}");
        let tuiles: Vec<u32> = moteur.lua.load("return C_Map.GetMapArtLayerTextures(1453, 1)").eval().unwrap();
        assert!(tuiles.len() >= 12, "tuiles de Hurlevent : {tuiles:?}");
        // Les tuiles sont posees sur des textures de la carte ouverte, sous la forme que le rendu lit.
        let arene = arene_du_jeu(&moteur.lua);
        let posees: Vec<&String> = arene.nodes.iter().filter_map(|n| n.texture_file.as_ref()).filter(|t| tuiles.iter().any(|f| **t == format!("fdid:{f}"))).collect();
        println!("{} tuiles, {} posees", tuiles.len(), posees.len());
        assert!(!posees.is_empty(), "aucune tuile de Hurlevent sur la carte ouverte");
        let rects = quest3d_gui::layout::solve_layout(&arene, quest3d_gui::widget::Rect { x: 0.0, y: 0.0, w: 1228.8, h: 768.0 });
        let dans_l_ecran = arene.nodes.iter().enumerate().filter(|(_, n)| n.texture_file.as_ref().is_some_and(|t| tuiles.iter().any(|f| *t == format!("fdid:{f}")))).filter_map(|(i, n)| rects.get(&i).map(|r| (n.visible, *r))).collect::<Vec<_>>();
        println!("tuiles placees : {dans_l_ecran:?}");
        assert!(dans_l_ecran.iter().all(|(_, r)| r.w > 100.0 && r.h > 100.0), "tuiles de taille nulle");
        let canvas = arene.by_name.get("WorldMapFrame").and_then(|i| rects.get(i));
        println!("carte : {canvas:?}");
    }

    #[test]
    fn tsk1297_les_fenetres_4_4_s_ouvrent_sans_erreur() {
        let Some(mut moteur) = moteur_4_4() else { return };
        let mut total = Vec::new();
        for (ticket, nom, code) in FENETRES {
            let code = code.replace("__QUEST3D_DIFFUSER__(", "__Q3D_EV__(");
            moteur.lua.load("__Q3D_EV__ = function(e, ...) __Q3D_FILE__ = __Q3D_FILE__ or {} table.insert(__Q3D_FILE__, {e, ...}) end").exec().unwrap();
            // Chaque fenetre part d'un ecran sans panneau ouvert, comme un joueur qui ouvre une fenetre a la fois.
            let _ = moteur.lua.load("if CloseAllWindows then CloseAllWindows() end").exec();
            let mut e = echecs(&mut moteur, &code);
            let file: Vec<String> = moteur
                .lua
                .load("local t = __Q3D_FILE__ or {} __Q3D_FILE__ = nil local r = {} for i, v in ipairs(t) do local a = {} for j = 1, #v do a[j] = tostring(v[j]) end r[i] = table.concat(a, '\\t') end return r")
                .eval()
                .unwrap_or_default();
            for ligne in file {
                quest3d_lua::releve::commencer();
                let mut parts = ligne.split('\t');
                let ev = parts.next().unwrap_or_default().to_string();
                let a: Vec<&str> = parts.collect();
                let _ = moteur.fire_event(&ev, &a);
                e.extend(quest3d_lua::releve::terminer().into_iter().map(|m| m.lines().next().unwrap_or("").chars().take(220).collect::<String>()));
            }
            e.dedup();
            println!("[{ticket}] {nom} : {} echec(s)", e.len());
            for m in &e {
                println!("    {m}");
            }
            total.extend(e.into_iter().map(|m| format!("[{ticket}] {nom} : {m}")));
        }
        // En cours de correction, signales sans faire echouer : carte du monde et journal des rencontres (TSK-1299).
        let total: Vec<String> = total.into_iter().filter(|m| !EN_COURS.iter().any(|e| m.contains(e))).collect();
        if std::env::var("QUEST3D_SONDE_FENETRES").is_err() {
            assert!(total.is_empty(), "{} echec(s) :\n{}", total.len(), total.join("\n"));
        }
    }

    /// TSK-1297 : la scene du personnage de la fiche 4.4 est exportee comme un modele de joueur (apercu de l'avatar).
    #[test]
    fn tsk1297_la_scene_du_personnage_est_un_modele() {
        let Some(moteur) = moteur_4_4() else { return };
        moteur.lua.load("ToggleCharacter('PaperDollFrame')").exec().unwrap();
        let arene = arene_du_jeu(&moteur.lua);
        let i = arene.by_name["CharacterModelScene"];
        assert_eq!(arene.nodes[i].kind, Some(quest3d_gui::widget::WidgetKind::PlayerModel));
        assert!(arene.is_visible(i), "scene visible fiche ouverte");
    }

    /// TSK-1303 : l'export du HUD 4.4 ne descend pas sous un cadre cache. La fenetre du personnage, fermee, est dans
    /// l'arene sans ses enfants ; les cadres affiches restent ; l'export est bien plus leger que sans elagage.
    #[test]
    fn tsk1303_l_export_du_hud_saute_les_sous_arbres_caches() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let t = std::time::Instant::now();
        let complet = crate::gui_host::build_widget_arena_from_lua(&moteur.lua, &RACINES_JEU_CATA);
        let t_complet = t.elapsed();
        let t = std::time::Instant::now();
        let elague = arene_du_jeu(&moteur.lua);
        let t_elague = t.elapsed();
        println!("export complet : {} widgets en {t_complet:?} ; elague : {} widgets en {t_elague:?}", complet.nodes.len(), elague.nodes.len());
        let i = elague.by_name["CharacterFrame"];
        assert!(!elague.nodes[i].visible && elague.nodes[i].children.is_empty(), "fenetre du personnage fermee : sans enfants");
        assert!(!complet.nodes[complet.by_name["CharacterFrame"]].children.is_empty());
        // Ce qui est dessine ne change pas : memes noeuds visibles (le cache des cadres sans ancre est applique
        // aux deux, comme dans `arene_du_jeu`).
        let mut complet = complet;
        for r in complet.roots.clone() {
            for e in complet.nodes[r].children.clone() {
                let n = &mut complet.nodes[e];
                if n.anchors.is_empty() && matches!(n.kind, Some(quest3d_gui::widget::WidgetKind::Frame | quest3d_gui::widget::WidgetKind::Button)) {
                    n.visible = false;
                }
            }
        }
        let visibles = |a: &quest3d_gui::widget::WidgetArena| {
            let mut v: Vec<String> = a.nodes.iter().filter(|n| n.visible).map(|n| n.name.clone()).collect();
            v.sort();
            v
        };
        assert_eq!(visibles(&elague), visibles(&complet), "l'elagage change ce qui est dessine");
        for n in ["PlayerFrame", "MainMenuBar", "MinimapCluster", "ChatFrame1"] {
            assert!(elague.nodes[elague.by_name[n]].visible, "{n} affiche");
        }
        assert!(elague.nodes.len() * 2 < complet.nodes.len(), "l'elagage doit au moins diviser l'arene par deux");
        assert!(!crate::gui_host::ELAGUER_LES_CACHES.with(|e| e.get()), "le drapeau retombe apres l'export");
    }

    /// TSK-1296 (lot 1) : l'interface 4.4 reelle lit l'etat du jeu par l'API de l'hote. Vie du joueur dans son cadre,
    /// cible affichee avec son nom, sort sur la barre et clic sur le bouton qui demande l'action.
    #[test]
    fn tsk1296_le_hud_4_4_suit_l_etat_du_jeu() {
        use quest3d_lua::state::{ActionSlotData, UnitData};
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        {
            let mut s = moteur.state.write();
            s.player = UnitData { guid: 7, name: "Questqa".into(), exists: true, level: 12, health: 150, max_health: 200, power: 30, max_power: 100, power_type: 1, class_id: 1, race_id: 1, ..Default::default() };
            s.action_slots.insert(1, ActionSlotData { slot: 1, action_type: "spell".into(), id: 78, name: "Frappe heroique".into(), texture: r"Interface\Icons\Ability_Rogue_Ambush".into(), is_usable: true, is_in_range: true, ..Default::default() });
        }
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let lua = &moteur.lua;
        let sonde = |code: &str| -> String { lua.load(code).eval::<Option<String>>().map(|v| v.unwrap_or_else(|| "nil".into())).unwrap_or_else(|e| format!("ERREUR {}", e.to_string().lines().next().unwrap_or(""))) };
        let vie = sonde("local b = PlayerFrameHealthBar or (PlayerFrame and PlayerFrame.healthbar) ; if not b then return 'absente' end ; local _, max = b:GetMinMaxValues() ; return tostring(b:GetValue()) .. '/' .. tostring(max)");
        let nom = sonde("return PlayerName and PlayerName:GetText()");
        // La cible : etat, puis PLAYER_TARGET_CHANGED comme l'hote.
        moteur.state.write().target = Some(UnitData { guid: 9, name: "Kobold".into(), exists: true, level: 3, health: 40, max_health: 80, can_attack: true, ..Default::default() });
        let _ = moteur.fire_event("PLAYER_TARGET_CHANGED", &[]);
        let cible = sonde("return tostring(TargetFrame and TargetFrame:IsShown()) .. ' ' .. tostring(TargetFrameTextureFrameName and TargetFrameTextureFrameName:GetText() or (TargetFrame and TargetFrame.name and TargetFrame.name:GetText()))");
        let icone = sonde("local i = ActionButton1Icon or (ActionButton1 and ActionButton1.icon) ; return i and tostring(i:GetTexture())");
        let clic = sonde("ActionButton1:Click('LeftButton') return 'ok'");
        let demande = moteur.state.read().pending_actions.clone();
        println!("vie {vie} ; nom {nom} ; cible {cible} ; icone {icone} ; clic {clic} ; actions demandees {demande:?}");
        assert_eq!(vie, "150/200", "barre de vie du joueur");
        assert_eq!(nom, "Questqa");
        assert!(cible.starts_with("true Kobold"), "cadre de cible : {cible}");
        assert!(icone.to_ascii_lowercase().contains("ambush"), "icone de l'action : {icone}");
        assert_eq!(demande, vec![1], "le clic demande l'action 1");
    }
    /// TSK-1297 (lot 2) : fenetres de progression de l'interface 4.4 reelle. Detail de quete affiche et accepte,
    /// marchand affiche et achat demande, depuis l'etat et les evenements que l'hote envoie.
    #[test]
    fn tsk1297_les_fenetres_de_progression_4_4() {
        use quest3d_lua::state::{ArticleDeMarchand, DialogueLua, EtapeDialogue, IntentionDialogue, IntentionMarchand, UnitData};
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        moteur.state.write().player = UnitData { guid: 7, name: "Questqa".into(), exists: true, level: 12, health: 150, max_health: 200, ..Default::default() };
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let lua = &moteur.lua;
        let sonde = |code: &str| -> String { lua.load(code).eval::<Option<String>>().map(|v| v.unwrap_or_else(|| "nil".into())).unwrap_or_else(|e| format!("ERREUR {}", e.to_string().lines().next().unwrap_or(""))) };
        // Detail de quete.
        {
            let mut s = moteur.state.write();
            s.target = Some(UnitData { guid: 9, name: "Marshal McBride".into(), exists: true, level: 10, ..Default::default() });
            s.dialogue = DialogueLua { etape: EtapeDialogue::Detail, titre: "Kobold Camp Cleanup".into(), texte: "Tuez des kobolds.".into(), objectifs: "Tuer 10 kobolds".into(), xp: 250, quete: 7, ..Default::default() };
        }
        let _ = moteur.fire_event("QUEST_DETAIL", &[]);
        let quete = sonde("return tostring(QuestFrame and QuestFrame:IsShown()) .. ' ' .. tostring(QuestInfoTitleHeader and QuestInfoTitleHeader:GetText())");
        let accepter = sonde("QuestFrameAcceptButton:Click('LeftButton') return 'ok'");
        let dialogue = moteur.state.read().intentions_dialogue.clone();
        // Marchand.
        {
            let mut s = moteur.state.write();
            s.marchand_ouvert = true;
            s.marchand = vec![ArticleDeMarchand { emplacement: 1, entree: 159, nom: "Eau rafraichissante".into(), icone: r"Interface\Icons\INV_Drink_07".into(), prix: 25, lot: 5, disponible: -1, cout_etendu: false }];
            s.money = 1000;
        }
        let _ = moteur.fire_event("MERCHANT_SHOW", &[]);
        let marchand = sonde("return tostring(MerchantFrame and MerchantFrame:IsShown()) .. ' ' .. tostring(MerchantItem1Name and MerchantItem1Name:GetText())");
        let achat = sonde("MerchantItem1ItemButton:Click('RightButton') return 'ok'");
        let intentions = moteur.state.read().intentions_marchand.clone();
        println!("quete {quete} ; accepter {accepter} ; dialogue {dialogue:?} ; marchand {marchand} ; achat {achat} ; marchand {intentions:?}");
        assert!(quete.starts_with("true Kobold Camp Cleanup"), "fenetre de quete : {quete}");
        assert!(dialogue.contains(&IntentionDialogue::Accepter), "accepter la quete : {dialogue:?}");
        assert!(marchand.starts_with("true Eau rafraichissante"), "fenetre du marchand : {marchand}");
        assert!(intentions.iter().any(|i| matches!(i, IntentionMarchand::Acheter { index: 1, .. })), "achat : {intentions:?}");
    }
    /// TSK-1298 (lot 3) : fenetres sociales et d'economie de l'interface 4.4 reelle : courrier, banque, groupe et
    /// echange, ouverts par les evenements de l'hote ; accepter l'echange est demande.
    #[test]
    fn tsk1298_les_fenetres_sociales_4_4() {
        use quest3d_lua::state::{LettreLua, UnitData};
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        moteur.state.write().player = UnitData { guid: 7, name: "Questqa".into(), exists: true, level: 12, health: 150, max_health: 200, ..Default::default() };
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let lua = &moteur.lua;
        let sonde = |code: &str| -> String { lua.load(code).eval::<Option<String>>().map(|v| v.unwrap_or_else(|| "nil".into())).unwrap_or_else(|e| format!("ERREUR {}", e.to_string().lines().next().unwrap_or(""))) };
        {
            let mut s = moteur.state.write();
            s.courrier_ouvert = true;
            s.courriers = vec![LettreLua { id: 9, expediteur: "Bob".into(), sujet: "Salut".into(), corps: "Bonjour".into(), argent: 500, jours: 3.0, ..Default::default() }];
        }
        let _ = moteur.fire_event("MAIL_SHOW", &[]);
        let _ = moteur.fire_event("MAIL_INBOX_UPDATE", &[]);
        let courrier = sonde("return tostring(MailFrame and MailFrame:IsShown()) .. ' ' .. tostring(MailItem1Subject and MailItem1Subject:GetText())");
        let _ = moteur.fire_event("MAIL_CLOSED", &[]);
        moteur.state.write().banque_ouverte = true;
        let _ = moteur.fire_event("BANKFRAME_OPENED", &[]);
        let banque = sonde("return tostring(BankFrame and BankFrame:IsShown())");
        let _ = moteur.fire_event("BANKFRAME_CLOSED", &[]);
        {
            let mut s = moteur.state.write();
            s.groupe = vec![UnitData { guid: 8, name: "Bob".into(), exists: true, level: 10, health: 90, max_health: 100, class_id: 2, ..Default::default() }];
            s.groupe_en_ligne = vec![true];
            s.groupe_roles = vec![0];
            s.chef_du_groupe = 7;
        }
        let _ = moteur.fire_event("GROUP_ROSTER_UPDATE", &[]);
        let _ = moteur.fire_event("PARTY_MEMBERS_CHANGED", &[]);
        let groupe = sonde("local f = PartyMemberFrame1 return tostring(f and f:IsShown()) .. ' ' .. tostring(PartyMemberFrame1Name and PartyMemberFrame1Name:GetText())");
        {
            let mut s = moteur.state.write();
            s.trade.is_open = true;
            s.trade.partner_guid = Some(8);
            s.trade.partner_name = "Bob".into();
        }
        let _ = moteur.fire_event("TRADE_SHOW", &[]);
        let echange = sonde("return tostring(TradeFrame and TradeFrame:IsShown())");
        let accepter = sonde("TradeFrameTradeButton:Click('LeftButton') return 'ok'");
        let demande = moteur.state.read().pending_accept_trade;
        println!("courrier {courrier} ; banque {banque} ; groupe {groupe} ; echange {echange} ; accepter {accepter} -> {demande}");
        assert!(courrier.starts_with("true Salut"), "courrier : {courrier}");
        assert_eq!(banque, "true", "banque");
        assert!(groupe.starts_with("true Bob"), "groupe : {groupe}");
        assert_eq!(echange, "true", "echange");
        assert!(demande, "accepter l'echange");
    }
    /// TSK-1296 : une fois l'interface 4.4 montee en jeu, les familles 3.3.5 ne peuvent plus entrer dans l'arene ;
    /// avant (avant-jeu) et apres (sortie du jeu), toute fusion reste admise.
    #[test]
    fn tsk1296_en_jeu_cata_seule_l_interface_4_4_entre_dans_l_arene() {
        use std::sync::atomic::Ordering;
        assert!(fusion_admise(&["ChatFrame1", "PlayerFrame"]));
        SEULE_L_INTERFACE_4_4.store(true, Ordering::Relaxed);
        assert!(!fusion_admise(&["ChatFrame1"]));
        assert!(!fusion_admise(&["UIParent", "ContainerFrame1"]));
        assert!(fusion_admise(&["UIParent", "WorldFrame"]));
        SEULE_L_INTERFACE_4_4.store(false, Ordering::Relaxed);
        assert!(fusion_admise(&["ChatFrame1"]));
    }
    /// TSK-1301 : au montage du jeu 4.4, ni la boite JcJ (sans ancre) ni une boite de message ne doivent apparaitre ;
    /// imprime le texte de `BasicMessageDialog` s'il est ouvert (une erreur Lua passee a `message`).
    #[test]
    fn tsk1301_pas_de_boite_non_sollicitee_au_montage() {
        use quest3d_lua::state::UnitData;
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        moteur.state.write().player = UnitData { guid: 7, name: "Questqa".into(), exists: true, level: 12, health: 60, max_health: 60, ..Default::default() };
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD", "UPDATE_CHAT_WINDOWS", "UPDATE_FLOATING_CHAT_WINDOWS", "UPDATE_BATTLEFIELD_STATUS"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let message: String = moteur.lua.load("return tostring(BasicMessageDialog and BasicMessageDialog:IsShown()) .. ' : ' .. tostring(BasicMessageDialog and BasicMessageDialog.Text and BasicMessageDialog.Text:GetText())").eval().unwrap();
        println!("[tsk1301] BasicMessageDialog {message}");
        let arene = arene_du_jeu(&moteur.lua);
        let vu = |nom: &str| arene.nodes.iter().find(|n| n.name == nom).map(|n| n.visible);
        println!("[tsk1301] PVPReadyDialog {:?}, BasicMessageDialog {:?}", vu("PVPReadyDialog"), vu("BasicMessageDialog"));
        assert_ne!(vu("PVPReadyDialog"), Some(true), "la boite JcJ sans ancre est dessinee");
        assert!(message.starts_with("false"), "boite de message ouverte : {message}");
        let fond: String = moteur.lua.load("local t = ChatFrame1Background ; local r, g, b = t:GetVertexColor() ; return string.format('%.2f %.2f %.2f %.2f', r or -1, g or -1, b or -1, t:GetAlpha())").eval().unwrap();
        println!("[tsk1301] fond de ChatFrame1 {fond}");
        assert_eq!(fond, "0.00 0.00 0.00 0.25", "fond de la discussion : noir a 25 %");
        let ench: String = moteur.lua.load("local ok, e = pcall(TemporaryEnchantFrame_Update, GetWeaponEnchantInfo()) local t = {} for i = 1, 3 do t[#t+1] = tostring(_G['TempEnchant' .. i]:IsShown()) end return tostring(ok) .. ' ' .. table.concat(t, ' ')").eval().unwrap();
        assert_eq!(ench, "true false false false", "enchantements temporaires vides montres");
    }
    /// TSK-1301 : guerrier en posture de combat (decalage 1) : la barre principale 4.4 montre la page 7 (73-84).
    #[test]
    fn tsk1301_la_posture_choisit_la_page_de_la_barre() {
        use quest3d_lua::state::{ActionSlotData, UnitData};
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        {
            let mut s = moteur.state.write();
            s.player = UnitData { guid: 7, name: "Questqa".into(), exists: true, level: 1, health: 60, max_health: 60, class_id: 1, ..Default::default() };
            s.barres_de_forme = [(17u8, 1u32)].into_iter().collect();
            s.contexte_de_cout.forme = 17;
            s.action_slots.insert(73, ActionSlotData { slot: 73, action_type: "spell".into(), id: 88163, texture: "Interface\\Icons\\fdid:135274".into(), is_usable: true, is_in_range: true, ..Default::default() });
        }
        crate::mode_cata::monter_l_interface(&moteur, std::path::Path::new(&d), &lire, false).unwrap();
        for e in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD", "UPDATE_BONUS_ACTIONBAR"] {
            let _ = moteur.fire_event(e, &[]);
        }
        let r: String = moteur.lua.load("return tostring(ActionButton1.action) .. ' ' .. tostring(ActionButton1Icon:GetTexture())").eval().unwrap();
        println!("[tsk1301] bouton 1 : {r}");
        assert!(r.starts_with("73 ") && r.contains("fdid:135274"), "{r}");
    }
}
