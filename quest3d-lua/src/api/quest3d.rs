//! TSK-960 -- API propre a Quest3D (`Quest3D_*`), au-dela de celle de Blizzard. Premiere
//! fonction : la transmogrification visuelle locale (`/transmog`), qui change l'apparence de
//! l'equipement du joueur sur sa machine seulement, sans rien envoyer au serveur.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::LuaGameState;

/// Noms d'emplacement acceptes par `/transmog`, vers l'indice 0..=18 (`INVSLOT_*` - 1).
pub const EMPLACEMENTS: &[(&str, usize)] = &[
    ("head", 0), ("tete", 0), ("neck", 1), ("shoulder", 2), ("epaules", 2), ("shirt", 3), ("chemise", 3), ("chest", 4), ("torse", 4),
    ("waist", 5), ("taille", 5), ("legs", 6), ("jambes", 6), ("feet", 7), ("pieds", 7), ("wrist", 8), ("poignets", 8), ("hands", 9),
    ("mains", 9), ("finger1", 10), ("finger2", 11), ("trinket1", 12), ("trinket2", 13), ("back", 14), ("dos", 14), ("cape", 14),
    ("mainhand", 15), ("main", 15), ("offhand", 16), ("gauche", 16), ("ranged", 17), ("distance", 17), ("tabard", 18),
];

pub fn emplacement(nom: &str) -> Option<usize> {
    let n = nom.trim().to_ascii_lowercase();
    if let Ok(i) = n.parse::<usize>() {
        return (1..=19).contains(&i).then_some(i - 1);
    }
    EMPLACEMENTS.iter().find(|(e, _)| *e == n).map(|(_, i)| *i)
}

/// `item:12345` d'un lien, ou un nombre.
pub fn entree(texte: &str) -> Option<u32> {
    let t = texte.trim();
    if let Some(i) = t.find("item:") {
        let reste = &t[i + 5..];
        let fin = reste.find(|c: char| !c.is_ascii_digit()).unwrap_or(reste.len());
        return reste[..fin].parse().ok();
    }
    t.parse().ok()
}

/// TSK-979 : la table des ecouteurs de paquets (opcode -> liste de fonctions).
fn ecouteurs_de_paquets(lua: &Lua) -> LuaResult<LuaTable> {
    let globals = lua.globals();
    match globals.get::<Option<LuaTable>>("__QUEST3D_PACKET_LISTENERS__")? {
        Some(t) => Ok(t),
        None => {
            let t = lua.create_table()?;
            globals.set("__QUEST3D_PACKET_LISTENERS__", t.clone())?;
            Ok(t)
        }
    }
}

/// TSK-979 : l'addon appelant, d'apres la pile Lua : les fichiers d'addon sont charges sous le nom
/// `Addon/fichier.lua` (`addon_loader`). Sans fichier d'addon dans la pile (FrameXML, chat, hote),
/// `None`.
pub fn addon_appelant(lua: &Lua) -> Option<String> {
    for niveau in 1..12 {
        let Some(d) = lua.inspect_stack(niveau) else { break };
        let src = d.source();
        let Some(source) = src.source.as_deref() else { continue };
        let source = source.trim_start_matches(['@', '=']);
        // Les chunks de l'hote portent `fichier.rs:ligne:colonne`, le FrameXML `Interface/...`.
        if !source.to_lowercase().ends_with(".lua") {
            continue;
        }
        if let Some((addon, _)) = source.split_once('/') {
            if !addon.is_empty() && !addon.contains(' ') && !addon.starts_with("Interface") {
                return Some(addon.to_string());
            }
        }
    }
    None
}

