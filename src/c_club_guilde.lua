-- TSK-1343 : `C_Club` minimal du client 4.4, pour la guilde seulement. Le client 4.4.2 n'a plus `Blizzard_GuildUI` :
-- la guilde s'affiche dans les Communautés (`Blizzard_Communities`), qui ne lisent que `C_Club`. Ici un seul club, de
-- type guilde, alimente par l'API de guilde deja servie par l'hote (`GetGuildInfo`, `GetGuildRosterInfo`,
-- `GetGuildRosterMOTD`). Pas de communautes Battle.net, d'invitations par ticket ni d'historique de discussion.
-- Types et valeurs : `Blizzard_APIDocumentationGenerated/ClubDocumentation.lua` du client 4.4.2.
local GUILDE = "1"
local TYPE_GUILDE = 2 -- Enum.ClubType.Guild
local CLASSES = { WARRIOR = 1, PALADIN = 2, HUNTER = 3, ROGUE = 4, PRIEST = 5, DEATHKNIGHT = 6, SHAMAN = 7, MAGE = 8, WARLOCK = 9, MONK = 10, DRUID = 11 }

C_Club = C_Club or {}
local C = C_Club

local function dans_la_guilde(clubId)
	return IsInGuild() and (clubId == nil or tostring(clubId) == GUILDE)
end

local function info_du_club()
	local nom = GetGuildInfo("player")
	if not nom then return nil end
	return {
		clubId = GUILDE, name = nom, shortName = nil,
		description = GetGuildInfoText and GetGuildInfoText() or "",
		broadcast = GetGuildRosterMOTD and GetGuildRosterMOTD() or "",
		clubType = TYPE_GUILDE, avatarId = 0, memberCount = GetNumGuildMembers(),
		favoriteTimeStamp = nil, joinTime = 0, socialQueueingEnabled = false, crossFaction = false,
	}
end

local function info_du_membre(i)
	local nom, rang, indice, niveau, _, zone, note, note_officier, en_ligne, statut, classe = GetGuildRosterInfo(i)
	if not nom then return nil end
	local ans, mois, jours, heures = 0, 0, 0, 0
	if GetGuildRosterLastOnline then ans, mois, jours, heures = GetGuildRosterLastOnline(i) end
	local presence = 3 -- Offline
	if en_ligne then presence = (statut == 1 or statut == "<AFK>") and 4 or (statut == 2 or statut == "<DND>") and 5 or 1 end
	return {
		isSelf = nom == UnitName("player"), memberId = i, name = nom,
		role = indice == 0 and 1 or 4, -- Owner : le maitre de guilde ; Member sinon
		presence = presence, clubType = TYPE_GUILDE, guid = nil,
		memberNote = note, officerNote = note_officier,
		classID = CLASSES[classe or ""] , level = niveau, zone = zone,
		achievementPoints = 0,
		lastOnlineYear = ans, lastOnlineMonth = mois, lastOnlineDay = jours, lastOnlineHour = heures,
		guildRank = rang, guildRankOrder = (indice or 0) + 1,
		faction = (UnitFactionGroup("player") == "Horde") and 0 or 1,
	}
end

