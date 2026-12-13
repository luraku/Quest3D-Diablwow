//! TSK-700 : CVars des panneaux d'options du client relies au moteur.
//!
//! Lot 2 (services) : `farclip` (rayon de chargement et plan lointain), `uiScale`/`useUiScale`
//! (echelle de l'interface), `mouseSpeed` (vitesse de la camera a la souris), `particleDensity`
//! (debit des emetteurs de particules), `autoLootDefault` (ramassage automatique).
//! Lot 3 (reseau) : `autoSelfCast` (cible de `CMSG_CAST_SPELL`), `blockTrades`
//! (`CMSG_BUSY_TRADE` + `CMSG_CANCEL_TRADE`), `autoClearAFK` (fin de l'absence au premier pas).
//!
//! Comme `sound_system::pont_cvars_son_system`, le pont n'ecrit une ressource que lorsque sa
//! CVar change : les reglages Quest3D qui visent la meme ressource (`quest3dViewDistance`,
//! `quest3dUIScale`) gardent la main tant que la CVar du client ne bouge pas.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use bevy::prelude::*;
use quest3d_lua::mlua::{Lua, Value as LuaValue};
use quest3d_net::world::loot::LootResponse;
use quest3d_net::world::WorldCommand;

/// Yards d'une tuile ADT.
const YARDS_PAR_TUILE: f32 = 533.333_3;

static VITESSE_SOURIS: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0
static DENSITE_PARTICULES: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0

/// Multiplicateur de la rotation de camera a la souris (`mouseSpeed`, 0,5 a 1,5 dans le panneau).
pub fn vitesse_souris() -> f32 {
    f32::from_bits(VITESSE_SOURIS.load(Ordering::Relaxed))
}

/// Part des particules emises (`particleDensity`, 0,1 a 1).
pub fn densite_particules() -> f32 {
    f32::from_bits(DENSITE_PARTICULES.load(Ordering::Relaxed))
}

/// Valeur d'une CVar telle que `GetCVar` la rend (texte ; un nombre stocke tel quel est converti).
pub fn cvar(lua: &Lua, nom: &str) -> Option<String> {
    let cvars = lua.globals().get::<quest3d_lua::mlua::Table>("__QUEST3D_CVARS__").ok()?;
    match cvars.get::<LuaValue>(nom).ok()? {
        LuaValue::String(s) => Some(s.to_str().ok()?.to_string()),
        LuaValue::Integer(i) => Some(i.to_string()),
        LuaValue::Number(n) => Some(n.to_string()),
        LuaValue::Boolean(b) => Some(if b { "1" } else { "0" }.to_string()),
        _ => None,
    }
}

/// CVar booleenne du client (« 1 » vrai).
pub fn cvar_vraie(lua: &Lua, nom: &str) -> bool {
    cvar(lua, nom).is_some_and(|v| v.trim() == "1")
}

fn nombre(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok().filter(|n| n.is_finite())
}

/// `farclip` (yards, 177 a 1277 dans le panneau 3.3.5a) -> rayon de chargement en tuiles :
/// assez de tuiles pour couvrir la portee, borne comme `quest3dViewDistance` (1 a 16).
pub fn rayon_de_farclip(farclip: f32) -> i32 {
    ((farclip.max(0.0) / YARDS_PAR_TUILE).ceil() as i32).clamp(1, 16)
}

/// `useUiScale` + `uiScale` -> echelle de l'interface : 1 si la case est decochee, comme le client
/// (UIParent a l'echelle 1, 768 unites de haut) ; sinon `uiScale`, borne par le moteur (0,5 a 2).
pub fn echelle_d_interface(utiliser: bool, echelle: f32) -> f32 {
    if utiliser {
        echelle.clamp(0.5, 2.0)
    } else {
        1.0
    }
}

