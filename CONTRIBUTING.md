# Contribuer a Quest3D-Diablwow

Merci de votre interet. Les contributions (corrections, fonctions, documentation, traductions) sont
bienvenues par ticket (issue) ou demande de fusion (pull request).

## Regles
- **Licence.** Toute contribution est publiee sous la licence du projet, GNU AGPL-3.0 (`LICENSE`).
- **Aucun contenu du jeu.** Ne proposez aucun fichier tire d'un client World of Warcraft (textures, modeles,
  sons, polices, tables DBC, interface compilee, captures hors celles de `docs/captures/`) ni aucune donnee
  extraite d'un serveur. Le joueur fournit son propre client 3.3.5a.
- **Compilation.** Une contribution compile sur les trois cibles :
  - bureau : `cargo build --release --bin quest3d` ;
  - Android : `cargo ndk -t arm64-v8a -P 30 check --lib --no-default-features --features mobile` ;
  - web : `cargo check --bin quest3d --target wasm32-unknown-unknown --no-default-features --features mobile`.
- **Tests.** `cargo test --bin quest3d` passe ; les tests qui lisent le client s'ignorent sans
  `QUEST3D_MPQ_CLIENT` (dossier `Data` du client).
- **Style.** Suivre le code voisin ; `cargo clippy` sans nouvel avertissement.

## Signature (DCO, optionnelle)
Vous pouvez signer vos commits (`git commit -s`), ce qui ajoute la ligne
`Signed-off-by: Votre Nom <adresse>` : vous attestez alors le Developer Certificate of Origin 1.1
(https://developercertificate.org/), c'est-a-dire que vous avez le droit de soumettre ce code sous la
licence du projet. La signature n'est pas exigee.
