//! TSK-645 -- Talents du personnage recus du serveur (WotLK 3.3.5a).
//!
//! Le serveur n'envoie que des identifiants de `Talent.dbc` et un rang : rien
//! du nom, de l'icone ou de la grille, qui viennent du client
//! (`src/talent_catalog.rs`). Ce module ne fait que lire le fil.
//!
//! Forme du paquet relevee dans AzerothCore
//! (`Player::BuildPlayerTalentsInfoData`, `Player.cpp:14617`).

use crate::packet::Packet;

/// L'etat des talents d'un groupe de specialisation, tel que le serveur le
/// decrit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TalentGroup {
    /// `(id de Talent.dbc, rang)`. Le rang est **1-based** ici, comme celui
    /// que `GetTalentInfo` rend au FrameXML : le fil, lui, porte l'index du
    /// rang (0 = rang 1).
    pub talents: Vec<(u32, u32)>,
    /// Les six emplacements de glyphes, par `GlyphProperties.dbc` (0 = vide).
    pub glyphs: Vec<u16>,
    /// TSK-1347 : arbre principal (Cata : `TalentTab.ID`, 0 si aucun) ; toujours 0 en 3.3.5a.
    pub primary_tree: u32,
}

/// SMSG_TALENTS_INFO (0x4C0) pour le joueur.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TalentsInfo {
    pub unspent_points: u32,
    /// Nombre de groupes de specialisation (1 avant le double talent, 2 apres).
    pub group_count: u32,
    /// Groupe actif, **1-based** comme `GetActiveTalentGroup` cote FrameXML
    /// (le fil l'envoie 0-based).
    pub active_group: u32,
    pub groups: Vec<TalentGroup>,
}

/// SMSG_TALENTS_INFO (0x4C0) pour le familier (TSK-807) : `u8 = 1`, `u32 points libres`,
/// `u8 nombre de talents`, puis `u32 id` + `u8 index du rang` (`BuildPetTalentsInfoData`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TalentsFamilier {
    pub unspent_points: u32,
    /// `(id de Talent.dbc, rang)`, rang 1-based comme `GetTalentInfo`.
    pub talents: Vec<(u32, u32)>,
}

pub fn parse_talents_familier(packet: &Packet) -> Option<TalentsFamilier> {
    let mut cursor = packet.clone();
    if !cursor.has_remaining(6) || cursor.read_u8() != 1 {
        return None;
    }
    let unspent_points = cursor.read_u32();
    let compte = cursor.read_u8() as usize;
    let mut talents = Vec::new();
    for _ in 0..compte {
        if !cursor.has_remaining(5) {
            break;
        }
        let id = cursor.read_u32();
        talents.push((id, cursor.read_u8() as u32 + 1));
    }
    Some(TalentsFamilier { unspent_points, talents })
}

