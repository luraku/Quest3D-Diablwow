//! TSK-982, TSK-1102 -- lecteur DB2 `WDC3`, `WDC4`, `WDC5` (Battle for Azeroth et suivants).
//!
//! Le resultat est rendu sous la forme du `DbcTable` classique (un u32 par colonne, bloc de
//! chaines) pour que les lecteurs existants servent tels quels. Un tableau occupe autant de
//! colonnes consecutives que d'elements, comme dans un WDBC ; `premiere_colonne[f]` donne la
//! colonne du champ `f` du fichier. Identifiants hors ligne (drapeau 0x04) : colonne 0.
//!
//! Couvert : les six stockages (aucun, bits, valeur commune, palette, palette en tableau, bits
//! signes), identifiants en liste ou en ligne, sections a lignes de taille variable (table de
//! decalages, chaines dans la ligne), copies de lignes, carte de relations (colonne ajoutee en
//! dernier, comme DBCD), sections chiffrees (cle TACT) remplies de zeros : ignorees avec un
//! avertissement dans `avertissements`.
//!
//! Sources : wowdev.wiki/DB2 (en-tetes `wdc3/4/5`, `field_storage_info`, ordre des blocs d'une
//! section) et DBCD (`DBCD.IO/Readers/WDC3Reader.cs`, `WDC5Reader.cs`) pour ce que le wiki ne
//! precise pas : identifiants chiffres de WDC4/5 places apres les donnees communes (pas dans la
//! section), palette WDC5 rangee « palettes simples puis palettes en tableau », decalage des
//! chaines calcule sur toutes les sections mises bout a bout, saut des sections chiffrees remplies
//! de zeros. WoWee `tools/db2_read.py` ne lit que `WDC1`, sans palette ni valeurs communes.
//!
//! Limites : sans schema, un champ chaine ne se reconnait pas. `parse` devine (champ 32 bits non
//! compresse dont la valeur tombe au debut d'une chaine) ; `parse_avec_chaines` recoit la liste
//! exacte. Les lignes de taille variable exigent cette liste des qu'elles portent une chaine (sinon
//! erreur explicite). Champs de 64 bits : seuls les 32 bits bas sont gardes.

use std::collections::HashMap;
use std::io;

const AUCUNE: u32 = 0;
const BITS: u32 = 1;
const COMMUNE: u32 = 2;
const PALETTE: u32 = 3;
const PALETTE_TABLEAU: u32 = 4;
const BITS_SIGNES: u32 = 5;

const DRAPEAU_DECALAGES: u16 = 0x01;
const DRAPEAU_LISTE_IDS: u16 = 0x04;

#[derive(Debug, Clone, Copy)]
struct Stockage {
    decalage_bits: u16,
    taille_bits: u16,
    taille_donnees: u32,
    genre: u32,
    v1: u32,
    v2: u32,
    v3: u32,
}

#[derive(Debug, Clone, Copy)]
struct Section {
    cle_tact: u64,
    offset_fichier: usize,
    nb_lignes: usize,
    taille_chaines: usize,
    fin_lignes: usize,
    taille_liste_ids: usize,
    taille_relations: usize,
    nb_decalages: usize,
    nb_copies: usize,
}

fn tronque(quoi: &str) -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, format!("DB2 tronque ({quoi})"))
}

fn invalide(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn u32_a(d: &[u8], o: usize) -> io::Result<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| tronque("u32"))
}

fn u16_a(d: &[u8], o: usize) -> io::Result<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| tronque("u16"))
}

fn bloc<'a>(d: &'a [u8], o: usize, n: usize, quoi: &str) -> io::Result<&'a [u8]> {
    d.get(o..o + n).ok_or_else(|| tronque(quoi))
}

fn u32s(b: &[u8]) -> impl Iterator<Item = u32> + '_ {
    b.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
}

/// Lit `taille` bits a partir du bit `decalage` d'une ligne (petit-boutiste, comme le client).
fn lire_bits(ligne: &[u8], decalage: usize, taille: usize) -> u64 {
    let mut v = 0u64;
    for i in 0..taille.min(64) {
        let bit = decalage + i;
        let octet = ligne.get(bit / 8).copied().unwrap_or(0);
        v |= u64::from((octet >> (bit % 8)) & 1) << i;
    }
    v
}

/// Contenu d'un DB2 converti en colonnes de u32.
pub struct Db2 {
    pub magic: [u8; 4],
    /// `WDC5` : numero de version et chaine de schema (« WowStatic_Patch_... ») ; 0 et vide avant.
    pub version: u32,
    pub schema: String,
    /// Nombre de colonnes de chaque ligne.
    pub field_count: usize,
    /// Colonne du premier element de chaque champ du fichier.
    pub premiere_colonne: Vec<usize>,
    /// Colonne de la cle etrangere (carte de relations), si le fichier en porte une.
    pub colonne_relation: Option<usize>,
    pub rows: Vec<Vec<u32>>,
    /// Identifiant de chaque ligne (meme ordre que `rows`).
    pub ids: Vec<u32>,
    pub string_block: Vec<u8>,
    /// Sections ignorees (chiffrees) et autres ecarts non bloquants.
    pub avertissements: Vec<String>,
}

struct Contexte<'a> {
    champs_taille: Vec<i16>,
    stockages: Vec<Stockage>,
    base_palette: Vec<usize>,
    palette: &'a [u8],
    communes: Vec<HashMap<u32, u32>>,
    chaines: Option<&'a [usize]>,
}

