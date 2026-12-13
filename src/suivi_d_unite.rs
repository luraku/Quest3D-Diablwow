//! TSK-779 / TSK-789 -- suivi d'une unite (`FollowUnit`, `/follow`), comme le client 3.3.5a :
//! il n'y a pas d'ordre serveur, le client rejoint lui-meme l'unite suivie en marchant vers elle
//! (les mouvements partent comme ceux du clavier, `IntentionDeMouvement::avant`).
//!
//! Regles reprises du client :
//! - depart refuse au-dela de la portee de suivi (`CheckInteractDistance(unit, 4)`, 28 metres) :
//!   `ERR_AUTOFOLLOW_TOO_FAR` ; soi-meme ou une unite absente : `ERR_INVALID_FOLLOW_TARGET` ;
//! - au depart `AUTOFOLLOW_BEGIN` (nom), que `AutoFollowStatus` (`ZoneText.lua`) affiche
//!   « Vous suivez X » ; a la fin `AUTOFOLLOW_END` (« Vous ne suivez plus X ») ;
//! - fin du suivi : une touche de deplacement, l'unite disparue ou trop loin, le controle repris
//!   par le serveur (vehicule, trajectoire imposee, cinematique).
//!
//! Approximations (non mesurees sur le client d'origine) : distance de rupture
//! `DISTANCE_DE_RUPTURE`, distance a laquelle on s'arrete derriere l'unite `DISTANCE_D_ARRET`.

use bevy::prelude::*;

use crate::camera_follow::Avatar;

/// `CheckInteractDistance(unit, 4)` (« Follow ») : 28 metres.
pub const PORTEE_DE_SUIVI: f32 = 28.0;
/// Au-dela, l'unite est perdue et le suivi s'arrete (approximation).
pub const DISTANCE_DE_RUPTURE: f32 = 40.0;
/// En deca, on attend sur place (pas de collision avec l'unite suivie).
pub const DISTANCE_D_ARRET: f32 = 2.5;

/// Suivi en cours. `direction` : ou marcher a cette image (unitaire), lue par
/// `follow_camera_system` quand aucune touche de deplacement n'est tenue.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct SuiviDUnite {
    pub guid: Option<u64>,
    pub nom: String,
    pub direction: Option<Vec3>,
}

/// Ce que le suivi fait a cette image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PasDeSuivi {
    /// Marcher dans cette direction (unitaire ; horizontale sauf en vol ou a la nage).
    Avancer(Vec3),
    /// Assez pres : attendre sur place, le suivi continue.
    Attendre,
    /// L'unite est trop loin : fin du suivi.
    Rompre,
}

/// Pas de suivi de `avatar` vers `cible` (positions de scene, en metres).
pub fn pas_de_suivi(avatar: Vec3, cible: Vec3, en_trois_dimensions: bool) -> PasDeSuivi {
    let mut ecart = cible - avatar;
    if !en_trois_dimensions {
        ecart.y = 0.0;
    }
    let distance = ecart.length();
    if distance > DISTANCE_DE_RUPTURE {
        PasDeSuivi::Rompre
    } else if distance <= DISTANCE_D_ARRET {
        PasDeSuivi::Attendre
    } else {
        PasDeSuivi::Avancer(ecart / distance)
    }
}

/// Refus au depart, sous la forme de la chaine globale du FrameXML a afficher.
pub fn refus_au_depart(guid: u64, joueur: Option<u64>, position: Option<(Vec3, Vec3)>) -> Option<&'static str> {
    if guid == 0 || Some(guid) == joueur {
        return Some("ERR_INVALID_FOLLOW_TARGET");
    }
    let Some((avatar, cible)) = position else { return Some("ERR_INVALID_FOLLOW_TARGET") };
    (avatar.distance(cible) > PORTEE_DE_SUIVI).then_some("ERR_AUTOFOLLOW_TOO_FAR")
}

fn texte_global(engine: &quest3d_lua::LuaEngine, cle: &str) -> String {
    engine.lua.globals().get::<Option<String>>(cle).ok().flatten().unwrap_or_else(|| cle.to_string())
}

