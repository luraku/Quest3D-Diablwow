//! # quest3d-lua
//!
//! Runtime Lua 5.1 pour l'interface utilisateur et les AddOns World of Warcraft (WoW 3.3.5a).
//!
//! Ce crate est 100% découplé de Bevy (0% dépendance graphique ou ECS), permettant
//! d'exécuter, tester et profiler la logique UI et les scripts de l'ensemble des AddOns
//! en mode headless ultra-rapide.

pub mod state;
pub mod conversions;
/// TSK-1201 : libc minimale de Lua sur wasm32 (et son formatage des flottants, teste partout).
pub mod wasm_libc;
pub mod events;
pub mod addon_loader;
pub mod framexml;
/// TSK-1280 : interface d'un client moderne (Cata 4.4) lue en memoire.
#[cfg(feature = "cata")]
pub mod interface_moderne;
pub mod api;
pub mod engine;
/// TSK-1419 : plafond memoire et budget d'instructions des scripts.
pub mod budget;
pub mod clavier;
pub mod releve;

pub use state::{
    IntentionJoueur, IntentionTutoriel, RemboursementLua,
    ActionSlotData, CastingInfo, CharacterCreateState, CharacterSelectData, CombatRatingRatios,
    CurrencyData, FactionData, FactionRequest, ItemData, ItemTemplate, LuaGameState,
    RealmData, SkillLineData, SpellData, UnitData, AuraLua,
    DialogueLua, EtapeDialogue, IntentionDialogue, ObjetDeQuete, QueteDuMenu,
};
pub use events::{EventDispatcher, WowEvent};
pub use addon_loader::{AddonInfo, AddonLoader};
pub use engine::LuaEngine;
pub use clavier::{appliquer_touche, EffetDeLaTouche, Touche};
pub use mlua;
pub use parking_lot;

#[cfg(test)]
mod tests_tsk930_addons {
    use crate::LuaEngine;

