//! TSK-194 -- Affichage visuel des équipements portés sur le modèle 3D du personnage
//! (Armes et boucliers attachés aux points d'attache squelettiques du modèle M2 natif,
//! ou du GLB baké en mode `bake`).

use bevy::prelude::*;

use crate::camera_follow::AvatarModelRoot;
use crate::net_entities::{NameCache, PlayerStats};

/// IDs officiels des points d'attachement M2 Blizzard (WotLK 3.3.5a). TSK-259.
/// Source: WoWWiki / wowdev.wiki/M2#Attachments
#[allow(dead_code, non_snake_case)]
pub mod M2AttachmentId {
    pub const SHIELD_BUCKLER: u32 = 0;          // Main gauche (bouclier rondache)
    pub const HAND_RIGHT: u32 = 1;              // Main droite (arme principale)
    pub const HAND_LEFT: u32 = 2;              // Main gauche (arme secondaire / bouclier)
    pub const ELBOW_RIGHT: u32 = 3;
    pub const ELBOW_LEFT: u32 = 4;
    pub const SHOULDER_RIGHT: u32 = 5;
    pub const SHOULDER_LEFT: u32 = 6;
    pub const KNEE_RIGHT: u32 = 7;
    pub const KNEE_LEFT: u32 = 8;
    pub const HIP_RIGHT: u32 = 9;
    pub const HIP_LEFT: u32 = 10;
    pub const HELM: u32 = 11;                   // Casque
    pub const BACK: u32 = 12;                   // Cape / dos
    pub const SHOULDER_FLAP_RIGHT: u32 = 13;
    pub const SHOULDER_FLAP_LEFT: u32 = 14;
    pub const CHEST_BLOOD_FRONT: u32 = 15;
    pub const CHEST_BLOOD_BACK: u32 = 16;
    pub const BREATH: u32 = 17;
    pub const PLAYER_NAME: u32 = 18;            // Nameplate
    pub const BASE: u32 = 19;                   // Anneau de sélection au sol
    pub const HEAD: u32 = 20;                   // Tête (pour les effets de sorts)
    pub const SPELL_LEFT_HAND: u32 = 21;        // Effet de sort — main gauche
    pub const SPELL_RIGHT_HAND: u32 = 22;       // Effet de sort — main droite
    pub const SPECIAL_1: u32 = 23;
    pub const SPECIAL_2: u32 = 24;
    pub const SPECIAL_3: u32 = 25;
    pub const SHEATH_MAIN_HAND: u32 = 26;       // Fourreau arme principale (dos)
    pub const SHEATH_OFF_HAND: u32 = 27;        // Fourreau arme secondaire (dos)
    pub const SHEATH_SHIELD: u32 = 28;          // Fourreau bouclier (dos)
    pub const PLAYER_NAME_MOUNTED: u32 = 29;
    pub const LARGE_SHADOW_BLOB: u32 = 30;
    pub const LOW_SHADOW_BLOB: u32 = 31;
    pub const SPELL_OMNI_DIRECTIONAL: u32 = 32;
    pub const SPELL_DIRECTIONAL: u32 = 33;
    pub const SPELL_SPECIAL_1: u32 = 34;
    pub const SPELL_SPECIAL_2: u32 = 35;
    pub const GAMEOBJECT_HAND_RIGHT: u32 = 36;
    pub const GAMEOBJECT_HAND_LEFT: u32 = 37;
    pub const SHEATH_CROSSBOW: u32 = 38;        // Fourreau arbalète
    pub const HAND_ARROW: u32 = 39;             // Flèche en main
}

/// État de suivi des armes actuellement instanciées sur l'avatar
#[derive(Resource, Default)]
pub struct AvatarEquipmentState {
    /// TSK-960 : entrees d'objet imposees par la transmogrification locale (0 : aucune).
    pub transmog_entries: [u32; 19],
    pub mainhand_item: Option<u64>,
    pub mainhand_entry: u32,
    pub offhand_item: Option<u64>,
    pub offhand_entry: u32,
    pub mainhand_entity: Option<Entity>,
    pub offhand_entity: Option<Entity>,
    pub last_sheathed: Option<bool>,
}

