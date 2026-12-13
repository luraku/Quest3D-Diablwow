//! TSK-737 -- reaction d'une creature envers le joueur, d'apres
//! `FactionTemplate.dbc` plutot que d'une liste de numeros ecrite a la main.
//!
//! Regle de MaNGOS/TrinityCore, du point de vue de la creature A vers le
//! joueur B : liste d'ennemis de A (par faction de B), liste d'amis, puis les
//! masques de groupes (`hostileMask`, `friendlyMask` contre `ourMask` de B).
//! Colonnes : 0 id, 1 faction, 3 ourMask, 4 friendlyMask, 5 hostileMask,
//! 6..10 ennemis, 10..14 amis.
//!
//! TSK-729 : le gabarit du joueur vient de son propre `UNIT_FIELD_FACTIONTEMPLATE`
//! (le modele de camp Humain/Orc ne sert plus qu'avant son arrivee) ; la reputation
//! du joueur (SMSG_INITIALIZE_FACTIONS / SET_FACTION_STANDING / SET_FACTION_ATWAR,
//! plus la reputation de base de `Faction.dbc` selon race et classe) decide pour les
//! factions a reputation, comme `Unit::GetFactionReactionTo` de TrinityCore.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::sync::OnceLock;

use quest3d_formats::dbc::DbcTable;

use crate::net_entities::UnitReaction;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModeleFaction {
    pub faction: u32,
    pub notre_masque: u32,
    pub masque_amis: u32,
    pub masque_ennemis: u32,
    pub ennemis: [u32; 4],
    pub amis: [u32; 4],
    /// TSK-729 : colonne 2 de `FactionTemplate.dbc` (0x2000 hostile par defaut).
    pub drapeaux: u32,
}

/// TSK-729 : `FACTION_TEMPLATE_FLAG_HOSTILE_BY_DEFAULT`.
const DRAPEAU_HOSTILE_PAR_DEFAUT: u32 = 0x2000;

/// TSK-729 : reputation d'une faction de `Faction.dbc` : son `ReputationListID`
/// et ses quatre bases selon les masques de race et de classe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReputationDeFaction {
    pub liste: Option<u32>,
    pub masques_race: [u32; 4],
    pub masques_classe: [u32; 4],
    pub bases: [i32; 4],
}

impl ReputationDeFaction {
    /// `ReputationMgr::GetBaseReputation` : la premiere base dont les masques couvrent le joueur.
    pub fn base(&self, race: u8, classe: u8) -> i32 {
        let masque_race = if race == 0 { 0 } else { 1u32 << (race - 1).min(31) };
        let masque_classe = if classe == 0 { 0 } else { 1u32 << (classe - 1).min(31) };
        for i in 0..4 {
            let (r, c) = (self.masques_race[i], self.masques_classe[i]);
            if (r & masque_race != 0 || (r == 0 && c != 0)) && (c & masque_classe != 0 || c == 0) {
                return self.bases[i];
            }
        }
        0
    }
}

/// TSK-729 : ce que le serveur a dit du joueur local.
#[derive(Debug, Clone, Default)]
pub struct ContexteJoueur {
    /// `UNIT_FIELD_FACTIONTEMPLATE` du joueur local.
    pub modele: Option<u32>,
    pub race: u8,
    pub classe: u8,
    /// Standings du serveur, indexes par `ReputationListID`.
    pub standings: Vec<quest3d_net::world::factions::FactionStanding>,
}

static FACTIONS: OnceLock<HashMap<u32, ReputationDeFaction>> = OnceLock::new();
static CONTEXTE: std::sync::RwLock<Option<ContexteJoueur>> = std::sync::RwLock::new(None);

/// TSK-729 : lit `Faction.dbc` (0 ID, 1 ReputationListID, 2..6 masques de race,
/// 6..10 masques de classe, 10..14 bases).
pub fn lire_factions(dbc: &[u8]) -> Option<HashMap<u32, ReputationDeFaction>> {
    let t = DbcTable::parse(dbc).ok()?;
    if t.field_count < 18 {
        return None;
    }
    let mut m = HashMap::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let quatre = |d: usize| [r.get_u32(d), r.get_u32(d + 1), r.get_u32(d + 2), r.get_u32(d + 3)];
        let liste = r.get_u32(1);
        let b = quatre(10);
        m.insert(
            r.get_u32(0),
            ReputationDeFaction {
                liste: (liste != u32::MAX).then_some(liste),
                masques_race: quatre(2),
                masques_classe: quatre(6),
                bases: [b[0] as i32, b[1] as i32, b[2] as i32, b[3] as i32],
            },
        );
    }
    Some(m)
}