impl Contexte<'_> {
    /// Largeur en bits d'un element non compresse : `32 - size` du `field_structure`, sinon
    /// celle du stockage (DBCD fait de meme).
    fn largeur(&self, f: usize) -> usize {
        let b = 32 - i32::from(self.champs_taille[f]);
        if b > 0 { b as usize } else { self.largeur_index(f) }
    }

    /// Largeur des bits empaquetes et des index de palette (`bitpacking_size_bits`).
    fn largeur_index(&self, f: usize) -> usize {
        let st = &self.stockages[f];
        if st.v2 != 0 { st.v2 as usize } else { st.taille_bits as usize }
    }

    fn est_chaine(&self, f: usize) -> bool {
        self.chaines.is_some_and(|c| c.contains(&f)) && self.stockages[f].genre == AUCUNE
    }

    fn nb_elements(&self, f: usize) -> usize {
        let st = &self.stockages[f];
        match st.genre {
            AUCUNE if self.est_chaine(f) => (st.taille_bits as usize / 32).max(1),
            AUCUNE => (st.taille_bits as usize / self.largeur(f).max(1)).max(1),
            PALETTE_TABLEAU => st.v3.max(1) as usize,
            _ => 1,
        }
    }

    fn palette_u32(&self, f: usize, i: usize) -> io::Result<u32> {
        let o = self.base_palette[f] + i * 4;
        if o + 4 > self.base_palette[f] + self.stockages[f].taille_donnees as usize {
            return Err(invalide(format!("index de palette {i} hors du bloc du champ {f}")));
        }
        u32_a(self.palette, o)
    }

    /// Valeurs brutes d'un champ d'une ligne de taille fixe (avant resolution des chaines).
    fn valeurs(&self, f: usize, ligne: &[u8], id: u32, sortie: &mut Vec<u32>) -> io::Result<()> {
        let st = &self.stockages[f];
        let off = st.decalage_bits as usize;
        match st.genre {
            AUCUNE => {
                let w = self.largeur(f);
                for e in 0..self.nb_elements(f) {
                    sortie.push(lire_bits(ligne, off + e * w, w) as u32);
                }
            }
            BITS => sortie.push(lire_bits(ligne, off, self.largeur_index(f)) as u32),
            BITS_SIGNES => {
                let w = self.largeur_index(f);
                let v = lire_bits(ligne, off, w);
                let v = if w > 0 && w < 64 && (v >> (w - 1)) & 1 == 1 { v | (u64::MAX << w) } else { v };
                sortie.push(v as u32);
            }
            COMMUNE => sortie.push(self.communes[f].get(&id).copied().unwrap_or(st.v1)),
            PALETTE => {
                let i = lire_bits(ligne, off, self.largeur_index(f)) as usize;
                sortie.push(self.palette_u32(f, i)?);
            }
            PALETTE_TABLEAU => {
                let i = lire_bits(ligne, off, self.largeur_index(f)) as usize;
                let n = st.v3.max(1) as usize;
                for e in 0..n {
                    sortie.push(self.palette_u32(f, i * n + e)?);
                }
            }
            g => return Err(io::Error::new(io::ErrorKind::Unsupported, format!("stockage DB2 {g} inconnu (champ {f})"))),
        }
        Ok(())
    }

    /// Champs d'une ligne de taille variable : octets alignes, chaines terminees par un zero
    /// copiees dans `string_block`. Renvoie le nombre d'octets lus.
    fn ligne_variable(&self, octets: &[u8], sortie: &mut Vec<u32>, string_block: &mut Vec<u8>) -> io::Result<usize> {
        let mut c = 0usize;
        for f in 0..self.stockages.len() {
            if self.stockages[f].genre != AUCUNE {
                return Err(io::Error::new(io::ErrorKind::Unsupported, format!("ligne variable : champ {f} compresse (stockage {})", self.stockages[f].genre)));
            }
            let chaine = self.est_chaine(f);
            let w = self.largeur(f).div_ceil(8);
            for _ in 0..self.nb_elements(f) {
                if chaine {
                    let reste = octets.get(c..).unwrap_or(&[]);
                    let n = reste.iter().position(|&o| o == 0).ok_or_else(|| tronque("chaine dans la ligne"))?;
                    if n == 0 {
                        sortie.push(0);
                    } else {
                        sortie.push(string_block.len() as u32);
                        string_block.extend_from_slice(&reste[..=n]);
                    }
                    c += n + 1;
                } else {
                    sortie.push(lire_bits(octets, c * 8, (w * 8).min(32)) as u32);
                    c += w;
                }
            }
        }
        Ok(c)
    }
}

