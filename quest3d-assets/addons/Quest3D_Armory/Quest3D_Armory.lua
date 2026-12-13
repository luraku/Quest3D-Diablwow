-- TSK-1032 : armurerie plein ecran (maquette validee le 2026-11-04).
-- Une page, en-tete + equipement autour du modele 3D + panneau a 8 onglets.
-- Tout passe par l'API du client avec une unite : le meme code sert pour
-- « player » et pour la cible inspectee. `Quest3DArmory_Snapshot` rend ce qui
-- est affiche, pour le cache local relu depuis la selection de personnage.

local L_EN = {
    TABS = { "Stats", "Talents", "Spells", "Professions", "Reputation", "PvP", "Achievements", "Statistics" },
    MINE = "My character", INSPECTED = "Inspected target", SELECTION = "From character select",
    LEVEL = "Level", ACH_POINTS = "Achievement points", AVG_ILVL = "Average item level",
    ILVL = "ilvl", ENCHANT = "enchanted", GEMS = "gem(s)", EMPTY = "—",
    MODEL_HINT = "drag = rotate", SET_BONUS = "Set bonuses",
    BASE = "Base", SPELL = "Spell", MELEE = "Melee / Ranged", DEFENSE = "Defense", RESIST = "Resistances",
    SPELL_POWER = "Spell power", SPELL_CRIT = "Spell crit", HASTE = "Haste rating", HIT = "Hit rating",
    MANA_REGEN = "Mana regen (out / in combat)", ATTACK_POWER = "Attack power", MELEE_CRIT = "Melee crit",
    RANGED_AP = "Ranged attack power", DODGE = "Dodge", PARRY = "Parry", BLOCK = "Block", RESILIENCE = "Resilience",
    SPEC = "Specialization", ACTIVE = "active", MAJOR = "Major glyphs", MINOR = "Minor glyphs",
    HONOR = "Honor points", ARENA = "Arena points", KILLS = "Honorable kills", TEAM = "Arena team",
    RECENT = "Recent achievements", OPEN_HINT = "Y = open / close · Esc = close",
    ONLY_SELF = "Only available for your own character.",
    NOT_SENT = "Not sent by the server for an inspected player.",
    NO_DATA = "No data yet.", CACHED = "Last session data",
    BUTTON = "Armory",
}
local L_FR = {
    TABS = { "Caract.", "Talents", "Sorts", "Métiers", "Réput.", "JcJ", "Hauts faits", "Stats" },
    MINE = "Mon personnage", INSPECTED = "Cible inspectée", SELECTION = "Depuis la sélection",
    LEVEL = "Niveau", ACH_POINTS = "Hauts faits", AVG_ILVL = "Niveau d'objet moyen",
    ILVL = "niv.", ENCHANT = "enchanté", GEMS = "gemme(s)", EMPTY = "—",
    MODEL_HINT = "glisser = tourner", SET_BONUS = "Bonus d'ensemble",
    BASE = "Base", SPELL = "Sorts", MELEE = "Mêlée / Distance", DEFENSE = "Défense", RESIST = "Résistances",
    SPELL_POWER = "Puissance des sorts", SPELL_CRIT = "Critique des sorts", HASTE = "Score de hâte", HIT = "Score de toucher",
    MANA_REGEN = "Régén. de mana (hors / en combat)", ATTACK_POWER = "Puissance d'attaque", MELEE_CRIT = "Critique en mêlée",
    RANGED_AP = "Puissance d'attaque à distance", DODGE = "Esquive", PARRY = "Parade", BLOCK = "Blocage", RESILIENCE = "Résilience",
    SPEC = "Spécialisation", ACTIVE = "active", MAJOR = "Glyphes majeurs", MINOR = "Glyphes mineurs",
    HONOR = "Points d'honneur", ARENA = "Points d'arène", KILLS = "Victoires honorables", TEAM = "Équipe d'arène",
    RECENT = "Hauts faits récents", OPEN_HINT = "Y = ouvrir / fermer · Échap = fermer",
    ONLY_SELF = "Disponible seulement pour votre personnage.",
    NOT_SENT = "Non transmis par le serveur pour un joueur inspecté.",
    NO_DATA = "Pas encore de données.", CACHED = "Données de la dernière session",
    BUTTON = "Armurerie",
}
local L = (GetLocale and GetLocale() == "frFR") and L_FR or L_EN
Quest3DArmory_L = L

-- Emplacements d'inventaire du client (1 tete ... 19 tabard), dans l'ordre de la maquette.
local GAUCHE = { 1, 2, 3, 15, 5, 4, 19, 9 }
local DROITE = { 10, 6, 7, 8, 11, 12, 13, 14 }
local ARMES = { 16, 17, 18 }
local NOMS_EMPLACEMENTS = {
    [1] = "HEADSLOT", [2] = "NECKSLOT", [3] = "SHOULDERSLOT", [4] = "SHIRTSLOT", [5] = "CHESTSLOT",
    [6] = "WAISTSLOT", [7] = "LEGSSLOT", [8] = "FEETSLOT", [9] = "WRISTSLOT", [10] = "HANDSSLOT",
    [11] = "FINGER0SLOT", [12] = "FINGER1SLOT", [13] = "TRINKET0SLOT", [14] = "TRINKET1SLOT",
    [15] = "BACKSLOT", [16] = "MAINHANDSLOT", [17] = "SECONDARYHANDSLOT", [18] = "RANGEDSLOT", [19] = "TABARDSLOT",
}
local COULEURS_QUALITE = {
    [0] = { 0.62, 0.62, 0.62 }, [1] = { 1, 1, 1 }, [2] = { 0.12, 1, 0 }, [3] = { 0, 0.44, 0.87 },
    [4] = { 0.64, 0.21, 0.93 }, [5] = { 1, 0.5, 0 }, [6] = { 0.9, 0.8, 0.5 }, [7] = { 0.9, 0.8, 0.5 },
}
local OR = { 1, 0.82, 0 }
local GRIS = { 0.55, 0.55, 0.55 }
local LIGNES_PAR_PAGE = 30

