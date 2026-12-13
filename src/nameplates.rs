//! TSK-156 / TSK-461 / TSK-487 / TSK-491 : Barres de vie / nom / niveau 3D billboards (Nameplates)
//! au-dessus des créatures et joueurs distants, synchronisées avec `NameplateStats`.
//! Supporte 3 modes de rendu cycliques (CVar `quest3dNameplateMode`, action sans touche d'usine depuis TSK-692 :
//! V est NAMEPLATES du client) : Classique (Texte 2D), Texturé (Jauges 3D riches), Désactivé.

use bevy::prelude::*;

use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_entities::{NameCache, NameKey, NameplateStats, RemoteEntity, UnitReaction};

/// Mode d'affichage des nameplates (cycle via `quest3dNameplateMode`)
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NameplateMode {
    #[default]
    Classic,  // Mode 1 : Actuel / Classique (Texte 2D compact)
    Textured, // Mode 2 : Texturé 3D (Jauges riches PV/Mana/Rage + code niveau)
    Disabled, // Mode 3 : Rien (Désactivé)
}

impl NameplateMode {
    /// Ordre du CVar `quest3dNameplateMode` (0 client, 1 texture, 2 aucune).
    pub const TOUS: [NameplateMode; 3] = [NameplateMode::Classic, NameplateMode::Textured, NameplateMode::Disabled];

    pub fn next(self) -> Self {
        match self {
            Self::Classic => Self::Textured,
            Self::Textured => Self::Disabled,
            Self::Disabled => Self::Classic,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Actuel (Texte 2D)",
            Self::Textured => "Texturé (Jauges 3D)",
            Self::Disabled => "Désactivé",
        }
    }
}

pub fn nameplate_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut mode: ResMut<NameplateMode>,
) {
    if action_just_pressed(&bindings, &keys, Action::ToggleNameplateStats) {
        *mode = mode.next();
        info!("Nameplates : {}", mode.label());
    }
}

/// Portée d'affichage des nameplates (en mètres)
pub(crate) const NAMEPLATE_RANGE: f32 = 60.0;

/// Composant marquant une entité de Nameplate 3D Billboard
#[derive(Component)]
pub struct NameplateMarker {
    pub guid: u64,
}

pub(crate) fn format_hp_bar(ratio: f32, segments: usize) -> String {
    let filled = (ratio * segments as f32).round() as usize;
    let filled = filled.min(segments);
    let empty = segments.saturating_sub(filled);
    format!("[{}{}]", "|".repeat(filled), ".".repeat(empty))
}

fn format_gauge(ratio: f32, segments: usize) -> String {
    let filled = (ratio * segments as f32).round() as usize;
    let filled = filled.min(segments);
    let empty = segments.saturating_sub(filled);
    format!("[{}{}]", "=".repeat(filled), "-".repeat(empty))
}

// Système Bevy gérant le cycle de vie et l'affichage des nameplates 2D/3D
// projetées au-dessus de la tête des entités distantes via la caméra monde.
// ---------------------------------------------------------------------------
// TSK-692 -- interface Lua : service de projection des cadres NamePlateN.
// ---------------------------------------------------------------------------

/// Plaques au plus (les plus proches d'abord).
const PLAQUES_MAX: usize = 40;

/// Ce qu'une plaque montre, calcule par le moteur.
/// TSK-973 : plaques enrichies (menace, incantation, debuffs du joueur, distance), `quest3dNameplateEnriched`.
#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlaquesEnrichies(pub bool);

impl Default for PlaquesEnrichies {
    fn default() -> Self {
        Self(true)
    }
}

