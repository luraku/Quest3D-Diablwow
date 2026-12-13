-- TSK-519 -- Les trois reglages que l'ecran de connexion de WotLK n'a pas.
--
-- Le client d'origine tient son serveur de `realmlist.wtf` et ses donnees de
-- son installation : rien de tout cela ne se saisit a l'ecran. Quest3D, lui,
-- se connecte a des serveurs choisis et peut lire ses assets de plusieurs
-- sources ; l'utilisateur doit donc pouvoir dire lesquels, la ou il donne deja
-- son compte et son mot de passe.
--
-- Ce fichier est charge APRES la chaine GlueXML authentique : il ajoute a
-- `AccountLoginUI` ce qui manque sans toucher une ligne du Lua de Blizzard.

local ui = AccountLoginUI

local function zone_de_saisie(nom, largeur, x, y, libelle)
    local zone = CreateFrame("EditBox", nom, ui, nil, true)
    zone:SetSize(largeur, 37.0)
    zone:SetPoint("BOTTOM", nil, "BOTTOM", x, y)
    local etiquette = zone:CreateFontString("$parentLabel", "BACKGROUND", "GlueFontNormalSmall")
    etiquette:SetText(libelle)
    -- Comme les libelles du client (`AccountLoginAccountEditLabel`) : une
    -- boite de 64 de haut, texte centre, dont le bas mord de 23 sur la zone.
    -- Sans hauteur, le texte tombait dans la zone, sur la valeur.
    etiquette:SetSize(largeur, 64.0)
    etiquette:SetPoint("BOTTOM", nil, "TOP", 0.0, -23.0)
    return zone
end

-- Serveur et port sur une meme ligne, sous le mot de passe (275) et au-dessus
-- du bouton de connexion (170).
Quest3DServerEdit = zone_de_saisie("Quest3DServerEdit", 150.0, -35.0, 220.0, "Serveur")
Quest3DPortEdit = zone_de_saisie("Quest3DPortEdit", 60.0, 80.0, 220.0, "Port")

-- La provenance des assets tourne sur un bouton plutot que sur un menu
-- deroulant : cinq choix, pas de quoi ouvrir une liste.
local choix = Quest3D_GetPipelineChoices()

local function libelle_du_pipeline(mode)
    return "Assets : " .. mode
end

Quest3DPipelineButton = CreateFrame("Button", "Quest3DPipelineButton", ui, "GlueButtonSmallTemplateBlue", true)
Quest3DPipelineButton:SetSize(150.0, 30.0)
Quest3DPipelineButton:SetPoint("BOTTOM", nil, "BOTTOM", 0.0, 120.0)

function Quest3DPipelineButton_Set(mode)
    Quest3DPipelineButton.mode = mode
    Quest3DPipelineButton:SetText(libelle_du_pipeline(mode))
end

function Quest3DPipelineButton_Cycle()
    local courant = Quest3DPipelineButton.mode
    local suivant = choix[1]
    for i, mode in ipairs(choix) do
        if mode == courant then
            suivant = choix[i + 1] or choix[1]
            break
        end
    end
    Quest3DPipelineButton_Set(suivant)
end

Quest3DPipelineButton:SetScript("OnClick", Quest3DPipelineButton_Cycle)

-- Relit l'etat de l'hote a chaque ouverture de l'ecran : c'est lui qui detient
-- ce qu'a persiste `connection.json`, et il peut l'avoir pose apres ce
-- chargement.
function Quest3D_AccountLogin_Refresh()
    local hote, port = Quest3D_GetServer()
    Quest3DServerEdit:SetText(hote)
    Quest3DPortEdit:SetText(port)
    Quest3DPipelineButton_Set(Quest3D_GetPipeline())
end

local ouverture_origine = AccountLogin_OnShow
function AccountLogin_OnShow(self, ...)
    ouverture_origine(self, ...)
    Quest3D_AccountLogin_Refresh()
end

-- Le compte et le mot de passe partent par `DefaultServerLogin` ; les trois
-- reglages d'ici partent par le meme geste, sinon l'utilisateur les changerait
-- sans effet.
local connexion_origine = AccountLogin_Login
function AccountLogin_Login(...)
    Quest3D_SetServer(Quest3DServerEdit:GetText(), Quest3DPortEdit:GetText())
    Quest3D_SetPipeline(Quest3DPipelineButton.mode)
    connexion_origine(...)
end

Quest3D_AccountLogin_Refresh()

-- TSK-740 : cinematiques. `MovieFrame` (GlueXML) appelle `self:StartMovie`,
-- `StopMovie` et `EnableSubtitles`, des methodes C du client. La lecture est
-- faite par un processus ffmpeg separe (`movie_player.rs`), qui lit la demande
-- dans `__QUEST3D_MOVIE__` et la rend a `MovieFrame` par `OnMovieFinished`.
__QUEST3D_MOVIE__ = {}
if MovieFrame then
    MovieFrame.StartMovie = function(self, chemin, volume)
        if not Quest3D_MovieAvailable(chemin) then
            __QUEST3D_MOVIE__.indisponible = chemin
            return false
        end
        __QUEST3D_MOVIE__.request = chemin
        __QUEST3D_MOVIE__.volume = volume or 1
        return true
    end
    MovieFrame.StopMovie = function(self)
        __QUEST3D_MOVIE__.request = nil
        __QUEST3D_MOVIE__.stop = true
    end
    MovieFrame.EnableSubtitles = function() end
end