-- Appel protege : une fonction absente ou en erreur ne casse pas l'ecran.
local function appel(nom, ...)
    local f = _G[nom]
    if type(f) ~= "function" then return nil end
    local res = { pcall(f, ...) }
    if not res[1] then return nil end
    return select(2, unpack(res))
end

local function texte(parent, taille, couleur, justif)
    local fs = parent:CreateFontString(nil, "OVERLAY", taille == "grand" and "GameFontNormalLarge" or (taille == "petit" and "GameFontHighlightSmall" or "GameFontHighlight"))
    if justif then fs:SetJustifyH(justif) end
    if couleur then fs:SetTextColor(couleur[1], couleur[2], couleur[3]) end
    return fs
end

local function fond(cadre, r, g, b, a)
    local t = cadre:CreateTexture(nil, "BACKGROUND")
    t:SetAllPoints(cadre)
    t:SetTexture(r, g, b, a)
    return t
end

local Armory = { unite = "player", onglet = 1, defilement = {}, cache = nil }
Quest3DArmory = Armory

local f = CreateFrame("Frame", "Quest3DArmoryFrame", UIParent)
f:SetFrameStrata("DIALOG")
f:SetAllPoints(UIParent)
f:EnableMouse(true)
f:Hide()
fond(f, 0.07, 0.06, 0.05, 1)
if UISpecialFrames then table.insert(UISpecialFrames, "Quest3DArmoryFrame") end

-- Coordonnees de la maquette (1920 x 1080) ramenees a la taille de UIParent.
local function echelle()
    local h = (UIParent and UIParent.GetHeight and UIParent:GetHeight()) or 768
    if not h or h <= 0 then h = 768 end
    return h / 1080
end
local S = echelle()
local function P(v) return v * S end
local function place(cadre, x, y, w, h)
    cadre:ClearAllPoints()
    cadre:SetPoint("TOPLEFT", f, "TOPLEFT", P(x), -P(y))
    if w then cadre:SetWidth(P(w)) end
    if h then cadre:SetHeight(P(h)) end
end

-- En-tete -------------------------------------------------------------------
local entete = CreateFrame("Frame", "Quest3DArmoryHeader", f)
place(entete, 10, 10, 1900, 90)
fond(entete, 0.13, 0.12, 0.10, 1)
local nom = texte(entete, "grand", OR, "LEFT"); nom:SetPoint("TOPLEFT", entete, "TOPLEFT", P(20), -P(10))
local sousTitre = texte(entete, nil, nil, "LEFT"); sousTitre:SetPoint("TOPLEFT", entete, "TOPLEFT", P(20), -P(54))
local points = texte(entete, nil, nil, "LEFT"); points:SetPoint("TOPLEFT", entete, "TOPLEFT", P(990), -P(18))
local moyenne = texte(entete, nil, nil, "LEFT"); moyenne:SetPoint("TOPLEFT", entete, "TOPLEFT", P(990), -P(50))
f.nom, f.sousTitre, f.points, f.moyenne = nom, sousTitre, points, moyenne

local sources = {}
for i, libelle in ipairs({ L.MINE, L.INSPECTED, L.SELECTION }) do
    local b = CreateFrame("Button", "Quest3DArmorySource" .. i, entete)
    b:SetPoint("TOPLEFT", entete, "TOPLEFT", P(1290 + (i - 1) * 165), -P(20))
    b:SetWidth(P(155)); b:SetHeight(P(44))
    b.fond = fond(b, 0.2, 0.17, 0.12, 1)
    b.texte = texte(b, "petit", GRIS); b.texte:SetPoint("CENTER", b, "CENTER", 0, 0); b.texte:SetText(libelle)
    b:SetScript("OnClick", function()
        if i == 1 then Quest3DArmory_Show("player")
        elseif i == 2 then if appel("UnitExists", "target") and appel("UnitIsPlayer", "target") then Quest3DArmory_Show("target") end
        else Quest3DArmory_ShowCache() end
    end)
    sources[i] = b
end
local fermer = CreateFrame("Button", "Quest3DArmoryCloseButton", entete)
fermer:SetPoint("TOPRIGHT", entete, "TOPRIGHT", -P(12), -P(20))
fermer:SetWidth(P(40)); fermer:SetHeight(P(40))
fond(fermer, 0.35, 0.08, 0.08, 1)
local x = texte(fermer, "grand"); x:SetPoint("CENTER", fermer, "CENTER", 0, 0); x:SetText("X")
fermer:SetScript("OnClick", function() f:Hide() end)

-- Equipement ------------------------------------------------------------------
local zoneObjets = CreateFrame("Frame", "Quest3DArmoryGear", f)
place(zoneObjets, 10, 110, 1270, 880)
fond(zoneObjets, 0.13, 0.12, 0.10, 1)

