-- Quest3D (TSK-744, TSK-1113) : onglets « En cours » / « Terminées » du journal de quetes.
if not QuestLogFrame then
	return
end

local function onglet_des_terminees()
	return (PanelTemplates_GetSelectedTab and PanelTemplates_GetSelectedTab(QuestLogFrame) == 2) or (GetQuestLogTab and GetQuestLogTab() == 2)
end

local function creer_onglet(id, texte, ...)
	if _G["QuestLogFrameTab" .. id] then
		return
	end
	local onglet = CreateFrame("Button", "QuestLogFrameTab" .. id, QuestLogFrame, "CharacterFrameTabButtonTemplate")
	onglet:SetID(id)
	onglet:SetText(texte)
	onglet:SetPoint(...)
	onglet:SetScript("OnClick", function(self)
		PanelTemplates_Tab_OnClick(self, QuestLogFrame)
		if SetQuestLogTab then SetQuestLogTab(id) end
		QuestLog_Update()
		PlaySound("igMainMenuOptionCheckBoxOn")
	end)
end
creer_onglet(1, "En cours", "BOTTOMLEFT", QuestLogFrame, "BOTTOMLEFT", 19, -28)
creer_onglet(2, "Terminées", "LEFT", "QuestLogFrameTab1", "RIGHT", -16, 0)
if PanelTemplates_SetNumTabs then
	PanelTemplates_SetNumTabs(QuestLogFrame, 2)
	PanelTemplates_SetTab(QuestLogFrame, onglet_des_terminees() and 2 or 1)
end

local envelopper = Quest3D_Correctifs.envelopper
envelopper("QuestLog_Update", function(origine)
	return function(...)
		local visible = QuestLogFrame:IsShown()
		if visible and PanelTemplates_UpdateTabs then
			PanelTemplates_UpdateTabs(QuestLogFrame)
		end
		origine(...)
		-- Les quetes terminees ne s'abandonnent, ne se partagent ni ne se suivent.
		if visible and onglet_des_terminees() then
			for _, nom in ipairs({ "QuestLogFrameAbandonButton", "QuestLogFramePushQuestButton", "QuestLogFrameTrackButton" }) do
				if _G[nom] then _G[nom]:Disable() end
			end
		end
	end
end)
envelopper("QuestLog_UpdateQuestCount", function(origine)
	return function(numQuests, ...)
		if onglet_des_terminees() then
			QuestLogQuestCount:SetFormattedText("Quêtes terminées : %d", numQuests)
			QuestLogDailyQuestCount:Hide()
			QuestLogDailyQuestCountMouseOverFrame:Hide()
			return
		end
		return origine(numQuests, ...)
	end
end)