    /// `LoadAddOn` charge un addon tiers avec sa dependance, `IsAddOnLoaded` le dit, et
    /// `ADDON_LOADED` arrive au cadre abonne ; `GetAddOnInfo` / `GetAddOnMetadata` lisent le TOC.
    #[test]
    fn un_addon_tiers_se_charge_par_load_addon_et_recoit_addon_loaded() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_addons_api_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        quest3d_plateforme::fs::create_dir_all(dossier.join("Lib")).unwrap();
        quest3d_plateforme::fs::create_dir_all(dossier.join("Outil")).unwrap();
        quest3d_plateforme::fs::write(dossier.join("Lib/Lib.toc"), "## Title: Lib\nlib.lua\n").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Lib/lib.lua"), "LIB_PRET = true").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Outil/Outil.toc"), "## Title: Mon outil\n## Dependencies: Lib\n## X-Category: Test\n## LoadOnDemand: 1\noutil.lua\n").unwrap();
        quest3d_plateforme::fs::write(
            dossier.join("Outil/outil.lua"),
            "assert(LIB_PRET, 'Lib doit etre charge avant')\nOUTIL_EVENEMENTS = {}\nlocal f = CreateFrame('Frame', 'OutilCadre')\nf:RegisterEvent('ADDON_LOADED')\nf:SetScript('OnEvent', function(self, ev, nom) table.insert(OUTIL_EVENEMENTS, nom) end)",
        )
        .unwrap();
        quest3d_plateforme::fs::write(dossier.join("Blizzard_Faux/Blizzard_Faux.toc"), "").unwrap_or(());

        let engine = LuaEngine::new().unwrap();
        let sauvegardes = dossier.join("WTF");
        let charges = engine.charger_les_addons_tiers(&dossier, &sauvegardes);
        assert_eq!(charges, vec!["Lib".to_string()], "l'addon a la demande n'est pas charge au demarrage");
        let (charge, _): (bool, bool) = engine.eval("IsAddOnLoaded('Outil')").unwrap();
        assert!(!charge);
        let (ok, raison): (bool, Option<String>) = engine.eval("LoadAddOn('outil')").unwrap();
        assert!(ok, "{raison:?}");
        let (charge, _): (bool, bool) = engine.eval("IsAddOnLoaded('Outil')").unwrap();
        assert!(charge);
        let n: i64 = engine.eval("GetNumAddOns()").unwrap();
        assert_eq!(n, 2);
        let (nom, titre, _notes, actif, chargeable): (String, String, String, bool, bool) = engine.eval("GetAddOnInfo('Outil')").unwrap();
        assert_eq!((nom.as_str(), titre.as_str(), actif, chargeable), ("Outil", "Mon outil", true, true));
        let categorie: Option<String> = engine.eval("GetAddOnMetadata('Outil', 'X-Category')").unwrap();
        assert_eq!(categorie.as_deref(), Some("Test"));
        let lod: bool = engine.eval("IsAddOnLoadOnDemand('Outil')").unwrap();
        assert!(lod);
        let evenements: Vec<String> = engine.eval("OUTIL_EVENEMENTS").unwrap();
        assert_eq!(evenements, vec!["Outil".to_string()]);
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }

    /// TSK-933 : l'addon de validation du depot (TOC, `.lua`, `.xml` compile par le portage Rust)
    /// se charge de bout en bout, recoit `ADDON_LOADED` et garde ses SavedVariables d'une session
    /// a l'autre.
    #[test]
    fn l_addon_de_validation_du_depot_se_charge_avec_son_xml() {
        let _verrou = crate::VERROU_VALIDATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let addons = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/ui/validations/addons");
        let sauvegardes = quest3d_plateforme::env::temp_dir().join(format!("quest3d_validation_sv_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&sauvegardes);
        let _ = quest3d_plateforme::fs::remove_file(addons.join("Quest3DValidation/Quest3DValidation.xml.lua"));
        let engine = LuaEngine::new().unwrap();
        let charges = engine.charger_les_addons_tiers(&addons, &sauvegardes);
        assert!(charges.contains(&"Quest3DValidation".to_string()), "{charges:?}");
        let rapport: String = engine
            .eval(
                r#"(function()
                if not Quest3DValidationCadre then return "cadre du XML absent" end
                if not Quest3DValidationCadreTitre or Quest3DValidationCadreTitre:GetText() ~= "Quest3D Validation" then return "titre" end
                if not Quest3DValidation_Etat.on_load then return "OnLoad du XML" end
                if not Quest3DValidation_Etat.addon_loaded then return "ADDON_LOADED" end
                if Quest3DValidation_Etat.sessions ~= 1 then return "sessions " .. tostring(Quest3DValidation_Etat.sessions) end
                return "ok"
            end)()"#,
            )
            .unwrap();
        assert_eq!(rapport, "ok");
        assert!(engine.sauvegarder_les_saved_variables(&sauvegardes) >= 1, "SavedVariables de l addon de validation (et des autres fixtures du dossier)");
        let engine2 = LuaEngine::new().unwrap();
        engine2.charger_les_addons_tiers(&addons, &sauvegardes);
        let sessions: i64 = engine2.eval("Quest3DValidation_Etat.sessions").unwrap();
        assert_eq!(sessions, 2, "les SavedVariables de la premiere session sont restaurees avant la seconde");
        let _ = quest3d_plateforme::fs::remove_dir_all(&sauvegardes);
        let _ = quest3d_plateforme::fs::remove_file(addons.join("Quest3DValidation/Quest3DValidation.xml.lua"));
    }

    /// `getmetatable(cadre).__index.Fonction = ...` atteint tous les cadres du type, pas un autre.
    #[test]
    fn la_metatable_d_un_type_est_partagee_par_ses_cadres() {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
                local a = CreateFrame('Button', 'BoutonA')
                local b = CreateFrame('Button', 'BoutonB')
                local c = CreateFrame('Frame', 'CadreC')
                getmetatable(a).__index.Saluer = function(self) return 'salut ' .. self:GetName() end
                SALUT_B = b:Saluer()
                SALUT_C = c.Saluer
                local t = a:CreateTexture()
                getmetatable(t).__index.Teinter = function() return 'teinte' end
                TEINTE = b:CreateTexture():Teinter()
            "#,
            )
            .unwrap();
        let salut_b: String = engine.eval("SALUT_B").unwrap();
        assert_eq!(salut_b, "salut BoutonB");
        let salut_c: Option<mlua::Value> = engine.eval("SALUT_C").unwrap();
        assert!(matches!(salut_c, None | Some(mlua::Value::Nil)));
        let teinte: String = engine.eval("TEINTE").unwrap();
        assert_eq!(teinte, "teinte");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une ancre du même nom remplace la précédente. C'est la règle de WoW, et
    /// le FrameXML s'appuie dessus : `MoneyFrame_Update` repositionne le libellé
    /// d'une pièce sans passer par `ClearAllPoints`. En empilant les ancres,
    /// l'ancienne l'emportait et le chiffre se retrouvait posé sur la pièce.
    #[test]
    fn set_point_replaces_an_anchor_of_the_same_name() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");
        engine
            .execute(
                r#"
                local f = CreateFrame("Frame", "AncrageTest", UIParent)
                f:SetPoint("RIGHT", UIParent, "RIGHT", -14, 0)
                f:SetPoint("RIGHT", UIParent, "RIGHT", -19, 0)
                f:SetPoint("LEFT", UIParent, "LEFT", 5, 0)
            "#,
            )
            .expect("pose des ancres");

        let nb: u32 = engine.eval("AncrageTest:GetNumPoints()").unwrap();
        assert_eq!(nb, 2, "la seconde ancre RIGHT s'est ajoutée au lieu de remplacer");

        let dx: f32 = engine.eval("AncrageTest.__points[1].offsetX").unwrap();
        assert_eq!(dx, -19.0, "c'est l'ancienne ancre RIGHT qui a été conservée");
    }

    #[test]
    fn test_unit_api() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");
        
        // Configuration initiale du joueur
        {
            let mut st = engine.state.write();
            st.player.name = "Arthas".into();
            st.player.health = 5000;
            st.player.max_health = 10000;
            st.player.power = 3000;
            st.player.max_power = 4000;
            st.player.power_type = 0; // Mana
            st.player.class_name = "Paladin".into();
            st.player.race_name = "Human".into();
            st.player.level = 80;
        }

        let name: String = engine.eval("UnitName('player')").unwrap();
        assert_eq!(name, "Arthas");

        let hp: u32 = engine.eval("UnitHealth('player')").unwrap();
        assert_eq!(hp, 5000);

        let max_hp: u32 = engine.eval("UnitHealthMax('player')").unwrap();
        assert_eq!(max_hp, 10000);

        let (power_type, token): (u8, String) = engine.eval("UnitPowerType('player')").unwrap();
        assert_eq!(power_type, 0);
        assert_eq!(token, "MANA");

        let lvl: u32 = engine.eval("UnitLevel('player')").unwrap();
        assert_eq!(lvl, 80);

        let (class_name, class_file, _): (String, String, u8) = engine.eval("UnitClass('player')").unwrap();
        assert_eq!(class_name, "Paladin");
        assert_eq!(class_file, "PALADIN");
    }

    #[test]
    fn test_spell_and_action_api() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        // Configuration d'un sort et d'un slot d'action
        {
            let mut st = engine.state.write();
            st.spells_by_id.insert(
                133,
                SpellData {
                    id: 133,
                    name: "Fireball".into(),
                    rank: "Rank 1".into(),
                    icon: "Spell_Fire_FlameBolt".into(),
                    cost: 30,
                    power_type: 0,
                    cast_time_ms: 3000,
                    min_range: 0.0,
                    max_range: 35.0,
                    cooldown_duration: 0.0,
                    cooldown_start_time: 0.0,
                    is_usable: true,
                    is_current: false,
                },
            );
            st.spells_by_name.insert("Fireball".into(), 133);

            st.action_slots.insert(
                1,
                ActionSlotData {
                    slot: 1,
                    action_type: "spell".into(),
                    id: 133,
                    name: "Fireball".into(),
                    texture: "Spell_Fire_FlameBolt".into(),
                    cooldown_start: 0.0,
                    cooldown_duration: 0.0,
                    is_usable: true,
                    is_in_range: true,
                    sans_portee: false,
                },
            );
        }

        // Test GetSpellInfo
        let (name, rank, icon, cost): (String, String, String, u32) =
            engine.eval("GetSpellInfo(133)").unwrap();
        assert_eq!(name, "Fireball");
        assert_eq!(rank, "Rank 1");
        assert_eq!(icon, "Spell_Fire_FlameBolt");
        assert_eq!(cost, 30);

        // Test CastSpellByName
        let cast_res: bool = engine.eval("CastSpellByName('Fireball', 'target')").unwrap();
        assert!(cast_res);
        assert_eq!(engine.state.read().pending_casts.len(), 1);
        assert_eq!(engine.state.read().pending_casts[0], (133, Some("target".into())));

        // Test Action API
        let has_act: bool = engine.eval("HasAction(1)").unwrap();
        assert!(has_act);

        let (act_type, act_id, _): (String, u32, String) = engine.eval("GetActionInfo(1)").unwrap();
        assert_eq!(act_type, "spell");
        assert_eq!(act_id, 133);

        let use_res: bool = engine.eval("UseAction(1)").unwrap();
        assert!(use_res);
        assert_eq!(engine.state.read().pending_actions, vec![1]);
    }

    #[test]
    fn test_frame_and_events() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        let script = r#"
            MyTestFrame = CreateFrame("Frame", "MyTestFrame", UIParent)
            MyTestFrame:RegisterEvent("PLAYER_ENTERING_WORLD")
            MyTestFrame:RegisterEvent("UNIT_HEALTH")

            ReceivedEvents = {}
            MyTestFrame:SetScript("OnEvent", function(self, event, arg1, arg2)
                table.insert(ReceivedEvents, event .. ":" .. tostring(arg1))
            end)
        "#;
        engine.execute(script).expect("Script execution failed");

        // Déclenche des événements WoW
        let dispatched = engine.fire_event("PLAYER_ENTERING_WORLD", &["initial_login"]).unwrap();
        assert_eq!(dispatched, 1);

        let dispatched_hp = engine.fire_event("UNIT_HEALTH", &["player"]).unwrap();
        assert_eq!(dispatched_hp, 1);

        // Vérifie les événements reçus en Lua
        let len: usize = engine.eval("#ReceivedEvents").unwrap();
        assert_eq!(len, 2);

        let ev1: String = engine.eval("ReceivedEvents[1]").unwrap();
        let ev2: String = engine.eval("ReceivedEvents[2]").unwrap();
        assert_eq!(ev1, "PLAYER_ENTERING_WORLD:initial_login");
        assert_eq!(ev2, "UNIT_HEALTH:player");
    }

    #[test]
    fn test_hooksecurefunc() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        let script = r#"
            OriginalCalled = false
            HookCalled = false

            function TargetFunction(arg)
                OriginalCalled = arg
            end

            hooksecurefunc("TargetFunction", function(arg)
                HookCalled = arg .. "_hooked"
            end)

            TargetFunction("test_val")
        "#;
        engine.execute(script).expect("Hook execution failed");

        let orig: String = engine.eval("OriginalCalled").unwrap();
        let hooked: String = engine.eval("HookCalled").unwrap();
        assert_eq!(orig, "test_val");
        assert_eq!(hooked, "test_val_hooked");
    }

    /// TSK-565 : `frameType` doit rendre le type tel qu'il a été demandé. Il
    /// était mis en majuscules, si bien que l'hôte n'y reconnaissait plus rien
    /// et typait tout cadre venu de Lua en `Frame` : `ActionButton1` cessait
    /// d'être un `CheckButton`, donc d'être interactif, sans la moindre erreur.
    #[test]
    fn test_create_frame_preserves_type_case() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        engine
            .execute(
                r#"
            CreateFrame("CheckButton", "CasedButton", UIParent)
            CreateFrame("Frame", "CasedFrame", UIParent)
        "#,
            )
            .expect("exec failed");

        assert_eq!(engine.eval::<String>("CasedButton.frameType").unwrap(), "CheckButton");
        assert_eq!(engine.eval::<String>("CasedFrame.frameType").unwrap(), "Frame");
    }

    /// TSK-565 : sans `SetAttribute`/`GetAttribute`, `ActionButton_OnLoad`
    /// échouait dès son premier appel et `SecureActionButton_OnClick` repartait
    /// sans rien faire — la barre d'action Lua était morte à la souris alors
    /// que le clavier, traité côté Rust, continuait de fonctionner.
    #[test]
    fn test_frame_attributes_round_trip_and_notify() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        engine
            .execute(
                r#"
            AttrBtn = CreateFrame("Button", "AttrBtn", UIParent)
            Changements = 0
            AttrBtn:SetScript("OnAttributeChanged", function(self, name, value)
                Changements = Changements + 1
            end)
            AttrBtn:SetAttribute("type", "action")
            AttrBtn:SetAttribute("action", 1)
            -- TSK-595 : le client renotifie meme a valeur egale. Les menus
            -- deroulants en dependent (`createframes` est repose a `true` sans
            -- jamais etre remis a `false`), le filtrer bloquait leur liste a
            -- huit boutons.
            AttrBtn:SetAttribute("type", "action")
            Absent = AttrBtn:GetAttribute("inexistant")
        "#,
            )
            .expect("Setup failed");

        assert_eq!(engine.eval::<String>("AttrBtn:GetAttribute('type')").unwrap(), "action");
        assert_eq!(engine.eval::<i32>("AttrBtn:GetAttribute('action')").unwrap(), 1);
        assert_eq!(engine.eval::<i32>("Changements").unwrap(), 3);
        // Un attribut jamais posé vaut nil, et non une chaîne vide : c'est ce
        // que teste `SecureActionButton_OnClick` avant d'agir.
        assert!(engine.eval::<Option<String>>("Absent").unwrap().is_none());
    }

    #[test]
    fn test_fire_frame_script() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        let setup_script = r#"
            TestBtn = CreateFrame("Button", "TestBtn", UIParent)
            Clicked = false
            TestBtn:SetScript("OnClick", function(self)
                Clicked = true
            end)
        "#;
        engine.execute(setup_script).expect("Setup failed");

        let fired = engine.fire_frame_script("TestBtn", "OnClick", None).unwrap();
        assert!(fired);

        let clicked: bool = engine.eval("Clicked").unwrap();
        assert!(clicked);

        // Test inline script
        let inline_fired = engine.fire_frame_script("TestBtn", "OnCustom", Some("InlineResult = self:GetName()")).unwrap();
        assert!(inline_fired);
        let res: String = engine.eval("InlineResult").unwrap();
        assert_eq!(res, "TestBtn");
    }

    #[test]
    fn test_on_update_lifecycle() {
        let mut engine = LuaEngine::new().expect("Init LuaEngine failed");

        let setup_script = r#"
            UpdateFrame = CreateFrame("Frame", "UpdateFrame", UIParent)
            UpdateTotal = 0
            UpdateCount = 0
            UpdateFrame:SetScript("OnUpdate", function(self, elapsed)
                UpdateTotal = UpdateTotal + elapsed
                UpdateCount = UpdateCount + 1
            end)
        "#;
        engine.execute(setup_script).expect("Setup failed");

        engine.update(0.016).unwrap();
        engine.update(0.034).unwrap();

        let count: i32 = engine.eval("UpdateCount").unwrap();
        let total: f32 = engine.eval("UpdateTotal").unwrap();
        assert_eq!(count, 2);
        assert!((total - 0.050).abs() < 0.001);

        // Hidden frames should not receive OnUpdate
        engine.execute("UpdateFrame:Hide()").unwrap();
        engine.update(0.016).unwrap();
        let count_after_hide: i32 = engine.eval("UpdateCount").unwrap();
        assert_eq!(count_after_hide, 2);
    }

    #[test]
    fn test_frame_primitives_and_regions() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        let script = r#"
            local parent = CreateFrame("Frame", "TestParent", UIParent)
            parent:SetSize(300, 200)
            parent:SetID(42)
            parent:SetFrameStrata("HIGH")
            parent:SetFrameLevel(5)

            local child = CreateFrame("Button", "TestChild", parent)
            child:SetSize(100, 50)
            child:SetPoint("TOPLEFT", parent, "TOPLEFT", 10, -10)
            child:SetText("Submit")

            local tex = child:CreateTexture("TestChildIcon", "ARTWORK")
            tex:SetTexture("Interface\\Icons\\Spell_Fire_Fireball")
            tex:SetSize(32, 32)
            tex:SetTexCoord(0.1, 0.9, 0.1, 0.9)
            tex:SetVertexColor(1.0, 0.5, 0.0, 1.0)
            tex:SetBlendMode("ADD")

            local fs = child:CreateFontString("TestChildLabel", "OVERLAY")
            fs:SetText("Ready")
            fs:SetFont("Fonts\\FRIZQT__.TTF", 14)
            fs:SetTextColor(0.0, 1.0, 0.0, 1.0)
            fs:SetJustifyH("LEFT")

            NumChildren = parent:GetNumChildren()
            NumRegions = child:GetNumRegions()
            ChildID = parent:GetID()
            Strata = parent:GetFrameStrata()
            Level = parent:GetFrameLevel()
            TexBlend = tex:GetBlendMode()
            FsText = fs:GetText()
            FsJustify = fs:GetJustifyH()
            TexL, TexR, TexT, TexB = tex:GetTexCoord()
        "#;
        engine.execute(script).expect("Script execution failed");

        let num_children: usize = engine.eval("NumChildren").unwrap();
        let num_regions: usize = engine.eval("NumRegions").unwrap();
        let parent_id: i32 = engine.eval("ChildID").unwrap();
        let strata: String = engine.eval("Strata").unwrap();
        let level: i32 = engine.eval("Level").unwrap();
        let blend: String = engine.eval("TexBlend").unwrap();
        let fs_text: String = engine.eval("FsText").unwrap();
        let fs_justify: String = engine.eval("FsJustify").unwrap();
        let (tex_l, tex_r, tex_t, tex_b): (f32, f32, f32, f32) = engine.eval("(function() return TexL, TexR, TexT, TexB end)()").unwrap();

        assert_eq!(num_children, 1);
        // TSK-1117 : `SetText("Submit")` sur un bouton sans chaine en cree une (comme le client) : 3 regions.
        assert_eq!(num_regions, 3);
        assert_eq!(parent_id, 42);
        assert_eq!(strata, "HIGH");
        assert_eq!(level, 5);
        assert_eq!(blend, "ADD");
        assert_eq!(fs_text, "Ready");
        assert_eq!(fs_justify, "LEFT");
        assert_eq!((tex_l, tex_r, tex_t, tex_b), (0.1, 0.9, 0.1, 0.9));
    }

    #[test]
    fn test_template_inheritance_and_instantiation() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        let script = r#"
            _G.__WOW_TEMPLATES__ = _G.__WOW_TEMPLATES__ or {}

            __WOW_TEMPLATES__["BaseTpl"] = function(frame, parent, name)
                frame:SetSize(64, 64)
                frame:SetID(99)
            end

            __WOW_TEMPLATES__["DerivedTpl"] = function(frame, parent, name)
                if __WOW_TEMPLATES__["BaseTpl"] then
                    __WOW_TEMPLATES__["BaseTpl"](frame, parent, name)
                end
                local t = frame:CreateTexture(nil, "BACKGROUND")
                t:SetTexture("Interface\\Icons\\INV_Misc_Bag_08")
            end

            local instance = CreateFrame("Button", "BagSlot1", UIParent, "DerivedTpl")
            Width = instance:GetWidth()
            Height = instance:GetHeight()
            ID = instance:GetID()
            RegionsCount = instance:GetNumRegions()
        "#;
        engine.execute(script).expect("Script execution failed");

        let w: f32 = engine.eval("Width").unwrap();
        let h: f32 = engine.eval("Height").unwrap();
        let id_val: i32 = engine.eval("ID").unwrap();
        let regions: usize = engine.eval("RegionsCount").unwrap();

        assert_eq!(w, 64.0);
        assert_eq!(h, 64.0);
        assert_eq!(id_val, 99);
        assert_eq!(regions, 1);
    }

    #[test]
    fn test_system_and_container_runtime_apis() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");

        // Peupler un slot de sac dans le state
        {
            let mut st = engine.state.write();
            st.money = 25480; // 2g 54s 80c
            let bag_slots = st.bags.get_mut(&0).unwrap();
            bag_slots[0] = Some(crate::state::ItemData {
                id: 2589,
                name: "Linen Cloth".into(),
                icon: "Interface\\Icons\\INV_Fabric_Wool_01".into(),
                quality: 1,
                count: 20,
                is_locked: false,
                ..Default::default()
            });
        }

        let script = r#"
            -- Test System & Global constants
            MoneyVal = GetMoney()
            WarriorColor = RAID_CLASS_COLORS["WARRIOR"].colorStr
            EpicColor = ITEM_QUALITY_COLORS[4].hex
            
            -- Test String utils
            P1, P2, P3 = strsplit(":", "foo:bar:baz")
            Joined = strjoin("-", "a", "b", "c")
            Trimmed = strtrim("  hello world  ")

            -- Test Table utils
            Tbl = {10, 20, 30}
            tinsert(Tbl, 40)
            Removed = tremove(Tbl, 2)
            TblLen = #Tbl
            wipe(Tbl)
            WipedLen = #Tbl

            -- Test GameTooltip
            GameTooltip:SetOwner(UIParent, "ANCHOR_RIGHT")
            GameTooltip:AddLine("Item Tooltip Header", 1.0, 1.0, 0.0)
            TooltipLine1 = GameTooltip.lines[1].text
            GameTooltip:Hide()
            TooltipShown = GameTooltip:IsShown()

            -- Test Container API
            BagSlots = GetContainerNumSlots(0)
            Tex, Count, Locked, Qual = GetContainerItemInfo(0, 1)
            ItemLink = GetContainerItemLink(0, 1)

            -- Test Use & Move
            UseContainerItem(0, 1)
            PickupContainerItem(0, 1)
            HasCursorItem = CursorHasItem()
            ClearCursor()
            AfterClearCursor = CursorHasItem()
        "#;
        engine.execute(script).expect("Script execution failed");

        let money: u32 = engine.eval("MoneyVal").unwrap();
        let warrior_col: String = engine.eval("WarriorColor").unwrap();
        let epic_col: String = engine.eval("EpicColor").unwrap();
        let (p1, p2, p3): (String, String, String) = engine.eval("(function() return P1, P2, P3 end)()").unwrap();
        let joined: String = engine.eval("Joined").unwrap();
        let trimmed: String = engine.eval("Trimmed").unwrap();
        let removed: i32 = engine.eval("Removed").unwrap();
        let tbl_len: usize = engine.eval("TblLen").unwrap();
        let wiped_len: usize = engine.eval("WipedLen").unwrap();
        let tt_line1: String = engine.eval("TooltipLine1").unwrap();
        let tt_shown: bool = engine.eval("TooltipShown").unwrap();
        let bag_slots: u32 = engine.eval("BagSlots").unwrap();
        let (tex, count, locked, qual): (String, u32, bool, u32) = engine.eval("(function() return Tex, Count, Locked, Qual end)()").unwrap();
        let item_link: String = engine.eval("ItemLink").unwrap();
        let has_cursor: bool = engine.eval("HasCursorItem").unwrap();
        let after_clear: bool = engine.eval("AfterClearCursor").unwrap();

        assert_eq!(money, 25480);
        assert_eq!(warrior_col, "ffc79c6e");
        assert_eq!(epic_col, "a335ee");
        assert_eq!((p1.as_str(), p2.as_str(), p3.as_str()), ("foo", "bar", "baz"));
        assert_eq!(joined, "a-b-c");
        assert_eq!(trimmed, "hello world");
        assert_eq!(removed, 20);
        assert_eq!(tbl_len, 3);
        assert_eq!(wiped_len, 0);
        assert_eq!(tt_line1, "Item Tooltip Header");
        assert!(!tt_shown);
        assert_eq!(bag_slots, 16);
        assert_eq!(tex, "Interface\\Icons\\INV_Fabric_Wool_01");
        assert_eq!(count, 20);
        assert!(!locked);
        assert_eq!(qual, 1);
        assert!(item_link.contains("Linen Cloth"));
        assert!(has_cursor);
        assert!(!after_clear);
        assert_eq!(engine.state.read().pending_item_uses, vec![(0, 1)]);
    }

    #[test]
    fn test_container_frame_lifecycle_and_interactions() {
        let engine = LuaEngine::new().expect("Init LuaEngine");
        
        // Setup state
        {
            let mut st = engine.state.write();
            let mut bags = std::collections::HashMap::new();
            
            // Backpack: 16 slots with items
            let mut bag0 = vec![None; 16];
            bag0[0] = Some(crate::ItemData {
                id: 2589,
                name: "Linen Cloth".into(),
                icon: "Interface\\Icons\\INV_Fabric_Wool_01.blp".into(),
                quality: 1,
                count: 20,
                is_locked: false,
                ..Default::default()
            });
            bag0[1] = Some(crate::ItemData {
                id: 6948,
                name: "Hearthstone".into(),
                icon: "Interface\\Icons\\INV_Misc_Rune_01.blp".into(),
                quality: 1,
                count: 1,
                is_locked: false,
                ..Default::default()
            });
            bags.insert(0, bag0);

            // Bag 1: 4 slots
            let mut bag1 = vec![None; 4];
            bag1[0] = Some(crate::ItemData {
                id: 774,
                name: "Malachite".into(),
                icon: "Interface\\Icons\\INV_Misc_Gem_Emerald_01.blp".into(),
                quality: 2,
                count: 2,
                is_locked: false,
                ..Default::default()
            });
            bags.insert(1, bag1);

            st.bags = bags;
        }

        // Bootstrap helpers and templates
        let bootstrap = r#"
            NUM_CONTAINER_FRAMES = 13
            NUM_BAG_FRAMES = 4
            MAX_CONTAINER_ITEMS = 36
            NUM_CONTAINER_COLUMNS = 4
            CONTAINER_WIDTH = 192
            CONTAINER_OFFSET_Y = 70
            CONTAINER_OFFSET_X = 0
            VISIBLE_CONTAINER_SPACING = 3

            function SetItemButtonTexture(button, texture)
                local icon = _G[button:GetName().."IconTexture"]
                if icon then
                    if texture and texture ~= "" then
                        icon:SetTexture(texture)
                        icon:Show()
                    else
                        icon:Hide()
                    end
                end
            end

            function SetItemButtonCount(button, count)
                local countText = _G[button:GetName().."Count"]
                if countText then
                    if count and count > 1 then
                        countText:SetText(tostring(count))
                        countText:Show()
                    else
                        countText:Hide()
                    end
                end
            end

            function SetItemButtonDesaturated(button, desaturated) end

            _G.__WOW_TEMPLATES__ = _G.__WOW_TEMPLATES__ or {}
            _G.__WOW_TEMPLATES__["ItemButtonTemplate"] = function(frame, parentName, frameName)
                frame:SetSize(37.0, 37.0)
                local icon = frame:CreateTexture(frameName and (frameName.."IconTexture") or "IconTexture", "BORDER")
                icon:SetAllPoints(frame)
                local count = frame:CreateFontString(frameName and (frameName.."Count") or "Count", "OVERLAY")
                count:SetFont("Fonts\\FRIZQT__.TTF", 11.0)
                count:SetPoint("BOTTOMRIGHT", frame, "BOTTOMRIGHT", -2.0, 2.0)
                count:Hide()
            end
        "#;
        engine.execute(bootstrap).expect("Bootstrap failed");

        // Load compiled ContainerFrame.xml.lua
        let compiled_paths = [
                        "../assets/ui/compiled_lua/wotlk-stock/Interface/FrameXML/ContainerFrame.xml.lua",
            "assets/ui/compiled_lua/wotlk-stock/Interface/FrameXML/ContainerFrame.xml.lua",
        ];
        let mut loaded = false;
        for path in &compiled_paths {
            if let Ok(code) = quest3d_plateforme::fs::read_to_string(path) {
                engine.execute(&code).expect("Execute compiled ContainerFrame.xml.lua failed");
                loaded = true;
                break;
            }
        }
        if !loaded {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }

        // Load logic
        let logic = r#"
            function updateContainerFrameAnchors()
                for i = 1, (ContainerFrame1.bagsShown or 0) do
                    local bagName = ContainerFrame1.bags[i]
                    if bagName then
                        local frame = _G[bagName]
                        if frame and frame:IsShown() then
                            frame:ClearAllPoints()
                            local rightOffset = -((i - 1) * (CONTAINER_WIDTH + VISIBLE_CONTAINER_SPACING))
                            frame:SetPoint("BOTTOMRIGHT", UIParent, "BOTTOMRIGHT", rightOffset, CONTAINER_OFFSET_Y)
                        end
                    end
                end
            end

            function ContainerFrame_OnLoad(self)
                self:RegisterEvent("BAG_OPEN")
                self:RegisterEvent("BAG_CLOSED")
                self:RegisterEvent("BAG_UPDATE")
                self:RegisterEvent("ITEM_LOCK_CHANGED")
                if not ContainerFrame1.bagsShown then
                    ContainerFrame1.bagsShown = 0
                    ContainerFrame1.bags = {}
                end
            end

            function ContainerFrame_OnHide(self)
                ContainerFrame1.bagsShown = math.max(0, (ContainerFrame1.bagsShown or 1) - 1)
                updateContainerFrameAnchors()
            end

            function ContainerFrame_OnShow(self)
                ContainerFrame1.bagsShown = (ContainerFrame1.bagsShown or 0) + 1
                if not ContainerFrame1.bags then ContainerFrame1.bags = {} end
                table.insert(ContainerFrame1.bags, self:GetName())
                ContainerFrame_Update(self)
                updateContainerFrameAnchors()
            end

            function OpenBag(id)
                local size = GetContainerNumSlots(id)
                if size > 0 then
                    for i = 1, NUM_CONTAINER_FRAMES do
                        local frame = _G["ContainerFrame"..i]
                        if frame and frame:IsShown() and frame:GetID() == id then
                            return
                        end
                    end
                    ContainerFrame_GenerateFrame(ContainerFrame_GetOpenFrame(), size, id)
                end
            end

            function CloseBag(id)
                for i = 1, NUM_CONTAINER_FRAMES do
                    local frame = _G["ContainerFrame"..i]
                    if frame and frame:IsShown() and frame:GetID() == id then
                        frame:Hide()
                        return
                    end
                end
            end

            function OpenBackpack() OpenBag(0) end

            function ContainerFrame_GetOpenFrame()
                for i = 1, NUM_CONTAINER_FRAMES do
                    local frame = _G["ContainerFrame"..i]
                    if frame and not frame:IsShown() then
                        return frame
                    end
                end
                return nil
            end

            function ContainerFrame_GenerateFrame(frame, size, id)
                if not frame then return end
                frame:SetID(id)
                frame.size = size
                local nameText = _G[frame:GetName().."Name"]
                if nameText then
                    if id == 0 then
                        nameText:SetText("Backpack")
                    else
                        nameText:SetText("Bag " .. id)
                    end
                end
                for i = 1, MAX_CONTAINER_ITEMS do
                    local itemBtn = _G[frame:GetName().."Item"..i]
                    if itemBtn then
                        if i <= size then
                            itemBtn:SetID(i)
                            itemBtn:Show()
                        else
                            itemBtn:Hide()
                        end
                    end
                end
                frame:Show()
            end

            function ContainerFrame_Update(frame)
                if not frame or not frame:IsShown() then return end
                local id = frame:GetID()
                local size = frame.size or GetContainerNumSlots(id)
                for i = 1, size do
                    local itemBtn = _G[frame:GetName().."Item"..i]
                    if itemBtn then
                        local texture, count, locked, quality = GetContainerItemInfo(id, i)
                        SetItemButtonTexture(itemBtn, texture)
                        SetItemButtonCount(itemBtn, count)
                        SetItemButtonDesaturated(itemBtn, locked)
                    end
                end
            end

            function ContainerFrameItemButton_OnClick(self, button)
                local bag = self:GetParent():GetID()
                local slot = self:GetID()
                if button == "RightButton" then
                    UseContainerItem(bag, slot)
                else
                    PickupContainerItem(bag, slot)
                end
                for i = 1, NUM_CONTAINER_FRAMES do
                    local f = _G["ContainerFrame"..i]
                    if f and f:IsShown() then ContainerFrame_Update(f) end
                end
            end

            function ContainerFrameItemButton_OnEnter(self)
                local bag = self:GetParent():GetID()
                local slot = self:GetID()
                GameTooltip:SetOwner(self, "ANCHOR_RIGHT")
                GameTooltip:SetBagItem(bag, slot)
                GameTooltip:Show()
            end

            function ContainerFrameItemButton_OnLeave(self)
                GameTooltip:Hide()
            end

            for i = 1, NUM_CONTAINER_FRAMES do
                local frame = _G["ContainerFrame"..i]
                if frame then ContainerFrame_OnLoad(frame) end
            end
        "#;
        engine.execute(logic).expect("Execute logic failed");

        // 1. Open Backpack
        engine.execute("OpenBackpack()").unwrap();
        let cf1_shown: bool = engine.eval("ContainerFrame1:IsShown()").unwrap();
        let cf1_title: String = engine.eval("ContainerFrame1Name:GetText()").unwrap();
        let slot1_shown: bool = engine.eval("ContainerFrame1Item1:IsShown()").unwrap();
        let slot16_shown: bool = engine.eval("ContainerFrame1Item16:IsShown()").unwrap();
        let slot17_shown: bool = engine.eval("ContainerFrame1Item17:IsShown()").unwrap();

        assert!(cf1_shown);
        assert_eq!(cf1_title, "Backpack");
        assert!(slot1_shown);
        assert!(slot16_shown);
        assert!(!slot17_shown);

        // 2. Open Bag 1 (4 slots)
        engine.execute("OpenBag(1)").unwrap();
        let cf2_shown: bool = engine.eval("ContainerFrame2:IsShown()").unwrap();
        let cf2_title: String = engine.eval("ContainerFrame2Name:GetText()").unwrap();
        let cf2_slot4_shown: bool = engine.eval("ContainerFrame2Item4:IsShown()").unwrap();
        let cf2_slot5_shown: bool = engine.eval("ContainerFrame2Item5:IsShown()").unwrap();

        assert!(cf2_shown);
        assert_eq!(cf2_title, "Bag 1");
        assert!(cf2_slot4_shown);
        assert!(!cf2_slot5_shown);

        // 3. Tooltip check on slot 1
        engine.execute("ContainerFrameItemButton_OnEnter(ContainerFrame1Item1)").unwrap();
        let tt_shown: bool = engine.eval("GameTooltip:IsShown()").unwrap();
        let tt_line1: String = engine.eval("GameTooltip.lines[1].text").unwrap();
        assert!(tt_shown);
        assert!(tt_line1.contains("Linen Cloth"));

        engine.execute("ContainerFrameItemButton_OnLeave(ContainerFrame1Item1)").unwrap();
        let tt_hidden: bool = engine.eval("not GameTooltip:IsShown()").unwrap();
        assert!(tt_hidden);

        // 4. Drag & drop / swap: move Linen Cloth from slot 1 to slot 7
        engine.execute("ContainerFrameItemButton_OnClick(ContainerFrame1Item1, 'LeftButton')").unwrap();
        assert!(engine.eval::<bool>("CursorHasItem()").unwrap());

        engine.execute("ContainerFrameItemButton_OnClick(ContainerFrame1Item7, 'LeftButton')").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());

        // DEC-030 / TSK-529: Intention émise sans muter localement le snapshot confirmé
        assert_eq!(engine.state.read().pending_item_moves, vec![(0, 1, 0, 7)]);

        // Simulation de la confirmation serveur : mise à jour du snapshot confirmé
        {
            let mut st = engine.state.write();
            let item = st.bags.get_mut(&0).unwrap()[0].take();
            st.bags.get_mut(&0).unwrap()[6] = item;
        }

        // Check slots after confirmed move
        let slot1_item_count: u32 = engine.eval("select(2, GetContainerItemInfo(0, 1)) or 0").unwrap();
        let slot7_item_count: u32 = engine.eval("select(2, GetContainerItemInfo(0, 7)) or 0").unwrap();
        assert_eq!(slot1_item_count, 0);
        assert_eq!(slot7_item_count, 20);

        // 5. Close bags
        engine.execute("CloseBag(0)").unwrap();
        engine.execute("CloseBag(1)").unwrap();
        assert!(!engine.eval::<bool>("ContainerFrame1:IsShown()").unwrap());
        assert!(!engine.eval::<bool>("ContainerFrame2:IsShown()").unwrap());
    }

    #[test]
    fn test_glue_apis_and_character_select() {
        let engine = LuaEngine::new().expect("Init LuaEngine");

        // 1. Setup realms and characters
        {
            let mut st = engine.state.write();
            st.realms = vec![
                crate::state::RealmData {
                    name: "AzerothCore".into(),
                    num_characters: 2,
                    invalid: false,
                    realm_type: 1,
                    load: 1,
                    locked: false,
                    major: 3,
                    minor: 3,
                    revision: 5,
                    build: 12340,
                },
            ];

            st.characters = vec![
                crate::state::CharacterSelectData {
                    name: "Arthas".into(),
                    race: "Human".into(),
                    class: "Paladin".into(),
                    level: 80,
                    zone: "Icecrown".into(),
                    sex: 0,
                    ghost: false,
                    pvp: true,
                    flags: 0,
                    force_name_change: false,
                    pcc: false,
                    prc: false,
                    pfc: false,
                    race_id: 1,
                    class_id: 2,
                    guid: 0,
                },
                crate::state::CharacterSelectData {
                    name: "Thrall".into(),
                    race: "Orc".into(),
                    class: "Shaman".into(),
                    level: 80,
                    zone: "Orgrimmar".into(),
                    sex: 0,
                    ghost: false,
                    pvp: false,
                    flags: 0,
                    force_name_change: false,
                    pcc: false,
                    prc: false,
                    pfc: false,
                    race_id: 2,
                    class_id: 7,
                    guid: 0,
                },
            ];
        }

        // 2. Test Login APIs
        let script_login = r#"
            DefaultServerLogin("admin", "admin123")
            SavedName = GetSavedAccountName()
            ClientVer, ClientBuild, ClientDate, ClientTOC = GetClientVersion()
        "#;
        engine.execute(script_login).expect("Script login failed");
        assert_eq!(engine.eval::<String>("SavedName").unwrap(), "admin");
        assert_eq!(engine.eval::<String>("ClientVer").unwrap(), "3.3.5");
        assert_eq!(engine.eval::<u32>("ClientTOC").unwrap(), 30300);
        assert_eq!(
            engine.state.read().pending_login,
            Some(("admin".into(), "admin123".into()))
        );

        // 3. Test RealmList APIs
        let script_realms = r#"
            NumRealms = GetNumRealms()
            RealmName, CharCount = GetRealmInfo(1, 1)
            ChangeRealm(1, 1)
        "#;
        engine.execute(script_realms).expect("Script realms failed");
        assert_eq!(engine.eval::<u32>("NumRealms").unwrap(), 1);
        assert_eq!(engine.eval::<String>("RealmName").unwrap(), "AzerothCore");
        assert_eq!(engine.eval::<u32>("CharCount").unwrap(), 2);
        assert_eq!(engine.state.read().pending_realm_change, Some(1));

        // 4. Test CharacterSelect APIs
        let script_chars = r#"
            NumChars = GetNumCharacters()
            Char1Name, Char1Race, Char1Class, Char1Level = GetCharacterInfo(1)
            Char2Name, Char2Race, Char2Class, Char2Level = GetCharacterInfo(2)
            SelectCharacter(1)
            EnterWorld()
        "#;
        engine.execute(script_chars).expect("Script chars failed");
        assert_eq!(engine.eval::<u32>("NumChars").unwrap(), 2);
        assert_eq!(engine.eval::<String>("Char1Name").unwrap(), "Arthas");
        assert_eq!(engine.eval::<String>("Char1Class").unwrap(), "Paladin");
        assert_eq!(engine.eval::<u32>("Char1Level").unwrap(), 80);
        assert_eq!(engine.eval::<String>("Char2Name").unwrap(), "Thrall");
        assert_eq!(engine.state.read().selected_character_index, 1);
        assert!(engine.state.read().pending_enter_world);

        // 5. Test CharacterCreate APIs
        let script_create = r#"
            NumRaces = GetNumRaces()
            RaceName, RaceFile, RaceID = GetRaceInfo(1)
            NumClasses = GetNumClasses()
            ClassName, ClassFile, ClassID = GetClassInfo(1)
            SelectRace(1)
            SelectClass(1)
            SelectGender(0)
            CreateCharacter("NewHero")
            SetGlueScreen("CharacterSelect")
            CurrentScreen = GetGlueScreen()
        "#;
        engine.execute(script_create).expect("Script create failed");
        assert_eq!(engine.eval::<u32>("NumRaces").unwrap(), 10);
        assert_eq!(engine.eval::<String>("RaceName").unwrap(), "Humain");
        assert_eq!(engine.eval::<u32>("NumClasses").unwrap(), 10);
        assert_eq!(engine.eval::<String>("ClassName").unwrap(), "Guerrier");
        assert_eq!(engine.eval::<String>("CurrentScreen").unwrap(), "CharacterSelect");
        assert_eq!(
            engine.state.read().pending_char_create,
            Some(("NewHero".into(), 1, 1, 0))
        );
    }

    #[test]
    fn test_container_transactions_and_cursor_preserves_snapshot() {
        let engine = LuaEngine::new().expect("Init LuaEngine failed");
        
        // Initialiser le sac à dos avec un objet dans le slot 1
        {
            let mut st = engine.state.write();
            let mut bag0 = vec![None; 16];
            bag0[0] = Some(ItemData {
                id: 1710,
                name: "Potion de soins".into(),
                icon: "Interface\\Icons\\INV_Potion_51".into(),
                quality: 1,
                count: 5,
                is_locked: false,
                ..Default::default()
            });
            st.bags.insert(0, bag0);
        }

        // 1. Prendre l'objet (slot 1) sur le curseur
        engine.execute("PickupContainerItem(0, 1)").unwrap();
        
        // Vérifier que le curseur a l'objet
        assert!(engine.eval::<bool>("CursorHasItem()").unwrap());
        // Vérifier que le snapshot confirmé n'est PAS mutilé (l'objet est toujours présent dans le snapshot serveur)
        {
            let st = engine.state.read();
            assert_eq!(st.cursor_bag_slot, Some((0, 1)));
            assert!(st.bags.get(&0).unwrap()[0].is_some());
            assert_eq!(st.pending_item_moves.len(), 0);
        }

        // 2. Déposer sur le slot 4 -> émission de l'intention réelle sans sentinelle (999,999)
        engine.execute("PickupContainerItem(0, 4)").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        {
            let st = engine.state.read();
            assert_eq!(st.cursor_bag_slot, None);
            assert_eq!(st.pending_item_moves, vec![(0, 1, 0, 4)]);
        }

        // 3. Reprendre et reposer sur le même slot -> annulation
        engine.execute("PickupContainerItem(0, 1)").unwrap();
        assert!(engine.eval::<bool>("CursorHasItem()").unwrap());
        engine.execute("PickupContainerItem(0, 1)").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        {
            let st = engine.state.read();
            assert_eq!(st.cursor_bag_slot, None);
            // Pas de nouveau move ajouté
            assert_eq!(st.pending_item_moves, vec![(0, 1, 0, 4)]);
        }

        // 4. SplitContainerItem : fractionner 5 objets depuis le slot 1 vers le slot 5
        engine.execute("SplitContainerItem(0, 1, 5)").unwrap();
        assert!(engine.eval::<bool>("CursorHasItem()").unwrap());
        {
            let st = engine.state.read();
            assert_eq!(st.cursor_bag_slot, Some((0, 1)));
            assert_eq!(st.cursor_split_count, Some(5));
            assert_eq!(st.cursor_item.as_ref().unwrap().count, 5);
        }

        // Dépôt du split sur le slot 5 -> émission de pending_item_splits avec count = 5
        engine.execute("PickupContainerItem(0, 5)").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        {
            let st = engine.state.read();
            assert_eq!(st.cursor_bag_slot, None);
            assert_eq!(st.cursor_split_count, None);
            assert_eq!(st.pending_item_splits, vec![(0, 1, 0, 5, 5)]);
        }

        // 5. SplitContainerItem avec annulation en reposant sur le même slot
        engine.execute("SplitContainerItem(0, 1, 3)").unwrap();
        assert!(engine.eval::<bool>("CursorHasItem()").unwrap());
        engine.execute("PickupContainerItem(0, 1)").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        {
            let st = engine.state.read();
            assert_eq!(st.cursor_bag_slot, None);
            assert_eq!(st.cursor_split_count, None);
            // Toujours un seul split enregistré
            assert_eq!(st.pending_item_splits, vec![(0, 1, 0, 5, 5)]);
        }
    }
}

