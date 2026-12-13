-- Quest3D (TSK-679) : dans le client, `MIRROR_TIMER_START` est recu par `UIParent_OnEvent`, qui appelle
-- `MirrorTimer_Show`. La famille de la barre d'incantation monte `MirrorTimer.xml` sans que `UIParent` soit
-- forcement arme : `MirrorTimer1` ecoute donc aussi le depart. Un double appel est sans effet (le cadre deja
-- ouvert pour la meme minuterie est repris).
-- `MirrorTimer_Show` cherche une case libre jusqu'a `STATICPOPUP_NUMDIALOGS` (`StaticPopup.lua`), parfois
-- pas encore charge.
STATICPOPUP_NUMDIALOGS = STATICPOPUP_NUMDIALOGS or 4
local cadre = MirrorTimer1
if cadre and not cadre.__quest3d_depart then
	cadre.__quest3d_depart = true
	cadre:RegisterEvent("MIRROR_TIMER_START")
	local origine = cadre:GetScript("OnEvent")
	cadre:SetScript("OnEvent", function(self, event, ...)
		if event == "MIRROR_TIMER_START" then
			if MirrorTimer_Show then MirrorTimer_Show(...) end
			return
		end
		if origine then return origine(self, event, ...) end
	end)
end
