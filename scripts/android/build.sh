#!/usr/bin/env bash
# TSK-1002 : construit la bibliotheque Rust de Quest3D pour Android (arm64-v8a, Galaxy S26) puis,
# si Gradle est la, l'APK. A lancer depuis la racine du depot, sur une machine avec le NDK.
#
# Prerequis (une fois) :
#   rustup target add aarch64-linux-android
#   cargo install cargo-ndk
#   export ANDROID_NDK_HOME=/chemin/vers/ndk   (r26 ou plus recent, clang pour mlua, openh264 absent)
#
# Jalon 1 (verdict mlua et NDK) : ./scripts/android/build.sh --crates
# Jalon 2 (APK)                 : ./scripts/android/build.sh
# Installation                  : adb install -r android/app/build/outputs/apk/release/app-release.apk
# Donnees                       : adb push "<client>/Data" /sdcard/Quest3D/Data
#                                 puis Reglages > Applications > Quest3D > Acces a tous les fichiers.
set -euo pipefail
cd "$(dirname "$0")/../.."

# Le Rust de Homebrew n'a que la cible du Mac : passer devant celui de rustup (cible Android ajoutee
# par `rustup target add`), sinon « can't find crate for `core` ».
[[ -d "$HOME/.cargo/bin" ]] && export PATH="$HOME/.cargo/bin:$PATH"
# SDK Android pour Gradle (local.properties est ignore par git).
[[ -z "${ANDROID_HOME:-}" && -d "$HOME/Library/Android/sdk" ]] && export ANDROID_HOME="$HOME/Library/Android/sdk"
# NDK le plus recent du SDK Android si ANDROID_NDK_HOME n'est pas pose.
if [[ -z "${ANDROID_NDK_HOME:-}" && -d "$HOME/Library/Android/sdk/ndk" ]]; then
    ANDROID_NDK_HOME="$HOME/Library/Android/sdk/ndk/$(ls "$HOME/Library/Android/sdk/ndk" | sort -V | tail -1)"
    export ANDROID_NDK_HOME
fi

if [[ "${1:-}" == "--crates" ]]; then
    # Les deux bibliotheques decisives seules : Lua C compile par clang du NDK, reseau.
    cargo ndk -t arm64-v8a -P 30 build -p quest3d-lua -p quest3d-net --release
    echo "quest3d-lua et quest3d-net compilent pour arm64-v8a."
    exit 0
fi

# TSK-1450 : WotLK seul par defaut ; la version privee ajoute Cata 4.4 (feature et entree de l'ecran de demarrage).
FEATURES=mobile
GRADLE_CATA=false

# La bibliotheque partagee, sans direct Twitch ni traduction (features bureau), dans jniLibs.
# -P 30 = minSdk de android/app/build.gradle (AAudio, API 26+, introuvable au niveau par defaut).
cargo ndk -t arm64-v8a -P 30 -o android/app/src/main/jniLibs build --lib --release --no-default-features --features "$FEATURES"

if command -v gradle >/dev/null 2>&1 || [[ -x android/gradlew ]]; then
    # AGP 8.7 tourne sous JDK 17 ou 21 ; un JDK plus recent (27 par defaut ici) le casse.
    if [[ -z "${JAVA_HOME:-}" ]] && J=$(/usr/libexec/java_home -v 21 2>/dev/null); then export JAVA_HOME="$J"; fi
    ( cd android && { [[ -x ./gradlew ]] && ./gradlew assembleRelease -Pquest3d.cata=$GRADLE_CATA || gradle assembleRelease -Pquest3d.cata=$GRADLE_CATA; } )
    echo "APK : android/app/build/outputs/apk/release/app-release.apk"
else
    echo "Bibliotheque prete dans android/app/src/main/jniLibs ; lancez Gradle dans android/ pour l'APK."
fi
