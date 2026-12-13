-- Quest3D (TSK-629, TSK-1113) : libelles des cinq onglets de la fiche ; l'onglet Monnaies reste visible.
local libelles = { CHARACTER_INFO or "Personnage", PETS or "Familier", REPUTATION or "Réputation", SKILLS or "Compétences", CURRENCY or "Monnaies" }
for i, texte in ipairs(libelles) do
	local onglet = _G["CharacterFrameTab" .. i]
	if onglet then
		onglet:SetText(texte)
	end
end
if CharacterFrameTab5 then
	CharacterFrameTab5:Show()
end
