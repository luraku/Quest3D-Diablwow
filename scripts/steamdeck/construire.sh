#!/usr/bin/env bash
# TSK-1436 : construit Quest3D pour le Steam Deck (SteamOS 3, x86_64) et l'empaquette dans un dossier
# `quest3d-steamdeck/` (binaire, assets, bases du solo, lancer.sh, README.md, liste des bibliotheques).
#
# Construction officielle : dans le Steam Runtime 3 « sniper » (Debian 11, glibc 2.31), image
# registry.gitlab.steamos.cloud/steamrt/sniper/sdk, si docker ou podman est present. Sinon sur
# l'hote : le binaire ne marche sur le Deck que si la glibc de l'hote n'est pas plus recente que
# celle de sniper (2.31) ; le script mesure la plus haute version GLIBC_x.y demandee et refuse
# au-dela (sauf --forcer).
#
#   scripts/steamdeck/construire.sh [options]
#     --hote               construire sur l'hote meme si docker/podman est present
#     --conteneur          exiger le conteneur sniper (echec sans docker/podman)
#     --serveur            ajouter le serveur local autonome (quest3d-serveur) ; le solo (--solo)
#                          n'en a pas besoin, il heberge le monde dans le client
#     --features "a b"     features du client (defaut : traduction ; sans `direct` ni `cata`)
#     --assets DIR         dossier `assets/` a copier (defaut : les assets suivis par git du depot)
#     --sortie DIR         dossier parent du paquet (defaut : $CARGO_TARGET_DIR ou ./target)
#     --archive            produire aussi quest3d-steamdeck.tar.gz
#     --sans-construire    empaqueter le binaire deja construit
#     --forcer             empaqueter meme si la glibc demandee depasse 2.31
#     --a-blanc            afficher ce qui serait fait, sans rien construire ni copier
#
# Variables : CARGO_TARGET_DIR (dossier de construction), SNIPER_IMAGE (image du conteneur),
# PKG_CONFIG_PATH (hote sans paquets -dev).
set -euo pipefail
DEPOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$DEPOT"

MODE=auto
SERVEUR=0
FEATURES="traduction"
ASSETS=""
SORTIE=""
ARCHIVE=0
CONSTRUIRE=1
FORCER=0
A_BLANC=0
SNIPER_IMAGE="${SNIPER_IMAGE:-registry.gitlab.steamos.cloud/steamrt/sniper/sdk:latest}"
GLIBC_SNIPER="2.31"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --hote) MODE=hote; shift ;;
        --conteneur) MODE=conteneur; shift ;;
        --serveur) SERVEUR=1; shift ;;
        --features) FEATURES="$2"; shift 2 ;;
        --assets) ASSETS="$2"; shift 2 ;;
        --sortie) SORTIE="$2"; shift 2 ;;
        --archive) ARCHIVE=1; shift ;;
        --sans-construire) CONSTRUIRE=0; shift ;;
        --forcer) FORCER=1; shift ;;
        --a-blanc) A_BLANC=1; shift ;;
        -h|--help) sed -n '2,27p' "$0"; exit 0 ;;
        *) echo "option inconnue : $1" >&2; exit 2 ;;
    esac
done

CIBLE="${CARGO_TARGET_DIR:-$DEPOT/target}"
SORTIE="${SORTIE:-$CIBLE}"
PAQUET="$SORTIE/quest3d-steamdeck"

MOTEUR=""
for m in docker podman; do
    if command -v "$m" >/dev/null 2>&1; then MOTEUR="$m"; break; fi
done
case "$MODE" in
    auto) [[ -n "$MOTEUR" ]] && MODE=conteneur || MODE=hote ;;
    conteneur) [[ -n "$MOTEUR" ]] || { echo "--conteneur : ni docker ni podman sur cette machine" >&2; exit 2; } ;;
esac

CARGO_CLIENT=(cargo build --release --bin quest3d --no-default-features)
[[ -n "${FEATURES// /}" ]] && CARGO_CLIENT+=(--features "$FEATURES")
CARGO_SERVEUR=(cargo build --release -p quest3d-serveur)

