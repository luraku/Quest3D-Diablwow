//! TSK-977 -- synthese vocale des textes de quete, de dialogue et des livres. Voix du systeme par
//! sous-processus (PowerShell `System.Speech` sous Windows, `say` sous macOS, `espeak-ng` sous
//! Linux) ou `piper` (modele `QUEST3D_PIPER_MODEL`, WAV joue par le moteur audio). File de phrases,
//! une a la fois ; `/tts <texte>|stop|on|off` ; declencheurs Lua sur `QUEST_DETAIL`, `GOSSIP_SHOW`,
//! `ITEM_TEXT_READY` (installes par l'hote apres le FrameXML) ; le texte est nettoye de ses balises.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use bevy::audio::{AudioPlayer, AudioSource, PlaybackSettings};
use bevy::prelude::*;

#[derive(Resource)]
pub struct Tts {
    /// 0 arret, 1 voix du systeme, 2 piper.
    pub mode: u8,
    /// Debit relatif (1 = normal).
    pub debit: f32,
    /// Lecture automatique des quetes, dialogues et livres.
    pub automatique: bool,
    pub file: VecDeque<String>,
    pub en_cours: Option<Lecture>,
}

impl Default for Tts {
    fn default() -> Self {
        Self { mode: 0, debit: 1.0, automatique: true, file: VecDeque::new(), en_cours: None }
    }
}

pub struct Lecture {
    pub enfant: Child,
    /// Fichier WAV a jouer a la fin (piper).
    pub wav: Option<PathBuf>,
}

/// Retire les balises du client : couleurs `|cAARRGGBB...|r`, liens `|H...|h[texte]|h`, textures
/// `|T...|t`, sauts `$B`, `|n`, espaces multiples. Les `$N`, `$C`, `$R`, `$G` sont remplaces en Lua
/// (nom, classe, race, genre du joueur) avant l'envoi.
pub fn nettoyer(texte: &str) -> String {
    let mut s = String::with_capacity(texte.len());
    let mut reste = texte;
    while !reste.is_empty() {
        if let Some(r) = reste.strip_prefix("|c") {
            reste = r.get(8..).unwrap_or("");
        } else if let Some(r) = reste.strip_prefix("|r") {
            reste = r;
        } else if let Some(r) = reste.strip_prefix("|H") {
            // |Htype:...|h[texte]|h : on garde le texte entre crochets.
            match r.find("|h") {
                Some(i) => reste = &r[i + 2..],
                None => reste = "",
            }
        } else if let Some(r) = reste.strip_prefix("|h") {
            reste = r;
        } else if let Some(r) = reste.strip_prefix("|T") {
            match r.find("|t") {
                Some(i) => reste = &r[i + 2..],
                None => reste = "",
            }
        } else if let Some(r) = reste.strip_prefix("|n").or_else(|| reste.strip_prefix("$B")).or_else(|| reste.strip_prefix("$b")) {
            s.push('\n');
            reste = r;
        } else if let Some(r) = reste.strip_prefix("||") {
            s.push('|');
            reste = r;
        } else {
            let c = reste.chars().next().unwrap();
            if c != '[' && c != ']' {
                s.push(c);
            }
            reste = &reste[c.len_utf8()..];
        }
    }
    s.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// La commande de la voix du systeme pour cette plateforme (`None` si aucune).
pub fn commande_systeme(debit: f32, voix: Option<&str>) -> Option<(String, Vec<String>)> {
    if cfg!(target_os = "windows") {
        let taux = ((debit - 1.0) * 10.0).round().clamp(-10.0, 10.0) as i32;
        let choix = voix.map(|v| format!("$s.SelectVoice('{}');", v.replace('\'', ""))).unwrap_or_default();
        Some(("powershell".into(), vec!["-NoProfile".into(), "-Command".into(), format!("Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = {taux}; {choix} $s.Speak([Console]::In.ReadToEnd())")]))
    } else if cfg!(target_os = "macos") {
        let mut a = vec!["-r".to_string(), format!("{}", (180.0 * debit).round() as i32)];
        if let Some(v) = voix {
            a.extend(["-v".to_string(), v.to_string()]);
        }
        Some(("say".into(), a))
    } else {
        let mut a = vec!["-s".to_string(), format!("{}", (160.0 * debit).round() as i32)];
        if let Some(v) = voix {
            a.extend(["-v".to_string(), v.to_string()]);
        }
        Some(("espeak-ng".into(), a))
    }
}

fn lancer(texte: &str, mode: u8, debit: f32) -> Result<Lecture, String> {
    let voix = quest3d_plateforme::env::var("QUEST3D_TTS_VOICE").ok().filter(|v| !v.trim().is_empty());
    if mode == 2 {
        let modele = quest3d_plateforme::env::var("QUEST3D_PIPER_MODEL").map_err(|_| "QUEST3D_PIPER_MODEL (modele .onnx) non defini")?;
        let piper = quest3d_plateforme::env::var("QUEST3D_PIPER").unwrap_or_else(|_| "piper".to_string());
        let wav = crate::chemins::dossier_des_logs().join("tts.wav");
        let mut enfant = Command::new(piper)
            .args(["--model", &modele, "--output_file", &wav.to_string_lossy(), "--length_scale", &format!("{:.2}", 1.0 / debit.max(0.2))])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("piper : {e}"))?;
        if let Some(mut e) = enfant.stdin.take() {
            let _ = e.write_all(texte.as_bytes());
        }
        return Ok(Lecture { enfant, wav: Some(wav) });
    }
    let (programme, args) = commande_systeme(debit, voix.as_deref()).ok_or("aucune voix du systeme")?;
    let mut enfant = Command::new(&programme).args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("{programme} : {e}"))?;
    if let Some(mut e) = enfant.stdin.take() {
        let _ = e.write_all(texte.as_bytes());
    }
    Ok(Lecture { enfant, wav: None })
}