local emplacements = {}
local function creer_emplacement(slot, x, y, cote)
    local b = CreateFrame("Button", "Quest3DArmorySlot" .. slot, f)
    place(b, x, y, 56, 56)
    b.slot = slot
    b.fond = fond(b, 0.2, 0.18, 0.16, 1)
    b.icone = b:CreateTexture(nil, "ARTWORK"); b.icone:SetAllPoints(b)
    b.nom = texte(f, nil, nil, cote == "d" and "RIGHT" or "LEFT")
    b.info = texte(f, "petit", GRIS, cote == "d" and "RIGHT" or "LEFT")
    b.detail = texte(f, "petit", { 0, 0.8, 0.47 }, cote == "d" and "RIGHT" or "LEFT")
    if cote == "d" then
        b.nom:SetPoint("TOPRIGHT", b, "TOPLEFT", -P(10), -P(2))
        b.info:SetPoint("TOPRIGHT", b, "TOPLEFT", -P(10), -P(24))
        b.detail:SetPoint("TOPRIGHT", b, "TOPLEFT", -P(10), -P(41))
    elseif cote == "b" then
        b.nom:SetPoint("TOP", b, "BOTTOM", 0, -P(6))
        b.info:SetPoint("TOP", b, "BOTTOM", 0, -P(26))
        b.detail:SetPoint("TOP", b, "BOTTOM", 0, -P(44))
    else
        b.nom:SetPoint("TOPLEFT", b, "TOPRIGHT", P(10), -P(2))
        b.info:SetPoint("TOPLEFT", b, "TOPRIGHT", P(10), -P(24))
        b.detail:SetPoint("TOPLEFT", b, "TOPRIGHT", P(10), -P(41))
    end
    b:SetScript("OnEnter", function(self)
        if not GameTooltip then return end
        GameTooltip:SetOwner(self, "ANCHOR_RIGHT")
        if Armory.cache then
            local o = Armory.cache.objets and Armory.cache.objets[self.slot]
            if o and o.lien then GameTooltip:SetHyperlink(o.lien) else GameTooltip:SetText(_G[NOMS_EMPLACEMENTS[self.slot]] or "") end
        elseif not GameTooltip:SetInventoryItem(Armory.unite, self.slot) then
            GameTooltip:SetText(_G[NOMS_EMPLACEMENTS[self.slot]] or "")
        end
        GameTooltip:Show()
    end)
    b:SetScript("OnLeave", function() if GameTooltip then GameTooltip:Hide() end end)
    emplacements[slot] = b
end
for i, slot in ipairs(GAUCHE) do creer_emplacement(slot, 25, 125 + (i - 1) * 75, "g") end
for i, slot in ipairs(DROITE) do creer_emplacement(slot, 1205, 125 + (i - 1) * 75, "d") end
for i, slot in ipairs(ARMES) do creer_emplacement(slot, 466 + (i - 1) * 160, 745, "b") end

local modele = CreateFrame("PlayerModel", "Quest3DArmoryModel", f)
place(modele, 380, 125, 520, 600)
-- Pas de fond sur le cadre du modele : l'apercu 3D est le sprite du cadre, ses textures le
-- recouvriraient (TSK-1032, rendu du 2026-11-05). Le fond vient de la zone d'equipement.
local aideModele = texte(f, "petit", GRIS); aideModele:SetPoint("TOP", modele, "BOTTOM", 0, -P(2)); aideModele:SetText(L.MODEL_HINT)
modele:EnableMouse(true)
modele:SetScript("OnMouseDown", function(self) self.glisse = GetCursorPosition and GetCursorPosition() end)
modele:SetScript("OnMouseUp", function(self) self.glisse = nil end)
modele:SetScript("OnUpdate", function(self)
    if self.glisse and GetCursorPosition then
        local cx = GetCursorPosition()
        self:SetRotation((self:GetRotation() or 0) + (cx - self.glisse) * 0.01)
        self.glisse = cx
    end
end)

local ensembles = texte(f, nil, OR, "LEFT"); place(ensembles, 40, 870); ensembles:SetText(L.SET_BONUS)
local ensemblesTexte = texte(f, "petit", { 0, 0.8, 0.47 }, "LEFT"); place(ensemblesTexte, 40, 898, 1220)

-- Panneau a onglets -------------------------------------------------------------
local panneau = CreateFrame("Frame", "Quest3DArmoryPanel", f)
place(panneau, 1290, 110, 620, 880)
fond(panneau, 0.13, 0.12, 0.10, 1)
panneau:EnableMouseWheel(true)
panneau:SetScript("OnMouseWheel", function(_, delta)
    local o = Armory.onglet
    Armory.defilement[o] = math.max(0, (Armory.defilement[o] or 0) - delta * 3)
    Quest3DArmory_Refresh()
end)

local onglets = {}
for i, libelle in ipairs(L.TABS) do
    local b = CreateFrame("Button", "Quest3DArmoryTab" .. i, panneau)
    b:SetPoint("TOPLEFT", panneau, "TOPLEFT", P(10 + (i - 1) * 76), -P(8))
    b:SetWidth(P(72)); b:SetHeight(P(36))
    b.fond = fond(b, 0.16, 0.14, 0.12, 1)
    b.texte = texte(b, "petit", GRIS); b.texte:SetPoint("CENTER", b, "CENTER", 0, 0); b.texte:SetText(libelle)
    b:SetScript("OnClick", function() Quest3DArmory_SelectTab(i) end)
    onglets[i] = b
end

-- Lignes « libelle .... valeur » reutilisees par tous les onglets de liste.
local lignes = {}
for i = 1, LIGNES_PAR_PAGE do
    local g = texte(panneau, nil, nil, "LEFT"); g:SetPoint("TOPLEFT", panneau, "TOPLEFT", P(20), -P(60 + (i - 1) * 26))
    local d = texte(panneau, nil, nil, "RIGHT"); d:SetPoint("TOPRIGHT", panneau, "TOPRIGHT", -P(20), -P(60 + (i - 1) * 26))
    lignes[i] = { g = g, d = d }