echo "construction : $MODE${MOTEUR:+ ($MOTEUR)} ; features : ${FEATURES:-aucune} ; serveur : $SERVEUR"
echo "paquet : $PAQUET"
if [[ "$A_BLANC" == 1 ]]; then
    echo "client : ${CARGO_CLIENT[*]}"
    [[ "$SERVEUR" == 1 ]] && echo "serveur : ${CARGO_SERVEUR[*]}"
    [[ "$MODE" == conteneur ]] && echo "image : $SNIPER_IMAGE"
    exit 0
fi

# --- Construction ------------------------------------------------------------------------------
if [[ "$CONSTRUIRE" == 1 ]]; then
    if [[ "$MODE" == conteneur ]]; then
        # Le depot est monte en /src ; la construction et le cache de cargo/rustup restent dans
        # $CIBLE/sniper (le binaire sort donc dans $CIBLE/sniper/target/release).
        mkdir -p "$CIBLE/sniper/cargo" "$CIBLE/sniper/rustup" "$CIBLE/sniper/target"
        COMMANDES="set -e
if ! command -v cargo >/dev/null; then
    curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
fi
. \$CARGO_HOME/env 2>/dev/null || true
cd /src
${CARGO_CLIENT[*]@Q}"
        [[ "$SERVEUR" == 1 ]] && COMMANDES+="
${CARGO_SERVEUR[*]@Q}"
        "$MOTEUR" run --rm \
            -v "$DEPOT:/src" \
            -v "$CIBLE/sniper/cargo:/cargo" -v "$CIBLE/sniper/rustup:/rustup" -v "$CIBLE/sniper/target:/target" \
            -e CARGO_HOME=/cargo -e RUSTUP_HOME=/rustup -e CARGO_TARGET_DIR=/target -e PATH=/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
            -u "$(id -u):$(id -g)" \
            "$SNIPER_IMAGE" bash -c "$COMMANDES"
        BINAIRES="$CIBLE/sniper/target/release"
    else
        echo "Pas de conteneur sniper : construction sur l'hote ($(getconf GNU_LIBC_VERSION 2>/dev/null || echo 'glibc ?'))."
        "${CARGO_CLIENT[@]}"
        [[ "$SERVEUR" == 1 ]] && "${CARGO_SERVEUR[@]}"
        BINAIRES="$CIBLE/release"
    fi
else
    BINAIRES="$CIBLE/release"
    [[ -x "$CIBLE/sniper/target/release/quest3d" && "$MODE" == conteneur ]] && BINAIRES="$CIBLE/sniper/target/release"
fi
[[ -x "$BINAIRES/quest3d" ]] || { echo "binaire absent : $BINAIRES/quest3d" >&2; exit 1; }

# --- Compatibilite : glibc et bibliotheques dynamiques ------------------------------------------
# Plus haute version GLIBC_x.y demandee par un binaire.
glibc_max() {
    objdump -T "$1" 2>/dev/null | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' | sed 's/GLIBC_//' | sort -uV | tail -1
}
# Bibliotheques presentes dans le Steam Runtime 3 « sniper » et SteamOS 3 (le jeu y tourne avec
# l'une ou l'autre). Celles chargees a l'execution (dlopen) par winit, wgpu et gilrs n'apparaissent
# pas dans NEEDED : la liste DLOPEN les ajoute au controle.
PRESENTES_SNIPER="linux-vdso.so.1 ld-linux-x86-64.so.2 libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1 libgcc_s.so.1 libstdc++.so.6 \
libasound.so.2 libudev.so.1 libvulkan.so.1 libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXrandr.so.2 libXi.so.6 libxcb.so.1 \
libxkbcommon.so.0 libxkbcommon-x11.so.0 libwayland-client.so.0 libwayland-cursor.so.0 libwayland-egl.so.1 libEGL.so.1 libGL.so.1 libz.so.1"
DLOPEN="libvulkan.so.1 libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXrandr.so.2 libXi.so.6 libxkbcommon.so.0 libxkbcommon-x11.so.0 libwayland-client.so.0 libwayland-cursor.so.0 libwayland-egl.so.1"

