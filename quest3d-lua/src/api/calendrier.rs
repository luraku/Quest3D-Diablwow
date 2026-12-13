//! TSK-668 -- API du calendrier du client (`Blizzard_Calendar`) : dates, grille des jours,
//! ouverture et creation d'evenements, invites et reponses.
//!
//! Tout vient du serveur (`SMSG_CALENDAR_*`). Un geste ne change rien d'autre que le brouillon :
//! il note une intention que l'hote envoie, et l'evenement ne bouge qu'a la reponse. Les
//! identifiants d'evenement et d'invitation sont ceux du serveur, jamais fabriques ici.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{
    CalendrierLua, ContenuCalendrierLua, EvenementOuvertLua, IntentionCalendrier as I, InviteCalendrierLua, LuaGameState,
};

/// Bit local (jamais envoye) : approbation automatique des inscriptions.
const AUTO_APPROBATION: u32 = 0x2000;
const VERROUILLE: u32 = 0x10;
const GUILDE: u32 = 0x400;
const SANS_INVITES: u32 = 0x40;
const MAX_INVITES: usize = 100;

const NOMS_DE_TYPE: [&str; 5] = ["Raid", "Donjon", "Joueur contre joueur", "Reunion", "Autre"];
const JETONS_DE_STATUT: [(u8, &str, &str); 7] = [
    (0, "CALENDAR_STATUS_INVITED", "Invite"),
    (1, "CALENDAR_STATUS_ACCEPTED", "Accepte"),
    (2, "CALENDAR_STATUS_DECLINED", "Refuse"),
    (3, "CALENDAR_STATUS_CONFIRMED", "Confirme"),
    (4, "CALENDAR_STATUS_OUT", "Absent"),
    (5, "CALENDAR_STATUS_STANDBY", "En reserve"),
    (8, "CALENDAR_STATUS_TENTATIVE", "Provisoire"),
];

/// Nombre de jours d'un mois (annee bissextile comprise).
pub fn jours_du_mois(annee: u32, mois: u32) -> u32 {
    match mois {
        2 if (annee.is_multiple_of(4) && !annee.is_multiple_of(100)) || annee.is_multiple_of(400) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Jour de la semaine, de 1 (dimanche) a 7 (samedi) : la convention de `CalendarGetDate`.
pub fn jour_de_semaine(annee: u32, mois: u32, jour: u32) -> u32 {
    const T: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let a = if mois < 3 { annee - 1 } else { annee };
    (a + a / 4 - a / 100 + a / 400 + T[(mois as usize).saturating_sub(1).min(11)] + jour) % 7 + 1
}

/// (annee, mois) a `decalage` mois de `(annee, mois)`.
fn decaler(annee: u32, mois: u32, decalage: i32) -> (u32, u32) {
    let n = annee as i32 * 12 + (mois as i32 - 1) + decalage;
    ((n.div_euclid(12)) as u32, (n.rem_euclid(12) + 1) as u32)
}

/// Mois affiche par la grille, `decalage` mois plus loin. Sans date du serveur : rien.
fn mois_de_la_grille(c: &CalendrierLua, decalage: i32) -> Option<(u32, u32)> {
    let (a, m, _) = c.aujourdhui?;
    Some(decaler(a, m, c.decalage_mois + decalage))
}

fn evenements_du_jour(c: &CalendrierLua, decalage: i32, jour: u32) -> Vec<&crate::state::EvenementCalendrierLua> {
    let Some((a, m)) = mois_de_la_grille(c, decalage) else { return Vec::new() };
    c.evenements.iter().filter(|e| (e.annee, e.mois, e.jour) == (a, m, jour)).collect()
}

/// TSK-816 : jours depuis le 1er janvier 1970 (calendrier gregorien, H. Hinnant `days_from_civil`).
pub fn jours_civils(annee: i64, mois: u32, jour: u32) -> i64 {
    let a = if mois <= 2 { annee - 1 } else { annee };
    let ere = a.div_euclid(400);
    let ae = a - ere * 400;
    let m = i64::from(mois);
    let ja = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(jour) - 1;
    let je = ae * 365 + ae / 4 - ae / 100 + ja;
    ere * 146_097 + je - 719_468
}

/// TSK-816 : inverse de [`jours_civils`] : (annee, mois, jour).
pub fn date_civile(jours: i64) -> (u32, u32, u32) {
    let z = jours + 719_468;
    let ere = z.div_euclid(146_097);
    let je = z - ere * 146_097;
    let ae = (je - je / 1460 + je / 36_524 - je / 146_096) / 365;
    let ja = je - (365 * ae + ae / 4 - ae / 100);
    let mp = (5 * ja + 2) / 153;
    let jour = (ja - (153 * mp + 2) / 5 + 1) as u32;
    let mois = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let annee = (ae + ere * 400 + i64::from(mois <= 2)) as u32;
    (annee, mois, jour)
}

/// TSK-816 : (annee, mois, jour, heure, minute) a `secondes` de cette date.
pub fn decaler_date(d: (u32, u32, u32, u32, u32), secondes: i64) -> (u32, u32, u32, u32, u32) {
    let minutes = (jours_civils(i64::from(d.0), d.1, d.2) * 1440 + i64::from(d.3) * 60 + i64::from(d.4)) + secondes.div_euclid(60);
    let (a, m, j) = date_civile(minutes.div_euclid(1440));
    let reste = minutes.rem_euclid(1440);
    (a, m, j, (reste / 60) as u32, (reste % 60) as u32)
}

/// TSK-816 : une fete, un verrou ou une remise de raid d'un jour de la grille, apres les evenements.
#[derive(Debug, Clone)]
enum Special<'a> {
    /// Fete, type de sequence (« START », « ONGOING », « END » ou vide), jour de la sequence, nombre de jours,
    /// heure et minute (le debut, le premier jour ; minuit ensuite).
    Fete(&'a crate::state::FeteCalendrierLua, &'static str, u32, u32, u32, u32),
    Raid(&'a crate::state::RaidCalendrierLua),
}

fn speciaux_du_jour(c: &CalendrierLua, decalage: i32, jour: u32) -> Vec<Special<'_>> {
    let Some((a, m)) = mois_de_la_grille(c, decalage) else { return Vec::new() };
    let aujourd = jours_civils(i64::from(a), m, jour);
    let mut v = Vec::new();
    for f in &c.fetes {
        let duree = i64::from(f.duree_minutes.max(1));
        let occurrence = f.debuts.iter().flat_map(|&(an, mo, jo, h, mi)| {
            // Annee 0 : la meme date chaque annee (celle d'avant d'abord, pour une fete a cheval sur le nouvel an).
            let annees: Vec<i64> = if an == 0 { vec![i64::from(a) - 1, i64::from(a)] } else { vec![i64::from(an)] };
            annees.into_iter().map(move |y| jours_civils(y, mo, jo) * 1440 + i64::from(h) * 60 + i64::from(mi))
        }).find(|debut| *debut < (aujourd + 1) * 1440 && debut + duree > aujourd * 1440);
        if let Some(debut) = occurrence {
            let premier = debut.div_euclid(1440);
            let dernier = (debut + duree - 1).div_euclid(1440);
            let sequence = match (premier == dernier, aujourd == premier, aujourd == dernier) {
                (true, _, _) => "",
                (_, true, _) => "START",
                (_, _, true) => "END",
                _ => "ONGOING",
            };
            let (h, mi) = if aujourd == premier { ((debut.rem_euclid(1440) / 60) as u32, (debut.rem_euclid(60)) as u32) } else { (0, 0) };
            v.push(Special::Fete(f, sequence, (aujourd - premier + 1) as u32, (dernier - premier + 1) as u32, h, mi));
        }
    }
    v.extend(c.raids.iter().filter(|r| (r.annee, r.mois, r.jour) == (a, m, jour)).map(Special::Raid));
    v
}

/// Le `i`-ieme special (de 1) d'un jour, apres ses evenements.
fn special(c: &CalendrierLua, decalage: i32, jour: u32, i: usize) -> Option<Special<'_>> {
    let n = evenements_du_jour(c, decalage, jour).len();
    speciaux_du_jour(c, decalage, jour).into_iter().nth(i.checked_sub(n + 1)?)
}

