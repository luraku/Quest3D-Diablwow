-- Quest3D (TSK-1182) : le pack compile a perdu `inherits` des textures de `UIPanelButtonTemplate`
-- (`<NormalTexture inherits="UIPanelButtonUpTexture"/>`, ...) : les boutons rouges (Okay, Annuler, menu du
-- jeu, boutons d'addons) n'avaient que leur texte. Fichiers et coordonnees de UIPanelTemplates.xml 3.3.5a.
local T = __WOW_TEMPLATES__
local origine = T and T["UIPanelButtonTemplate"]
-- Chaque famille rejoue ce fichier, qui reinstalle le gabarit d'origine : on le reenveloppe a chaque fois.
if origine and origine ~= Quest3D_Correctifs.boutonRouge then
	local textures = {
		{ "GetNormalTexture", "Interface\\Buttons\\UI-Panel-Button-Up" },
		{ "GetPushedTexture", "Interface\\Buttons\\UI-Panel-Button-Down" },
		{ "GetDisabledTexture", "Interface\\Buttons\\UI-Panel-Button-Disabled" },
		{ "GetHighlightTexture", "Interface\\Buttons\\UI-Panel-Button-Highlight", "ADD" },
	}
	local function habiller(frame, ...)
		origine(frame, ...)
		for _, t in ipairs(textures) do
			local tex = frame[t[1]] and frame[t[1]](frame)
			if tex and not tex:GetTexture() then
				tex:SetTexture(t[2])
				tex:SetTexCoord(0, 0.625, 0, 0.6875)
				if t[3] and tex.SetBlendMode then tex:SetBlendMode(t[3]) end
			end
		end
	end
	Quest3D_Correctifs.boutonRouge = habiller
	T["UIPanelButtonTemplate"] = habiller
end
