-- Quest3D MP3 Player Addon (100% Lua)
-- DEC-028 / Lot L8 (TSK-522)

Quest3D_MP3PlayerDB = Quest3D_MP3PlayerDB or {
    volume = 0.8,
    current_track = 1,
    is_playing = false,
    is_paused = false,
    shuffle = false,
    playlist = {
        "Custom/Music/LegendsOfAzeroth.mp3",
        "Custom/Music/TavernTheme.mp3",
        "Custom/Music/StormwindCity.mp3",
        "Custom/Music/Invincible.mp3"
    }
}

local f = CreateFrame("Frame", "Quest3D_MP3PlayerFrame", UIParent)
f:SetSize(340.0, 260.0)
f:SetPoint("CENTER", UIParent, "CENTER", 0.0, 0.0)
f:SetMovable(true)
f:EnableMouse(true)
-- Ferme au lancement : /mp3 ou le bouton X l'ouvrent et le ferment, et l'etat est retenu
-- (Quest3D_MP3PlayerDB.visible, relu a ADDON_LOADED) ; Echap le ferme aussi.
f:Hide()

local bg = f:CreateTexture("Quest3D_MP3PlayerBackground", "BACKGROUND")
bg:SetTexture("Interface\\DialogFrame\\UI-DialogBox-Background")
bg:SetSize(340.0, 260.0)
bg:SetPoint("CENTER", f, "CENTER", 0.0, 0.0)
bg:Show()

local title = f:CreateFontString("Quest3D_MP3PlayerTitle", "ARTWORK")
title:SetSize(300.0, 16.0)
title:SetPoint("TOP", f, "TOP", 0.0, -12.0)
title:SetText("Lecteur MP3 Quest3D")
title:Show()

local trackText = f:CreateFontString("Quest3D_MP3TrackText", "ARTWORK")
trackText:SetSize(300.0, 14.0)
trackText:SetPoint("TOP", f, "TOP", 0.0, -35.0)
trackText:SetText("Piste : Arrêté")
trackText:Show()

-- Contrôles Multimédia (Prev, Play, Pause, Stop, Next, Shuffle)
local prevBtn = CreateFrame("Button", "Quest3D_MP3PrevBtn", f)
prevBtn:SetSize(45.0, 25.0)
prevBtn:SetPoint("BOTTOMLEFT", f, "BOTTOMLEFT", 15.0, 20.0)
local prevText = prevBtn:CreateFontString("Quest3D_MP3PrevBtnText", "ARTWORK")
prevText:SetPoint("CENTER", prevBtn, "CENTER", 0.0, 0.0)
prevText:SetText("<<")
prevBtn:Show()

local playBtn = CreateFrame("Button", "Quest3D_MP3PlayBtn", f)
playBtn:SetSize(50.0, 25.0)
playBtn:SetPoint("LEFT", prevBtn, "RIGHT", 5.0, 0.0)
local playText = playBtn:CreateFontString("Quest3D_MP3PlayBtnText", "ARTWORK")
playText:SetPoint("CENTER", playBtn, "CENTER", 0.0, 0.0)
playText:SetText("Play")
playBtn:Show()

local pauseBtn = CreateFrame("Button", "Quest3D_MP3PauseBtn", f)
pauseBtn:SetSize(50.0, 25.0)
pauseBtn:SetPoint("LEFT", playBtn, "RIGHT", 5.0, 0.0)
local pauseText = pauseBtn:CreateFontString("Quest3D_MP3PauseBtnText", "ARTWORK")
pauseText:SetPoint("CENTER", pauseBtn, "CENTER", 0.0, 0.0)
pauseText:SetText("Pause")
pauseBtn:Show()

local stopBtn = CreateFrame("Button", "Quest3D_MP3StopBtn", f)
stopBtn:SetSize(50.0, 25.0)
stopBtn:SetPoint("LEFT", pauseBtn, "RIGHT", 5.0, 0.0)
local stopText = stopBtn:CreateFontString("Quest3D_MP3StopBtnText", "ARTWORK")
stopText:SetPoint("CENTER", stopBtn, "CENTER", 0.0, 0.0)
stopText:SetText("Stop")
stopBtn:Show()

local nextBtn = CreateFrame("Button", "Quest3D_MP3NextBtn", f)
nextBtn:SetSize(45.0, 25.0)
nextBtn:SetPoint("LEFT", stopBtn, "RIGHT", 5.0, 0.0)
local nextText = nextBtn:CreateFontString("Quest3D_MP3NextBtnText", "ARTWORK")
nextText:SetPoint("CENTER", nextBtn, "CENTER", 0.0, 0.0)
nextText:SetText(">>")
nextBtn:Show()

local shuffleBtn = CreateFrame("Button", "Quest3D_MP3ShuffleBtn", f)
shuffleBtn:SetSize(50.0, 25.0)
shuffleBtn:SetPoint("LEFT", nextBtn, "RIGHT", 5.0, 0.0)
local shuffleText = shuffleBtn:CreateFontString("Quest3D_MP3ShuffleBtnText", "ARTWORK")
shuffleText:SetPoint("CENTER", shuffleBtn, "CENTER", 0.0, 0.0)
shuffleText:SetText("Shuf")
shuffleBtn:Show()

-- Bouton de fermeture
local closeBtn = CreateFrame("Button", "Quest3D_MP3CloseBtn", f)
closeBtn:SetSize(24.0, 24.0)
closeBtn:SetPoint("TOPRIGHT", f, "TOPRIGHT", -6.0, -6.0)
local closeText = closeBtn:CreateFontString("Quest3D_MP3CloseBtnText", "ARTWORK")
closeText:SetPoint("CENTER", closeBtn, "CENTER", 0.0, 0.0)
closeText:SetText("X")
closeBtn:Show()

