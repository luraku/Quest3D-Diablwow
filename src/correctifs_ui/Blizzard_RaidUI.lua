-- Quest3D (TSK-837, TSK-1113) : hors raid, la liste des familiers est absente et le compte des boutons de
-- classe jamais pose : `RaidClassButton_Update` levait une erreur a chaque `UNIT_NAME_UPDATE`.
Quest3D_Correctifs.envelopper("RaidClassButton_Update", function(origine)
	return function(...)
		local listes = type(RAID_SUBGROUP_LISTS) == "table" and RAID_SUBGROUP_LISTS
		local sans_familiers = listes and listes.PETS == nil
		if sans_familiers then
			listes.PETS = {}
		end
		for _, valeur in pairs(RAID_CLASS_BUTTONS or {}) do
			local bouton = _G["RaidClassButton" .. valeur.button]
			if bouton and bouton.count == nil then
				bouton.count = 0
			end
		end
		origine(...)
		if sans_familiers and listes.PETS and next(listes.PETS) == nil then
			listes.PETS = nil
		end
	end
end)