/// Pont des CVars de service : ecrit la ressource quand sa CVar change.
pub fn pont_cvars_moteur_system(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut distance: Option<ResMut<crate::tiles::ViewDistance>>,
    mut acces: Option<ResMut<crate::accessibilite::Accessibilite>>,
    mut vues: Local<HashMap<&'static str, String>>,
) {
    let Some(lua) = lua else { return };
    let Ok(engine) = lua.0.read() else { return };
    let mut changees: Vec<&'static str> = Vec::new();
    for nom in ["farclip", "uiScale", "uiscale", "useUiScale", "mouseSpeed", "particleDensity"] {
        let Some(v) = cvar(&engine.lua, nom) else { continue };
        if vues.get(nom) != Some(&v) {
            // La premiere lecture (valeurs d'usine) n'est pas un changement du joueur, sauf pour
            // les reglages propres au pont (souris, particules) qui n'ont pas d'autre source.
            let premiere = !vues.contains_key(nom);
            vues.insert(nom, v);
            if !premiere || matches!(nom, "mouseSpeed" | "particleDensity") {
                changees.push(nom);
            }
        }
    }
    for nom in changees {
        let v = vues.get(nom).cloned().unwrap_or_default();
        match nom {
            "farclip" => {
                if let (Some(n), Some(d)) = (nombre(&v), distance.as_mut()) {
                    let r = rayon_de_farclip(n);
                    if d.radius != r {
                        d.radius = r;
                        info!("[cvars] farclip={n} -> rayon de vue {r} tuiles");
                    }
                }
            }
            "uiScale" | "uiscale" | "useUiScale" => {
                let utiliser = vues.get("useUiScale").is_some_and(|u| u.trim() == "1");
                let echelle = vues.get(if nom == "useUiScale" { "uiScale" } else { nom }).and_then(|e| nombre(e)).unwrap_or(1.0);
                if let Some(a) = acces.as_mut() {
                    let e = echelle_d_interface(utiliser, echelle);
                    if (a.echelle_ui - e).abs() > 1e-3 {
                        a.echelle_ui = e;
                        info!("[cvars] useUiScale={utiliser} uiScale={echelle} -> echelle {e}");
                    }
                }
            }
            "mouseSpeed" => {
                if let Some(n) = nombre(&v) {
                    VITESSE_SOURIS.store(n.clamp(0.1, 4.0).to_bits(), Ordering::Relaxed);
                }
            }
            "particleDensity" => {
                if let Some(n) = nombre(&v) {
                    DENSITE_PARTICULES.store(n.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                }
            }
            _ => {}
        }
    }
}

/// Debit d'origine d'un emetteur de particules (avant `particleDensity`).
#[derive(Component, Clone, Copy)]
pub struct DebitDOrigine(bevy_hanabi::CpuValue<f32>);

/// `CpuValue` mis a l'echelle de la densite.
pub fn debit_a_l_echelle(debit: bevy_hanabi::CpuValue<f32>, densite: f32) -> bevy_hanabi::CpuValue<f32> {
    match debit {
        bevy_hanabi::CpuValue::Single(v) => bevy_hanabi::CpuValue::Single(v * densite),
        bevy_hanabi::CpuValue::Uniform((a, b)) => bevy_hanabi::CpuValue::Uniform((a * densite, b * densite)),
        _ => debit,
    }
}

/// `particleDensity` : chaque emetteur (sorts, decors) emet `densite` fois son debit d'origine.
/// La meteo regle son debit elle-meme chaque image (`meteo_gpu`), en tenant compte de la densite.
pub fn densite_des_particules_system(
    mut commands: Commands,
    mut emetteurs: Query<(Entity, &mut bevy_hanabi::EffectSpawner, Option<&DebitDOrigine>), Without<crate::meteo_gpu::EmetteurMeteo>>,
    mut derniere: Local<Option<u32>>,
) {
    let densite = densite_particules();
    let changee = *derniere != Some(densite.to_bits());
    *derniere = Some(densite.to_bits());
    for (e, mut spawner, origine) in &mut emetteurs {
        match origine {
            Some(o) if changee => spawner.settings.set_count(debit_a_l_echelle(o.0, densite)),
            Some(_) => {}
            None => {
                let o = spawner.settings.count();
                commands.entity(e).insert(DebitDOrigine(o));
                if densite < 1.0 {
                    spawner.settings.set_count(debit_a_l_echelle(o, densite));
                }
            }
        }
    }
}

/// `autoLootDefault` (inverse par Maj, comme le client) : commandes qui ramassent tout le butin
/// ouvert. Seuls les objets libres (`LOOT_SLOT_TYPE_ALLOW_LOOT` 0, `OWNER` 4) : un jet en cours,
/// le maitre du butin ou un objet verrouille restent a la fenetre.
pub fn ramassage_automatique(butin: &LootResponse, auto: bool) -> Vec<WorldCommand> {
    if !auto {
        return Vec::new();
    }
    let mut c = Vec::new();
    if butin.money > 0 {
        c.push(WorldCommand::LootMoney);
    }
    for o in butin.items.iter().filter(|o| matches!(o.loot_slot_type, 0 | 4)) {
        c.push(WorldCommand::AutoStoreLootItem(o.slot));
    }
    c
}

/// `blockTrades` : refus d'une proposition d'echange, sans fenetre de confirmation. Le serveur
/// AzerothCore ne fait rien de `CMSG_BUSY_TRADE` : l'annulation libere l'initiateur.
pub fn refus_d_echange(bloque: bool) -> Vec<WorldCommand> {
    if bloque {
        vec![WorldCommand::BusyTrade, WorldCommand::CancelTrade]
    } else {
        Vec::new()
    }
}

/// Sorts dont un effet vise un allie (`TARGET_UNIT_TARGET_ALLY` 21, `TARGET_UNIT_TARGET_PARTY` 57),
/// d'apres `Spell.dbc` (colonnes 86..88 `EffectImplicitTargetA`).
static SORTS_AMICAUX: OnceLock<HashSet<u32>> = OnceLock::new();

/// Lit les sorts amicaux de `Spell.dbc` 3.3.5a (234 colonnes).
pub fn lire_sorts_amicaux(dbc: &[u8]) -> Option<HashSet<u32>> {
    let t = quest3d_formats::dbc::DbcTable::parse(dbc).ok()?;
    // Disposition 3.3.5a seulement : la table 3.0 (239 colonnes) decale les effets.
    if t.field_count != 234 {
        warn!("[cvars] Spell.dbc a {} colonnes : sorts amicaux non lus (autoSelfCast sans effet)", t.field_count);
        return None;
    }
    let mut s = HashSet::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        if (86..89).any(|c| matches!(r.get_u32(c), 21 | 57)) {
            s.insert(r.get_u32(0));
        }
    }
    Some(s)
}

