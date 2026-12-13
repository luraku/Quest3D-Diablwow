#!/usr/bin/env bash
# TSK-1103 : installe l'APK et pousse sur le telephone ce que le client lit hors de l'APK, dans
# /sdcard/Quest3D (BEVY_ASSET_ROOT du client Android, cf. src/lib.rs). A lancer depuis la racine
# du depot, telephone branche et debogage USB autorise.
#
#   scripts/android/pousser.sh            APK, assets/, bases du solo (tests_data/acore)
#   scripts/android/pousser.sh --data DIR  en plus, le dossier Data du client (27 Go, une fois)
#   scripts/android/pousser.sh --serveur   en plus, tunnels USB vers le serveur du PC (3724/8085, 3725/8086)
#
# Mode survie : tests_data/acore/monde_complet.sqlite (base complete, toutes les cartes) est pousse s'il existe ;
# le generer avant (scripts/importer_acore.py, voir TSK-1427 § « Base complete »).
#
# Lancer une partie solo sur le telephone (sans PC) :
#   adb shell am start -n fr.quest3d/.MainActivity --es args "--solo"
# ou une ligne `--solo` dans /sdcard/Quest3D/arguments.txt (lu a chaque lancement).
set -euo pipefail
cd "$(dirname "$0")/../.."

APK=android/app/build/outputs/apk/release/app-release.apk
DEST=/sdcard/Quest3D
DATA=""
SERVEUR=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --data) DATA="$2"; shift 2 ;;
        --serveur) SERVEUR=1; shift ;;
        *) echo "option inconnue : $1" >&2; exit 2 ;;
    esac
done

adb get-state >/dev/null
adb install -r "$APK"
# « Acces a tous les fichiers » : le client lit /sdcard/Quest3D par chemin direct.
adb shell appops set --uid fr.quest3d MANAGE_EXTERNAL_STORAGE allow
adb shell mkdir -p "$DEST/logs" "$DEST/WTF/serveur" "$DEST/tests_data"
adb push assets "$DEST/"
adb push tests_data/acore "$DEST/tests_data/"
if [[ -n "$DATA" ]]; then
    adb shell mkdir -p "$DEST/Data"
    # Sans les locales non utilisees ni les archives desactivees.
    for f in "$DATA"/*.MPQ "$DATA"/*.mpq "$DATA"/enUS; do
        [[ -e "$f" ]] && adb push "$f" "$DEST/Data/"
    done
fi
if [[ "$SERVEUR" == 1 ]]; then
    # Le royaume annonce 127.0.0.1 : le meme port des deux cotes suffit.
    for p in 3724 8085 3725 8086; do adb reverse "tcp:$p" "tcp:$p"; done
fi
echo "Telephone pret : $DEST"