/// TSK-622 -- retirer une piece d'equipement au glisser-deposer.
///
/// Le gabarit `PaperDollItemSlotButtonTemplate` renvoie `OnDragStart` et
/// `OnReceiveDrag` vers `PaperDollItemSlotButton_OnClick`, qui appelle
/// `PickupInventoryItem` : ces tests jouent donc la fonction que le geste
/// atteint reellement, pas une voie parallele.
#[cfg(test)]
mod tsk622_retrait_dune_piece_dequipement {
    use crate::{ItemData, LuaEngine};

    fn piece(id: u32, nom: &str) -> ItemData {
        ItemData {
            id,
            name: nom.into(),
            icon: "Interface\\Icons\\INV_Sword_04".into(),
            quality: 2,
            count: 1,
            is_locked: false,
            ..Default::default()
        }
    }

    fn moteur_avec_epee() -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        {
            let mut st = engine.state.write();
            // INVSLOT_HEAD = 1 cote FrameXML, donc l'indice 0 de `equipment`.
            st.equipment[0] = Some(piece(12640, "Heaume"));
            st.bags.insert(0, vec![None; 16]);
        }
        engine
    }

    #[test]
    fn la_prise_ne_touche_pas_le_snapshot_confirme() {
        let engine = moteur_avec_epee();
        engine.execute("PickupInventoryItem(1)").unwrap();
        assert!(engine.eval::<bool>("CursorHasItem()").unwrap());
        let st = engine.state.read();
        assert_eq!(st.cursor_equipped_slot, Some(1));
        // Le serveur n'a rien confirme : la piece est toujours portee.
        assert!(st.equipment[0].is_some());
        assert!(st.pending_item_unequips.is_empty());
    }

    #[test]
    fn un_emplacement_vide_ne_donne_rien_a_porter() {
        let engine = moteur_avec_epee();
        engine.execute("PickupInventoryItem(5)").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        assert_eq!(engine.state.read().cursor_equipped_slot, None);
    }

    #[test]
    fn le_depot_sur_une_case_de_sac_emet_un_seul_retrait() {
        let engine = moteur_avec_epee();
        engine.execute("PickupInventoryItem(1)").unwrap();
        engine.execute("PickupContainerItem(0, 3)").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        let st = engine.state.read();
        assert_eq!(st.pending_item_unequips, vec![(1, 0, 3)]);
        // Un geste, une commande : rien ne doit partir par la file des
        // deplacements entre conteneurs.
        assert!(st.pending_item_moves.is_empty());
        assert!(st.equipment[0].is_some());
    }

    #[test]
    fn reposer_la_piece_sur_son_propre_emplacement_annule_le_geste() {
        let engine = moteur_avec_epee();
        engine.execute("PickupInventoryItem(1)").unwrap();
        engine.execute("PickupInventoryItem(1)").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        let st = engine.state.read();
        assert!(st.pending_equip_swaps.is_empty());
        assert!(st.pending_item_unequips.is_empty());
    }

    #[test]
    fn le_sac_a_dos_accepte_aussi_une_piece_portee() {
        let engine = moteur_avec_epee();
        engine.execute("PickupInventoryItem(1)").unwrap();
        let depose: bool = engine.eval("PutItemInBackpack()").unwrap();
        assert!(depose);
        let st = engine.state.read();
        assert_eq!(st.pending_item_unequips, vec![(1, 0, 1)]);
    }

    #[test]
    fn deux_pieces_portees_sechangent_sans_passer_par_un_sac() {
        let engine = moteur_avec_epee();
        engine.state.write().equipment[2] = Some(piece(12641, "Epaulieres"));
        engine.execute("PickupInventoryItem(1)").unwrap();
        engine.execute("PickupInventoryItem(3)").unwrap();
        let st = engine.state.read();
        assert_eq!(st.pending_equip_swaps, vec![(1, 3)]);
        assert!(st.pending_item_unequips.is_empty());
    }

    #[test]
    fn un_objet_de_sac_pose_sur_un_emplacement_porte_est_un_equipement() {
        let engine = moteur_avec_epee();
        {
            let mut st = engine.state.write();
            let mut sac = vec![None; 16];
            sac[0] = Some(piece(12642, "Casque de cuir"));
            st.bags.insert(0, sac);
        }
        engine.execute("PickupContainerItem(0, 1)").unwrap();
        engine.execute("PickupInventoryItem(1)").unwrap();
        let st = engine.state.read();
        assert_eq!(st.pending_item_equips, vec![(0, 1, 1)]);
        assert!(st.pending_item_moves.is_empty());
    }

    #[test]
    fn clear_cursor_lache_aussi_une_piece_portee() {
        let engine = moteur_avec_epee();
        engine.execute("PickupInventoryItem(1)").unwrap();
        engine.execute("ClearCursor()").unwrap();
        assert!(!engine.eval::<bool>("CursorHasItem()").unwrap());
        assert_eq!(engine.state.read().cursor_equipped_slot, None);
    }
}

