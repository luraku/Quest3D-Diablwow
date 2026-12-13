-- Quest3D (TSK-545) : `GameTooltip:SetGuildBankItem(onglet, case)` est une methode C du client
-- (`GuildBankItemButton_OnEnter`). Ici elle passe par le lien de la case, que `SetHyperlink` decrit.
if GameTooltip and not GameTooltip.SetGuildBankItem then
	function GameTooltip:SetGuildBankItem(onglet, case)
		local lien = GetGuildBankItemLink and GetGuildBankItemLink(onglet, case)
		if lien and self.SetHyperlink then self:SetHyperlink(lien) end
	end
end