/// La surcouche Lua : enveloppe `Quest3D_NamePlate_Update` du pack pour poser, sur chaque
/// `NamePlateN`, jusqu'a trois debuffs du joueur (TSK-692 : la barre d'incantation est desormais
/// la `castBar` du cadre du client, montree aussi sans plaques enrichies). TSK-1127 : plus de contour
/// de menace (rectangle rouge plein derriere la plaque, absent du client 3.3.5a).
/// Se retire d'elle-meme si un addon de plaques est charge.
const SURCOUCHE_LUA: &str = r#"
    if Quest3D_NamePlate_Enrichie then return end
    local original = Quest3D_NamePlate_Update
    if not original then return end
    local function addon_de_plaques()
        return _G.TidyPlates or _G.Plater or _G.KuiNameplates or (ElvUI and ElvUI[1] and ElvUI[1].private and ElvUI[1].private.nameplates and ElvUI[1].private.nameplates.enable)
    end
    local function surcouche(plate)
        if plate.q3d then return plate.q3d end
        local s = {}
        s.debuffs = {}
        for i = 1, 3 do
            local d = CreateFrame("Frame", nil, plate)
            d:SetSize(14, 14)
            d:SetPoint("BOTTOMLEFT", plate, "TOPLEFT", (i - 1) * 16, 2)
            local ic = d:CreateTexture(nil, "ARTWORK")
            ic:SetAllPoints(d)
            d.icone = ic
            local dur = d:CreateFontString(nil, "OVERLAY", "GameFontHighlightSmall")
            dur:SetPoint("CENTER", d, "CENTER", 0, 0)
            d.duree = dur
            d:Hide()
            s.debuffs[i] = d
        end
        plate.q3d = s
        return s
    end
    Quest3D_NamePlate_Enrichie = true
    Quest3D_NamePlate_Update = function(i, shown, x, y, info)
        original(i, shown, x, y, info)
        local plate = _G["NamePlate" .. i]
        if not plate then return end
        if addon_de_plaques() or not shown or not info or info.enriched == false then
            if plate.q3d then for _, d in ipairs(plate.q3d.debuffs) do d:Hide() end end
            return
        end
        -- TSK-692 : l'incantation est la `castBar` du cadre du client (NamePlates.lua).
        local s = surcouche(plate)
        local now = GetTime()
        for k = 1, 3 do
            local d, src = s.debuffs[k], info.debuffs and info.debuffs[k]
            if src then
                d.icone:SetTexture(src.icon)
                local restant = src.expiration and (src.expiration - now) or 0
                d.duree:SetText(restant > 0 and string.format("%d", math.ceil(restant)) or "")
                d:Show()
            else
                d:Hide()
            end
        end
        if info.distance and plate.SetAlpha then plate:SetAlpha(info.distance > 40 and 0.6 or 1.0) end
    end
"#;

/// TSK-973 : les sources des plaques enrichies (regroupees : la limite de 16 parametres par systeme).
#[derive(bevy::ecs::system::SystemParam)]
pub struct DonneesEnrichies<'w> {
    pub enrichies: Option<Res<'w, PlaquesEnrichies>>,
    pub incantations: Option<Res<'w, crate::net_entities::IncantationsDesUnites>>,
    pub auras: Option<Res<'w, crate::auras::AurasDesUnites>>,
    pub icones: Option<Res<'w, crate::icon_cache::IconCache>>,
    pub time: Res<'w, Time>,
}

struct Plaque {
    guid: u64,
    distance: f32,
    x: f32,
    y: f32,
    nom: String,
    niveau: u32,
    pv: u32,
    pv_max: u32,
    ressource: u32,
    ressource_max: u32,
    couleur: (f32, f32, f32),
    cible: bool,
    /// TSK-737 : la creature hostile cible le joueur (contour orange).
    agresse: bool,
    role: Option<&'static str>,
    /// TSK-973 : menace 0 aucune, 1 le joueur est sur la liste, 2 le joueur est la cible de menace.
    menace: u8,
    /// TSK-973 : incantation en cours (nom, debut, fin en secondes `GetTime`, non interruptible).
    incantation: Option<(String, f64, f64, bool)>,
    /// TSK-973 : debuffs poses par le joueur (icone, expiration `GetTime`).
    debuffs: Vec<(String, f64)>,
    /// TSK-692 : marque de raid (1 etoile .. 8 crane), 0 aucune.
    marque: u8,
    /// TSK-692 : icone du sort incante.
    icone_incantation: Option<String>,
}

/// TSK-692 : progression de l'incantation en vingtiemes, pour que la `castBar` avance
/// (la plaque n'est reconstruite que si son contenu change) ; -1 sans incantation.
fn pas_d_incantation(incantation: Option<&(String, f64, f64, bool)>, maintenant: f64) -> i64 {
    match incantation {
        Some((_, debut, fin, _)) if fin > debut => (((maintenant - debut) / (fin - debut)).clamp(0.0, 1.0) * 20.0) as i64,
        _ => -1,
    }
}

#[derive(Default)]
pub struct EtatPlaques {
    /// Cadres NamePlateN deja crees cote Lua.
    creees: usize,
    /// Empreinte du dernier envoi : rien a faire si la scene n'a pas bouge.
    empreinte: String,
    /// TSK-1061 : empreinte sans les positions, et positions envoyees (x, y du cadre).
    /// TSK-1061 : unite de chaque emplacement `NamePlateN`, son contenu et sa position envoyes.
    slots: Vec<Option<u64>>,
    contenus: Vec<String>,
    positions: Vec<(f32, f32)>,
}

fn nom_de(remote: &RemoteEntity, name_cache: &NameCache) -> String {
    remote
        .name_key
        .and_then(|key| match key {
            NameKey::Creature(entry) => name_cache.creatures.get(&entry).cloned(),
            NameKey::Player(player_guid) => name_cache.players.get(&player_guid).cloned(),
            NameKey::Item(entry) => name_cache.items.get(&entry).map(|info| info.name.clone()),
        })
        .unwrap_or_else(|| format!("0x{:X}", remote.guid))
}

