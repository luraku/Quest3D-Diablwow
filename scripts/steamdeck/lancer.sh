#!/usr/bin/env bash
# TSK-1436 : lance Quest3D sur le Steam Deck, sans le launcher, en plein ecran.
#
#   ./lancer.sh                  le jeu (ecran de connexion ; serveur et compte : voir plus bas)
#   ./lancer.sh --solo           partie solo (monde heberge par le client, aucun serveur)
#   ./lancer.sh --a-blanc [...]  affiche l'environnement et la commande, sans lancer le jeu
#   Toute autre option est transmise au client (ex. --solo-zone durotar).
#
# Reglages (variables d'environnement, ou fichier quest3d-steamdeck.conf a cote de ce script,
# lu s'il existe ; une variable deja posee l'emporte sur le fichier) :
#   QUEST3D_MPQ_CLIENT   dossier Data du client WoW 3.3.5a (sinon recherche : ./Data,
#                        ~/Games/World of Warcraft/Data, carte SD /run/media/...)
#   QUEST3D_SERVEUR      serveur de connexion, « hote » ou « hote:port » (sinon celui enregistre
#                        par l'ecran de connexion, ~/.config/quest3d/connection.json)
#   QUEST3D_ARGUMENTS    options ajoutees a la ligne de commande du client (ex. « --solo »)
#   QUEST3D_LOGS_DIR     journaux (defaut : ./logs)
#   QUEST3D_DECK_WAYLAND=1  garder Wayland en mode Jeu (par defaut : X11 par Xwayland sous gamescope)
set -euo pipefail
ICI="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"

A_BLANC=0
ARGS=()
for a in "$@"; do
    if [[ "$a" == "--a-blanc" ]]; then A_BLANC=1; else ARGS+=("$a"); fi
done

# Fichier de reglages : une variable deja posee dans l'environnement garde sa valeur.
CONF="${QUEST3D_DECK_CONF:-$ICI/quest3d-steamdeck.conf}"
if [[ -f "$CONF" ]]; then
    while IFS= read -r ligne || [[ -n "$ligne" ]]; do
        ligne="${ligne#"${ligne%%[![:space:]]*}"}"
        [[ -z "$ligne" || "$ligne" == \#* || "$ligne" != *=* ]] && continue
        nom="${ligne%%=*}"; valeur="${ligne#*=}"
        [[ "$nom" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] || continue
        valeur="${valeur%\"}"; valeur="${valeur#\"}"
        [[ -n "${!nom+x}" ]] || export "$nom=$valeur"
    done <"$CONF"
fi

export BEVY_ASSET_ROOT="${BEVY_ASSET_ROOT:-$ICI}"
export QUEST3D_LOGS_DIR="${QUEST3D_LOGS_DIR:-$ICI/logs}"

# Donnees du client WoW.
if [[ -z "${QUEST3D_MPQ_CLIENT:-}" ]]; then
    for d in "$ICI/Data" "$HOME/Games/World of Warcraft/Data" "$HOME/World of Warcraft/Data" \
             /run/media/*/"World of Warcraft/Data" /run/media/*/*/"World of Warcraft/Data"; do
        if [[ -d "$d" ]]; then export QUEST3D_MPQ_CLIENT="$d"; break; fi
    done
fi
if [[ -z "${QUEST3D_MPQ_CLIENT:-}" ]]; then
    echo "[lancer.sh] dossier Data du client WoW introuvable : poser QUEST3D_MPQ_CLIENT (README.md) ou le choisir sur l'ecran de connexion." >&2
fi

# Mode Jeu : gamescope compose une fenetre X11 (Xwayland) en plein ecran. winit choisit Wayland des
# que WAYLAND_DISPLAY existe : on le retire pour rester sur le chemin X11, le plus eprouve sous gamescope.
MODE=bureau
if [[ "${XDG_CURRENT_DESKTOP:-}" == "gamescope" || -n "${GAMESCOPE_WAYLAND_DISPLAY:-}" || "${SteamGamepadUI:-}" == "1" ]]; then
    MODE=jeu
    if [[ "${QUEST3D_DECK_WAYLAND:-0}" != "1" ]]; then unset WAYLAND_DISPLAY; fi
fi

# Options supplementaires du fichier ou de l'environnement (decoupees aux espaces).
if [[ -n "${QUEST3D_ARGUMENTS:-}" ]]; then
    read -r -a SUPPL <<<"$QUEST3D_ARGUMENTS"
    ARGS=(${SUPPL[@]+"${SUPPL[@]}"} ${ARGS[@]+"${ARGS[@]}"})
fi
# Jamais de fenetre a taille fixe ici : le client s'ouvre en plein ecran sans bordure (defaut de
# display_settings.json), a la taille de l'ecran (1280x800 sur le Deck, ou l'ecran externe).
FILTRES=()
saute=0
# ${X[@]+...} : un tableau vide sous set -u fait echouer bash 3.2 (macOS).
for a in ${ARGS[@]+"${ARGS[@]}"}; do
    if [[ "$saute" == 1 ]]; then saute=0; continue; fi
    case "$a" in
        --window-size) saute=1; echo "[lancer.sh] --window-size ignoree ici (plein ecran)" >&2 ;;
        --hidden-window) echo "[lancer.sh] --hidden-window ignoree ici" >&2 ;;
        *) FILTRES+=("$a") ;;
    esac
done

if [[ "$A_BLANC" == 1 ]]; then
    echo "MODE=$MODE"
    echo "BEVY_ASSET_ROOT=$BEVY_ASSET_ROOT"
    echo "QUEST3D_LOGS_DIR=$QUEST3D_LOGS_DIR"
    echo "QUEST3D_MPQ_CLIENT=${QUEST3D_MPQ_CLIENT:-}"
    echo "QUEST3D_SERVEUR=${QUEST3D_SERVEUR:-}"
    echo "WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-}"
    printf 'COMMANDE=%q' "$ICI/quest3d"
    [[ ${#FILTRES[@]} -gt 0 ]] && printf ' %q' "${FILTRES[@]}"
    echo
    exit 0
fi

mkdir -p "$QUEST3D_LOGS_DIR"
cd "$ICI"
exec "$ICI/quest3d" ${FILTRES[@]+"${FILTRES[@]}"}
