//! TSK-1201 : la part Rust de la libc minimale qui fait tourner Lua 5.1 en wasm32-unknown-unknown
//! (`vendor/lua-src/wasm32-libc`). Le formatage des flottants (`%f %e %g` de `string.format` et
//! `tostring`) est une fonction pure, testee sur bureau ; les exports C n'existent que sur wasm32.

/// `printf` pour un flottant positif ou nul (le signe est pose par l'appelant C), comme la libc :
/// `conv` parmi `f F e E g G`, `prec` deja resolue (6 par defaut), `alt` pour `#`.
pub fn formater_flottant(v: f64, conv: char, prec: usize, alt: bool) -> String {
    let maj = conv.is_ascii_uppercase();
    let casse = |s: String| if maj { s.to_ascii_uppercase() } else { s };
    if v.is_nan() {
        return casse("nan".into());
    }
    if v.is_infinite() {
        return casse("inf".into());
    }
    let s = match conv.to_ascii_lowercase() {
        'f' => fixe(v, prec, alt),
        'e' => scientifique(v, prec, alt),
        _ => {
            let p = prec.max(1);
            let x = if v == 0.0 { 0 } else { exposant(v, p - 1) };
            let mut r = if x < p as i32 && x >= -4 { fixe(v, (p as i32 - 1 - x) as usize, alt) } else { scientifique(v, p - 1, alt) };
            if !alt {
                r = sans_zeros_de_fin(&r);
            }
            r
        }
    };
    casse(s)
}

fn fixe(v: f64, prec: usize, alt: bool) -> String {
    let mut s = format!("{v:.prec$}");
    if alt && prec == 0 {
        s.push('.');
    }
    s
}

/// Exposant decimal apres arrondi a `prec` chiffres apres la virgule (`9.99` en `%.1e` : 1.0e+01).
fn exposant(v: f64, prec: usize) -> i32 {
    let s = format!("{v:.prec$e}");
    s.split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0)
}

fn scientifique(v: f64, prec: usize, alt: bool) -> String {
    let s = format!("{v:.prec$e}");
    let (mantisse, e) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = e.parse().unwrap_or(0);
    let point = if alt && prec == 0 { "." } else { "" };
    format!("{mantisse}{point}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
}

fn sans_zeros_de_fin(s: &str) -> String {
    let (m, e) = match s.find('e') {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, ""),
    };
    let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
    format!("{m}{e}")
}

#[cfg(target_arch = "wasm32")]
mod exports {
    use std::alloc::{alloc, dealloc, realloc as re, Layout};

    const ENTETE: usize = 8;

    fn disposition(taille: usize) -> Option<Layout> {
        Layout::from_size_align(taille.checked_add(ENTETE)?, ENTETE).ok()
    }

    #[no_mangle]
    pub unsafe extern "C" fn malloc(n: usize) -> *mut u8 {
        let Some(l) = disposition(n) else { return std::ptr::null_mut() };
        let p = alloc(l);
        if p.is_null() {
            return p;
        }
        (p as *mut usize).write(n);
        p.add(ENTETE)
    }

    #[no_mangle]
    pub unsafe extern "C" fn free(p: *mut u8) {
        if p.is_null() {
            return;
        }
        let base = p.sub(ENTETE);
        let n = (base as *const usize).read();
        dealloc(base, disposition(n).unwrap());
    }

    #[no_mangle]
    pub unsafe extern "C" fn realloc(p: *mut u8, n: usize) -> *mut u8 {
        if p.is_null() {
            return malloc(n);
        }
        let base = p.sub(ENTETE);
        let ancien = (base as *const usize).read();
        let Some(nouvelle) = disposition(n) else { return std::ptr::null_mut() };
        let q = re(base, disposition(ancien).unwrap(), nouvelle.size());
        if q.is_null() {
            return q;
        }
        (q as *mut usize).write(n);
        q.add(ENTETE)
    }