end

-- Arbres de talents : 3 colonnes de 11 rangs x 4 colonnes d'icones.
local arbres = {}
for t = 1, 3 do
    local a = CreateFrame("Frame", "Quest3DArmoryTree" .. t, panneau)
    a:SetPoint("TOPLEFT", panneau, "TOPLEFT", P(15 + (t - 1) * 200), -P(130))
    a:SetWidth(P(190)); a:SetHeight(P(600))
    fond(a, 0.11, 0.10, 0.09, 1)
    a.titre = texte(a, nil, OR); a.titre:SetPoint("TOP", a, "TOP", 0, -P(6))
    a.icones = {}
    a:Hide()
    arbres[t] = a
end
local function icone_talent(arbre, i)
    local ic = arbre.icones[i]
    if ic then return ic end
    ic = CreateFrame("Button", nil, arbre)
    ic:SetWidth(P(34)); ic:SetHeight(P(34))
    ic.tex = ic:CreateTexture(nil, "ARTWORK"); ic.tex:SetAllPoints(ic)
    ic.rang = texte(ic, "petit", { 0.12, 1, 0 }, "RIGHT"); ic.rang:SetPoint("BOTTOMRIGHT", ic, "BOTTOMRIGHT", P(4), -P(2))
    ic:SetScript("OnEnter", function(self)
        if GameTooltip and self.tab then
            GameTooltip:SetOwner(self, "ANCHOR_RIGHT")
            if GameTooltip.SetTalent then GameTooltip:SetTalent(self.tab, self.index, Armory.unite ~= "player")
            else GameTooltip:SetText(self.nom or "") end
            GameTooltip:Show()
        end
    end)
    ic:SetScript("OnLeave", function() if GameTooltip then GameTooltip:Hide() end end)
    arbre.icones[i] = ic
    return ic
end

local pied = CreateFrame("Frame", "Quest3DArmoryFooter", f)
place(pied, 10, 1000, 1900, 70)
fond(pied, 0.13, 0.12, 0.10, 1)
local recents = texte(pied, nil, nil, "LEFT"); recents:SetPoint("TOPLEFT", pied, "TOPLEFT", P(20), -P(10))
local aide = texte(pied, "petit", GRIS, "LEFT"); aide:SetPoint("TOPLEFT", pied, "TOPLEFT", P(20), -P(40)); aide:SetText(L.OPEN_HINT)
f.recents = recents

-- Lecture des donnees ----------------------------------------------------------
local function id_objet(lien) return lien and tonumber(lien:match("item:(%d+)")) end

local function lire_objet(unite, slot)
    local lien = appel("GetInventoryItemLink", unite, slot)
    if not lien then return nil end
    local o = { lien = lien, icone = appel("GetInventoryItemTexture", unite, slot) }
    local id = id_objet(lien)
    local nomObjet, _, qualite, niveau = appel("GetItemInfo", id or lien)
    o.nom = nomObjet or lien:match("%[(.-)%]") or "?"
    o.qualite = qualite or 1
    o.niveau = niveau
    local champs = { lien:match("item:(%d+):(%-?%d+):(%-?%d+):(%-?%d+):(%-?%d+):(%-?%d+)") }
    o.enchant = tonumber(champs[2] or 0) or 0
    local gemmes = 0
    for g = 3, 6 do if (tonumber(champs[g] or 0) or 0) ~= 0 then gemmes = gemmes + 1 end end
    o.gemmes = gemmes
    return o
end

local function lire_entete(unite)
    local e = {}
    e.nom = appel("UnitPVPName", unite) or appel("UnitName", unite) or "?"
    e.niveau = appel("UnitLevel", unite)
    e.race = appel("UnitRace", unite)
    e.classe = appel("UnitClass", unite)
    e.guilde = appel("GetGuildInfo", unite)
    if unite == "player" then e.points = appel("GetTotalAchievementPoints")
    else e.points = appel("GetComparisonAchievementPoints") end
    return e
end

local function lire_objets(unite)
    local objets = {}
    for slot = 1, 19 do objets[slot] = lire_objet(unite, slot) end
    return objets
end

local function moyenne_niveaux(objets)
    local somme, n = 0, 0
    for slot, o in pairs(objets) do
        if slot ~= 4 and slot ~= 19 and o and o.niveau then somme = somme + o.niveau; n = n + 1 end
    end
    return n > 0 and math.floor(somme / n + 0.5) or nil
end

local function pourcent(v) return v and string.format("%.2f %%", v) or "-" end
local function nombre(v) return v and tostring(math.floor(v + 0.5)) or "-" end

