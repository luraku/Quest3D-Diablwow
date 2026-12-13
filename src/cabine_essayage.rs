//! TSK-1420 -- cabine d'essayage (`DressUpFrame`, `DressUpModel`).
//!
//! Ctrl + clic gauche sur un objet ou un lien : `HandleModifiedItemClick` (FrameXML) -> `DressUpItemLink` ->
//! `DressUpModel:TryOn(lien)`, qui note l'essai dans `LuaGameState::cabines` (quest3d-lua, `api/cabine.rs`).
//! `model_widget` alloue au widget sa camera hors ecran et un clone de l'avatar ; ce systeme prend ensuite la main
//! sur ce clone : il recharge le personnage avec l'equipement porte, remplace par les objets essayes (ou retire par
//! `Undress()`), compose sa peau avec ces pieces (`CharSections`, `ItemDisplayInfo`), pose les armes essayees aux
//! mains, et tourne le modele selon `DressUpModel.rotation` (boutons de rotation de `ModelFrames`, `SetRotation`).

use std::collections::HashMap;

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;

use crate::char_composite::{AvatarCompositeSkinState, CharSectionsIndex, ItemDisplayInfoIndex};
use crate::m2_loader::{HumanoidExtraInfo, M2ModelCache};
use crate::model_widget::{ApercuModele, ModelPreviewLayers, ModelPreviewRoot};
use crate::net_movement::LocalPlayerAppearance;

/// Marque la racine d'un apercu tenu par la cabine : `model_widget` ne la resynchronise plus sur l'avatar et ne la
/// fait plus tourner seule.
#[derive(Component)]
pub struct ApercuCabine;

/// Emplacement d'equipement (0..=18) d'un type d'inventaire (`InventoryType`) visible sur le modele.
pub fn emplacement_d_essai(inventaire: u32) -> Option<usize> {
    Some(match inventaire {
        1 => 0,
        3 => 2,
        4 => 3,
        5 | 20 => 4,
        6 => 5,
        7 => 6,
        8 => 7,
        9 => 8,
        10 => 9,
        16 => 14,
        13 | 17 | 21 => 15,
        14 | 22 | 23 => 16,
        15 | 25 | 26 => 17,
        19 => 18,
        _ => return None,
    })
}

/// L'equipement montre : celui porte (ou rien apres `Undress()`), puis chaque essai a son emplacement, dans l'ordre.
/// Une arme a deux mains libere la main gauche.
pub fn equipement_essaye(porte: [Option<u32>; 19], deshabille: bool, essais: &[(u32, u32)]) -> [Option<u32>; 19] {
    let mut equipement = if deshabille { [None; 19] } else { porte };
    for &(affichage, inventaire) in essais {
        let Some(case) = emplacement_d_essai(inventaire) else { continue };
        equipement[case] = Some(affichage).filter(|&a| a > 0);
        if inventaire == 17 {
            equipement[16] = None;
        }
    }
    equipement
}