pub fn installer_factions(table: HashMap<u32, ReputationDeFaction>) {
    let _ = FACTIONS.set(table);
}

/// TSK-729 : gabarit de faction du joueur local, recu dans ses champs.
pub fn poser_modele_joueur(modele: u32) {
    if let Ok(mut c) = CONTEXTE.write() {
        c.get_or_insert_with(Default::default).modele = Some(modele);
    }
}

/// TSK-729 : race, classe et standings du joueur local (systeme `synchroniser_reputation`).
pub fn poser_reputation(race: u8, classe: u8, standings: &[quest3d_net::world::factions::FactionStanding]) {
    if let Ok(mut c) = CONTEXTE.write() {
        let c = c.get_or_insert_with(Default::default);
        c.race = race;
        c.classe = classe;
        c.standings = standings.to_vec();
    }
}

/// TSK-729 : recopie les reputations du joueur dans le contexte de reaction quand elles changent.
pub fn synchroniser_reputation(
    reps: bevy::prelude::Res<crate::factions::PlayerReputations>,
    apparence: Option<bevy::prelude::Res<crate::net_movement::LocalPlayerAppearance>>,
) {
    use bevy::prelude::DetectChanges as _;
    let apparence_changee = apparence.as_ref().is_some_and(|a| a.is_changed());
    if !reps.is_changed() && !apparence_changee {
        return;
    }
    let (race, classe) = apparence.as_ref().map_or((0, 0), |a| (a.race, a.class));
    poser_reputation(race, classe, &reps.standings);
}

/// TSK-729 : rang de reputation (0 Hai .. 7 Exalte) du joueur aupres d'une faction suivie,
/// et son etat « en guerre ». `None` si la faction n'a pas de reputation ou si le serveur
/// n'a encore rien envoye.
pub fn rang_de_reputation(
    rep: &ReputationDeFaction,
    contexte: &ContexteJoueur,
) -> Option<(u8, bool)> {
    let liste = rep.liste?;
    let s = contexte.standings.get(liste as usize)?;
    let valeur = rep.base(contexte.race, contexte.classe).saturating_add(s.standing);
    let rang = quest3d_net::world::factions::standing_for(valeur).id.saturating_sub(1) as u8;
    Some((rang, s.flags & quest3d_net::world::factions::FACTION_FLAG_AT_WAR != 0))
}

/// TSK-729 : rang (0..7, `ReputationRank` du serveur) de l'unite envers le joueur :
/// reputation si la faction en a une (en guerre : neutre au plus), sinon les gabarits.
pub fn rang_entre(
    a: &ModeleFaction,
    joueur: &ModeleFaction,
    factions: Option<&HashMap<u32, ReputationDeFaction>>,
    contexte: Option<&ContexteJoueur>,
) -> u8 {
    if let (Some(rep), Some(ctx)) = (factions.and_then(|f| f.get(&a.faction)), contexte) {
        if let Some((rang, en_guerre)) = rang_de_reputation(rep, ctx) {
            // Vu du joueur, une faction en guerre est attaquable : hostile.
            return if en_guerre { rang.min(1) } else { rang };
        }
    }
    match reaction_entre(a, joueur) {
        UnitReaction::Hostile => 1,
        UnitReaction::Neutral => 3,
        UnitReaction::Friendly => 4,
    }
}

/// TSK-729 : rang -> reaction a trois valeurs (couleurs, ciblage) : Hai/Hostile hostiles,
/// Inamical/Neutre neutres, Amical et au-dela amicaux (`IsHostileTo`/`IsFriendlyTo`).
pub fn reaction_du_rang(rang: u8) -> UnitReaction {
    match rang {
        0 | 1 => UnitReaction::Hostile,
        2 | 3 => UnitReaction::Neutral,
        _ => UnitReaction::Friendly,
    }
}

static TABLE: OnceLock<HashMap<u32, ModeleFaction>> = OnceLock::new();

/// Modeles de joueur par camp : 1 = Humain (Alliance), 2 = Orc (Horde).
const MODELE_ALLIANCE: u32 = 1;
const MODELE_HORDE: u32 = 2;

