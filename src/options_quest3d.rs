//! TSK-651 / TSK-693 -- les options propres a Quest3D dans le panneau du client.
//!
//! Le FrameXML ne sait regler que des CVars : ses controles d'options lisent
//! et ecrivent `control.cvar` (`BlizzardOptionsPanel_*`). Chaque reglage de
//! Quest3D est donc un CVar `quest3d*` du registre de `quest3d-features`
//! (lecture et ecriture de la ressource Bevy qu'il commande) ; l'addon
//! `Quest3D_Options` batit les panneaux depuis ce registre. Ce module ne
//! garde que l'enregistrement des CVars et le relais du lecteur de musique.

use std::collections::BTreeMap;

use bevy::prelude::*;
use quest3d_features::{nombre, texte_booleen, vrai, CvarFeature, EtatPont, FeatureCvarRegistry, GenreCvar};
use quest3d_lua::mlua::prelude::*;

use crate::music::MusicPlaylist;
use crate::settings::{GraphicFilter, GraphicFilterMode, PlayerMovementSpeed, QuestTrailOption};
use crate::shadows::ShadowSettings;
use crate::sky::{
    GameTimeState, WeatherSettings, WEATHER_TYPE_FINE, WEATHER_TYPE_RAIN, WEATHER_TYPE_SNOW, WEATHER_TYPE_STORM,
};
use crate::tiles::ViewDistance;
use crate::volumetric::VolumetricSettings;

/// Les filtres dans l'ordre de la glissiere.
const FILTRES: [GraphicFilterMode; 6] = [
    GraphicFilterMode::Standard,
    GraphicFilterMode::CartoonCelShading,
    GraphicFilterMode::FantasyVibrant,
    GraphicFilterMode::CinematicRealistic,
    GraphicFilterMode::FilmNoirVintage,
    GraphicFilterMode::StealthShadows,
];

/// Meteo forcee : 0 laisse le serveur decider, puis un cran par type.
// TSK-1322 : pluie battante, tempete de neige, brouillard, tempete de sable et tornade ajoutes a la fin
// (les positions 1 a 4 gardent leur sens pour les reglages enregistres).
// TSK-1341 : tempete blanche ajoutee en dernier.
const METEOS: [u32; 10] = [
    WEATHER_TYPE_FINE,
    WEATHER_TYPE_RAIN,
    WEATHER_TYPE_SNOW,
    WEATHER_TYPE_STORM,
    crate::sky::WEATHER_TYPE_HEAVY_RAIN,
    crate::sky::WEATHER_TYPE_BLIZZARD,
    crate::sky::WEATHER_TYPE_FOG,
    crate::sky::WEATHER_TYPE_SANDSTORM,
    crate::sky::WEATHER_TYPE_TORNADO,
    crate::sky::WEATHER_TYPE_WHITEOUT,
];

fn curseur(min: f32, max: f32, pas: f32, bas: &'static str, haut: &'static str) -> GenreCvar {
    GenreCvar::Curseur { min, max, pas, bas, haut }
}

fn fov_de(world: &mut World) -> Option<f32> {
    let mut q = world.query_filtered::<&Projection, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>();
    q.iter(world).next().and_then(|p| if let Projection::Perspective(pp) = p { Some(pp.fov.to_degrees()) } else { None })
}

