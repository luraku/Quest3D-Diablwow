//! TSK-981 -- couche de compatibilite pour les addons ecrits contre l'API recente (4.x a 11.x) :
//! espaces `C_*`, `Mixin`, reserves d'objets, registre de rappels, `Enum`, `GetSpellInfo` en table.
//! Installee seulement quand un addon le demande (`## Interface` d'un client moderne, Classic et Forever compris (TSK-1150), ou
//! `## X-Quest3D-API: retail`) : les addons 3.3.5 ne voient aucun de ces noms. Tout y est additif
//! (jamais de remplacement d'une fonction 3.3.5) et chaque fonction se rabat sur l'API 3.3.5.

use mlua::prelude::*;

/// Vrai si le TOC vise l'API recente.
pub fn demande_l_api_recente(interface: Option<&str>, api: Option<&str>) -> bool {
    if api.is_some_and(|a| a.trim().eq_ignore_ascii_case("retail")) {
        return true;
    }
    // TSK-1150 : les clients Classic modernes (Era 1.13+, TBC 2.5, Wrath 3.4) et Forever (1.6x) ont l'API
    // recente ; seuls 1.12, 2.0 a 2.4 et 3.0 a 3.3 (dont 30300) ont l'ancienne. Une valeur de la liste suffit.
    let moderne = |n: u32| n >= 40000 || (11300..20000).contains(&n) || (20500..30000).contains(&n) || (30400..40000).contains(&n);
    interface.is_some_and(|i| i.split(',').filter_map(|v| v.trim().parse::<u32>().ok()).any(moderne))
}