/// TSK-623 -- desequiper au double-clic, et seulement s'il reste une place.
///
/// Le double-clic rejoint `UseInventoryItem`, la voie que le client original
/// emprunte au clic droit : ces tests jouent donc la meme fonction que le
/// geste, sans passer par la detection du double-clic elle-meme.
#[cfg(test)]
mod tsk623_desequiper_si_un_sac_a_de_la_place {
    use crate::{ItemData, LuaEngine};

    fn piece(id: u32, nom: &str) -> ItemData {
        ItemData {
            id,
            name: nom.into(),
            icon: "Interface\\Icons\\INV_Helmet_24".into(),
            quality: 2,
            count: 1,
            is_locked: false,
            ..Default::default()
        }
    }

    /// `cases_libres` cases vides dans le sac a dos, le reste occupe. Les quatre
    /// conteneurs restent absents, comme un personnage sans sacs equipes.
    fn moteur(cases_libres: usize) -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        {
            let mut st = engine.state.write();
            st.equipment[0] = Some(piece(12640, "Heaume"));
            let mut sac: Vec<Option<ItemData>> = (0..16).map(|i| Some(piece(1000 + i, "Babiole"))).collect();
            for case in sac.iter_mut().take(cases_libres) {
                *case = None;
            }
            st.bags.insert(0, sac);
        }
        engine
    }

    #[test]
    fn avec_de_la_place_une_seule_commande_part_vers_la_premiere_case_libre() {
        let engine = moteur(0);
        {
            let mut st = engine.state.write();
            // Seule la case 5 est libre : c'est elle qui doit etre choisie.
            st.bags.get_mut(&0).unwrap()[4] = None;
        }
        let range: bool = engine.eval("UseInventoryItem(1)").unwrap();
        assert!(range);
        let st = engine.state.read();
        assert_eq!(st.pending_item_unequips, vec![(1, 0, 5)]);
        // Le snapshot confirme attend la reponse du serveur.
        assert!(st.equipment[0].is_some());
    }

    #[test]
    fn sacs_pleins_rien_ne_part() {
        let engine = moteur(0);
        let range: bool = engine.eval("UseInventoryItem(1)").unwrap();
        assert!(!range);
        let st = engine.state.read();
        assert!(st.pending_item_unequips.is_empty());
        assert!(st.equipment[0].is_some());
    }

    #[test]
    fn un_emplacement_vide_ne_produit_aucune_commande() {
        let engine = moteur(4);
        let range: bool = engine.eval("UseInventoryItem(7)").unwrap();
        assert!(!range);
        assert!(engine.state.read().pending_item_unequips.is_empty());
    }

    #[test]
    fn un_emplacement_de_sac_nest_pas_une_piece_dequipement() {
        let engine = moteur(4);
        // 20 a 23 sont les quatre emplacements de sacs, hors des dix-neuf
        // pieces portees.
        let range: bool = engine.eval("UseInventoryItem(20)").unwrap();
        assert!(!range);
        assert!(engine.state.read().pending_item_unequips.is_empty());
    }

    #[test]
    fn la_piece_va_dans_un_conteneur_quand_le_sac_a_dos_est_plein() {
        let engine = moteur(0);
        engine.state.write().bags.insert(2, vec![None; 16]);
        let range: bool = engine.eval("UseInventoryItem(1)").unwrap();
        assert!(range);
        assert_eq!(engine.state.read().pending_item_unequips, vec![(1, 2, 1)]);
    }
}