/// Rotation de la racine pour une rotation FrameXML : 0 montre la face a la camera (l'avant du M2, +X, tourne vers +Z).
pub fn rotation_de_la_racine(rotation: f32) -> Quat {
    Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2 + rotation)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn cabine_essayage_system(
    mut commands: Commands,
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    couches: Res<ModelPreviewLayers>,
    mut racines: Query<(Entity, &ApercuModele, &ModelPreviewRoot, &mut Transform, Option<&Children>, Has<ApercuCabine>)>,
    cache: Option<ResMut<M2ModelCache>>,
    apparence: Res<LocalPlayerAppearance>,
    peau: Option<Res<AvatarCompositeSkinState>>,
    sections: Option<Res<CharSectionsIndex>>,
    affichages: Option<Res<ItemDisplayInfoIndex>>,
    noms: Option<Res<crate::net_entities::NameCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut appliquees: Local<HashMap<String, (u32, Entity)>>,
) {
    let Some(lua) = lua else { return };
    let Ok(moteur) = lua.0.read() else { return };
    let cabines = moteur.state.read().cabines.clone();
    if cabines.is_empty() {
        return;
    }
    let mut cache = cache;
    for (nom, cabine) in &cabines {
        let Some(&couche) = couches.0.get(nom) else {
            appliquees.remove(nom);
            continue;
        };
        let Some((racine, _, pose, mut transform, enfants, tenue)) = racines.iter_mut().find(|r| r.1.couche == couche) else { continue };
        if !tenue {
            commands.entity(racine).insert(ApercuCabine);
        }
        let rotation = moteur
            .lua
            .load(format!("local m = _G[{nom:?}] return m and m.rotation or 0.61"))
            .eval::<f32>()
            .unwrap_or(0.61);
        transform.rotation = rotation_de_la_racine(rotation);

        if appliquees.get(nom) == Some(&(cabine.revision, racine)) {
            continue;
        }
        let Some(cache) = cache.as_deref_mut() else { return };
        // Equipement porte : celui que montre l'avatar (atlas compose), a defaut celui de la liste des personnages.
        let porte = peau.as_ref().filter(|p| p.composite_material.is_some()).map(|p| p.last_equipped_display_ids).unwrap_or_else(|| {
            let mut e = [None; 19];
            for (case, &(affichage, _)) in apparence.initial_equipment.iter().enumerate().take(19) {
                e[case] = Some(affichage).filter(|&a| a > 0);
            }
            e
        });
        let essais: Vec<(u32, u32)> = cabine
            .essais
            .iter()
            .filter_map(|entree| {
                cache
                    .objets_dbc
                    .get(entree)
                    .map(|o| (o.display_id, o.emplacement))
                    .or_else(|| noms.as_ref().and_then(|n| n.items.get(entree)).map(|i| (i.display_id, i.inventory_type)))
            })
            .collect();
        let equipement = equipement_essaye(porte, cabine.deshabille, &essais);
        let extra = HumanoidExtraInfo {
            race_id: apparence.race,
            sex_id: apparence.gender,
            skin_id: apparence.skin,
            face_id: apparence.face,
            hair_style_id: apparence.hair_style,
            hair_color_id: apparence.hair_color,
            facial_hair_id: apparence.facial_hair,
            equipped_display_ids: equipement,
            cape_display_id: equipement[14],
            ..Default::default()
        };
        let Some((charge, _, m2, _)) = cache.load_animated_character(apparence.race, apparence.gender, Some(&extra), &mut meshes, &mut materials, &mut images) else {
            warn!("[cabine] {nom} : personnage introuvable (race {}, genre {})", apparence.race, apparence.gender);
            appliquees.insert(nom.clone(), (cabine.revision, racine));
            continue;
        };
        let atlas = match (cache.mpq_set.as_deref(), sections.as_deref(), affichages.as_deref()) {
            (Some(mpq), Some(s), Some(a)) => crate::char_composite::build_character_composite_atlas(mpq, s, a, &apparence, &equipement),
            _ => None,
        };
        let peau_essayee = atlas.map(|image| {
            materials.add(StandardMaterial {
                base_color_texture: Some(images.add(image)),
                perceptual_roughness: 0.9,
                metallic: 0.0,
                reflectance: 0.2,
                cull_mode: None,
                ..default()
            })
        });

        for enfant in enfants.into_iter().flat_map(|e| e.iter()) {
            if let Ok(mut c) = commands.get_entity(enfant) {
                c.try_despawn();
            }
        }
        let calque = RenderLayers::layer(couche);
        let base = Transform::from_rotation(pose.rotation).with_translation(-pose.centre);
        let mut parties = 0;
        for (idx, (mesh, materiau)) in charge.parts.iter().enumerate() {
            let corps = charge.part_texture_types.get(idx).copied().flatten().map(|t| matches!(t, 1 | 11 | 12 | 13)).unwrap_or(idx == 0);
            let materiau = match (&peau_essayee, corps && !charge.hd) {
                (Some(m), true) => m.clone(),
                _ => materiau.clone(),
            };
            let statique = cache.static_variant_of(mesh, &mut meshes);
            let id = commands.spawn((Mesh3d(statique), MeshMaterial3d(materiau), base, calque.clone())).id();
            commands.entity(racine).add_child(id);
            parties += 1;
        }
        // Armes aux mains (points d'attache 1 main droite, 2 main gauche, 0 bouclier), dans la pose de repos.
        for (case, attaches) in [(15usize, [1u32, 1]), (16, [2, 0])] {
            let Some(affichage) = equipement[case] else { continue };
            let bouclier = cache.item_display_index.as_ref().and_then(|i| i.get_weapon_art(affichage)).is_some_and(|(m, _)| m.to_lowercase().contains("shield"));
            let attache = if bouclier { attaches[1] } else { attaches[0] };
            let Some(point) = m2.attachments.iter().find(|a| a.id == attache) else { continue };
            let Some(arme) = crate::avatar_equipment::instancier_arme_publique(&mut commands, cache, affichage, &mut meshes, &mut materials, &mut images) else { continue };
            let position = Transform::from_translation(Vec3::from_array(point.position));
            commands.entity(arme).insert((base * position, calque.clone()));
            commands.entity(racine).add_child(arme);
            parties += 1;
        }
        info!("[cabine] {nom} : {} essais, deshabille {}, {parties} parties", cabine.essais.len(), cabine.deshabille);
        appliquees.insert(nom.clone(), (cabine.revision, racine));
    }
}