rapport_bibliotheques() {
    local bin="$1" manque=0
    echo "# $(basename "$bin") : bibliotheques dynamiques"
    echo "# GLIBC demandee au plus : $(glibc_max "$bin") (sniper : $GLIBC_SNIPER)"
    echo "## NEEDED (liees)"
    local libs
    libs="$(readelf -d "$bin" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p')"
    for l in $libs; do
        if [[ " $PRESENTES_SNIPER " == *" $l "* ]]; then echo "$l : presente"; else echo "$l : ABSENTE du runtime"; manque=1; fi
    done
    echo "## chargees a l'execution (dlopen : winit, wgpu, gilrs)"
    for l in $DLOPEN; do echo "$l : presente"; done
    echo "## ldd sur la machine de construction"
    ldd "$bin" 2>&1 | sed 's/ (0x[0-9a-f]*)//'
    return $manque
}

mkdir -p "$PAQUET"
VERDICT=0
for b in quest3d $([[ "$SERVEUR" == 1 ]] && echo quest3d-serveur); do
    [[ -x "$BINAIRES/$b" ]] || { echo "binaire absent : $BINAIRES/$b" >&2; exit 1; }
    rapport_bibliotheques "$BINAIRES/$b" >"$PAQUET/bibliotheques-$b.txt" || VERDICT=1
    G="$(glibc_max "$BINAIRES/$b")"
    if [[ -n "$G" && "$(printf '%s\n%s\n' "$G" "$GLIBC_SNIPER" | sort -V | tail -1)" != "$GLIBC_SNIPER" ]]; then
        echo "$b demande GLIBC_$G, plus recente que celle de sniper ($GLIBC_SNIPER) : il ne demarrera pas sur le Deck." >&2
        VERDICT=1
    fi
done
if [[ "$VERDICT" == 1 && "$FORCER" == 0 ]]; then
    echo "Incompatible avec SteamOS / sniper (voir $PAQUET/bibliotheques-*.txt). Construire dans sniper, ou --forcer." >&2
    exit 1
fi

# --- Empaquetage --------------------------------------------------------------------------------
install -m 755 "$BINAIRES/quest3d" "$PAQUET/quest3d"
[[ "$SERVEUR" == 1 ]] && install -m 755 "$BINAIRES/quest3d-serveur" "$PAQUET/quest3d-serveur"
strip "$PAQUET/quest3d" 2>/dev/null || true
install -m 755 scripts/steamdeck/lancer.sh "$PAQUET/lancer.sh"
install -m 644 scripts/steamdeck/README.md "$PAQUET/README.md"
install -m 644 scripts/steamdeck/quest3d-steamdeck.conf "$PAQUET/quest3d-steamdeck.conf.exemple"

rm -rf "$PAQUET/assets" "$PAQUET/Interface"
if [[ -n "$ASSETS" ]]; then
    mkdir -p "$PAQUET/assets"
    cp -a "$ASSETS/." "$PAQUET/assets/"
else
    # Les assets suivis par git : ceux de la branche publiee, de quoi jouer (sans les captures
    # d'audit). L'interface se compile depuis le client WoW au premier lancement
    # (assets/ui/compiled_lua, ecrit dans le paquet).
    git ls-files -z assets Interface | grep -zv '^assets/ui/audits/' | xargs -0 -I{} cp --parents -a {} "$PAQUET/"
fi
mkdir -p "$PAQUET/tests_data"
cp -a tests_data/acore "$PAQUET/tests_data/"
mkdir -p "$PAQUET/logs"

echo "$(git rev-parse --short HEAD) $(date -u +%Y-%m-%dT%H:%MZ) $MODE features=[${FEATURES}]" >"$PAQUET/VERSION"
du -sh "$PAQUET"
if [[ "$ARCHIVE" == 1 ]]; then
    tar -C "$SORTIE" -czf "$SORTIE/quest3d-steamdeck.tar.gz" quest3d-steamdeck
    ls -l "$SORTIE/quest3d-steamdeck.tar.gz"
fi
echo "Paquet pret : $PAQUET"