/// Les CVars de Quest3D, dans l'ordre d'affichage (glissieres, puis cases).
/// TSK-1049 : sous-panneau de « Quest3D » de chaque reglage (identifiant sans espace, qui sert au
/// nom de cadre ; le titre affiche est dans `Quest3D_Options.lua`). Au plus 7 glissieres et
/// 11 cases par panneau : c'est ce que le conteneur de `VideoOptionsFrame` (428 px) contient.
pub fn sous_panneau(nom: &str, defaut: &'static str) -> &'static str {
    match nom {
        "quest3dViewDistance" | "quest3dDetailRadius" | "quest3dPlacementRadius" | "quest3dDecorsAnimes"
        | "quest3dDecorsAnimesMax" | "quest3dStatueYawFlip" | "quest3dVSync" | "quest3dMaxFps" | "quest3dBackgroundFps" => "Quest3D",
        // TSK-1152 : le preregleur (glissiere) en tete du Rendu ; le filtre graphique va avec le filtre de couleur.
        "quest3dGraphicsPreset" | "quest3dAntiAliasing" | "quest3dSolari" | "quest3dDlss" | "quest3dSSAO" | "quest3dBloom" | "quest3dSharpness"
        | "quest3dRenderScale" | "quest3dSoftShadows" | "quest3dShadows" | "quest3dStaticPass" => "Rendu",
        "quest3dTimeOfDay" | "quest3dWeatherForce" | "quest3dCloudCover" | "quest3dWaterQuality" | "quest3dWaterReflectionLite" | "quest3dVolumetricDensity"
        | "quest3dVolumetric" | "quest3dVolumetricAuto" | "quest3dVolumetricClouds" | "quest3dVolumetricLights" | "quest3dVolumetricLightShadows" | "quest3dDayNight" | "quest3dWeather" => "Monde",
        "quest3dUIAspect" | "quest3dNameplateMode" | "quest3dUIScale" | "quest3dChatFontSize" | "quest3dNameplateEnriched"
        | "quest3dQuestTrail" | "quest3dNpcRoleIcons" | "quest3dGatherArrows" | "quest3dAddonWatch" => "Interface",
        "quest3dRunSpeed" | "quest3dFov" | "quest3dFovMode" | "quest3dActionCamera" | "quest3dCameraLock" | "quest3dCameraShoulder"
        | "quest3dCameraAutoRotate" | "quest3dGamepad" | "quest3dGamepadCameraSpeed" | "quest3dGamepadRumble"
        | "quest3dVueDessus" | "quest3dVueDessusSurvie" | "quest3dVueDessusVisee" => "Camera",
        // TSK-1168 : le rendu des couleurs rejoint les filtres de couleur (le Rendu deborde avec DLSS).
        "quest3dTonemapping" | "quest3dTTS" | "quest3dTTSRate" | "quest3dTranslate" | "quest3dFilter" | "quest3dColorFilter" | "quest3dColorPalette" | "quest3dReduceFlashing" => "Accessibilite",
        // TSK-1428 : le prereglage du direct prend la place de l'encodeur du direct, qui rejoint celui de
        // l'enregistrement (meme choix auto, logiciel, materiel) : le panneau Direct reste a 7 glissieres.
        "quest3dStreamEncoder" => "Video",
        n if n.starts_with("quest3dStream") => "Direct",
        n if n.starts_with("quest3dRecord") => "Video",
        _ => defaut,
    }
}

pub fn registre() -> FeatureCvarRegistry {
    let mut r = FeatureCvarRegistry::default();
    r.ajouter(CvarFeature {
        nom: "quest3dViewDistance",
        libelle: "Distance de vue (tuiles)",
        panneau: "Quest3D",
        genre: curseur(1.0, 16.0, 1.0, "1", "16"),
        lire: |w| w.resource::<ViewDistance>().radius.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<ViewDistance>().radius = (n.round() as i32).clamp(1, 16);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dDetailRadius",
        libelle: "Rayon du terrain fin (tuiles)",
        panneau: "Quest3D",
        genre: curseur(0.0, 16.0, 1.0, "0 = tout fin", "16"),
        lire: |_| crate::tiles::rayon_de_detail().to_string(),
        ecrire: |_, v| {
            if let Some(n) = nombre(v) {
                crate::tiles::RAYON_DE_DETAIL.store((n.round() as i32).clamp(0, 16), std::sync::atomic::Ordering::Relaxed);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dPlacementRadius",
        libelle: "Rayon des batiments et doodads (tuiles)",
        panneau: "Quest3D",
        genre: curseur(1.0, 16.0, 1.0, "1", "16"),
        lire: |_| crate::tiles::rayon_des_placements().to_string(),
        ecrire: |_, v| {
            if let Some(n) = nombre(v) {
                crate::tiles::RAYON_DES_PLACEMENTS.store((n.round() as i32).clamp(1, 16), std::sync::atomic::Ordering::Relaxed);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dDecorsAnimes",
        libelle: "Decors animes (moulins, drapeaux)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| if w.resource::<crate::decors_animes::DecorsAnimes>().actif { "1".into() } else { "0".into() },
        ecrire: |w, v| w.resource_mut::<crate::decors_animes::DecorsAnimes>().actif = v != "0",
    })
    .ajouter(CvarFeature {
        nom: "quest3dDecorsAnimesMax",
        libelle: "Decors animes a la fois",
        panneau: "Quest3D",
        genre: curseur(0.0, 128.0, 8.0, "0", "128"),
        lire: |w| w.resource::<crate::decors_animes::DecorsAnimes>().plafond.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::decors_animes::DecorsAnimes>().plafond = n.round().clamp(0.0, 128.0) as usize;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dRunSpeed",
        libelle: "Vitesse de course",
        panneau: "Quest3D",
        genre: curseur(7.0, 80.0, 1.0, "7", "80"),
        lire: |w| format!("{}", w.resource::<PlayerMovementSpeed>().run_speed.round() as i32),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                let n = n.clamp(7.0, 80.0);
                let mut vitesse = w.resource_mut::<PlayerMovementSpeed>();
                vitesse.run_speed = n;
                vitesse.walk_speed = n / 2.8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dFov",
        libelle: "Champ de vision",
        panneau: "Quest3D",
        genre: curseur(30.0, 120.0, 5.0, "30", "120"),
        lire: |w| format!("{}", w.get_resource::<crate::ecran_large::ChampDeVision>().map(|c| c.degres).or_else(|| fov_de(w)).unwrap_or(60.0).round() as i32),
        ecrire: |w, v| {
            let Some(n) = nombre(v) else { return };
            // TSK-970 : la ressource fait foi (le systeme applique, horizontal ou vertical) ; la
            // projection est aussi ecrite tout de suite pour les tests sans systeme.
            if let Some(mut c) = w.get_resource_mut::<crate::ecran_large::ChampDeVision>() {
                c.degres = n.clamp(30.0, 120.0);
            }
            let mut q = w.query_filtered::<&mut Projection, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>();
            if let Some(mut p) = q.iter_mut(w).next() {
                if let Projection::Perspective(pp) = &mut *p {
                    pp.fov = n.clamp(30.0, 120.0).to_radians();
                }
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dFovMode",
        libelle: "Champ de vision mesure a l'horizontale",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::ecran_large::ChampDeVision>().horizontal),
        ecrire: |w, v| w.resource_mut::<crate::ecran_large::ChampDeVision>().horizontal = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dUIAspect",
        libelle: "Interface : format au plus (fenetre, 16:9, 16:10)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Fenetre", "16:10"),
        lire: |w| w.resource::<crate::ecran_large::FormatDeLInterface>().0.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::ecran_large::FormatDeLInterface>().0 = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dFilter",
        libelle: "Filtre graphique",
        panneau: "Quest3D",
        genre: curseur(0.0, 5.0, 1.0, "Standard", "Ombres"),
        lire: |w| {
            let f = w.resource::<GraphicFilter>().0;
            FILTRES.iter().position(|x| *x == f).unwrap_or(0).to_string()
        },
        ecrire: |w, v| {
            if let Some(f) = nombre(v).and_then(|n| FILTRES.get(n.round().max(0.0) as usize)) {
                w.resource_mut::<GraphicFilter>().0 = *f;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dAntiAliasing",
        libelle: "Anticrenelage",
        panneau: "Quest3D",
        genre: curseur(0.0, 5.0, 1.0, "Aucun", "SMAA"),
        lire: |w| w.resource::<crate::settings::AntiCrenelage>().0.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::settings::AntiCrenelage>().0 = n.round().clamp(0.0, 5.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dSSAO",
        libelle: "Occlusion ambiante (SSAO)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Off", "Eleve"),
        lire: |w| w.resource::<crate::settings::PostTraitement>().ssao.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::settings::PostTraitement>().ssao = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        // TSK-1167 : sans effet hors variante pc-rt ou sans carte a ray queries (raison au journal, [rt]).
        nom: "quest3dSolari",
        libelle: "Lumiere RT (lancer de rayons, carte RTX ou RDNA2+)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.get_resource::<crate::settings::LumiereRt>().is_some_and(|l| l.0)),
        ecrire: |w, v| w.insert_resource(crate::settings::LumiereRt(vrai(v))),
    })
    .ajouter(CvarFeature {
        // TSK-1168 : sans effet hors variante pc-rt-dlss, NVIDIA RTX sous Vulkan (raison au journal, [dlss]).
        nom: "quest3dDlss",
        libelle: "DLSS (NVIDIA RTX, Vulkan) : auto, DLAA, qualite, equilibre, performance",
        panneau: "Quest3D",
        genre: curseur(0.0, 5.0, 1.0, "Coupe", "Performance"),
        lire: |w| w.get_resource::<crate::settings::DlssVoulu>().map_or(0, |d| d.0).to_string(),
        ecrire: |w, v| w.insert_resource(crate::settings::DlssVoulu(nombre(v).map_or(0, |n| n.round().clamp(0.0, 5.0) as u8))),
    })
    .ajouter(CvarFeature {
        nom: "quest3dBloom",
        libelle: "Halo lumineux (bloom)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Off", "Marque"),
        lire: |w| w.resource::<crate::settings::PostTraitement>().bloom.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::settings::PostTraitement>().bloom = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dTonemapping",
        libelle: "Rendu des couleurs (fidele, AgX, Tony, epaule)",
        panneau: "Quest3D",
        genre: curseur(0.0, 3.0, 1.0, "Fidele", "Epaule"),
        lire: |w| w.resource::<crate::settings::PostTraitement>().tonemapping.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::settings::PostTraitement>().tonemapping = n.round().clamp(0.0, 3.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dSoftShadows",
        libelle: "Ombres douces",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::settings::PostTraitement>().ombres_douces > 0),
        ecrire: |w, v| w.resource_mut::<crate::settings::PostTraitement>().ombres_douces = u8::from(vrai(v)),
    })
    .ajouter(CvarFeature {
        nom: "quest3dTimeOfDay",
        libelle: "Heure du jour",
        panneau: "Quest3D",
        genre: curseur(0.0, 23.0, 1.0, "0h", "23h"),
        lire: |w| format!("{}", (w.resource::<GameTimeState>().time_of_day_secs / 3600.0) as i32 % 24),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<GameTimeState>().time_of_day_secs = n.round().clamp(0.0, 23.0) * 3600.0;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dWeatherForce",
        libelle: "Meteo forcee",
        panneau: "Quest3D",
        genre: curseur(0.0, 10.0, 1.0, "Serveur", "Tempete blanche"),
        lire: |w| {
            let m = w.resource::<WeatherSettings>();
            let n = if m.manual_override { METEOS.iter().position(|t| *t == m.manual_type).map_or(0, |i| i + 1) } else { 0 };
            n.to_string()
        },
        ecrire: |w, v| {
            let Some(n) = nombre(v) else { return };
            let mut meteo = w.resource_mut::<WeatherSettings>();
            match METEOS.get((n.round() as usize).wrapping_sub(1)) {
                Some(t) => {
                    meteo.manual_override = true;
                    meteo.manual_type = *t;
                    meteo.manual_grade = if *t == WEATHER_TYPE_FINE { 0.0 } else { 1.0 };
                }
                None => meteo.manual_override = false,
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dNameplateMode",
        libelle: "Plaques de nom",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Client", "Aucune"),
        lire: |w| {
            let m = *w.resource::<crate::nameplates::NameplateMode>();
            crate::nameplates::NameplateMode::TOUS.iter().position(|x| *x == m).unwrap_or(0).to_string()
        },
        ecrire: |w, v| {
            if let Some(m) = nombre(v).and_then(|n| crate::nameplates::NameplateMode::TOUS.get(n.round().max(0.0) as usize)) {
                *w.resource_mut::<crate::nameplates::NameplateMode>() = *m;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dNameplateEnriched",
        libelle: "Plaques enrichies (menace, incantation, debuffs)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::nameplates::PlaquesEnrichies>().0),
        ecrire: |w, v| w.resource_mut::<crate::nameplates::PlaquesEnrichies>().0 = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dActionCamera",
        libelle: "Camera d'action",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::camera_follow::CameraDAction>().active),
        ecrire: |w, v| w.resource_mut::<crate::camera_follow::CameraDAction>().active = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dCameraLock",
        libelle: "Camera d'action : verrouillage sur la cible",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::camera_follow::CameraDAction>().verrouillage),
        ecrire: |w, v| w.resource_mut::<crate::camera_follow::CameraDAction>().verrouillage = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dCameraShoulder",
        libelle: "Camera d'action : decalage d'epaule",
        panneau: "Quest3D",
        genre: curseur(-1.0, 1.0, 0.1, "Gauche", "Droite"),
        lire: |w| format!("{:.1}", w.resource::<crate::camera_follow::CameraDAction>().epaule),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::camera_follow::CameraDAction>().epaule = n.clamp(-1.0, 1.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dCameraAutoRotate",
        libelle: "Camera d'action : retour derriere l'avatar",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::camera_follow::CameraDAction>().auto_rotation),
        ecrire: |w, v| w.resource_mut::<crate::camera_follow::CameraDAction>().auto_rotation = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dQuestTrail",
        libelle: "Fil d'Ariane des quetes",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<QuestTrailOption>().0),
        ecrire: |w, v| w.resource_mut::<QuestTrailOption>().0 = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dNpcRoleIcons",
        libelle: "Icones de role des PNJ",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::role_icons::RoleIconsOption>().0),
        ecrire: |w, v| w.resource_mut::<crate::role_icons::RoleIconsOption>().0 = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dGatherArrows",
        libelle: "Fleches sur les noeuds de recolte",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::noeuds_recolte::FlechesRecolteOption>().0),
        ecrire: |w, v| w.resource_mut::<crate::noeuds_recolte::FlechesRecolteOption>().0 = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dStatueYawFlip",
        libelle: "Demi-tour des statues (heuristique)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |_| texte_booleen(crate::placements::STATUE_YAW_FLIP.load(std::sync::atomic::Ordering::Relaxed)),
        ecrire: |_, v| crate::placements::STATUE_YAW_FLIP.store(vrai(v), std::sync::atomic::Ordering::Relaxed),
    })
    .ajouter(CvarFeature {
        nom: "quest3dTTS",
        libelle: "Synthese vocale (arret, voix du systeme, piper)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Arret", "Piper"),
        lire: |w| w.resource::<crate::tts::Tts>().mode.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                let mut t = w.resource_mut::<crate::tts::Tts>();
                t.mode = n.round().clamp(0.0, 2.0) as u8;
                if t.mode == 0 {
                    t.arreter();
                }
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dTTSRate",
        libelle: "Synthese vocale : debit",
        panneau: "Quest3D",
        genre: curseur(0.5, 2.0, 0.1, "Lent", "Rapide"),
        lire: |w| format!("{:.1}", w.resource::<crate::tts::Tts>().debit),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::tts::Tts>().debit = n.clamp(0.3, 3.0);
            }
        },
    });
    // TSK-1002 : la traduction n'existe qu'avec la feature `traduction`.
    #[cfg(feature = "traduction")]
    r.ajouter(CvarFeature {
        nom: "quest3dTranslate",
        libelle: "Traduction des textes du serveur (arret, glossaire, glossaire + service)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Arret", "Service"),
        lire: |w| w.resource::<crate::traduction::Traduction>().mode.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::traduction::Traduction>().mode = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    });
    r.ajouter(CvarFeature {
        nom: "quest3dRenderScale",
        libelle: "Echelle de rendu de la scene (interface native)",
        panneau: "Quest3D",
        genre: curseur(0.5, 1.0, 0.05, "50 %", "100 %"),
        lire: |w| format!("{:.2}", w.resource::<crate::resolution::ResolutionDeRendu>().echelle),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::resolution::ResolutionDeRendu>().echelle = n.clamp(0.25, 1.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dSharpness",
        libelle: "Nettete (RCAS)",
        panneau: "Quest3D",
        genre: curseur(0.0, 1.0, 0.1, "0", "1"),
        lire: |w| format!("{:.1}", w.resource::<crate::resolution::ResolutionDeRendu>().nettete),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::resolution::ResolutionDeRendu>().nettete = n.clamp(0.0, 1.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dColorFilter",
        libelle: "Filtre de couleur (aucun ; correction deuteranopie, protanopie, tritanopie ; simulation x3)",
        panneau: "Quest3D",
        genre: curseur(0.0, 6.0, 1.0, "Aucun", "Simulation"),
        lire: |w| w.resource::<crate::accessibilite::Accessibilite>().filtre.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::accessibilite::Accessibilite>().filtre = n.round().clamp(0.0, 6.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dUIScale",
        libelle: "Echelle de l'interface",
        panneau: "Quest3D",
        genre: curseur(0.5, 2.0, 0.1, "50 %", "200 %"),
        lire: |w| format!("{:.1}", w.resource::<crate::accessibilite::Accessibilite>().echelle_ui),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::accessibilite::Accessibilite>().echelle_ui = n.clamp(0.5, 2.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dChatFontSize",
        libelle: "Taille des polices du chat et des bulles",
        panneau: "Quest3D",
        genre: curseur(10.0, 24.0, 1.0, "10", "24"),
        lire: |w| format!("{}", w.resource::<crate::accessibilite::Accessibilite>().taille_chat.round() as i32),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::accessibilite::Accessibilite>().taille_chat = n.round().clamp(8.0, 32.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dColorPalette",
        libelle: "Couleurs de reaction (standard, bleu/orange, rouge/vert vif)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Standard", "Rouge/vert"),
        lire: |w| w.resource::<crate::accessibilite::Accessibilite>().palette.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::accessibilite::Accessibilite>().palette = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dReduceFlashing",
        libelle: "Reduire les clignotements",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::accessibilite::Accessibilite>().reduire_clignotement),
        ecrire: |w, v| w.resource_mut::<crate::accessibilite::Accessibilite>().reduire_clignotement = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dGamepad",
        libelle: "Manette",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::manette::Manette>().active),
        ecrire: |w, v| w.resource_mut::<crate::manette::Manette>().active = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dGamepadCameraSpeed",
        libelle: "Manette : vitesse de la camera",
        panneau: "Quest3D",
        genre: curseur(0.5, 6.0, 0.5, "Lente", "Rapide"),
        lire: |w| format!("{:.1}", w.resource::<crate::manette::Manette>().vitesse_camera),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::manette::Manette>().vitesse_camera = n.clamp(0.2, 10.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dGamepadRumble",
        libelle: "Manette : vibration sur les degats recus",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::manette::Manette>().vibration),
        ecrire: |w, v| w.resource_mut::<crate::manette::Manette>().vibration = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dAddonWatch",
        libelle: "Recharger un addon des que ses fichiers changent",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::rechargement::SurveillanceDesAddons>().active),
        ecrire: |w, v| {
            let mut s = w.resource_mut::<crate::rechargement::SurveillanceDesAddons>();
            s.active = vrai(v);
            if !s.active {
                s.empreintes.clear();
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dVSync",
        libelle: "Synchronisation verticale (non, oui, adaptative)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Non", "Adaptative"),
        lire: |w| w.resource::<crate::cadence::Cadence>().vsync.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::cadence::Cadence>().vsync = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dMaxFps",
        libelle: "Images par seconde au plus (0 : sans limite)",
        panneau: "Quest3D",
        genre: curseur(0.0, 240.0, 10.0, "0", "240"),
        lire: |w| w.resource::<crate::cadence::Cadence>().max_fps.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::cadence::Cadence>().max_fps = n.round().clamp(0.0, 1000.0) as u32;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dBackgroundFps",
        libelle: "Images par seconde en arriere-plan (0 : comme au premier plan)",
        panneau: "Quest3D",
        genre: curseur(0.0, 60.0, 5.0, "0", "60"),
        lire: |w| w.resource::<crate::cadence::Cadence>().fond_fps.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::cadence::Cadence>().fond_fps = n.round().clamp(0.0, 240.0) as u32;
            }
        },
    });
    // TSK-1002 : le direct n'existe qu'avec la feature `direct`.
    #[cfg(feature = "direct")]
    r.ajouter(CvarFeature {
        // TSK-1428 : prereglage (0 leger 540p, 1 equilibre 720p, 2 qualite 1080p, 3 personnalise) ;
        // ecrit les reglages fins ci-dessous, lu d'apres eux.
        nom: "quest3dStreamPreset",
        libelle: "Direct : prereglage (leger, equilibre, qualite, personnalise)",
        panneau: "Quest3D",
        genre: curseur(0.0, 3.0, 1.0, "Leger", "Perso"),
        lire: |w| w.resource::<crate::diffusion::Diffusion>().reglages.prereglage().numero().to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                let p = crate::diffusion::Prereglage::depuis_le_numero(n.round().clamp(0.0, 3.0) as u8);
                p.appliquer(&mut w.resource_mut::<crate::diffusion::Diffusion>().reglages);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamFps",
        libelle: "Direct : images par seconde",
        panneau: "Quest3D",
        genre: curseur(15.0, 60.0, 15.0, "15", "60"),
        lire: |w| w.resource::<crate::diffusion::Diffusion>().reglages.cadence.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::diffusion::Diffusion>().reglages.cadence = n.round().clamp(1.0, 60.0) as u32;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamResolution",
        libelle: "Direct : hauteur de l'image (p)",
        panneau: "Quest3D",
        genre: curseur(360.0, 1080.0, 120.0, "360p", "1080p"),
        lire: |w| w.resource::<crate::diffusion::Diffusion>().reglages.hauteur.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::diffusion::Diffusion>().reglages.hauteur = n.round().clamp(120.0, 2160.0) as u32;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamBitrate",
        libelle: "Direct : debit video (kbit/s)",
        panneau: "Quest3D",
        genre: curseur(500.0, 8000.0, 250.0, "500", "8000"),
        lire: |w| w.resource::<crate::diffusion::Diffusion>().reglages.debit_kbps.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::diffusion::Diffusion>().reglages.debit_kbps = n.round().clamp(200.0, 20_000.0) as u32;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamAudio",
        libelle: "Direct : son (aucun, silence, capture)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Aucun", "Capture"),
        lire: |w| w.resource::<crate::diffusion::Diffusion>().reglages.son.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::diffusion::Diffusion>().reglages.son = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamMic",
        libelle: "Direct : micro",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::diffusion::Diffusion>().reglages.audio.micro),
        ecrire: |w, v| w.resource_mut::<crate::diffusion::Diffusion>().reglages.audio.micro = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamGameAudio",
        libelle: "Direct : son du jeu",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::diffusion::Diffusion>().reglages.audio.jeu),
        ecrire: |w, v| w.resource_mut::<crate::diffusion::Diffusion>().reglages.audio.jeu = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamMicVolume",
        libelle: "Direct : volume du micro",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 0.1, "0", "200 %"),
        lire: |w| format!("{:.1}", w.resource::<crate::diffusion::Diffusion>().reglages.audio.gain_micro),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::diffusion::Diffusion>().reglages.audio.gain_micro = n.clamp(0.0, 2.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamGameVolume",
        libelle: "Direct : volume du jeu",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 0.1, "0", "200 %"),
        lire: |w| format!("{:.1}", w.resource::<crate::diffusion::Diffusion>().reglages.audio.gain_jeu),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::diffusion::Diffusion>().reglages.audio.gain_jeu = n.clamp(0.0, 2.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dStreamEncoder",
        libelle: "Direct : encodeur (auto, logiciel, materiel)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Auto", "Materiel"),
        lire: |w| w.resource::<crate::diffusion::Diffusion>().reglages.encodeur.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::diffusion::Diffusion>().reglages.encodeur = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    });
    r.ajouter(CvarFeature {
        nom: "quest3dRecordFps",
        libelle: "Video : images par seconde",
        panneau: "Quest3D",
        genre: curseur(15.0, 60.0, 15.0, "15", "60"),
        lire: |w| w.resource::<crate::enregistrement_video::Enregistrement>().cadence.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::enregistrement_video::Enregistrement>().cadence = n.round().clamp(1.0, 120.0) as u32;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dRecordQuality",
        libelle: "Video : qualite (crf, 0 = sans perte)",
        panneau: "Quest3D",
        genre: curseur(0.0, 51.0, 1.0, "0", "51"),
        lire: |w| w.resource::<crate::enregistrement_video::Enregistrement>().qualite.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::enregistrement_video::Enregistrement>().qualite = n.round().clamp(0.0, 51.0) as u32;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dRecordEncoder",
        libelle: "Video : encodeur (auto, logiciel, materiel)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Auto", "Materiel"),
        lire: |w| w.resource::<crate::enregistrement_video::Enregistrement>().encodeur.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::enregistrement_video::Enregistrement>().encodeur = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dRecordResolution",
        libelle: "Video : resolution (fenetre, 720p, 1080p)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Fenetre", "1080p"),
        lire: |w| w.resource::<crate::enregistrement_video::Enregistrement>().resolution.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::enregistrement_video::Enregistrement>().resolution = n.round().clamp(0.0, 2.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dRecordAudio",
        libelle: "Video : son (peripherique QUEST3D_RECORD_AUDIO)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<crate::enregistrement_video::Enregistrement>().audio),
        ecrire: |w, v| w.resource_mut::<crate::enregistrement_video::Enregistrement>().audio = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dShadows",
        libelle: "Ombres",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<ShadowSettings>().directional_shadows_enabled),
        ecrire: |w, v| {
            let v = vrai(v);
            let mut ombres = w.resource_mut::<ShadowSettings>();
            ombres.directional_shadows_enabled = v;
            ombres.texel_snapping_enabled = v;
            ombres.blob_shadows_enabled = false;
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dVolumetric",
        libelle: "Eclairage volumetrique",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<VolumetricSettings>().enabled),
        ecrire: |w, v| w.resource_mut::<VolumetricSettings>().enabled = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dVolumetricDensity",
        libelle: "Brouillard en volume : densite",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 0.1, "Aucun", "Dense"),
        lire: |w| format!("{:.1}", w.resource::<VolumetricSettings>().densite),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<VolumetricSettings>().densite = n.clamp(0.0, 3.0);
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dVolumetricAuto",
        libelle: "Volumetrique : coupe sous 60 i/s",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<VolumetricSettings>().auto),
        ecrire: |w, v| w.resource_mut::<VolumetricSettings>().auto = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dVolumetricClouds",
        libelle: "Nuages volumetriques",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<VolumetricSettings>().nuages),
        ecrire: |w, v| w.resource_mut::<VolumetricSettings>().nuages = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dCloudCover",
        libelle: "Couverture nuageuse",
        panneau: "Quest3D",
        genre: curseur(0.0, 1.0, 0.1, "Ciel clair", "Couvert"),
        lire: |w| format!("{:.1}", w.resource::<VolumetricSettings>().couverture),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<VolumetricSettings>().couverture = n.clamp(0.0, 1.0);
            }
        },
    })
    // TSK-743 : flammes proches qui eclairent le brouillard en volume (0 = aucune, defaut).
    .ajouter(CvarFeature {
        nom: "quest3dVolumetricLights",
        libelle: "Volumetrique : flammes proches",
        panneau: "Quest3D",
        genre: curseur(0.0, 6.0, 1.0, "Aucune", "6"),
        lire: |w| w.resource::<VolumetricSettings>().lumieres.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<VolumetricSettings>().lumieres = n.round().clamp(0.0, 6.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        nom: "quest3dVolumetricLightShadows",
        libelle: "Volumetrique : ombres des flammes",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<VolumetricSettings>().ombres_des_lumieres),
        ecrire: |w, v| w.resource_mut::<VolumetricSettings>().ombres_des_lumieres = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dWaterQuality",
        libelle: "Eau (plate, vagues, profondeur, reflets)",
        panneau: "Quest3D",
        genre: curseur(0.0, 3.0, 1.0, "Plate", "Reflets"),
        lire: |w| w.resource::<crate::water::QualiteDeLEau>().0.to_string(),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<crate::water::QualiteDeLEau>().0 = n.round().clamp(0.0, 3.0) as u8;
            }
        },
    })
    .ajouter(CvarFeature {
        // TSK-1323 : reflet de l'eau econome (coche par defaut) : en qualite 3, pas de miroir des decors ; decoche : miroir.
        nom: "quest3dWaterReflectionLite",
        libelle: "Eau econome : sans miroir des decors (plus fluide)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.get_resource::<crate::reflet_d_eau::RefletAllege>().is_none_or(|r| r.0)),
        ecrire: |w, v| w.insert_resource(crate::reflet_d_eau::RefletAllege(vrai(v))),
    })
    .ajouter(CvarFeature {
        nom: "quest3dDayNight",
        libelle: "Cycle jour/nuit",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<GameTimeState>().enabled),
        ecrire: |w, v| w.resource_mut::<GameTimeState>().enabled = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dWeather",
        libelle: "Particules de meteo",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<WeatherSettings>().particles_enabled),
        ecrire: |w, v| w.resource_mut::<WeatherSettings>().particles_enabled = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dMusic",
        libelle: "Musique d'ambiance",
        panneau: "Musique",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<MusicPlaylist>().enabled),
        ecrire: |w, v| w.resource_mut::<MusicPlaylist>().enabled = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dMusicShuffle",
        libelle: "Lecture aleatoire",
        panneau: "Musique",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.resource::<MusicPlaylist>().shuffle),
        ecrire: |w, v| w.resource_mut::<MusicPlaylist>().set_shuffle(vrai(v)),
    })
    .ajouter(CvarFeature {
        nom: "quest3dMusicVolume",
        libelle: "Volume",
        panneau: "Musique",
        genre: curseur(0.0, 100.0, 5.0, "0", "100"),
        lire: |w| format!("{}", (w.resource::<MusicPlaylist>().volume * 100.0).round() as i32),
        ecrire: |w, v| {
            if let Some(n) = nombre(v) {
                w.resource_mut::<MusicPlaylist>().volume = (n / 100.0).clamp(0.0, 1.0);
            }
        },
    });
    // TSK-1060 : preregleur graphique (0 libre, 1 classique, 2 moderne TSK-1152). Passer a 1 ou 2 ecrit
    // ses valeurs dans les CVars (`prereglage_classique`), appliquees et enregistrees par le pont.
    r.ajouter(CvarFeature {
        nom: "quest3dGraphicsPreset",
        libelle: "Preregleur (libre, classique : jeu d'origine et fluide, moderne : tous les effets)",
        panneau: "Quest3D",
        genre: curseur(0.0, 2.0, 1.0, "Libre", "Moderne"),
        lire: |w| w.get_resource::<crate::prereglage_classique::PrereglageGraphique>().map_or(0, |p| p.0).to_string(),
        ecrire: |w, v| {
            let n = nombre(v).map_or(0, |n| n.round().clamp(0.0, 2.0) as u8);
            w.insert_resource(crate::prereglage_classique::PrereglageGraphique(n));
        },
    });
    // TSK-1060 etape 4 : passe statique des decors (fusion par conteneur et materiau).
    r.ajouter(CvarFeature {
        nom: "quest3dStaticPass",
        libelle: "Passe statique des decors (fusion, beaucoup moins d'entites ; decors poses ensuite)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.get_resource::<crate::passe_statique::PasseStatique>().is_some_and(|p| p.0)),
        ecrire: |w, v| w.insert_resource(crate::passe_statique::PasseStatique(vrai(v))),
    });
    // TSK-1158 : personnages joueurs HD de Forever (`QUEST3D_FOREVER`) quand ils existent.
    r.ajouter(CvarFeature {
        nom: "quest3dPersonnagesHd",
        libelle: "Personnages HD de Forever (sinon ceux du client 3.3.5a)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.get_resource::<crate::personnages_hd::PersonnagesHd>().is_some_and(|p| p.0)),
        ecrire: |w, v| w.insert_resource(crate::personnages_hd::PersonnagesHd(vrai(v))),
    });
    // TSK-1439 : vue du dessus facon Diablo, en jeu libre (touche F6) et en survie (par defaut,
    // sauf Android et Steam Deck).
    r.ajouter(CvarFeature {
        nom: "quest3dVueDessus",
        libelle: "Vue du dessus facon Diablo (jeu libre)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.get_resource::<quest3d_vue_dessus::VueDessus>().is_some_and(|v| v.choix_libre)),
        ecrire: |w, v| w.get_resource_or_insert_with(crate::vue_dessus::nouvelle).choix_libre = vrai(v),
    })
    .ajouter(CvarFeature {
        nom: "quest3dVueDessusSurvie",
        libelle: "Vue du dessus facon Diablo (survie)",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.get_resource::<quest3d_vue_dessus::VueDessus>().is_some_and(|v| v.choix_survie)),
        ecrire: |w, v| w.get_resource_or_insert_with(crate::vue_dessus::nouvelle).choix_survie = vrai(v),
    })
    // TSK-1439 E2 : visee assistee au stick droit en vue du dessus (decision 6 : active par defaut).
    .ajouter(CvarFeature {
        nom: "quest3dVueDessusVisee",
        libelle: "Vue du dessus : visee assistee a la manette",
        panneau: "Quest3D",
        genre: GenreCvar::Booleen,
        lire: |w| texte_booleen(w.get_resource::<quest3d_vue_dessus::VueDessus>().is_none_or(|v| v.visee_assistee)),
        ecrire: |w, v| w.get_resource_or_insert_with(crate::vue_dessus::nouvelle).visee_assistee = vrai(v),
    });
    // TSK-1049 : 67 reglages sur un seul panneau debordaient en bas de la fenetre.
    for c in &mut r.0 {
        c.panneau = sous_panneau(c.nom, c.panneau);
    }
    r
}