/// SMSG_TALENTS_INFO (0x4C0) : `u8 pour le familier`, puis, pour le joueur,
/// `u32 points libres`, `u8 nombre de groupes`, `u8 groupe actif`, puis pour
/// chaque groupe `u8 nombre de talents`, autant de `u32 id` + `u8 rang`, puis
/// `u8 nombre de glyphes` et autant de `u16`.
///
/// La variante familier a une forme differente (deux paquets, cf.
/// `BuildPetTalentsInfoData`) et n'alimente pas l'ecran des talents du
/// joueur : elle est ignoree plutot que lue de travers.
pub fn parse_talents_info(packet: &Packet) -> Option<TalentsInfo> {
    let mut cursor = packet.clone();
    if !cursor.has_remaining(1) {
        return None;
    }
    if cursor.read_u8() != 0 {
        return None;
    }
    if !cursor.has_remaining(6) {
        return None;
    }
    let unspent_points = cursor.read_u32();
    let group_count = cursor.read_u8() as u32;
    let active_group = cursor.read_u8() as u32 + 1;

    let mut groups = Vec::new();
    for _ in 0..group_count {
        if !cursor.has_remaining(1) {
            break;
        }
        let talent_count = cursor.read_u8() as usize;
        if !cursor.has_remaining(talent_count * 5 + 1) {
            break;
        }
        let talents = (0..talent_count)
            .map(|_| {
                let id = cursor.read_u32();
                // Le fil porte l'index du rang ; le FrameXML compte a partir
                // de un.
                (id, cursor.read_u8() as u32 + 1)
            })
            .collect();
        let glyph_count = cursor.read_u8() as usize;
        if !cursor.has_remaining(glyph_count * 2) {
            groups.push(TalentGroup { talents, glyphs: Vec::new(), primary_tree: 0 });
            break;
        }
        let glyphs = (0..glyph_count).map(|_| cursor.read_u16()).collect();
        groups.push(TalentGroup { talents, glyphs, primary_tree: 0 });
    }

    Some(TalentsInfo { unspent_points, group_count, active_group, groups })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::opcodes;

    /// Construit le paquet comme le serveur le construit
    /// (`BuildPlayerTalentsInfoData`), pour que ce qui est lu soit ce qui est
    /// envoye et non ce que la lecture suppose.
    fn paquet_du_serveur(pour_familier: bool) -> Packet {
        let mut p = Packet::new(opcodes::SMSG_TALENTS_INFO);
        p.write_u8(if pour_familier { 1 } else { 0 });
        p.write_u32(17); // points libres
        p.write_u8(2); // deux groupes de specialisation
        p.write_u8(1); // groupe actif : le second, 0-based sur le fil
        for glyphe_de_base in [100u16, 200] {
            p.write_u8(2); // deux talents
            p.write_u32(1234);
            p.write_u8(0); // rang 1 sur le fil : index zero
            p.write_u32(5678);
            p.write_u8(4); // rang 5
            p.write_u8(6); // six emplacements de glyphes
            for i in 0..6u16 {
                p.write_u16(if i == 0 { glyphe_de_base } else { 0 });
            }
        }
        p
    }

    #[test]
    fn le_paquet_du_serveur_se_relit_entier() {
        let info = parse_talents_info(&paquet_du_serveur(false)).expect("paquet joueur");
        assert_eq!(info.unspent_points, 17);
        assert_eq!(info.group_count, 2);
        // Le groupe actif compte a partir de un, comme cote FrameXML.
        assert_eq!(info.active_group, 2);
        assert_eq!(info.groups.len(), 2);
        assert_eq!(info.groups[0].talents, vec![(1234, 1), (5678, 5)]);
        assert_eq!(info.groups[0].glyphs, vec![100, 0, 0, 0, 0, 0]);
        assert_eq!(info.groups[1].glyphs[0], 200);
    }

    /// La variante familier n'a pas cette forme : la lire comme celle du
    /// joueur donnerait des points et des rangs plausibles et faux.
    #[test]
    fn la_variante_familier_est_ignoree() {
        assert_eq!(parse_talents_info(&paquet_du_serveur(true)), None);
    }

    #[test]
    fn la_variante_familier_se_lit_a_part() {
        let mut p = Packet::new(opcodes::SMSG_TALENTS_INFO);
        p.write_u8(1);
        p.write_u32(3);
        p.write_u8(2);
        p.write_u32(411);
        p.write_u8(0);
        p.write_u32(412);
        p.write_u8(2);
        let t = parse_talents_familier(&p).expect("paquet familier");
        assert_eq!(t, TalentsFamilier { unspent_points: 3, talents: vec![(411, 1), (412, 3)] });
        assert_eq!(parse_talents_familier(&paquet_du_serveur(false)), None);
        // Sans familier le serveur envoie zero point et zero talent.
        let mut vide = Packet::new(opcodes::SMSG_TALENTS_INFO);
        vide.write_u8(1);
        vide.write_u32(0);
        vide.write_u8(0);
        assert_eq!(parse_talents_familier(&vide), Some(TalentsFamilier::default()));
    }

    /// Un paquet tronque ne doit rien inventer : ce qui a ete lu entierement
    /// reste, le reste est abandonne.
    #[test]
    fn un_paquet_tronque_ne_fabrique_pas_de_talent() {
        let complet = paquet_du_serveur(false);
        let tronquer = |octets: usize| {
            let mut p = Packet::new(opcodes::SMSG_TALENTS_INFO);
            p.write_bytes(&complet.data[..complet.data.len() - octets]);
            parse_talents_info(&p).expect("en-tete lisible")
        };

        // Coupe dans la liste des talents du second groupe : le groupe entier
        // est laisse, pas rempli a moitie.
        let dans_les_talents = tronquer(20);
        assert_eq!(dans_les_talents.unspent_points, 17);
        assert_eq!(dans_les_talents.groups.len(), 1);

        // Coupe dans les glyphes : les talents lus restent, les glyphes
        // absents ne sont pas remplaces par des zeros.
        let dans_les_glyphes = tronquer(9);
        assert_eq!(dans_les_glyphes.groups.len(), 2);
        assert_eq!(dans_les_glyphes.groups[1].talents, vec![(1234, 1), (5678, 5)]);
        assert!(dans_les_glyphes.groups[1].glyphs.is_empty());
    }
}
