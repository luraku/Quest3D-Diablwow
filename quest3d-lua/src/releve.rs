//! TSK-1297 : releve des echecs de scripts (evenements, OnShow/OnHide, OnUpdate), pour les tests qui ouvrent
//! l'interface 4.4 fenetre par fenetre. Propre au fil d'execution (le moteur Lua y tourne) : deux tests en
//! parallele ne melangent pas leurs releves. Inactif hors `commencer`.

use std::cell::RefCell;

thread_local! {
    static RELEVE: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Commence un releve (efface le precedent).
pub fn commencer() {
    RELEVE.with(|r| *r.borrow_mut() = Some(Vec::new()));
}

/// Rend les echecs notes depuis `commencer` et arrete le releve.
pub fn terminer() -> Vec<String> {
    RELEVE.with(|r| r.borrow_mut().take().unwrap_or_default())
}

pub fn noter(message: String) {
    RELEVE.with(|r| {
        if let Some(v) = r.borrow_mut().as_mut() {
            v.push(message);
        }
    });
}