local function droits()
	local chef = IsGuildLeader and IsGuildLeader()
	local p = {}
	for _, k in ipairs({ "canDestroy", "canSetAttribute", "canSetName", "canSetDescription", "canSetAvatar", "canSetBroadcast",
		"canSetPrivacyLevel", "canSetOwnMemberAttribute", "canSetOtherMemberAttribute", "canSetOwnMemberNote",
		"canSetOtherMemberNote", "canSetOwnVoiceState", "canSetOwnPresenceLevel", "canUseVoice", "canVoiceMuteMemberForAll",
		"canGetInvitation", "canSendInvitation", "canSendGuestInvitation", "canRevokeOwnInvitation", "canRevokeOtherInvitation",
		"canGetBan", "canGetSuggestion", "canSuggestMember", "canGetTicket", "canCreateTicket", "canDestroyTicket", "canAddBan",
		"canRemoveBan", "canCreateStream", "canDestroyStream", "canSetStreamPosition", "canSetStreamAttribute", "canSetStreamName",
		"canSetStreamSubject", "canSetStreamAccess", "canSetStreamVoiceLevel", "canCreateMessage", "canDestroyOwnMessage",
		"canDestroyOtherMessage", "canEditOwnMessage", "canPinMessage" }) do
		p[k] = false
	end
	p.canSetBroadcast = (CanEditMOTD and CanEditMOTD()) or chef or false
	p.canSetOwnMemberNote = CanEditPublicNote and CanEditPublicNote() or false
	p.canSetOtherMemberNote = p.canSetOwnMemberNote
	p.canSendInvitation = CanGuildInvite and CanGuildInvite() or false
	p.canCreateMessage = true
	p.kickableRoleIds = {}
	return p
end

local function flux()
	local v = { { streamId = "1", name = GUILD or "Guilde", subject = "", leadersAndModeratorsOnly = false, streamType = 1, creationTime = 0 } }
	if CanViewOfficerNote and CanViewOfficerNote() then
		table.insert(v, { streamId = "2", name = OFFICER or "Officier", subject = "", leadersAndModeratorsOnly = true, streamType = 2, creationTime = 0 })
	end
	return v
end

C.IsEnabled = function() return true end
C.IsRestricted = function() return 0 end -- Enum.ClubRestrictionReason.None
C.IsAccountMuted = function() return false end
C.ShouldAllowClubType = function(t) return t == TYPE_GUILDE end
C.GetGuildClubId = function() return IsInGuild() and GUILDE or nil end
C.GetSubscribedClubs = function()
	local i = dans_la_guilde() and info_du_club()
	return i and { i } or {}
end
C.GetClubInfo = function(clubId) return dans_la_guilde(clubId) and info_du_club() or nil end
C.GetClubMembers = function(clubId)
	if not dans_la_guilde(clubId) then return {} end
	local v = {}
	for i = 1, GetNumGuildMembers() do v[i] = i end
	return v
end
C.GetMemberInfo = function(clubId, memberId) return dans_la_guilde(clubId) and info_du_membre(memberId) or nil end
C.GetMemberInfoForSelf = function(clubId)
	if not dans_la_guilde(clubId) then return nil end
	for i = 1, GetNumGuildMembers() do
		local m = info_du_membre(i)
		if m and m.isSelf then return m end
	end
	return nil
end
C.GetClubPrivileges = function(clubId) return droits() end
C.GetClubCapacity = function() return 1000 end
C.GetClubLimits = function() return { maximumNumberOfStreams = 2 } end
C.GetAssignableRoles = function() return {} end
C.GetStreams = function(clubId) return dans_la_guilde(clubId) and flux() or {} end
C.GetStreamInfo = function(clubId, streamId)
	for _, s in ipairs(dans_la_guilde(clubId) and flux() or {}) do
		if s.streamId == tostring(streamId) then return s end
	end
	return nil
end
C.IsSubscribedToStream = function() return true end
C.GetStreamViewMarker = function() return nil end
C.GetMessageRanges = function() return {} end
C.GetMessagesBefore = function() return {} end
C.GetMessageInfo = function() return nil end
C.IsBeginningOfStream = function() return true end
C.RequestMoreMessagesBefore = function() return false end
C.GetInvitationsForSelf = function() return {} end
C.GetInvitationsForClub = function() return {} end
C.GetInvitationInfo = function() return nil end
C.GetTickets = function() return {} end
C.GetLastTicketResponse = function() return nil end
C.GetAvatarIdList = function() return {} end
C.GetClubStreamNotificationSettings = function() return {} end
C.DoesCommunityHaveMembersOfTheOppositeFaction = function() return false end
C.ValidateText = function() return 0 end -- Enum.ValidateNameResult.Success
C.GetCommunityNameResultText = function() return nil end
C.GetInfoFromLastCommunityChatLine = function() return nil end
for _, n in ipairs({ "FocusStream", "UnfocusStream", "SetClubPresenceSubscription", "ClearClubPresenceSubscription",
	"SetAutoAdvanceStreamViewMarker", "ClearAutoAdvanceStreamViewMarker", "AdvanceStreamViewMarker", "SetAvatarTexture",
	"SetFavorite", "SetSocialQueueingEnabled", "SetClubStreamNotificationSettings", "RequestTickets", "RequestTicket",
	"RequestInvitationsForClub", "Flush", "AddClubStreamChatChannel" }) do
	C[n] = function() end