pub fn lire(dbc: &[u8]) -> Option<HashMap<u32, ModeleFaction>> {
    let t = DbcTable::parse(dbc).ok()?;
    if t.field_count < 14 {
        return None;
    }
    let mut m = HashMap::new();
    for i in 0..t.record_count {
        let Some(r) = t.get_row_by_index(i) else { continue };
        let liste = |debut: usize| [r.get_u32(debut), r.get_u32(debut + 1), r.get_u32(debut + 2), r.get_u32(debut + 3)];
        m.insert(
            r.get_u32(0),
            ModeleFaction {
                faction: r.get_u32(1),
                notre_masque: r.get_u32(3),
                masque_amis: r.get_u32(4),
                masque_ennemis: r.get_u32(5),
                ennemis: liste(6),
                amis: liste(10),
                drapeaux: r.get_u32(2),
            },
        );
    }
    Some(m)
}

/// Installe la table (une fois par processus).
pub fn installer(table: HashMap<u32, ModeleFaction>) {
    let _ = TABLE.set(table);
}

/// Reaction de `a` envers `b` (`IsHostileTo` puis `IsFriendlyTo` dans les deux sens,
/// puis `FACTION_TEMPLATE_FLAG_HOSTILE_BY_DEFAULT`, comme `GetFactionReactionTo`).
pub fn reaction_entre(a: &ModeleFaction, b: &ModeleFaction) -> UnitReaction {
    if a == b {
        return UnitReaction::Friendly;
    }
    if b.faction != 0 && a.ennemis.contains(&b.faction) {
        return UnitReaction::Hostile;
    }
    if b.faction != 0 && a.amis.contains(&b.faction) {
        return UnitReaction::Friendly;
    }
    if a.masque_ennemis & b.notre_masque != 0 {
        return UnitReaction::Hostile;
    }
    if a.masque_amis & b.notre_masque != 0 || a.notre_masque & b.masque_amis != 0 {
        return UnitReaction::Friendly;
    }
    // TSK-729 : `IsFriendlyTo` dans l'autre sens (b ami de a).
    let b_ennemi = a.faction != 0 && b.ennemis.contains(&a.faction);
    if !b_ennemi && a.faction != 0 && b.amis.contains(&a.faction) {
        return UnitReaction::Friendly;
    }
    if a.drapeaux & DRAPEAU_HOSTILE_PAR_DEFAUT != 0 {
        return UnitReaction::Hostile;
    }
    UnitReaction::Neutral
}

/// TSK-729 : gabarit du joueur : le sien (`UNIT_FIELD_FACTIONTEMPLATE`) s'il est connu,
/// sinon celui de son camp tant que ses champs ne sont pas arrives.
fn modele_du_joueur<'t>(table: &'t HashMap<u32, ModeleFaction>, contexte: Option<&ContexteJoueur>, joueur_horde: bool) -> Option<&'t ModeleFaction> {
    contexte
        .and_then(|c| c.modele)
        .and_then(|m| table.get(&m))
        .or_else(|| table.get(&if joueur_horde { MODELE_HORDE } else { MODELE_ALLIANCE }))
}

/// TSK-729 : rang de reputation (0..7) de l'unite envers le joueur local. `None` si la
/// table n'est pas chargee ou si le modele est inconnu.
pub fn rang_vers_joueur(modele_unite: u32, joueur_horde: bool) -> Option<u8> {
    let table = TABLE.get()?;
    let a = table.get(&modele_unite)?;
    let garde = CONTEXTE.read().ok();
    let contexte = garde.as_ref().and_then(|g| g.as_ref());
    let b = modele_du_joueur(table, contexte, joueur_horde)?;
    Some(rang_entre(a, b, FACTIONS.get(), contexte))
}

/// `None` si la table n'est pas chargee ou si le modele est inconnu : l'appelant
/// retombe alors sur sa regle de secours.
pub fn reaction_vers_joueur(modele_unite: u32, joueur_horde: bool) -> Option<UnitReaction> {
    rang_vers_joueur(modele_unite, joueur_horde).map(reaction_du_rang)
}

/// TSK-727 : faction (`Faction.dbc`) d'un gabarit, pour la reputation du joueur (`UnitReaction`).
pub fn faction_du_modele(modele: u32) -> Option<u32> {
    TABLE.get()?.get(&modele).map(|m| m.faction).filter(|f| *f != 0)
}

/// TSK-727 : valeur de `UnitReaction` (2 hostile, 4 neutre, 5 amical) d'une reaction de gabarit,
/// comme `REP_HOSTILE`, `REP_NEUTRAL`, `REP_FRIENDLY` du serveur plus un.
pub fn valeur_lua(reaction: UnitReaction) -> u8 {
    match reaction {
        UnitReaction::Hostile => 2,
        UnitReaction::Neutral => 4,
        UnitReaction::Friendly => 5,
    }
}