-- Volume Slider
local volSlider = CreateFrame("Slider", "Quest3D_MP3VolumeSlider", f)
volSlider:SetSize(120.0, 16.0)
volSlider:SetPoint("TOPRIGHT", f, "TOPRIGHT", -36.0, -12.0)
volSlider:Show()

-- Listing de la playlist
for i = 1, 4 do
    local entry = f:CreateFontString("Quest3D_MP3Track"..i, "ARTWORK")
    entry:SetSize(300.0, 14.0)
    entry:SetPoint("TOPLEFT", f, "TOPLEFT", 20.0, -60.0 - (i - 1) * 20.0)
    local tName = Quest3D_MP3PlayerDB.playlist[i] or ("Piste "..i)
    entry:SetText(i..". "..tName)
    entry:Show()
end

function Quest3D_MP3Player_Play()
    -- TSK-522 : apres une pause, la piste reprend a sa position (ResumeMusic).
    local reprise = Quest3D_MP3PlayerDB.is_paused
    Quest3D_MP3PlayerDB.is_playing = true
    Quest3D_MP3PlayerDB.is_paused = false
    local cur = Quest3D_MP3PlayerDB.playlist[Quest3D_MP3PlayerDB.current_track]
    trackText:SetText("Lecture : "..(cur or "Inconnue"))
    if reprise and ResumeMusic then
        ResumeMusic()
    elseif PlayMusicFile then
        PlayMusicFile(cur or "")
    end
end

function Quest3D_MP3Player_Pause()
    if Quest3D_MP3PlayerDB.is_playing then
        Quest3D_MP3PlayerDB.is_paused = true
        Quest3D_MP3PlayerDB.is_playing = false
        trackText:SetText("En pause")
        -- TSK-522 : suspend le lecteur sans perdre la position (StopMusic coupait la piste).
        if PauseMusic then PauseMusic() elseif StopMusic then StopMusic() end
    end
end

function Quest3D_MP3Player_Stop()
    Quest3D_MP3PlayerDB.is_playing = false
    Quest3D_MP3PlayerDB.is_paused = false
    trackText:SetText("Arrêté")
    if StopMusic then StopMusic() end
end

function Quest3D_MP3Player_Next()
    local n = #Quest3D_MP3PlayerDB.playlist
    if n == 0 then return end
    if Quest3D_MP3PlayerDB.shuffle then
        Quest3D_MP3PlayerDB.current_track = math.random(1, n)
    else
        Quest3D_MP3PlayerDB.current_track = (Quest3D_MP3PlayerDB.current_track % n) + 1
    end
    Quest3D_MP3Player_Play()
end

function Quest3D_MP3Player_Prev()
    local n = #Quest3D_MP3PlayerDB.playlist
    if n == 0 then return end
    Quest3D_MP3PlayerDB.current_track = Quest3D_MP3PlayerDB.current_track - 1
    if Quest3D_MP3PlayerDB.current_track < 1 then Quest3D_MP3PlayerDB.current_track = n end
    Quest3D_MP3Player_Play()
end

function Quest3D_MP3Player_Shuffle()
    Quest3D_MP3PlayerDB.shuffle = not Quest3D_MP3PlayerDB.shuffle
    if Quest3D_MP3PlayerDB.shuffle then
        shuffleText:SetText("Shuf*")
    else
        shuffleText:SetText("Shuf")
    end
end

function Quest3D_MP3Player_SetVolume(v)
    Quest3D_MP3PlayerDB.volume = v
    if SetMusicVolume then SetMusicVolume(v) end
end

function Quest3D_MP3Player_Toggle()
    if f:IsShown() then f:Hide() else f:Show() end
    Quest3D_MP3PlayerDB.visible = f:IsShown() and true or false
end

closeBtn:SetScript("OnClick", function(self)
    f:Hide()
    Quest3D_MP3PlayerDB.visible = false
end)

-- Les SavedVariables sont chargees apres ce fichier : l'etat retenu s'applique a ADDON_LOADED.
f:RegisterEvent("ADDON_LOADED")
f:SetScript("OnEvent", function(self, event, nom)
    if event == "ADDON_LOADED" and nom == "Quest3D_MP3Player" then
        if Quest3D_MP3PlayerDB and Quest3D_MP3PlayerDB.visible then f:Show() else f:Hide() end
    end
end)
if UISpecialFrames then table.insert(UISpecialFrames, "Quest3D_MP3PlayerFrame") end

playBtn:SetScript("OnClick", function(self) Quest3D_MP3Player_Play() end)
pauseBtn:SetScript("OnClick", function(self) Quest3D_MP3Player_Pause() end)
stopBtn:SetScript("OnClick", function(self) Quest3D_MP3Player_Stop() end)
nextBtn:SetScript("OnClick", function(self) Quest3D_MP3Player_Next() end)
prevBtn:SetScript("OnClick", function(self) Quest3D_MP3Player_Prev() end)
shuffleBtn:SetScript("OnClick", function(self) Quest3D_MP3Player_Shuffle() end)

SLASH_QUEST3D_MP31 = "/mp3"
SlashCmdList = SlashCmdList or {}
SlashCmdList["QUEST3D_MP3"] = function(msg)
    Quest3D_MP3Player_Toggle()
end
