//! TSK-666 -- barbier 3.3.5a : le personnage, assis dans le fauteuil, porte en direct le choix de `BarberShopFrame`.
//!
//! `SetNextBarberShopStyle` / `SetPrevBarberShopStyle` (quest3d-lua, `api/services.rs`) changent `barbier.choix`
//! (coiffure, couleur, pilosite, peau). Comme dans le client, ce n'est pas un apercu a part : c'est le modele du
//! joueur dans le monde qui change. Ce systeme pose le choix sur `LocalPlayerAppearance` tant que la seance est
//! ouverte, et remet l'apparence du serveur (`PLAYER_BYTES`, `PLAYER_BYTES_2`) a la fermeture : annuler restaure,
//! valider garde ce que le serveur renvoie. La peau et la couleur passent par l'atlas (`char_composite`), la
//! coiffure et la pilosite par les geosets (`modele_de_forme` recharge le personnage quand l'apparence change).
//!
//! Chemin WotLK seulement : le barbier 4.4 (TSK-1410) a son propre chemin (`hud_cata`, personnage HD).

use bevy::prelude::*;

use crate::net_entities::PlayerStats;
use crate::net_movement::LocalPlayerAppearance;

/// Apparence portee : peau, visage, coiffure, couleur, pilosite.
pub type Visage = (u8, u8, u8, u8, u8);

/// L'apparence du serveur, d'apres `PLAYER_BYTES` (peau, visage, coiffure, couleur) et `PLAYER_BYTES_2` (pilosite).
pub fn apparence_du_serveur(octets: Option<u32>, octets_2: Option<u32>, repli: Visage) -> Visage {
    let Some(b) = octets else { return repli };
    let [peau, visage, coiffure, couleur] = b.to_le_bytes();
    (peau, visage, coiffure, couleur, octets_2.map_or(repli.4, |x| (x & 0xFF) as u8))
}

/// Ce que le modele doit porter : le choix du fauteuil pendant la seance (`[coiffure, couleur, pilosite, peau]`),
/// l'apparence du serveur sinon. Le visage ne se change pas chez le barbier 3.3.5a.
pub fn apparence_voulue(ouvert: bool, choix: [u32; 4], serveur: Visage) -> Visage {
    if !ouvert {
        return serveur;
    }
    let [coiffure, couleur, pilosite, peau] = choix.map(|v| u8::try_from(v).unwrap_or(0));
    (peau, serveur.1, coiffure, couleur, pilosite)
}

fn visage(a: &LocalPlayerAppearance) -> Visage {
    (a.skin, a.face, a.hair_style, a.hair_color, a.facial_hair)
}

/// Pose le choix du barbier sur l'apparence du joueur, ou la remet a celle du serveur.
pub fn apercu_du_barbier_system(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    stats: Res<PlayerStats>,
    mut apparence: ResMut<LocalPlayerAppearance>,
    peau: Option<Res<crate::char_composite::AvatarCompositeSkinState>>,
    // Apparence du serveur quand `PLAYER_BYTES` n'est pas encore arrive : celle de la liste des personnages.
    mut origine: Local<Option<Visage>>,
    mut en_seance: Local<bool>,
) {
    // Client moderne : `char_composite` suit deja `PLAYER_BYTES` et le barbier 4.4 a son chemin.
    if crate::mode_cata::actif() || peau.is_some_and(|p| p.equipement_moderne) {
        return;
    }
    suivre_le_fauteuil(lua, &stats, &mut apparence, &mut origine, &mut en_seance);
}

