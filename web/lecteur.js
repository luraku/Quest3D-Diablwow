// TSK-1202 : worker de lecture des fichiers du joueur (voir tranches.js).
import { servirLesTranches } from "./tranches.js";

onmessage = ({ data: { fichiers, memoire } }) => {
  const lecteur = new FileReaderSync();
  postMessage("pret");
  servirLesTranches(memoire, (id, debut, taille) =>
    new Uint8Array(lecteur.readAsArrayBuffer(fichiers[id].slice(debut, debut + taille))));
};