/// TSK-628 -- l'onglet « Réputation » vu depuis le FrameXML.
///
/// L'arbre de test a trois etages, comme le vrai (« Classique » porte
/// « Alliance », qui porte Hurlevent) : un arbre plat ne dirait rien du
/// pliage, qui est justement la ou les indices se decalent.
#[cfg(test)]
mod tsk628_api_de_reputation {
    use crate::state::{FactionData, FactionRequest};
    use crate::LuaEngine;

    fn en_tete(nom: &str, depth: u8) -> FactionData {
        FactionData {
            rep_list_id: u32::MAX,
            name: nom.into(),
            is_header: true,
            is_child: depth > 0,
            depth,
            ..Default::default()
        }
    }

    fn faction(nom: &str, rep_list_id: u32, depth: u8) -> FactionData {
        FactionData {
            faction_id: 1000 + rep_list_id,
            rep_list_id,
            name: nom.into(),
            description: format!("Description de {nom}"),
            standing_id: 5,
            bar_min: 3000,
            bar_max: 9000,
            bar_value: 4200,
            is_child: depth > 0,
            depth,
            can_toggle_at_war: true,
            has_rep: true,
            ..Default::default()
        }
    }

    fn moteur() -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().factions = vec![
            en_tete("Classique", 0),
            en_tete("Alliance", 1),
            faction("Hurlevent", 72, 2),
            faction("Forgefer", 47, 2),
            en_tete("Horde", 1),
            faction("Orgrimmar", 76, 2),
        ];
        engine
    }

    #[test]
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    fn les_treize_valeurs_arrivent_dans_l_ordre_du_framexml() {
        let engine = moteur();
        let (nom, description, rang, bar_min, bar_max, bar_valeur, en_guerre,
             peut_basculer, est_en_tete, est_repliee, a_rep, est_suivie, est_enfant):
            (String, String, u32, i32, i32, i32, bool, bool, bool, bool, bool, bool, bool) =
            engine.eval("GetFactionInfo(3)").unwrap();

        assert_eq!(nom, "Hurlevent");
        assert_eq!(description, "Description de Hurlevent");
        assert_eq!((rang, bar_min, bar_max, bar_valeur), (5, 3000, 9000, 4200));
        assert!(!en_guerre && peut_basculer);
        assert!(!est_en_tete && !est_repliee);
        assert!(a_rep, "une faction avec reputation porte une barre");
        assert!(!est_suivie);
        assert!(est_enfant, "isChild est la treizieme valeur, pas la onzieme");
    }

    #[test]
    fn replier_une_en_tete_cache_toute_sa_descendance() {
        let engine = moteur();
        assert_eq!(engine.eval::<u32>("GetNumFactions()").unwrap(), 6);

        // Replier « Alliance » (ligne 2) doit emporter ses deux villes, et
        // elles seules : la Horde reste a l'ecran.
        engine.execute("CollapseFactionHeader(2)").unwrap();
        assert_eq!(engine.eval::<u32>("GetNumFactions()").unwrap(), 4);
        let nom: String = engine.eval("GetFactionInfo(3)").unwrap();
        assert_eq!(nom, "Horde", "les indices suivants se decalent");

        // Replier « Classique » cache aussi les petits-enfants.
        engine.execute("CollapseFactionHeader(1)").unwrap();
        assert_eq!(engine.eval::<u32>("GetNumFactions()").unwrap(), 1);

        engine.execute("ExpandFactionHeader(1)").unwrap();
        assert_eq!(engine.eval::<u32>("GetNumFactions()").unwrap(), 4);
    }

    #[test]
    fn la_guerre_coche_a_l_instant_du_clic_et_part_au_serveur() {
        let engine = moteur();
        engine.execute("FactionToggleAtWar(3)").unwrap();

        let en_guerre: bool = engine
            .eval("local _, _, _, _, _, _, w = GetFactionInfo(3) return w")
            .unwrap();
        assert!(en_guerre);
        assert_eq!(
            engine.state.read().pending_faction_requests,
            vec![FactionRequest::AtWar { rep_list_id: 72, at_war: true }]
        );
    }

    #[test]
    fn une_faction_en_paix_forcee_ne_bascule_pas() {
        let engine = moteur();
        engine.state.write().factions[2].can_toggle_at_war = false;
        engine.execute("FactionToggleAtWar(3)").unwrap();

        assert!(!engine.state.read().factions[2].at_war);
        assert!(engine.state.read().pending_faction_requests.is_empty());
    }

    #[test]
    fn suivre_une_faction_retire_la_precedente() {
        let engine = moteur();
        engine.execute("SetWatchedFactionIndex(3)").unwrap();
        let nom: String = engine.eval("GetWatchedFactionInfo()").unwrap();
        assert_eq!(nom, "Hurlevent");

        engine.execute("SetWatchedFactionIndex(4)").unwrap();
        let nom: String = engine.eval("GetWatchedFactionInfo()").unwrap();
        assert_eq!(nom, "Forgefer");
        assert_eq!(
            engine.state.read().factions.iter().filter(|f| f.is_watched).count(),
            1
        );

        // Zero ne suit plus rien, et le serveur doit l'apprendre.
        engine.execute("SetWatchedFactionIndex(0)").unwrap();
        assert!(engine.eval::<Option<String>>("GetWatchedFactionInfo()").unwrap().is_none());
        assert_eq!(
            engine.state.read().pending_faction_requests.last(),
            Some(&FactionRequest::Watched(None))
        );
    }

    #[test]
    fn le_sommeil_ne_prend_que_les_lignes_qui_ont_une_reputation() {
        let engine = moteur();
        // Ligne 2 : l'en-tete « Alliance », sans reputation propre.
        engine.execute("SetFactionInactive(2)").unwrap();
        assert!(engine.state.read().pending_faction_requests.is_empty());
        assert!(!engine.eval::<bool>("IsFactionInactive(2)").unwrap());

        engine.execute("SetFactionInactive(3)").unwrap();
        assert!(engine.eval::<bool>("IsFactionInactive(3)").unwrap());
        assert_eq!(
            engine.state.read().pending_faction_requests,
            vec![FactionRequest::Inactive { rep_list_id: 72, inactive: true }]
        );

        engine.execute("SetFactionActive(3)").unwrap();
        assert!(!engine.eval::<bool>("IsFactionInactive(3)").unwrap());
    }

    #[test]
    fn un_index_hors_liste_ne_rend_rien_plutot_que_la_derniere_ligne() {
        let engine = moteur();
        assert!(engine.eval::<Option<String>>("GetFactionInfo(0)").unwrap().is_none());
        assert!(engine.eval::<Option<String>>("GetFactionInfo(7)").unwrap().is_none());
    }
}