/// Les parties d'arme heritent la couche de rendu de leur racine : `instancier_arme` les cree sans couche.
pub fn couches_des_armes_essayees_system(
    mut commands: Commands,
    racines: Query<(&RenderLayers, &Children), With<ApercuCabine>>,
    enfants: Query<&Children>,
    sans_couche: Query<(), (With<Mesh3d>, Without<RenderLayers>)>,
) {
    for (calque, directs) in &racines {
        let mut pile: Vec<Entity> = directs.iter().collect();
        while let Some(e) = pile.pop() {
            if sans_couche.contains(e) {
                commands.entity(e).insert(calque.clone());
            }
            if let Ok(c) = enfants.get(e) {
                pile.extend(c.iter());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_essai_remplace_l_emplacement_et_deshabiller_vide_le_reste() {
        let mut porte = [None; 19];
        porte[4] = Some(100); // torse
        porte[15] = Some(200); // main droite
        porte[16] = Some(300); // main gauche
        // Une robe (20) va au torse ; une arme a deux mains (17) libere la main gauche.
        let e = equipement_essaye(porte, false, &[(111, 20), (222, 17)]);
        assert_eq!((e[4], e[15], e[16]), (Some(111), Some(222), None));
        // Deshabille, puis une chemise (4) : seule la chemise reste.
        let e = equipement_essaye(porte, true, &[(44, 4)]);
        assert_eq!(e.iter().flatten().copied().collect::<Vec<_>>(), vec![44]);
        assert_eq!(e[3], Some(44));
        // Un anneau (11) ne se voit pas : rien ne change.
        assert_eq!(equipement_essaye(porte, false, &[(9, 11)]), porte);
        // Le dernier essai d'un emplacement l'emporte.
        assert_eq!(equipement_essaye(porte, false, &[(1, 1), (2, 1)])[0], Some(2));
    }

    /// Le vrai `DressUpFrame` du client, monte sans fenetre : Ctrl + clic gauche sur un lien (`HandleModifiedItemClick`)
    /// ouvre la cabine et essaie l'objet ; les boutons de rotation tournent le modele ; « Reinitialiser » rhabille ;
    /// `Undress()` deshabille ; Maj + clic n'essaie rien.
    #[test]
    fn tsk1420_la_cabine_du_client_s_ouvre_au_ctrl_clic() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        use crate::gui_host::UiFamily;
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        crate::gui_host::init_ui_family(&engine, UiFamily::DressUp, "wotlk-stock").expect("famille DressUp");
        let present: bool = engine.lua.load("return DressUpFrame ~= nil and DressUpModel ~= nil and HandleModifiedItemClick ~= nil").eval().unwrap();
        if !present {
            eprintln!("DressUpFrame absent (QUEST3D_MPQ_CLIENT ?) : test saute");
            return;
        }
        let essai = |code: &str| -> String {
            match engine.lua.load(code).exec() {
                Ok(()) => String::new(),
                Err(e) => e.to_string(),
            }
        };
        let vrai = |code: &str| engine.lua.load(code).eval::<bool>().unwrap();
        let lien = "|cff1eff00|Hitem:2575:0:0:0:0:0:0:0:0|h[Chemise rouge]|h|r";
        assert!(!vrai("return DressUpFrame:IsShown()"));

        // Maj + clic gauche : lien de discussion, pas d'essai (sans boite de saisie ouverte, le lien ne s'insere pas).
        assert_eq!(essai("ChatEdit_InsertLink = ChatEdit_InsertLink or function() return false end"), "");
        assert_eq!(essai(&format!("__QUEST3D_MODS__.shift = true __QUEST3D_BOUTON__ = 'LeftButton' HandleModifiedItemClick({lien:?}) __QUEST3D_MODS__.shift = false")), "");
        assert!(!vrai("return DressUpFrame:IsShown()"), "Maj + clic n'ouvre pas la cabine");

        // Ctrl + clic gauche : la cabine s'ouvre et l'objet est essaye.
        assert_eq!(essai(&format!("__QUEST3D_MODS__.ctrl = true __QUEST3D_BOUTON__ = 'LeftButton' __r = HandleModifiedItemClick({lien:?})")), "");
        assert!(vrai("return __r == true"), "HandleModifiedItemClick rend vrai pour l'essayage");
        assert!(vrai("return DressUpFrame:IsShown()"), "la cabine s'ouvre");
        let cabine = || engine.state.read().cabines.get("DressUpModel").cloned().unwrap_or_default();
        assert_eq!(cabine().essais, vec![2575]);

        // Rotation : `Model_OnLoad` pose 0.61, chaque bouton tourne de 0.03.
        let rotation = || engine.lua.load("return DressUpModel.rotation").eval::<f32>().unwrap();
        let depart = rotation();
        assert!((depart - 0.61).abs() < 1e-4, "rotation de depart {depart}");
        assert_eq!(essai("DressUpModelRotateLeftButton:Click('LeftButton')"), "");
        assert!((rotation() - (depart - 0.03)).abs() < 1e-4, "a gauche : {}", rotation());
        assert_eq!(essai("DressUpModelRotateRightButton:Click('LeftButton') DressUpModelRotateRightButton:Click('LeftButton')"), "");
        assert!((rotation() - (depart + 0.03)).abs() < 1e-4, "a droite : {}", rotation());

        // Deshabiller, puis Reinitialiser (bouton du client) : l'equipement porte revient.
        assert_eq!(essai("DressUpModel:Undress()"), "");
        assert!(cabine().deshabille && cabine().essais.is_empty());
        assert_eq!(essai("DressUpFrameResetButton:Click('LeftButton')"), "", "Reinitialiser");
        assert!(!cabine().deshabille && cabine().essais.is_empty(), "{:?}", cabine());
        // Fermer.
        assert_eq!(essai("DressUpFrameCancelButton:Click('LeftButton')"), "");
        assert!(!vrai("return DressUpFrame:IsShown()"));
    }

    #[test]
    fn la_rotation_zero_montre_la_face() {
        // L'avant du M2 (+X, apres le passage en Y haut) doit regarder la camera (+Z).
        let face = rotation_de_la_racine(0.0) * Vec3::X;
        assert!((face - Vec3::Z).length() < 1e-5, "{face:?}");
        // Tourner a droite puis a gauche du meme pas revient au depart.
        let q = rotation_de_la_racine(0.61 + 0.03 - 0.03);
        assert!(q.angle_between(rotation_de_la_racine(0.61)) < 1e-5);
    }
}
