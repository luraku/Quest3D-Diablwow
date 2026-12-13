-- Quest3D (TSK-661, TSK-1113) : chez nous `SetNumber` tire `OnTextChanged` sur-le-champ, le client d'origine
-- apres la fonction ; `expectChanges` (compteur des changements attendus) repassait a nil au milieu de
-- `MoneyInputFrame_SetCopper`. Les changements provoques par l'ecriture sont tus pendant l'appel, puis
-- traites comme le client le fait : compteur efface et rappel `onValueChangedFunc` une fois.
local envelopper = Quest3D_Correctifs.envelopper
envelopper("MoneyInputFrame_OnTextChanged", function(origine)
	return function(self, ...)
		local cadre = self and self:GetParent()
		if cadre and cadre.quest3dEcriture then
			return
		end
		return origine(self, ...)
	end
end)
envelopper("MoneyInputFrame_SetCopper", function(origine)
	return function(cadre, ...)
		cadre.quest3dEcriture = true
		local ok, erreur = pcall(origine, cadre, ...)
		cadre.quest3dEcriture = nil
		if not ok then
			error(erreur, 0)
		end
		if (cadre.expectChanges or 0) > 0 then
			cadre.expectChanges = nil
			if cadre.onValueChangedFunc then
				cadre.onValueChangedFunc()
			end
		end
	end
end)
