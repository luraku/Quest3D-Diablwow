//! TSK-1164 : erreurs et paniques des systemes, commandes et observateurs (Bevy 0.20 les rend au
//! gestionnaire de repli au lieu d'arreter l'application).
//!
//! - `gestionnaire` : la premiere occurrence d'une erreur d'un meme systeme est journalisee
//!   (ERROR pour une panique, WARN sinon) et ecrite dans `logs/erreurs_systemes.log` ; les
//!   suivantes ne sont comptees, et rappelees toutes les `RAPPEL` occurrences. Un systeme qui
//!   panique a chaque image ne noie plus le journal.
//! - `lever_l_empoisonnement_system` : une panique pendant qu'un systeme tenait le verrou du moteur
//!   Lua ou de la connexion empoisonne ce verrou ; les ~200 systemes qui le prennent par
//!   `read().ok()` / `lock().ok()` s'arretaient alors en silence (toute l'interface figee). Le
//!   poison est leve et signale une fois.

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

use bevy::ecs::error::{BevyError, ErrorContext};
use bevy::prelude::*;

/// Rappel toutes les `RAPPEL` occurrences d'une meme erreur.
pub const RAPPEL: u32 = 600;

fn compteurs() -> &'static Mutex<HashMap<String, u32>> {
    static C: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Compte une occurrence de `cle` ; rend le nouveau total.
fn compter(cle: &str) -> u32 {
    let mut c = compteurs().lock().unwrap_or_else(|e| e.into_inner());
    let n = c.entry(cle.to_string()).or_insert(0);
    *n += 1;
    *n
}

/// Faut-il journaliser la `n`-ieme occurrence ?
fn a_dire(n: u32) -> bool {
    n == 1 || n.is_multiple_of(RAPPEL)
}

/// Le gestionnaire de repli de l'application (`App::set_error_handler`).
pub fn gestionnaire(mut erreur: BevyError, ctx: ErrorContext) {
    let panique = erreur.take_payload().is_some();
    let cle = format!("{} {}", ctx.kind(), ctx.name());
    let n = compter(&cle);
    if !a_dire(n) {
        return;
    }
    let texte = if n == 1 { format!("{ctx} : {erreur}") } else { format!("{ctx} ({n} fois) : {erreur}") };
    if panique {
        error!("[erreurs] panique recuperee, le jeu continue -- {texte}");
    } else {
        warn!("[erreurs] {texte}");
    }
    if n == 1 {
        let chemin = crate::chemins::dossier_des_logs().join("erreurs_systemes.log");
        if let Ok(mut f) = quest3d_plateforme::fs::OpenOptions::new().create(true).append(true).open(chemin) {
            let quand = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let _ = writeln!(f, "{quand} {} {texte}", if panique { "PANIQUE" } else { "ERREUR" });
        }
    }
}

/// Leve le poison des verrous partages apres une panique recuperee.
pub fn lever_l_empoisonnement_system(lua: Option<Res<crate::gui_bridge::LuaRuntime>>, conn: Option<Res<crate::net_movement::WorldConnection>>) {
    if let Some(l) = lua {
        if l.0.is_poisoned() {
            error!("[erreurs] verrou du moteur Lua empoisonne par une panique : leve (l'etat Lua peut etre incomplet)");
            l.0.clear_poison();
        }
    }
    if let Some(c) = conn {
        if c.handle.is_poisoned() {
            error!("[erreurs] verrou de la connexion empoisonne par une panique : leve");
            c.handle.clear_poison();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_erreur_repetee_n_est_dite_qu_une_fois_puis_en_rappel() {
        let cle = "system tests::erreur_repetee";
        let dites: Vec<u32> = (0..1300).map(|_| compter(cle)).filter(|n| a_dire(*n)).collect();
        assert_eq!(dites, vec![1, RAPPEL, 2 * RAPPEL]);
    }

    /// Une panique attrapee par Bevy 0.20 passe par le gestionnaire et l'application continue :
    /// le systeme suivant tourne, et le verrou empoisonne est leve.
    #[test]
    fn une_panique_de_systeme_ne_l_arrete_pas_et_le_poison_est_leve() {
        use std::sync::{Arc, RwLock};
        #[derive(Resource)]
        struct Verrou(Arc<RwLock<u32>>);
        #[derive(Resource, Default)]
        struct Apres(u32);
        let verrou = Arc::new(RwLock::new(0u32));
        let mut app = App::new();
        app.set_error_handler(gestionnaire);
        app.insert_resource(Verrou(verrou.clone())).init_resource::<Apres>();
        app.add_systems(
            Update,
            (
                |v: Res<Verrou>| {
                    let _garde = v.0.write().unwrap();
                    panic!("panique de test (TSK-1164)");
                },
                |mut a: ResMut<Apres>, v: Res<Verrou>| {
                    if v.0.is_poisoned() {
                        v.0.clear_poison();
                    }
                    a.0 += 1;
                },
            )
                .chain(),
        );
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Apres>().0, 2, "le systeme suivant tourne a chaque image");
        assert!(!verrou.is_poisoned());
    }
}
