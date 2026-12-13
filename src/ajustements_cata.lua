-- Ajustements de l'API C pour l'interface 4.4 (ecran de jeu), releves au tour de l'interface du 2026-11-24 (TSK-783).

-- La recherche de groupe (`PVEFrame_ToggleFrame`, touche I) s'arretait tout de suite : le bouchon de
-- `C_LFGInfo.CanPlayerUseGroupFinder` ne rendait pas vrai. La recherche est servie (TSK-783, C05).
C_LFGInfo = C_LFGInfo or {}
C_LFGInfo.CanPlayerUseGroupFinder = function() return true, nil end
-- TSK-1348 : volet de gauche du `PVEFrame` (`GroupFinderFrame_EvaluateButtonVisibility`) : les bouchons rendaient faux,
-- les trois boutons etaient caches et le cadre ouvrait les groupes predefinis (`LFGListPVEStub`, « Chargement… »).
-- Recherche de donjons servie (niveau 15, comme le client) ; recherche de raid et groupes predefinis caches : le
-- serveur ne les sert pas (`C_LFGList` absent).
C_LFGInfo.IsLFDEnabled = function() return true end
C_LFGInfo.CanPlayerUseLFD = function()
	if (UnitLevel("player") or 0) < 15 then return false, LFG_DUNGEON_FINDER_LEVEL_REQUIREMENT or "" end
	return true, nil
end
C_LFGInfo.IsLFREnabled = function() return false end
C_LFGInfo.CanPlayerUseLFR = function() return false, "" end
C_LFGInfo.CanPlayerUsePremadeGroup = function() return false, "" end
C_LFGList = C_LFGList or {}
C_LFGList.IsPremadeGroupFinderEnabled = function() return false end
-- TSK-1348 : roles que la classe peut tenir (`LFG_UpdateAvailableRoles`) : le bouchon rendait faux, le bouton DPS du
-- guerrier etait desactive. Ceux de l'hote (par classe).
-- TSK-1348 : rencontres d'un donjon (`LFGRewardsFrame_UpdateFrame` compare `numCompleted`) : le bouchon rendait nil, d'ou
-- une erreur Lua a chaque mise a jour de la file. Sans donnees du serveur : aucune rencontre faite.
do
	local hote = GetLFGDungeonNumEncounters
	GetLFGDungeonNumEncounters = function(id)
		local total, faites = nil, nil
		if hote then total, faites = hote(id) end
		return tonumber(total) or 0, tonumber(faites) or 0
	end
end
-- TSK-1348 : icones « portrait » (boutons de la recherche de groupe, portraits de cadres 4.4) : l'hote n'en faisait rien.
-- shortcut: pas de masque circulaire, l'icone est posee telle quelle.
SetPortraitToTexture = function(texture, chemin)
	if type(texture) == "string" then texture = _G[texture] end
	if texture and texture.SetTexture and chemin then
		texture:SetTexture(chemin)
		-- TSK-1358 : le rendu dessine cette texture dans un disque tant qu'elle reste celle-ci.
		rawset(texture, "__portrait", rawget(texture, "texturePath") or rawget(texture, "texture"))
	end
end
C_LFGList.GetAvailableRoles = function()
	if GetAvailableRoles then return GetAvailableRoles() end
	return true, true, true
end
-- TSK-1348 : les donjons aleatoires arrivent apres l'ouverture du cadre (le client les a des la connexion) : le menu
-- « Type » genere a l'ouverture n'avait que « Donjons specifiques » et restait sans texte. Il est regenere a leur arrivee.
do
	local f = CreateFrame("Frame")
	f:RegisterEvent("LFG_UPDATE_RANDOM_INFO")
	-- Apres le gestionnaire du cadre (`LFDQueueFrame_Update`, qui choisit le type) : a la trame suivante.
	local function regenerer()
		local d = LFDQueueFrame and LFDQueueFrame.TypeDropdown
		if d and d.GenerateMenu and LFDQueueFrame:IsShown() then pcall(d.GenerateMenu, d) end
	end
	f:SetScript("OnEvent", function()
		if C_Timer and C_Timer.After then C_Timer.After(0, regenerer) else regenerer() end
	end)
end

