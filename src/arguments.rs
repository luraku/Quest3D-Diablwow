//! TSK-1103 -- arguments de la ligne de commande, d'ou qu'ils viennent.
//!
//! Sur le bureau : `quest3d_plateforme::env::args()`, inchange. Sous Android, la bibliotheque est chargee par
//! `GameActivity` et `args()` y est vide (pas meme le nom du programme) : les options viennent
//! alors de la variable `QUEST3D_ARGS` (posee par `MainActivity` depuis l'extra `args` de
//! l'Intent, ou par l'ecran de demarrage de TSK-1105) puis du fichier
//! `/sdcard/Quest3D/arguments.txt` (une ou plusieurs options par ligne, `#` en commentaire).
//! `args()` rend toujours le nom du programme en premier, comme `quest3d_plateforme::env::args()`.

use std::sync::OnceLock;

/// Meme forme que `quest3d_plateforme::env::args()` : le nom du programme, puis les options.
pub fn args() -> std::vec::IntoIter<String> {
    static ARGS: OnceLock<Vec<String>> = OnceLock::new();
    ARGS.get_or_init(lire).clone().into_iter()
}

#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
fn lire() -> Vec<String> {
    quest3d_plateforme::env::args().collect()
}

#[cfg(target_os = "android")]
fn lire() -> Vec<String> {
    let variable = quest3d_plateforme::env::var("QUEST3D_ARGS").unwrap_or_default();
    let fichier = quest3d_plateforme::fs::read_to_string(FICHIER_ANDROID).unwrap_or_default();
    assembler(&variable, &fichier)
}

/// TSK-1202 : dans le navigateur, `QUEST3D_ARGS` est posee par la page (parametre `args=` de l'adresse).
#[cfg(target_arch = "wasm32")]
fn lire() -> Vec<String> {
    assembler(&quest3d_plateforme::env::var("QUEST3D_ARGS").unwrap_or_default(), "")
}

/// Fichier d'options lu sous Android, a cote des donnees du client.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub const FICHIER_ANDROID: &str = "/sdcard/Quest3D/arguments.txt";

/// Le nom du programme, puis les options de la variable, puis celles du fichier.
#[cfg_attr(not(any(target_os = "android", target_arch = "wasm32")), allow(dead_code))]
pub fn assembler(variable: &str, fichier: &str) -> Vec<String> {
    let mut tout = vec!["quest3d".to_string()];
    tout.extend(decouper(variable));
    for ligne in fichier.lines() {
        let ligne = ligne.trim();
        if ligne.is_empty() || ligne.starts_with('#') {
            continue;
        }
        tout.extend(decouper(ligne));
    }
    tout
}

/// Decoupe comme un shell simple : espaces comme separateurs, guillemets simples ou doubles
/// pour garder un espace dans une valeur (un chemin), barre oblique inverse pour echapper.
pub fn decouper(texte: &str) -> Vec<String> {
    let mut sortie = Vec::new();
    let mut courant = String::new();
    let mut dans_un_mot = false;
    let mut guillemet: Option<char> = None;
    let mut chars = texte.chars();
    while let Some(c) = chars.next() {
        match (c, guillemet) {
            ('\\', _) => {
                if let Some(suivant) = chars.next() {
                    courant.push(suivant);
                    dans_un_mot = true;
                }
            }
            (q @ ('"' | '\''), None) => {
                guillemet = Some(q);
                dans_un_mot = true;
            }
            (q, Some(ouvert)) if q == ouvert => guillemet = None,
            (c, None) if c.is_whitespace() => {
                if dans_un_mot {
                    sortie.push(std::mem::take(&mut courant));
                    dans_un_mot = false;
                }
            }
            (c, _) => {
                courant.push(c);
                dans_un_mot = true;
            }
        }
    }
    if dans_un_mot {
        sortie.push(courant);
    }
    sortie
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoupe_les_options_et_garde_les_valeurs_entre_guillemets() {
        assert_eq!(
            decouper(r#"--solo --solo-zone elwynn --data-source "/sdcard/Quest3D/Data HD" 'a b' c\ d"#),
            vec!["--solo", "--solo-zone", "elwynn", "--data-source", "/sdcard/Quest3D/Data HD", "a b", "c d"]
        );
        assert!(decouper("   ").is_empty());
        assert_eq!(decouper(r#""""#), vec![""], "une valeur vide entre guillemets reste une valeur");
    }

    #[test]
    fn la_variable_puis_le_fichier_apres_le_nom_du_programme() {
        let fichier = "# options du telephone\n--solo\n\n  --solo-bots 3  \n";
        assert_eq!(assembler("--auto-login qatest:qatest", fichier), vec!["quest3d", "--auto-login", "qatest:qatest", "--solo", "--solo-bots", "3"]);
        assert_eq!(assembler("", ""), vec!["quest3d"], "sans rien, le nom du programme seul : `[1..]` reste valide");
    }

    #[test]
    fn sur_le_bureau_les_arguments_du_processus() {
        assert_eq!(args().collect::<Vec<_>>(), quest3d_plateforme::env::args().collect::<Vec<_>>());
    }
}