#[cfg(test)]
mod tsk629_api_de_monnaies {
    use crate::state::CurrencyData;
    use crate::LuaEngine;

    fn en_tete(nom: &str) -> CurrencyData {
        CurrencyData {
            name: nom.into(),
            is_header: true,
            is_expanded: true,
            ..Default::default()
        }
    }

    fn devise(nom: &str, count: u32, item_id: u32, extra: u32, icon: &str) -> CurrencyData {
        CurrencyData {
            name: nom.into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count,
            extra_currency_type: extra,
            icon: icon.into(),
            item_id,
        }
    }

    fn moteur() -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        engine.state.write().currencies = vec![
            en_tete("Donjons et raids"),
            devise("Embleme de givre", 12, 49426, 0, "Interface\\Icons\\spell_holy_championsbond"),
            devise("Embleme de triomphe", 45, 47241, 0, "Interface\\Icons\\spell_holy_summonchampion"),
            en_tete("Joueur contre Joueur"),
            devise("Points d'arene", 850, 0, 1, "Interface\\PVPFrame\\PVP-ArenaPoints-Icon"),
            devise("Points d'honneur", 15000, 0, 2, "Interface\\TargetingFrame\\UI-PVP-Alliance"),
        ];
        engine
    }

    #[test]
    fn taille_de_liste_et_lecture_des_valeurs() {
        let engine = moteur();
        assert_eq!(engine.eval::<u32>("GetCurrencyListSize()").unwrap(), 6);

        let (nom, is_header, is_expanded, is_unused, is_watched, count, extra, icon, item_id): (
            String,
            bool,
            bool,
            bool,
            bool,
            u32,
            u32,
            String,
            u32,
        ) = engine
            .eval("return GetCurrencyListInfo(2)")
            .unwrap();

        assert_eq!(nom, "Embleme de givre");
        assert!(!is_header);
        assert!(!is_expanded);
        assert!(!is_unused);
        assert!(!is_watched);
        assert_eq!(count, 12);
        assert_eq!(extra, 0);
        assert_eq!(icon, "Interface\\Icons\\spell_holy_championsbond");
        assert_eq!(item_id, 49426);
    }

    #[test]
    fn replier_une_en_tete_masque_ses_devises() {
        let engine = moteur();
        // Ligne 1 : « Donjons et raids ».
        engine.execute("CollapseCurrencyHeader(1)").unwrap();
        assert_eq!(engine.eval::<u32>("GetCurrencyListSize()").unwrap(), 4);

        // Ligne 2 devient « Joueur contre Joueur ».
        let nom: String = engine.eval("return GetCurrencyListInfo(2)").unwrap();
        assert_eq!(nom, "Joueur contre Joueur");

        // Deplier avec ExpandCurrencyList(1, 1).
        engine.execute("ExpandCurrencyList(1, 1)").unwrap();
        assert_eq!(engine.eval::<u32>("GetCurrencyListSize()").unwrap(), 6);
    }

    #[test]
    fn suivi_au_sac_a_dos() {
        let engine = moteur();
        engine.execute("SetCurrencyBackpack(2, 1)").unwrap(); // Embleme de givre
        engine.execute("SetCurrencyBackpack(5, 1)").unwrap(); // Points d'arene

        let (nom1, count1, extra1, _icon1, item1): (String, u32, u32, String, u32) =
            engine.eval("return GetBackpackCurrencyInfo(1)").unwrap();
        assert_eq!(nom1, "Embleme de givre");
        assert_eq!(count1, 12);
        assert_eq!(extra1, 0);
        assert_eq!(item1, 49426);

        let (nom2, count2, extra2, _icon2, _item2): (String, u32, u32, String, u32) =
            engine.eval("return GetBackpackCurrencyInfo(2)").unwrap();
        assert_eq!(nom2, "Points d'arene");
        assert_eq!(count2, 850);
        assert_eq!(extra2, 1);

        assert!(engine.eval::<Option<String>>("return GetBackpackCurrencyInfo(3)").unwrap().is_none());

        // Retirer le premier
        engine.execute("SetCurrencyBackpack(2, 0)").unwrap();
        let (nom_reste, _, _, _, _): (String, u32, u32, String, u32) =
            engine.eval("return GetBackpackCurrencyInfo(1)").unwrap();
        assert_eq!(nom_reste, "Points d'arene");
    }

    #[test]
    fn mise_en_inactif() {
        let engine = moteur();
        engine.execute("SetCurrencyUnused(2, 1)").unwrap();
        let is_unused: bool = engine.eval("local _, _, _, u = GetCurrencyListInfo(2) return u").unwrap();
        assert!(is_unused);

        engine.execute("SetCurrencyUnused(2, 0)").unwrap();
        let is_unused: bool = engine.eval("local _, _, _, u = GetCurrencyListInfo(2) return u").unwrap();
        assert!(!is_unused);
    }

    #[test]
    fn hors_bornes_rend_nil() {
        let engine = moteur();
        assert!(engine.eval::<Option<String>>("return GetCurrencyListInfo(0)").unwrap().is_none());
        assert!(engine.eval::<Option<String>>("return GetCurrencyListInfo(100)").unwrap().is_none());
    }
}