-- `UnitClass` rend le nom de classe des tables du client (anglais : « Warrior de niveau 20 » sur la fiche). Le client
-- rend le nom traduit, au genre de l'unite : on prend celui des chaines de l'interface quand elles l'ont.
do
	local origine = UnitClass
	if origine then
		UnitClass = function(unite, ...)
			local nom, fichier, id = origine(unite, ...)
			if fichier then
				local t = (UnitSex and UnitSex(unite) == 3) and LOCALIZED_CLASS_NAMES_FEMALE or LOCALIZED_CLASS_NAMES_MALE
				if type(t) == "table" and t[fichier] then nom = t[fichier] end
			end
			return nom, fichier, id
		end
	end
end

-- La touche I passe par l'hote (`lua_lfd_toggle_system`), qui appelle `ToggleLFDParentFrame` : en 4.4 cette fonction
-- n'existe pas dans l'interface, c'etait celle de compatibilite WotLK, qui basculait `LFDParentFrame` a l'interieur
-- d'un `PVEFrame` reste cache. En 4.4, la recherche de groupe s'ouvre par `PVEFrame_ToggleFrame`.
ToggleLFDParentFrame = function()
	if PVEFrame_ToggleFrame then PVEFrame_ToggleFrame() end
end

-- Dialogues avec les PNJ : le cadre 4.4 (`GossipFrame`) lit `C_GossipInfo`, que rien ne servait. Le dialogue du
-- commissaire-priseur s'ouvrait vide (ni texte ni option), comme tout dialogue (vendeurs, quetes, vol, banque).
-- Les donnees sont celles de l'API de dialogue deja servie (`GetGossipText`, `GetGossipOptions`...). Les identifiants
-- d'option et de quete sont leur rang dans le menu (le serveur designe aussi l'option par son rang).
do
	local ICONES = { gossip = "Gossip", vendor = "Vendor", taxi = "Taxi", trainer = "Trainer", healer = "Healer",
		binder = "Binder", banker = "Banker", petition = "Petition", tabard = "Tabard", battlemaster = "Battlemaster" }
	local function paires(pas, ...)
		local t, n = {}, select("#", ...)
		for i = 1, n, pas do t[#t + 1] = { select(i, ...) } end
		return t
	end
	-- Fonctions de l'hote prises avant le chargement de l'interface : les fonctions depreciees du 4.4
	-- (`SelectGossipOption`...) sont redefinies sur `C_GossipInfo`, d'ou une recursion sans fin.
	local texte, options, proposees, en_cours = GetGossipText, GetGossipOptions, GetGossipAvailableQuests, GetGossipActiveQuests
	local n_proposees, n_en_cours = GetNumGossipAvailableQuests, GetNumGossipActiveQuests
	local choisir, choisir_proposee, choisir_en_cours, fermer, forcer = SelectGossipOption, SelectGossipAvailableQuest, SelectGossipActiveQuest, CloseGossip, ForceGossip
	C_GossipInfo = C_GossipInfo or {}
	local G = C_GossipInfo
	G.GetText = function() return texte and texte() or "" end
	G.GetOptions = function()
		local v = {}
		for i, o in ipairs(paires(2, options())) do
			v[i] = { gossipOptionID = i, name = o[1], icon = "Interface\\GossipFrame\\" .. (ICONES[o[2] or ""] or "Gossip") .. "GossipIcon",
				status = 0, flags = 0, selectOptionWhenOnlyOption = false, orderIndex = i, rewards = {} }
		end
		return v
	end
	local function quetes(liste, proposees)
		local v = {}
		for i, q in ipairs(liste) do
			v[i] = { title = q[1], questLevel = q[2], isTrivial = q[3] and true or false, frequency = 0,
				repeatable = proposees and q[5] or false, isComplete = (not proposees) and q[4] or false,
				isLegendary = false, isIgnored = false, questID = i, isImportant = false, isMeta = false }
		end
		return v
	end
	G.GetAvailableQuests = function() return quetes(paires(5, proposees()), true) end
	G.GetActiveQuests = function() return quetes(paires(4, en_cours()), false) end
	G.GetNumAvailableQuests = function() return n_proposees() end
	G.GetNumActiveQuests = function() return n_en_cours() end
	G.SelectOption = function(id) choisir(id) end
	G.SelectOptionByIndex = function(i) choisir(i) end
	G.SelectAvailableQuest = function(id) choisir_proposee(id) end
	G.SelectActiveQuest = function(id) choisir_en_cours(id) end
	G.CloseGossip = function() fermer() end
	G.ForceGossip = function() return forcer and forcer() or false end
	G.GetFriendshipReputation = function() return nil end
	G.GetCustomGossipDescriptionString = function() return nil end
	G.GetCompletedOptionDescriptionString = function() return nil end
end

-- Hotel des ventes : `AuctionFrame_LoadUI` charge l'interface classique (`Blizzard_AuctionUI`, API `QueryAuctionItems`...)
-- si `IsUsingLegacyAuctionClient()` est vrai, la moderne (`Blizzard_AuctionHouseUI`, `C_AuctionHouse`) sinon. L'hote sert
-- l'API classique (TSK-1250) : le serveur ouvrait l'hotel (`MSG_AUCTION_HELLO`), mais aucun cadre n'apparaissait.
IsUsingLegacyAuctionClient = function() return true end

-- TSK-1349 : API d'objets 4.4 de l'interface classique de l'hotel des ventes. Les categories (`Blizzard_AuctionData`)
-- nomment chaque entree par `GetItemClassInfo`, `C_Item.GetItemSubClassInfo` et `C_Item.GetItemInventorySlotInfo` et
-- exigent un nom non vide : ces fonctions manquaient (seule « Armes » apparaissait, la suite tombait sur un `assert`).
-- Noms lus dans les DB2 du client (`ItemClass`, `ItemSubClass`), poses par `mode_cata::monter_l_interface`.
do
	local classes = __classes_d_objets or {}
	local sous = __sous_classes_d_objets or {}
	local function nom_de_classe(id) return classes[id] end
	local function nom_de_sous_classe(classe, id)
		local t = sous[classe]
		local nom = t and t[id]
		-- `isArmorType` : tissu, cuir, mailles, plaques.
		return nom, classe == 4 and id ~= nil and id >= 1 and id <= 4
	end
	-- `Enum.InventoryType` -> jeton `INVTYPE_*` des chaines globales.
	local JETONS = { [0] = "INVTYPE_NON_EQUIP", "INVTYPE_HEAD", "INVTYPE_NECK", "INVTYPE_SHOULDER", "INVTYPE_BODY", "INVTYPE_CHEST",
		"INVTYPE_WAIST", "INVTYPE_LEGS", "INVTYPE_FEET", "INVTYPE_WRIST", "INVTYPE_HAND", "INVTYPE_FINGER", "INVTYPE_TRINKET",
		"INVTYPE_WEAPON", "INVTYPE_SHIELD", "INVTYPE_RANGED", "INVTYPE_CLOAK", "INVTYPE_2HWEAPON", "INVTYPE_BAG", "INVTYPE_TABARD",
		"INVTYPE_ROBE", "INVTYPE_WEAPONMAINHAND", "INVTYPE_WEAPONOFFHAND", "INVTYPE_HOLDABLE", "INVTYPE_AMMO", "INVTYPE_THROWN",
		"INVTYPE_RANGEDRIGHT", "INVTYPE_QUIVER", "INVTYPE_RELIC" }
	local function nom_d_emplacement(t)
		local jeton = JETONS[t]
		return jeton and _G[jeton] or jeton
	end
	C_Item = C_Item or {}
	GetItemClassInfo = nom_de_classe
	C_Item.GetItemClassInfo = nom_de_classe
	GetItemSubClassInfo = nom_de_sous_classe
	C_Item.GetItemSubClassInfo = nom_de_sous_classe
	C_Item.GetItemInventorySlotInfo = nom_d_emplacement
	-- 4.4 : identifiants des sous-classes d'une classe (3.3.5 : leurs noms, par indice).
	GetAuctionItemSubClasses = function(classe)
		local ids = {}
		for id, nom in pairs(sous[classe] or {}) do
			if nom ~= "" and not nom:upper():find("OBSOL") then ids[#ids + 1] = id end
		end
		table.sort(ids)
		return (unpack or table.unpack)(ids)
	end

	-- 4.4 : `QueryAuctionItems(texte, min, max, page, utilisable, qualite, tout, exact, filtres)` ; l'hote attend l'ordre
	-- 3.3.5 (`texte, min, max, emplacement, classe, sous-classe, page, utilisable, qualite, tout`).
	-- TSK-1352 : les filtres de categorie (`filterData` : {classID, subClassID, inventoryType}) partent bruts a la session
	-- (`CMSG_AUCTION_BROWSE_QUERY`), pas par les indices 3.3.5 de l'hote.
	local requete_hote = QueryAuctionItems
	if requete_hote then
		QueryAuctionItems = function(texte, min, max, page, utilisable, qualite, tout, exact, filtres)
			local r = requete_hote(texte, tonumber(min), tonumber(max), nil, nil, nil, page, utilisable and true or false, qualite or -1, tout and true or false)
			if type(filtres) == "table" and __filtres_de_l_hotel_cata then
				local v = {}
				for _, f in ipairs(filtres) do
					if f.classID then
						local masque = f.inventoryType and (2 ^ f.inventoryType) or 0
						v[#v + 1] = { f.classID, f.subClassID or -1, masque }
					end
				end
				__filtres_de_l_hotel_cata(v)
			end
			return r
		end
	end

	-- TSK-1355 : `GetAuctionItemInfo` 4.4 (18 valeurs) : `levelColHeader` apres le niveau, `bidderFullName` apres
	-- l'encherisseur, `ownerFullName` apres le vendeur ; l'ordre 3.3.5 de l'hote decalait tout (lignes de recherche
	-- cachees faute de `hasAllInfo`, erreur de l'onglet Ventes sur `bidAmount`).
	local info_hote = GetAuctionItemInfo
	if info_hote then
		GetAuctionItemInfo = function(liste, index)
			local nom, icone, nombre, qualite, utilisable, niveau, mise_min, increment, achat, mise, encherisseur, vendeur, statut, objet, complet = info_hote(liste, index)
			if nom == nil and icone == nil then return nil end
			return nom, icone, nombre, qualite, utilisable, niveau, "REQ_LEVEL_ABBR", mise_min, increment, achat, mise,
				encherisseur, encherisseur, vendeur, vendeur, statut, objet, complet
		end
	end

	-- Caution 4.4 `GetAuctionDeposit(duree, mise, rachat, pile, nb_piles)` : sans objet a vendre, 0 (l'onglet Ventes
	-- passait nil a `MoneyFrame_Update` a son chargement).
	local caution_hote = CalculateAuctionDeposit
	GetAuctionDeposit = function(duree, _, _, pile, piles)
		local n = (tonumber(pile) or 0) * math.max(tonumber(piles) or 1, 1)
		local v = caution_hote and caution_hote(duree, n > 0 and n or nil)
		return tonumber(v) or 0
	end
end

-- TSK-1347 : talents 4.4 (`Blizzard_TalentUI/Cata`, `Blizzard_FrameXML/Cata/TalentFrameBase.lua`). L'hote sert l'API
-- 3.3.5a ; la 4.4 change l'ordre des retours (`GetTalentTabInfo` commence par l'identifiant et finit par `isUnlocked`,
-- `GetTalentInfo` met `isExceptional` apres les rangs d'apercu) et ajoute l'arbre principal (31 points dans lui avant
-- les deux autres), ses roles, sa maitrise et ses sorts (`__arbres_de_talents`, lus dans les DB2 du client).
do
	local onglet_hote, talent_hote, apprendre_hote = GetTalentTabInfo, GetTalentInfo, LearnPreviewTalents
	local reinit_hote = ResetGroupPreviewTalentPoints
	local arbres = __arbres_de_talents or {}
	local POINTS_POUR_DEBLOQUER = 31
	local apercu_principal = {}

	local function genre(texte)
		if type(texte) ~= "string" then return "" end
		local feminin = UnitSex and UnitSex("player") == 3
		return (texte:gsub("%$[gG]([^:;]*):([^;]*);", function(m, f) return feminin and f or m end))
	end
	local function infos(onglet, familier)
		local id = __id_d_onglet_de_talents and __id_d_onglet_de_talents(onglet, familier)
		return id, id and arbres[id] or {}
	end

	GetPrimaryTalentTree = function(inspect, familier, groupe)
		if inspect or familier then return nil end
		return __arbre_principal and __arbre_principal(groupe)
	end
	GetPreviewPrimaryTalentTree = function(inspect, familier, groupe)
		if inspect or familier then return nil end
		return apercu_principal[groupe or GetActiveTalentGroup()]
	end
	SetPreviewPrimaryTalentTree = function(arbre, groupe)
		apercu_principal[groupe or GetActiveTalentGroup()] = arbre
	end
	ResetGroupPreviewTalentPoints = function(familier, groupe)
		if not familier then apercu_principal[groupe or GetActiveTalentGroup()] = nil end
		if reinit_hote then return reinit_hote(familier, groupe) end
	end

	GetTalentTabInfo = function(onglet, inspect, familier, groupe)
		local nom, icone, points, fond, apercu = onglet_hote(onglet, inspect, familier, groupe)
		if not nom then return nil end
		local id, a = infos(onglet, familier)
		local debloque = true
		if not familier and not inspect then
			local principal = GetPreviewPrimaryTalentTree(false, false, groupe) or GetPrimaryTalentTree(false, false, groupe)
			if principal and principal ~= onglet then
				local _, _, p, _, pa = onglet_hote(principal, false, false, groupe)
				debloque = ((p or 0) + (pa or 0)) >= POINTS_POUR_DEBLOQUER
			elseif not principal then
				debloque = false
			end
		end
		return id or onglet, nom, genre(a.description), icone, points or 0, fond, apercu or 0, debloque
	end

	GetTalentInfo = function(onglet, rang, inspect, familier, groupe)
		local nom, icone, palier, colonne, r, rmax, exceptionnel, prerequis, apercu, prerequis_apercu = talent_hote(onglet, rang, inspect, familier, groupe)
		if not nom then return nil end
		return nom, icone, palier, colonne, r, rmax, prerequis, apercu, prerequis_apercu, exceptionnel, exceptionnel
	end

	local ROLES = { [2] = "TANK", [4] = "HEALER", [8] = "DAMAGER" }
	GetTalentTreeRoles = function(onglet, inspect, familier)
		if familier then return nil end
		local _, a = infos(onglet, false)
		local v = {}
		for _, bit in ipairs({ 2, 4, 8 }) do
			if a.roles and bit32 and bit32.band(a.roles, bit) ~= 0 then v[#v + 1] = ROLES[bit]
			elseif a.roles and not bit32 and math.floor(a.roles / bit) % 2 == 1 then v[#v + 1] = ROLES[bit] end
		end
		return v[1], v[2]
	end
	GetTalentTreeMasterySpells = function(onglet)
		local _, a = infos(onglet, false)
		return (unpack or table.unpack)(a.maitrise or {})
	end
	-- Premier sort de l'arbre : la technique majeure apprise en le choisissant ; les suivants : ses bonus passifs.
	GetMajorTalentTreeBonuses = function(onglet, inspect, familier)
		if familier then return end
		local _, a = infos(onglet, false)
		return a.sorts and a.sorts[1]
	end
	GetMinorTalentTreeBonuses = function(onglet, inspect, familier)
		if familier then return end
		local _, a = infos(onglet, false)
		return (unpack or table.unpack)(a.sorts or {}, 2)
	end
	GetTalentTreeEarlySpells = function() return end

	-- Valider l'apercu : l'arbre principal choisi part d'abord (rang d'affichage 0..2), puis les talents.
	LearnPreviewTalents = function(familier)
		if not familier then
			local groupe = GetActiveTalentGroup()
			local choisi = apercu_principal[groupe]
			if choisi and not GetPrimaryTalentTree(false, false, groupe) then
				__choisir_l_arbre_principal(choisi - 1)
			end
			apercu_principal[groupe] = nil
		end
		return apprendre_hote(familier)
	end
end

-- TSK-1356 : le client 4.4 annonce `OnTextChanged` (texte pose par le code, `userInput` faux) apres l'appel a `SetText`,
-- pas pendant : `MoneyInputFrame_SetCopper` met `expectChanges` a 0, appelle `SetNumber`, puis l'incremente ; annonce
-- pendant `SetNumber`, le gestionnaire le remettait a nil et la mise en vente tombait en erreur. Report a la trame
-- suivante, une annonce par zone de saisie.
do
	local en_attente, prevu = {}, false
	local function annoncer()
		prevu = false
		local liste = en_attente
		en_attente = {}
		for _, boite in ipairs(liste) do
			boite.__texte_annonce_prevu = nil
			local f = boite.__scripts and boite.__scripts.OnTextChanged
			if f then
				local ok, err = pcall(f, boite, false)
				if not ok then print("[FrameXML] OnTextChanged en echec : " .. tostring(err)) end
			end
		end
	end
	function __wow_differer_texte(boite)
		if rawget(boite, "__texte_annonce_prevu") then return end
		rawset(boite, "__texte_annonce_prevu", true)
		en_attente[#en_attente + 1] = boite
		if not prevu and C_Timer and C_Timer.After then
			prevu = true
			C_Timer.After(0, annoncer)
		elseif not prevu then
			annoncer()
		end
	end
end

