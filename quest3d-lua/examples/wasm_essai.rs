//! TSK-1201 C02 : preuve que Lua 5.1 tourne en wasm32-unknown-unknown, avec le moteur Quest3D complet.
//! Construit en cdylib, passe par wasm-bindgen et charge par Node (`docs/audits/TSK-1201/essai.sh` de quest-manager).
//! Couvre : erreurs Lua (pcall/error, donc setjmp/longjmp sur les exceptions wasm), string.format,
//! tostring des nombres, tables, CreateFrame du moteur.


#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
const SCRIPT: &str = r#"
local r = {}
local ok, err = pcall(function() error("boum") end)
r[#r+1] = "pcall=" .. tostring(ok) .. ":" .. tostring(err)
local ok2, err2 = pcall(function() local t = nil; return t.x end)
r[#r+1] = "index=" .. tostring(ok2) .. ":" .. tostring(err2)
r[#r+1] = "format=" .. string.format("%5.2f|%d|%x|%s|%g|%e", 3.14159, 42, 255, "ok", 0.1, 1234.5)
r[#r+1] = "nombres=" .. tostring(1/3) .. "," .. tostring(100) .. "," .. tostring(2^31) .. "," .. tostring(tonumber("0x1F")) .. "," .. tostring(tonumber("  12.5e1 "))
local t = {} for i = 1, 1000 do t[i] = i * 2 end
local s = 0 for _, v in ipairs(t) do s = s + v end
r[#r+1] = "somme=" .. s
r[#r+1] = "gsub=" .. ("Bonjour Azeroth"):gsub("o", "0")
local f = CreateFrame("Frame", "EssaiWasm", UIParent)
f:SetSize(120, 40)
r[#r+1] = "cadre=" .. f:GetName() .. ":" .. f:GetWidth()
local ok3, err3 = pcall(string.rep)
r[#r+1] = "erreur_c=" .. tostring(ok3)
return table.concat(r, "\n")
"#;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// Le texte de l'essai, ou « ERREUR ... ».
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn essai() -> String {
    match quest3d_lua::LuaEngine::new() {
        Ok(engine) => match engine.lua.load(SCRIPT).eval::<String>() {
            Ok(s) => s,
            Err(e) => format!("ERREUR script : {e}"),
        },
        Err(e) => format!("ERREUR moteur : {e}"),
    }
}