-- Chaque onglet de liste rend { {libelle, valeur, titre?}, ... }.
local function lignes_caracteristiques(unite)
    if unite ~= "player" then return { { L.NOT_SENT } } end
    local r = { { L.BASE, nil, true } }
    for i = 1, 5 do
        local _, effectif = appel("UnitStat", unite, i)
        r[#r + 1] = { _G["SPELL_STAT" .. i .. "_NAME"] or ("Stat " .. i), nombre(effectif) }
    end
    local _, armure = appel("UnitArmor", unite)
    r[#r + 1] = { ARMOR or "Armor", nombre(armure) }
    r[#r + 1] = { L.SPELL, nil, true }
    local puissance, crit = 0, nil
    for ecole = 2, 7 do
        puissance = math.max(puissance, appel("GetSpellBonusDamage", ecole) or 0)
        local c = appel("GetSpellCritChance", ecole)
        if c and (not crit or c > crit) then crit = c end
    end
    r[#r + 1] = { L.SPELL_POWER, nombre(puissance) }
    r[#r + 1] = { L.SPELL_CRIT, pourcent(crit) }
    r[#r + 1] = { L.HIT, nombre(appel("GetCombatRating", 8)) }
    r[#r + 1] = { L.HASTE, nombre(appel("GetCombatRating", 20)) }
    local hors, en = appel("GetManaRegen")
    r[#r + 1] = { L.MANA_REGEN, (hors and en) and string.format("%d / %d", hors * 5, en * 5) or "-" }
    r[#r + 1] = { L.MELEE, nil, true }
    local base, pos, neg = appel("UnitAttackPower", unite)
    r[#r + 1] = { L.ATTACK_POWER, base and nombre(base + (pos or 0) + (neg or 0)) or "-" }
    r[#r + 1] = { L.MELEE_CRIT, pourcent(appel("GetCritChance")) }
    local rb, rp, rn = appel("UnitRangedAttackPower", unite)
    r[#r + 1] = { L.RANGED_AP, rb and nombre(rb + (rp or 0) + (rn or 0)) or "-" }
    r[#r + 1] = { L.DEFENSE, nil, true }
    local def, defMod = appel("UnitDefense", unite)
    r[#r + 1] = { DEFENSE or "Defense", def and nombre(def + (defMod or 0)) or "-" }
    r[#r + 1] = { L.DODGE, pourcent(appel("GetDodgeChance")) }
    r[#r + 1] = { L.PARRY, pourcent(appel("GetParryChance")) }
    r[#r + 1] = { L.BLOCK, pourcent(appel("GetBlockChance")) }
    r[#r + 1] = { L.RESILIENCE, nombre(appel("GetCombatRating", 15)) }
    r[#r + 1] = { L.RESIST, nil, true }
    for ecole = 2, 6 do
        local _, total = appel("UnitResistance", unite, ecole)
        r[#r + 1] = { _G["RESISTANCE" .. ecole .. "_NAME"] or ("Resistance " .. ecole), nombre(total) }
    end
    return r
end

local function lignes_sorts(unite)
    if unite ~= "player" then return { { L.ONLY_SELF } } end
    local r = {}
    for t = 1, (appel("GetNumSpellTabs") or 0) do
        local nomTab, _, debut, nombreSorts = appel("GetSpellTabInfo", t)
        r[#r + 1] = { nomTab or "?", nil, true }
        for i = (debut or 0) + 1, (debut or 0) + (nombreSorts or 0) do
            local s, rang = appel("GetSpellName", i, BOOKTYPE_SPELL or "spell")
            if s then r[#r + 1] = { s, rang or "" } end
        end
    end
    return r
end

local function lignes_metiers(unite)
    if unite ~= "player" then return { { L.ONLY_SELF } } end
    local r = {}
    for i = 1, (appel("GetNumSkillLines") or 0) do
        local n, entete_, _, rang, _, mod, max = appel("GetSkillLineInfo", i)
        if n then
            if entete_ then r[#r + 1] = { n, nil, true }
            else r[#r + 1] = { n, string.format("%d / %d", (rang or 0) + (mod or 0), max or 0) } end
        end
    end
    return r
end

local function lignes_reputations(unite)
    if unite ~= "player" then return { { L.ONLY_SELF } } end
    local r = {}
    for i = 1, (appel("GetNumFactions") or 0) do
        local n, _, niveau, bas, haut, valeur, _, _, estEntete = appel("GetFactionInfo", i)
        if n then
            if estEntete then r[#r + 1] = { n, nil, true }
            else
                local etiquette = _G["FACTION_STANDING_LABEL" .. tostring(niveau)] or tostring(niveau)
                r[#r + 1] = { n, string.format("%s  %d / %d", etiquette, (valeur or 0) - (bas or 0), (haut or 0) - (bas or 0)) }
            end
        end
    end
    return r
end

local function lignes_jcj(unite)
    local r = {}
    if unite == "player" then
        r[#r + 1] = { L.HONOR, nombre(appel("GetHonorCurrency")) }
        r[#r + 1] = { L.ARENA, nombre(appel("GetArenaCurrency")) }
        r[#r + 1] = { L.KILLS, nombre(appel("GetPVPLifetimeStats")) }
    else
        local _, _, _, _, tues = appel("GetInspectHonorData")
        r[#r + 1] = { L.KILLS, nombre(tues) }
        for i = 1, 3 do
            local equipe, taille, cote = appel("GetInspectArenaTeamData", i)
            if equipe then r[#r + 1] = { string.format("%s %dv%d : %s", L.TEAM, taille or 0, taille or 0, equipe), nombre(cote) } end
        end
    end
    return r
end

-- Cible inspectee (TSK-1032 C04) : le client n'a pas de « derniers hauts faits » pour un autre
-- joueur ; on parcourt le catalogue et on garde les cinq plus recents de la comparaison
-- (`SetAchievementComparisonUnit` -> `INSPECT_ACHIEVEMENT_READY`).
local function hauts_faits_recents_compares()
    local acquis = {}
    local categories = appel("GetCategoryList")
    if type(categories) ~= "table" then categories = { categories } end
    -- Une categorie ne liste d'une chaine (Level 10, 20...) que l'etape du joueur lui-meme :
    -- on remonte puis redescend chaque chaine pour voir celles de la cible.
    local vus = {}
    local function examiner(id)
        if not id or vus[id] then return end
        vus[id] = true
        local _, n, pts = appel("GetAchievementInfo", id)
        local fait, mois, jour, annee = appel("GetAchievementComparisonInfo", id)
        if n and fait then
            acquis[#acquis + 1] = { n, string.format("%02d/%02d", jour or 0, mois or 0), pts, ((annee or 0) * 12 + (mois or 0)) * 31 + (jour or 0) }
        end
    end
    for _, c in ipairs(categories) do
        for i = 1, (appel("GetCategoryNumAchievements", c) or 0) do
            local id = appel("GetAchievementInfo", c, i)
            local premier, garde = id, 0
            while premier and garde < 50 do
                local p = appel("GetPreviousAchievement", premier)
                if not p then break end
                premier, garde = p, garde + 1
            end
            local cur = premier
            garde = 0
            while cur and garde < 50 do
                examiner(cur)
                cur, garde = appel("GetNextAchievement", cur), garde + 1
            end
        end
    end
    table.sort(acquis, function(x, y) return x[4] > y[4] end)
    local r = {}
    for i = 1, math.min(5, #acquis) do r[i] = acquis[i] end
    return r
end

local function hauts_faits_recents(unite)
    if unite ~= "player" then return hauts_faits_recents_compares() end
    local r = {}
    local ids = { appel("GetLatestCompletedAchievements") }
    for _, id in ipairs(ids) do
        local _, n, pts, _, mois, jour = appel("GetAchievementInfo", id)
        if n then r[#r + 1] = { n, (jour and mois) and string.format("%02d/%02d", jour, mois) or "", pts } end
    end
    return r
end

local function lignes_hauts_faits(unite)
    local points = unite == "player" and appel("GetTotalAchievementPoints") or appel("GetComparisonAchievementPoints")
    local r = { { L.ACH_POINTS, nombre(points) }, { L.RECENT, nil, true } }
    for _, h in ipairs(hauts_faits_recents(unite)) do r[#r + 1] = { h[1], h[2] } end
    return r
end

local function lignes_statistiques(unite)
    if unite ~= "player" then return { { L.ONLY_SELF } } end
    local r = {}
    -- Le client rend une table d'identifiants (pas une liste de valeurs).
    local categories = appel("GetStatisticsCategoryList")
    if type(categories) ~= "table" then categories = { categories } end
    for _, c in ipairs(categories) do
        local nomCat = appel("GetCategoryInfo", c)
        r[#r + 1] = { nomCat or tostring(c), nil, true }
        for i = 1, (appel("GetCategoryNumAchievements", c) or 0) do
            local id, n = appel("GetAchievementInfo", c, i)
            if id and n then r[#r + 1] = { n, tostring(appel("GetStatistic", id) or "-") } end
        end
    end
    if #r == 0 then r[1] = { L.NO_DATA } end
    return r
end

local function lire_talents(unite)
    local inspect = unite ~= "player"
    local groupe = appel("GetActiveTalentGroup", inspect) or 1
    local t = { groupe = groupe, nbGroupes = appel("GetNumTalentGroups", inspect) or 1, arbres = {}, glyphes = { {}, {} } }
    for g = 1, t.nbGroupes do
        t.arbres[g] = {}
        for a = 1, (appel("GetNumTalentTabs", inspect) or 0) do
            local n, _, pts = appel("GetTalentTabInfo", a, inspect, false, g)
            local arbre = { nom = n or "?", points = pts or 0, talents = {} }
            for i = 1, (appel("GetNumTalents", a, inspect) or 0) do
                local tn, icone, rangee, colonne, rang, rangMax = appel("GetTalentInfo", a, i, inspect, false, g)
                if tn then arbre.talents[#arbre.talents + 1] = { nom = tn, icone = icone, rangee = rangee, colonne = colonne, rang = rang or 0, max = rangMax or 0, index = i } end
            end
            t.arbres[g][a] = arbre
        end
    end
    if not inspect then
        for socket = 1, 6 do
            local actif, type_, sort = appel("GetGlyphSocketInfo", socket, groupe)
            if actif and sort then
                local n = appel("GetSpellInfo", sort)
                local liste = t.glyphes[type_ == 1 and 1 or 2]
                liste[#liste + 1] = n or tostring(sort)
            end
        end
    end
    return t
end

local LISTES = { lignes_caracteristiques, nil, lignes_sorts, lignes_metiers, lignes_reputations, lignes_jcj, lignes_hauts_faits, lignes_statistiques }

-- Instantane complet de ce que l'ecran montre : sert au cache de la selection.
function Quest3DArmory_Snapshot(unite)
    unite = unite or "player"
    local s = { entete = lire_entete(unite), objets = lire_objets(unite), talents = lire_talents(unite), listes = {}, recents = hauts_faits_recents(unite) }
    s.moyenne = moyenne_niveaux(s.objets)
    for i, fn in pairs(LISTES) do s.listes[i] = fn(unite) end
    return s
end

-- Affichage ---------------------------------------------------------------------
local function afficher_entete(e, moy)
    nom:SetText(e.nom or "?")
    local morceaux = { string.format("%s %s", L.LEVEL, tostring(e.niveau or "?")) }
    if e.race then morceaux[#morceaux + 1] = e.race end
    if e.classe then morceaux[#morceaux + 1] = e.classe end
    if e.guilde then morceaux[#morceaux + 1] = "<" .. e.guilde .. ">" end
    sousTitre:SetText(table.concat(morceaux, " · "))
    points:SetText(string.format("%s : %s", L.ACH_POINTS, e.points and tostring(e.points) or "-"))
    moyenne:SetText(string.format("%s : %s", L.AVG_ILVL, moy and tostring(moy) or "-"))
end

local function afficher_objets(objets)
    for slot, b in pairs(emplacements) do
        local o = objets[slot]
        if o then
            local c = COULEURS_QUALITE[o.qualite] or COULEURS_QUALITE[1]
            b.icone:SetTexture(o.icone)
            b.nom:SetText(o.nom); b.nom:SetTextColor(c[1], c[2], c[3])
            b.info:SetText(string.format("%s%s", _G[NOMS_EMPLACEMENTS[slot]] or "", o.niveau and (" · " .. L.ILVL .. " " .. o.niveau) or ""))
            local d = {}
            if o.gemmes > 0 then d[#d + 1] = o.gemmes .. " " .. L.GEMS end
            if o.enchant ~= 0 then d[#d + 1] = L.ENCHANT end
            b.detail:SetText(table.concat(d, " · "))
        else
            b.icone:SetTexture(nil)
            b.nom:SetText(L.EMPTY); b.nom:SetTextColor(1, 1, 1)
            b.info:SetText(_G[NOMS_EMPLACEMENTS[slot]] or "")
            b.detail:SetText("")
        end
    end
end

local function afficher_liste(liste)
    local debut = Armory.defilement[Armory.onglet] or 0
    if debut > math.max(0, #liste - LIGNES_PAR_PAGE) then debut = math.max(0, #liste - LIGNES_PAR_PAGE); Armory.defilement[Armory.onglet] = debut end
    for i, l in ipairs(lignes) do
        local e = liste[debut + i]
        if e then
            l.g:SetText(e[1] or ""); l.d:SetText(e[2] or "")
            if e[3] then l.g:SetTextColor(OR[1], OR[2], OR[3]) else l.g:SetTextColor(0.86, 0.86, 0.86) end
            l.g:Show(); l.d:Show()
        else
            l.g:Hide(); l.d:Hide()
        end
    end
end

local function afficher_talents(t)
    local arbresActifs = t.arbres[t.groupe] or {}
    local resume = {}
    for g = 1, t.nbGroupes do
        local pts = {}
        local principal, max = "?", -1
        for a, arbre in ipairs(t.arbres[g] or {}) do
            pts[#pts + 1] = tostring(arbre.points)
            if arbre.points > max then max = arbre.points; principal = arbre.nom end
        end
        resume[#resume + 1] = string.format("%s %d%s : %s  %s", L.SPEC, g, g == t.groupe and (" (" .. L.ACTIVE .. ")") or "", principal, table.concat(pts, " / "))
    end
    lignes[1].g:SetText(resume[1] or ""); lignes[1].g:SetTextColor(OR[1], OR[2], OR[3]); lignes[1].g:Show(); lignes[1].d:SetText(""); lignes[1].d:Show()
    lignes[2].g:SetText(resume[2] or ""); lignes[2].g:SetTextColor(0.55, 0.55, 0.55); lignes[2].g:Show(); lignes[2].d:SetText(""); lignes[2].d:Show()
    for i = 3, LIGNES_PAR_PAGE do lignes[i].g:Hide(); lignes[i].d:Hide() end
    for a = 1, 3 do
        local cadre, arbre = arbres[a], arbresActifs[a]
        cadre:Show()
        cadre.titre:SetText(arbre and string.format("%s  %d", arbre.nom, arbre.points) or "")
        for _, ic in pairs(cadre.icones) do ic:Hide() end
        for i, tal in ipairs(arbre and arbre.talents or {}) do
            local ic = icone_talent(cadre, i)
            ic:ClearAllPoints()
            ic:SetPoint("TOPLEFT", cadre, "TOPLEFT", P(14 + ((tal.colonne or 1) - 1) * 42), -P(34 + ((tal.rangee or 1) - 1) * 52))
            ic.tex:SetTexture(tal.icone)
            if tal.rang > 0 then ic.tex:SetVertexColor(1, 1, 1) else ic.tex:SetVertexColor(0.35, 0.35, 0.35) end
            ic.rang:SetText(tal.rang > 0 and string.format("%d/%d", tal.rang, tal.max) or "")
            ic.tab, ic.index, ic.nom = a, tal.index, tal.nom
            ic:Show()
        end
    end
    local maj = #t.glyphes[1] > 0 and table.concat(t.glyphes[1], " · ") or "-"
    local min = #t.glyphes[2] > 0 and table.concat(t.glyphes[2], " · ") or "-"
    lignes[LIGNES_PAR_PAGE - 1].g:SetText(L.MAJOR .. " : " .. maj); lignes[LIGNES_PAR_PAGE - 1].g:SetTextColor(0.86, 0.86, 0.86); lignes[LIGNES_PAR_PAGE - 1].g:Show()
    lignes[LIGNES_PAR_PAGE].g:SetText(L.MINOR .. " : " .. min); lignes[LIGNES_PAR_PAGE].g:SetTextColor(0.86, 0.86, 0.86); lignes[LIGNES_PAR_PAGE].g:Show()
end

local function afficher_onglets()
    for i, b in ipairs(onglets) do
        if i == Armory.onglet then b.fond:SetTexture(0.24, 0.2, 0.12, 1); b.texte:SetTextColor(OR[1], OR[2], OR[3])
        else b.fond:SetTexture(0.16, 0.14, 0.12, 1); b.texte:SetTextColor(GRIS[1], GRIS[2], GRIS[3]) end
    end
    local actif = Armory.cache and 3 or (Armory.unite == "player" and 1 or 2)
    for i, b in ipairs(sources) do
        if i == actif then b.fond:SetTexture(0.24, 0.2, 0.12, 1); b.texte:SetTextColor(OR[1], OR[2], OR[3])
        else b.fond:SetTexture(0.2, 0.17, 0.12, 1); b.texte:SetTextColor(GRIS[1], GRIS[2], GRIS[3]) end
    end
end

function Quest3DArmory_Refresh()
    -- Lu par l'hote dans la signature de la famille : un changement d'onglet qui ne montre ni ne
    -- cache rien (trois onglets d'une ligne pour une cible inspectee) doit quand meme se redessiner.
    Armory.version = (Armory.version or 0) + 1
    local s = Armory.cache or Quest3DArmory_Snapshot(Armory.unite)
    Armory.affiche = s
    afficher_entete(s.entete or {}, s.moyenne)
    afficher_objets(s.objets or {})
    afficher_onglets()
    for a = 1, 3 do arbres[a]:Hide() end
    if Armory.onglet == 2 then afficher_talents(s.talents or { groupe = 1, nbGroupes = 1, arbres = {}, glyphes = { {}, {} } })
    else afficher_liste((s.listes or {})[Armory.onglet] or {}) end
    local r = {}
    for _, h in ipairs(s.recents or {}) do r[#r + 1] = string.format("%s (%s)", h[1], h[2]) end
    recents:SetText(L.RECENT .. " : " .. (#r > 0 and table.concat(r, " · ") or "-"))
    ensemblesTexte:SetText(Armory.cache and L.CACHED or "")
    modele:SetUnit(Armory.cache and "player" or Armory.unite)
end

function Quest3DArmory_SelectTab(i)
    if i < 1 or i > #onglets then return end
    Armory.onglet = i
    Quest3DArmory_Refresh()
end

function Quest3DArmory_Show(unite)
    Armory.unite = unite or "player"
    Armory.cache = nil
    if Armory.unite ~= "player" then
        if appel("CanInspect", Armory.unite) then appel("NotifyInspect", Armory.unite) end
        appel("SetAchievementComparisonUnit", Armory.unite)
    end
    f:Show()
    Quest3DArmory_Refresh()
end

-- Vue depuis la selection : l'instantane de la derniere session, depose par l'hote
-- dans `Quest3DArmory_CacheData` (table au format de `Quest3DArmory_Snapshot`).
function Quest3DArmory_ShowCache(donnees)
    donnees = donnees or Quest3DArmory_CacheData
    if not donnees then return false end
    Armory.cache = donnees
    f:Show()
    Quest3DArmory_Refresh()
    return true
end

function Quest3DArmory_Toggle(unite)
    if f:IsShown() then f:Hide() else Quest3DArmory_Show(unite) end
end

-- Boutons d'acces (TSK-1032 C07) : sur la fiche du personnage et sur la fenetre d'inspection.
-- Ces cadres appartiennent a d'autres familles, chargees avant ou apres celle-ci : on les cree
-- des que le cadre parent existe (au chargement, sinon au premier evenement qui passe).
local function bouton_d_acces(nom, parent, unite)
    if _G[nom] or not parent then return end
    local b = CreateFrame("Button", nom, parent, "UIPanelButtonTemplate")
    b:SetWidth(80); b:SetHeight(20)
    b:SetPoint("TOPRIGHT", parent, "TOPRIGHT", -44, -46)
    b:SetText(L.BUTTON)
    b:SetScript("OnClick", function() Quest3DArmory_Toggle(unite) end)
end
function Quest3DArmory_CreateButtons()
    bouton_d_acces("Quest3DArmoryPaperDollButton", PaperDollFrame, "player")
    bouton_d_acces("Quest3DArmoryInspectButton", InspectPaperDollFrame, "target")
end

-- Ecran de selection (TSK-1032 C05) : l'hote depose l'instantane de chaque personnage dans
-- `Quest3DArmory_Caches[nom]` ; le bouton montre celui du personnage choisi, ou « pas encore
-- de donnees » s'il n'a jamais ete joue depuis l'armurerie.
function Quest3DArmory_ShowSelected()
    local index = CharacterSelect and CharacterSelect.selectedIndex or 0
    local nom = (index and index > 0 and GetCharacterInfo) and GetCharacterInfo(index) or nil
    local donnees = nom and Quest3DArmory_Caches and Quest3DArmory_Caches[nom]
    if not donnees then
        donnees = { entete = { nom = nom or "?" }, objets = {}, listes = { [1] = { { L.NO_DATA } } } }
    end
    return Quest3DArmory_ShowCache(donnees)
end
if CharacterSelectDeleteButton and not Quest3DArmoryCharSelectButton then
    local b = CreateFrame("Button", "Quest3DArmoryCharSelectButton", CharacterSelectDeleteButton:GetParent(), "GlueButtonSmallTemplate")
    b:SetWidth(165); b:SetHeight(35)
    b:SetPoint("RIGHT", CharacterSelectDeleteButton, "LEFT", 0, 0)
    b:SetText(L.BUTTON)
    b:SetScript("OnClick", function() Quest3DArmory_ShowSelected() end)
end
Quest3DArmory_CreateButtons()

f:RegisterEvent("PLAYER_ENTERING_WORLD")
f:RegisterEvent("PLAYER_EQUIPMENT_CHANGED")
f:RegisterEvent("UNIT_INVENTORY_CHANGED")
f:RegisterEvent("INSPECT_TALENT_READY")
f:RegisterEvent("INSPECT_ACHIEVEMENT_READY")
f:RegisterEvent("CHARACTER_POINTS_CHANGED")
f:RegisterEvent("PLAYER_TALENT_UPDATE")
f:SetScript("OnEvent", function(self)
    Quest3DArmory_CreateButtons()
    if self:IsShown() and not Armory.cache then Quest3DArmory_Refresh() end
end)
