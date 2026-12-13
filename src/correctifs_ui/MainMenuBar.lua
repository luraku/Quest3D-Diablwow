-- Quest3D (TSK-1144) : la barre d'XP du client a `<BarTexture file="Interface\TargetingFrame\UI-StatusBar"/>` et
-- `<BarColor r="0.58" g="0.0" b="0.55"/>` ; le pack du Mac (compilateur Python) les perdait : barre sans remplissage.
if MainMenuExpBar and not MainMenuExpBar.barTexture and not rawget(MainMenuExpBar, "barTextureObjet") then
	MainMenuExpBar:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
	MainMenuExpBar:SetStatusBarColor(0.58, 0.0, 0.55)
end