    #[no_mangle]
    pub unsafe extern "C" fn quest3d_wasm_formater_flottant(v: f64, conv: u8, prec: i32, alt: i32, buf: *mut u8, cap: i32) -> i32 {
        let s = super::formater_flottant(v, conv as char, prec.max(0) as usize, alt != 0);
        let n = s.len().min(cap.max(0) as usize);
        std::ptr::copy_nonoverlapping(s.as_ptr(), buf, n);
        n as i32
    }

    #[no_mangle]
    pub unsafe extern "C" fn quest3d_wasm_lire_flottant(s: *const u8, n: usize) -> f64 {
        let t = std::str::from_utf8(std::slice::from_raw_parts(s, n)).unwrap_or("");
        let t = t.strip_prefix('+').unwrap_or(t);
        t.parse::<f64>().unwrap_or(0.0)
    }

    /// stdout et stderr de Lua (`print` d'origine, erreurs de lauxlib) : rien pour l'instant ;
    /// le moteur remplace `print`.
    #[no_mangle]
    pub unsafe extern "C" fn quest3d_wasm_ecrire(_fd: i32, _s: *const u8, _n: usize) {}
}

#[cfg(test)]
mod tests {
    use super::formater_flottant as f;

    /// TSK-1201 : le script de l'essai wasm (`examples/wasm_essai.rs`) donne sur bureau, avec la vraie
    /// libc, exactement le texte obtenu en wasm32 (`docs/audits/TSK-1201/2026-11-12-essai/resultat.txt`).
    #[test]
    fn l_essai_wasm_donne_le_meme_texte_que_le_bureau() {
        let script = include_str!("../examples/wasm_essai.rs");
        let debut = script.find("r#\"").unwrap() + 3;
        let fin = script[debut..].find("\"#").unwrap() + debut;
        let engine = crate::LuaEngine::new().unwrap();
        let texte: String = engine.lua.load(&script[debut..fin]).set_name("quest3d-lua/examples/wasm_essai.rs:33:40").eval().unwrap();
        let attendu = "pcall=false:[string \"quest3d-lua/examples/wasm_essai.rs:33:40\"]:3: boum
index=false:[string \"quest3d-lua/examples/wasm_essai.rs:33:40\"]:5: attempt to index local 't' (a nil value)
format= 3.14|42|ff|ok|0.1|1.234500e+03
nombres=0.33333333333333,100,2147483648,31,125
somme=1001000
gsub=B0nj0ur Azer0th
cadre=EssaiWasm:120
erreur_c=false";
        assert_eq!(texte, attendu);
    }

    /// Les formats de `string.format` et `tostring` (`%.14g`) donnent la meme chose que la libc.
    #[test]
    #[allow(clippy::approx_constant)] // TSK-1417 : 3.14159 est une valeur a formater, pas PI.
    fn le_formatage_suit_printf() {
        assert_eq!(f(3.14159, 'f', 2, false), "3.14");
        assert_eq!(f(0.5, 'f', 0, false), "0");
        assert_eq!(f(2.0, 'f', 0, true), "2.");
        assert_eq!(f(1234.5, 'e', 2, false), "1.23e+03");
        assert_eq!(f(0.000123, 'E', 1, false), "1.2E-04");
        assert_eq!(f(100.0, 'g', 14, false), "100");
        assert_eq!(f(0.1, 'g', 14, false), "0.1");
        assert_eq!(f(1e20, 'g', 14, false), "1e+20");
        assert_eq!(f(123456789012345.0, 'g', 14, false), "1.2345678901234e+14");
        assert_eq!(f(0.0001, 'g', 6, false), "0.0001");
        assert_eq!(f(0.00001, 'g', 6, false), "1e-05");
        assert_eq!(f(9.99, 'g', 2, false), "10");
        assert_eq!(f(1.5, 'g', 6, true), "1.50000");
        assert_eq!(f(0.0, 'g', 14, false), "0");
        assert_eq!(f(f64::INFINITY, 'g', 6, false), "inf");
        assert_eq!(f(f64::NAN, 'F', 6, false), "NAN");
    }
}