/// Nom de difficulte d'un raid (`RAID_DIFFICULTY1..4` du client).
fn difficulte_de_raid(lua: &Lua, difficulte: u32) -> String {
    let (cle, repli) = match difficulte {
        0 => ("RAID_DIFFICULTY1", "10 Player"),
        1 => ("RAID_DIFFICULTY2", "25 Player"),
        2 => ("RAID_DIFFICULTY3", "10 Player (Heroic)"),
        _ => ("RAID_DIFFICULTY4", "25 Player (Heroic)"),
    };
    lua.globals().get::<Option<String>>(cle).ok().flatten().unwrap_or_else(|| repli.to_string())
}

/// TSK-816 : textures d'un type d'evenement (1 raid, 2 donjon) : les donjons de `LFGDungeons.dbc` deja
/// recopies pour la recherche de donjons, par extension. (identifiant, nom, texture, extension, difficulte).
fn textures_du_type(s: &LuaGameState, type_lua: u32) -> Vec<(i32, String, String, u32, u32)> {
    let source: Vec<&crate::state::LfgDungeonData> = match type_lua {
        1 => s.lfg.raids.iter().filter(|d| d.id > 0 && !d.texture.is_empty()).collect(),
        2 => s.lfg.specific_dungeons.iter().filter(|d| d.id > 0 && !d.texture.is_empty() && matches!(d.type_id, 1 | 5)).collect(),
        _ => Vec::new(),
    };
    let mut v: Vec<_> = source.into_iter().map(|d| (d.id, d.name.clone(), d.texture.clone(), d.expansion_level, u32::from(d.type_id == 5) + d.difficulty)).collect();
    v.sort_by(|a, b| (a.3, a.4, a.1.as_str()).cmp(&(b.3, b.4, b.1.as_str())));
    v
}

fn type_de_calendrier(code: u8) -> &'static str {
    match code {
        1 => "GUILD_EVENT",
        2 => "GUILD_ANNOUNCEMENT",
        _ => "PLAYER",
    }
}

/// Droit de modifier l'evenement ouvert : un brouillon, son createur, ou un moderateur.
fn peut_editer(s: &LuaGameState, e: &EvenementOuvertLua) -> bool {
    e.brouillon
        || e.createur_guid == s.player.guid
        || e.invitations.iter().any(|i| i.guid == s.player.guid && i.rang >= 1)
}

fn contenu_de(e: &EvenementOuvertLua) -> ContenuCalendrierLua {
    ContenuCalendrierLua {
        titre: e.titre.clone(),
        description: e.description.clone(),
        genre: e.genre,
        repetition: e.repetition,
        max_invites: if e.max_invites == 0 { MAX_INVITES as u32 } else { e.max_invites },
        donjon: e.donjon,
        annee: e.annee,
        mois: e.mois,
        jour: e.jour,
        heure: e.heure,
        minute: e.minute,
        drapeaux: e.drapeaux & !AUTO_APPROBATION,
        invites: e.invitations.iter().map(|i| (i.guid, i.statut, i.rang)).collect(),
    }
}

fn pousser(st: &Arc<RwLock<LuaGameState>>, i: I) {
    let mut s = st.write();
    s.calendrier.action_en_cours = true;
    s.intentions_calendrier.push(i);
}

/// Modifie le brouillon ou l'evenement ouvert ; sans evenement, le geste est sans effet.
fn modifier(st: &Arc<RwLock<LuaGameState>>, f: impl FnOnce(&mut EvenementOuvertLua)) {
    if let Some(e) = st.write().calendrier.ouvert.as_mut() {
        f(e);
        e.modifie = true;
    }
}

