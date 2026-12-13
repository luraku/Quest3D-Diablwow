# Direct Twitch depuis le client

Le client diffuse lui-même en direct, sans logiciel de capture : vers Twitch ou tout serveur RTMP ou RTMPS. L'image
est encodée en H.264 (par `openh264`, ou par un encodeur matériel via ffmpeg), le son en AAC par ffmpeg. Sources :
`src/diffusion.rs` (image, envoi, commandes) et `src/diffusion_audio.rs` (son).

Le direct fait partie de la fonction `direct`, active par défaut dans le client de bureau (voir
[Installation](../INSTALLATION.md#ce-que-vous-compilez)). Il n'existe ni sur Android ni dans le navigateur.

## ffmpeg, obligatoire pour le son

Le son du direct est encodé en AAC par **ffmpeg**, lancé comme programme à part. **Sans ffmpeg, le direct part
quand même, mais muet** (piste silencieuse), et `/stream status` donne la raison.

Installez ffmpeg et rendez-le accessible : le client le cherche dans le `PATH`, puis dans `/opt/homebrew/bin`,
`/usr/local/bin` et `/usr/bin`.

| Système | Installation |
|---|---|
| Windows | téléchargez ffmpeg (<https://ffmpeg.org/download.html>) et ajoutez son dossier `bin` au `PATH` |
| macOS | `brew install ffmpeg` |
| Linux | `sudo apt install ffmpeg`, `sudo dnf install ffmpeg` ou `sudo pacman -S ffmpeg` |

ffmpeg sert aussi aux encodeurs vidéo matériels (NVENC, Quick Sync, AMF, VideoToolbox, Media Foundation).

## Démarrer

Dans la discussion du jeu :

```
/stream key <votre clé de diffusion>
/stream start
```

La clé de diffusion se trouve dans le tableau de bord de votre chaîne Twitch. Elle est enregistrée chiffrée dans
`WTF/stream.json`, avec un secret propre à la machine (`WTF/stream.key`), et n'apparaît jamais en clair dans les
journaux ni dans la discussion. Le launcher la propose aussi (catégorie « Direct (Twitch) »).

## Commandes

| Commande | Effet |
|---|---|
| `/stream key <clé>` | enregistre la clé de diffusion |
| `/stream url <url>` | destination `rtmp://hôte[:port]/app` ou `rtmps://...` ; sans valeur : `rtmp://live.twitch.tv/app` |
| `/stream start` | démarre le direct |
| `/stream stop` | arrête le direct (bilan : durée, images envoyées, sautées, perdues, volume) |
| `/stream status` | état : connexion, images, débit, reconnexions, encodeur vidéo, source du son, mesures |
| `/stream` | aide |

### Discussion Twitch (facultatif)

| Commande | Effet |
|---|---|
| `/stream nick <pseudo>` | pseudo Twitch |
| `/stream token <oauth:...>` | jeton de la discussion (enregistré chiffré) |
| `/stream channel <salon>` | salon ; par défaut celui du pseudo |
| `/stream chat on`, `/stream chat off` | ouvre ou ferme la discussion Twitch |
| `/twitch <texte>`, `/tw <texte>` | écrit dans le salon |
| `/stream clientid <id>`, `/stream events on`, `/stream events off` | événements de la chaîne (EventSub) |

Avec un pseudo et un jeton enregistrés, `/stream start` ouvre aussi la discussion.

## Réglages

Dans les options du jeu (Quest3D, rubrique Direct) ou dans le launcher :

| CVar | Rôle | Valeurs |
|---|---|---|
| `quest3dStreamPreset` | préréglage | `0` léger (540p, 1 800 kbit/s), `1` équilibré (720p, 3 000 kbit/s), `2` qualité (1080p, 6 000 kbit/s), `3` personnalisé |
| `quest3dStreamFps` | images par seconde | 15 à 60 |
| `quest3dStreamResolution` | hauteur de l'image | 360 à 1080 |
| `quest3dStreamBitrate` | débit vidéo (kbit/s) | 500 à 8 000 |
| `quest3dStreamAudio` | son | `0` aucun, `1` piste silencieuse, `2` capture (micro et jeu) |
| `quest3dStreamMic` | micro | `0` ou `1` |
| `quest3dStreamGameAudio` | son du jeu | `0` ou `1` |
| `quest3dStreamMicVolume`, `quest3dStreamGameVolume` | volumes | 0 à 2 (200 %) |
| `quest3dStreamEncoder` | encodeur vidéo | `0` auto (matériel par ffmpeg s'il existe, sinon logiciel), `1` logiciel, `2` matériel imposé |

Les trois préréglages envoient 30 images par seconde ; modifier un réglage fin passe en « personnalisé ».

Le son du jeu est capturé en boucle sur la sortie audio par défaut (Windows). Sinon, nommez un périphérique
d'entrée qui reçoit le son du jeu (moniteur PulseAudio, BlackHole...) dans `QUEST3D_STREAM_GAME_DEVICE`.

## Dépannage

| Symptôme | Cause et solution |
|---|---|
| `aucune cle de diffusion` | `/stream key <clé>` |
| `publication refusee ... cle invalide ?` | clé erronée ou périmée : recopiez-la depuis Twitch |
| Direct muet | ffmpeg absent ou introuvable (voir `/stream status`), ou `quest3dStreamAudio` à `0` ou `1` |
| Erreur sur `openh264` à la compilation | `--no-default-features` retire le direct ([Installation](../INSTALLATION.md#13-dépannage)) |