/// TSK-404: État de rengainé / dégainé pour les armes de l'avatar
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SheathState {
    pub is_sheathed: bool,
}


/// Marqueur pour les entités d'armes et boucliers attachés
#[derive(Component)]
pub struct AttachedWeaponProp;

/// TSK-404: Système d'écoute du raccourci de rengainé / dégainé (touche Z par défaut)
pub fn toggle_sheath_system(
    bindings: Res<crate::keybindings::KeyBindings>,
    keys: Res<ButtonInput<KeyCode>>,
    mut sheath_state: ResMut<SheathState>,
) {
    if crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::ToggleSheath) {
        sheath_state.is_sheathed = !sheath_state.is_sheathed;
        info!(
            "TSK-404: Mode arme basculé : {}",
            if sheath_state.is_sheathed {
                "Rengainée au dos/à la ceinture (Sheathed)"
            } else {
                "Dégainée en main (Unsheathed)"
            }
        );
    }
}

/// TSK-709 C03 : display_id d'`ItemDisplayInfo.dbc` de l'arme tenue en main droite, tel que
/// l'objet le porte. `None` si l'objet est inconnu : on n'invente pas d'arme par classe.
pub fn mainhand_display_id(item_entry: u32, name_cache: &NameCache) -> Option<u32> {
    let info = name_cache.items.get(&item_entry)?;
    (info.display_id > 0).then_some(info.display_id)
}

/// TSK-1188 : armes portees sous un deguisement : main droite (l'arme a distance si la main est vide,
/// comme le fusil du maitre chasseur), main gauche.
pub fn armes_sous_deguisement(virt: [u32; 3]) -> (u32, u32) {
    (if virt[0] != 0 { virt[0] } else { virt[2] }, virt[1])
}

/// Display_id et nature (bouclier ou non) de ce que porte la main gauche.
pub fn offhand_display_id(item_entry: u32, name_cache: &NameCache) -> Option<(u32, bool)> {
    let info = name_cache.items.get(&item_entry)?;
    if info.display_id == 0 {
        return None;
    }
    let bouclier = info.subclass == 6 || info.inventory_type == 14;
    // Hors bouclier, seules les armes (classe 2) se tiennent en main gauche.
    (bouclier || info.class == 2).then_some((info.display_id, bouclier))
}

