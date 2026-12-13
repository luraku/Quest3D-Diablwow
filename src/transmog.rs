//! TSK-960 -- transmogrification visuelle locale. La table Lua `transmog` (`/transmog`, API
//! `Quest3D_*`) donne, par emplacement, l'entree d'objet a afficher a la place de l'objet porte.
//! Ce systeme la resout en `display_id` (`ItemDisplayInfo`) via le cache des objets ou la base
//! locale, demande au serveur la fiche d'un objet inconnu (`CMSG_ITEM_QUERY_SINGLE`), et la depose
//! dans `AvatarCompositeSkinState::transmog_display` (peau composite) et
//! `AvatarEquipmentState::transmog_entries` (armes). Rien ne part au serveur en dehors de la
//! requete d'objet, que le client d'origine envoie aussi pour tout lien d'objet inconnu.
//! Persistance : `WTF/SavedVariables/transmog.json`.

use std::collections::HashSet;

use bevy::prelude::*;

use crate::avatar_equipment::AvatarEquipmentState;
use crate::char_composite::AvatarCompositeSkinState;
use crate::gui_bridge::LuaRuntime;
use crate::net_entities::NameCache;
use crate::net_movement::WorldConnection;

fn fichier() -> std::path::PathBuf {
    crate::chemins::dossier_des_saved_variables().join("transmog.json")
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn transmog_system(
    lua_runtime: Option<Res<LuaRuntime>>,
    name_cache: Res<NameCache>,
    world_db: Option<Res<crate::world_db::WorldDatabase>>,
    world_conn: Option<Res<WorldConnection>>,
    mut skin_state: ResMut<AvatarCompositeSkinState>,
    mut equip_state: ResMut<AvatarEquipmentState>,
    mut lue: Local<bool>,
    mut demandees: Local<HashSet<u32>>,
) {
    let Some(runtime) = lua_runtime.as_ref() else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let (table, a_ecrire) = {
        let mut st = engine.state.write();
        // Chargement initial depuis le fichier, une fois.
        if !*lue {
            *lue = true;
            if let Ok(texte) = quest3d_plateforme::fs::read_to_string(fichier()) {
                if let Ok(v) = serde_json::from_str::<Vec<u32>>(&texte) {
                    for (i, id) in v.into_iter().take(19).enumerate() {
                        st.transmog[i] = id;
                    }
                }
            }
        }
        (st.transmog, std::mem::take(&mut st.transmog_modifiee))
    };
    if a_ecrire {
        let dossier = crate::chemins::dossier_des_saved_variables();
        let _ = quest3d_plateforme::fs::create_dir_all(&dossier);
        if let Err(e) = quest3d_plateforme::fs::write(fichier(), serde_json::to_string(&table.to_vec()).unwrap_or_default()) {
            warn!("[transmog] transmog.json : {e}");
        }
    }
    let mut affichages = [None; 19];
    for (i, entree) in table.iter().enumerate() {
        if *entree == 0 {
            continue;
        }
        let display = name_cache
            .items
            .get(entree)
            .map(|info| info.display_id)
            .or_else(|| world_db.as_ref().and_then(|db| db.get_item(*entree)).map(|info| info.display_id))
            .filter(|d| *d != 0);
        match display {
            Some(d) => affichages[i] = Some(d),
            None => {
                if demandees.insert(*entree) {
                    if let Some(conn) = world_conn.as_ref() {
                        conn.send(quest3d_net::world::WorldCommand::QueryItem { entry: *entree, guid: 0 });
                    }
                }
            }
        }
    }
    if skin_state.transmog_display != affichages {
        skin_state.transmog_display = affichages;
    }
    if equip_state.transmog_entries != table {
        equip_state.transmog_entries = table;
    }
}

pub struct TransmogPlugin;

impl Plugin for TransmogPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, transmog_system);
    }
}