/// TSK-979 : erreur Lua si l'addon appelant n'a pas la permission (`*` les accorde toutes).
pub fn verifier_la_permission(lua: &Lua, state: &Arc<RwLock<LuaGameState>>, permission: &str) -> LuaResult<()> {
    let Some(addon) = addon_appelant(lua) else { return Ok(()) };
    let st = state.read();
    let accordees = st.permissions_quest3d.get(&addon.to_lowercase());
    if accordees.is_some_and(|p| p.iter().any(|x| x == permission || x == "*")) {
        return Ok(());
    }
    Err(LuaError::RuntimeError(format!("{addon} : permission Quest3D « {permission} » absente (## X-Quest3D-Permissions: {permission})")))
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();
    // Quest3D_SetTransmog(slot, itemId|nil) -> bool
    let st = state.clone();
    globals.set("Quest3D_SetTransmog", lua.create_function(move |_, (slot, objet): (LuaValue, Option<LuaValue>)| {
        let i = match &slot {
            LuaValue::Integer(n) => (*n as usize).checked_sub(1).filter(|i| *i < 19),
            LuaValue::Number(n) => (*n as usize).checked_sub(1).filter(|i| *i < 19),
            LuaValue::String(s) => emplacement(&s.to_string_lossy()),
            _ => None,
        };
        let Some(i) = i else { return Ok(false) };
        let id = match objet {
            None | Some(LuaValue::Nil) | Some(LuaValue::Boolean(false)) => 0,
            Some(LuaValue::Integer(n)) => n.max(0) as u32,
            Some(LuaValue::Number(n)) => n.max(0.0) as u32,
            Some(LuaValue::String(s)) => entree(&s.to_string_lossy()).unwrap_or(0),
            _ => 0,
        };
        let mut s = st.write();
        s.transmog[i] = id;
        s.transmog_modifiee = true;
        Ok(true)
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_GetTransmog", lua.create_function(move |_, slot: usize| {
        Ok(slot.checked_sub(1).filter(|i| *i < 19).map(|i| st.read().transmog[i]).filter(|id| *id != 0))
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_ClearTransmog", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.transmog = [0; 19];
        s.transmog_modifiee = true;
        Ok(())
    })?)?;
    // TSK-977 : Quest3D_Speak(texte) et /tts ; les cadres de lecture automatique sont installes par
    // Quest3D_InstallerTTS() (appele par l'hote apres le FrameXML, quand CreateFrame existe).
    let st = state.clone();
    globals.set("Quest3D_Speak", lua.create_function(move |_, texte: String| {
        st.write().intentions_quest3d.push(("tts".into(), texte));
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_TTSEnabled", lua.create_function(move |_, ()| Ok(st.read().tts_automatique))?)?;
    // TSK-978 : l'original d'un texte traduit.
    let st = state.clone();
    globals.set("Quest3D_OriginalText", lua.create_function(move |_, texte: String| Ok(st.read().textes_originaux.get(&texte).cloned()))?)?;
    lua.load(r#"
        function Quest3D_TexteParle(texte)
            if not texte or texte == "" then return "" end
            local nom = UnitName and UnitName("player") or ""
            local classe = UnitClass and UnitClass("player") or ""
            local race = UnitRace and UnitRace("player") or ""
            local sexe = UnitSex and UnitSex("player") or 2
            texte = texte:gsub("%$[Nn]", nom):gsub("%$[Cc]", classe):gsub("%$[Rr]", race)
            texte = texte:gsub("%$[Gg]([^:;]*):([^;]*);", function(m, f) if sexe == 3 then return f else return m end end)
            return texte
        end
        SLASH_QUEST3DTTS1 = "/tts"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DTTS"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            if msg == "" or msg == "help" then
                if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffVoix|r /tts <texte> | stop | on | off (reglage quest3dTTS : 0 arret, 1 systeme, 2 piper)") end
                return
            end
            if msg == "stop" or msg == "on" or msg == "off" then Quest3D_Command("tts", msg) else Quest3D_Speak(Quest3D_TexteParle(msg)) end
        end
        function Quest3D_InstallerTTS()
            if Quest3DTTSFrame or not CreateFrame then return end
            local f = CreateFrame("Frame", "Quest3DTTSFrame")
            f:RegisterEvent("QUEST_DETAIL")
            f:RegisterEvent("QUEST_PROGRESS")
            f:RegisterEvent("QUEST_COMPLETE")
            f:RegisterEvent("GOSSIP_SHOW")
            f:RegisterEvent("ITEM_TEXT_READY")
            f:SetScript("OnEvent", function(_, event)
                if not Quest3D_TTSEnabled() then return end
                local texte
                if event == "GOSSIP_SHOW" then texte = GetGossipText and GetGossipText()
                elseif event == "QUEST_DETAIL" then texte = GetQuestText and GetQuestText()
                elseif event == "QUEST_PROGRESS" then texte = GetProgressText and GetProgressText()
                elseif event == "QUEST_COMPLETE" then texte = GetRewardText and GetRewardText()
                elseif event == "ITEM_TEXT_READY" then texte = ItemTextGetText and ItemTextGetText() end
                if texte and texte ~= "" then Quest3D_Command("tts", "auto " .. Quest3D_TexteParle(texte)) end
            end)
        end
    "#).exec()?;
    // TSK-979 : lecture seule, ouverte a tous.
    let st = state.clone();
    globals.set("Quest3D_GetWeather", lua.create_function(move |_, ()| Ok(st.read().meteo_lue))?)?;
    let st = state.clone();
    globals.set("Quest3D_GetTimeOfDay", lua.create_function(move |_, ()| Ok(st.read().heure_lue))?)?;
    let st = state.clone();
    globals.set("Quest3D_GetFrameTime", lua.create_function(move |_, ()| Ok(st.read().trame_lue))?)?;
    let st = state.clone();
    globals.set("Quest3D_GetMemory", lua.create_function(move |_, ()| Ok(st.read().memoire_lue))?)?;
    let st = state.clone();
    globals.set("Quest3D_GetSystemTimes", lua.create_function(move |lua, ()| {
        let t = lua.create_table()?;
        for (nom, appels, moyenne, pire) in &st.read().profil_lu {
            let l = lua.create_table()?;
            l.set("calls", *appels)?;
            l.set("averageMs", *moyenne)?;
            l.set("worstMs", *pire)?;
            t.set(nom.as_str(), l)?;
        }
        Ok(t)
    })?)?;
    globals.set("Quest3D_GetVersion", lua.create_function(|_, ()| Ok(format!("Quest3D {}", env!("CARGO_PKG_VERSION"))))?)?;
    // TSK-979 : ecriture, derriere une permission de l'addon appelant.
    let st = state.clone();
    globals.set("Quest3D_SetWeather", lua.create_function(move |lua, (genre, intensite): (u32, Option<f32>)| {
        verifier_la_permission(lua, &st, "weather")?;
        st.write().intentions_quest3d.push(("meteo".into(), format!("{genre} {}", intensite.unwrap_or(1.0).clamp(0.0, 1.0))));
        Ok(true)
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_SetTimeOfDay", lua.create_function(move |lua, heures: f32| {
        verifier_la_permission(lua, &st, "time")?;
        st.write().intentions_quest3d.push(("heure".into(), format!("{}", heures.rem_euclid(24.0))));
        Ok(true)
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_Record", lua.create_function(move |lua, ordre: String| {
        verifier_la_permission(lua, &st, "record")?;
        st.write().intentions_quest3d.push(("record".into(), ordre));
        Ok(true)
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_Replay", lua.create_function(move |lua, (ordre, arg): (String, Option<String>)| {
        verifier_la_permission(lua, &st, "replay")?;
        st.write().intentions_quest3d.push(("replay".into(), format!("{ordre} {}", arg.unwrap_or_default()).trim().to_string()));
        Ok(true)
    })?)?;
    // TSK-979 : paquets recus, en lecture seule : les ecouteurs par opcode vivent dans
    // `__QUEST3D_PACKET_LISTENERS__`, l'hote appelle `Quest3D_DispatchPacket(opcode, octets)`.
    let st = state.clone();
    globals.set("Quest3D_RegisterPacketListener", lua.create_function(move |lua, (opcode, f): (u16, LuaFunction)| {
        verifier_la_permission(lua, &st, "packets")?;
        let table = ecouteurs_de_paquets(lua)?;
        let liste: LuaTable = match table.get::<Option<LuaTable>>(opcode)? {
            Some(l) => l,
            None => {
                let l = lua.create_table()?;
                table.set(opcode, l.clone())?;
                l
            }
        };
        liste.push(f)?;
        st.write().opcodes_ecoutes.insert(opcode);
        Ok(true)
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_UnregisterPacketListener", lua.create_function(move |lua, (opcode, f): (u16, Option<LuaFunction>)| {
        let table = ecouteurs_de_paquets(lua)?;
        let Some(liste) = table.get::<Option<LuaTable>>(opcode)? else { return Ok(false) };
        match f {
            None => {
                table.set(opcode, LuaValue::Nil)?;
            }
            Some(f) => {
                let n = liste.raw_len();
                for i in (1..=n).rev() {
                    if liste.get::<LuaFunction>(i).is_ok_and(|g| g == f) {
                        liste.raw_remove(i)?;
                    }
                }
                if liste.raw_len() == 0 {
                    table.set(opcode, LuaValue::Nil)?;
                }
            }
        }
        if table.get::<Option<LuaTable>>(opcode)?.is_none() {
            st.write().opcodes_ecoutes.remove(&opcode);
        }
        Ok(true)
    })?)?;
    lua.load(r#"
        function Quest3D_DispatchPacket(opcode, octets)
            local liste = __QUEST3D_PACKET_LISTENERS__ and __QUEST3D_PACKET_LISTENERS__[opcode]
            if not liste then return 0 end
            local n = 0
            for _, f in ipairs(liste) do
                local ok, err = pcall(f, opcode, octets)
                if ok then n = n + 1 elseif geterrorhandler then geterrorhandler()(err) end
            end
            return n
        end
    "#).exec()?;
    // Quest3D_Command(commande, argument) : un ordre a l'hote (profil, et les suivants).
    let st = state.clone();
    globals.set("Quest3D_Command", lua.create_function(move |_, (commande, argument): (String, Option<String>)| {
        st.write().intentions_quest3d.push((commande, argument.unwrap_or_default()));
        Ok(())
    })?)?;
    lua.load(r#"
        SLASH_QUEST3DPROFIL1 = "/profil"
        SLASH_QUEST3DPROFIL2 = "/profile"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DPROFIL"] = function(msg)
            msg = (msg or ""):gsub("^%s+", "")
            local a, b = msg:match("^(%S+)%s*(.-)$")
            if not a or a == "" then
                if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffProfil|r /profil show|hide|start|stop|mark <texte>") end
                return
            end
            Quest3D_Command("profil", a .. (b ~= "" and (" " .. b) or ""))
        end
    "#).exec()?;
    // TSK-972 : Quest3D_CombatSegments() -> { {nom, duree, enCours}, ... } ;
    // Quest3D_CombatStats(segment, categorie) -> { {nom, total, parSeconde, pct, coups, critiques, sorts = {{nom, total}...}}, ... }
    // segment : 1 = courant (ou dernier), n ; categorie : "degats", "soins", "recus".
    let st = state.clone();
    globals.set("Quest3D_CombatSegments", lua.create_function(move |lua, ()| {
        let s = st.read();
        let t = lua.create_table()?;
        for (i, seg) in s.compteur_de_degats.iter().enumerate() {
            let e = lua.create_table()?;
            e.set("nom", seg.nom.clone())?;
            e.set("duree", seg.duree_s)?;
            e.set("enCours", seg.en_cours)?;
            t.set(i + 1, e)?;
        }
        Ok(t)
    })?)?;
    let st = state.clone();
    globals.set("Quest3D_CombatStats", lua.create_function(move |lua, (segment, categorie): (Option<usize>, Option<String>)| {
        let s = st.read();
        let t = lua.create_table()?;
        let Some(seg) = segment.unwrap_or(1).checked_sub(1).and_then(|i| s.compteur_de_degats.get(i)) else { return Ok(t) };
        let categorie = categorie.unwrap_or_else(|| "degats".into());
        let valeur = |l: &crate::state::LigneDeCompteur| match categorie.as_str() {
            "soins" => l.soins,
            "recus" => l.degats_recus,
            _ => l.degats,
        };
        let mut lignes: Vec<&crate::state::LigneDeCompteur> = seg.lignes.iter().filter(|l| valeur(l) > 0).collect();
        lignes.sort_by_key(|l| std::cmp::Reverse(valeur(l)));
        let max = lignes.first().map(|l| valeur(l)).unwrap_or(1).max(1);
        let duree = seg.duree_s.max(1.0);
        for (i, l) in lignes.iter().enumerate() {
            let e = lua.create_table()?;
            e.set("nom", l.nom.clone())?;
            e.set("total", valeur(l))?;
            e.set("parSeconde", valeur(l) as f32 / duree)?;
            e.set("pct", valeur(l) as f32 * 100.0 / max as f32)?;
            e.set("coups", l.coups)?;
            e.set("critiques", l.critiques)?;
            let sorts = lua.create_table()?;
            for (j, (nom, total)) in l.par_sort.iter().enumerate() {
                let so = lua.create_table()?;
                so.set("nom", nom.clone())?;
                so.set("total", *total)?;
                sorts.set(j + 1, so)?;
            }
            e.set("sorts", sorts)?;
            t.set(i + 1, e)?;
        }
        Ok(t)
    })?)?;
    lua.load(r#"
        Quest3DMeter = Quest3DMeter or { categorie = "degats", segment = 1, lignes = {} }
        local M = Quest3DMeter
        local function say(t) if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cffffcc33Compteur|r " .. t) end end
        local function fmt(n) if n >= 1000000 then return string.format("%.2fM", n / 1000000) elseif n >= 1000 then return string.format("%.1fk", n / 1000) end return string.format("%d", n) end
        function M.Panel()
            if M.frame then return M.frame end
            local fr = CreateFrame("Frame", "Quest3DMeterFrame", UIParent)
            fr:SetSize(260, 30 + 10 * 16)
            fr:SetPoint("RIGHT", UIParent, "RIGHT", -20, 0)
            fr:SetMovable(true)
            fr:EnableMouse(true)
            local bg = fr:CreateTexture(nil, "BACKGROUND")
            bg:SetAllPoints(fr)
            if bg.SetColorTexture then bg:SetColorTexture(0, 0, 0, 0.6) else bg:SetTexture(0, 0, 0, 0.6) end
            local titre = fr:CreateFontString(nil, "OVERLAY", "GameFontNormalSmall")
            titre:SetPoint("TOPLEFT", fr, "TOPLEFT", 6, -6)
            fr.titre = titre
            for i = 1, 10 do
                local ligne = CreateFrame("Frame", nil, fr)
                ligne:SetSize(248, 15)
                ligne:SetPoint("TOPLEFT", fr, "TOPLEFT", 6, -24 - (i - 1) * 16)
                local barre = ligne:CreateTexture(nil, "ARTWORK")
                barre:SetPoint("TOPLEFT", ligne, "TOPLEFT", 0, 0)
                barre:SetSize(1, 15)
                if barre.SetColorTexture then barre:SetColorTexture(0.9, 0.5, 0.1, 0.7) else barre:SetTexture(0.9, 0.5, 0.1, 0.7) end
                local texte = ligne:CreateFontString(nil, "OVERLAY", "GameFontHighlightSmall")
                texte:SetPoint("LEFT", ligne, "LEFT", 3, 0)
                texte:SetJustifyH("LEFT")
                local valeur = ligne:CreateFontString(nil, "OVERLAY", "GameFontHighlightSmall")
                valeur:SetPoint("RIGHT", ligne, "RIGHT", -3, 0)
                valeur:SetJustifyH("RIGHT")
                ligne.barre, ligne.texte, ligne.valeur = barre, texte, valeur
                ligne:Hide()
                M.lignes[i] = ligne
            end
            fr:SetScript("OnUpdate", function(self, dt)
                self.depuis = (self.depuis or 0) + dt
                if self.depuis >= 0.5 then self.depuis = 0 M.Refresh() end
            end)
            M.frame = fr
            return fr
        end
        function M.Refresh()
            if not M.frame or not M.frame:IsShown() then return end
            local segs = Quest3D_CombatSegments()
            local seg = segs[M.segment] or segs[1]
            local libelle = { degats = "Degats", soins = "Soins", recus = "Degats recus" }
            M.frame.titre:SetText((libelle[M.categorie] or M.categorie) .. (seg and (" - " .. seg.nom .. string.format(" (%ds)", seg.duree)) or " - aucun combat"))
            local stats = Quest3D_CombatStats(M.segment, M.categorie)
            for i = 1, 10 do
                local l, r = M.lignes[i], stats[i]
                if r then
                    l.barre:SetWidth(math.max(1, 248 * r.pct / 100))
                    l.texte:SetText(i .. ". " .. r.nom)
                    l.valeur:SetText(fmt(r.total) .. " (" .. fmt(r.parSeconde) .. "/s)")
                    l:Show()
                else
                    l:Hide()
                end
            end
        end
        function M.Report(canal)
            local stats = Quest3D_CombatStats(M.segment, M.categorie)
            local segs = Quest3D_CombatSegments()
            local seg = segs[M.segment] or segs[1]
            if not seg or #stats == 0 then say("rien a rapporter") return end
            local lignes = { "Quest3D " .. M.categorie .. " - " .. seg.nom .. string.format(" (%ds)", seg.duree) }
            for i = 1, math.min(3, #stats) do lignes[#lignes + 1] = string.format("%d. %s %s (%s/s)", i, stats[i].nom, fmt(stats[i].total), fmt(stats[i].parSeconde)) end
            for _, t in ipairs(lignes) do
                if canal and SendChatMessage then SendChatMessage(t, canal:upper()) else say(t) end
            end
        end
        SLASH_QUEST3DDPS1 = "/dps"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DDPS"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            local a, b = msg:match("^(%S+)%s*(.-)$")
            if not a or a == "" or a == "show" then M.Panel():Show() M.Refresh() return end
            if a == "hide" then if M.frame then M.frame:Hide() end return end
            if a == "degats" or a == "soins" or a == "recus" then M.categorie = a M.Refresh() return end
            if a == "segment" then M.segment = tonumber(b) or 1 M.Refresh() return end
            if a == "report" then M.Report(b ~= "" and b or nil) return end
            if a == "reset" then Quest3D_Command("compteur", "reset") return end
            say("/dps [show|hide|degats|soins|recus|segment <n>|report [say|party|raid|guild]|reset]")
        end
    "#).exec()?;
    // TSK-961 : Quest3D_GetCamera() -> x, y, z, lacet, tangage (monde serveur, radians) ;
    // Quest3D_SetCamera(x, y, z, lacet, tangage) place la camera de cinema (et l'active).
    let st = state.clone();
    globals.set("Quest3D_GetCamera", lua.create_function(move |_, ()| Ok(st.read().camera_lue))?)?;
    let st = state.clone();
    globals.set("Quest3D_SetCamera", lua.create_function(move |_, (x, y, z, lacet, tangage): (f32, f32, f32, Option<f32>, Option<f32>)| {
        st.write().intentions_quest3d.push(("cam".into(), format!("set {x} {y} {z} {} {}", lacet.unwrap_or(0.0), tangage.unwrap_or(0.0))));
        Ok(())
    })?)?;
    lua.load(r#"
        SLASH_QUEST3DCAM1 = "/cam"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DCAM"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            if msg == "" or msg == "help" then
                if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffCamera|r /cam on|off | add | clear | list | play [secondes] | stop | orbit <rayon> [tours/min] | speed <n> | hud on|off | save <nom> | load <nom>") end
                return
            end
            if msg == "hud off" and UIParent then UIParent:Hide() elseif msg == "hud on" and UIParent then UIParent:Show() end
            Quest3D_Command("cam", msg)
        end
    "#).exec()?;
    // TSK-987 : /stream key <cle> | url <rtmp://...> | start | stop | status. La cle n'est pas
    // repetee dans le chat (le message de retour la masque).
    lua.load(r#"
        SLASH_QUEST3DSTREAM1 = "/stream"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DSTREAM"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            if msg == "" or msg == "help" then
                if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffDirect|r /stream key <cle> | url <rtmp://hote/app | rtmps://...> | start | stop | status | nick <pseudo> | token <oauth:...> | channel <salon> | clientid <id> | chat on|off | events on|off ; /twitch <texte> repond dans le salon") end
                return
            end
            Quest3D_Command("stream", msg)
        end
        SLASH_QUEST3DWHOIS1 = "/whois"
        SlashCmdList["QUEST3DWHOIS"] = function(msg) SendWhois(msg or "") end
        SLASH_QUEST3DTWITCH1 = "/twitch"
        SLASH_QUEST3DTWITCH2 = "/tw"
        SlashCmdList["QUEST3DTWITCH"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            if msg ~= "" then Quest3D_Command("twitch", msg) end
        end
    "#).exec()?;
    // TSK-970 (fin) : /window map | rear | off ; TSK-969 (fin) : /texturepack <dossier> | reload | off | status.
    lua.load(r#"
        SLASH_QUEST3DWINDOW1 = "/window"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DWINDOW"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            if msg == "" or msg == "help" then
                if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffFenetres|r /window map | rear | off") end
                return
            end
            Quest3D_Command("window", msg)
        end
        SLASH_QUEST3DTEXTUREPACK1 = "/texturepack"
        SlashCmdList["QUEST3DTEXTUREPACK"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            if msg == "help" then
                if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffTextures|r /texturepack <dossier> | reload | off | status") end
                return
            end
            Quest3D_Command("texturepack", msg)
        end
    "#).exec()?;
    // La commande : /transmog <emplacement> <objet|off>, /transmog off, /transmog list.
    lua.load(r#"
        SLASH_QUEST3DTRANSMOG1 = "/transmog"
        SLASH_QUEST3DTRANSMOG2 = "/tmog"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DTRANSMOG"] = function(msg)
            local say = function(t) if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffTransmog|r " .. t) end end
            msg = (msg or ""):gsub("^%s+", "")
            local a, b = msg:match("^(%S+)%s*(.-)$")
            if not a or a == "" or a == "help" then
                say("/transmog <emplacement> <objet ou lien> ; /transmog <emplacement> off ; /transmog off ; /transmog list")
                say("emplacements : head shoulder shirt chest waist legs feet wrist hands back mainhand offhand ranged tabard (ou 1..19)")
                return
            end
            if a == "off" then Quest3D_ClearTransmog() say("apparence d'origine retablie") return end
            if a == "list" then
                local n = 0
                for i = 1, 19 do local id = Quest3D_GetTransmog(i) if id then n = n + 1 local nom = GetItemInfo and GetItemInfo(id) say(i .. " : " .. (nom or ("objet " .. id))) end end
                if n == 0 then say("aucune transmogrification") end
                return
            end
            if b == "off" or b == "" then
                if Quest3D_SetTransmog(a, nil) then say(a .. " : apparence d'origine") else say("emplacement inconnu : " .. a) end
                return
            end
            if Quest3D_SetTransmog(a, b) then
                local nom = GetItemInfo and GetItemInfo(b)
                say(a .. " -> " .. (nom or b) .. " (visible par vous seul)")
            else
                say("emplacement inconnu : " .. a)
            end
        end
    "#).exec()?;
    Ok(())
}

#[cfg(test)]
mod tests_tsk979 {
    /// TSK-979 : chaque fonction documentee dans `docs/api-quest3d.md` existe (sauf celles que
    /// l'hote pose en jeu).
    #[test]
    fn la_documentation_suit_l_api() {
        let doc = include_str!("../../../docs/api-quest3d.md");
        let engine = crate::LuaEngine::new().unwrap();
        let mut vues = 0;
        for ligne in doc.lines() {
            let Some(nom) = ligne.strip_prefix("### ") else { continue };
            if nom == "Quest3D_OpcodeNumber" {
                continue;
            }
            let existe: bool = engine.eval(&format!("type({nom}) == 'function'")).unwrap();
            assert!(existe, "{nom} documente mais absent");
            vues += 1;
        }
        assert!(vues >= 18, "{vues}");
    }

    /// TSK-979 : lecture libre, ecriture selon `X-Quest3D-Permissions`, ecouteurs de paquets.
    #[test]
    fn lecture_ecriture_et_permissions() {
        let engine = crate::LuaEngine::new().unwrap();
        {
            let mut st = engine.state.write();
            st.meteo_lue = (2, 0.5);
            st.heure_lue = 18.5;
            st.trame_lue = (16.7, 60.0);
            st.profil_lu = vec![("plaques".into(), 3, 0.2, 0.9)];
            st.permissions_quest3d.insert("permis".into(), vec!["weather".into(), "packets".into()]);
        }
        let (genre, intensite): (u32, f32) = engine.eval("Quest3D_GetWeather()").unwrap();
        assert_eq!((genre, intensite), (2, 0.5));
        assert_eq!(engine.eval::<f32>("Quest3D_GetTimeOfDay()").unwrap(), 18.5);
        let (_, fps): (f64, f64) = engine.eval("Quest3D_GetFrameTime()").unwrap();
        assert_eq!(fps, 60.0);
        assert_eq!(engine.eval::<u32>("Quest3D_GetSystemTimes().plaques.calls").unwrap(), 3);
        // Depuis le chat (hors addon) : tout est permis.
        assert!(engine.eval::<bool>("Quest3D_SetTimeOfDay(25)").unwrap());
        assert_eq!(engine.state.read().intentions_quest3d.last().cloned(), Some(("heure".into(), "1".into())));
        // Depuis un addon : seulement ce que son TOC accorde.
        engine.lua.load("Quest3D_SetWeather(1, 0.7)").set_name("Permis/main.lua").exec().expect("weather accorde");
        let e = engine.lua.load("Quest3D_SetTimeOfDay(3)").set_name("Permis/main.lua").exec().unwrap_err();
        assert!(e.to_string().contains("permission Quest3D « time »"), "{e}");
        let e = engine.lua.load("Quest3D_SetWeather(1)").set_name("Autre/main.lua").exec().unwrap_err();
        assert!(e.to_string().contains("Autre"), "{e}");
        // Ecouteurs de paquets.
        engine.lua.load("PAQUETS = {} ; Quest3D_RegisterPacketListener(0x1F5, function(op, data) table.insert(PAQUETS, op .. ':' .. #data) end)").set_name("Permis/net.lua").exec().unwrap();
        assert!(engine.state.read().opcodes_ecoutes.contains(&0x1F5));
        assert_eq!(engine.eval::<u32>("Quest3D_DispatchPacket(0x1F5, 'abcd')").unwrap(), 1);
        assert_eq!(engine.eval::<u32>("Quest3D_DispatchPacket(0x1F6, 'abcd')").unwrap(), 0);
        assert_eq!(engine.eval::<String>("PAQUETS[1]").unwrap(), "501:4");
        engine.execute("Quest3D_UnregisterPacketListener(0x1F5)").unwrap();
        assert!(!engine.state.read().opcodes_ecoutes.contains(&0x1F5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emplacements_et_entrees() {
        assert_eq!(emplacement("Head"), Some(0));
        assert_eq!(emplacement("16"), Some(15));
        assert_eq!(emplacement("20"), None);
        assert_eq!(entree("|cffa335ee|Hitem:19019:0:0:0:0:0:0:0:60|h[Thunderfury]|h|r"), Some(19019));
        assert_eq!(entree(" 42 "), Some(42));
        let engine = crate::LuaEngine::new().unwrap();
        engine.lua.load("Quest3D_SetTransmog('mainhand', 19019) Quest3D_SetTransmog(1, '|Hitem:1234:0|h[x]|h')").exec().unwrap();
        let s = engine.state.read();
        assert_eq!((s.transmog[15], s.transmog[0], s.transmog_modifiee), (19019, 1234, true));
        drop(s);
        assert_eq!(engine.eval::<Option<u32>>("return Quest3D_GetTransmog(16)").unwrap(), Some(19019));
        engine.lua.load("SlashCmdList['QUEST3DTRANSMOG']('off')").exec().unwrap();
        assert_eq!(engine.state.read().transmog, [0; 19]);
    }
}

#[cfg(test)]
mod tests_tsk972 {
    #[test]
    fn stats_et_panneau_du_compteur() {
        use crate::state::{LigneDeCompteur, SegmentDeCombatLua};
        let engine = crate::LuaEngine::new().unwrap();
        engine.state.write().compteur_de_degats = vec![SegmentDeCombatLua {
            nom: "Loup".into(),
            duree_s: 10.0,
            en_cours: false,
            lignes: vec![
                LigneDeCompteur { nom: "Moi".into(), degats: 1000, soins: 50, coups: 12, critiques: 3, par_sort: vec![("Frappe".into(), 600), ("Coup".into(), 400)], ..Default::default() },
                LigneDeCompteur { nom: "Loup".into(), degats: 250, degats_recus: 1000, coups: 5, ..Default::default() },
            ],
        }];
        let (nom, total, ps, pct): (String, u64, f32, f32) = engine.eval("local s = Quest3D_CombatStats(1, 'degats') return s[1].nom, s[1].total, s[1].parSeconde, s[2].pct").unwrap();
        assert_eq!((nom.as_str(), total, ps, pct), ("Moi", 1000, 100.0, 25.0));
        assert_eq!(engine.eval::<String>("return Quest3D_CombatStats(1, 'recus')[1].nom").unwrap(), "Loup");
        engine.lua.load("SlashCmdList['QUEST3DDPS']('show')").exec().unwrap();
        let titre: String = engine.eval("return Quest3DMeterFrame.titre:GetText()").unwrap();
        assert_eq!(titre, "Degats - Loup (10s)");
        assert!(engine.eval::<bool>("return Quest3DMeter.lignes[1]:IsShown() and not Quest3DMeter.lignes[3]:IsShown()").unwrap());
        engine.lua.load("SlashCmdList['QUEST3DDPS']('reset')").exec().unwrap();
        assert_eq!(engine.state.read().intentions_quest3d, vec![("compteur".to_string(), "reset".to_string())]);
    }
}