/// Charge le modele M2 d'une arme ou d'un bouclier depuis les MPQ (`Item\ObjectComponents\Weapon`
/// puis `Shield`, texture du meme dossier) et l'instancie sans parent. Repli journalise : un
/// display_id sans modele ne produit rien plutot qu'une arme inventee.
fn instancier_arme(
    commands: &mut Commands,
    cache: &mut crate::m2_loader::M2ModelCache,
    display_id: u32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<Entity> {
    let (modele, texture) = cache.item_display_index.as_ref()?.get_weapon_art(display_id)?.clone();
    let nom = crate::m2_loader::normalize_m2_path(&modele);
    let mpq = cache.mpq_set.clone()?;
    let chemin = quest3d_mpq::chemins_d_objet(&nom, |n| [r"Item\ObjectComponents\Weapon\", r"Item\ObjectComponents\Shield\"].iter().map(|d| format!("{d}{n}")).collect())
        .into_iter()
        .find(|c| mpq.has_file(c));
    let Some(chemin) = chemin else {
        warn!("TSK-709: modele d'arme introuvable dans les MPQ : {nom} (display {display_id})");
        return None;
    };
    let texture = (!texture.is_empty()).then_some(texture);
    let charge = cache.load_m2_model(&chemin, texture.as_deref(), meshes, materials, images)?;
    // Les points d'attache vivent dans le repere M2 (Z haut) sous la rotation de l'avatar : le
    // modele, dans son repere d'origine, se pose sans rotation supplementaire.
    let racine = commands
        .spawn((AttachedWeaponProp, Transform::IDENTITY, Visibility::Inherited))
        .id();
    let parties: Vec<(Handle<Mesh>, Handle<StandardMaterial>)> = if charge.parts.is_empty() {
        vec![(charge.mesh.clone(), charge.material.clone())]
    } else {
        charge.parts.clone()
    };
    for (mesh, materiau) in parties {
        let mesh = cache.static_variant_of(&mesh, meshes);
        if meshes.get(&mesh).is_some_and(|m| m.count_vertices() > 0) {
            let partie = commands
                .spawn((Mesh3d(mesh), MeshMaterial3d(materiau), Transform::IDENTITY, Visibility::Inherited))
                .id();
            commands.entity(racine).add_child(partie);
        }
    }
    Some(racine)
}

/// TSK-780 : meme instanciation pour les armes des joueurs distants.
pub fn instancier_arme_publique(
    commands: &mut Commands,
    cache: &mut crate::m2_loader::M2ModelCache,
    display_id: u32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<Entity> {
    instancier_arme(commands, cache, display_id, meshes, materials, images)
}

/// Système qui synchronise les modèles 3D d'équipements sous les nodes d'attache de l'avatar
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn avatar_equipment_attachment_system(
    mut commands: Commands,
    mut m2_cache: Option<ResMut<crate::m2_loader::M2ModelCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    stats: Res<PlayerStats>,
    name_cache: Res<NameCache>,
    sheath_state: Res<SheathState>,
    player_casting: Option<Res<crate::spell_mechanics::PlayerCastingState>>,
    mut equip_state: ResMut<AvatarEquipmentState>,
    avatar_nodes: Query<(Entity, &Name)>,
    avatar_roots: Query<Entity, With<AvatarModelRoot>>,
    enfants: Query<&Children>,
    armes: Query<(), With<AttachedWeaponProp>>,
) {
    if avatar_roots.is_empty() {
        return;
    }

    let is_casting = player_casting.as_ref().map(|c| c.is_casting).unwrap_or(false);
    let effective_sheathed = sheath_state.is_sheathed || is_casting;

    // TSK-1188 : sous un deguisement (archetype de survie, forme), l'avatar porte les armes que le
    // serveur lui donne (armes virtuelles, table d'objets du client), pas celles du personnage : le
    // chasseur portait l'epee du personnage au lieu du fusil du maitre de classe.
    let deguise = crate::modele_de_forme::apparence_de_forme(stats.display_id, stats.display_natif).is_some();
    let (virt_main, virt_second) = armes_sous_deguisement(stats.armes_virtuelles);
    let current_mainhand_guid = if deguise { None } else { stats.equipped_items[15] }; // Slot 15: MainHand
    let current_mainhand_entry = Some(equip_state.transmog_entries[15]).filter(|e| *e != 0).or_else(|| stats.visible_item_entries[15]).or_else(|| {
        current_mainhand_guid.and_then(|g| {
            name_cache
                .item_guid_to_entry
                .get(&g)
                .or_else(|| name_cache.item_guid_to_entry.get(&(g & 0xFFFF_FFFF)))
                .copied()
        })
    }).unwrap_or(0);
    let current_mainhand_entry = if deguise { virt_main } else { current_mainhand_entry };

    let current_offhand_guid = if deguise { None } else { stats.equipped_items[16] };  // Slot 16: OffHand
    let current_offhand_entry = Some(equip_state.transmog_entries[16]).filter(|e| *e != 0).or_else(|| stats.visible_item_entries[16]).or_else(|| {
        current_offhand_guid.and_then(|g| {
            name_cache
                .item_guid_to_entry
                .get(&g)
                .or_else(|| name_cache.item_guid_to_entry.get(&(g & 0xFFFF_FFFF)))
                .copied()
        })
    }).unwrap_or(0);
    let current_offhand_entry = if deguise { virt_second } else { current_offhand_entry };

    let sheath_changed = equip_state.last_sheathed != Some(effective_sheathed);

    let mainhand_changed = sheath_changed
        || equip_state.mainhand_item != current_mainhand_guid
        || equip_state.mainhand_entry != current_mainhand_entry
        || equip_state.mainhand_entity.is_none()
        // Partie avec un modele recharge (equipement HD, forme) : a raccrocher au nouveau squelette.
        || equip_state.mainhand_entity.is_some_and(|e| armes.get(e).is_err());

    let offhand_changed = sheath_changed
        || equip_state.offhand_item != current_offhand_guid
        || equip_state.offhand_entry != current_offhand_entry
        || (current_offhand_entry > 0 && equip_state.offhand_entity.is_none_or(|e| armes.get(e).is_err()));

    if !mainhand_changed && !offhand_changed {
        return;
    }

    // Recherche des nodes d'attache dans la hiérarchie de l'avatar
    let mut hand_right_entity = None;
    let mut hand_left_entity = None;
    let mut shield_entity = None;
    let mut sheath_main_entity = None;
    let mut sheath_off_entity = None;
    let mut sheath_shield_entity = None;

    // Seuls les noeuds du modele de l'avatar LOCAL comptent : le parcours de tout le monde posait l'arme
    // sur la main du dernier joueur ou PNJ portant un noeud du meme nom (arme invisible chez soi, visible
    // chez l'autre client, TSK-835).
    let mut appartient = std::collections::HashSet::new();
    let mut pile: Vec<Entity> = avatar_roots.iter().collect();
    while let Some(e) = pile.pop() {
        if appartient.insert(e) {
            if let Ok(fils) = enfants.get(e) {
                pile.extend(fils.iter());
            }
        }
    }

    for (entity, name) in avatar_nodes.iter().filter(|(e, _)| appartient.contains(e)) {
        match name.as_str() {
            "attach_hand_right" => hand_right_entity = Some(entity),
            "attach_hand_left" => hand_left_entity = Some(entity),
            "attach_shield" => shield_entity = Some(entity),
            "attach_sheath_main" => sheath_main_entity = Some(entity),
            "attach_sheath_off" => sheath_off_entity = Some(entity),
            "attach_sheath_shield" => sheath_shield_entity = Some(entity),
            _ => {}
        }
    }

    equip_state.last_sheathed = Some(effective_sheathed);

    // 1. Mise à jour de l'arme en main droite
    if mainhand_changed {
        if let Some(old_entity) = equip_state.mainhand_entity.take() {
            commands.entity(old_entity).try_despawn();
        }

        let target_parent = if effective_sheathed {
            sheath_main_entity.or(hand_right_entity)
        } else {
            hand_right_entity
        };

        if let Some(target_parent) = target_parent {
            let objets = m2_cache.as_deref().map(|c| &c.objets_dbc);
            let display = if deguise {
                objets.and_then(|o| crate::armes_distantes::arme_main_creature(current_mainhand_entry, o))
            } else {
                mainhand_display_id(current_mainhand_entry, &name_cache)
            };
            let arme = display.and_then(|d| {
                let cache = m2_cache.as_deref_mut()?;
                instancier_arme(&mut commands, cache, d, &mut meshes, &mut materials, &mut images).map(|e| (d, e))
            });
            if let Some((display_id, new_weapon)) = arme {
                attacher_sans_panique(&mut commands, target_parent, new_weapon);
                equip_state.mainhand_entity = Some(new_weapon);
                info!("TSK-709: arme principale M2 attachee (display {display_id}, sheathed={}) sous {target_parent:?}", sheath_state.is_sheathed);
            }
            equip_state.mainhand_item = current_mainhand_guid;
            equip_state.mainhand_entry = current_mainhand_entry;
        }
    }

    // 2. Mise à jour de l'arme / bouclier en main gauche
    if offhand_changed {
        if let Some(old_entity) = equip_state.offhand_entity.take() {
            commands.entity(old_entity).try_despawn();
        }

        let gauche = if deguise {
            m2_cache.as_deref().and_then(|c| crate::armes_distantes::arme_gauche_creature(current_offhand_entry, &c.objets_dbc))
        } else {
            offhand_display_id(current_offhand_entry, &name_cache)
        };
        if let Some((display_id, is_shield)) = gauche {
            let target_parent = if effective_sheathed {
                if is_shield {
                    sheath_shield_entity.or(sheath_off_entity).or(shield_entity).or(hand_left_entity)
                } else {
                    sheath_off_entity.or(hand_left_entity)
                }
            } else {
                if is_shield {
                    shield_entity.or(hand_left_entity)
                } else {
                    hand_left_entity
                }
            };

            if let Some(target_parent) = target_parent {
                let nouveau = m2_cache.as_deref_mut().and_then(|cache| {
                    instancier_arme(&mut commands, cache, display_id, &mut meshes, &mut materials, &mut images)
                });
                if let Some(new_offhand) = nouveau {
                    attacher_sans_panique(&mut commands, target_parent, new_offhand);
                    equip_state.offhand_entity = Some(new_offhand);
                    info!("TSK-709: arme secondaire/bouclier M2 attache (display {display_id}, sheathed={}) sous {target_parent:?}", sheath_state.is_sheathed);
                }
                equip_state.offhand_item = current_offhand_guid;
                equip_state.offhand_entry = current_offhand_entry;
            }
        } else {
            equip_state.offhand_item = current_offhand_guid;
            equip_state.offhand_entry = current_offhand_entry;
        }
    }
}

/// Rattache `enfant` a `parent` quand la commande s'applique. Le noeud d'attache vient d'une requete
/// faite plus tot dans l'image : si l'avatar a ete recree entre-temps (teleportation, rechargement du
/// modele), `add_child` sur une entite disparue arretait tout le client (panic « Entity despawned »,
/// TSK-734). L'arme orpheline est alors retiree au lieu de rester a l'origine du monde.
fn attacher_sans_panique(commands: &mut Commands, parent: Entity, enfant: Entity) {
    commands.queue(move |world: &mut World| {
        if let Ok(mut p) = world.get_entity_mut(parent) {
            p.add_child(enfant);
        } else if let Ok(e) = world.get_entity_mut(enfant) {
            e.despawn();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Main gauche vide : aucun modele, quelle que soit la classe (un guerrier
    /// a arme a deux mains portait un bouclier invente).
    #[test]
    fn main_gauche_vide_rien_a_attacher() {
        let noms = NameCache::default();
        assert_eq!(offhand_display_id(0, &noms), None);
        // TSK-1188 : le chasseur deguise tient son fusil (distance) faute d'arme de main droite.
        assert_eq!(armes_sous_deguisement([0, 0, 2552]), (2552, 0));
        assert_eq!(armes_sous_deguisement([1899, 1957, 0]), (1899, 1957));
        assert_eq!(mainhand_display_id(0, &noms), None);
    }

    #[test]
    fn un_bouclier_et_une_arme_ont_leur_display_id() {
        let mut noms = NameCache::default();
        noms.items.insert(1, crate::net_entities::ItemInfo { class: 4, subclass: 6, display_id: 18730, ..Default::default() });
        noms.items.insert(2, crate::net_entities::ItemInfo { class: 2, subclass: 15, display_id: 6442, ..Default::default() });
        noms.items.insert(3, crate::net_entities::ItemInfo { class: 4, subclass: 1, display_id: 99, ..Default::default() });
        assert_eq!(offhand_display_id(1, &noms), Some((18730, true)));
        assert_eq!(offhand_display_id(2, &noms), Some((6442, false)));
        assert_eq!(offhand_display_id(3, &noms), None, "une armure n'est pas une arme de main gauche");
        assert_eq!(mainhand_display_id(2, &noms), Some(6442));
    }
}