end
-- Le message du jour de la guilde est le « broadcast » du club : le changer passe par l'API de guilde.
C.EditClub = function(clubId, nom, nomCourt, description, avatarId, broadcast)
	if broadcast and GuildSetMOTD then GuildSetMOTD(broadcast) end
	if description and SetGuildInfoText then SetGuildInfoText(description) end
end
C.SendMessage = function(clubId, streamId, texte)
	if texte and texte ~= "" then SendChatMessage(texte, tostring(streamId) == "2" and "OFFICER" or "GUILD") end
end

-- Le client 4.4 est toujours relie a Battle.net : sans cela, `ToggleGuildFrame` refusait d'ouvrir la guilde
-- (« Guilde et communautes indisponibles »).
BNConnected = function() return true end

-- Recherche de guildes et de communautes (`C_ClubFinder`) : absente ici (le serveur ne la sert pas). Les bouchons de la
-- doc d'API rendaient `false` la ou les Communautes attendent une table (`ipairs(GetStatusOfPostingFromClubId(...))`),
-- et `OnShow` tombait avant de poser les onglets.
C_ClubFinder = C_ClubFinder or {}
local F = C_ClubFinder
local function vide() return {} end
local function rien() end
local function faux() return false end
F.IsEnabled = faux
F.IsCommunityFinderEnabled = faux
F.IsPostingBanned = faux
F.HasPostingBeenDelisted = faux
F.HasAlreadyAppliedToLinkedPosting = faux
F.DoesPlayerBelongToClubFromClubGUID = faux
F.IsListingEnabledFromFlags = faux
F.IsValidSearchString = function() return true end
for _, n in ipairs({ "GetStatusOfPostingFromClubId", "ReturnClubApplicantList", "ReturnPendingClubApplicantList",
	"PlayerReturnPendingGuildsList", "PlayerReturnPendingCommunitiesList", "PlayerGetClubInvitationList",
	"ReturnMatchingGuildList", "ReturnMatchingCommunityList" }) do
	F[n] = vide
end
for _, n in ipairs({ "GetRecruitingClubInfoFromClubID", "GetClubFinderDisableReason", "GetPlayerClubApplicationStatus",
	"GetClubRecruitmentSettings", "LookupClubPostingFromClubFinderGUID", "GetFocusIndexFromFlag" }) do
	F[n] = rien
end
F.GetTotalMatchingGuildListSize = function() return 0 end
F.GetTotalMatchingCommunityListSize = function() return 0 end
for _, n in ipairs({ "RequestPostingInformationFromClubId", "RequestSubscribedClubPostingIDs", "RequestApplicantList",
	"PlayerRequestPendingClubsList", "ResetClubPostingMapCache", "RequestClubsList", "RequestNextGuildPage",
	"RequestNextCommunityPage", "SetPlayerApplicantSettings", "SetPlayerApplicantLocaleFlags", "SetRecruitmentSettings",
	"SetAllRecruitmentSettings", "SetRecruitmentLocale" }) do
	F[n] = rien
end

-- Recettes de guilde (onglet des metiers) : pas de donnees servies ; l'appel ne doit pas faire tomber l'affichage.
QueryGuildRecipes = QueryGuildRecipes or function() end