pub fn installer_sorts_amicaux(s: HashSet<u32>) {
    let _ = SORTS_AMICAUX.set(s);
}

pub fn sort_amical(sort: u32) -> bool {
    SORTS_AMICAUX.get().is_some_and(|s| s.contains(&sort))
}

/// `autoSelfCast` : un sort amical sans cible, ou dont la cible est attaquable, part sur le
/// joueur. Sinon la cible courante (ou le joueur sans cible), comme avant.
pub fn cible_du_sort(amical: bool, auto_self_cast: bool, cible: Option<u64>, cible_attaquable: bool, joueur: u64) -> u64 {
    if amical && auto_self_cast && (cible.is_none() || cible_attaquable) {
        return joueur;
    }
    cible.unwrap_or(joueur)
}

/// `PLAYER_FLAGS_AFK`.
const DRAPEAU_ABSENT: u32 = 0x2;

/// `autoClearAFK` : le joueur absent qui se deplace d'au moins `SEUIL` yards met fin a son
/// absence (`CMSG_MESSAGECHAT` type AFK, texte vide : `ToggleAFK` du serveur). Une demande au
/// plus toutes les cinq secondes, le temps que `PLAYER_FLAGS` revienne.
pub fn fin_d_absence_voulue(drapeaux: Option<u32>, active: bool, deplacement: f32, depuis_la_derniere: f32) -> bool {
    const SEUIL: f32 = 0.5;
    active && drapeaux.is_some_and(|f| f & DRAPEAU_ABSENT != 0) && deplacement >= SEUIL && depuis_la_derniere >= 5.0
}

#[derive(Default)]
pub struct EtatAbsence {
    position: Option<Vec3>,
    depuis: f32,
}

