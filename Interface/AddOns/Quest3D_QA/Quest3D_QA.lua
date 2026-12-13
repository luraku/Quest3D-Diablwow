if not Quest3D_QA_IsEnabled or not Quest3D_QA_IsEnabled() then return end

Quest3D_QA = Quest3D_QA or {}
local QA = Quest3D_QA
QA.page = 0
QA.par_page = 8
QA.selection = 1
QA.criteres = {}

local frame = CreateFrame("Frame", "Quest3D_QA_Frame", UIParent)
frame:SetSize(760, 500)
frame:SetPoint("CENTER", UIParent, "CENTER", 0, 30)
frame:SetMovable(true)
frame:EnableMouse(true)
frame:Hide()
local bg = frame:CreateTexture(nil, "BACKGROUND")
bg:SetAllPoints(frame)
if bg.SetColorTexture then bg:SetColorTexture(0.025, 0.04, 0.05, 0.94) else bg:SetTexture(0.025, 0.04, 0.05, 0.94) end

local titre = frame:CreateFontString(nil, "OVERLAY", "GameFontNormalLarge")
titre:SetPoint("TOP", frame, "TOP", 0, -14)
titre:SetText("Quest3D QA — critères du contexte courant")
local contexte = frame:CreateFontString(nil, "OVERLAY", "GameFontHighlightSmall")
contexte:SetPoint("TOP", frame, "TOP", 0, -36)
contexte:SetWidth(720)
contexte:SetJustifyH("CENTER")

local detail = frame:CreateFontString(nil, "OVERLAY", "GameFontHighlight")
detail:SetPoint("TOPLEFT", frame, "TOPLEFT", 370, -72)
detail:SetWidth(360)
detail:SetHeight(120)
detail:SetJustifyH("LEFT")
detail:SetJustifyV("TOP")

local note = CreateFrame("EditBox", "Quest3D_QA_Note", frame)
note:SetSize(360, 84)
note:SetPoint("TOPLEFT", frame, "TOPLEFT", 370, -202)
note:SetAutoFocus(false)
note:EnableMouse(true)
if note.SetMultiLine then note:SetMultiLine(true) end
local noteFond = note:CreateTexture(nil, "BACKGROUND")
noteFond:SetAllPoints(note)
if noteFond.SetColorTexture then noteFond:SetColorTexture(0.01, 0.015, 0.02, 0.85) else noteFond:SetTexture(0.01, 0.015, 0.02, 0.85) end

local capture = CreateFrame("CheckButton", "Quest3D_QA_Capture", frame, "UICheckButtonTemplate")
capture:SetPoint("TOPLEFT", frame, "TOPLEFT", 370, -294)
capture:SetChecked(true)
local captureTexte = frame:CreateFontString(nil, "OVERLAY", "GameFontHighlightSmall")
captureTexte:SetPoint("LEFT", capture, "RIGHT", 4, 0)
captureTexte:SetText("Joindre une capture interne")

QA.rows = {}
for i = 1, QA.par_page do
    local bouton = CreateFrame("Button", "Quest3D_QA_Ligne"..i, frame)
    bouton:SetSize(335, 38)
    bouton:SetPoint("TOPLEFT", frame, "TOPLEFT", 18, -66 - (i - 1) * 43)
    local tex = bouton:CreateTexture(nil, "BACKGROUND")
    tex:SetAllPoints(bouton)
    if tex.SetColorTexture then tex:SetColorTexture(0.08, 0.12, 0.13, 0.75) else tex:SetTexture(0.08, 0.12, 0.13, 0.75) end
    bouton.texte = bouton:CreateFontString(nil, "OVERLAY", "GameFontHighlightSmall")
    bouton.texte:SetPoint("LEFT", bouton, "LEFT", 8, 0)
    bouton.texte:SetWidth(319)
    bouton.texte:SetJustifyH("LEFT")
    bouton:SetScript("OnClick", function()
        QA.selection = QA.page * QA.par_page + i
        QA.Refresh()
    end)
    QA.rows[i] = bouton
end

local function bouton(nom, libelle, x, y, largeur, action)
    local b = CreateFrame("Button", nom, frame)
    b:SetSize(largeur, 30)
    b:SetPoint("BOTTOMLEFT", frame, "BOTTOMLEFT", x, y)
    b:SetText(libelle)
    b:SetScript("OnClick", action)
    return b
end

local function actuel()
    return QA.criteres[QA.selection]
end

local function soumettre(verdict)
    local c = actuel()
    if not c then return end
    if Quest3D_QA_Validate(c.ticket, c.id, verdict, note:GetText() or "", capture:GetChecked() == true) then
        note:SetText("")
        QA.Refresh()
    end
