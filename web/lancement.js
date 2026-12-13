// TSK-1202 : lancement du client Quest3D dans le navigateur. Le joueur choisit le dossier Data de son
// client ; ses fichiers sont declares au module wasm (lus par tranches, voir tranches.js), puis le jeu
// demarre. Le serveur est joint par le relais WebSocket qui sert cette page (quest3d-relais --page).
import init, * as quest3d from "./quest3d.js";
import { memoirePartagee, lecteurDeTranches } from "./tranches.js";

const formulaire = document.querySelector("#accueil form");
const etat = document.getElementById("etat");
const dire = (texte, erreur = false) => { etat.textContent = texte; etat.className = erreur ? "erreur" : ""; };

if (!globalThis.crossOriginIsolated) {
  dire("Cette page doit être servie avec les en-têtes COOP/COEP (quest3d-relais --page).", true);
}

// Dossier qui porte les archives : le moins profond qui contient des .MPQ.
export function dossierDesArchives(chemins) {
  const dossiers = chemins.filter((c) => /\.mpq$/i.test(c)).map((c) => c.slice(0, c.lastIndexOf("/")));
  dossiers.sort((a, b) => a.split("/").length - b.split("/").length);
  return dossiers[0];
}

formulaire.addEventListener("submit", async (evenement) => {
  evenement.preventDefault();
  // Chemin relatif de chaque fichier ; un essai automatise (Chrome sans fenetre) le pose dans `quest3dChemin`.
  const chemin = (f) => f.quest3dChemin ?? f.webkitRelativePath;
  const fichiers = globalThis.quest3dEssai?.fichiers ?? [...document.getElementById("dossier").files];
  const data = dossierDesArchives(fichiers.map(chemin));
  if (!data) return dire("Aucune archive .MPQ dans ce dossier.", true);
  if (!globalThis.crossOriginIsolated) return;
  formulaire.querySelector("button").disabled = true;

  dire("Préparation de la lecture des fichiers…");
  const memoire = memoirePartagee();
  const lecteur = new Worker(new URL("./lecteur.js", import.meta.url), { type: "module" });
  await new Promise((pret) => { lecteur.onmessage = pret; lecteur.postMessage({ fichiers, memoire }); });
  globalThis.quest3dLireTranche = lecteurDeTranches(memoire);

  dire("Chargement du jeu…");
  await init();
  fichiers.forEach((f, id) => quest3d.quest3d_fichier_du_navigateur(`/web/${chemin(f)}`, id, f.size));
  quest3d.quest3d_env("QUEST3D_MPQ_CLIENT", `/web/${data}`);
  quest3d.quest3d_env("QUEST3D_SERVEUR", document.getElementById("serveur").value.trim());
  // Options de la ligne de commande du bureau (essais automatises : --auto-login, --steps...).
  const args = new URLSearchParams(location.search).get("args");
  if (args) quest3d.quest3d_env("QUEST3D_ARGS", args);

  dire("Préparation de l'interface depuis les archives…");
  document.getElementById("accueil").hidden = true;
  document.getElementById("quest3d").focus();
  // Laisse la page se redessiner avant le travail du demarrage, qui occupe le fil principal.
  await new Promise((r) => setTimeout(r, 50));
  quest3d.quest3d_demarrer();
});