pub fn fin_d_absence_system(
    temps: Res<Time>,
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    stats: Option<Res<crate::net_entities::PlayerStats>>,
    avatar: Query<&GlobalTransform, With<crate::camera_follow::Avatar>>,
    world_conn: Option<Res<crate::net_shared::WorldConnection>>,
    mut etat: Local<EtatAbsence>,
) {
    etat.depuis += temps.delta_secs();
    let Ok(t) = avatar.single() else { return };
    let ici = t.translation();
    let deplacement = etat.position.map_or(0.0, |p| p.distance(ici));
    let drapeaux = stats.as_ref().and_then(|s| s.player_flags);
    if drapeaux.is_none_or(|f| f & DRAPEAU_ABSENT == 0) {
        etat.position = Some(ici);
        return;
    }
    let active = lua.as_ref().and_then(|l| l.0.read().ok().map(|e| cvar_vraie(&e.lua, "autoClearAFK"))).unwrap_or(false);
    if fin_d_absence_voulue(drapeaux, active, deplacement, etat.depuis) {
        if let Some(c) = world_conn.as_ref() {
            c.send(WorldCommand::SendChatMessage {
                chat_type: u32::from(quest3d_net::world::chat::CHAT_MSG_AFK),
                language: 0,
                target: None,
                text: String::new(),
            });
            info!("[cvars] autoClearAFK : deplacement de {deplacement:.1} yards, fin de l'absence demandee");
        }
        etat.depuis = 0.0;
    }
    etat.position = Some(ici);
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::loot::LootItem;

    fn moteur() -> quest3d_lua::LuaEngine {
        quest3d_lua::LuaEngine::new().unwrap()
    }

    /// `farclip` couvre sa portee en tuiles, bornee ; `useUiScale` decoche laisse l'echelle 1.
    #[test]
    fn tsk700_farclip_et_echelle_d_interface() {
        assert_eq!(rayon_de_farclip(177.0), 1);
        assert_eq!(rayon_de_farclip(1000.0), 2);
        assert_eq!(rayon_de_farclip(1277.0), 3);
        assert_eq!(rayon_de_farclip(100_000.0), 16);
        assert_eq!(echelle_d_interface(false, 0.64), 1.0);
        assert_eq!(echelle_d_interface(true, 0.64), 0.64);
        assert_eq!(echelle_d_interface(true, 9.0), 2.0);
    }

    /// Le pont lit les CVars de la VM : un `SetCVar` du panneau change la ressource, la valeur
    /// d'usine non (sauf souris et particules, sans autre source).
    #[test]
    fn tsk700_le_pont_suit_set_cvar() {
        let engine = moteur();
        let runtime = crate::gui_bridge::LuaRuntime(std::sync::Arc::new(std::sync::RwLock::new(engine)));
        let mut app = App::new();
        app.insert_resource(runtime.clone())
            .insert_resource(crate::tiles::ViewDistance { radius: 5 })
            .insert_resource(crate::accessibilite::Accessibilite::default())
            .add_systems(Update, pont_cvars_moteur_system);
        app.update();
        assert_eq!(app.world().resource::<crate::tiles::ViewDistance>().radius, 5, "valeur d'usine : pas d'effet");
        {
            let e = runtime.0.read().unwrap();
            e.lua.load("SetCVar('farclip', '177'); SetCVar('useUiScale', '1'); SetCVar('uiScale', '0.8'); SetCVar('mouseSpeed', '1.5'); SetCVar('particleDensity', '0.4')").exec().unwrap();
        }
        app.update();
        assert_eq!(app.world().resource::<crate::tiles::ViewDistance>().radius, 1);
        assert!((app.world().resource::<crate::accessibilite::Accessibilite>().echelle_ui - 0.8).abs() < 1e-4);
        assert!((vitesse_souris() - 1.5).abs() < 1e-4);
        assert!((densite_particules() - 0.4).abs() < 1e-4);
        {
            let e = runtime.0.read().unwrap();
            e.lua.load("SetCVar('useUiScale', '0'); SetCVar('mouseSpeed', 1); SetCVar('particleDensity', 1)").exec().unwrap();
        }
        app.update();
        assert_eq!(app.world().resource::<crate::accessibilite::Accessibilite>().echelle_ui, 1.0);
        assert!((vitesse_souris() - 1.0).abs() < 1e-4);
        assert!((densite_particules() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn tsk700_densite_des_particules() {
        use bevy_hanabi::CpuValue;
        assert_eq!(debit_a_l_echelle(CpuValue::Single(20.0), 0.5), CpuValue::Single(10.0));
        assert_eq!(debit_a_l_echelle(CpuValue::Uniform((4.0, 8.0)), 0.25), CpuValue::Uniform((1.0, 2.0)));
    }

    /// `autoLootDefault` : argent et objets libres, pas le jet en cours ni le verrouille.
    #[test]
    fn tsk700_ramassage_automatique() {
        let objet = |slot, t| LootItem { slot, item_id: 2770, count: 1, display_id: 0, random_suffix: 0, random_property_id: 0, loot_slot_type: t, is_quest_item: false };
        let butin = LootResponse { loot_guid: 7, loot_type: 1, money: 30, items: vec![objet(0, 0), objet(1, 1), objet(2, 3), objet(3, 4)] };
        let c = ramassage_automatique(&butin, true);
        assert!(matches!(c.as_slice(), [WorldCommand::LootMoney, WorldCommand::AutoStoreLootItem(0), WorldCommand::AutoStoreLootItem(3)]), "{} commandes", c.len());
        assert!(ramassage_automatique(&butin, false).is_empty());
    }

    /// `blockTrades`, `autoSelfCast`, `autoClearAFK`.
    #[test]
    fn tsk700_echange_auto_soi_et_absence() {
        assert!(matches!(refus_d_echange(true).as_slice(), [WorldCommand::BusyTrade, WorldCommand::CancelTrade]));
        assert!(refus_d_echange(false).is_empty());
        let (joueur, loup) = (1, 99);
        assert_eq!(cible_du_sort(true, true, Some(loup), true, joueur), joueur, "soin sur un loup cible : sur soi");
        assert_eq!(cible_du_sort(true, true, None, false, joueur), joueur);
        assert_eq!(cible_du_sort(true, false, Some(loup), true, joueur), loup, "sans autoSelfCast : la cible");
        assert_eq!(cible_du_sort(false, true, Some(loup), true, joueur), loup, "sort offensif : la cible");
        assert_eq!(cible_du_sort(true, true, Some(5), false, joueur), 5, "soin sur un allie cible : l'allie");
        assert!(fin_d_absence_voulue(Some(0x2), true, 1.0, 6.0));
        assert!(!fin_d_absence_voulue(Some(0x2), false, 1.0, 6.0), "case decochee");
        assert!(!fin_d_absence_voulue(Some(0x0), true, 1.0, 6.0), "pas absent");
        assert!(!fin_d_absence_voulue(Some(0x2), true, 0.1, 6.0), "immobile");
        assert!(!fin_d_absence_voulue(Some(0x2), true, 1.0, 1.0), "demande recente");
        let e = moteur();
        e.lua.load("SetCVar('autoClearAFK', 1)").exec().unwrap();
        assert!(cvar_vraie(&e.lua, "autoClearAFK"));
        e.lua.load("SetCVar('blockTrades', '0')").exec().unwrap();
        assert!(!cvar_vraie(&e.lua, "blockTrades"));
    }

    /// `Spell.dbc` du client : Soins inferieurs (2050) et Benediction de puissance (19740) visent un
    /// allie, Boule de feu (133) non.
    #[test]
    fn tsk700_sorts_amicaux_de_spell_dbc() {
        use quest3d_plateforme::CheminExt as _;
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let extras: Vec<_> = ["enUS", "frFR", "deDE", "esES", "ruRU"].iter().map(|l| dir.join(l)).filter(|d| d.est_dossier()).collect();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &extras) else { return };
        let Some(dbc) = mpq.read(r"DBFilesClient\Spell.dbc") else { return };
        let s = lire_sorts_amicaux(&dbc).expect("Spell.dbc lisible");
        assert!(s.contains(&2050), "Soins inferieurs");
        assert!(s.contains(&19740), "Benediction de puissance");
        assert!(!s.contains(&133), "Boule de feu");
    }
}
