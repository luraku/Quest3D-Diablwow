-- Quest3D (TSK-682) : chaque famille rejoue UIParent.lua, qui repart de `UIPanelWindows = {}` : les panneaux
-- inscrits entre-temps par un module (`KeyBindingFrame` de Blizzard_BindingUI) perdaient leur zone, et
-- `ShowUIPanel` les montrait sans fermer le panneau central (le menu de jeu restait sous les touches).
local connus = Quest3D_Correctifs.panneaux or {}
Quest3D_Correctifs.panneaux = connus
for nom, info in pairs(connus) do
	if UIPanelWindows[nom] == nil then UIPanelWindows[nom] = info end
end
setmetatable(UIPanelWindows, { __newindex = function(t, nom, info) connus[nom] = info rawset(t, nom, info) end })
