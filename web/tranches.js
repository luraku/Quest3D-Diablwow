// TSK-1202 : lecture synchrone des fichiers du joueur depuis le fil principal. Le module wasm appelle
// `quest3dLireTranche(id, debut, taille)` et attend les octets (les MPQ se lisent comme sur le bureau).
// Le fil principal ne peut pas lire un fichier de facon synchrone : un worker le fait (FileReaderSync
// dans le navigateur) et rend les octets par une memoire partagee ; le fil principal attend activement.
//
// Memoire partagee : `etat` (Int32Array) [0] = 0 libre, 1 demande, 2 servie ; [1] = octets servis.
// `demande` (Float64Array) = id, debut, taille. `donnees` (Uint8Array) = octets servis.

export const TAILLE_DU_TAMPON = 32 << 20;

export function memoirePartagee() {
  return {
    etat: new Int32Array(new SharedArrayBuffer(8)),
    demande: new Float64Array(new SharedArrayBuffer(24)),
    donnees: new Uint8Array(new SharedArrayBuffer(TAILLE_DU_TAMPON)),
  };
}

// Cote fil principal : la fonction `quest3dLireTranche` sur la memoire `m`.
export function lecteurDeTranches(m) {
  return (id, debut, taille) => {
    const sortie = new Uint8Array(taille);
    let fait = 0;
    while (fait < taille) {
      const voulu = Math.min(TAILLE_DU_TAMPON, taille - fait);
      m.demande[0] = id;
      m.demande[1] = debut + fait;
      m.demande[2] = voulu;
      Atomics.store(m.etat, 0, 1);
      Atomics.notify(m.etat, 0);
      while (Atomics.load(m.etat, 0) !== 2) {} // attente active : le fil principal ne peut pas dormir
      const lu = m.etat[1];
      sortie.set(m.donnees.subarray(0, lu), fait);
      Atomics.store(m.etat, 0, 0);
      fait += lu;
      if (lu < voulu) break; // fin du fichier
    }
    return fait === taille ? sortie : sortie.subarray(0, fait);
  };
}

// Cote worker : sert les demandes pour toujours ; `lire(id, debut, taille)` rend un Uint8Array.
export function servirLesTranches(m, lire) {
  for (;;) {
    const v = Atomics.load(m.etat, 0);
    if (v !== 1) {
      Atomics.wait(m.etat, 0, v);
      continue;
    }
    const octets = lire(m.demande[0], m.demande[1], m.demande[2]);
    m.donnees.set(octets);
    m.etat[1] = octets.length;
    Atomics.store(m.etat, 0, 2);
  }
}