fn role_de(stats: &NameplateStats) -> Option<&'static str> {
    let flags = stats.npc_flags?;
    if (flags & 0x0001_0000) != 0 {
        Some("<Aubergiste>")
    } else if stats.is_trainer {
        Some("<Maître de classe>")
    } else if stats.is_repairer {
        Some("<Forgeron>")
    } else if stats.is_vendor {
        Some("<Marchand>")
    } else if stats.is_questgiver {
        Some("<Donneur de quête>")
    } else {
        None
    }
}

/// Place les cadres `NamePlateN` du client au-dessus des unites visibles et
/// les exporte. Remplace les `Text2d` : les plaques sont des cadres de
/// `WorldFrame`, en strate `BACKGROUND`, donc sous toutes les fenetres, et
/// une unite hors de l'ecran n'a pas de plaque.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn plaques_lua_system(
    mode: Res<NameplateMode>,
    name_cache: Res<NameCache>,
    appearance: Res<crate::net_movement::LocalPlayerAppearance>,
    player_stats: Option<Res<crate::net_entities::PlayerStats>>,
    cible: Option<Res<crate::combat_target::CurrentTarget>>,
    statut_monde: Res<crate::net_shared::WorldStatusRes>,
    // TSK-991 : les fenetres et la moitie du joueur 1 (plaques rapportees a sa moitie en ecran partage).
    windows: crate::souris_du_joueur_1::Souris,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    remote_q: Query<(&RemoteEntity, Option<&NameplateStats>, &GlobalTransform)>,
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    config: Option<Res<crate::gui_host::BagsUiConfig>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut gui_state: ResMut<quest3d_gui::GuiState>,
    mut etat: Local<EtatPlaques>,
    enrichi: DonneesEnrichies,
    // TSK-1439 E5 : vu du dessus, la portee se mesure depuis le heros (sans effet hors de la vue).
    (vue_dessus, heros_q): (Option<Res<quest3d_vue_dessus::VueDessus>>, Query<&GlobalTransform, With<crate::camera_follow::Avatar>>),
) {
    let DonneesEnrichies { enrichies, incantations, auras, icones, time } = enrichi;
    let _chrono = crate::profil_systemes::Chrono::demarrer("plaques_lua");
    if !registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::TargetFrame)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let lua = &engine.lua;
    let g = lua.globals();

    // Construction du client, une fois par moteur Lua.
    if g.get::<Option<quest3d_lua::mlua::Function>>("Quest3D_NamePlate_Update").ok().flatten().is_none() {
        let profil = config.as_ref().map(|c| c.profile.clone()).unwrap_or_else(|| "wotlk-stock".into());
        for f in ["Interface/AddOns/Quest3D/NamePlates.lua", "Interface/AddOns/Quest3D_Nameplates/Quest3D_Nameplates.lua"] {
            if let Err(e) = crate::gui_host::load_compiled_file(lua, f, &profil) {
                warn!("[plaques] {f} : {e}");
                return;
            }
        }
        etat.creees = 0;
        etat.empreinte.clear();
        etat.slots.clear();
        etat.contenus.clear();
        etat.positions.clear();
        // TSK-973 : la surcouche enrichie, par-dessus la fonction du pack.
        if let Err(e) = lua.load(SURCOUCHE_LUA).exec() {
            warn!("[plaques] surcouche enrichie : {e}");
        }
    }

    let Some(window) = windows.fenetres.iter().next() else { return };
    let Some((camera, cam_global)) = camera_q.iter().next() else { return };
    let ecran = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
    let zone = windows.moitie.zone(window);
    let cvar = |nom: &str| lua.load(format!("return GetCVar('{nom}')")).eval::<Option<String>>().ok().flatten().unwrap_or_default();
    let (ennemis, amis) = (cvar("nameplateShowEnemies") == "1", cvar("nameplateShowFriends") == "1");
    let cam_pos = cam_global.translation();
    let origine_portee = quest3d_vue_dessus::interface::origine_des_plaques(vue_dessus.is_some_and(|v| v.en_effet()), cam_pos, heros_q.single().ok().map(|t| t.translation()));
    let horde = crate::net_entities::race_is_horde(appearance.race);
    let niveau_joueur = player_stats.as_ref().and_then(|s| s.level).unwrap_or(1);
    let cible = cible.and_then(|c| c.0);
    let guid_joueur = match statut_monde.0 {
        crate::net_shared::WorldStatus::InWorld { player_guid, .. } => Some(player_guid),
        _ => None,
    };
    let enrichies = enrichies.as_ref().is_none_or(|e| e.0);
    // Menaces de l'etat Lua : unite -> (plus haute, liste), le joueur local se reconnait a son guid.
    let menaces: std::collections::HashMap<u64, u8> = if enrichies {
        let st = engine.state.read();
        st.menaces
            .iter()
            .map(|(unite, (haute, liste))| {
                let niveau = if guid_joueur.is_some() && *haute == guid_joueur {
                    2
                } else if liste.iter().any(|(g, _)| Some(*g) == guid_joueur) {
                    1
                } else {
                    0
                };
                (*unite, niveau)
            })
            .collect()
    } else {
        Default::default()
    };
    // TSK-692 : marques de raid (`SMSG_RAID_TARGET_UPDATE`), par unite.
    let marques: std::collections::HashMap<u64, u8> = engine.state.read().marques_de_raid.clone();
    // Horloges : `GetTime()` cote Lua est l'horloge Bevy ; les incantations sont datees a l'epoque.
    let maintenant_lua = f64::from(time.elapsed_secs());
    let maintenant_epoque = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);

    let mut plaques: Vec<Plaque> = Vec::new();
    if *mode != NameplateMode::Disabled {
        for (remote, stats, transform) in &remote_q {
            let est_unite = matches!(remote.name_key, Some(NameKey::Creature(_)) | Some(NameKey::Player(_)))
                || matches!(remote.guid >> 48, 0xF130 | 0xF150 | 0x0000);
            // Une creature technique (« World Trigger », `UNIT_FLAG_NOT_SELECTABLE`) n'a ni plaque ni barre de vie.
            let technique = stats.is_some_and(|s| s.unit_flags.is_some_and(|f| f & 0x0200_0000 != 0));
            if !est_unite || technique || stats.is_some_and(|s| s.is_dead || s.health == Some(0)) {
                continue;
            }
            let pos = transform.translation();
            let distance = pos.distance(origine_portee);
            if pos.length_squared() < 1.0 || distance > NAMEPLATE_RANGE {
                continue;
            }
            let reaction = stats.map(|s| s.reaction_en_combat(horde, guid_joueur)).unwrap_or(UnitReaction::Neutral);
            let hostile = reaction == UnitReaction::Hostile;
            if (hostile && !ennemis) || (!hostile && !amis) {
                continue;
            }
            let Ok(v) = camera.world_to_viewport(cam_global, pos + Vec3::Y * 2.35) else { continue };
            // Hors de l'ecran : pas de plaque (elle deborderait sur le bord). TSK-991 : en ecran partage,
            // rapportee a la moitie du joueur 1, et pas de plaque hors d'elle.
            let Some(Vec2 { x, y }) = quest3d_multi::interface::projection::plaque(v, window.width(), window.height(), zone) else {
                continue;
            };
            let tapee = stats.is_some_and(|s| s.tapee_par_un_autre());
            let agresse = hostile && stats.and_then(|s| s.cible_guid()).is_some_and(|g| Some(g) == guid_joueur);
            let couleur = match reaction {
                UnitReaction::Hostile if tapee => (0.63, 0.63, 0.63),
                r => crate::accessibilite::couleur_de_reaction(r),
            };
            let menace = menaces.get(&remote.guid).copied().unwrap_or(0);
            // TSK-692 : la `castBar` du client, avec ou sans plaques enrichies.
            let sort_incante = incantations.as_ref().and_then(|i| i.0.get(&remote.guid)).map(|(sort, _, _)| *sort);
            let incantation = incantations.as_ref().and_then(|i| i.0.get(&remote.guid)).map(|(sort, debut, fin)| {
                let nom = icones.as_ref().and_then(|c| c.get_spell_name(*sort)).unwrap_or("Incantation").to_string();
                (nom, maintenant_lua + (debut - maintenant_epoque), maintenant_lua + (fin - maintenant_epoque), false)
            });
            let icone_incantation = sort_incante
                .and_then(|sort| icones.as_ref().and_then(|c| c.get_spell_icon_name(sort)))
                .map(|n| format!("Interface\\Icons\\{n}"));
            let debuffs: Vec<(String, f64)> = if enrichies {
                auras
                    .as_ref()
                    .and_then(|a| a.0.get(&remote.guid))
                    .map(|liste| {
                        liste
                            .iter()
                            .filter(|a| a.is_debuff && guid_joueur.is_some_and(|g| g == a.caster_guid))
                            .take(3)
                            .map(|a| {
                                let icone = icones
                                    .as_ref()
                                    .and_then(|c| c.get_spell_icon_name(a.spell_id))
                                    .map(|n| format!("Interface\\Icons\\{n}"))
                                    .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".to_string());
                                let expiration = if a.duration_ms > 0 { maintenant_lua + f64::from(a.remaining_ms) / 1000.0 } else { 0.0 };
                                (icone, expiration)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            plaques.push(Plaque {
                guid: remote.guid,
                distance,
                x,
                y,
                nom: nom_de(remote, &name_cache),
                niveau: stats.and_then(|s| s.level).unwrap_or(0),
                pv: stats.and_then(|s| s.health).unwrap_or(100),
                pv_max: stats.and_then(|s| s.max_health).unwrap_or(100),
                ressource: stats.and_then(|s| s.power).unwrap_or(0),
                ressource_max: stats.and_then(|s| s.max_power).unwrap_or(0),
                couleur,
                cible: cible == Some(remote.guid),
                agresse,
                role: stats.and_then(role_de),
                menace,
                incantation,
                debuffs,
                marque: marques.get(&remote.guid).copied().unwrap_or(0),
                icone_incantation,
            });
        }
    }
    plaques.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    plaques.truncate(PLAQUES_MAX);
    // Les plus proches dessinees par-dessus : ordre d'affichage inverse.
    plaques.reverse();

    let empreinte = format!(
        "{:?}{}",
        *mode,
        plaques
            .iter()
            .map(|p| format!("{}|{:.0}|{:.0}|{}|{}|{}|{}|{}|{}|{:?}|{}|{}|{}|{}|{};", p.nom, p.x, p.y, p.pv, p.pv_max, p.ressource, p.cible, p.niveau, p.agresse, p.couleur, p.menace, p.incantation.as_ref().map(|i| (i.1 * 10.0) as i64).unwrap_or(-1), p.debuffs.len(), p.marque, pas_d_incantation(p.incantation.as_ref(), maintenant_lua)))
            .collect::<String>()
    );
    if empreinte == etat.empreinte {
        return;
    }
    etat.empreinte = empreinte;

    // TSK-1061 : une plaque par unite, gardee tant que l'unite reste affichee. Seules les plaques
    // dont le contenu change repassent par Lua et sont reconstruites ; les autres sont decalees en
    // place. Avant, une seule barre de vie qui bougeait (bots en combat) reconstruisait les
    // quarante plaques a chaque image (~20 ms sur le PC). L'empilement suit l'ordre d'arrivee.
    let contenu_de = |p: &Plaque| {
        format!(
            "{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{}|{}|{}|{}|{}|{}|{}",
            *mode,
            p.nom,
            p.pv,
            p.pv_max,
            p.ressource,
            p.ressource_max,
            p.cible,
            p.niveau,
            p.agresse,
            p.couleur,
            p.menace,
            p.incantation.as_ref().map(|i| (i.1 * 10.0) as i64).unwrap_or(-1),
            p.debuffs.len(),
            p.role.unwrap_or(""),
            p.distance > 40.0,
            p.marque,
            pas_d_incantation(p.incantation.as_ref(), maintenant_lua)
        )
    };
    // Attribution des emplacements : l'unite garde le sien, une nouvelle prend le premier libre.
    let presents: std::collections::HashSet<u64> = plaques.iter().map(|p| p.guid).collect();
    for slot in etat.slots.iter_mut() {
        if slot.is_some_and(|g| !presents.contains(&g)) {
            *slot = None;
        }
    }
    let mut voulu: Vec<Option<usize>> = vec![None; etat.slots.len()];
    let mut nouveaux = Vec::new();
    for (k, p) in plaques.iter().enumerate() {
        match etat.slots.iter().position(|s| *s == Some(p.guid)) {
            Some(i) => voulu[i] = Some(k),
            None => nouveaux.push(k),
        }
    }
    for k in nouveaux {
        match (0..etat.slots.len()).find(|&i| voulu[i].is_none() && etat.slots[i].is_none()) {
            Some(i) => voulu[i] = Some(k),
            None => {
                etat.slots.push(None);
                voulu.push(Some(k));
            }
        }
    }
    let n_slots = etat.slots.len();
    etat.contenus.resize(n_slots, String::new());
    etat.positions.resize(n_slots, (0.0, 0.0));

    let Ok(maj) = g.get::<quest3d_lua::mlua::Function>("Quest3D_NamePlate_Update") else { return };
    let total = etat.slots.len();
    let mut a_reconstruire: Vec<usize> = Vec::new();
    for i in 0..total {
        let ancien = etat.slots[i];
        let resultat = match voulu[i].map(|k| &plaques[k]) {
            Some(p) => {
                let contenu = contenu_de(p);
                let inchangee = ancien == Some(p.guid) && contenu == etat.contenus[i] && i < etat.creees;
                if inchangee && crate::gui_host::decaler_le_cadre(&mut gui_state, &format!("NamePlate{}", i + 1), etat.positions[i], (p.x, p.y)) {
                    etat.positions[i] = (p.x, p.y);
                    continue;
                }
                etat.slots[i] = Some(p.guid);
                etat.contenus[i] = contenu;
                etat.positions[i] = (p.x, p.y);
                a_reconstruire.push(i);
                (|| {
                let info = lua.create_table()?;
                info.set("name", p.nom.as_str())?;
                info.set("level", p.niveau)?;
                info.set("hp", p.pv)?;
                info.set("hpMax", p.pv_max)?;
                info.set("power", p.ressource)?;
                info.set("powerMax", p.ressource_max)?;
                info.set("r", p.couleur.0)?;
                info.set("g", p.couleur.1)?;
                info.set("b", p.couleur.2)?;
                info.set("target", p.cible)?;
                info.set("threat", p.agresse)?;
                info.set("role", p.role)?;
                info.set("playerLevel", niveau_joueur)?;
                // TSK-973.
                info.set("guid", format!("0x{:016X}", p.guid))?;
                info.set("enriched", enrichies)?;
                info.set("threatLevel", p.menace)?;
                info.set("distance", p.distance)?;
                if let Some((nom, debut, fin, non_interruptible)) = &p.incantation {
                    info.set("castName", nom.as_str())?;
                    info.set("castStart", *debut)?;
                    info.set("castEnd", *fin)?;
                    info.set("castNotInterruptible", *non_interruptible)?;
                    if let Some(icone) = &p.icone_incantation {
                        info.set("castIcon", icone.as_str())?;
                    }
                }
                if p.marque > 0 {
                    info.set("raidIcon", p.marque)?;
                }
                if !p.debuffs.is_empty() {
                    let liste = lua.create_table()?;
                    for (k, (icone, expiration)) in p.debuffs.iter().enumerate() {
                        let d = lua.create_table()?;
                        d.set("icon", icone.as_str())?;
                        d.set("expiration", *expiration)?;
                        liste.set(k + 1, d)?;
                    }
                    info.set("debuffs", liste)?;
                }
                maj.call::<()>((i + 1, true, p.x, p.y, info))
            })()
            }
            None => {
                if ancien.is_none() && etat.contenus[i] == "cachee" && i < etat.creees {
                    continue;
                }
                etat.slots[i] = None;
                etat.contenus[i] = "cachee".to_string();
                a_reconstruire.push(i);
                maj.call::<()>((i + 1, false, 0.0, 0.0, quest3d_lua::mlua::Value::Nil))
            }
        };
        if let Err(e) = resultat {
            warn!("[plaques] NamePlate{} : {e}", i + 1);
            return;
        }
    }

    if total != etat.creees {
        let noms: Vec<String> = (1..=total).map(|i| format!("NamePlate{i}")).collect();
        let racines: Vec<&str> = noms.iter().map(String::as_str).collect();
        let sous = crate::gui_host::build_widget_arena_from_lua(lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sous, &racines, ecran);
        etat.creees = total;
        return;
    }
    for i in a_reconstruire {
        let nom = format!("NamePlate{}", i + 1);
        let racines = [nom.as_str()];
        let sous = crate::gui_host::build_widget_arena_from_lua(lua, &racines);
        if !crate::gui_host::mettre_a_jour_en_place(&mut gui_state, &sous, &racines) {
            crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sous, &racines, ecran);
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn nameplate_ui_system(
    registry: Option<Res<crate::gui_host::UiFamilyRegistry>>,
    mut commands: Commands,
    mode: Res<NameplateMode>,
    name_cache: Res<NameCache>,
    appearance: Res<crate::net_movement::LocalPlayerAppearance>,
    player_stats: Option<Res<crate::net_entities::PlayerStats>>,
    asset_server: Option<Res<AssetServer>>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    all_camera_q: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    remote_q: Query<(&RemoteEntity, Option<&NameplateStats>, &GlobalTransform)>,
    mut nameplates_q: Query<(Entity, &mut Transform, &mut Text2d, &mut TextColor, &NameplateMarker), (Without<Camera3d>, Without<Camera2d>)>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("nameplate_ui");
    // Interface Lua : les cadres NamePlateN du client (`plaques_lua_system`).
    // Ces `Text2d` ne servent plus qu'a l'interface legacy.
    let lua = registry.as_ref().is_some_and(|r| r.is_lua(crate::gui_host::UiFamily::TargetFrame));
    if *mode == NameplateMode::Disabled || lua {
        for (entity, _, _, _, _) in &nameplates_q {
            if let Ok(mut cmd) = commands.get_entity(entity) {
                cmd.try_despawn();
            }
        }
        return;
    }

    let cam_tuple = camera_q.iter().next().or_else(|| all_camera_q.iter().next());
    let Some((camera, cam_global)) = cam_tuple else {
        return;
    };
    let cam_pos = cam_global.translation();
    let player_is_horde = crate::net_entities::race_is_horde(appearance.race);
    let player_level = player_stats.as_ref().and_then(|s| s.level).unwrap_or(1);

    let Some(window) = windows.iter().next() else {
        return;
    };
    let (screen_w, screen_h) = (window.width(), window.height());
    let zone = moitie.zone(window);

    let mut active_guids = std::collections::HashSet::new();

    let font_size = match *mode {
        NameplateMode::Textured => 12.0,
        _ => 12.5,
    };
    let mut text_font = TextFont::from_font_size(font_size);
    if let Some(ref server) = asset_server {
        text_font.font = server.load(quest3d_gui::render::chemin_de_police("fonts/frizqt__.ttf")).into();
    }

    for (remote, maybe_stats, transform) in &remote_q {
        // Uniquement afficher les nameplates pour les créatures, PNJs et joueurs (exclut les GameObjects/récoltes)
        let is_unit = matches!(remote.name_key, Some(NameKey::Creature(_)) | Some(NameKey::Player(_)))
            || (remote.guid >> 48) == 0xF130
            || (remote.guid >> 48) == 0xF150
            || (remote.guid >> 48) == 0x0000;
        if !is_unit {
            continue;
        }

        let is_dead = maybe_stats.map(|s| s.is_dead || s.health == Some(0)).unwrap_or(false);
        if is_dead {
            continue;
        }

        let world_pos = transform.translation();
        if world_pos.length_squared() < 1.0 {
            continue;
        }

        let dist = world_pos.distance(cam_pos);
        if dist > NAMEPLATE_RANGE {
            continue;
        }

        let above_head = world_pos + Vec3::Y * 2.35;
        let Ok(viewport_pos) = camera.world_to_viewport(cam_global, above_head) else {
            // L'entité est derrière la caméra ou hors du champ de vision
            continue;
        };
        // Conversion coordonnées écran (0,0 haut-gauche) -> repère 2D Bevy (0,0 centre). TSK-991 : en
        // écran partagé, centre de la moitié du joueur 1, et pas de plaque hors d'elle.
        let Some(centre) = quest3d_multi::interface::projection::au_dessus_en_pixels(viewport_pos, screen_w, screen_h, zone) else {
            continue;
        };

        active_guids.insert(remote.guid);

        let reaction = maybe_stats.map(|s| s.reaction(player_is_horde)).unwrap_or(UnitReaction::Neutral);
        let name = remote
            .name_key
            .and_then(|key| match key {
                NameKey::Creature(entry) => name_cache.creatures.get(&entry).cloned(),
                NameKey::Player(player_guid) => name_cache.players.get(&player_guid).cloned(),
                NameKey::Item(entry) => name_cache.items.get(&entry).map(|info| info.name.clone()),
            })
            .unwrap_or_else(|| format!("0x{:X}", remote.guid));

        let role_title = maybe_stats.and_then(|stats| {
            if let Some(flags) = stats.npc_flags {
                if (flags & 0x0001_0000) != 0 {
                    Some("<Aubergiste>")
                } else if stats.is_trainer {
                    Some("<Maître de classe>")
                } else if stats.is_repairer {
                    Some("<Forgeron>")
                } else if stats.is_vendor {
                    Some("<Marchand>")
                } else if stats.is_questgiver {
                    Some("<Donneur de quête>")
                } else {
                    None
                }
            } else {
                None
            }
        });

        let name_color = {
            // TSK-976 : palette d'accessibilite ; l'eclaircissement garde le contraste d'origine.
            let (r, g, b) = crate::accessibilite::couleur_de_reaction(reaction);
            Color::srgb(r * 0.78 + 0.22, g * 0.78 + 0.22, b * 0.78 + 0.22)
        };

        let target_level_opt = maybe_stats.and_then(|s| s.level);
        let hp_val = maybe_stats.and_then(|s| s.health).unwrap_or(100);
        let max_hp_val = maybe_stats.and_then(|s| s.max_health).unwrap_or(100);
        let hp_ratio = if max_hp_val > 0 {
            (hp_val as f32 / max_hp_val as f32).clamp(0.0, 1.0)
        } else {
            1.0
        };

        let power_val = maybe_stats.and_then(|s| s.power).unwrap_or(0);
        let max_power_val = maybe_stats.and_then(|s| s.max_power).unwrap_or(0);
        let power_ratio = if max_power_val > 0 {
            (power_val as f32 / max_power_val as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let display_text = match *mode {
            NameplateMode::Classic => {
                let lvl_str = match target_level_opt {
                    Some(l) if l > 0 && l <= 83 => format!("[Niv. {l}] "),
                    Some(l) if l >= 84 => "[??] ".to_string(),
                    _ => String::new(),
                };
                let bar_str = format_hp_bar(hp_ratio, 10);
                let hp_str = if max_hp_val > 0 {
                    format!("{bar_str} {hp_val} / {max_hp_val}")
                } else {
                    format!("{bar_str} {hp_val}")
                };
                if let Some(role) = role_title {
                    format!("{lvl_str}{name}\n{role}\n{hp_str}")
                } else {
                    format!("{lvl_str}{name}\n{hp_str}")
                }
            }
            NameplateMode::Textured => {
                let (lvl_badge, lvl_tag) = match target_level_opt {
                    Some(l) if l >= 84 => ("[??]".to_string(), " (Danger !)".to_string()),
                    Some(l) if l > 0 => {
                        let diff = l as i32 - player_level as i32;
                        let tag = if diff <= 2 {
                            String::new()
                        } else if diff <= 6 {
                            " (+)".to_string()
                        } else {
                            " (++)".to_string()
                        };
                        (format!("[Niv. {l}]"), tag)
                    }
                    _ => (String::new(), String::new()),
                };

                let hp_bar = format_gauge(hp_ratio, 16);
                let role_line = role_title.map(|r| format!("\n{r}")).unwrap_or_default();
                let power_line = if max_power_val > 0 {
                    let p_bar = format_gauge(power_ratio, 16);
                    format!("\n{p_bar} {power_val}/{max_power_val}")
                } else {
                    String::new()
                };

                format!("{lvl_badge} {name}{lvl_tag}{role_line}\n{hp_bar} {hp_val}/{max_hp_val} PV{power_line}")
            }
            NameplateMode::Disabled => String::new(),
        };

        let pos_2d = centre.extend(120.0);

        // Recherche si la nameplate existe déjà
        let existing = nameplates_q.iter_mut().find(|(_, _, _, _, m)| m.guid == remote.guid);

        if let Some((_, mut tf, mut txt, mut col, _)) = existing {
            tf.translation = pos_2d;
            tf.rotation = Quat::IDENTITY;
            txt.0 = display_text;
            col.0 = name_color;
        } else {
            commands.spawn((
                Text2d::new(display_text),
                TextColor(name_color),
                text_font.clone(),
                TextLayout::new(bevy::text::Justify::Center, bevy::text::LineBreak::AnyCharacter),
                Transform::from_translation(pos_2d),
                NameplateMarker { guid: remote.guid },
            ));
        }
    }

    // Nettoyage des nameplates orphelines
    for (entity, _, _, _, marker) in &nameplates_q {
        if !active_guids.contains(&marker.guid) {
            if let Ok(mut cmd) = commands.get_entity(entity) {
                cmd.try_despawn();
            }
        }
    }
}



#[cfg(test)]
mod tsk692_incantation_et_marque {
    use super::*;

    /// La progression avance par vingtiemes et vaut -1 sans incantation.
    #[test]
    fn la_progression_de_l_incantation_change_le_contenu() {
        let i = ("Eclair".to_string(), 10.0, 12.0, false);
        assert_eq!(pas_d_incantation(None, 11.0), -1);
        assert_eq!(pas_d_incantation(Some(&i), 10.0), 0);
        assert_eq!(pas_d_incantation(Some(&i), 11.0), 10);
        assert_eq!(pas_d_incantation(Some(&i), 13.0), 20);
    }

    /// Le cadre `NamePlateN` du client porte `castBar` et `raidIcon` : la marque 8 (crane) prend
    /// le dernier quart de la texture, l'incantation a mi-course remplit la barre a moitie.
    #[test]
    fn le_cadre_du_client_montre_incantation_et_marque() {
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        let code = include_str!("../quest3d-assets/addons/Quest3D/NamePlates.lua");
        engine.lua.load(code).exec().unwrap();
        let lu: String = engine
            .lua
            .load(
                r#"
                local t = GetTime()
                Quest3D_NamePlate_Update(1, true, 100, 100, { name = "Kobold", level = 5, hp = 50, hpMax = 100, r = 1, g = 0, b = 0,
                    raidIcon = 8, castName = "Eclair", castStart = t - 1, castEnd = t + 1, castIcon = "Interface\\Icons\\Spell_Nature_Lightning" })
                local f = NamePlate1
                local a, b, c, d = Quest3D_NamePlate_CoordonneesDeMarque(8)
                local v = f.castBar:GetValue()
                local r1 = tostring(f.raidIcon:IsShown()) .. "|" .. tostring(f.castBar:IsShown()) .. "|" .. string.format("%.2f %.2f %.2f %.2f", a, b, c, d) .. "|" .. string.format("%.1f", v)
                Quest3D_NamePlate_Update(1, true, 100, 100, { name = "Kobold", level = 5, hp = 50, hpMax = 100, r = 1, g = 0, b = 0 })
                return r1 .. "|" .. tostring(f.raidIcon:IsShown()) .. "|" .. tostring(f.castBar:IsShown())
            "#,
            )
            .eval()
            .unwrap();
        assert_eq!(lu, "true|true|0.75 1.00 0.25 0.50|0.5|false|false");
    }
}