#[derive(Default)]
pub struct EtatOptions {
    pont: EtatPont,
    /// Ce qui est affiche dans le panneau « Musique ».
    affiche: Option<(String, String, bool)>,
    /// TSK-1060 : valeur du preregleur au passage precedent (aucune avant l'amorce).
    prereglage: Option<u8>,
}

/// Monte l'addon `Quest3D_Options` une fois `VideoOptionsFrame` present, puis
/// recopie vers le monde chaque CVar du registre qui change (persiste dans
/// `quest3d/cvars.json`) et relaie le lecteur de musique.
pub fn options_quest3d_system(world: &mut World, mut etat: Local<EtatOptions>) {
    let Some(runtime) = world.get_resource::<crate::gui_bridge::LuaRuntime>().cloned() else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let lua = &engine.lua;
    if world.get_resource::<FeatureCvarRegistry>().is_none() {
        world.insert_resource(registre());
    }
    let registre = world.resource::<FeatureCvarRegistry>().clone();
    let chemin = quest3d_features::chemin_des_cvars();

    if !etat.pont.amorce {
        let pret = lua
            .load("return VideoOptionsFrame ~= nil and OptionsFrame_AddCategory ~= nil and VideoOptionsPanel_Okay ~= nil")
            .eval::<bool>()
            .unwrap_or(false);
        if !pret {
            return;
        }
        let enregistrees: BTreeMap<String, String> = quest3d_features::charger(chemin.as_deref());
        // TSK-1436 : sur un Steam Deck, le preregleur Steam Deck pour les CVars que le joueur n'a pas
        // choisis, avant l'amorce : le panneau les affiche, rien n'est enregistre.
        let deck = crate::steamdeck::valeurs_a_appliquer(crate::steamdeck::est_steam_deck(), &enregistrees);
        if !deck.is_empty() {
            let n = crate::steamdeck::appliquer(world, &registre, &deck);
            info!("[options] preregleur Steam Deck ({n} reglages non choisis par le joueur)");
        }
        quest3d_features::amorcer(world, lua, &registre, &enregistrees, &mut etat.pont);
        let indisponibles = crate::socle::options_indisponibles(world.get_resource::<crate::socle::SocleGraphique>());
        if !indisponibles.is_empty() {
            info!("[options] grisees par le socle : {indisponibles:?}");
        }
        if let Err(e) = quest3d_features::publier_avec_indisponibles(lua, &registre, &indisponibles) {
            warn!("[options] registre non publie : {e}");
        }
        let profil = world
            .get_resource::<crate::gui_host::BagsUiConfig>()
            .map(|c| c.profile.clone())
            .unwrap_or_else(|| "wotlk-stock".into());
        match crate::gui_host::load_compiled_file(lua, "Interface/AddOns/Quest3D_Options/Quest3D_Options.lua", &profil) {
            Ok(()) => info!("[options] addon Quest3D_Options monte ({} CVars)", registre.0.len()),
            Err(e) => warn!("[options] addon Quest3D_Options en echec : {e}"),
        }
    }

    // TSK-1060 : preregleur classique de la session (`--solo`, `--graphismes classique`), applique une
    // fois apres l'amorce, sans toucher aux valeurs enregistrees.
    if world.remove_resource::<crate::prereglage_classique::ClassiquePourLaSession>().is_some() {
        let appliques = crate::prereglage_classique::appliquer_au_monde(world, &registre);
        info!("[options] preregleur classique pour la session ({} reglages)", appliques.len());
    }
    // Passage du CVar `quest3dGraphicsPreset` a classique (1) ou moderne (2) : ses valeurs vont aux CVars.
    let prereglage = world.get_resource::<crate::prereglage_classique::PrereglageGraphique>().map_or(0, |p| p.0);
    // TSK-1158 : au premier passage aussi : le lanceur peut avoir choisi 1 ou 2 (onglet Essentiel).
    if etat.prereglage.is_none_or(|avant| avant != prereglage) {
        let valeurs = match prereglage {
            1 => Some(("classique", crate::prereglage_classique::PREREGLAGE_CLASSIQUE.to_vec())),
            // TSK-1160 C03 : selon la gamme de la carte (Solari, DLSS sur une RTX qui les accepte).
            2 => Some(("moderne", crate::socle::prereglage_moderne(world.get_resource::<crate::socle::SocleGraphique>()))),
            _ => None,
        };
        if let Some((nom, valeurs)) = valeurs {
            match crate::prereglage_classique::ecrire_dans_les_cvars(lua, &valeurs) {
                Ok(()) => info!("[options] preregleur {nom} ecrit dans les CVars"),
                Err(e) => warn!("[options] preregleur {nom} : {e}"),
            }
        }
    }
    etat.prereglage = Some(prereglage);

    // Commandes des boutons du lecteur.
    if let Ok(Some(commande)) = lua.globals().get::<Option<String>>("__QUEST3D_MUSIQUE__") {
        let _ = lua.globals().set("__QUEST3D_MUSIQUE__", LuaNil);
        let dossier = lua.globals().get::<Option<String>>("__QUEST3D_MUSIQUE_DOSSIER__").ok().flatten();
        let mut musique = world.resource_mut::<MusicPlaylist>();
        match commande.as_str() {
            "precedent" => musique.back_requested = true,
            "suivant" => musique.skip_requested = true,
            "lecture" => {
                // Depuis un arret, repartir sur un nouveau morceau plutot que
                // de reprendre une piste qui n'existe plus (cf. settings_native).
                if musique.stopped {
                    musique.stopped = false;
                    musique.skip_requested = true;
                } else {
                    musique.paused = !musique.paused;
                }
            }
            "arret" => {
                musique.stopped = true;
                musique.paused = false;
            }
            "relire" => {
                if let Some(d) = dossier {
                    musique.directory = d;
                }
                musique.rescan();
            }
            _ => {}
        }
        info!("[options] musique : {commande}");
    }

    // Etat du lecteur, reecrit seulement quand il change.
    let musique = world.resource::<MusicPlaylist>();
    let piste = format!("En cours : {}", musique.current_track.clone().unwrap_or_else(|| "aucune piste".into()));
    let statut = if musique.zone_driven {
        format!("Zone : {}", musique.zone_label.clone().unwrap_or_else(|| "?".into()))
    } else {
        musique.status.clone()
    };
    let affiche = (piste, statut, musique.zone_driven);
    if etat.affiche.as_ref() != Some(&affiche) {
        // Le dossier n'est pose qu'au premier affichage : ensuite le champ
        // appartient a la frappe du joueur.
        let dossier = etat.affiche.is_none().then(|| musique.directory.clone());
        if let Ok(f) = lua.globals().get::<LuaFunction>("Quest3D_Options_AfficherMusique") {
            if let Err(e) = f.call::<()>((affiche.0.clone(), affiche.1.clone(), dossier, affiche.2)) {
                warn!("[options] affichage musique : {e}");
            }
            etat.affiche = Some(affiche);
        }
    }

    // Recopie des CVars modifies vers les ressources, puis persistance.
    let changes = quest3d_features::recopier(world, lua, &registre, &mut etat.pont);
    if !changes.is_empty() {
        let mut enregistrees = quest3d_features::charger(chemin.as_deref());
        for (nom, valeur) in changes {
            info!("[options] {nom} = {valeur}");
            enregistrees.insert(nom, valeur);
        }
        quest3d_features::enregistrer(chemin.as_deref(), &enregistrees);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chaque filtre a sa place sur la glissiere, et la place 0 est le rendu
    /// standard (valeur par defaut du CVar).
    #[test]
    fn les_filtres_ont_chacun_un_cran() {
        assert_eq!(FILTRES[0], GraphicFilterMode::Standard);
        for (i, f) in FILTRES.iter().enumerate() {
            assert_eq!(FILTRES.iter().position(|x| x == f), Some(i));
        }
    }

    /// TSK-1049 : chaque reglage est dans un sous-panneau connu, et aucun panneau ne depasse ce que
    /// son conteneur contient (7 glissieres a gauche, 11 cases a droite).
    #[test]
    fn tsk1049_les_reglages_tiennent_dans_leurs_sous_panneaux() {
        let connus = ["Quest3D", "Rendu", "Monde", "Interface", "Camera", "Accessibilite", "Direct", "Video", "Musique"];
        let mut par: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
        for c in &registre().0 {
            assert!(connus.contains(&c.panneau), "{} : panneau inconnu {}", c.nom, c.panneau);
            let e = par.entry(c.panneau).or_default();
            match c.genre {
                GenreCvar::Curseur { .. } => e.0 += 1,
                GenreCvar::Booleen => e.1 += 1,
            }
        }
        for (p, (glissieres, cases)) in &par {
            assert!(*glissieres <= 7 && *cases <= 11, "{p} : {glissieres} glissieres, {cases} cases");
        }
        assert!(par.len() >= 8, "sous-panneaux : {par:?}");
    }

    /// TSK-1160 C02 : une option refusee par le socle est grisee dans le vrai panneau, avec sa raison
    /// au libelle et a l'infobulle ; les autres restent actives.
    #[test]
    fn tsk1160_les_options_refusees_par_la_carte_sont_grisees() {
        use crate::gui_host::{init_ui_family, UiFamily};
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        init_ui_family(&engine, UiFamily::GameMenu, "wotlk-stock").expect("menu");
        let e = quest3d_socle::Entree {
            nom: "RTX".into(),
            vendor: 0x10DE,
            type_de_carte: quest3d_socle::TypeDeCarte::Dediee,
            backend: quest3d_socle::Backend::Vulkan,
            os: "windows",
            capacites_brutes: [quest3d_socle::Capacite::RayQuery].into(),
        };
        let socle = crate::socle::SocleGraphique(quest3d_socle::Socle::depuis(e, false, false));
        let indisponibles = crate::socle::options_indisponibles(Some(&socle));
        quest3d_features::publier_avec_indisponibles(&engine.lua, &registre(), &indisponibles).expect("registre");
        crate::gui_host::load_compiled_file(&engine.lua, "Interface/AddOns/Quest3D_Options/Quest3D_Options.lua", "wotlk-stock").expect("addon");
        let (rt_actif, rt_libelle, rt_bulle, dlss_actif, ssao_actif): (bool, String, String, bool, bool) = engine
            .lua
            .load(
                r#"
                local rt, dlss, ssao = Quest3DRenduPanelquest3dSolari, Quest3DRenduPanelquest3dDlss, Quest3DRenduPanelquest3dSSAO
                return rt:IsEnabled() == 1 or rt:IsEnabled() == true, tostring(Quest3DRenduPanelquest3dSolariText:GetText()), tostring(rt.tooltipText),
                    dlss:IsEnabled() == 1 or dlss:IsEnabled() == true, ssao:IsEnabled() == 1 or ssao:IsEnabled() == true
            "#,
            )
            .eval()
            .expect("controles");
        let diag: String = engine.lua.load(r#"
            local n = 0 for _, d in ipairs(Quest3D_GetFeatureCvars()) do if d.disabledReason then n = n + 1 end end
            local rt = Quest3DRenduPanelquest3dSolari
            return "raisons=" .. n .. " rt.disabledReason=" .. tostring(rt.disabledReason) .. " IsEnabled=" .. tostring(rt:IsEnabled()) .. " parent=" .. tostring(rt:GetParent():GetName())
        "#).eval().unwrap_or_else(|e| format!("diag : {e}"));
        eprintln!("[tsk1160] {diag} libelle={rt_libelle} bulle={rt_bulle}");
        assert!(!rt_actif, "Lumiere RT doit etre grisee sur un binaire standard");
        assert!(rt_libelle.contains("version sans lancer de rayons"), "libelle : {rt_libelle}");
        assert!(rt_bulle.starts_with("Indisponible : "), "infobulle : {rt_bulle}");
        assert!(!dlss_actif, "DLSS doit etre grise sur un binaire standard");
        assert!(ssao_actif, "la SSAO ne depend pas du socle");
        // Titre d'une glissiere grisee : le nom court sur une ligne (le titre complet debordait sur le
        // panneau, capture du 2026-11-22), la raison dans l'infobulle.
        let (dlss_titre, dlss_bulle): (String, String) = engine
            .lua
            .load("return tostring(Quest3DRenduPanelquest3dDlssText:GetText()), tostring(Quest3DRenduPanelquest3dDlss.tooltipText)")
            .eval()
            .expect("dlss");
        assert_eq!(dlss_titre, "DLSS |cff808080(indisponible)|r");
        assert_eq!(dlss_bulle, "Indisponible : version sans DLSS (build pc-rt-dlss)");
    }

    /// TSK-1049 C02 : avec le vrai `VideoOptionsFrame` et la geometrie resolue, chaque controle de
    /// chaque panneau Quest3D reste dans le conteneur des panneaux (pas de debordement en bas).
    #[test]
    fn tsk1049_aucun_controle_ne_deborde_du_conteneur() {
        use crate::gui_host::{init_ui_family, mount_ui_family_avec_geometrie, UiFamily};
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        engine.state.write().player.exists = true;
        init_ui_family(&engine, UiFamily::GameMenu, "wotlk-stock").expect("menu");
        quest3d_features::publier(&engine.lua, &registre()).expect("registre");
        crate::gui_host::load_compiled_file(&engine.lua, "Interface/AddOns/Quest3D_Options/Quest3D_Options.lua", "wotlk-stock").expect("addon");
        let ids = ["Quest3D", "Rendu", "Monde", "Interface", "Camera", "Accessibilite", "Direct", "Video", "Musique"];
        for id in ids {
            let cadre = if id == "Quest3D" { "Quest3DOptionsPanel".to_string() } else { format!("Quest3D{id}Panel") };
            engine.lua.load(format!("VideoOptionsFrame:Show(); for _, n in ipairs({{ {} }}) do local f = _G[n] if f then f:Hide() end end; {cadre}:Show()",
                ids.iter().map(|i| if *i == "Quest3D" { "'Quest3DOptionsPanel'".into() } else { format!("'Quest3D{i}Panel'") }).collect::<Vec<_>>().join(", "))).exec().expect(&cadre);
            let mut gui = quest3d_gui::GuiState::default();
            let ecran = quest3d_gui::Rect { x: 0.0, y: 0.0, w: 1280.0, h: 720.0 };
            mount_ui_family_avec_geometrie(&engine, &mut gui, UiFamily::GameMenu, ecran).expect("montage");
            let (n, hors): (u32, String) = engine.lua.load(format!(r#"
                local c = VideoOptionsFramePanelContainer
                local bas, haut, droite = c:GetBottom(), c:GetTop(), c:GetRight()
                local n, hors = 0, {{}}
                for _, k in ipairs({{ {cadre}:GetChildren() }}) do
                    local b, t = k:GetBottom(), k:GetTop()
                    if b and t then
                        n = n + 1
                        if b < bas - 0.5 or t > haut + 0.5 then hors[#hors + 1] = (k:GetName() or "?") .. " " .. b .. ".." .. t end
                    end
                    -- 2026-11-07 : le libelle d'une case (texte mesure) reste aussi dans le conteneur, a droite.
                    local l = k:GetName() and _G[k:GetName() .. "Text"]
                    if l and k:GetObjectType() == "CheckButton" and l:GetText() and l:GetLeft() then
                        local fin = l:GetLeft() + math.min(l:GetStringWidth(), l:GetWidth() > 0 and l:GetWidth() or math.huge)
                        if fin > droite + 0.5 then hors[#hors + 1] = k:GetName() .. "Text a droite " .. fin .. " > " .. droite .. " (largeur " .. l:GetWidth() .. ", texte " .. l:GetStringWidth() .. ", conteneur " .. c:GetWidth() .. ")" end
                    end
                end
                -- 2026-11-07 : deux libelles de cases ne se chevauchent pas (un libelle de plusieurs lignes).
                local libelles = {{}}
                for _, k in ipairs({{ {cadre}:GetChildren() }}) do
                    local l = k:GetObjectType() == "CheckButton" and k:GetName() and _G[k:GetName() .. "Text"]
                    if l and l:GetTop() and l:GetText() then libelles[#libelles + 1] = l end
                end
                for i = 1, #libelles do for j = i + 1, #libelles do
                    local a, b = libelles[i], libelles[j]
                    local ha = a:GetStringHeight() local hb = b:GetStringHeight()
                    local ab, bb = a:GetTop() - ha, b:GetTop() - hb
                    if a:GetLeft() == b:GetLeft() and a:GetTop() > bb + 0.5 and b:GetTop() > ab + 0.5 then
                        hors[#hors + 1] = a:GetName() .. " chevauche " .. b:GetName()
                    end
                end end
                return n, table.concat(hors, ", ") .. " | conteneur " .. tostring(bas) .. ".." .. tostring(haut)
            "#)).eval().expect("geometrie");
            assert!(n > 0, "{cadre} : aucun controle place");
            assert!(hors.starts_with(" |"), "{cadre} deborde : {hors}");
        }
    }

    /// C05 (TSK-651) : les 14 CVars (et le mode des plaques, TSK-692) de l'ancien panneau sont au registre, et
    /// chacun s'amorce depuis les ressources puis revient a sa valeur.
    #[test]
    #[cfg(all(feature = "direct", feature = "traduction"))]
    fn les_cvars_du_panneau_font_l_aller_retour() {
        let r = registre();
        let noms: Vec<&str> = r.0.iter().map(|c| c.nom).collect();
        assert_eq!(
            noms,
            [
                "quest3dViewDistance", "quest3dDetailRadius", "quest3dPlacementRadius", "quest3dDecorsAnimes", "quest3dDecorsAnimesMax", "quest3dRunSpeed", "quest3dFov", "quest3dFovMode", "quest3dUIAspect", "quest3dFilter", "quest3dAntiAliasing", "quest3dSSAO", "quest3dSolari", "quest3dDlss", "quest3dBloom", "quest3dTonemapping", "quest3dSoftShadows", "quest3dTimeOfDay",
                "quest3dWeatherForce", "quest3dNameplateMode", "quest3dNameplateEnriched", "quest3dActionCamera", "quest3dCameraLock", "quest3dCameraShoulder", "quest3dCameraAutoRotate", "quest3dQuestTrail", "quest3dNpcRoleIcons", "quest3dGatherArrows", "quest3dStatueYawFlip", "quest3dTTS", "quest3dTTSRate", "quest3dTranslate", "quest3dRenderScale", "quest3dSharpness", "quest3dColorFilter", "quest3dUIScale", "quest3dChatFontSize", "quest3dColorPalette", "quest3dReduceFlashing", "quest3dGamepad", "quest3dGamepadCameraSpeed", "quest3dGamepadRumble", "quest3dAddonWatch", "quest3dVSync", "quest3dMaxFps", "quest3dBackgroundFps", "quest3dStreamPreset", "quest3dStreamFps", "quest3dStreamResolution", "quest3dStreamBitrate", "quest3dStreamAudio", "quest3dStreamMic", "quest3dStreamGameAudio", "quest3dStreamMicVolume", "quest3dStreamGameVolume", "quest3dStreamEncoder", "quest3dRecordFps", "quest3dRecordQuality", "quest3dRecordEncoder", "quest3dRecordResolution", "quest3dRecordAudio", "quest3dShadows", "quest3dVolumetric", "quest3dVolumetricDensity", "quest3dVolumetricAuto", "quest3dVolumetricClouds", "quest3dCloudCover", "quest3dVolumetricLights", "quest3dVolumetricLightShadows", "quest3dWaterQuality", "quest3dWaterReflectionLite", "quest3dDayNight",
                "quest3dWeather", "quest3dMusic", "quest3dMusicShuffle", "quest3dMusicVolume", "quest3dGraphicsPreset", "quest3dStaticPass", "quest3dPersonnagesHd", "quest3dVueDessus", "quest3dVueDessusSurvie", "quest3dVueDessusVisee",
            ]
        );
        let mut w = World::new();
        w.insert_resource(ViewDistance::default());
        w.insert_resource(PlayerMovementSpeed::default());
        w.insert_resource(GraphicFilter::default());
        w.insert_resource(crate::settings::AntiCrenelage::default());
        w.insert_resource(crate::settings::PostTraitement::default());
        w.insert_resource(crate::enregistrement_video::Enregistrement::default());
        #[cfg(feature = "direct")]
        w.insert_resource(crate::diffusion::Diffusion::default());
        w.insert_resource(crate::cadence::Cadence::default());
        w.insert_resource(crate::rechargement::SurveillanceDesAddons::default());
        w.insert_resource(crate::accessibilite::Accessibilite::default());
        w.insert_resource(crate::resolution::ResolutionDeRendu::default());
        w.insert_resource(crate::decors_animes::DecorsAnimes::default());
        w.insert_resource(crate::tts::Tts::default());
        w.insert_resource(crate::water::QualiteDeLEau::default());
        #[cfg(feature = "traduction")]
        w.insert_resource(crate::traduction::Traduction::default());
        w.insert_resource(crate::manette::Manette::default());
        w.insert_resource(crate::ecran_large::ChampDeVision::default());
        w.insert_resource(crate::ecran_large::FormatDeLInterface::default());
        w.insert_resource(crate::nameplates::PlaquesEnrichies::default());
        w.insert_resource(crate::camera_follow::CameraDAction::default());
        w.insert_resource(QuestTrailOption::default());
        w.insert_resource(crate::role_icons::RoleIconsOption::default());
        w.insert_resource(crate::noeuds_recolte::FlechesRecolteOption::default());
        w.insert_resource(ShadowSettings::default());
        w.insert_resource(VolumetricSettings::default());
        w.insert_resource(GameTimeState::default());
        w.insert_resource(WeatherSettings::default());
        w.insert_resource(MusicPlaylist::default());
        w.insert_resource(crate::nameplates::NameplateMode::default());
        for c in &r.0 {
            let avant = (c.lire)(&mut w);
            (c.ecrire)(&mut w, &avant);
            assert_eq!((c.lire)(&mut w), avant, "{}", c.nom);
        }
        (r.get("quest3dWeatherForce").unwrap().ecrire)(&mut w, "3");
        assert_eq!((r.get("quest3dWeatherForce").unwrap().lire)(&mut w), "3");
        // TSK-1148 : le fil d'Ariane est coupe par defaut.
        assert_eq!((r.get("quest3dQuestTrail").unwrap().lire)(&mut w), "0");
        // TSK-758 C06 : 1 par defaut, bascule 0/1 en cours de partie, lue en chaine.
        let icones = r.get("quest3dNpcRoleIcons").unwrap();
        assert_eq!((icones.lire)(&mut w), "1");
        (icones.ecrire)(&mut w, "0");
        assert!(!w.resource::<crate::role_icons::RoleIconsOption>().0);
        assert_eq!((icones.lire)(&mut w), "0");
        (icones.ecrire)(&mut w, "1");
        assert!(w.resource::<crate::role_icons::RoleIconsOption>().0);
        let fleches = r.get("quest3dGatherArrows").unwrap();
        assert_eq!((fleches.lire)(&mut w), "1");
        (fleches.ecrire)(&mut w, "0");
        assert!(!w.resource::<crate::noeuds_recolte::FlechesRecolteOption>().0);
        (fleches.ecrire)(&mut w, "1");
        assert_eq!((fleches.lire)(&mut w), "1");
        (r.get("quest3dTimeOfDay").unwrap().ecrire)(&mut w, "14");
        assert_eq!((r.get("quest3dTimeOfDay").unwrap().lire)(&mut w), "14");
    }
}