impl Db2 {
    /// Lecture sans schema : les champs chaines sont devines (voir l'en-tete du module).
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        Self::lire(data, None)
    }

    /// Lecture avec la liste exacte des champs chaines (indices des champs du fichier).
    pub fn parse_avec_chaines(data: &[u8], champs_chaines: &[usize]) -> io::Result<Self> {
        Self::lire(data, Some(champs_chaines))
    }

    fn lire(data: &[u8], chaines: Option<&[usize]>) -> io::Result<Self> {
        let magic: [u8; 4] = data.get(0..4).and_then(|m| m.try_into().ok()).ok_or_else(|| tronque("magic"))?;
        // WDC5 insere apres le magic un u32 de version et 128 octets de schema ; le reste est commun.
        let (version, schema, b) = match &magic {
            b"WDC3" | b"WDC4" => (0, String::new(), 4usize),
            b"WDC5" => {
                let brut = bloc(data, 8, 128, "chaine de schema WDC5")?;
                let fin = brut.iter().position(|&c| c == 0).unwrap_or(128);
                (u32_a(data, 4)?, String::from_utf8_lossy(&brut[..fin]).into_owned(), 136usize)
            }
            _ => return Err(invalide(format!("magic {} : WDC3, WDC4 ou WDC5 attendu", String::from_utf8_lossy(&magic)))),
        };
        let record_count = u32_a(data, b)? as usize;
        let field_count = u32_a(data, b + 4)? as usize;
        let record_size = u32_a(data, b + 8)? as usize;
        // b+12 string_table_size, b+16 table_hash, b+20 layout_hash, b+28 max_id, b+32 locale.
        let min_id = u32_a(data, b + 24)?;
        let flags = u16_a(data, b + 36)?;
        let id_index = u16_a(data, b + 38)? as usize;
        // b+40 total_field_count, b+44 bitpacked_data_offset, b+48 lookup_column_count.
        let field_storage_info_size = u32_a(data, b + 52)? as usize;
        let common_data_size = u32_a(data, b + 56)? as usize;
        let pallet_data_size = u32_a(data, b + 60)? as usize;
        let section_count = u32_a(data, b + 64)? as usize;
        let mut pos = b + 68;

        let mut sections = Vec::with_capacity(section_count);
        for _ in 0..section_count {
            sections.push(Section {
                cle_tact: u64::from_le_bytes(bloc(data, pos, 8, "section")?.try_into().unwrap()),
                offset_fichier: u32_a(data, pos + 8)? as usize,
                nb_lignes: u32_a(data, pos + 12)? as usize,
                taille_chaines: u32_a(data, pos + 16)? as usize,
                fin_lignes: u32_a(data, pos + 20)? as usize,
                taille_liste_ids: u32_a(data, pos + 24)? as usize,
                taille_relations: u32_a(data, pos + 28)? as usize,
                nb_decalages: u32_a(data, pos + 32)? as usize,
                nb_copies: u32_a(data, pos + 36)? as usize,
            });
            pos += 40;
        }
        let mut champs_taille = Vec::with_capacity(field_count);
        for _ in 0..field_count {
            champs_taille.push(u16_a(data, pos)? as i16);
            pos += 4;
        }
        if field_storage_info_size != field_count * 24 {
            return Err(invalide(format!("field_storage_info_size {field_storage_info_size} pour {field_count} champs")));
        }
        let mut stockages = Vec::with_capacity(field_count);
        for _ in 0..field_count {
            stockages.push(Stockage {
                decalage_bits: u16_a(data, pos)?,
                taille_bits: u16_a(data, pos + 2)?,
                taille_donnees: u32_a(data, pos + 4)?,
                genre: u32_a(data, pos + 8)?,
                v1: u32_a(data, pos + 12)?,
                v2: u32_a(data, pos + 16)?,
                v3: u32_a(data, pos + 20)?,
            });
            pos += 24;
        }
        let palette = bloc(data, pos, pallet_data_size, "palette")?;
        pos += pallet_data_size;
        let communes_brutes = bloc(data, pos, common_data_size, "donnees communes")?;
        pos += common_data_size;

        // Debut de chaque champ dans la palette : ordre des champs en WDC3/4 ; WDC5 range toutes
        // les palettes simples puis toutes les palettes en tableau (DBCD, « Fix pallet data order »).
        let mut base_palette = vec![0usize; field_count];
        let mut bp = 0usize;
        let passes: &[&[u32]] = if &magic == b"WDC5" { &[&[PALETTE], &[PALETTE_TABLEAU]] } else { &[&[PALETTE, PALETTE_TABLEAU]] };
        for genres in passes {
            for (f, st) in stockages.iter().enumerate() {
                if genres.contains(&st.genre) {
                    base_palette[f] = bp;
                    bp += st.taille_donnees as usize;
                }
            }
        }
        // Valeurs communes : paires (id, valeur) par champ, dans l'ordre des champs.
        let mut communes = vec![HashMap::new(); field_count];
        let mut bc = 0usize;
        for (f, st) in stockages.iter().enumerate() {
            if st.genre == COMMUNE {
                let n = st.taille_donnees as usize;
                let paires = communes_brutes.get(bc..bc + n).ok_or_else(|| tronque("donnees communes du champ"))?;
                let v: Vec<u32> = u32s(paires).collect();
                communes[f] = v.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect();
                bc += n;
            }
        }

        let mut avertissements = Vec::new();
        // WDC4/5 : identifiants chiffres de chaque section a cle TACT, apres les donnees communes.
        if &magic != b"WDC3" {
            for (i, s) in sections.iter().enumerate().filter(|(_, s)| s.cle_tact != 0) {
                let n = u32_a(data, pos)? as usize;
                pos += 4 + n * 4;
                avertissements.push(format!("section {i} : cle TACT {:016x}, {n} identifiants chiffres declares", s.cle_tact));
            }
        }

        let ctx = Contexte { champs_taille, stockages, base_palette, palette, communes, chaines };
        let variable = flags & DRAPEAU_DECALAGES != 0;
        let ids_hors_ligne = flags & DRAPEAU_LISTE_IDS != 0;

        // Colonnes : [id si hors ligne] + elements de chaque champ + [relation].
        let mut premiere_colonne = Vec::with_capacity(field_count);
        let mut col = usize::from(ids_hors_ligne);
        for f in 0..field_count {
            premiere_colonne.push(col);
            col += ctx.nb_elements(f);
        }
        let colonne_relation = sections.iter().any(|s| s.taille_relations > 0).then_some(col);
        let nb_colonnes = col + usize::from(colonne_relation.is_some());
        let colonne_id = if ids_hors_ligne { 0 } else { premiere_colonne.get(id_index).copied().unwrap_or(0) };

        // Bloc de chaines : un zero (chaine vide) puis les tables de toutes les sections bout a bout.
        let mut string_block: Vec<u8> = vec![0];
        if !variable {
            for s in &sections {
                string_block.extend_from_slice(bloc(data, s.offset_fichier + s.nb_lignes * record_size, s.taille_chaines, "chaines")?);
            }
        }

        let mut rows: Vec<Vec<u32>> = Vec::with_capacity(record_count);
        let mut ids: Vec<u32> = Vec::with_capacity(record_count);
        let mut copies: Vec<(u32, u32)> = Vec::new();
        let mut lignes_avant = 0usize;
        for (num, s) in sections.iter().enumerate() {
            let (lignes, apres_lignes) = if variable {
                (bloc(data, s.offset_fichier, s.fin_lignes.saturating_sub(s.offset_fichier), "lignes variables")?, s.fin_lignes)
            } else {
                let n = s.nb_lignes * record_size;
                (bloc(data, s.offset_fichier, n, "lignes")?, s.offset_fichier + n + s.taille_chaines)
            };
            // Section chiffree dont la cle manque : lignes remplies de zeros (meme regle que DBCD).
            if s.cle_tact != 0 && lignes.iter().all(|&o| o == 0) {
                let vide = if s.taille_liste_ids > 0 || s.nb_copies > 0 {
                    u32_a(data, apres_lignes)? == 0
                } else if s.nb_decalages > 0 {
                    u16_a(data, apres_lignes + 4)? == 0
                } else {
                    true
                };
                if vide {
                    avertissements.push(format!("section {num} chiffree (cle TACT {:016x}) : {} lignes ignorees", s.cle_tact, s.nb_lignes));
                    lignes_avant += s.nb_lignes;
                    continue;
                }
            }
            // Apres les lignes : ids, copies, decalages, relations, ids des decalages.
            let mut p = apres_lignes;
            let mut liste_ids: Vec<u32> = u32s(bloc(data, p, s.taille_liste_ids, "liste d'identifiants")?).collect();
            if !liste_ids.is_empty() && liste_ids.iter().all(|&i| i == 0) {
                liste_ids = (0..s.nb_lignes).map(|i| min_id + (lignes_avant + i) as u32).collect();
            }
            p += s.taille_liste_ids;
            let paires: Vec<u32> = u32s(bloc(data, p, s.nb_copies * 8, "table de copies")?).collect();
            copies.extend(paires.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).filter(|(dest, src)| dest != src));
            p += s.nb_copies * 8;
            let tailles: Vec<usize> = bloc(data, p, s.nb_decalages * 6, "table de decalages")?.as_chunks::<6>().0.iter().map(|c| u16::from_le_bytes([c[4], c[5]]) as usize).collect();
            p += s.nb_decalages * 6;
            let mut relations = HashMap::new();
            if s.taille_relations > 0 {
                let n = u32_a(data, p)? as usize;
                if 12 + n * 8 > s.taille_relations {
                    return Err(invalide(format!("carte de relations : {n} entrees pour {} octets", s.taille_relations)));
                }
                // { cle etrangere, index de la ligne dans la section }
                let v: Vec<u32> = u32s(bloc(data, p + 12, n * 8, "carte de relations")?).collect();
                relations = v.as_chunks::<2>().0.iter().map(|c| (c[1] as usize, c[0])).collect();
            }
            p += s.taille_relations;
            let ids_decalages: Vec<u32> = u32s(bloc(data, p, s.nb_decalages * 4, "identifiants des decalages")?).collect();
            if variable && s.nb_lignes > tailles.len() {
                return Err(invalide(format!("section {num} : {} lignes pour {} decalages", s.nb_lignes, tailles.len())));
            }

            let mut curseur = 0usize;
            for i in 0..s.nb_lignes {
                let mut sortie = Vec::with_capacity(nb_colonnes);
                if ids_hors_ligne {
                    sortie.push(0);
                }
                let id_liste = liste_ids.get(i).or(ids_decalages.get(i)).copied();
                let id = if variable {
                    // Lignes lues bout a bout (DBCD), chacune de la taille donnee par sa table.
                    let taille = tailles[i];
                    let octets = lignes.get(curseur..curseur + taille).ok_or_else(|| tronque("ligne variable"))?;
                    let lus = ctx.ligne_variable(octets, &mut sortie, &mut string_block)?;
                    // TSK-1349 : `ItemSparse` 4.4 aligne chaque ligne sur 8 octets (409 lus, 416 dans la table) ; un reste
                    // de zeros n'est que du remplissage, un reste non nul trahit un schema faux.
                    if lus > taille || octets[lus..].iter().any(|&o| o != 0) || taille - lus >= 8 {
                        return Err(invalide(format!("section {num}, ligne {i} : {taille} octets, {lus} lus ; champs chaines a preciser (parse_avec_chaines)")));
                    }
                    curseur += taille;
                    id_liste.unwrap_or(sortie[colonne_id])
                } else {
                    let ligne = &lignes[i * record_size..(i + 1) * record_size];
                    // L'identifiant d'abord : les valeurs communes sont indexees par lui.
                    let id = match id_liste {
                        Some(id) => id,
                        None => {
                            let mut v = Vec::new();
                            ctx.valeurs(id_index, ligne, 0, &mut v)?;
                            v[0]
                        }
                    };
                    // Une chaine vaut la distance depuis son champ, sur toutes les sections mises
                    // bout a bout : lignes de toutes les sections, puis leurs tables de chaines (DBCD).
                    let decalage_ligne = ((lignes_avant + i) * record_size) as i64 - (record_count * record_size) as i64;
                    for f in 0..field_count {
                        let debut = sortie.len();
                        ctx.valeurs(f, ligne, id, &mut sortie)?;
                        let candidat = if ctx.chaines.is_some() { ctx.est_chaine(f) } else { ctx.stockages[f].genre == AUCUNE && ctx.largeur(f) == 32 };
                        if !candidat {
                            continue;
                        }
                        for (e, v) in sortie[debut..].iter_mut().enumerate().filter(|(_, v)| **v != 0) {
                            let octet_champ = (ctx.stockages[f].decalage_bits as usize + e * 32) / 8;
                            let idx = decalage_ligne + octet_champ as i64 + i64::from(*v);
                            let dans_bloc = idx >= 0 && (idx as usize) + 1 < string_block.len();
                            if ctx.chaines.is_some() {
                                *v = if dans_bloc { idx as u32 + 1 } else { 0 };
                            } else if dans_bloc && string_block[idx as usize] == 0 {
                                // Devinette : la valeur tombe au debut d'une chaine (octet precedent nul).
                                *v = idx as u32 + 1;
                            }
                        }
                    }
                    id
                };
                if ids_hors_ligne {
                    sortie[0] = id;
                }
                if colonne_relation.is_some() {
                    sortie.push(relations.get(&i).copied().unwrap_or(0));
                }
                ids.push(id);
                rows.push(sortie);
            }
            lignes_avant += s.nb_lignes;
        }

        // Copies de lignes : `dest` reprend le contenu de `src` (valeurs communes comprises : la
        // copie est une deduplication de lignes identiques), toutes sections confondues.
        if !copies.is_empty() {
            let index: HashMap<u32, usize> = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
            for (dest, src) in copies {
                let Some(&i) = index.get(&src) else {
                    avertissements.push(format!("copie {dest} <- {src} : ligne source absente"));
                    continue;
                };
                let mut l = rows[i].clone();
                l[colonne_id] = dest;
                rows.push(l);
                ids.push(dest);
            }
        }

        Ok(Self { magic, version, schema, field_count: nb_colonnes, premiere_colonne, colonne_relation, rows, ids, string_block, avertissements })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poser(l: &mut [u8], off: usize, w: usize, v: u64) {
        for i in 0..w {
            if (v >> i) & 1 == 1 {
                l[(off + i) / 8] |= 1 << ((off + i) % 8);
            }
        }
    }

    #[derive(Clone)]
    struct ChampT {
        taille: i16,
        offset_bits: u16,
        size_bits: u16,
        extra: u32,
        genre: u32,
        v: [u32; 3],
    }

    fn champ(taille: i16, offset_bits: u16, size_bits: u16, extra: u32, genre: u32, v: [u32; 3]) -> ChampT {
        ChampT { taille, offset_bits, size_bits, extra, genre, v }
    }

    #[derive(Default)]
    struct SectionT {
        tact: u64,
        lignes: Vec<u8>,
        nb_lignes: u32,
        chaines: Vec<u8>,
        ids: Vec<u32>,
        copies: Vec<(u32, u32)>,
        tailles: Vec<u16>,
        relations: Vec<(u32, u32)>,
        ids_decalages: Vec<u32>,
        ids_chiffres: Vec<u32>,
    }

    struct FichierT {
        magic: [u8; 4],
        flags: u16,
        id_index: u16,
        record_size: u32,
        champs: Vec<ChampT>,
        palette: Vec<u32>,
        commun: Vec<(u32, u32)>,
        sections: Vec<SectionT>,
    }

    /// Ecrit un DB2 selon wowdev.wiki/DB2 (en-tete, sections, champs, stockages, palette,
    /// donnees communes, identifiants chiffres WDC4/5, puis chaque section dans l'ordre :
    /// lignes, chaines, ids, copies, decalages, relations, ids des decalages).
    fn construire(f: &FichierT) -> Vec<u8> {
        let mut d = Vec::new();
        let p32 = |d: &mut Vec<u8>, v: u32| d.extend_from_slice(&v.to_le_bytes());
        d.extend_from_slice(&f.magic);
        if &f.magic == b"WDC5" {
            p32(&mut d, 5);
            let mut s = [0u8; 128];
            s[..21].copy_from_slice(b"WowStatic_Patch_4_4_2");
            d.extend_from_slice(&s);
        }
        let nb: u32 = f.sections.iter().map(|s| s.nb_lignes).sum();
        let tc: u32 = f.sections.iter().map(|s| s.chaines.len() as u32).sum();
        let n = f.champs.len() as u32;
        for v in [nb, n, f.record_size, tc, 0x1234, 0x5678, 1, 5000, 0] {
            p32(&mut d, v);
        }
        d.extend_from_slice(&f.flags.to_le_bytes());
        d.extend_from_slice(&f.id_index.to_le_bytes());
        for v in [n, 0, 0, n * 24, f.commun.len() as u32 * 8, f.palette.len() as u32 * 4, f.sections.len() as u32] {
            p32(&mut d, v);
        }
        let entetes = d.len();
        d.resize(d.len() + 40 * f.sections.len(), 0);
        for c in &f.champs {
            d.extend_from_slice(&(c.taille as u16).to_le_bytes());
            d.extend_from_slice(&(c.offset_bits / 8).to_le_bytes());
        }
        for c in &f.champs {
            d.extend_from_slice(&c.offset_bits.to_le_bytes());
            d.extend_from_slice(&c.size_bits.to_le_bytes());
            for v in [c.extra, c.genre, c.v[0], c.v[1], c.v[2]] {
                p32(&mut d, v);
            }
        }
        for &v in &f.palette {
            p32(&mut d, v);
        }
        for &(id, v) in &f.commun {
            p32(&mut d, id);
            p32(&mut d, v);
        }
        if &f.magic != b"WDC3" {
            for s in f.sections.iter().filter(|s| s.tact != 0) {
                p32(&mut d, s.ids_chiffres.len() as u32);
                for &i in &s.ids_chiffres {
                    p32(&mut d, i);
                }
            }
        }
        for (k, s) in f.sections.iter().enumerate() {
            let debut = d.len() as u32;
            d.extend_from_slice(&s.lignes);
            let fin_lignes = d.len() as u32;
            d.extend_from_slice(&s.chaines);
            for &i in &s.ids {
                p32(&mut d, i);
            }
            for &(a, b) in &s.copies {
                p32(&mut d, a);
                p32(&mut d, b);
            }
            let mut o = debut;
            for &t in &s.tailles {
                p32(&mut d, o);
                d.extend_from_slice(&t.to_le_bytes());
                o += u32::from(t);
            }
            let taille_rel = if s.relations.is_empty() { 0 } else { 12 + 8 * s.relations.len() as u32 };
            if !s.relations.is_empty() {
                for v in [s.relations.len() as u32, 0, 0] {
                    p32(&mut d, v);
                }
                for &(cle, index) in &s.relations {
                    p32(&mut d, cle);
                    p32(&mut d, index);
                }
            }
            for &i in &s.ids_decalages {
                p32(&mut d, i);
            }
            let mut h = Vec::new();
            h.extend_from_slice(&s.tact.to_le_bytes());
            let fin = if s.tailles.is_empty() { 0 } else { fin_lignes };
            for v in [debut, s.nb_lignes, s.chaines.len() as u32, fin, s.ids.len() as u32 * 4, taille_rel, s.tailles.len() as u32, s.copies.len() as u32] {
                h.extend_from_slice(&v.to_le_bytes());
            }
            d[entetes + 40 * k..entetes + 40 * (k + 1)].copy_from_slice(&h);
        }
        d
    }

    /// WDC5 : les six stockages, un tableau, une chaine, liste d'ids, copie, relations.
    fn wdc5_compressions() -> Vec<u8> {
        let rs = 14usize;
        let champs = vec![
            champ(0, 0, 32, 0, AUCUNE, [0; 3]),               // f0 u32
            champ(0, 32, 32, 0, AUCUNE, [0; 3]),              // f1 chaine
            champ(0, 64, 10, 0, BITS, [0, 10, 0]),            // f2 bits
            champ(0, 74, 0, 8, COMMUNE, [42, 0, 0]),          // f3 commune
            champ(0, 74, 2, 12, PALETTE, [0, 2, 0]),          // f4 palette
            champ(0, 76, 1, 16, PALETTE_TABLEAU, [0, 1, 2]),  // f5 palette en tableau (2)
            champ(0, 77, 6, 0, BITS_SIGNES, [0, 6, 1]),       // f6 bits signes
            champ(0, 83, 2, 8, PALETTE, [0, 2, 0]),           // f7 palette
            champ(24, 88, 24, 0, AUCUNE, [0; 3]),             // f8 u8[3]
        ];
        // (f0, decalage chaine, f2, f4, f5, f6, f7, f8)
        let chaines = b"\0Abc\0De\0".to_vec();
        let n = 3usize;
        let valeur_chaine = |r: usize, pos: usize| if pos == 0 { 0 } else { (n * rs - r * rs - 4 + pos) as u64 };
        #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
        let donnees: [(u64, usize, u64, u64, u64, i64, u64, [u64; 3]); 3] = [
            (100, 1, 513, 2, 1, -3, 1, [1, 2, 3]),
            (200, 5, 7, 0, 0, 31, 0, [4, 5, 6]),
            (300, 0, 1023, 1, 1, -32, 1, [7, 8, 9]),
        ];
        let mut lignes = vec![0u8; n * rs];
        for (r, &(a, s, b, p, pt, sg, p2, t)) in donnees.iter().enumerate() {
            let l = &mut lignes[r * rs..(r + 1) * rs];
            poser(l, 0, 32, a);
            poser(l, 32, 32, valeur_chaine(r, s));
            poser(l, 64, 10, b);
            poser(l, 74, 2, p);
            poser(l, 76, 1, pt);
            poser(l, 77, 6, (sg as u64) & 0x3f);
            poser(l, 83, 2, p2);
            for (e, v) in t.iter().enumerate() {
                poser(l, 88 + e * 8, 8, *v);
            }
        }
        construire(&FichierT {
            magic: *b"WDC5",
            flags: DRAPEAU_LISTE_IDS,
            id_index: 0,
            record_size: rs as u32,
            champs,
            // WDC5 : palettes simples (f4, f7) puis palettes en tableau (f5).
            palette: vec![1000, 2000, 3000, 70, 80, 5, 6, 7, 8],
            commun: vec![(11, 99)],
            sections: vec![SectionT {
                lignes,
                nb_lignes: 3,
                chaines,
                ids: vec![10, 11, 12],
                copies: vec![(20, 11)],
                relations: vec![(500, 0), (502, 2)],
                ..Default::default()
            }],
        })
    }

    fn verifier_compressions(t: &Db2) {
        assert_eq!(&t.magic, b"WDC5");
        assert_eq!(t.version, 5);
        assert_eq!(t.schema, "WowStatic_Patch_4_4_2");
        assert_eq!(t.premiere_colonne, vec![1, 2, 3, 4, 5, 6, 8, 9, 10]);
        assert_eq!(t.colonne_relation, Some(13));
        assert_eq!(t.field_count, 14);
        assert_eq!(t.ids, vec![10, 11, 12, 20]);
        let chaine = |o: u32| {
            let s = &t.string_block[o as usize..];
            String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0).unwrap()]).into_owned()
        };
        let attendu: [[u32; 14]; 3] = [
            [10, 100, 0, 513, 42, 3000, 7, 8, (-3i32) as u32, 80, 1, 2, 3, 500],
            [11, 200, 0, 7, 99, 1000, 5, 6, 31, 70, 4, 5, 6, 0],
            [12, 300, 0, 1023, 42, 2000, 7, 8, (-32i32) as u32, 80, 7, 8, 9, 502],
        ];
        for (r, a) in attendu.iter().enumerate() {
            let mut l = t.rows[r].clone();
            l[2] = 0;
            assert_eq!(&l[..], &a[..], "ligne {r}");
        }
        assert_eq!(chaine(t.rows[0][2]), "Abc");
        assert_eq!(chaine(t.rows[1][2]), "De");
        assert_eq!(t.rows[2][2], 0);
        // Copie 20 <- 11 : meme contenu, identifiant remplace.
        assert_eq!(t.rows[3][0], 20);
        assert_eq!(&t.rows[3][1..], &t.rows[1][1..]);
        assert!(t.avertissements.is_empty(), "{:?}", t.avertissements);
    }

    #[test]
    fn wdc5_six_stockages_tableau_chaine_copie_relation() {
        let d = wdc5_compressions();
        verifier_compressions(&Db2::parse_avec_chaines(&d, &[1]).expect("WDC5 avec schema"));
        // Sans schema, la devinette retrouve la meme chaine et laisse les entiers intacts.
        verifier_compressions(&Db2::parse(&d).expect("WDC5 sans schema"));
        let t = crate::dbc::DbcTable::parse_any(&d).expect("WDC5 par DbcTable");
        assert_eq!(t.record_count, 4);
        let l = t.get_row(20).expect("copie 20");
        assert_eq!(l.get_u32(1), 200);
        assert_eq!(l.get_string(2), "De");
        assert_eq!(l.get_u32(4), 99);
        assert_eq!(t.get_row(10).expect("id 10").get_i32(8), -3);
    }

    /// WDC5 a lignes de taille variable : table de decalages, chaine dans la ligne, u16, copie.
    fn wdc5_variable() -> Vec<u8> {
        let mut lignes = Vec::new();
        lignes.extend_from_slice(&1001u32.to_le_bytes());
        lignes.extend_from_slice(b"Elwynn\0");
        lignes.extend_from_slice(&12u16.to_le_bytes());
        lignes.extend_from_slice(&1002u32.to_le_bytes());
        lignes.extend_from_slice(b"\0");
        lignes.extend_from_slice(&34u16.to_le_bytes());
        construire(&FichierT {
            magic: *b"WDC5",
            flags: DRAPEAU_DECALAGES,
            id_index: 0,
            record_size: 10,
            champs: vec![champ(0, 0, 32, 0, AUCUNE, [0; 3]), champ(0, 32, 32, 0, AUCUNE, [0; 3]), champ(16, 64, 16, 0, AUCUNE, [0; 3])],
            palette: vec![],
            commun: vec![],
            sections: vec![SectionT {
                lignes,
                nb_lignes: 2,
                tailles: vec![13, 7],
                ids_decalages: vec![1001, 1002],
                copies: vec![(1003, 1001)],
                ..Default::default()
            }],
        })
    }

    #[test]
    fn wdc5_lignes_variables_table_de_decalages() {
        let d = wdc5_variable();
        let t = Db2::parse_avec_chaines(&d, &[1]).expect("lignes variables");
        assert_eq!(t.ids, vec![1001, 1002, 1003]);
        assert_eq!(t.rows[0][0], 1001);
        assert_eq!(t.rows[0][2], 12);
        assert_eq!(&t.string_block[t.rows[0][1] as usize..t.rows[0][1] as usize + 7], b"Elwynn\0");
        assert_eq!(t.rows[1], vec![1002, 0, 34]);
        assert_eq!(t.rows[2], t.rows[0].iter().map(|&v| if v == 1001 { 1003 } else { v }).collect::<Vec<_>>());
        // Sans schema, la chaine dans la ligne decale tout : refus explicite plutot que des valeurs fausses.
        let e = Db2::parse(&d).err().expect("refus sans schema");
        assert!(e.to_string().contains("parse_avec_chaines"), "{e}");
    }

    /// WDC4 : deux sections lisibles (chaines sur les tables mises bout a bout) et une section
    /// chiffree remplie de zeros, ignoree avec un avertissement.
    #[test]
    fn wdc4_sections_multiples_et_section_chiffree() {
        let rs = 8usize;
        let n = 3usize;
        let ligne = |r: usize, id_val: u32, pos: usize| {
            let mut l = id_val.to_le_bytes().to_vec();
            l.extend_from_slice(&((n * rs - r * rs - 4 + pos) as u32).to_le_bytes());
            l
        };
        let d = construire(&FichierT {
            magic: *b"WDC4",
            flags: DRAPEAU_LISTE_IDS,
            id_index: 0,
            record_size: rs as u32,
            champs: vec![champ(0, 0, 32, 0, AUCUNE, [0; 3]), champ(0, 32, 32, 0, AUCUNE, [0; 3])],
            palette: vec![],
            commun: vec![],
            sections: vec![
                SectionT { lignes: ligne(0, 7, 1), nb_lignes: 1, chaines: b"\0Aa\0".to_vec(), ids: vec![1], ..Default::default() },
                SectionT { lignes: ligne(1, 8, 5), nb_lignes: 1, chaines: b"\0Bbb\0".to_vec(), ids: vec![2], ..Default::default() },
                SectionT { tact: 0xDEAD_BEEF, lignes: vec![0; rs], nb_lignes: 1, ids_chiffres: vec![3], ..Default::default() },
            ],
        });
        let t = crate::dbc::DbcTable::parse_any(&d).expect("WDC4");
        assert_eq!(t.record_count, 2);
        assert_eq!(t.get_row(1).unwrap().get_u32(1), 7);
        assert_eq!(t.get_row(1).unwrap().get_string(2), "Aa");
        assert_eq!(t.get_row(2).unwrap().get_string(2), "Bbb");
        assert!(t.get_row(3).is_none());
        let w = Db2::parse(&d).unwrap();
        assert_eq!(w.avertissements.len(), 2, "{:?}", w.avertissements);
        assert!(w.avertissements[0].contains("1 identifiants chiffres"));
        assert!(w.avertissements[1].contains("section 2 chiffree (cle TACT 00000000deadbeef) : 1 lignes ignorees"));
    }

    /// Un WDC3 synthetique : une section, deux lignes de trois champs fixes (id en ligne, u32, chaine).
    fn wdc3_synthetique() -> Vec<u8> {
        let mut d = Vec::new();
        let record_size = 12u32;
        let chaines = b"\0Abc\0De\0";
        d.extend_from_slice(b"WDC3");
        for v in [2u32, 3, record_size, chaines.len() as u32, 0x1234, 0x5678, 1, 2, 0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&0u16.to_le_bytes()); // flags : ids en ligne (0x04 = liste d'ids)
        d.extend_from_slice(&0u16.to_le_bytes()); // id_index
        d.extend_from_slice(&3u32.to_le_bytes()); // total_field_count
        d.extend_from_slice(&0u32.to_le_bytes()); // bitpacked_data_offset
        d.extend_from_slice(&0u32.to_le_bytes()); // lookup_column_count
        d.extend_from_slice(&(3 * 24u32).to_le_bytes()); // field_storage_info_size
        d.extend_from_slice(&0u32.to_le_bytes()); // common_data_size
        d.extend_from_slice(&0u32.to_le_bytes()); // pallet_data_size
        d.extend_from_slice(&1u32.to_le_bytes()); // section_count
        let entete = d.len() + 40 + 3 * 4 + 3 * 24;
        // Section.
        d.extend_from_slice(&[0u8; 8]);
        for v in [entete as u32, 2, chaines.len() as u32, 0, 0, 0, 0, 0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        // field_structure : (size, position) ; size 0 = 32 bits.
        for (taille, position) in [(0u16, 0u16), (0, 4), (0, 8)] {
            d.extend_from_slice(&taille.to_le_bytes());
            d.extend_from_slice(&position.to_le_bytes());
        }
        // Stockages : genre 0, decalage en bits, taille 32.
        for (dec, taille) in [(0u16, 32u16), (32, 32), (64, 32)] {
            d.extend_from_slice(&dec.to_le_bytes());
            d.extend_from_slice(&taille.to_le_bytes());
            for v in [0u32, 0, 0, 0, 0] {
                d.extend_from_slice(&v.to_le_bytes());
            }
        }
        assert_eq!(d.len(), entete);
        // Lignes : chaine = offset depuis le champ (champ a +8 dans la ligne).
        // ligne 0 : champ chaine en position 8 ; chaines en position 24 ; "Abc" a +1 -> 24 + 1 - 8 = 17.
        for (id, v, s) in [(1u32, 100u32, 17u32), (2, 200, 24 + 5 - 20)] {
            d.extend_from_slice(&id.to_le_bytes());
            d.extend_from_slice(&v.to_le_bytes());
            d.extend_from_slice(&s.to_le_bytes());
        }
        d.extend_from_slice(chaines);
        d
    }

    #[test]
    fn wdc3_fixe_avec_chaines() {
        let d = wdc3_synthetique();
        let t = crate::dbc::DbcTable::parse_any(&d).expect("WDC3");
        assert_eq!(t.record_count, 2);
        let l = t.get_row(1).expect("id 1");
        assert_eq!(l.get_u32(1), 100);
        assert_eq!(l.get_string(2), "Abc");
        let l = t.get_row(2).expect("id 2");
        assert_eq!(l.get_u32(1), 200);
        assert_eq!(l.get_string(2), "De");
        assert_eq!(lire_bits(&[0b1011_0000, 0b0000_0001], 4, 5), 0b1_1011);
    }

    #[test]
    fn magic_inconnu_refuse() {
        let e = Db2::parse(b"WDC2\0\0\0\0").err().expect("WDC2 refuse");
        assert!(e.to_string().contains("WDC3, WDC4 ou WDC5"), "{e}");
    }
}