#[cfg(test)]
mod tests_tsk934_addons_reels {
    //! TSK-934 : les bibliotheques et addons types du depot (LibStub, CallbackHandler-1.0, Ace
    //! reduit, un addon d'infobulle, un addon de barres) se chargent et fonctionnent sur le
    //! moteur, avec le socle FrameXML minimal quand le pack compile manque.
    use crate::LuaEngine;

    fn moteur_avec_les_addons() -> (LuaEngine, Vec<String>, std::path::PathBuf) {
        let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let addons = racine.join("assets/ui/validations/addons");
        let sauvegardes = quest3d_plateforme::env::temp_dir().join(format!("quest3d_tsk934_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&sauvegardes);
        let engine = LuaEngine::new().unwrap();
        crate::charger_le_socle_de_test(&engine);
        engine.lua.globals().set("__QUEST3D_LOGGED_IN__", false).unwrap();
        let charges = engine.charger_les_addons_tiers(&addons, &sauvegardes);
        (engine, charges, sauvegardes)
    }

    fn evenement(engine: &LuaEngine, nom: &str, args: &[&str]) {
        engine.fire_event(nom, args).unwrap_or_else(|e| panic!("{nom} : {e}"));
    }

    #[test]
    fn les_bibliotheques_et_les_addons_types_se_chargent_et_repondent() {
        let _verrou = crate::VERROU_VALIDATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let (engine, charges, sauvegardes) = moteur_avec_les_addons();
        for attendu in ["LibStub", "CallbackHandler-1.0", "Quest3DAceLite", "Quest3DTooltipPlus", "Quest3DBarsLite", "Quest3DValidation"] {
            assert!(charges.iter().any(|c| c == attendu), "{attendu} non charge : {charges:?}");
        }
        // Connexion comme le client : PLAYER_LOGIN puis PLAYER_ENTERING_WORLD.
        engine.lua.globals().set("__QUEST3D_LOGGED_IN__", true).unwrap();
        evenement(&engine, "PLAYER_LOGIN", &[]);
        evenement(&engine, "PLAYER_ENTERING_WORLD", &[]);
        let rapport: String = engine
            .eval(
                r#"(function()
                local L = LibStub
                if not L or not L:GetLibrary("AceAddon-3.0", true) then return "LibStub / AceAddon" end
                local T = Quest3DTooltipPlus
                if not T then return "TooltipPlus absent" end
                if not T.initialized then return "OnInitialize non appele" end
                if not T.enabled then return "OnEnable non appele (IsLoggedIn / PLAYER_LOGIN)" end
                if not T.db or not T.db.profile or T.db.profile.classColor ~= true then return "AceDB : valeurs par defaut" end
                if T.db:GetCurrentProfile() ~= "Default" then return "profil " .. tostring(T.db:GetCurrentProfile()) end
                -- commande /ttp via SlashCmdList, comme le chat.
                if not ChatFrame_ExecuteSlashCommand("/ttp class") then return "/ttp non enregistree" end
                if T.db.profile.classColor ~= false then return "/ttp class sans effet" end
                ChatFrame_ExecuteSlashCommand("/ttp profile Essai")
                if T.db:GetCurrentProfile() ~= "Essai" or T.refreshed ~= 1 then return "SetProfile / OnProfileChanged" end
                if T.db.profile.classColor ~= true then return "le nouveau profil repart des defauts" end
                -- message Ace.
                T:SendMessage("Quest3DTooltipPlus_Ping", 42)
                if T.pinged ~= 42 then return "SendMessage / RegisterMessage" end
                -- crochets sur GameTooltip.
                GameTooltip:SetOwner(UIParent, "ANCHOR_NONE")
                GameTooltip:SetUnit("player")
                if T.lastSetUnit ~= "player" then return "SecureHook(GameTooltip, SetUnit) : " .. tostring(T.lastSetUnit) end
                local s = GameTooltip:GetScript("OnTooltipSetUnit")
                if not s then return "HookScript OnTooltipSetUnit absent" end
                s(GameTooltip)
                if (T.unitLines or 0) < 1 then return "OnTooltipSetUnit non execute" end
                local B = Quest3DBarsLite
                if not B or not B.loaded then return "BarsLite : ADDON_LOADED" end
                if not B.loggedIn or not B.inWorld then return "BarsLite : PLAYER_LOGIN / ENTERING_WORLD" end
                if type(B.realm) ~= "string" or type(B.build) ~= "number" then return "GetRealmName / GetBuildInfo" end
                if #B.buttons ~= 6 or not Quest3DBarsLiteButton3 or not Quest3DBarsLiteButton3Icon then return "boutons avec gabarit et $parent" end
                if Quest3DBarsLiteButton3:GetAttribute("spell") ~= "Attack" then return "SetAttribute" end
                if not B.menuBuilt then
                    ChatFrame_ExecuteSlashCommand("/q3bars menu")
                end
                if not B.menuBuilt then return "UIDropDownMenu_Initialize" end
                ChatFrame_ExecuteSlashCommand("/q3b show")
                if not B.frame:IsShown() or B.db.shown ~= true then return "/q3b show" end
                ChatFrame_ExecuteSlashCommand("/q3bars scale 1.5")
                if B.db.scale ~= 1.5 then return "scale" end
                ChatFrame_ExecuteSlashCommand("/q3bars reset")
                if not StaticPopup_LastShown or StaticPopup_LastShown.which ~= "QUEST3DBARSLITE_RESET" then return "StaticPopup_Show" end
                StaticPopup_Accept("QUEST3DBARSLITE_RESET")
                if not B.resetDone or B.db.scale ~= 1.0 then return "OnAccept" end
                ChatFrame_MessageEventHandler(DEFAULT_CHAT_FRAME, "CHAT_MSG_SYSTEM", "bonjour")
                ChatFrame_MessageEventHandler(DEFAULT_CHAT_FRAME, "CHAT_MSG_SYSTEM", "")
                if B.filtered ~= 1 then return "ChatFrame_AddMessageEventFilter : " .. tostring(B.filtered) end
                if #INTERFACEOPTIONS_ADDONCATEGORIES < 1 or B.panel.name ~= "Quest3D BarsLite" then return "InterfaceOptions_AddCategory" end
                B.panel.refresh()
                B.frame:GetScript("OnUpdate")(B.frame, 0.2)
                if (B.updates or 0) < 1 then return "OnUpdate cadence" end
                if B.hotkeysHooked == nil then ActionButton_UpdateHotkeys(nil) end
                if B.hotkeysHooked ~= 1 then return "hooksecurefunc sur le FrameXML : " .. tostring(B.hotkeysHooked) end
                return "ok"
            end)()"#,
            )
            .unwrap();
        assert_eq!(rapport, "ok");

        // SavedVariables des deux addons, puis seconde session : AceDB retrouve son profil, le
        // compteur de lancements de BarsLite avance.
        evenement(&engine, "PLAYER_LOGOUT", &[]);
        let ecrites = engine.sauvegarder_les_saved_variables(&sauvegardes);
        assert!(ecrites >= 2, "SavedVariables ecrites : {ecrites}");
        let engine2 = LuaEngine::new().unwrap();
        crate::charger_le_socle_de_test(&engine2);
        let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        engine2.charger_les_addons_tiers(&racine.join("assets/ui/validations/addons"), &sauvegardes);
        evenement(&engine2, "PLAYER_LOGIN", &[]);
        let (profil, lancements): (String, i64) = engine2.eval("Quest3DTooltipPlus.db:GetCurrentProfile(), Quest3DBarsLiteChar.launches").unwrap();
        assert_eq!((profil.as_str(), lancements), ("Essai", 2));
        let _ = quest3d_plateforme::fs::remove_dir_all(&sauvegardes);
    }
}


#[cfg(test)]
mod tests_tsk935_addons_externes {
    //! TSK-935 : des addons existants, pris tels quels dans `QUEST3D_ADDONS_EXTERNES` (un dossier
    //! `Interface/AddOns` ou une copie), se chargent sur le moteur. Sans la variable, le test
    //! s'ignore. Avec `--nocapture`, il imprime un rapport par addon : charge, ou la premiere
    //! erreur, et les erreurs Lua remises au gestionnaire.
    use crate::LuaEngine;