/// TSK-727 : reaction d'une unite envers le joueur pour `UnitReaction` : le gabarit de faction
/// d'abord (`FactionTemplate.dbc`), sinon la regle de `NameplateStats::reaction`.
pub fn reaction_lua(stats: &crate::net_entities::NameplateStats, joueur_horde: bool) -> u8 {
    // TSK-729 : le rang exact (1 Hai .. 8 Exalte) quand le gabarit est connu.
    if let Some(rang) = stats.faction_template.and_then(|f| rang_vers_joueur(f, joueur_horde)) {
        return rang + 1;
    }
    let r = stats.faction_template.and_then(|f| reaction_vers_joueur(f, joueur_horde)).unwrap_or_else(|| stats.reaction(joueur_horde));
    valeur_lua(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modele(faction: u32, notre: u32, amis: u32, ennemis: u32) -> ModeleFaction {
        ModeleFaction { faction, notre_masque: notre, masque_amis: amis, masque_ennemis: ennemis, ..Default::default() }
    }

    /// Joueur Alliance : groupe 2 ; un monstre (groupe 8) hostile au groupe 2 ;
    /// un garde (groupe 2) ami du groupe 2 ; un lapin sans masque : neutre.
    #[test]
    fn les_masques_donnent_la_reaction() {
        let joueur = modele(1, 2, 2, 12);
        assert_eq!(reaction_entre(&modele(100, 8, 8, 2), &joueur), UnitReaction::Hostile);
        assert_eq!(reaction_entre(&modele(101, 2, 2, 12), &joueur), UnitReaction::Friendly);
        assert_eq!(reaction_entre(&modele(102, 0, 0, 0), &joueur), UnitReaction::Neutral);
        // TSK-727 : la valeur de `UnitReaction` du FrameXML.
        assert_eq!(valeur_lua(UnitReaction::Hostile), 2);
        assert_eq!(valeur_lua(UnitReaction::Neutral), 4);
        assert_eq!(valeur_lua(UnitReaction::Friendly), 5);
    }

    /// La liste d'ennemis prime sur les masques, celle d'amis aussi.
    #[test]
    fn les_listes_priment_sur_les_masques() {
        let joueur = modele(1, 2, 2, 12);
        let mut a = modele(100, 8, 2, 0); // masque ami du groupe 2
        a.ennemis[0] = 1;
        assert_eq!(reaction_entre(&a, &joueur), UnitReaction::Hostile);
        let mut b = modele(101, 8, 0, 2); // masque ennemi du groupe 2
        b.amis[2] = 1;
        assert_eq!(reaction_entre(&b, &joueur), UnitReaction::Friendly);
    }

    #[test]
    fn un_dbc_trop_court_ne_donne_rien() {
        assert!(lire(b"vide").is_none());
    }

    /// Sur le vrai `FactionTemplate.dbc` du client : Hurlevent (11) est ami de
    /// l'Alliance et hostile a la Horde, Orgrimmar (29) l'inverse.
    #[test]
    fn les_vraies_donnees_distinguent_les_camps() {
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let extras: Vec<_> = ["enUS", "frFR", "deDE", "esES", "ruRU"].iter().map(|l| dir.join(l)).filter(|d| d.est_dossier()).collect();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &extras) else { return };
        let Some(dbc) = mpq.read(r"DBFilesClient\FactionTemplate.dbc") else { return };
        let t = lire(&dbc).expect("FactionTemplate lisible");
        let (humain, orc) = (t[&MODELE_ALLIANCE], t[&MODELE_HORDE]);
        assert_eq!(reaction_entre(&t[&11], &humain), UnitReaction::Friendly, "Hurlevent / Alliance");
        assert_eq!(reaction_entre(&t[&11], &orc), UnitReaction::Hostile, "Hurlevent / Horde");
        assert_eq!(reaction_entre(&t[&29], &orc), UnitReaction::Friendly, "Orgrimmar / Horde");
        assert_eq!(reaction_entre(&t[&29], &humain), UnitReaction::Hostile, "Orgrimmar / Alliance");
    }

    /// TSK-729 : la reputation du joueur decide pour une faction suivie ; en guerre, hostile ;
    /// sans standing recu, les gabarits.
    #[test]
    fn tsk729_la_reputation_decide_de_la_reaction() {
        use quest3d_net::world::factions::{FactionStanding, FACTION_FLAG_AT_WAR};
        let joueur = modele(1, 2, 2, 12);
        let garde = modele(76, 4, 4, 2); // hostile au groupe 2 par les masques
        let mut factions = HashMap::new();
        // Base Hai (-42000) pour la race 1, 0 sinon.
        factions.insert(76, ReputationDeFaction { liste: Some(3), masques_race: [1, 0, 0, 0], masques_classe: [0; 4], bases: [-42000, 0, 0, 0] });
        let mut ctx = ContexteJoueur { modele: Some(1), race: 1, classe: 1, standings: vec![FactionStanding::default(); 4] };
        assert_eq!(rang_entre(&garde, &joueur, Some(&factions), Some(&ctx)), 0, "Hai");
        ctx.standings[3].standing = 42000 + 3000; // remonte a Amical
        assert_eq!(reaction_du_rang(rang_entre(&garde, &joueur, Some(&factions), Some(&ctx))), UnitReaction::Friendly);
        ctx.standings[3].flags = FACTION_FLAG_AT_WAR;
        assert_eq!(reaction_du_rang(rang_entre(&garde, &joueur, Some(&factions), Some(&ctx))), UnitReaction::Hostile, "en guerre");
        // Race 2 : base 0, neutre, standing -3500 : Hostile.
        let ctx2 = ContexteJoueur { modele: Some(1), race: 2, classe: 1, standings: vec![FactionStanding { flags: 0, standing: -3500 }; 4] };
        assert_eq!(rang_entre(&garde, &joueur, Some(&factions), Some(&ctx2)), 1);
        // Rien recu du serveur : les masques.
        let vide = ContexteJoueur::default();
        assert_eq!(rang_entre(&garde, &joueur, Some(&factions), Some(&vide)), 1);
        assert_eq!(rang_entre(&garde, &joueur, None, None), 1);
        // Hostile par defaut, et ami dans l'autre sens.
        let mut agressif = modele(500, 0, 0, 0);
        agressif.drapeaux = DRAPEAU_HOSTILE_PAR_DEFAUT;
        assert_eq!(reaction_entre(&agressif, &joueur), UnitReaction::Hostile);
        assert_eq!(reaction_entre(&modele(501, 2, 0, 0), &joueur), UnitReaction::Friendly, "joueur ami du groupe de l'unite");
    }

    /// TSK-729 : `UNIT_FIELD_FLAGS` interdit l'attaque (non attaquable, insensible aux joueurs,
    /// non selectionnable) meme quand la reaction est hostile ; un PNJ amical n'est jamais attaquable.
    #[test]
    fn tsk729_les_drapeaux_d_unite_interdisent_l_attaque() {
        let mut s = crate::net_entities::NameplateStats { level: Some(10), max_health: Some(200), ..Default::default() };
        assert!(s.attaquable(false), "creature sans gabarit ni service : hostile");
        for f in [0x2, 0x100, 0x0200_0000] {
            s.unit_flags = Some(f);
            assert!(!s.attaquable(false), "drapeau 0x{f:X}");
        }
        s.unit_flags = Some(0x8); // UNIT_FLAG_PVP_ATTACKABLE : n'interdit rien
        assert!(s.attaquable(false));
        s.is_vendor = true;
        s.unit_flags = None;
        assert!(!s.attaquable(false), "marchand amical");
    }

    /// TSK-729 : `Faction.dbc` du client : Orgrimmar (76) part a Hai pour un Humain guerrier,
    /// a une valeur positive pour un Orc guerrier ; Hurlevent (72) l'inverse.
    #[test]
    fn tsk729_les_bases_de_reputation_viennent_de_faction_dbc() {
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else { return };
        let extras: Vec<_> = ["enUS", "frFR", "deDE", "esES", "ruRU"].iter().map(|l| dir.join(l)).filter(|d| d.est_dossier()).collect();
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &extras) else { return };
        let Some(dbc) = mpq.read(r"DBFilesClient\Faction.dbc") else { return };
        let f = lire_factions(&dbc).expect("Faction.dbc lisible");
        let (orgrimmar, hurlevent) = (f[&76], f[&72]);
        assert!(orgrimmar.liste.is_some() && hurlevent.liste.is_some());
        assert_eq!(orgrimmar.base(1, 1), -42000, "Orgrimmar / Humain");
        assert!(orgrimmar.base(2, 1) >= 0, "Orgrimmar / Orc");
        assert_eq!(hurlevent.base(2, 1), -42000, "Hurlevent / Orc");
        assert!(hurlevent.base(1, 1) >= 0, "Hurlevent / Humain");
    }
}
