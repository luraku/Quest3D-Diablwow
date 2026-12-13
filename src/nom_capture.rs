//! TSK-798 -- nom des captures d'ecran : personnage, date, zone, coordonnees,
//! suffixe pseudo-aleatoire, pour retrouver et citer une image sans l'ouvrir.
//!
//! `Toile_20261007-154530_stormwind-city_-8913_554_a3f9.jpg`

/// Rend un texte sur de pour un nom de fichier : minuscules, accents retires,
/// tout caractere hors lettres et chiffres devient un tiret.
pub fn tranche(texte: &str) -> String {
    let mut sortie = String::new();
    for c in texte.chars() {
        let c = match c {
            'à' | 'â' | 'ä' | 'á' | 'À' | 'Â' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' => 'e',
            'î' | 'ï' | 'í' | 'Î' => 'i',
            'ô' | 'ö' | 'ó' | 'Ô' => 'o',
            'ù' | 'û' | 'ü' | 'ú' | 'Ù' => 'u',
            'ç' | 'Ç' => 'c',
            c => c.to_ascii_lowercase(),
        };
        if c.is_ascii_alphanumeric() {
            sortie.push(c);
        } else if !sortie.ends_with('-') && !sortie.is_empty() {
            sortie.push('-');
        }
    }
    sortie.trim_end_matches('-').to_string()
}

/// Date `AAAAMMJJ-HHMMSS` en UTC depuis des secondes Unix (sans dependance).
pub fn date_utc(secondes: u64) -> String {
    let jours = (secondes / 86_400) as i64;
    let reste = secondes % 86_400;
    // Algorithme de Howard Hinnant (jours depuis 1970 -> date civile).
    let z = jours + 719_468;
    let ere = z.div_euclid(146_097);
    let jde = z.rem_euclid(146_097);
    let annee_ere = (jde - jde / 1_460 + jde / 36_524 - jde / 146_096) / 365;
    let mut annee = annee_ere + ere * 400;
    let jour_annee = jde - (365 * annee_ere + annee_ere / 4 - annee_ere / 100);
    let mp = (5 * jour_annee + 2) / 153;
    let jour = jour_annee - (153 * mp + 2) / 5 + 1;
    let mois = if mp < 10 { mp + 3 } else { mp - 9 };
    if mois <= 2 {
        annee += 1;
    }
    format!("{annee:04}{mois:02}{jour:02}-{:02}{:02}{:02}", reste / 3_600, (reste % 3_600) / 60, reste % 60)
}

/// Nom de fichier (sans extension) d'une capture.
pub fn nom(perso: Option<&str>, zone: &str, position: Option<(f32, f32)>, secondes: u64, nanos: u32) -> String {
    let perso = perso.map(tranche).filter(|p| !p.is_empty()).unwrap_or_else(|| "hors-jeu".to_string());
    let zone = Some(tranche(zone)).filter(|z| !z.is_empty()).unwrap_or_else(|| "zone-inconnue".to_string());
    let lieu = match position {
        Some((x, y)) => format!("{}_{}", x.round() as i32, y.round() as i32),
        None => "sans-position".to_string(),
    };
    // Quatre chiffres hexadecimaux tires des nanosecondes : evite les collisions
    // de deux captures dans la meme seconde.
    let suffixe = (nanos ^ (nanos >> 16)) & 0xFFFF;
    format!("{}_{}_{zone}_{lieu}_{suffixe:04x}", capitaliser(&perso), date_utc(secondes))
}

/// Fichier `.json` voisin de la capture : ce que le nom ne peut pas porter.
pub fn ecrire_meta(image: &std::path::Path, perso: Option<&str>, zone: &str, position: Option<(f32, f32)>) {
    let pos = position.map_or("null".to_string(), |(x, y)| format!("[{x:.2}, {y:.2}]"));
    let json = format!(
        "{{\n  \"build\": \"{}\",\n  \"personnage\": \"{}\",\n  \"zone\": \"{}\",\n  \"position_monde\": {pos}\n}}\n",
        env!("QUEST3D_BUILD").replace('"', "'"),
        perso.unwrap_or("").replace('"', "'"),
        zone.replace('"', "'"),
    );
    let _ = quest3d_plateforme::fs::write(image.with_extension("json"), json);
}

fn capitaliser(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|p| p.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_date_est_celle_du_calendrier() {
        assert_eq!(date_utc(0), "19700101-000000");
        // 2026-10-07 15:45:30 UTC
        assert_eq!(date_utc(1_791_387_930), "20261007-154530");
    }

    #[test]
    fn le_nom_porte_personnage_zone_et_coordonnees() {
        let n = nom(Some("Toile"), "Stormwind City", Some((-8913.4, 554.2)), 1_791_387_930, 0xA3F9);
        assert_eq!(n, "Toile_20261007-154530_stormwind-city_-8913_554_a3f9");
    }

    #[test]
    fn les_accents_et_caracteres_interdits_sont_retires() {
        assert_eq!(tranche("Forêt d'Elwynn / Ouest"), "foret-d-elwynn-ouest");
        assert_eq!(nom(None, "", None, 0, 1), "Hors-jeu_19700101-000000_zone-inconnue_sans-position_0001");
    }
}