impl Tts {
    pub fn arreter(&mut self) {
        self.file.clear();
        if let Some(mut l) = self.en_cours.take() {
            let _ = l.enfant.kill();
            let _ = l.enfant.wait();
        }
    }
}

/// Ordres `tts` de Lua, file de lecture, fin des sous-processus (et lecture du WAV de piper).
pub fn tts_system(mut tts: ResMut<Tts>, mut commands: Commands, mut sons: ResMut<Assets<AudioSource>>, lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>, mut chat: Option<ResMut<crate::chat_ui::ChatLog>>) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let mut ordres = Vec::new();
    {
        let mut st = engine.state.write();
        st.intentions_quest3d.retain(|(c, a)| {
            if c == "tts" {
                ordres.push(a.clone());
                false
            } else {
                true
            }
        });
        st.tts_automatique = tts.mode > 0 && tts.automatique;
    }
    for ordre in ordres {
        let (verbe, reste) = ordre.split_once(char::is_whitespace).map(|(a, b)| (a, b.trim())).unwrap_or((ordre.as_str(), ""));
        let message = match verbe {
            "stop" => {
                tts.arreter();
                Some("lecture arretee".to_string())
            }
            "on" => {
                if tts.mode == 0 {
                    tts.mode = 1;
                }
                tts.automatique = true;
                Some("lecture automatique activee".to_string())
            }
            "off" => {
                tts.automatique = false;
                tts.arreter();
                Some("lecture automatique coupee".to_string())
            }
            "auto" => {
                // Declenche par les evenements ; ignore si la lecture automatique est coupee.
                if tts.mode > 0 && tts.automatique {
                    let t = nettoyer(reste);
                    if !t.is_empty() {
                        tts.file.push_back(t);
                    }
                }
                None
            }
            _ => {
                let t = nettoyer(&ordre);
                if t.is_empty() {
                    None
                } else if tts.mode == 0 {
                    Some("synthese vocale coupee (quest3dTTS 1 ou 2)".to_string())
                } else {
                    tts.file.push_back(t);
                    None
                }
            }
        };
        if let Some(m) = message {
            info!("[tts] {m}");
            if let Some(c) = chat.as_deref_mut() {
                c.push_system(&format!("Voix : {m}"));
            }
        }
    }
    // Fin du sous-processus courant.
    if let Some(l) = tts.en_cours.as_mut() {
        match l.enfant.try_wait() {
            Ok(Some(statut)) => {
                let wav = l.wav.take();
                tts.en_cours = None;
                if let Some(w) = wav.filter(|_| statut.success()) {
                    if let Ok(octets) = quest3d_plateforme::fs::read(&w) {
                        let source = sons.add(AudioSource { bytes: octets.into() });
                        commands.spawn((AudioPlayer(source), PlaybackSettings::DESPAWN));
                    }
                }
            }
            Ok(None) => {}
            Err(_) => tts.en_cours = None,
        }
    }
    if tts.en_cours.is_none() && tts.mode > 0 {
        if let Some(texte) = tts.file.pop_front() {
            match lancer(&texte, tts.mode, tts.debit) {
                Ok(l) => tts.en_cours = Some(l),
                Err(e) => {
                    warn!("[tts] {e}");
                    if let Some(c) = chat.as_deref_mut() {
                        c.push_system(&format!("Voix : {e}"));
                    }
                    tts.file.clear();
                }
            }
        }
    }
}

pub fn fermer_a_la_sortie_system(mut sorties: MessageReader<AppExit>, mut tts: ResMut<Tts>) {
    if sorties.read().next().is_some() {
        tts.arreter();
    }
}

pub struct TtsPlugin;

impl Plugin for TtsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Tts>().add_systems(Update, (tts_system, fermer_a_la_sortie_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nettoyage_des_balises() {
        assert_eq!(nettoyer("|cff00ff00Bonjour|r, voici |Hitem:1:0|h[une epee]|h.$BSuite  ici|T x.blp:0|t !"), "Bonjour, voici une epee.\nSuite ici !");
        assert_eq!(nettoyer("  a  ||  b "), "a | b");
        let (p, a) = commande_systeme(1.5, Some("Thomas")).unwrap();
        assert!(!p.is_empty() && a.iter().any(|x| x.contains("Thomas")));
    }
}
