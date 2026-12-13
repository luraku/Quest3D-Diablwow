-- TSK-935/936 : replis des tests sans DBC. En jeu, Spell.dbc et Achievement.dbc repondent ;
-- ici un identifiant inconnu rend une valeur generique plutot que nil, pour que les addons
-- qui formatent ces valeurs au chargement (DBM, ElvUI) passent.
-- Sans Spell.dbc en test : un sort inconnu rend un nom generique et un temps d'incantation
-- (DBM calcule la hate avec `select(7, GetSpellInfo(53142))`).
do
	local GetSpellInfo_moteur = GetSpellInfo
	function GetSpellInfo(id)
		local nom, rang, icone, cout, estFunnel, typeDePouvoir, temps, portMin, portMax = GetSpellInfo_moteur(id)
		if nom then return nom, rang, icone, cout, estFunnel, typeDePouvoir, temps or 0, portMin or 0, portMax or 0 end
		if type(id) == "number" then
			return "Spell " .. id, "", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0, id == 53142 and 10000 or 0, 0, 40
		end
		return nil
	end
end
-- Sans Achievement.dbc en test : lien generique pour un haut fait inconnu (DBM le `gsub`).
do
	local GetAchievementLink_moteur = GetAchievementLink
	function GetAchievementLink(id)
		return GetAchievementLink_moteur(id) or ("|cffffff00|Hachievement:" .. tostring(id) .. ":0000000000000000:0:0:0:0:0:0:0:0|h[Achievement " .. tostring(id) .. "]|h|r")
	end
end
