-- Quest3D (TSK-1113) : outils des correctifs d'interface. Code du projet, aucune ligne du client.
Quest3D_Correctifs = Quest3D_Correctifs or {}

-- Remplace la fonction globale `nom` par `fabrique(origine)`, une seule fois par etat Lua.
function Quest3D_Correctifs.envelopper(nom, fabrique)
	local actuelle = _G[nom]
	if type(actuelle) ~= "function" or Quest3D_Correctifs[nom] == actuelle then
		return
	end
	local nouvelle = fabrique(actuelle)
	Quest3D_Correctifs[nom] = nouvelle
	_G[nom] = nouvelle
end
