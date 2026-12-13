//! TSK-1002 -- entree Android de Quest3D : la bibliotheque partagee chargee par `GameActivity`
//! (`android/app/src/main/java/fr/quest3d/MainActivity.java`). Hors Android, ce fichier est vide :
//! le client reste le binaire `src/main.rs`, strictement inchange.
//!
//! Tout le code du client est inclus tel quel (`include!("main.rs")`) : la fonction `main` du
//! bureau devient une fonction ordinaire, appelee par `android_main` apres avoir pose les chemins
//! du telephone. Le build se fait par `scripts/android/build.sh` (`cargo ndk`, sans les features
//! `direct` et `traduction`).
#![cfg(target_os = "android")]
#![allow(clippy::all)]

include!("main.rs");

/// Dossier des donnees sur le telephone (copie du dossier `Data` du client WotLK et journaux),
/// lisible par chemin direct avec la permission « Acces a tous les fichiers » (`MANAGE_EXTERNAL_STORAGE`).
pub const DOSSIER_ANDROID: &str = "/sdcard/Quest3D";

/// Point d'entree appele par `GameActivity` (ce que `#[bevy_main]` genere, ecrit a la main car la
/// fonction `main` vient d'un `include!`).
#[no_mangle]
fn android_main(android_app: bevy::android::android_activity::AndroidApp) {
    let _ = bevy::android::ANDROID_APP.set(android_app);
    // Les variables que le bureau lit sur la ligne de commande ou l'environnement : des chemins fixes.
    for (variable, valeur) in [
        ("QUEST3D_MPQ_CLIENT", format!("{DOSSIER_ANDROID}/Data")),
        ("QUEST3D_LOGS_DIR", format!("{DOSSIER_ANDROID}/logs")),
        ("QUEST3D_CLIENTS_ROOT", DOSSIER_ANDROID.to_string()),
        // Les lectures directes (`std::fs`) du Lua compile, des DBC derives, etc. ne voient pas l'APK :
        // une copie de `assets/` est poussee dans `/sdcard/Quest3D/assets` (scripts/android/build.sh).
        ("BEVY_ASSET_ROOT", DOSSIER_ANDROID.to_string()),
        // Interface native plutot que FrameXML au premier lancement ; echelle et rendu de survie.
        ("QUEST3D_SCALE_FACTOR", "1".to_string()),
        // Pile d'appels dans logcat (`RustStdoutStderr`) si le client panique.
        ("RUST_BACKTRACE", "1".to_string()),
        // TSK-1105 : sans HOME, `dirs::config_dir()` ne rendait rien sous Android : ni
        // `connection.json`, ni `cvars.json` (options du jeu), ni touches ne survivaient au lancement.
        ("XDG_CONFIG_HOME", format!("{DOSSIER_ANDROID}/config")),
        ("XDG_DATA_HOME", format!("{DOSSIER_ANDROID}/data")),
        ("XDG_CACHE_HOME", format!("{DOSSIER_ANDROID}/cache")),
    ] {
        if quest3d_plateforme::env::var_os(variable).is_none() {
            quest3d_plateforme::env::set_var(variable, valeur);
        }
    }
    let _ = quest3d_plateforme::fs::create_dir_all(format!("{DOSSIER_ANDROID}/logs"));
    main();
}
