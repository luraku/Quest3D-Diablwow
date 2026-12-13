#!/bin/bash
# TSK-1202 : construit le client web dans target-q3d-wasm/web : module wasm (features mobiles), colle
# wasm-bindgen, optimisation wasm-opt (taille), page (web/). Lancer ensuite :
#   target-q3d-ordre/release/quest3d-relais --page target-q3d-wasm/web --assets assets \
#       --autoriser 127.0.0.1:3725,127.0.0.1:8086
# puis ouvrir http://127.0.0.1:8090/ dans Chrome.
# Pre-requis : clang de LLVM >= 18 (Lua et SQLite en wasm32), wasm-bindgen-cli de la version de
# Cargo.lock, binaryen (wasm-opt). OPT=0 saute wasm-opt.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PATH="$HOME/.cargo/bin:$PATH"
export CC_wasm32_unknown_unknown=${CC_wasm32_unknown_unknown:-/opt/homebrew/opt/llvm/bin/clang}
export AR_wasm32_unknown_unknown=${AR_wasm32_unknown_unknown:-$(dirname "$CC_wasm32_unknown_unknown")/llvm-ar}
export RUSTFLAGS='--cfg getrandom_backend="wasm_js"'
export CARGO_TARGET_DIR=target-q3d-wasm
# TSK-1450 : WotLK seul par defaut ; la version privee ajoute Cata 4.4.
FEATURES=mobile
echo "== 1/4 compilation du client (wasm32)"
cargo build --bin quest3d --release --target wasm32-unknown-unknown --no-default-features --features "$FEATURES"
SORTIE=target-q3d-wasm/web
mkdir -p "$SORTIE"
echo "== 2/4 colle JavaScript (wasm-bindgen, ~1 min, silencieux)"
wasm-bindgen --target web --no-typescript --out-dir "$SORTIE" target-q3d-wasm/wasm32-unknown-unknown/release/quest3d.wasm
if [ "${OPT:-1}" != 0 ]; then
  # Extensions que le module emploie (exceptions wasm : setjmp/longjmp de Lua). Pas `-all` : wasm-opt
  # ecrirait alors des encodages que les moteurs refusent (« unknown import kind »).
  echo "== 3/4 optimisation (wasm-opt -Oz, ~4 min, silencieux ; OPT=0 pour sauter)"
  wasm-opt --enable-exception-handling --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
    --enable-mutable-globals --enable-reference-types --enable-multivalue \
    -Oz --strip-debug --strip-producers "$SORTIE/quest3d_bg.wasm" -o "$SORTIE/quest3d_bg.opt.wasm"
  mv "$SORTIE/quest3d_bg.opt.wasm" "$SORTIE/quest3d_bg.wasm"
fi
echo "== 4/4 page"
cp web/index.html web/lancement.js web/lecteur.js web/tranches.js "$SORTIE/"
ls -la "$SORTIE"