/// Ordre de tri des invites : par nom, classe, statut ou niveau.
fn trier(e: &mut EvenementOuvertLua) {
    let (critere, inverse) = e.tri.clone();
    e.invitations.sort_by(|a, b| match critere.as_str() {
        "level" => a.niveau.cmp(&b.niveau),
        "class" => a.classe.cmp(&b.classe),
        "status" => a.statut.cmp(&b.statut),
        _ => a.nom.to_lowercase().cmp(&b.nom.to_lowercase()),
    });
    if inverse {
        e.invitations.reverse();
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // --- Dates : celles du serveur, jamais l'horloge du poste quand il a repondu ---
    let st = state.clone();
    g.set("CalendarGetDate", lua.create_function(move |lua, ()| {
        let s = st.read();
        if let Some((a, m, j)) = s.calendrier.aujourdhui {
            return Ok((jour_de_semaine(a, m, j), m, j, a));
        }
        let t: LuaTable = lua.eval_os_date()?;
        Ok((t.get::<u32>("wday")?, t.get::<u32>("month")?, t.get::<u32>("day")?, t.get::<u32>("year")?))
    })?)?;
    // Premier jour que le calendrier sait afficher (1er janvier 2004, un jeudi).
    g.set("CalendarGetMinDate", lua.create_function(|_, ()| Ok((5u32, 1u32, 1u32, 2004u32)))?)?;
    let st = state.clone();
    g.set("CalendarGetMaxCreateDate", lua.create_function(move |_, ()| {
        let (a, m, j) = st.read().calendrier.aujourdhui.unwrap_or((2026, 1, 1));
        Ok((jour_de_semaine(a + 1, m, j.min(jours_du_mois(a + 1, m))), m, j.min(jours_du_mois(a + 1, m)), a + 1))
    })?)?;
    // CalendarGetMonth(decalage) -> mois, annee, nombre de jours, premier jour de la semaine.
    let st = state.clone();
    g.set("CalendarGetMonth", lua.create_function(move |_, decalage: Option<i32>| {
        let s = st.read();
        let (a, m) = mois_de_la_grille(&s.calendrier, decalage.unwrap_or(0)).unwrap_or((2026, 1));
        Ok((m, a, jours_du_mois(a, m), jour_de_semaine(a, m, 1)))
    })?)?;
    let st = state.clone();
    g.set("CalendarSetMonth", lua.create_function(move |_, decalage: i32| {
        st.write().calendrier.decalage_mois += decalage;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarSetAbsMonth", lua.create_function(move |_, (mois, annee): (u32, u32)| {
        let mut s = st.write();
        if let Some((a, m, _)) = s.calendrier.aujourdhui {
            s.calendrier.decalage_mois = (annee as i32 * 12 + mois as i32) - (a as i32 * 12 + m as i32);
        }
        Ok(())
    })?)?;

    // --- Invitations en attente et ouverture du calendrier ---
    let st = state.clone();
    g.set("CalendarGetNumPendingInvites", lua.create_function(move |_, ()| Ok(st.read().calendrier.en_attente))?)?;
    let st = state.clone();
    g.set("OpenCalendar", lua.create_function(move |_, ()| {
        st.write().pending_calendrier = true;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarGetFirstPendingInvite", lua.create_function(move |_, (decalage, jour): (i32, u32)| {
        let s = st.read();
        // 0 quand rien n'est en attente : le client compare le resultat a zero.
        Ok(evenements_du_jour(&s.calendrier, decalage, jour).iter().position(|e| e.invitation != 0 && e.statut == Some(0)).map_or(0, |i| i as u32 + 1))
    })?)?;
    let st = state.clone();
    g.set("CalendarIsActionPending", lua.create_function(move |_, ()| Ok(st.read().calendrier.action_en_cours))?)?;

    // --- Grille des jours ---
    let st = state.clone();
    g.set("CalendarGetNumDayEvents", lua.create_function(move |_, (decalage, jour): (i32, u32)| {
        let s = st.read();
        Ok((evenements_du_jour(&s.calendrier, decalage, jour).len() + speciaux_du_jour(&s.calendrier, decalage, jour).len()) as u32)
    })?)?;
    // titre, heure, minute, type de calendrier, sequence, type d'evenement, texture, moderation, statut, invite par, difficulte, type d'invitation
    let st = state.clone();
    g.set("CalendarGetDayEvent", lua.create_function(move |lua, (decalage, jour, i): (i32, u32, usize)| {
        let s = st.read();
        let jour_evts = evenements_du_jour(&s.calendrier, decalage, jour);
        // TSK-816 : apres les evenements, les fetes puis les verrous et remises de raid (quinze valeurs).
        if i > jour_evts.len() {
            let Some(sp) = special(&s.calendrier, decalage, jour, i) else { return Ok(LuaMultiValue::new()) };
            let nil = LuaValue::Nil;
            let v = match sp {
                Special::Fete(f, sequence, indice, total, h, mi) => vec![
                    LuaValue::String(lua.create_string(&f.nom)?), h.into_lua(lua)?, mi.into_lua(lua)?,
                    LuaValue::String(lua.create_string("HOLIDAY")?), LuaValue::String(lua.create_string(sequence)?), 0u32.into_lua(lua)?,
                    LuaValue::String(lua.create_string(&f.texture)?), nil.clone(), nil.clone(), nil.clone(), 0u32.into_lua(lua)?, nil.clone(),
                    indice.into_lua(lua)?, total.into_lua(lua)?, LuaValue::String(lua.create_string("")?),
                ],
                Special::Raid(r) => vec![
                    LuaValue::String(lua.create_string(&r.nom)?), r.heure.into_lua(lua)?, r.minute.into_lua(lua)?,
                    LuaValue::String(lua.create_string(if r.reinitialisation { "RAID_RESET" } else { "RAID_LOCKOUT" })?),
                    LuaValue::String(lua.create_string("")?), 0u32.into_lua(lua)?, LuaValue::String(lua.create_string("")?),
                    nil.clone(), nil.clone(), nil.clone(), (r.difficulte + 1).into_lua(lua)?, nil.clone(), 1u32.into_lua(lua)?, 1u32.into_lua(lua)?,
                    LuaValue::String(lua.create_string(difficulte_de_raid(lua, r.difficulte))?),
                ],
            };
            return Ok(LuaMultiValue::from_vec(v));
        }
        let Some(e) = jour_evts.get(i.saturating_sub(1)) else { return Ok(LuaMultiValue::new()) };
        (
            e.titre.clone(), e.heure, e.minute, type_de_calendrier(e.calendrier).to_string(), String::new(), e.genre + 1,
            String::new(), e.rang as u32, e.statut.map(u32::from).unwrap_or(3), e.invite_par.clone(), 0u32, 1u32,
        )
            .into_lua_multi(lua)
    })?)?;
    // TSK-816 : fetes (`Holidays.dbc`, dates du serveur) et raids (verrous et remises du calendrier).
    // CalendarGetHolidayInfo(decalage, jour, i) -> nom, description, texture.
    let st = state.clone();
    g.set("CalendarGetHolidayInfo", lua.create_function(move |lua, (decalage, jour, i): (i32, u32, usize)| {
        let s = st.read();
        match special(&s.calendrier, decalage, jour, i) {
            Some(Special::Fete(f, ..)) => (f.nom.clone(), f.description.clone(), f.texture.clone()).into_lua_multi(lua),
            _ => Ok(LuaMultiValue::new()),
        }
    })?)?;
    // CalendarGetRaidInfo(decalage, jour, i) -> nom, type de calendrier, instance, heure, minute, difficulte, nom de difficulte.
    let st = state.clone();
    g.set("CalendarGetRaidInfo", lua.create_function(move |lua, (decalage, jour, i): (i32, u32, usize)| {
        let s = st.read();
        match special(&s.calendrier, decalage, jour, i) {
            Some(Special::Raid(r)) => (
                r.nom.clone(), if r.reinitialisation { "RAID_RESET" } else { "RAID_LOCKOUT" }, r.instance as f64, r.heure, r.minute,
                r.difficulte + 1, difficulte_de_raid(lua, r.difficulte),
            )
                .into_lua_multi(lua),
            _ => Ok(LuaMultiValue::new()),
        }
    })?)?;
    // CalendarGetDayEventSequenceInfo(decalage, jour, i) -> jour de la sequence, nombre de jours (fetes seulement).
    let st = state.clone();
    g.set("CalendarGetDayEventSequenceInfo", lua.create_function(move |lua, (decalage, jour, i): (i32, u32, usize)| {
        let s = st.read();
        match special(&s.calendrier, decalage, jour, i) {
            Some(Special::Fete(_, _, indice, total, ..)) => (indice, total).into_lua_multi(lua),
            _ => Ok(LuaMultiValue::new()),
        }
    })?)?;

    // --- Ouvrir, fermer, creer ---
    let st = state.clone();
    g.set("CalendarOpenEvent", lua.create_function(move |_, (decalage, jour, i): (i32, u32, usize)| {
        let mut s = st.write();
        // TSK-816 : une fete ou un raid s'ouvre sans le serveur ; l'hote annonce `CALENDAR_OPEN_EVENT` et son type.
        let genre = special(&s.calendrier, decalage, jour, i).map(|sp| match sp {
            Special::Fete(..) => "HOLIDAY",
            Special::Raid(r) if r.reinitialisation => "RAID_RESET",
            Special::Raid(_) => "RAID_LOCKOUT",
        });
        if let Some(genre) = genre {
            s.calendrier.ouvert = None;
            s.calendrier.special_ouvert = Some((decalage, jour, i));
            s.calendrier.special_a_annoncer = Some(genre.to_string());
            return Ok(());
        }
        let Some(e) = evenements_du_jour(&s.calendrier, decalage, jour).get(i.saturating_sub(1)).map(|e| (*e).clone()) else {
            return Ok(());
        };
        s.calendrier.ouvert = Some(EvenementOuvertLua {
            id: e.id,
            titre: e.titre.clone(),
            genre: e.genre as u8,
            annee: e.annee,
            mois: e.mois,
            jour: e.jour,
            heure: e.heure,
            minute: e.minute,
            createur_guid: e.createur_guid,
            createur: e.invite_par.clone(),
            calendrier: e.calendrier,
            ma_invitation: e.invitation,
            tri: ("name".into(), false),
            position: Some((decalage, jour, i)),
            ..Default::default()
        });
        s.calendrier.action_en_cours = true;
        s.intentions_calendrier.push(I::Evenement(e.id));
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarCloseEvent", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.calendrier.ouvert = None;
        s.calendrier.special_ouvert = None;
        Ok(())
    })?)?;
    // Un brouillon : la date du jour a la prochaine heure pleine, aucun invite.
    fn nouveau(s: &mut LuaGameState, drapeaux: u32, calendrier: u8, genre: u8) {
        let (a, m, j) = s.calendrier.aujourdhui.unwrap_or((2026, 1, 1));
        s.calendrier.ouvert = Some(EvenementOuvertLua {
            brouillon: true,
            genre,
            max_invites: MAX_INVITES as u32,
            donjon: 0,
            drapeaux,
            annee: a,
            mois: m,
            jour: j,
            heure: 12,
            createur: s.player.name.clone(),
            createur_guid: s.player.guid,
            calendrier,
            tri: ("name".into(), false),
            ..Default::default()
        });
    }
    let st = state.clone();
    g.set("CalendarNewEvent", lua.create_function(move |_, ()| {
        nouveau(&mut st.write(), 0, 0, 4);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarNewGuildEvent", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if s.guilde.dans_guilde {
            nouveau(&mut s, GUILDE, 1, 4);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarNewGuildAnnouncement", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if s.guilde.dans_guilde {
            nouveau(&mut s, GUILDE | SANS_INVITES, 2, 4);
        }
        Ok(())
    })?)?;
    // Les equipes d'arene n'ont pas d'evenement propre sur ce serveur (opcode d'equipe non pris en charge ici).
    g.set("CalendarNewArenaTeamEvent", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    let st = state.clone();
    g.set("CalendarGetEventIndex", lua.create_function(move |lua, ()| {
        let s = st.read();
        match s.calendrier.ouvert.as_ref().and_then(|e| e.position).or(s.calendrier.special_ouvert) {
            Some((d, j, i)) => (d, j, i as u32).into_lua_multi(lua),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;

    // --- Lecture de l'evenement ouvert ---
    let st = state.clone();
    g.set("CalendarGetEventInfo", lua.create_function(move |lua, ()| {
        let s = st.read();
        let Some(e) = s.calendrier.ouvert.as_ref() else { return Ok(LuaMultiValue::new()) };
        let pendant = !e.brouillon && e.ma_invitation != 0 && e.invitations.iter().any(|i| i.invitation == e.ma_invitation && i.statut == 0);
        let mon_statut = e.invitations.iter().find(|i| i.invitation == e.ma_invitation && e.ma_invitation != 0).map_or(0, |i| i.statut);
        // titre, texte, createur, type, repetition, taille, texture, date (jour de semaine, mois, jour, annee, heure, minute),
        // verrouillage de raid (six valeurs, non fournies par le serveur pour un evenement), verrouille, approbation, attente,
        // statut, type d'invitation, type de calendrier. Plus de douze valeurs : assemblees par blocs.
        // TSK-816 : l'identifiant de donjon redevient l'indice de sa texture (0 sans texture connue).
        let textures = textures_du_type(&s, e.genre as u32 + 1);
        let indice_texture = match textures.iter().position(|x| x.0 == e.donjon && e.donjon != 0) {
            Some(i) => i as i32 + 1,
            None if textures.is_empty() => e.donjon,
            None => 0,
        };
        let mut v = (
            e.titre.clone(), e.description.clone(), e.createur.clone(), e.genre as u32 + 1, e.repetition as u32 + 1, e.max_invites,
            indice_texture,
        )
            .into_lua_multi(lua)?
            .into_vec();
        v.extend((jour_de_semaine(e.annee, e.mois, e.jour), e.mois, e.jour, e.annee, e.heure, e.minute).into_lua_multi(lua)?.into_vec());
        v.extend((0u32, 0u32, 0u32, 0u32, 0u32, 0u32).into_lua_multi(lua)?.into_vec());
        v.extend(
            (e.drapeaux & VERROUILLE != 0, e.drapeaux & AUTO_APPROBATION != 0, pendant, mon_statut as u32, 1u32, type_de_calendrier(e.calendrier).to_string())
                .into_lua_multi(lua)?
                .into_vec(),
        );
        Ok(LuaMultiValue::from_vec(v))
    })?)?;
    let st = state.clone();
    g.set("CalendarEventGetCalendarType", lua.create_function(move |_, ()| {
        Ok(st.read().calendrier.ouvert.as_ref().map(|e| type_de_calendrier(e.calendrier).to_string()))
    })?)?;
    let st = state.clone();
    g.set("CalendarEventCanEdit", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.calendrier.ouvert.as_ref().is_some_and(|e| peut_editer(&s, e)))
    })?)?;
    let st = state.clone();
    g.set("CalendarCanAddEvent", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.calendrier.charge && s.calendrier.evenements.iter().filter(|e| e.createur_guid == s.player.guid).count() < 30)
    })?)?;
    let st = state.clone();
    g.set("CalendarCanSendInvite", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.calendrier.ouvert.as_ref().is_some_and(|e| peut_editer(&s, e) && e.drapeaux & VERROUILLE == 0 && e.invitations.len() < MAX_INVITES))
    })?)?;
    let st = state.clone();
    g.set("CalendarEventHaveSettingsChanged", lua.create_function(move |_, ()| {
        Ok(st.read().calendrier.ouvert.as_ref().is_some_and(|e| e.modifie))
    })?)?;
    let st = state.clone();
    g.set("CalendarEventHasPendingInvite", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.calendrier.ouvert.as_ref().is_some_and(|e| {
            !e.brouillon && e.ma_invitation != 0 && e.invitations.iter().any(|i| i.invitation == e.ma_invitation && i.statut == 0)
        }))
    })?)?;

    // --- Ecriture du brouillon ou de l'evenement ouvert ---
    let st = state.clone();
    g.set("CalendarEventSetTitle", lua.create_function(move |_, t: String| {
        modifier(&st, |e| e.titre = t.chars().take(31).collect());
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSetDescription", lua.create_function(move |_, t: String| {
        modifier(&st, |e| e.description = t.chars().take(255).collect());
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSetType", lua.create_function(move |_, t: u8| {
        if (1..=5).contains(&t) {
            modifier(&st, |e| e.genre = t - 1);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSetRepeatOption", lua.create_function(move |_, t: u8| {
        if (1..=4).contains(&t) {
            modifier(&st, |e| e.repetition = t - 1);
        }
        Ok(())
    })?)?;
    // TSK-816 : l'indice de texture (de 1, liste de `CalendarEventGetTextures`) devient l'identifiant du donjon
    // envoye au serveur ; hors liste, l'indice est garde tel quel.
    let st = state.clone();
    g.set("CalendarEventSetTextureID", lua.create_function(move |_, t: i32| {
        let id = {
            let s = st.read();
            let genre = s.calendrier.ouvert.as_ref().map_or(0, |e| u32::from(e.genre) + 1);
            usize::try_from(t - 1).ok().and_then(|i| textures_du_type(&s, genre).get(i).map(|x| x.0)).unwrap_or(t)
        };
        modifier(&st, |e| e.donjon = id);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSetDate", lua.create_function(move |_, (mois, jour, annee): (u32, u32, u32)| {
        if (1..=12).contains(&mois) && jour >= 1 && jour <= jours_du_mois(annee, mois) {
            modifier(&st, |e| (e.mois, e.jour, e.annee) = (mois, jour, annee));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSetTime", lua.create_function(move |_, (h, m): (u32, u32)| {
        if h < 24 && m < 60 {
            modifier(&st, |e| (e.heure, e.minute) = (h, m));
        }
        Ok(())
    })?)?;
    for (nom, bit, actif) in [
        ("CalendarEventSetLocked", VERROUILLE, true),
        ("CalendarEventClearLocked", VERROUILLE, false),
        ("CalendarEventSetAutoApprove", AUTO_APPROBATION, true),
        ("CalendarEventClearAutoApprove", AUTO_APPROBATION, false),
    ] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, ()| {
            modifier(&st, |e| if actif { e.drapeaux |= bit } else { e.drapeaux &= !bit });
            Ok(())
        })?)?;
    }

    // --- Envoi : creation, modification, suppression ---
    let st = state.clone();
    g.set("CalendarAddEvent", lua.create_function(move |_, ()| {
        let contenu = st.read().calendrier.ouvert.as_ref().filter(|e| e.brouillon).map(contenu_de);
        if let Some(contenu) = contenu {
            pousser(&st, I::Ecrire { existant: None, contenu });
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarUpdateEvent", lua.create_function(move |_, ()| {
        let a_envoyer = st.read().calendrier.ouvert.as_ref().filter(|e| !e.brouillon && e.id != 0).map(|e| (e.id, e.ma_invitation, contenu_de(e)));
        if let Some((id, invitation, contenu)) = a_envoyer {
            pousser(&st, I::Ecrire { existant: Some((id, invitation)), contenu });
            if let Some(e) = st.write().calendrier.ouvert.as_mut() {
                e.modifie = false;
            }
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarRemoveEvent", lua.create_function(move |_, ()| {
        let id = st.read().calendrier.ouvert.as_ref().filter(|e| !e.brouillon && e.id != 0).map(|e| e.id);
        if let Some(id) = id {
            pousser(&st, I::Supprimer(id));
        }
        Ok(())
    })?)?;

    // --- Invites ---
    let st = state.clone();
    g.set("CalendarEventGetNumInvites", lua.create_function(move |_, ()| {
        Ok(st.read().calendrier.ouvert.as_ref().map_or(0, |e| e.invitations.len() as u32))
    })?)?;
    // nom, niveau, classe, jeton de classe, statut, moderation, est la mienne, type d'invitation
    let st = state.clone();
    g.set("CalendarEventGetInvite", lua.create_function(move |lua, i: usize| {
        let s = st.read();
        let Some(inv) = s.calendrier.ouvert.as_ref().and_then(|e| e.invitations.get(i.saturating_sub(1))) else {
            return Ok(LuaMultiValue::new());
        };
        (
            inv.nom.clone(), inv.niveau, inv.classe.clone(), inv.jeton_classe.clone(), inv.statut as u32, inv.rang as u32,
            inv.guid == s.player.guid, 1u32,
        )
            .into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSelectInvite", lua.create_function(move |_, i: usize| {
        if let Some(e) = st.write().calendrier.ouvert.as_mut() {
            e.selection = i;
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventGetSelectedInvite", lua.create_function(move |_, ()| {
        Ok(st.read().calendrier.ouvert.as_ref().map(|e| e.selection).filter(|i| *i > 0))
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSortInvites", lua.create_function(move |_, (critere, inverse): (String, Option<bool>)| {
        if let Some(e) = st.write().calendrier.ouvert.as_mut() {
            e.tri = (critere, inverse.unwrap_or(false));
            trier(e);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventGetInviteSortCriterion", lua.create_function(move |_, ()| {
        Ok(st.read().calendrier.ouvert.as_ref().map_or(("name".to_string(), false), |e| e.tri.clone()))
    })?)?;
    // weekday, month, day, year, hour, minute de la reponse ; rien tant que l'invite n'a pas repondu.
    let st = state.clone();
    g.set("CalendarEventGetInviteResponseTime", lua.create_function(move |lua, i: usize| {
        let s = st.read();
        let Some((a, m, j, h, mn)) = s.calendrier.ouvert.as_ref().and_then(|e| e.invitations.get(i.saturating_sub(1))).and_then(|i| i.reponse) else {
            return Ok(LuaMultiValue::new());
        };
        (jour_de_semaine(a, m, j), m, j, a, h, mn).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("CalendarEventInvite", lua.create_function(move |_, nom: String| {
        let nom = nom.trim().to_string();
        let a_inviter = {
            let s = st.read();
            s.calendrier.ouvert.as_ref().filter(|e| !nom.is_empty() && e.invitations.len() < MAX_INVITES).map(|e| {
                (e.id, e.ma_invitation, e.brouillon, e.drapeaux & GUILDE != 0)
            })
        };
        if let Some((evenement, invitation, pre, guilde)) = a_inviter {
            pousser(&st, I::Inviter { evenement, invitation, nom, pre, guilde });
        }
        Ok(())
    })?)?;
    // Retirer un invite : un brouillon le retire sur place, un evenement existant le demande au serveur.
    let st = state.clone();
    g.set("CalendarEventRemoveInvite", lua.create_function(move |_, i: usize| {
        let action = {
            let mut s = st.write();
            let Some(e) = s.calendrier.ouvert.as_mut() else { return Ok(()) };
            let Some(pos) = i.checked_sub(1).filter(|p| *p < e.invitations.len()) else { return Ok(()) };
            if e.brouillon {
                e.invitations.remove(pos);
                None
            } else {
                let inv = &e.invitations[pos];
                Some(I::RetirerInvite { invite: inv.guid, invitation: inv.invitation, ma_invitation: e.ma_invitation, evenement: e.id })
            }
        };
        if let Some(a) = action {
            pousser(&st, a);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarEventSetStatus", lua.create_function(move |_, (i, statut): (usize, u8)| {
        let action = st.read().calendrier.ouvert.as_ref().and_then(|e| {
            let inv = e.invitations.get(i.checked_sub(1)?)?;
            Some(I::Statut { invite: inv.guid, evenement: e.id, invitation: inv.invitation, ma_invitation: e.ma_invitation, statut })
        });
        if let Some(a) = action {
            pousser(&st, a);
        }
        Ok(())
    })?)?;
    for (nom, rang) in [("CalendarEventSetModerator", 1u8), ("CalendarEventClearModerator", 0u8)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, i: usize| {
            let action = st.read().calendrier.ouvert.as_ref().and_then(|e| {
                let inv = e.invitations.get(i.checked_sub(1)?)?;
                Some(I::Moderateur { invite: inv.guid, evenement: e.id, invitation: inv.invitation, ma_invitation: e.ma_invitation, rang })
            });
            if let Some(a) = action {
                pousser(&st, a);
            }
            Ok(())
        })?)?;
    }

    // --- Ma reponse a l'evenement ouvert ---
    for (nom, statut) in [("CalendarEventAvailable", 1u8), ("CalendarEventDecline", 2u8), ("CalendarEventTentative", 8u8)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, ()| {
            let a = st.read().calendrier.ouvert.as_ref().filter(|e| !e.brouillon && e.id != 0).map(|e| (e.id, e.ma_invitation));
            if let Some((evenement, invitation)) = a {
                pousser(&st, I::Repondre { evenement, invitation, statut });
            }
            Ok(())
        })?)?;
    }
    let st = state.clone();
    g.set("CalendarEventSignUp", lua.create_function(move |_, ()| {
        let id = st.read().calendrier.ouvert.as_ref().filter(|e| !e.brouillon && e.id != 0).map(|e| e.id);
        if let Some(evenement) = id {
            pousser(&st, I::Inscrire { evenement, provisoire: false });
        }
        Ok(())
    })?)?;

    // --- Tables du client ---
    g.set("CalendarEventGetTypes", lua.create_function(|lua, ()| {
        LuaMultiValue::from_vec(NOMS_DE_TYPE.iter().map(|n| lua.create_string(n).map(LuaValue::String)).collect::<LuaResult<_>>()?)
            .into_lua_multi(lua)
    })?)?;
    // Le serveur ne cree que des evenements ponctuels (il ecrit toujours « jamais » en repetition).
    g.set("CalendarEventGetRepeatOptions", lua.create_function(|lua, ()| lua.create_string("Jamais")?.into_lua_multi(lua))?)?;
    // TSK-816 : CalendarEventGetTextures(type) -> (titre, texture, extension, nom de difficulte) par donjon ou raid,
    // de `LFGDungeons.dbc` (catalogue de la recherche de donjons).
    let st = state.clone();
    g.set("CalendarEventGetTextures", lua.create_function(move |lua, type_lua: Option<u32>| {
        let s = st.read();
        let mut v = Vec::new();
        for (_, nom, texture, extension, difficulte) in textures_du_type(&s, type_lua.unwrap_or(0)) {
            let nom_diff = match (type_lua, difficulte) {
                (Some(1), d) => difficulte_de_raid(lua, d),
                (_, 0) => String::new(),
                _ => lua.globals().get::<Option<String>>("PLAYER_DIFFICULTY2").ok().flatten().unwrap_or_else(|| "Heroic".into()),
            };
            v.push(LuaValue::String(lua.create_string(&nom)?));
            v.push(LuaValue::String(lua.create_string(&texture)?));
            v.push(extension.into_lua(lua)?);
            v.push(LuaValue::String(lua.create_string(&nom_diff)?));
        }
        Ok(LuaMultiValue::from_vec(v))
    })?)?;
    // Statuts qu'un organisateur peut poser, sous la forme (indice, nom, indice, nom...).
    g.set("CalendarEventGetStatusOptions", lua.create_function(|lua, _: LuaMultiValue| {
        let mut v: Vec<LuaValue> = Vec::new();
        for (indice, jeton, libelle) in JETONS_DE_STATUT {
            let nom = lua.globals().get::<Option<String>>(jeton).ok().flatten().unwrap_or_else(|| libelle.to_string());
            v.push(LuaValue::Integer(indice.into()));
            v.push(LuaValue::String(lua.create_string(&nom)?));
        }
        LuaMultiValue::from_vec(v).into_lua_multi(lua)
    })?)?;

    // --- Menu contextuel d'un jour de la grille ---
    let st = state.clone();
    g.set("CalendarContextSelectEvent", lua.create_function(move |_, (d, j, i): (i32, u32, usize)| {
        st.write().calendrier.contexte = Some((d, j, i));
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarContextGetEventIndex", lua.create_function(move |lua, ()| {
        match st.read().calendrier.contexte {
            Some((d, j, i)) => (d, j, i as u32).into_lua_multi(lua),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    /// L'evenement vise par le menu contextuel (copie, car la grille peut changer ensuite).
    fn cible(s: &LuaGameState) -> Option<crate::state::EvenementCalendrierLua> {
        let (d, j, i) = s.calendrier.contexte?;
        evenements_du_jour(&s.calendrier, d, j).get(i.checked_sub(1)?).map(|e| (*e).clone())
    }
    let st = state.clone();
    g.set("CalendarContextEventGetCalendarType", lua.create_function(move |_, ()| {
        Ok(cible(&st.read()).map(|e| type_de_calendrier(e.calendrier).to_string()))
    })?)?;
    let st = state.clone();
    g.set("CalendarContextEventCanEdit", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        Ok(cible(&s).is_some_and(|e| e.createur_guid == s.player.guid || e.rang >= 1))
    })?)?;
    // TSK-1000 : signaler l'evenement d'un autre joueur (`CMSG_CALENDAR_COMPLAIN`).
    let st = state.clone();
    g.set("CalendarContextEventCanComplain", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        Ok(cible(&s).is_some_and(|e| e.createur_guid != 0 && e.createur_guid != s.player.guid))
    })?)?;
    let st = state.clone();
    g.set("CalendarContextEventComplain", lua.create_function(move |_, _: LuaMultiValue| {
        let mut s = st.write();
        if let Some(e) = cible(&s).filter(|e| e.createur_guid != 0 && e.createur_guid != s.player.guid) {
            s.intentions_requete.push(crate::state::IntentionRequete::PlainteDeCalendrier { evenement: e.id, guid: e.createur_guid });
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarContextEventClipboard", lua.create_function(move |_, ()| Ok(st.read().calendrier.presse_papier.is_some()))?)?;
    let st = state.clone();
    g.set("CalendarContextEventCopy", lua.create_function(move |_, _: LuaMultiValue| {
        let mut s = st.write();
        s.calendrier.presse_papier = cible(&s).map(|e| (e.id, e.invitation));
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarContextEventPaste", lua.create_function(move |_, (decalage, jour): (i32, u32)| {
        let a = {
            let s = st.read();
            let Some((evenement, invitation)) = s.calendrier.presse_papier else { return Ok(()) };
            let Some((annee, mois)) = mois_de_la_grille(&s.calendrier, decalage) else { return Ok(()) };
            // L'heure d'origine est conservee ; sans elle, midi.
            let (heure, minute) = s.calendrier.evenements.iter().find(|e| e.id == evenement).map_or((12, 0), |e| (e.heure, e.minute));
            I::Copier { evenement, invitation, annee, mois, jour, heure, minute }
        };
        pousser(&st, a);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarContextEventRemove", lua.create_function(move |_, _: LuaMultiValue| {
        let id = cible(&st.read()).map(|e| e.id);
        if let Some(id) = id {
            pousser(&st, I::Supprimer(id));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarContextEventSignUp", lua.create_function(move |_, _: LuaMultiValue| {
        let id = cible(&st.read()).map(|e| e.id);
        if let Some(evenement) = id {
            pousser(&st, I::Inscrire { evenement, provisoire: false });
        }
        Ok(())
    })?)?;
    for (nom, statut) in [("CalendarContextInviteAvailable", 1u8), ("CalendarContextInviteDecline", 2u8), ("CalendarContextInviteTentative", 8u8)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, _: LuaMultiValue| {
            let a = cible(&st.read()).filter(|e| e.invitation != 0).map(|e| (e.id, e.invitation));
            if let Some((evenement, invitation)) = a {
                pousser(&st, I::Repondre { evenement, invitation, statut });
            }
            Ok(())
        })?)?;
    }
    // Retirer sa propre invitation = refuser : le serveur ne propose pas d'autre issue a un invite.
    let st = state.clone();
    g.set("CalendarContextInviteRemove", lua.create_function(move |_, _: LuaMultiValue| {
        let a = cible(&st.read()).filter(|e| e.invitation != 0).map(|e| (e.id, e.invitation));
        if let Some((evenement, invitation)) = a {
            pousser(&st, I::Repondre { evenement, invitation, statut: 2 });
        }
        Ok(())
    })?)?;

    // --- Invitations de masse et filtre de guilde : le serveur les gere par un autre circuit (non pris en charge) ---
    let st = state.clone();
    g.set("CalendarDefaultGuildFilter", lua.create_function(move |_, ()| {
        Ok((1u32, 80u32, st.read().guilde.rangs.len() as u32))
    })?)?;
    // TSK-1000 : invitations de masse (`CMSG_CALENDAR_GUILD_FILTER`, `CMSG_CALENDAR_ARENA_TEAM`) ; le
    // serveur repond par la liste des joueurs, que l'hote ajoute a l'evenement en cours d'ecriture.
    let st = state.clone();
    g.set("CalendarMassInviteGuild", lua.create_function(move |_, (min, max, rang): (Option<u32>, Option<u32>, Option<u32>)| {
        st.write().intentions_requete.push(crate::state::IntentionRequete::InvitesDeGuilde { niveau_min: min.unwrap_or(1), niveau_max: max.unwrap_or(80), rang_min: rang.unwrap_or(0) });
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CalendarMassInviteArenaTeam", lua.create_function(move |_, i: usize| {
        let mut s = st.write();
        if let Some(id) = i.checked_sub(1).and_then(|i| s.arena_teams.get(i)).and_then(|t| t.as_ref()).map(|t| t.team_id).filter(|id| *id != 0) {
            s.intentions_requete.push(crate::state::IntentionRequete::InvitesDEquipe(id));
        }
        Ok(())
    })?)?;
    Ok(())
}

/// Convertit un invite recu du serveur en entree de liste (utilise par l'hote).
pub fn invite_vide(guid: u64) -> InviteCalendrierLua {
    InviteCalendrierLua { guid, ..Default::default() }
}

trait DateDuPoste {
    fn eval_os_date(&self) -> LuaResult<LuaTable>;
}

impl DateDuPoste for Lua {
    /// Repli quand le serveur n'a pas encore donne la date : l'horloge du poste.
    fn eval_os_date(&self) -> LuaResult<LuaTable> {
        self.load("return os.date('*t')").eval()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::EvenementCalendrierLua;
    use crate::LuaEngine;

    fn moteur() -> LuaEngine {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.guid = 1;
            s.player.name = "Moi".into();
            s.calendrier = CalendrierLua {
                charge: true,
                aujourdhui: Some((2026, 12, 9)),
                evenements: vec![
                    EvenementCalendrierLua {
                        id: 10, titre: "Raid".into(), annee: 2027, mois: 1, jour: 3, heure: 20, minute: 30, invitation: 77,
                        statut: Some(0), createur_guid: 5, invite_par: "Toile".into(), ..Default::default()
                    },
                    EvenementCalendrierLua { id: 11, titre: "Le mien".into(), annee: 2026, mois: 12, jour: 3, createur_guid: 1, ..Default::default() },
                ],
                ..Default::default()
            };
        }
        e
    }

    /// TSK-816 : dates civiles aller-retour et decalage en secondes.
    #[test]
    fn tsk816_dates_civiles() {
        assert_eq!(jours_civils(1970, 1, 1), 0);
        assert_eq!(date_civile(jours_civils(2026, 2, 28) + 1), (2026, 3, 1));
        assert_eq!(date_civile(jours_civils(2028, 2, 28) + 1), (2028, 2, 29));
        assert_eq!(decaler_date((2026, 12, 31, 23, 30), 3600), (2027, 1, 1, 0, 30));
    }

    /// TSK-816 : une fete de trois jours (debut, en cours, fin), une fete annuelle a cheval sur l'annee, un
    /// verrou et une remise de raid passent dans la grille apres les evenements et s'ouvrent sans le serveur.
    #[test]
    fn tsk816_fetes_et_raids_dans_la_grille() {
        use crate::state::{FeteCalendrierLua, RaidCalendrierLua};
        let e = moteur();
        {
            let mut s = e.state.write();
            s.calendrier.fetes = vec![
                FeteCalendrierLua { id: 372, nom: "Brewfest".into(), description: "Biere".into(), texture: "Calendar_Brewfest".into(), debuts: vec![(2026, 12, 2, 10, 0)], duree_minutes: 3 * 1440 },
                FeteCalendrierLua { id: 141, nom: "Feast of Winter Veil".into(), texture: "Calendar_WinterVeil".into(), debuts: vec![(0, 12, 15, 6, 0)], duree_minutes: 18 * 1440, ..Default::default() },
            ];
            s.calendrier.raids = vec![
                RaidCalendrierLua { carte: 533, nom: "Naxxramas".into(), difficulte: 1, instance: 42, annee: 2026, mois: 12, jour: 3, heure: 7, minute: 0, ..Default::default() },
                RaidCalendrierLua { carte: 615, nom: "The Obsidian Sanctum".into(), reinitialisation: true, annee: 2026, mois: 12, jour: 3, heure: 7, ..Default::default() },
            ];
        }
        // Le 3 : l'evenement du joueur, puis Brewfest en cours, puis le verrou et la remise.
        let n: u32 = e.lua.load("return CalendarGetNumDayEvents(0, 3)").eval().unwrap();
        assert_eq!(n, 4);
        let (titre, genre, sequence, texture, indice, total): (String, String, String, String, u32, u32) = e
            .lua
            .load("local t, h, m, c, s, _, tex, _, _, _, _, _, i, n = CalendarGetDayEvent(0, 3, 2) return t, c, s, tex, i, n")
            .eval()
            .unwrap();
        assert_eq!((titre.as_str(), genre.as_str(), sequence.as_str(), texture.as_str(), indice, total), ("Brewfest", "HOLIDAY", "ONGOING", "Calendar_Brewfest", 2, 4));
        let (h, sequence): (u32, String) = e.lua.load("local _, h, _, _, s = CalendarGetDayEvent(0, 2, 1) return h, s").eval().unwrap();
        assert_eq!((h, sequence.as_str()), (10, "START"));
        let sequence: String = e.lua.load("local _, _, _, _, s = CalendarGetDayEvent(0, 5, 1) return s").eval().unwrap();
        assert_eq!(sequence, "END");
        let (nom, description, tex): (String, String, String) = e.lua.load("return CalendarGetHolidayInfo(0, 3, 2)").eval().unwrap();
        assert_eq!((nom.as_str(), description.as_str(), tex.as_str()), ("Brewfest", "Biere", "Calendar_Brewfest"));
        // Fete annuelle : le 1er janvier 2027 (mois suivant) est dans l'occurrence du 15 decembre 2026.
        let titre: String = e.lua.load("return (CalendarGetDayEvent(1, 1, 1))").eval().unwrap();
        assert_eq!(titre, "Feast of Winter Veil");
        let (nom, genre, id, h, diff, nom_diff): (String, String, f64, u32, u32, String) =
            e.lua.load("local n, c, id, h, _, d, dn = CalendarGetRaidInfo(0, 3, 3) return n, c, id, h, d, dn").eval().unwrap();
        assert_eq!((nom.as_str(), genre.as_str(), id, h, diff, nom_diff.as_str()), ("Naxxramas", "RAID_LOCKOUT", 42.0, 7, 2, "25 Player"));
        let genre: String = e.lua.load("local _, _, _, c = CalendarGetDayEvent(0, 3, 4) return c").eval().unwrap();
        assert_eq!(genre, "RAID_RESET");
        // Ouvrir la fete : pas d'ordre au serveur, l'hote annonce « HOLIDAY » ; l'indice reste lisible.
        e.lua.load("CalendarOpenEvent(0, 3, 2)").exec().unwrap();
        {
            let s = e.state.read();
            assert_eq!(s.calendrier.special_a_annoncer.as_deref(), Some("HOLIDAY"));
            assert!(s.intentions_calendrier.is_empty() && s.calendrier.ouvert.is_none());
        }
        let (d, j, i): (i32, u32, u32) = e.lua.load("return CalendarGetEventIndex()").eval().unwrap();
        assert_eq!((d, j, i), (0, 3, 2));
        let (nom,): (String,) = e.lua.load("return CalendarGetHolidayInfo(CalendarGetEventIndex())").eval().unwrap();
        assert_eq!(nom, "Brewfest");
        e.lua.load("CalendarCloseEvent()").exec().unwrap();
        assert!(e.state.read().calendrier.special_ouvert.is_none());
        // L'evenement du joueur garde l'indice 1 et s'ouvre toujours par le serveur.
        e.lua.load("CalendarOpenEvent(0, 3, 1)").exec().unwrap();
        assert_eq!(e.state.read().intentions_calendrier, vec![I::Evenement(11)]);
    }

    /// TSK-816 : textures des raids et donjons depuis le catalogue `LFGDungeons.dbc`, et l'indice choisi
    /// devient l'identifiant du donjon.
    #[test]
    fn tsk816_textures_des_donjons_et_raids() {
        use crate::state::LfgDungeonData;
        let e = moteur();
        {
            let mut s = e.state.write();
            s.lfg.raids = vec![
                LfgDungeonData { id: -4, name: "Raids".into(), ..Default::default() },
                LfgDungeonData { id: 159, name: "Naxxramas".into(), type_id: 2, texture: "Naxxramas".into(), expansion_level: 2, ..Default::default() },
                LfgDungeonData { id: 227, name: "Naxxramas".into(), type_id: 2, texture: "Naxxramas".into(), expansion_level: 2, difficulty: 1, ..Default::default() },
            ];
            s.lfg.specific_dungeons = vec![LfgDungeonData { id: 1, name: "Wailing Caverns".into(), type_id: 1, texture: "WailingCaverns".into(), ..Default::default() }];
        }
        let (n, titre, tex, ext, diff): (u32, String, String, u32, String) =
            e.lua.load("local t = {CalendarEventGetTextures(1)} return #t / 4, t[5], t[6], t[7], t[8]").eval().unwrap();
        assert_eq!((n, titre.as_str(), tex.as_str(), ext, diff.as_str()), (2, "Naxxramas", "Naxxramas", 2, "25 Player"));
        let n: u32 = e.lua.load("return select('#', CalendarEventGetTextures(2)) / 4").eval().unwrap();
        assert_eq!(n, 1);
        e.lua.load("CalendarNewEvent() CalendarEventSetType(1) CalendarEventSetTextureID(2)").exec().unwrap();
        assert_eq!(e.state.read().calendrier.ouvert.as_ref().map(|o| o.donjon), Some(227));
        let indice: i32 = e.lua.load("return select(7, CalendarGetEventInfo())").eval().unwrap();
        assert_eq!(indice, 2);
    }

    #[test]
    fn les_dates_viennent_du_serveur_avec_le_bon_jour_de_semaine() {
        let e = moteur();
        // Le 9 decembre 2026 est un mercredi : 4 en convention dimanche = 1.
        assert_eq!(e.lua.load("return CalendarGetDate()").eval::<(u32, u32, u32, u32)>().unwrap(), (4, 12, 9, 2026));
        assert_eq!(jour_de_semaine(2026, 12, 9), 4);
        // Decembre 2026 : 31 jours, commence un mardi (3).
        assert_eq!(e.lua.load("return CalendarGetMonth(0)").eval::<(u32, u32, u32, u32)>().unwrap(), (12, 2026, 31, 3));
        assert_eq!(e.lua.load("return CalendarGetMonth(1)").eval::<(u32, u32, u32, u32)>().unwrap(), (1, 2027, 31, 6));
        assert_eq!((jours_du_mois(2028, 2), jours_du_mois(2026, 2), jours_du_mois(1900, 2)), (29, 28, 28));
    }

    #[test]
    fn le_mois_affiche_se_deplace_et_la_grille_le_suit() {
        let e = moteur();
        // Janvier 2027 : trois jours dans la grille, le 3 porte le raid.
        e.lua.load("CalendarSetAbsMonth(1, 2027)").exec().unwrap();
        assert_eq!(e.state.read().calendrier.decalage_mois, 1);
        assert_eq!(e.lua.load("return CalendarGetNumDayEvents(0, 3)").eval::<u32>().unwrap(), 1);
        assert_eq!(e.lua.load("return CalendarGetNumDayEvents(-1, 3)").eval::<u32>().unwrap(), 1, "le decalage est relatif au mois affiche");
        let (titre, h, m): (String, u32, u32) = e.lua.load("local a,b,c = CalendarGetDayEvent(0, 3, 1) return a,b,c").eval().unwrap();
        assert_eq!((titre.as_str(), h, m), ("Raid", 20, 30));
        assert_eq!(e.lua.load("return CalendarGetFirstPendingInvite(0, 3)").eval::<u32>().unwrap(), 1);
        assert_eq!(e.lua.load("return CalendarGetFirstPendingInvite(0, 4)").eval::<u32>().unwrap(), 0, "rien en attente : zero, pas nil");
        e.lua.load("CalendarSetMonth(-1)").exec().unwrap();
        assert_eq!(e.state.read().calendrier.decalage_mois, 0);
    }

    #[test]
    fn creer_un_evenement_remplit_un_brouillon_puis_l_envoie_une_seule_fois() {
        let e = moteur();
        e.lua
            .load("CalendarNewEvent(); CalendarEventSetTitle('Soiree'); CalendarEventSetType(4); CalendarEventSetDate(12, 24, 2026); CalendarEventSetTime(21, 30); CalendarEventSetDate(2, 30, 2026); CalendarEventSetTime(25, 0)")
            .exec()
            .unwrap();
        let o = e.state.read().calendrier.ouvert.clone().unwrap();
        assert!(o.brouillon && o.modifie);
        assert_eq!((o.titre.as_str(), o.genre, o.mois, o.jour, o.annee, o.heure, o.minute), ("Soiree", 3, 12, 24, 2026, 21, 30), "date et heure invalides ignorees");
        assert_eq!(e.lua.load("local n = CalendarEventGetTypes() return n").eval::<String>().unwrap(), "Raid");
        e.lua.load("CalendarAddEvent()").exec().unwrap();
        let v = std::mem::take(&mut e.state.write().intentions_calendrier);
        assert_eq!(v.len(), 1);
        let I::Ecrire { existant: None, contenu } = &v[0] else { panic!("{v:?}") };
        assert_eq!((contenu.titre.as_str(), contenu.genre, contenu.mois, contenu.jour), ("Soiree", 3, 12, 24));
        assert!(e.state.read().calendrier.action_en_cours);
        // Sans brouillon, rien ne part.
        e.lua.load("CalendarCloseEvent(); CalendarAddEvent(); CalendarEventSetTitle('x')").exec().unwrap();
        assert!(e.state.read().intentions_calendrier.is_empty());
    }

    #[test]
    fn un_evenement_d_autrui_s_ouvre_se_repond_et_ne_s_edite_pas() {
        let e = moteur();
        e.lua.load("CalendarSetAbsMonth(1, 2027); CalendarOpenEvent(0, 3, 1)").exec().unwrap();
        assert_eq!(std::mem::take(&mut e.state.write().intentions_calendrier), vec![I::Evenement(10)]);
        {
            let mut s = e.state.write();
            let o = s.calendrier.ouvert.as_mut().unwrap();
            o.invitations = vec![
                InviteCalendrierLua { guid: 5, nom: "Toile".into(), niveau: 80, statut: 3, rang: 2, invitation: 1, ..Default::default() },
                InviteCalendrierLua { guid: 1, nom: "Moi".into(), niveau: 80, statut: 0, invitation: 77, ..Default::default() },
            ];
        }
        assert!(!e.lua.load("return CalendarEventCanEdit()").eval::<bool>().unwrap());
        assert!(e.lua.load("return CalendarEventHasPendingInvite()").eval::<bool>().unwrap());
        assert_eq!(e.lua.load("return CalendarEventGetNumInvites()").eval::<u32>().unwrap(), 2);
        let (nom, niveau, mienne): (String, u32, bool) = e.lua.load("local a,b,_,_,_,_,f = CalendarEventGetInvite(2) return a,b,f").eval().unwrap();
        assert_eq!((nom.as_str(), niveau, mienne), ("Moi", 80, true));
        e.lua.load("CalendarEventDecline(); CalendarEventTentative(); CalendarEventSetTitle('pirate')").exec().unwrap();
        let v = std::mem::take(&mut e.state.write().intentions_calendrier);
        assert_eq!(
            v,
            vec![
                I::Repondre { evenement: 10, invitation: 77, statut: 2 },
                I::Repondre { evenement: 10, invitation: 77, statut: 8 },
            ]
        );
        // Un brouillon peut s'ecrire, un evenement d'autrui garde pourtant le titre du serveur ici car aucun droit n'est requis
        // pour la lecture locale : c'est l'envoi (`CalendarUpdateEvent`) que le serveur refuse faute de droit.
        e.lua.load("CalendarUpdateEvent()").exec().unwrap();
        assert_eq!(e.state.read().intentions_calendrier.len(), 1);
    }

    #[test]
    fn inviter_retirer_trier_et_moderer() {
        let e = moteur();
        e.lua.load("CalendarNewEvent(); CalendarEventInvite('  '); CalendarEventInvite('Lutop')").exec().unwrap();
        assert_eq!(
            std::mem::take(&mut e.state.write().intentions_calendrier),
            vec![I::Inviter { evenement: 0, invitation: 0, nom: "Lutop".into(), pre: true, guilde: false }]
        );
        {
            let mut s = e.state.write();
            let o = s.calendrier.ouvert.as_mut().unwrap();
            o.invitations = vec![
                InviteCalendrierLua { guid: 9, nom: "Zed".into(), niveau: 70, ..Default::default() },
                InviteCalendrierLua { guid: 8, nom: "abel".into(), niveau: 80, ..Default::default() },
            ];
        }
        e.lua.load("CalendarEventSortInvites('name', false)").exec().unwrap();
        assert_eq!(e.lua.load("return (CalendarEventGetInvite(1))").eval::<String>().unwrap(), "abel");
        e.lua.load("CalendarEventSortInvites('level', true)").exec().unwrap();
        assert_eq!(e.lua.load("return (CalendarEventGetInvite(1))").eval::<String>().unwrap(), "abel", "niveau decroissant");
        // Brouillon : retirer un invite le fait sur place, sans ordre.
        e.lua.load("CalendarEventRemoveInvite(1)").exec().unwrap();
        assert_eq!(e.lua.load("return CalendarEventGetNumInvites()").eval::<u32>().unwrap(), 1);
        assert!(e.state.read().intentions_calendrier.is_empty());
        // Evenement existant : le retrait et la moderation passent par le serveur.
        {
            let mut s = e.state.write();
            let o = s.calendrier.ouvert.as_mut().unwrap();
            o.brouillon = false;
            o.id = 10;
            o.createur_guid = 1;
            o.ma_invitation = 3;
        }
        e.lua.load("CalendarEventSetModerator(1); CalendarEventSetStatus(1, 3); CalendarEventRemoveInvite(1)").exec().unwrap();
        let v = std::mem::take(&mut e.state.write().intentions_calendrier);
        assert!(matches!(v[0], I::Moderateur { invite: 9, rang: 1, evenement: 10, .. }));
        assert!(matches!(v[1], I::Statut { invite: 9, statut: 3, .. }));
        assert!(matches!(v[2], I::RetirerInvite { invite: 9, ma_invitation: 3, evenement: 10, .. }));
    }

    #[test]
    fn le_menu_contextuel_copie_colle_supprime_et_repond() {
        let e = moteur();
        e.lua.load("CalendarSetAbsMonth(1, 2027); CalendarContextSelectEvent(0, 3, 1)").exec().unwrap();
        assert!(!e.lua.load("return CalendarContextEventClipboard()").eval::<bool>().unwrap());
        e.lua.load("CalendarContextEventCopy(); CalendarContextEventPaste(0, 20); CalendarContextInviteAvailable(); CalendarContextInviteRemove(); CalendarContextEventRemove()").exec().unwrap();
        let v = std::mem::take(&mut e.state.write().intentions_calendrier);
        assert!(matches!(v[0], I::Copier { evenement: 10, invitation: 77, annee: 2027, mois: 1, jour: 20, heure: 20, minute: 30 }), "{:?}", v[0]);
        assert_eq!(v[1], I::Repondre { evenement: 10, invitation: 77, statut: 1 });
        assert_eq!(v[2], I::Repondre { evenement: 10, invitation: 77, statut: 2 });
        assert_eq!(v[3], I::Supprimer(10));
        assert_eq!(e.lua.load("return CalendarContextEventGetCalendarType()").eval::<String>().unwrap(), "PLAYER");
        // Son propre evenement est modifiable ; celui d'autrui ne l'est pas.
        e.lua.load("CalendarSetAbsMonth(12, 2026); CalendarContextSelectEvent(0, 3, 1)").exec().unwrap();
        assert!(e.lua.load("return CalendarContextEventCanEdit()").eval::<bool>().unwrap());
        e.lua.load("CalendarSetAbsMonth(1, 2027); CalendarContextSelectEvent(0, 3, 1)").exec().unwrap();
        assert!(!e.lua.load("return CalendarContextEventCanEdit()").eval::<bool>().unwrap());
    }

    #[test]
    fn les_options_du_client_sont_celles_du_serveur() {
        let e = moteur();
        let n: u32 = e.lua.load("return select('#', CalendarEventGetTypes())").eval().unwrap();
        assert_eq!(n, 5);
        let n: u32 = e.lua.load("return select('#', CalendarEventGetStatusOptions(1))").eval().unwrap();
        assert_eq!(n, 14, "sept statuts, un indice et un nom chacun");
        assert_eq!(e.lua.load("return (CalendarEventGetStatusOptions(1))").eval::<u32>().unwrap(), 0);
        // Sans guilde, ni evenement de guilde ni annonce.
        e.lua.load("CalendarNewGuildEvent()").exec().unwrap();
        assert!(e.state.read().calendrier.ouvert.is_none());
        e.state.write().guilde.dans_guilde = true;
        e.lua.load("CalendarNewGuildAnnouncement()").exec().unwrap();
        let o = e.state.read().calendrier.ouvert.clone().unwrap();
        assert_eq!((o.calendrier, o.drapeaux & (GUILDE | SANS_INVITES)), (2, GUILDE | SANS_INVITES));
        assert_eq!(e.lua.load("return CalendarEventGetCalendarType()").eval::<String>().unwrap(), "GUILD_ANNOUNCEMENT");
    }
}