    #[test]
    fn les_addons_externes_se_chargent() {
        let Ok(dossier) = quest3d_plateforme::env::var("QUEST3D_ADDONS_EXTERNES") else {
            eprintln!("QUEST3D_ADDONS_EXTERNES absent : test ignore");
            return;
        };
        let dossier = std::path::PathBuf::from(dossier);
        let engine = LuaEngine::new().unwrap();
        crate::charger_le_socle_de_test(&engine);
        engine
            .execute("__ERREURS_LUA__ = {}; seterrorhandler(function(m) table.insert(__ERREURS_LUA__, tostring(m)) end)")
            .unwrap();
        // Un joueur connu, comme au moment ou le client charge les addons (nom, classe, race, niveau).
        {
            let mut s = engine.state.write();
            s.player.exists = true;
            s.player.name = "Testeur".into();
            s.player.class_name = "WARRIOR".into();
            s.player.class_id = 1;
            s.player.race_name = "Human".into();
            s.player.race_id = 1;
            s.player.level = 80;
            // Client anglais : les addons publics sont ecrits pour enUS (Questie 2.x a des
            // traductions frFR incompletes qui font echouer AceLocale-2.2 sur un client francais).
            s.locale = "enUS".into();
        }
        engine.addon_loader.write().decouvrir_les_addons_tiers(&dossier).expect("dossier d'addons");
        let noms: Vec<String> = engine.addon_loader.read().load_order.clone();
        let mut rapport = Vec::new();
        let mut echecs = 0;
        for nom in &noms {
            let (a_la_demande, deja) = {
                let l = engine.addon_loader.read();
                let i = &l.addons[nom];
                (i.load_on_demand, i.is_loaded)
            };
            if deja {
                continue;
            }
            let (ok, raison) = crate::api::addons::charger_un_addon(&engine.lua, &engine.addon_loader, &engine.dispatcher, nom);
            let etat = match (ok, a_la_demande) {
                (true, true) => "charge (a la demande)".to_string(),
                (true, false) => "charge".to_string(),
                (false, _) => {
                    echecs += 1;
                    format!("ECHEC : {}", raison.unwrap_or_default().lines().take(6).map(|l| l.chars().take(240).collect::<String>()).collect::<Vec<_>>().join("\n      "))
                }
            };
            rapport.push(format!("- {nom} : {etat}"));
        }
        engine.lua.globals().set("__QUEST3D_LOGGED_IN__", true).unwrap();
        for ev in ["PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            if let Err(e) = engine.fire_event(ev, &[]) {
                rapport.push(format!("- {ev} : {}", e.to_string().lines().next().unwrap_or("")));
            }
        }
        let _ = engine.execute("for _ = 1, 3 do __QUEST3D_TICK_TIMERS__() end");
        let erreurs: Vec<String> = engine.eval("__ERREURS_LUA__").unwrap_or_default();
        println!("== TSK-935 : {} addon(s) dans {}, {echecs} en echec, {} erreur(s) Lua remises au gestionnaire", noms.len(), dossier.display(), erreurs.len());
        for l in &rapport {
            println!("{l}");
        }
        for e in erreurs.iter().take(40) {
            println!("  erreur : {}", e.lines().take(8).map(|l| l.chars().take(240).collect::<String>()).collect::<Vec<_>>().join("\n      "));
        }
        assert_eq!(echecs, 0, "des addons externes n'ont pas charge (voir le rapport ci-dessus)");
    }
}

/// Socle FrameXML minimal des tests d'addons, puis les replis sans DBC.
#[cfg(test)]
pub(crate) fn charger_le_socle_de_test(engine: &crate::engine::LuaEngine) {
    let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for fichier in ["socle_framexml_minimal.lua", "replis_sans_dbc.lua"] {
        let source = quest3d_plateforme::fs::read_to_string(racine.join("assets/ui/validations").join(fichier)).unwrap();
        engine.lua.load(&source).set_name(fichier).exec().unwrap_or_else(|e| panic!("{fichier} : {e}"));
    }
}

/// TSK-936 : l'interface officielle 3.3.5 entiere (`Interface/FrameXML` + `Interface/AddOns/Blizzard_*`,
/// arbre public `wow-ui-source` etiquette 3.3.5) chargee comme un addon nomme `FrameXML`, puis les
/// addons externes par-dessus (ElvUI). Sans `QUEST3D_INTERFACE_335`, le test s'ignore.
#[cfg(test)]
mod tests_tsk936_interface_complete {
    use crate::engine::LuaEngine;

    #[test]
    fn le_framexml_335_puis_les_addons_externes_se_chargent() {
        let Ok(interface) = quest3d_plateforme::env::var("QUEST3D_INTERFACE_335") else {
            eprintln!("QUEST3D_INTERFACE_335 absent : test ignore");
            return;
        };
        let interface = std::path::PathBuf::from(interface);
        let engine = LuaEngine::new().unwrap();
        engine
            .execute("__ERREURS_LUA__ = {}; seterrorhandler(function(m) table.insert(__ERREURS_LUA__, tostring(m)) end)")
            .unwrap();
        {
            let mut s = engine.state.write();
            s.player.exists = true;
            s.player.name = "Testeur".into();
            s.player.class_name = "WARRIOR".into();
            s.player.class_id = 1;
            s.player.race_name = "Human".into();
            s.player.race_id = 1;
            s.player.level = 80;
            s.locale = "enUS".into();
        }
        {
            let mut l = engine.addon_loader.write();
            // `Interface/FrameXML/FrameXML.toc` : l'interface elle-meme, decouverte comme un addon.
            l.discover_addons(&interface).expect("dossier Interface");
            l.discover_addons(&interface.join("AddOns")).expect("dossier Interface/AddOns");
            assert!(l.addons.contains_key("FrameXML"), "FrameXML.toc introuvable dans {}", interface.display());
        }
        if let Ok(externes) = quest3d_plateforme::env::var("QUEST3D_ADDONS_EXTERNES") {
            engine.addon_loader.write().decouvrir_les_addons_tiers(std::path::Path::new(&externes)).expect("addons externes");
        }
        let mut rapport = Vec::new();
        let mut echecs = 0;
        let charger = |nom: &str, rapport: &mut Vec<String>, echecs: &mut usize| {
            let (ok, raison) = crate::api::addons::charger_un_addon(&engine.lua, &engine.addon_loader, &engine.dispatcher, nom);
            // `UIParent.lua` pose `seterrorhandler(_ERRORMESSAGE)`, qui n'affiche rien sans la
            // fenetre des erreurs : le collecteur du test reprend la main apres chaque addon.
            engine.execute("seterrorhandler(function(m) table.insert(__ERREURS_LUA__, tostring(m) .. '\\n' .. debugstack(2)) end)").unwrap();
            if ok {
                rapport.push(format!("- {nom} : charge"));
            } else {
                *echecs += 1;
                let detail = raison.unwrap_or_default().lines().take(8).map(|l| l.chars().take(240).collect::<String>()).collect::<Vec<_>>().join("\n      ");
                rapport.push(format!("- {nom} : ECHEC : {detail}"));
            }
        };
        charger("FrameXML", &mut rapport, &mut echecs);
        {
            let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
            let replis = quest3d_plateforme::fs::read_to_string(racine.join("assets/ui/validations/replis_sans_dbc.lua")).unwrap();
            engine.lua.load(&replis).set_name("replis_sans_dbc.lua").exec().unwrap();
        }
        let noms: Vec<String> = engine.addon_loader.read().load_order.clone();
        // Les addons Blizzard non « a la demande » (Blizzard_TokenUI) suivent le FrameXML.
        let blizzard_au_demarrage: Vec<String> = {
            let l = engine.addon_loader.read();
            noms.iter().filter(|n| n.to_lowercase().starts_with("blizzard_") && !l.addons[*n].load_on_demand).cloned().collect()
        };
        for nom in blizzard_au_demarrage {
            charger(&nom, &mut rapport, &mut echecs);
        }
        // Comme le client : les addons ordinaires avant l'entree dans le monde, ceux a la demande
        // (`ElvUI_OptionsUI`, ouvert par `/ec`) apres, une fois l'addon principal initialise.
        let a_charger = |a_la_demande: bool| -> Vec<String> {
            let l = engine.addon_loader.read();
            noms.iter()
                .filter(|n| !n.to_lowercase().starts_with("blizzard_") && n.as_str() != "FrameXML")
                .filter(|n| !l.addons[*n].is_loaded && l.addons[*n].is_enabled && l.addons[*n].load_on_demand == a_la_demande)
                .cloned()
                .collect()
        };
        for nom in a_charger(false) {
            charger(&nom, &mut rapport, &mut echecs);
        }
        engine.lua.globals().set("__QUEST3D_LOGGED_IN__", true).unwrap();
        for ev in ["PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
            if let Err(e) = engine.fire_event(ev, &[]) {
                echecs += 1;
                rapport.push(format!("- {ev} : {}", e.to_string().lines().take(6).collect::<Vec<_>>().join("\n      ")));
            }
        }
        for nom in a_charger(true) {
            charger(&nom, &mut rapport, &mut echecs);
        }
        let _ = engine.execute("for _ = 1, 3 do __QUEST3D_TICK_TIMERS__() end");
        let erreurs: Vec<String> = engine.eval("__ERREURS_LUA__").unwrap_or_default();
        // Ecarts connus, hors de portee du moteur : ElvUI indexe les regions internes d'un
        // `EditBox` du client (bordures que le XML ne declare pas) par leur position.
        let connus = ["Skins/Blizzard/GuildRegistrar", "Skins/Blizzard/ArenaRegistrar", "Skins/Blizzard/Misc.lua\"]:99"];
        let (connues, erreurs): (Vec<String>, Vec<String>) = erreurs.into_iter().partition(|e| connus.iter().any(|c| e.lines().next().unwrap_or("").contains(c)));
        let cadres: usize = engine.eval("local n = 0 for _ in pairs(__QUEST3D_CADRES__ or {}) do n = n + 1 end return n").unwrap_or(0);
        let elvui: String = engine
            .eval("local E = ElvUI and ElvUI[1] if not E then return 'ElvUI absent' end local L = ElvUI[2] return string.format('ElvUI %s, classe %s, initialise=%s, modules=%d, locale=%s, L=%s, L.Version=%s, meta=%s', tostring(E.version), tostring(E.myclass), tostring(E.initialized), (function() local n = 0 for _ in pairs(E.modules or {}) do n = n + 1 end return n end)(), GetLocale(), type(L), tostring(L and rawget(L, 'Version')), tostring(L and getmetatable(L) ~= nil))")
            .unwrap_or_else(|e| e.to_string());
        // TSK-936 suite : WeakAuras (NoM0Re/WeakAuras-WotLK) et Details (Bunny67/Details-WotLK).
        let autres: String = engine
            .eval("local t = {} if WeakAuras then table.insert(t, string.format('WeakAuras %s, %d genre(s) de declencheurs, options=%s', tostring(WeakAuras.versionString), #(WeakAuras.genericTriggerTypes or {}), tostring(WeakAurasOptions ~= nil or (WeakAuras.OpenOptions ~= nil)))) end if Details then table.insert(t, string.format('Details %s, %d instance(s), plugins=%d', tostring(Details.version or (Details.GetVersionString and Details:GetVersionString())), #(Details.tabela_instancias or {}), (function() local n = 0 for _ in pairs((Details.PluginCount and {}) or (Details.RaidTables and Details.RaidTables.NameTable) or {}) do n = n + 1 end return n end)())) end return table.concat(t, ' ; ')")
            .unwrap_or_else(|e| e.to_string());
        for a in engine.addon_loader.read().avertissements.iter().take(40) {
            println!("  avertissement : {a}");
        }
        println!("== TSK-936 : {} addon(s), {echecs} en echec, {} erreur(s) Lua remises au gestionnaire, {cadres} cadre(s) anonymes ; {elvui} ; {autres}", noms.len(), erreurs.len());
        for l in &rapport {
            println!("{l}");
        }
        for e in &connues {
            println!("  ecart connu : {}", e.lines().next().unwrap_or(""));
        }
        for e in erreurs.iter().take(60) {
            println!("  erreur : {}", e.lines().take(8).map(|l| l.chars().take(240).collect::<String>()).collect::<Vec<_>>().join("\n      "));
        }
        assert_eq!(echecs, 0, "l'interface ou des addons n'ont pas charge (voir le rapport ci-dessus)");
        assert!(erreurs.is_empty(), "{} erreur(s) Lua remises au gestionnaire", erreurs.len());
    }
}

/// Les tests qui chargent `assets/ui/validations/addons` s'y relaient : l'un y efface puis
/// regenere `Quest3DValidation.xml.lua`, l'autre le lirait a moitie ecrit.
#[cfg(test)]
pub(crate) static VERROU_VALIDATIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());