-- API de guilde propre a Cata (onglets Infos, Actualites, Avantages, Recompenses des Communautes). TSK-1346 :
-- actualites, recompenses et defis viennent du serveur (`SMSG_GUILD_NEWS`, `SMSG_GUILD_REWARD_LIST`,
-- `SMSG_GUILD_CHALLENGE_UPDATE`, lus par `__guilde_*` de l'hote) ; les avantages (DB2 `GuildPerkSpells`) restent vides.
local function defaut(nom, f) if _G[nom] == nil then _G[nom] = f end end
defaut("GetNumGuildPerks", function() return 0 end)
defaut("GetGuildPerkInfo", function() return nil end)
defaut("RequestGuildRewards", function() end)
defaut("QueryGuildNews", function() end)
defaut("RequestGuildChallengeInfo", function() end)
defaut("GetNumGuildRewards", function() return 0 end)
defaut("GetGuildRewardInfo", function() return nil end)
defaut("GetNumGuildNews", function() return 0 end)
defaut("GetGuildNewsInfo", function() return nil end)
defaut("GetNumGuildChallenges", function() return 0 end)
defaut("GetGuildChallengeInfo", function() return nil end)

-- TSK-1356 : reputation de guilde (faction 1168) pour la barre de l'onglet Avantages et les rangs requis des
-- recompenses ; nil tant que le serveur ne l'a pas annoncee (comme le client).
C_Reputation = C_Reputation or {}
C_Reputation.GetGuildFactionData = function()
	if not (__faction_par_id and IsInGuild and IsInGuild()) then return nil end
	local nom, description, rang, mini, maxi, valeur = __faction_par_id(1168)
	if not nom then return nil end
	return { name = nom, description = description, reaction = rang, currentReactionThreshold = mini,
		nextReactionThreshold = maxi, currentStanding = valeur, factionID = 1168 }
end

-- TSK-1356 : avantages de guilde : sorts de `GuildPerkSpells` du client (nom et icone par `GetSpellInfo`).
if type(__avantages_de_guilde) == "table" and #__avantages_de_guilde > 0 then
	GetNumGuildPerks = function() return #__avantages_de_guilde end
	-- name, spellID, iconTexture
	GetGuildPerkInfo = function(i)
		local sort = __avantages_de_guilde[i]
		if not sort then return nil end
		local nom, _, icone = GetSpellInfo(sort)
		return nom or "", sort, icone
	end
end

if __guilde_nombres then
	GetNumGuildRewards = function() return (select(2, __guilde_nombres())) end
	-- achievementID, itemID, itemName, iconTexture, repLevel, moneyCost ; nil si la race du joueur n'y a pas droit
	-- (`GuildRewards.lua` saute ces lignes).
	GetGuildRewardInfo = function(i)
		local objet, haut_fait, rep, cout, permise = __guilde_recompense(i, select(3, UnitRace("player")))
		if not objet or not permise then return nil end
		-- Fiche completee par l'hote a l'arrivee de la reponse (`__guilde_objet`), sinon celle d'un objet possede.
		local nom, icone = __guilde_objet(objet)
		if not nom then
			local n, _, _, _, _, _, _, _, _, ic = GetItemInfo(objet)
			nom, icone = n, ic
		end
		return haut_fait, objet, nom or "", icone, rep, cout
	end
	GetNumGuildNews = function() return (__guilde_nombres()) end
	-- Texte de l'actualite (`GuildNewsButton_SetNews`) : lien d'objet, nom de haut fait ; le reste (boss) reste nil.
	local function quoi(genre, d1)
		if genre == 3 or genre == 4 or genre == 5 or genre == 8 then
			local nom, _, qualite = __guilde_objet(d1)
			if not nom then return (select(2, GetItemInfo(d1))) end
			local couleur = ITEM_QUALITY_COLORS and ITEM_QUALITY_COLORS[qualite] and ITEM_QUALITY_COLORS[qualite].hex or "|cffffffff"
			return couleur .. "|Hitem:" .. d1 .. "::::::::::::|h[" .. nom .. "]|h|r"
		elseif genre == 0 or genre == 1 then
			return GetAchievementInfo and (select(2, GetAchievementInfo(d1))) or nil
		end
	end
	local function actualite(i)
		local genre, epinglee, qui, d1, d2, js, j, m, a, id = __guilde_actualite(i)
		if not genre then return nil end
		return {
			isSticky = epinglee, isHeader = false, newsType = genre, whoText = qui ~= "" and qui or nil,
			whatText = quoi(genre, d1), newsDataID = d1, data = { d1, d2, 0 },
			weekday = js, day = j, month = m, year = a, guildMembersPresent = 0, id = id,
		}
	end
	C_GuildInfo = C_GuildInfo or {}
	-- TSK-1354 : Cata a la reputation de guilde. Le bouchon de la documentation d'API rendait faux, et
	-- `CommunitiesFrameMixin:SetDisplayMode` cachait alors la liste des recompenses et la barre de reputation.
	C_GuildInfo.IsGuildReputationEnabled = function() return true end
	C_GuildInfo.GetGuildNewsInfo = actualite
	GetGuildNewsInfo = actualite
	-- Le serveur envoie six types (0 inutilise) : 1 donjon, 2 raid, 3 champ de bataille cote...
	GetNumGuildChallenges = function() local n = select(3, __guilde_nombres()) return n > 0 and n - 1 or 0 end
	-- id, current, max, gold, maxGold.
	GetGuildChallengeInfo = function(i)
		local fait, requis, or_max, or_ = __guilde_defi(i)
		if not fait then return nil end
		return i, fait, requis, or_, or_max
	end
end
defaut("GuildNewsSort", function() end)
defaut("GetGuildNewsFilters", function() return {} end)
defaut("SetGuildNewsFilter", function() end)
defaut("IsEncounterGuildNewsEnabled", function() return false end)
defaut("AreGuildAchievementsEnabled", function() return true end)
defaut("IsGuildReputationEnabled", function() return true end)
defaut("IsGuildTradeSkillsEnabled", function() return false end)
defaut("CanViewGuildRecipes", function() return false end)
defaut("QueryGuildMemberRecipes", function() end)
defaut("CanReplaceGuildMaster", function() return false end)
defaut("IsGuildRankAssignmentAllowed", function() return IsGuildLeader and IsGuildLeader() or false end)
defaut("SetGuildRankOrder", function() end)
defaut("IsGuildOfficer", function() return (IsGuildLeader and IsGuildLeader()) or (CanGuildPromote and CanGuildPromote()) or false end)
defaut("GetGuildFactionGroup", function() return (UnitFactionGroup("player") == "Horde") and 0 or 1 end)
-- Reputation de guilde : nom, description, rang (4 neutre), bornes et valeur de la barre.
defaut("GetGuildFactionData", function() return GetGuildInfo("player") or "", "", 4, 0, 3000, 0 end)

-- shortcut: notre moteur declenche l'`OnShow` du parent avant celui des enfants. `CommunitiesFrame:OnShow` selectionne
-- le club, ce qui met a jour `CommunitiesList` avant que son propre `OnShow` n'ait rempli `communitiesList` (erreur
-- « ipairs(nil) » au premier affichage). La liste est donc remplie des le chargement des Communautes. A retirer si l'ordre
-- des `OnShow` du moteur est aligne sur le client (a verifier sur le vrai client avant, tout le FrameXML en depend).
local function preremplir()
	local l = CommunitiesFrame and CommunitiesFrame.CommunitiesList
	if l and l.communitiesList == nil and l.UpdateCommunitiesList then pcall(l.UpdateCommunitiesList, l) end
end
local guet = CreateFrame("Frame")
guet:RegisterEvent("ADDON_LOADED")
guet:RegisterEvent("PLAYER_GUILD_UPDATE")
guet:SetScript("OnEvent", function() preremplir() end)
preremplir()