/// Prend la demande du Lua (`FollowUnit`), tient le suivi et calcule le pas de l'image.
/// Tourne avant `follow_camera_system`, qui applique `SuiviDUnite::direction`.
#[allow(clippy::too_many_arguments)]
pub fn suivre_une_unite_system(
    mut suivi: ResMut<SuiviDUnite>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    controle: Option<Res<crate::settings::ControleDuJoueur>>,
    local_guid: Option<Res<crate::net_shared::LocalPlayerGuid>>,
    tracked: Option<Res<crate::net_entities::TrackedEntities>>,
    avatar_q: Query<&Transform, With<Avatar>>,
    positions: Query<&GlobalTransform, Without<Avatar>>,
    jump_state: Option<Res<crate::camera_follow::PlayerJumpState>>,
) {
    let engine = lua_runtime.as_ref().and_then(|r| r.0.read().ok());
    let avatar = avatar_q.single().ok().map(|t| t.translation);
    let position_de = |guid: u64| {
        tracked.as_ref().and_then(|t| t.0.get(&guid).copied()).and_then(|e| positions.get(e).ok()).map(|t| t.translation())
    };
    let annoncer = |evenement: &str, args: &[&str]| {
        if let Some(engine) = engine.as_deref() {
            crate::gui_host::declencher_evenement_lua(engine, "suivi_d_unite", evenement, args);
        }
    };

    // Demande du Lua.
    let demande = engine.as_deref().and_then(|e| e.state.write().suivi_demande.take());
    if let Some((guid, nom)) = demande {
        let joueur = local_guid.as_ref().map(|g| g.0);
        match refus_au_depart(guid, joueur, avatar.zip(position_de(guid))) {
            Some(cle) => {
                if let Some(engine) = engine.as_deref() {
                    let texte = texte_global(engine, cle);
                    crate::gui_host::declencher_evenement_lua(engine, "suivi_d_unite", "UI_ERROR_MESSAGE", &[texte.as_str()]);
                }
                info!("[suivi] refus de suivre {nom} ({guid:#x}) : {cle}");
            }
            None => {
                if suivi.guid.is_some_and(|g| g != guid) {
                    let nom_ancien = std::mem::take(&mut suivi.nom);
                    annoncer("AUTOFOLLOW_END", &[nom_ancien.as_str()]);
                }
                info!("[suivi] suit {nom} ({guid:#x})");
                annoncer("AUTOFOLLOW_BEGIN", &[nom.as_str()]);
                *suivi = SuiviDUnite { guid: Some(guid), nom, direction: None };
            }
        }
    }

    let Some(guid) = suivi.guid else {
        suivi.direction = None;
        return;
    };
    use crate::keybindings::Action;
    let touche = [Action::MoveForward, Action::MoveBackward, Action::StrafeLeft, Action::StrafeRight]
        .into_iter()
        .any(|a| crate::keybindings::action_pressed(&bindings, &keys, a));
    let controle_pris = controle.as_ref().is_some_and(|c| c.en_vehicule || c.en_trajectoire || c.en_cinematique);
    let en_3d = jump_state.as_ref().is_some_and(|j| j.en_vol || j.nageait);
    let pas = match (avatar, position_de(guid)) {
        _ if touche || controle_pris => PasDeSuivi::Rompre,
        (Some(a), Some(c)) => pas_de_suivi(a, c, en_3d),
        _ => PasDeSuivi::Rompre,
    };
    match pas {
        PasDeSuivi::Avancer(d) => suivi.direction = Some(d),
        PasDeSuivi::Attendre => suivi.direction = None,
        PasDeSuivi::Rompre => {
            info!("[suivi] fin du suivi de {} (touche={touche}, controle pris={controle_pris})", suivi.nom);
            let nom = std::mem::take(&mut suivi.nom);
            *suivi = SuiviDUnite::default();
            annoncer("AUTOFOLLOW_END", &[nom.as_str()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_pas_de_suivi_rejoint_attend_ou_rompt() {
        let a = Vec3::ZERO;
        match pas_de_suivi(a, Vec3::new(10.0, 3.0, 0.0), false) {
            PasDeSuivi::Avancer(d) => assert!((d - Vec3::X).length() < 1e-5, "horizontal au sol : {d:?}"),
            p => panic!("{p:?}"),
        }
        match pas_de_suivi(a, Vec3::new(0.0, 10.0, 0.0), true) {
            PasDeSuivi::Avancer(d) => assert!((d - Vec3::Y).length() < 1e-5, "en vol, vers le haut : {d:?}"),
            p => panic!("{p:?}"),
        }
        assert_eq!(pas_de_suivi(a, Vec3::new(2.0, 0.0, 0.0), false), PasDeSuivi::Attendre);
        assert_eq!(pas_de_suivi(a, Vec3::new(0.0, 50.0, 1.0), false), PasDeSuivi::Attendre, "au sol, la hauteur ne compte pas");
        assert_eq!(pas_de_suivi(a, Vec3::new(DISTANCE_DE_RUPTURE + 1.0, 0.0, 0.0), false), PasDeSuivi::Rompre);
    }

    #[test]
    fn le_depart_est_refuse_comme_le_client() {
        let pres = Some((Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)));
        assert_eq!(refus_au_depart(5, Some(1), pres), None);
        assert_eq!(refus_au_depart(1, Some(1), pres), Some("ERR_INVALID_FOLLOW_TARGET"), "soi-meme");
        assert_eq!(refus_au_depart(0, Some(1), pres), Some("ERR_INVALID_FOLLOW_TARGET"));
        assert_eq!(refus_au_depart(5, Some(1), None), Some("ERR_INVALID_FOLLOW_TARGET"), "unite absente de la scene");
        let loin = Some((Vec3::ZERO, Vec3::new(PORTEE_DE_SUIVI + 1.0, 0.0, 0.0)));
        assert_eq!(refus_au_depart(5, Some(1), loin), Some("ERR_AUTOFOLLOW_TOO_FAR"));
    }

    /// Le systeme entier : demande du Lua, `AUTOFOLLOW_BEGIN`, direction vers l'unite, puis
    /// fin a la touche de deplacement avec `AUTOFOLLOW_END`.
    #[test]
    fn le_systeme_suit_puis_s_arrete_a_la_touche() {
        let mut app = App::new();
        app.init_resource::<SuiviDUnite>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::keybindings::KeyBindings>()
            .init_resource::<crate::gui_bridge::LuaRuntime>()
            .insert_resource(crate::net_shared::LocalPlayerGuid(1))
            .add_systems(Update, suivre_une_unite_system);
        app.world_mut().spawn((Avatar, Transform::default()));
        let cible = app.world_mut().spawn(GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -10.0))).id();
        let mut suivies = crate::net_entities::TrackedEntities::default();
        suivies.0.insert(0xF130_0000_0000_0042, cible);
        app.insert_resource(suivies);
        {
            let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let engine = runtime.0.read().unwrap();
            engine
                .lua
                .load(
                    r#"__suivi = {}
                    local f = CreateFrame("Frame")
                    f:RegisterEvent("AUTOFOLLOW_BEGIN")
                    f:RegisterEvent("AUTOFOLLOW_END")
                    f:SetScript("OnEvent", function(self, ev, nom) __suivi[#__suivi + 1] = ev .. ":" .. tostring(nom) end)"#,
                )
                .exec()
                .unwrap();
            engine.state.write().suivi_demande = Some((0xF130_0000_0000_0042, "Loup".into()));
        }
        app.update();
        let s = app.world().resource::<SuiviDUnite>().clone();
        assert_eq!(s.guid, Some(0xF130_0000_0000_0042));
        let d = s.direction.expect("direction vers l'unite");
        assert!((d - Vec3::NEG_Z).length() < 1e-5, "{d:?}");

        let touche = app.world().resource::<crate::keybindings::KeyBindings>().key_for(crate::keybindings::Action::MoveBackward);
        if let Some(t) = touche {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(t);
            app.update();
            assert_eq!(app.world().resource::<SuiviDUnite>().guid, None, "une touche de deplacement arrete le suivi");
        }
        let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
        let engine = runtime.0.read().unwrap();
        let journal: String = engine.lua.load("return table.concat(__suivi, ',')").eval().unwrap();
        let attendu = if touche.is_some() { "AUTOFOLLOW_BEGIN:Loup,AUTOFOLLOW_END:Loup" } else { "AUTOFOLLOW_BEGIN:Loup" };
        assert_eq!(journal, attendu);
    }
}
