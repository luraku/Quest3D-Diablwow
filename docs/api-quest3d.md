# API Quest3D pour les addons

Au-dela de l'API Blizzard 3.3.5a, le client expose des fonctions `Quest3D_*` aux addons. Les lectures
sont ouvertes a tous. Les ecritures exigent une permission declaree dans le TOC de l'addon :

```
## X-Quest3D-Permissions: weather, time, record, replay, packets
```

`*` accorde tout. Sans permission, l'appel leve une erreur Lua (`permission Quest3D « ... » absente`).
Les scripts hors addon (FrameXML, chat, hote) ne sont pas restreints. L'addon appelant est reconnu
par le nom de chunk de ses fichiers (`Addon/fichier.lua`).

## Lecture

### Quest3D_GetVersion
`Quest3D_GetVersion() -> "Quest3D x.y.z"`.

### Quest3D_GetWeather
`Quest3D_GetWeather() -> type, intensite` : type de `WeatherState` (0 clair, 1 pluie, 2 neige, 3 tempete), intensite 0..1.

### Quest3D_GetTimeOfDay
`Quest3D_GetTimeOfDay() -> heures` (decimales, 0..24).

### Quest3D_GetFrameTime
`Quest3D_GetFrameTime() -> ms, fps` (valeurs lissees de Bevy).

### Quest3D_GetMemory
`Quest3D_GetMemory() -> Mo` (memoire du processus, 0 sans mesure).

### Quest3D_GetSystemTimes
`Quest3D_GetSystemTimes() -> { [nom] = { calls, averageMs, worstMs } }` : les chronos du profileur, rafraichis toutes les 30 trames quand le profileur mesure.

### Quest3D_GetCamera
`Quest3D_GetCamera() -> x, y, z, lacet, tangage` (monde serveur, radians).

### Quest3D_GetTransmog
`Quest3D_GetTransmog(emplacement) -> objet ou nil`.

### Quest3D_CombatSegments
`Quest3D_CombatSegments() -> table` : segments du compteur de degats.

### Quest3D_CombatStats
`Quest3D_CombatStats(segment, categorie) -> table`.

### Quest3D_OpcodeNumber
`Quest3D_OpcodeNumber("SMSG_MESSAGECHAT") -> nombre ou nil` (pose par l'hote en jeu).

## Ecriture (permission)

### Quest3D_SetWeather
`Quest3D_SetWeather(type [, intensite]) -> true` ; permission `weather`. Meteo locale forcee (comme `quest3dWeatherForce`).

### Quest3D_SetTimeOfDay
`Quest3D_SetTimeOfDay(heures) -> true` ; permission `time`. Heure du jour locale.

### Quest3D_Record
`Quest3D_Record("start" | "stop") -> true` ; permission `record`. Enregistrement video.

### Quest3D_Replay
`Quest3D_Replay("pause" | "play" | "speed" | "seek", arg) -> true` ; permission `replay`. Replay de paquets en cours ; `speed 2`, `seek 90` (secondes).

### Quest3D_SetCamera
`Quest3D_SetCamera(x, y, z [, lacet, tangage])` : camera de cinema. Sans permission (locale, reversible par `/cam off`).

### Quest3D_SetTransmog
`Quest3D_SetTransmog(emplacement, objet) -> bool`, `Quest3D_ClearTransmog()`.

### Quest3D_RegisterPacketListener
`Quest3D_RegisterPacketListener(opcode, fn(opcode, octets)) -> true` ; permission `packets`. Les paquets recus de cet opcode (octets bruts, chaine Lua) ; jamais d'envoi. `Quest3D_UnregisterPacketListener(opcode [, fn])`.

### Quest3D_Command
`Quest3D_Command(commande, argument)` : ordre brut a l'hote (`profil`, `cam`, `stream`, `scenario`...). Reserve aux commandes du client.

## Scenarios

### Quest3D_Scenario
`Quest3D_Scenario(nom, fonction)` enregistre un scenario ; `/scenario <nom>` le joue, `/scenario list`, `/scenario stop` ; `quest3d --scenario-lua fichier.lua` joue tous les scenarios du fichier puis quitte (code 1 si un echec). Rapport `logs/scenarios/<nom>.json`.

Dans la fonction, chaque geste attend que le client l'ait joue : `Quest3D_Click(cadre [, "RightButton"])`, `Quest3D_Key(touche)`, `Quest3D_Hold(touche, s)`, `Quest3D_Wait(s)`, `Quest3D_Wheel(cadre, cran)`, `Quest3D_Drag(source, cible)`, `Quest3D_Target(nom)`, `Quest3D_Probe(cadre)`, `Quest3D_Capture(nom)`, `Quest3D_Assert(condition, message)`, `Quest3D_Done()`.

```lua
Quest3D_Scenario("sacs", function()
    Quest3D_Key("KeyB")
    Quest3D_Wait(0.5)
    Quest3D_Assert(ContainerFrame1:IsShown(), "le sac a dos doit s'ouvrir")
    Quest3D_Drag("ContainerFrame1Item1", "ContainerFrame1Item2")
    Quest3D_Key("KeyB")
    Quest3D_Done()
end)
```

## Exemple (50 lignes)

```lua
-- MonAddon.toc : ## X-Quest3D-Permissions: time
local f = CreateFrame("Frame", "MonAddonFrame", UIParent)
f:SetSize(220, 40) ; f:SetPoint("TOP", 0, -10)
local t = f:CreateFontString(nil, "OVERLAY", "GameFontNormal")
t:SetAllPoints()
f:SetScript("OnUpdate", function(self, dt)
    local ms, fps = Quest3D_GetFrameTime()
    local meteo, intensite = Quest3D_GetWeather()
    t:SetText(string.format("%.0f i/s  meteo %d (%.1f)  %.1f h", fps, meteo, intensite, Quest3D_GetTimeOfDay()))
end)
SLASH_MONADDON1 = "/nuit"
SlashCmdList["MONADDON"] = function() Quest3D_SetTimeOfDay(23) end
```