/// Le corps du systeme, sans le choix du protocole (lu dans `connection.json` : il depend de la machine).
fn suivre_le_fauteuil(
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    stats: &PlayerStats,
    // `ResMut` et non `&mut` : l'apparence n'est marquee changee que si elle change vraiment.
    apparence: &mut ResMut<LocalPlayerAppearance>,
    origine: &mut Option<Visage>,
    en_seance: &mut bool,
) {
    let Some(lua) = lua else { return };
    let Ok(moteur) = lua.0.read() else { return };
    let (ouvert, choix) = {
        let s = moteur.state.read();
        (s.barbier.ouvert, s.barbier.choix)
    };
    if !*en_seance {
        // Hors seance, l'apparence portee est la reference (liste des personnages, ou serveur).
        *origine = Some(visage(apparence.as_ref()));
    }
    let serveur = apparence_du_serveur(stats.player_bytes, stats.player_bytes_2, origine.unwrap_or_else(|| visage(apparence.as_ref())));
    let voulue = apparence_voulue(ouvert, choix, serveur);
    if ouvert != *en_seance {
        info!("[barbier] seance {} : {:?}", if ouvert { "ouverte" } else { "fermee" }, voulue);
        *en_seance = ouvert;
    }
    if visage(apparence.as_ref()) != voulue {
        info!("[barbier] apparence {:?} -> {voulue:?}", visage(apparence.as_ref()));
        let a = apparence.as_mut();
        (a.skin, a.face, a.hair_style, a.hair_color, a.facial_hair) = voulue;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_choix_du_fauteuil_est_porte_puis_rendu_au_serveur() {
        // PLAYER_BYTES : peau 3, visage 1, coiffure 5, couleur 2 ; PLAYER_BYTES_2 : pilosite 4.
        let serveur = apparence_du_serveur(Some(u32::from_le_bytes([3, 1, 5, 2])), Some(0x0200_0004), (0, 0, 0, 0, 0));
        assert_eq!(serveur, (3, 1, 5, 2, 4));
        // Pendant la seance : coiffure 7, couleur 0, pilosite 1, peau 6 ; le visage ne bouge pas.
        assert_eq!(apparence_voulue(true, [7, 0, 1, 6], serveur), (6, 1, 7, 0, 1));
        // Annuler ou se lever : retour a l'apparence du serveur, quel que soit le dernier choix.
        assert_eq!(apparence_voulue(false, [7, 0, 1, 6], serveur), serveur);
        // Sans `PLAYER_BYTES`, l'apparence de la liste des personnages tient lieu de reference.
        assert_eq!(apparence_du_serveur(None, None, (1, 2, 3, 4, 5)), (1, 2, 3, 4, 5));
    }

    /// Le systeme dans une application : ouverture, deux choix, annulation.
    #[test]
    fn le_modele_suit_le_choix_en_direct() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<crate::gui_bridge::LuaRuntime>();
        app.init_resource::<PlayerStats>();
        app.insert_resource(LocalPlayerAppearance { skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5, ..Default::default() });
        // Le protocole de depart vient de `connection.json` (4.4.2 sur certaines machines) : le test prend le chemin
        // WotLK directement.
        app.add_systems(
            Update,
            |lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
             stats: Res<PlayerStats>,
             mut apparence: ResMut<LocalPlayerAppearance>,
             mut origine: Local<Option<Visage>>,
             mut en_seance: Local<bool>| {
                suivre_le_fauteuil(lua, &stats, &mut apparence, &mut origine, &mut en_seance);
            },
        );
        let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>().0.clone();
        let regler = |ouvert: bool, choix: [u32; 4]| {
            let e = runtime.read().unwrap();
            let mut s = e.state.write();
            s.barbier.ouvert = ouvert;
            s.barbier.choix = choix;
        };
        let porte = |app: &App| visage(app.world().resource::<LocalPlayerAppearance>());

        app.update();
        assert_eq!(porte(&app), (1, 2, 3, 4, 5));
        regler(true, [3, 4, 5, 1]);
        app.update();
        regler(true, [8, 4, 5, 1]);
        app.update();
        assert_eq!(porte(&app), (1, 2, 8, 4, 5), "coiffure suivante, sans valider");
        regler(true, [8, 6, 0, 2]);
        app.update();
        assert_eq!(porte(&app), (2, 2, 8, 6, 0));
        regler(false, [3, 4, 5, 1]);
        app.update();
        assert_eq!(porte(&app), (1, 2, 3, 4, 5), "annuler rend l'apparence d'avant la seance");
    }
}