pub fn installer(lua: &Lua) -> LuaResult<()> {
    lua.load(r##"
        if __QUEST3D_API_RECENTE__ then return end
        __QUEST3D_API_RECENTE__ = true

        -- Mixins.
        function Mixin(objet, ...)
            for i = 1, select("#", ...) do
                local m = select(i, ...)
                if m then for k, v in pairs(m) do objet[k] = v end end
            end
            return objet
        end
        function CreateFromMixins(...) return Mixin({}, ...) end
        function CreateAndInitFromMixin(mixin, ...)
            local o = CreateFromMixins(mixin)
            if o.Init then o:Init(...) end
            return o
        end
        function CreateCounter(debut) local n = debut or 0 return function() n = n + 1 return n end end
        function Lerp(a, b, t) return a + (b - a) * t end
        function Clamp(v, mn, mx) return math.max(mn, math.min(mx, v)) end
        function Saturate(v) return Clamp(v, 0, 1) end
        function Round(v) return math.floor(v + 0.5) end
        function tDeleteItem(t, item) for i = #t, 1, -1 do if t[i] == item then table.remove(t, i) end end end
        function tContains(t, item) for _, v in pairs(t) do if v == item then return true end end return false end
        function tInvert(t) local r = {} for k, v in pairs(t) do r[v] = k end return r end
        function CopyTable(t) local c = {} for k, v in pairs(t) do c[k] = type(v) == "table" and CopyTable(v) or v end return c end
        function SecondsToClock(s) s = math.floor(s or 0) return string.format("%d:%02d", math.floor(s / 60), s % 60) end
        function GetTimePreciseSec() return GetTime() end
        function debugprofilestop() return GetTime() * 1000 end
        function issecretvalue() return false end
        function issecrettable() return false end
        function securecallfunction(f, ...) return f(...) end
        function secureexecuterange(t, f, ...) for k, v in pairs(t) do f(k, v, ...) end end
        function nop() end
        function FrameUtil_RegisterFrameForEvents(f, evenements) for _, e in ipairs(evenements) do f:RegisterEvent(e) end end
        function FrameUtil_UnregisterFrameForEvents(f, evenements) for _, e in ipairs(evenements) do f:UnregisterEvent(e) end end

        -- Registre de rappels.
        CallbackRegistryMixin = {}
        function CallbackRegistryMixin:OnLoad() self.__rappels = {} end
        function CallbackRegistryMixin:GenerateCallbackEvents(evenements)
            self.Event = self.Event or {}
            for _, e in ipairs(evenements) do self.Event[e] = e end
        end
        function CallbackRegistryMixin:SetUndefinedEventsAllowed(a) self.__libre = a end
        function CallbackRegistryMixin:RegisterCallback(evenement, fn, proprietaire, ...)
            self.__rappels = self.__rappels or {}
            self.__rappels[evenement] = self.__rappels[evenement] or {}
            local args = { ... }
            self.__rappels[evenement][proprietaire or fn] = function(...) if proprietaire then return fn(proprietaire, ...) else return fn(...) end end
        end
        function CallbackRegistryMixin:UnregisterCallback(evenement, proprietaire)
            if self.__rappels and self.__rappels[evenement] then self.__rappels[evenement][proprietaire] = nil end
        end
        function CallbackRegistryMixin:UnregisterAllCallbacksByEvent(evenement) if self.__rappels then self.__rappels[evenement] = nil end end
        function CallbackRegistryMixin:TriggerEvent(evenement, ...)
            local liste = self.__rappels and self.__rappels[evenement]
            if not liste then return end
            -- Comme le client : le rappel recoit (proprietaire, arguments...), sans le nom de l'evenement.
            for _, f in pairs(liste) do f(...) end
        end
        function CreateCallbackRegistry() local r = CreateFromMixins(CallbackRegistryMixin) r:OnLoad() return r end
        EventRegistry = EventRegistry or CreateCallbackRegistry()
        EventRegistry:SetUndefinedEventsAllowed(true)
        function EventRegistry:RegisterFrameEventAndCallback(evenement, fn, proprietaire, ...)
            self:RegisterCallback(evenement, fn, proprietaire, ...)
            self.__cadre = self.__cadre or CreateFrame("Frame", "Quest3DEventRegistryFrame")
            self.__cadre:RegisterEvent(evenement)
            self.__cadre:SetScript("OnEvent", function(_, e, ...) self:TriggerEvent(e, ...) end)
        end

        -- Reserves d'objets et de cadres.
        ObjectPoolMixin = {}
        function ObjectPoolMixin:OnLoad(creer, remettre) self.creer = creer self.remettre = remettre self.actifs = {} self.inactifs = {} end
        function ObjectPoolMixin:Acquire()
            local o = table.remove(self.inactifs)
            local nouveau = o == nil
            if nouveau then o = self.creer(self) end
            self.actifs[o] = true
            return o, nouveau
        end
        function ObjectPoolMixin:Release(o)
            if not self.actifs[o] then return false end
            self.actifs[o] = nil
            if self.remettre then self.remettre(self, o) end
            table.insert(self.inactifs, o)
            return true
        end
        function ObjectPoolMixin:ReleaseAll() for o in pairs(self.actifs) do self:Release(o) end end
        function ObjectPoolMixin:EnumerateActive() return pairs(self.actifs) end
        function ObjectPoolMixin:EnumerateInactive() return ipairs(self.inactifs) end
        function ObjectPoolMixin:GetNumActive() local n = 0 for _ in pairs(self.actifs) do n = n + 1 end return n end
        function ObjectPoolMixin:GetNextActive(courant) local o = next(self.actifs, courant) return o end
        function CreateObjectPool(creer, remettre) local p = CreateFromMixins(ObjectPoolMixin) p:OnLoad(creer, remettre) return p end
        local function remettre_un_cadre(_, f) f:Hide() f:ClearAllPoints() if f.SetParent then f:SetParent(nil) end end
        function CreateFramePool(genre, parent, gabarit, remettre, _, nom)
            local compteur = 0
            return CreateObjectPool(function()
                compteur = compteur + 1
                return CreateFrame(genre or "Frame", nom and (nom .. compteur) or nil, parent, gabarit)
            end, remettre or remettre_un_cadre)
        end
        function CreateTexturePool(parent, couche, sous_couche, gabarit, remettre)
            return CreateObjectPool(function() return parent:CreateTexture(nil, couche, gabarit, sous_couche) end, remettre or function(_, t) t:Hide() t:ClearAllPoints() end)
        end
        function CreateFontStringPool(parent, couche, sous_couche, gabarit, remettre)
            return CreateObjectPool(function() return parent:CreateFontString(nil, couche, gabarit) end, remettre or function(_, t) t:Hide() t:ClearAllPoints() end)
        end
        function CreateFramePoolCollection()
            local c = { reserves = {} }
            function c:CreatePool(genre, parent, gabarit, remettre) local p = CreateFramePool(genre, parent, gabarit, remettre) self.reserves[gabarit or genre] = p return p end
            function c:GetPool(cle) return self.reserves[cle] end
            function c:Acquire(cle) local p = self.reserves[cle] return p and p:Acquire() end
            function c:ReleaseAll() for _, p in pairs(self.reserves) do p:ReleaseAll() end end
            function c:EnumerateActive() local tout = {} for _, p in pairs(self.reserves) do for o in pairs(p.actifs) do tout[o] = true end end return pairs(tout) end
            return c
        end

        -- Enum.
        Enum = Enum or {}
        Enum.PowerType = Enum.PowerType or { HealthCost = -2, None = -1, Mana = 0, Rage = 1, Focus = 2, Energy = 3, ComboPoints = 4, Runes = 5, RunicPower = 6, SoulShards = 7, LunarPower = 8, HolyPower = 9, Alternate = 10, Maelstrom = 11, Chi = 12, Insanity = 13, Obsolete = 14, Obsolete2 = 15, ArcaneCharges = 16, Fury = 17, Pain = 18, Essence = 19, NumPowerTypes = 20 }
        Enum.ItemQuality = Enum.ItemQuality or { Poor = 0, Common = 1, Standard = 1, Uncommon = 2, Good = 2, Rare = 3, Epic = 4, Legendary = 5, Artifact = 6, Heirloom = 7, WoWToken = 8 }
        Enum.ItemClass = Enum.ItemClass or { Consumable = 0, Container = 1, Weapon = 2, Gem = 3, Armor = 4, Reagent = 5, Projectile = 6, Tradegoods = 7, ItemEnhancement = 8, Recipe = 9, CurrencyTokenObsolete = 10, Quiver = 11, Questitem = 12, Key = 13, PermanentObsolete = 14, Miscellaneous = 15, Glyph = 16 }
        Enum.UnitSex = Enum.UnitSex or { Male = 2, Female = 3, Neutral = 1, None = 0 }
        Enum.BagIndex = Enum.BagIndex or { Backpack = 0, Bag_1 = 1, Bag_2 = 2, Bag_3 = 3, Bag_4 = 4, Bank = -1, Keyring = -2 }
        Enum.TooltipDataType = Enum.TooltipDataType or { Item = 0, Spell = 1, Unit = 2, Corpse = 3, Object = 4, Currency = 5, BattlePet = 6, UnitAura = 7, AzeriteEssence = 8, CompanionPet = 9, Mount = 10, PetAction = 11, Achievement = 12, EnhancedConduit = 13, EquipmentSet = 14, InstanceLock = 15, PvPBrawl = 16, RecipeRankInfo = 17, Totem = 18, Toy = 19, CorruptionCleanser = 20, MinimapMouseover = 21, Flyout = 22, Quest = 23, QuestPartyProgress = 24, Macro = 25, Debug = 26 }
        Enum.SpellBookSpellBank = Enum.SpellBookSpellBank or { Player = 0, Pet = 1 }
        Enum.ChatFrameTextType = Enum.ChatFrameTextType or { Text = 0 }
        LE_EXPANSION_LEVEL_CURRENT = LE_EXPANSION_LEVEL_CURRENT or 2
        WOW_PROJECT_ID = WOW_PROJECT_ID or 11
        WOW_PROJECT_MAINLINE = WOW_PROJECT_MAINLINE or 1
        WOW_PROJECT_CLASSIC = WOW_PROJECT_CLASSIC or 2
        WOW_PROJECT_WRATH_CLASSIC = WOW_PROJECT_WRATH_CLASSIC or 11

        -- Espaces C_*.
        C_Map = C_Map or {}
        function C_Map.GetBestMapForUnit(unite) return GetCurrentMapAreaID and GetCurrentMapAreaID() or 0 end
        function C_Map.GetMapInfo(id)
            local nom = GetMapInfo and GetMapInfo() or nil
            return { mapID = id, name = GetZoneText and GetZoneText() or tostring(nom), mapType = 3, parentMapID = 0 }
        end
        function C_Map.GetPlayerMapPosition(id, unite)
            if GetPlayerMapPosition then local x, y = GetPlayerMapPosition(unite or "player") if x then return { x = x, y = y, GetXY = function(p) return p.x, p.y end } end end
            return nil
        end
        function C_Map.GetMapChildrenInfo() return {} end
        function C_Map.GetFallbackWorldMapID() return 0 end
        C_QuestLog = C_QuestLog or {}
        function C_QuestLog.GetNumQuestLogEntries() if GetNumQuestLogEntries then return GetNumQuestLogEntries() end return 0, 0 end
        function C_QuestLog.GetInfo(index)
            if not GetQuestLogTitle then return nil end
            local titre, niveau, groupe, entete, replie, complete, frequence, id = GetQuestLogTitle(index)
            if not titre then return nil end
            return { title = titre, level = niveau or 0, suggestedGroup = groupe or 0, isHeader = entete and true or false, isCollapsed = replie and true or false, questID = id or 0, frequency = frequence or 0, isComplete = complete, questLogIndex = index }
        end
        function C_QuestLog.GetQuestInfo(id)
            if not GetQuestLogTitle then return nil end
            for i = 1, (GetNumQuestLogEntries and GetNumQuestLogEntries() or 0) do local t, _, _, _, _, _, _, q = GetQuestLogTitle(i) if q == id then return t end end
            return nil
        end
        function C_QuestLog.GetLogIndexForQuestID(id)
            for i = 1, (GetNumQuestLogEntries and GetNumQuestLogEntries() or 0) do local _, _, _, _, _, _, _, q = GetQuestLogTitle(i) if q == id then return i end end
            return nil
        end
        function C_QuestLog.IsQuestFlaggedCompleted(id) return IsQuestFlaggedCompleted and IsQuestFlaggedCompleted(id) or false end
        function C_QuestLog.GetSelectedQuest() return GetQuestLogSelection and select(8, GetQuestLogTitle(GetQuestLogSelection())) or 0 end
        function C_QuestLog.GetQuestObjectives(id)
            local index = C_QuestLog.GetLogIndexForQuestID(id)
            local r = {}
            if index and GetNumQuestLeaderBoards then
                for i = 1, GetNumQuestLeaderBoards(index) do local texte, genre, fini = GetQuestLogLeaderBoard(i, index) r[i] = { text = texte, type = genre, finished = fini } end
            end
            return r
        end
        function C_QuestLog.GetTitleForQuestID(id) return C_QuestLog.GetQuestInfo(id) end
        function C_QuestLog.IsOnQuest(id) return C_QuestLog.GetLogIndexForQuestID(id) ~= nil end
        function C_QuestLog.GetMaxNumQuests() return 25 end
        function C_QuestLog.GetMaxNumQuestsCanAccept() return 25 end
        C_Item = C_Item or {}
        function C_Item.GetItemInfo(id) if GetItemInfo then return GetItemInfo(id) end end
        function C_Item.GetItemInfoInstant(id) if GetItemInfo then local nom, lien, qualite, niveau, requis, classe, sous_classe, _, emplacement, icone, _, id_classe, id_sous_classe = GetItemInfo(id) return (tonumber(id) or 0), classe, sous_classe, emplacement, icone, id_classe, id_sous_classe end end
        function C_Item.GetItemNameByID(id) return (GetItemInfo and GetItemInfo(id)) end
        function C_Item.GetItemIconByID(id) return select(10, GetItemInfo(id)) end
        function C_Item.GetItemQualityByID(id) return select(3, GetItemInfo(id)) end
        function C_Item.GetItemCount(...) return GetItemCount and GetItemCount(...) or 0 end
        function C_Item.GetItemSpell(id) if GetItemSpell then return GetItemSpell(id) end end
        function C_Item.DoesItemExist(loc) return loc ~= nil end
        function C_Item.IsItemInRange(id, unite) return IsItemInRange and IsItemInRange(id, unite) end
        function C_Item.GetItemCooldown(id) if GetItemCooldown then return GetItemCooldown(id) end return 0, 0, 1 end
        function C_Item.IsEquippableItem(id) return IsEquippableItem and IsEquippableItem(id) or false end
        function C_Item.GetItemClassInfo(id) return (tostring(id)) end
        C_Container = C_Container or {}
        function C_Container.GetContainerNumSlots(sac) return GetContainerNumSlots and GetContainerNumSlots(sac) or 0 end
        function C_Container.GetContainerNumFreeSlots(sac) return GetContainerNumFreeSlots and GetContainerNumFreeSlots(sac) or 0 end
        function C_Container.GetContainerItemID(sac, case) return GetContainerItemID and GetContainerItemID(sac, case) end
        function C_Container.GetContainerItemLink(sac, case) return GetContainerItemLink and GetContainerItemLink(sac, case) end
        function C_Container.GetContainerItemInfo(sac, case)
            if not GetContainerItemInfo then return nil end
            local icone, nombre, verrou, qualite, lisible, pillable, lien = GetContainerItemInfo(sac, case)
            if not icone then return nil end
            return { iconFileID = icone, stackCount = nombre or 1, isLocked = verrou and true or false, quality = qualite, isReadable = lisible, hasLoot = pillable, hyperlink = lien, itemID = GetContainerItemID and GetContainerItemID(sac, case), hasNoValue = false, isFiltered = false, isBound = false }
        end
        function C_Container.UseContainerItem(...) if UseContainerItem then UseContainerItem(...) end end
        function C_Container.PickupContainerItem(...) if PickupContainerItem then PickupContainerItem(...) end end
        function C_Container.GetContainerItemCooldown(sac, case) if GetContainerItemCooldown then return GetContainerItemCooldown(sac, case) end return 0, 0, 1 end
        function C_Container.GetBagName(sac) return GetBagName and GetBagName(sac) end
        C_Spell = C_Spell or {}
        if not C_Spell.GetSpellInfo then
            function C_Spell.GetSpellInfo(id)
                local nom, rang, icone, cout, _, _, temps, portee_min, portee_max = GetSpellInfo(id)
                if not nom then return nil end
                return { name = nom, iconID = icone, castTime = temps, minRange = portee_min, maxRange = portee_max, spellID = tonumber(id) or 0, rank = rang }
            end
        end
        C_Spell.GetSpellName = C_Spell.GetSpellName or function(id) return (GetSpellInfo(id)) end
        C_Spell.GetSpellTexture = C_Spell.GetSpellTexture or function(id) return GetSpellTexture and GetSpellTexture(id) or select(3, GetSpellInfo(id)) end
        C_Spell.GetSpellCooldown = C_Spell.GetSpellCooldown or function(id) local debut, duree, actif, mod = GetSpellCooldown(id) return { startTime = debut or 0, duration = duree or 0, isEnabled = actif ~= 0, modRate = mod or 1 } end
        C_Spell.GetSpellLink = C_Spell.GetSpellLink or function(id) return GetSpellLink and GetSpellLink(id) end
        C_Spell.IsSpellUsable = C_Spell.IsSpellUsable or function(id) if IsUsableSpell then return IsUsableSpell(id) end return true, false end
        C_Spell.DoesSpellExist = C_Spell.DoesSpellExist or function(id) return GetSpellInfo(id) ~= nil end
        C_Spell.GetSpellCharges = C_Spell.GetSpellCharges or function() return nil end
        C_Spell.RequestLoadSpellData = C_Spell.RequestLoadSpellData or function() end
        C_UnitAuras = C_UnitAuras or {}
        local function aura_en_table(index, ...)
            local nom, icone, nombre, genre, duree, fin, source, volable, _, id = ...
            if not nom then return nil end
            return { name = nom, icon = icone, applications = nombre or 0, dispelName = genre, duration = duree or 0, expirationTime = fin or 0, sourceUnit = source, isStealable = volable, spellId = id, auraInstanceID = index, isHarmful = false, isHelpful = true, points = {} }
        end
        function C_UnitAuras.GetAuraDataByIndex(unite, index, filtre)
            local a = aura_en_table(index, UnitAura(unite, index, filtre))
            if a and filtre and filtre:find("HARMFUL") then a.isHarmful = true a.isHelpful = false end
            return a
        end
        function C_UnitAuras.GetBuffDataByIndex(unite, index, filtre) return C_UnitAuras.GetAuraDataByIndex(unite, index, filtre or "HELPFUL") end
        function C_UnitAuras.GetDebuffDataByIndex(unite, index, filtre) return C_UnitAuras.GetAuraDataByIndex(unite, index, filtre or "HARMFUL") end
        function C_UnitAuras.GetPlayerAuraBySpellID(id)
            for i = 1, 40 do local a = C_UnitAuras.GetAuraDataByIndex("player", i, "HELPFUL") if not a then break end if a.spellId == id then return a end end
            for i = 1, 40 do local a = C_UnitAuras.GetAuraDataByIndex("player", i, "HARMFUL") if not a then break end if a.spellId == id then return a end end
            return nil
        end
        function C_UnitAuras.GetAuraDataBySlot() return nil end
        function AuraUtil_ForEachAura(unite, filtre, max, fn, en_table)
            for i = 1, max or 40 do
                local a = C_UnitAuras.GetAuraDataByIndex(unite, i, filtre)
                if not a then break end
                local stop = en_table and fn(a) or fn(UnitAura(unite, i, filtre))
                if stop then break end
            end
        end
        AuraUtil = AuraUtil or { ForEachAura = AuraUtil_ForEachAura, FindAuraByName = function(nom, unite, filtre) for i = 1, 40 do local n = UnitAura(unite, i, filtre) if not n then break end if n == nom then return UnitAura(unite, i, filtre) end end end }
        C_DateAndTime = C_DateAndTime or {}
        function C_DateAndTime.GetServerTimeLocal() return time() end
        function C_DateAndTime.GetCurrentCalendarTime() local d = date("*t") return { year = d.year, month = d.month, monthDay = d.day, weekday = d.wday, hour = d.hour, minute = d.min } end
        function C_DateAndTime.GetCalendarTimeFromEpoch(e) local d = date("*t", math.floor(e / 1000000)) return { year = d.year, month = d.month, monthDay = d.day, weekday = d.wday, hour = d.hour, minute = d.min } end
        C_PlayerInfo = C_PlayerInfo or {}
        function C_PlayerInfo.GetClass(u) return UnitClass(u and u.unit or "player") end
        function C_PlayerInfo.GetRace(u) return UnitRace(u and u.unit or "player") end
        function C_PlayerInfo.GetSex(u) return UnitSex(u and u.unit or "player") end
        function C_PlayerInfo.UnitIsSameServer() return true end
        function C_PlayerInfo.IsPlayerNPERestricted() return false end
        C_Seasons = C_Seasons or { HasActiveSeason = function() return false end, GetActiveSeason = function() return 0 end }
        C_EventUtils = C_EventUtils or { IsEventValid = function() return true end }
        C_Texture = C_Texture or { GetAtlasInfo = function() return nil end, GetTitleIconTexture = function() return nil end }
        C_ClassColor = C_ClassColor or { GetClassColor = function(classe) local c = RAID_CLASS_COLORS and RAID_CLASS_COLORS[classe] if c then c.GetRGB = function(s) return s.r, s.g, s.b end c.GenerateHexColor = function(s) return string.format("ff%02x%02x%02x", s.r * 255, s.g * 255, s.b * 255) end end return c end }
        C_ChatInfo = C_ChatInfo or {}
        C_ChatInfo.SendAddonMessage = C_ChatInfo.SendAddonMessage or function(...) if SendAddonMessage then SendAddonMessage(...) end return 0 end
        C_ChatInfo.RegisterAddonMessagePrefix = C_ChatInfo.RegisterAddonMessagePrefix or function() return 0 end
        C_ChatInfo.IsAddonMessagePrefixRegistered = C_ChatInfo.IsAddonMessagePrefixRegistered or function() return true end
        C_Minimap = C_Minimap or { GetTrackingInfo = function() return nil end, GetNumTrackingTypes = function() return GetNumTrackingTypes and GetNumTrackingTypes() or 0 end }
        C_LootHistory = C_LootHistory or { GetNumItems = function() return 0 end }
        C_CurrencyInfo = C_CurrencyInfo or { GetCurrencyInfo = function() return nil end, GetCurrencyListSize = function() return GetCurrencyListSize and GetCurrencyListSize() or 0 end }
        C_PvP = C_PvP or { IsWarModeDesired = function() return false end, IsRatedBattleground = function() return false end, IsArena = function() return IsActiveBattlefieldArena and IsActiveBattlefieldArena() or false end }
        C_Scenario = C_Scenario or { IsInScenario = function() return false end }
        C_TaskQuest = C_TaskQuest or { GetQuestsForPlayerByMapID = function() return {} end }
        C_PetBattles = C_PetBattles or { IsInBattle = function() return false end }
        C_ToyBox = C_ToyBox or { GetNumToys = function() return 0 end }
        C_MountJournal = C_MountJournal or { GetNumMounts = function() return GetNumCompanions and GetNumCompanions("MOUNT") or 0 end }
        C_Reputation = C_Reputation or { GetFactionDataByIndex = function(i) if GetFactionInfo then local nom, desc, rang, mn, mx, val = GetFactionInfo(i) if nom then return { name = nom, description = desc, reaction = rang, currentReactionThreshold = mn, nextReactionThreshold = mx, currentStanding = val, factionID = i } end end end, GetNumFactions = function() return GetNumFactions and GetNumFactions() or 0 end }
        C_GossipInfo = C_GossipInfo or { GetOptions = function() return {} end, GetText = function() return GetGossipText and GetGossipText() or "" end }
        C_UIWidgetManager = C_UIWidgetManager or {}
        C_Timer = C_Timer or {}
        C_FriendList = C_FriendList or { GetNumFriends = function() return GetNumFriends and GetNumFriends() or 0 end, GetFriendInfoByIndex = function(i) if GetFriendInfo then local nom, niveau, classe, zone, connecte = GetFriendInfo(i) if nom then return { name = nom, level = niveau, className = classe, area = zone, connected = connecte } end end end }
        C_Garrison = C_Garrison or {}
        C_Soulbinds = C_Soulbinds or { GetActiveSoulbindID = function() return 0 end }
        C_Covenants = C_Covenants or { GetActiveCovenantID = function() return 0 end }
        C_SpecializationInfo = C_SpecializationInfo or { GetSpecialization = function() return GetActiveTalentGroup and GetActiveTalentGroup() or 1 end, GetSpecializationInfo = function(i) return i, "Spec " .. tostring(i) end }
        C_Macro = C_Macro or {}
        C_Console = C_Console or { GetAllCommands = function() return {} end }
        C_System = C_System or { GetFrameStack = function() return {} end }
        C_LFGList = C_LFGList or { GetActiveEntryInfo = function() return nil end }
        C_BattleNet = C_BattleNet or { GetFriendAccountInfo = function() return nil end }
        C_Club = C_Club or { IsEnabled = function() return false end }
        C_SocialRestrictions = C_SocialRestrictions or { IsChatDisabled = function() return false end }
        C_StorePublic = C_StorePublic or { IsEnabled = function() return false end }
        C_AreaPoiInfo = C_AreaPoiInfo or { GetAreaPOIForMap = function() return {} end }
        C_UnitPowerBarInfo = C_UnitPowerBarInfo or {}
        C_NamePlate = C_NamePlate or { GetNamePlates = function() return {} end, GetNamePlateForUnit = function() return nil end }
        C_Housing = C_Housing or {}
        -- GetSpellInfo en table pour les addons qui en testent la forme.
        GetSpellTabInfo = GetSpellTabInfo or function(i) return "Onglet " .. i, nil, 0, 0 end
        UnitAuraSlots = UnitAuraSlots or function() return nil end
        GetSpecialization = GetSpecialization or C_SpecializationInfo.GetSpecialization
        GetSpecializationInfo = GetSpecializationInfo or C_SpecializationInfo.GetSpecializationInfo
        GetNumSpecializations = GetNumSpecializations or function() return 2 end
        UnitEffectiveLevel = UnitEffectiveLevel or UnitLevel
        IsPlayerSpell = IsPlayerSpell or function(id) return IsSpellKnown and IsSpellKnown(id) or false end
        GetCVarInfo = GetCVarInfo or function(n) return GetCVar and GetCVar(n), GetCVar and GetCVar(n) end
        InCombatLockdown = InCombatLockdown or function() return false end
        UnitTokenFromGUID = UnitTokenFromGUID or function() return nil end
        GetClassColor = GetClassColor or function(classe) local c = RAID_CLASS_COLORS and RAID_CLASS_COLORS[classe] if c then return c.r, c.g, c.b, string.format("ff%02x%02x%02x", c.r * 255, c.g * 255, c.b * 255) end return 1, 1, 1, "ffffffff" end
        GetLocale = GetLocale or function() return "frFR" end
        ScrollBoxConstants = ScrollBoxConstants or { AlignCenter = 0.5, AlignBegin = 0, AlignEnd = 1 }
        ScrollUtil = ScrollUtil or { InitScrollBoxListWithScrollBar = function() end, InitScrollBoxWithScrollBar = function() end, AddManagedScrollBarVisibilityBehavior = function() end }
        CreateScrollBoxListLinearView = CreateScrollBoxListLinearView or function() return { SetElementInitializer = function() end, SetElementExtent = function() end, SetPadding = function() end } end
        CreateDataProvider = CreateDataProvider or function(t) local d = { elements = t or {} } function d:Insert(e) table.insert(self.elements, e) end function d:GetSize() return #self.elements end function d:Enumerate() return ipairs(self.elements) end function d:Flush() self.elements = {} end return d end
        UIDropDownMenu_SetWidth = UIDropDownMenu_SetWidth or function() end

        -- TSK-1182 : gabarits de fenetre modernes absents du 3.3.5a. Acceptes a vide, ils donnaient une
        -- fenetre sans fond ni bordure ; en echec, l'addon prend son repli (BackdropTemplate + SetBackdrop).
        if not __quest3d_gabarits_modernes_refuses then
            __quest3d_gabarits_modernes_refuses = true
            local creer = CreateFrame
            local refuses = { SettingsFrameTemplate = true, BasicFrameTemplateWithInset = true, BasicFrameTemplate = true }
            CreateFrame = function(t, nom, parent, gabarit, ...)
                if gabarit and refuses[gabarit] then error("gabarit inconnu : " .. gabarit, 2) end
                return creer(t, nom, parent, gabarit, ...)
            end
        end

        -- TSK-1150 (Spoken) : panneau d'options moderne (`Settings`), pose sur celui du client 3.3.5a.
        if not Settings then
            Settings = {}
            local categories = {}
            local function categorie(cadre, nom)
                -- TSK-1182 : un canevas n'apparait qu'a l'ouverture des reglages (le panneau 3.3.5a le montre).
                if cadre and cadre.Hide then cadre:Hide() end
                local c = { ID = nom, name = nom, frame = cadre }
                function c:GetID() return self.ID end
                categories[nom] = c
                return c
            end
            function Settings.RegisterCanvasLayoutCategory(cadre, nom)
                -- Libelle du panneau 3.3.5a (`frame.name`) ; l'identite du cadre est `__name` (GetName).
                cadre.name = nom
                local c = categorie(cadre, nom)
                return c, c
            end
            function Settings.RegisterCanvasLayoutSubcategory(parent, cadre, nom)
                cadre.name = nom
                cadre.parent = parent and parent.name
                local c = categorie(cadre, nom)
                if InterfaceOptions_AddCategory then InterfaceOptions_AddCategory(cadre, nom) end
                return c, c
            end
            function Settings.RegisterAddOnCategory(c)
                -- TSK-1182 : 2e argument (addon) -> onglet AddOns. Sans lui, `issecure()` (toujours vrai ici)
                -- rangeait la page parmi les categories du jeu, affichee par-dessus « Controls ».
                -- shortcut: issecure() ne suit pas la contamination ; un addon 3.3.5 qui appelle
                -- InterfaceOptions_AddCategory(panel) seul tombe encore dans la liste du jeu.
                if c and c.frame and InterfaceOptions_AddCategory then InterfaceOptions_AddCategory(c.frame, c.name) end
            end
            function Settings.GetCategory(id) return categories[id] end
            function Settings.OpenToCategory(id)
                local c = categories[id]
                local cible = c and c.frame or id
                -- Deux fois, comme les addons 3.3.5 : la premiere ouvre le cadre, la seconde la page.
                if InterfaceOptionsFrame_OpenToCategory then
                    -- TSK-1182 : fenetre d'abord. Ouverte par la categorie, elle garde « Controls » (ne visible
                    -- dans le XML, jamais `displayedPanel`) sous la page demandee.
                    if InterfaceOptionsFrame and not InterfaceOptionsFrame:IsShown() then InterfaceOptionsFrame:Show() end
                    InterfaceOptionsFrame_OpenToCategory(cible)
                    InterfaceOptionsFrame_OpenToCategory(cible)
                end
            end
        end

        -- TSK-1150 : `WorldMapFrame:OnMapChanged()` (carte moderne) : appelee a chaque changement de carte
        -- du client 3.3.5a (`WORLD_MAP_UPDATE`), pour que les `hooksecurefunc` des addons s'y accrochent.
        if WorldMapFrame and not WorldMapFrame.OnMapChanged then
            function WorldMapFrame:OnMapChanged() end
            local relais = CreateFrame("Frame")
            relais:RegisterEvent("WORLD_MAP_UPDATE")
            relais:SetScript("OnEvent", function() WorldMapFrame:OnMapChanged() end)
        end
    "##)
    .set_name("compat_retail")
    .exec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_du_toc() {
        assert!(demande_l_api_recente(Some("100207"), None));
        assert!(demande_l_api_recente(Some("110002, 40400"), None));
        assert!(demande_l_api_recente(Some("30300"), Some("retail")));
        assert!(!demande_l_api_recente(Some("30300"), None));
        assert!(!demande_l_api_recente(None, None));
        // TSK-1150 : Forever (16001), Classic Era (11509), TBC Anniversary (20506), Wrath Classic (30403).
        for i in ["16001", "11509, 20506, 16001", "20506", "30403"] {
            assert!(demande_l_api_recente(Some(i), None), "{i}");
        }
        for i in ["11200", "20400", "30300", "30000"] {
            assert!(!demande_l_api_recente(Some(i), None), "{i}");
        }
    }

    /// TSK-1150 : `Settings` s'appuie sur le panneau d'options 3.3.5a ; `OnMapChanged` suit `WORLD_MAP_UPDATE`.
    #[test]
    fn tsk1150_settings_et_on_map_changed() {
        let e = crate::LuaEngine::new().unwrap();
        e.lua
            .load("INSCRITS = {} OUVERTS = {} function InterfaceOptions_AddCategory(f, addon) table.insert(INSCRITS, f.name .. '/' .. tostring(f.parent) .. '/' .. tostring(addon)) end function InterfaceOptionsFrame_OpenToCategory(f) table.insert(OUVERTS, f.name .. (InterfaceOptionsFrame.vu and '+' or '-')) end InterfaceOptionsFrame = { IsShown = function(s) return s.vu end, Show = function(s) s.vu = true end } WorldMapFrame = CreateFrame('Frame', 'WorldMapFrame')")
            .exec()
            .unwrap();
        installer(&e.lua).unwrap();
        let (inscrits, ouverts, id, vu): (String, String, String, i64) = e
            .lua
            .load(
                "local c = Settings.RegisterCanvasLayoutCategory(CreateFrame('Frame'), 'Spoken') Settings.RegisterAddOnCategory(c)
                 Settings.RegisterCanvasLayoutSubcategory(c, CreateFrame('Frame'), 'Quetes')
                 Settings.OpenToCategory('Spoken')
                 VU = 0 hooksecurefunc(WorldMapFrame, 'OnMapChanged', function() VU = VU + 1 end)
                 return table.concat(INSCRITS, ','), table.concat(OUVERTS, ','), Settings.GetCategory('Quetes'):GetID(), VU",
            )
            .eval()
            .unwrap();
        assert_eq!((inscrits.as_str(), ouverts.as_str(), id.as_str(), vu), ("Spoken/nil/Spoken,Quetes/Spoken/Quetes", "Spoken+,Spoken+", "Quetes", 0));
        e.fire_event("WORLD_MAP_UPDATE", &[]).unwrap();
        assert_eq!(e.lua.load("return VU").eval::<i64>().unwrap(), 1);
    }

    /// TSK-1182 : le canevas d'options d'un addon (Spoken, cree sous UIParent) reste cache jusqu'a
    /// l'ouverture des reglages ; il s'affichait par-dessus le jeu et la fenetre d'accueil.
    #[test]
    fn tsk1182_le_canevas_inscrit_est_cache() {
        let e = crate::LuaEngine::new().unwrap();
        installer(&e.lua).unwrap();
        let (a, b): (bool, bool) = e
            .lua
            .load(
                "local p = CreateFrame('Frame', 'SpokenOptionsPanel', UIParent) p:Show()
                 local s = CreateFrame('Frame', nil, UIParent) s:Show()
                 local c = Settings.RegisterCanvasLayoutCategory(p, 'Spoken') Settings.RegisterAddOnCategory(c)
                 Settings.RegisterCanvasLayoutSubcategory(c, s, 'Quetes')
                 return p:IsShown(), s:IsShown()",
            )
            .eval()
            .unwrap();
        assert_eq!((a, b), (false, false));
    }

    /// TSK-1182 : rejouer `UIParent.xml` (`CreateFrame("Frame", "UIParent")`) garde le meme cadre racine :
    /// les cadres d'addons poses dessus restent ses enfants.
    #[test]
    fn tsk1182_uiparent_n_est_jamais_recree() {
        let e = crate::LuaEngine::new().unwrap();
        let (meme, enfant): (bool, bool) = e
            .lua
            .load(
                "local avant = UIParent
                 local w = CreateFrame('Frame', 'AccueilAddon', UIParent)
                 CreateFrame('Frame', 'UIParent')
                 local trouve = false
                 for _, c in ipairs(UIParent.__children or {}) do if c == w then trouve = true end end
                 return UIParent == avant, trouve and w:GetParent() == UIParent",
            )
            .eval()
            .unwrap();
        assert_eq!((meme, enfant), (true, true));
    }

    /// TSK-1182 : la fenetre d'accueil de Spoken essaie les gabarits modernes sous pcall puis se rabat
    /// sur BackdropTemplate ; accepter ces gabarits a vide la laissait sans fond.
    #[test]
    fn tsk1182_les_gabarits_modernes_echouent_pour_le_repli() {
        let e = crate::LuaEngine::new().unwrap();
        installer(&e.lua).unwrap();
        let (moderne, simple): (bool, bool) = e
            .lua
            .load("return (pcall(CreateFrame, 'Frame', 'F1', UIParent, 'SettingsFrameTemplate')), (pcall(CreateFrame, 'Frame', 'F2', UIParent))")
            .eval()
            .unwrap();
        assert_eq!((moderne, simple), (false, true));
    }

    /// TSK-981 : un addon retail minimal (mixins, reserves, registre, C_Map, C_Spell, C_Container,
    /// C_UnitAuras, Enum) se charge sans erreur ; sans addon retail, `C_Map` n'existe pas.
    #[test]
    fn addon_retail_minimal_et_isolement() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_retail_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        quest3d_plateforme::fs::create_dir_all(dossier.join("Ancien")).unwrap();
        quest3d_plateforme::fs::write(dossier.join("Ancien/Ancien.toc"), "## Interface: 30300\nAncien.lua\n").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Ancien/Ancien.lua"), "ANCIEN_VOIT_C_MAP = (C_Map ~= nil)").unwrap();
        let moteur = crate::LuaEngine::new().unwrap();
        moteur.charger_les_addons_tiers(&dossier, &dossier.join("sv"));
        assert!(!moteur.eval::<bool>("ANCIEN_VOIT_C_MAP").unwrap(), "un addon 3.3.5 ne voit pas l'API recente");
        assert!(!moteur.eval::<bool>("__QUEST3D_API_RECENTE__ == true").unwrap());

        quest3d_plateforme::fs::create_dir_all(dossier.join("Moderne")).unwrap();
        quest3d_plateforme::fs::write(dossier.join("Moderne/Moderne.toc"), "## Interface: 100207\n## Title: Moderne\nModerne.lua\n").unwrap();
        quest3d_plateforme::fs::write(dossier.join("Moderne/Moderne.lua"), r#"
            local ADDON, ns = ...
            local M = CreateFromMixins(CallbackRegistryMixin)
            M:OnLoad()
            M:GenerateCallbackEvents({ "Pret" })
            local recu = 0
            M:RegisterCallback(M.Event.Pret, function(_, v) recu = recu + v end, ns)
            M:TriggerEvent(M.Event.Pret, 5)
            MODERNE_RECU = recu
            local reserve = CreateFramePool("Frame", UIParent, nil, nil, false, "ModerneCadre")
            local a, neuf = reserve:Acquire()
            local b = reserve:Acquire()
            reserve:Release(a)
            local c, neuf2 = reserve:Acquire()
            MODERNE_RESERVE = (neuf == true) and (c == a) and (neuf2 == false) and reserve:GetNumActive() == 2
            MODERNE_CARTE = C_Map.GetBestMapForUnit("player")
            local sort = C_Spell.GetSpellInfo(133)
            MODERNE_SORT = sort == nil or type(sort) == "table"
            MODERNE_SACS = C_Container.GetContainerNumSlots(0)
            MODERNE_AURA = C_UnitAuras.GetAuraDataByIndex("player", 1, "HELPFUL") == nil or true
            MODERNE_ENUM = Enum.PowerType.Mana == 0 and Enum.ItemQuality.Epic == 4
            C_Timer.After(0, function() MODERNE_TIMER = true end)
            local q = C_QuestLog.GetNumQuestLogEntries()
            MODERNE_QUETES = type(q) == "number"
            MODERNE_HEURE = type(C_DateAndTime.GetServerTimeLocal()) == "number"
            MODERNE_OK = true
        "#).unwrap();
        let moteur = crate::LuaEngine::new().unwrap();
        moteur.execute("__Q_ERREURS = {} ; seterrorhandler(function(e) table.insert(__Q_ERREURS, tostring(e)) end)").unwrap();
        let charges = moteur.charger_les_addons_tiers(&dossier, &dossier.join("sv"));
        assert_eq!(charges.len(), 2, "{charges:?}");
        let capturees: Vec<String> = moteur.eval("__Q_ERREURS").unwrap_or_default();
        assert!(capturees.is_empty(), "erreurs au chargement : {capturees:?}");
        for nom in ["MODERNE_OK", "MODERNE_RESERVE", "MODERNE_SORT", "MODERNE_ENUM", "MODERNE_QUETES", "MODERNE_HEURE", "ANCIEN_VOIT_C_MAP"] {
            assert!(moteur.eval::<bool>(nom).unwrap(), "{nom}");
        }
        assert_eq!(moteur.eval::<i64>("MODERNE_RECU").unwrap(), 5);
        assert!(moteur.eval::<i64>("MODERNE_CARTE").is_ok());
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }
}
