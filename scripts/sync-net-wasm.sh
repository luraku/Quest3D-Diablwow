#!/usr/bin/env bash
# TSK-133 -- pipeline "Bevy d'abord" : toute évolution de quest3d-net se
# valide côté natif (Bevy) avant toute synchronisation wasm/JS, jamais
# l'inverse, pour ne jamais bloquer/risquer le client Bevy sur un souci
# wasm-only. S'arrête au premier échec (set -e).
#
# Environnement requis (TSK-125) : le rustc d'Homebrew sur PATH n'a pas la
# target wasm32-unknown-unknown -- RUSTC doit pointer sur celui géré par
# rustup pour que les étapes wasm compilent.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
QUEST3D_DIR="$(dirname "$SCRIPT_DIR")"
FRONTEND_DIR="$QUEST3D_DIR/../quest-manager/frontend"

WASM_RUSTC="${RUSTC:-$HOME/.cargo/bin/rustc}"

echo "==> [1/3] build natif (quest3d, Bevy)"
# Pas de RUSTC ici : le rustc par défaut (Homebrew) est celui qui a produit
# le `target/` existant -- forcer un autre rustc (rustup) fait échouer le
# lien avec des artefacts en cache compilés par une version différente.
(cd "$QUEST3D_DIR" && cargo build --bin quest3d)

echo "==> [2/3] build croisé wasm32 (quest3d-net)"
# RUSTC scoped à cette étape (et à la suivante) seulement : le rustc
# Homebrew sur PATH n'a pas la target wasm32-unknown-unknown (TSK-125).
(cd "$QUEST3D_DIR" && RUSTC="$WASM_RUSTC" cargo build --target wasm32-unknown-unknown -p quest3d-net)

echo "==> [3/3] wasm-pack (bindings JS)"
# wasm-pack résout la target via `rustc` sur PATH (pas juste RUSTC) --
# faire passer devant celui de rustup (`~/.cargo/bin`), qui a la target
# wasm32-unknown-unknown ; celui d'Homebrew (PATH par défaut) ne l'a pas.
(cd "$FRONTEND_DIR" && PATH="$(dirname "$WASM_RUSTC"):$PATH" RUSTC="$WASM_RUSTC" npm run build:wasm)

echo "==> OK -- natif Bevy, wasm32 et bindings JS synchronisés."