end

bouton("Quest3D_QA_OK", "Conforme", 370, 54, 92, function() soumettre("CONFORME") end)
bouton("Quest3D_QA_Echec", "Échec", 470, 54, 82, function() soumettre("ECHEC") end)
bouton("Quest3D_QA_NonVerifie", "Non vérifié", 560, 54, 105, function() soumettre("NON_VERIFIE") end)
bouton("Quest3D_QA_BugButton", "Signaler un bug", 370, 18, 130, function()
    local c = actuel()
    local titre = c and (c.ticket .. " / " .. c.id) or "Bug observe en jeu"
    Quest3D_QA_Bug(titre, note:GetText() or "", c and c.ticket or nil, capture:GetChecked() == true)
    note:SetText("")
end)
bouton("Quest3D_QA_Recharger", "Recharger", 510, 18, 88, function()
    if Quest3D_QA_Reload then Quest3D_QA_Reload() end
end)
bouton("Quest3D_QA_Fermer", "Fermer", 608, 18, 72, function() frame:Hide() end)

local precedent = bouton("Quest3D_QA_Precedent", "<", 18, 18, 36, function()
    QA.page = math.max(0, QA.page - 1)
    QA.selection = math.min(#QA.criteres, QA.page * QA.par_page + 1)
    QA.Refresh()
end)
local suivant = bouton("Quest3D_QA_Suivant", ">", 60, 18, 36, function()
    local dernier = math.max(0, math.ceil(#QA.criteres / QA.par_page) - 1)
    QA.page = math.min(dernier, QA.page + 1)
    QA.selection = math.min(#QA.criteres, QA.page * QA.par_page + 1)
    QA.Refresh()
end)

function QA.Charger()
    local manifeste = Quest3D_QA_Manifest and Quest3D_QA_Manifest() or { tickets = {} }
    QA.criteres = {}
    for _, ticket in ipairs(manifeste.tickets or manifeste.elements or {}) do
        for _, critere in ipairs(ticket.criteres or {}) do
            QA.criteres[#QA.criteres + 1] = {
                ticket = tostring(ticket.id or "?"),
                ticket_titre = tostring(ticket.titre or ""),
                id = tostring(critere.id or "?"),
                titre = tostring(critere.titre or ""),
                attendu = tostring(critere.attendu or ""),
                preuves = table.concat(critere.preuves_exigees or {}, ", "),
                statut = tostring(critere.statut or ""),
            }
        end
    end
    if QA.selection < 1 then QA.selection = 1 end
    if QA.selection > #QA.criteres and #QA.criteres > 0 then QA.selection = #QA.criteres end
    contexte:SetText(string.format(
        "Révision %s — %d ticket(s), %d critère(s)%s",
        tostring(manifeste.revision or "?"),
        #(manifeste.tickets or manifeste.elements or {}),
        #QA.criteres,
        manifeste.erreur and (" — " .. tostring(manifeste.erreur)) or ""
    ))
end

function QA.Refresh()
    local debut = QA.page * QA.par_page + 1
    for i, ligne in ipairs(QA.rows) do
        local c = QA.criteres[debut + i - 1]
        if c then
            ligne:Show()
            ligne.texte:SetText(c.ticket .. " " .. c.id .. " — " .. c.titre)
        else
            ligne:Hide()
        end
    end
    local c = actuel()
    if c then
        detail:SetText(
            c.ticket .. " — " .. c.ticket_titre .. "\n\n" ..
            c.id .. " — " .. c.titre .. "\n\nAttendu : " .. c.attendu ..
            "\nPreuves : " .. c.preuves .. "\nÉtat actuel : " .. c.statut
        )
    else
        detail:SetText("Aucun critère dans le manifeste pour ce mode et ce serveur.\n\nLe Studio doit écrire le manifeste QA courant.")
    end
    precedent:SetEnabled(QA.page > 0)
    suivant:SetEnabled(QA.page < math.max(0, math.ceil(#QA.criteres / QA.par_page) - 1))
end

function Quest3D_QA_Toggle()
    if frame:IsShown() then
        frame:Hide()
    else
        QA.Charger()
        QA.Refresh()
        frame:Show()
    end
end

SLASH_QUEST3DQA1 = "/qa"
SlashCmdList = SlashCmdList or {}
SlashCmdList["QUEST3DQA"] = Quest3D_QA_Toggle
if UISpecialFrames then table.insert(UISpecialFrames, "Quest3D_QA_Frame") end
