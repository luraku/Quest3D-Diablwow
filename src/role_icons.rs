//! TSK-758 -- icones de role des PNJ (marchands, maitres de classe, maitres de metier,
//! services) au-dessus de la tete, pilotees par la CVar `quest3dNpcRoleIcons`.
//!
//! Fonction propre a Quest3D : le client 3.3.5a d'origine n'affiche rien de tel, donc rien
//! ici ne touche FrameXML ni le protocole. Un SEUL decodeur (`decoder_role`) et une SEULE
//! table (`RoleId::def`) servent au monde 3D (ce module), aux titres de `nameplates.rs` et,
//! plus tard, a la minimap (TSK-759) : pas de copie de la table.
//!
//! Le metier et la classe d'un maitre ne sont PAS dans `npc_flags` : ils viennent de
//! `SMSG_TRAINER_LIST` (`req_skill_id` des sorts pour le metier, `SpellFamilyName` de
//! `Spell.dbc` pour la classe -- `UNIT_FIELD_BYTES_0` n'est pas fiable pour un PNJ, la base
//! de creatures ne porte que 4 classes). Le serveur ne repond qu'a portee d'interaction :
//! la sonde n'est donc envoyee que tout pres du maitre, une fois par `entry`.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_net::world::{TrainerList, WorldCommand};

use crate::net_entities::{NameKey, NameplateStats, QuestgiverStatuses, RemoteEntity};
use crate::net_movement::WorldConnection;

// --- Bits `UNIT_NPC_FLAGS` 3.3.5a -------------------------------------------------------
#[cfg(test)]
pub const NPC_QUETE: u32 = 0x0000_0002;
pub const NPC_ENTRAINEUR_CLASSE: u32 = 0x0000_0020;
pub const NPC_ENTRAINEUR_METIER: u32 = 0x0000_0040;
pub const NPC_MARCHAND: u32 = 0x0000_0080;
pub const NPC_MUNITIONS: u32 = 0x0000_0100;
pub const NPC_NOURRITURE: u32 = 0x0000_0200;
pub const NPC_POISONS: u32 = 0x0000_0400;
pub const NPC_REACTIFS: u32 = 0x0000_0800;
pub const NPC_REPARATEUR: u32 = 0x0000_1000;
pub const NPC_MAITRE_DE_VOL: u32 = 0x0000_2000;
pub const NPC_AUBERGISTE: u32 = 0x0001_0000;
pub const NPC_BANQUIER: u32 = 0x0002_0000;
pub const NPC_COMMISSAIRE: u32 = 0x0020_0000;
pub const NPC_ECURIES: u32 = 0x0040_0000;

/// Distance (m) sous laquelle le serveur accepte `CMSG_TRAINER_LIST` (interaction ~5.5 m).
const PORTEE_SONDE: f32 = 5.0;
/// Essais maximum par `entry` (le serveur peut refuser, ex. maitre hostile).
const ESSAIS_MAX: u8 = 3;
/// Une seule sonde par intervalle : pas de rafale en ville.
const INTERVALLE_SONDE_SECS: f32 = 1.0;
/// Hauteur (monde) au-dessus des pieds ; les `!`/`?` sont a 3.1.
pub(crate) const HAUTEUR_ICONE: f32 = 3.1;
/// Decalage ecran (px) quand un `!`/`?` occupe deja la place.
pub(crate) const DECALAGE_QUETE_PX: f32 = 36.0; // unités d'interface

// --- Familles, couleurs, roles ----------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Famille {
    Marchand,
    Classe,
    Metier,
    Service,
    /// TSK-759 : noeuds de recolte (hors `decoder_role`, pour la minicarte).
    Noeud,
}

impl Famille {
    /// Couleur RGB de la famille (or / bleu / vert / gris-bleu, tableau de TSK-758).
    pub fn couleur(self) -> [u8; 3] {
        match self {
            Famille::Marchand => [0xFF, 0xD2, 0x4A],
            Famille::Classe => [0x4A, 0x90, 0xFF],
            Famille::Metier => [0x3F, 0xBF, 0x5F],
            Famille::Service => [0x8F, 0xA3, 0xB8],
            Famille::Noeud => [0xFF, 0xD9, 0x1A],
        }
    }
}

pub struct RoleDef {
    pub famille: Famille,
    /// Plus petit = plus prioritaire.
    pub priorite: u8,
    /// Repli dessine quand l'icone MPQ manque.
    pub glyphe: &'static str,
    /// Nom de BLP sous `Interface\Icons\`.
    pub icone: &'static str,
}

macro_rules! roles {
    ($( $id:ident => ($fam:ident, $prio:expr, $glyphe:expr, $icone:expr) ),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum RoleId { $($id),+ }
        impl RoleId {
            pub const TOUS: &'static [RoleId] = &[ $(RoleId::$id),+ ];
            pub fn def(self) -> RoleDef {
                match self {
                    $( RoleId::$id => RoleDef { famille: Famille::$fam, priorite: $prio, glyphe: $glyphe, icone: $icone } ),+
                }
            }
        }
    };
}

roles! {
    MarchandGeneral => (Marchand, 5, "$", "INV_Misc_Coin_01"),
    MarchandMunitions => (Marchand, 5, "A", "INV_Ammo_Arrow_02"),
    MarchandNourriture => (Marchand, 5, "N", "INV_Misc_Food_23"),
    MarchandReactifs => (Marchand, 5, "R", "INV_Potion_51"),
    Reparateur => (Marchand, 4, "H", "INV_Hammer_20"),
    ClasseGuerrier => (Classe, 2, "G", "INV_Sword_27"),
    ClassePaladin => (Classe, 2, "P", "Spell_Holy_HolyBolt"),
    ClasseChasseur => (Classe, 2, "C", "INV_Weapon_Bow_07"),
    ClasseVoleur => (Classe, 2, "V", "INV_ThrowingKnife_04"),
    ClassePretre => (Classe, 2, "+", "Spell_Holy_PowerWordShield"),
    ClasseChaman => (Classe, 2, "S", "Spell_Nature_StrengthOfEarthTotem02"),
    ClasseMage => (Classe, 2, "*", "Spell_Arcane_Blast"),
    ClasseDemoniste => (Classe, 2, "D", "Spell_Shadow_DeathCoil"),
    ClasseDruide => (Classe, 2, "U", "Ability_Druid_CatForm"),
    ClasseChevalierMort => (Classe, 2, "K", "Spell_DeathKnight_ClassIcon"),
    ClasseInconnue => (Classe, 2, "?", "INV_Misc_Gear_01"),
    MetierHerboristerie => (Metier, 3, "h", "Trade_Herbalism"),
    MetierMinage => (Metier, 3, "m", "Trade_Mining"),
    MetierDepecage => (Metier, 3, "d", "INV_Misc_Pelt_Wolf_01"),
    MetierForge => (Metier, 3, "f", "Trade_BlackSmithing"),
    MetierCuir => (Metier, 3, "c", "Trade_LeatherWorking"),
    MetierCouture => (Metier, 3, "t", "Trade_Tailoring"),
    MetierIngenierie => (Metier, 3, "i", "Trade_Engineering"),
    MetierAlchimie => (Metier, 3, "a", "Trade_Alchemy"),
    MetierEnchantement => (Metier, 3, "e", "Trade_Engraving"),
    MetierJoaillerie => (Metier, 3, "j", "INV_Misc_Gem_01"),
    MetierCalligraphie => (Metier, 3, "k", "INV_Inscription_Tradeskill01"),
    MetierSecourisme => (Metier, 3, "s", "Spell_Holy_SealOfSacrifice"),
    MetierCuisine => (Metier, 3, "u", "INV_Misc_Food_15"),
    MetierPeche => (Metier, 3, "p", "Trade_Fishing"),
    MetierInconnu => (Metier, 3, "?", "INV_Misc_Gear_01"),
    MaitreDeVol => (Service, 6, "v", "Ability_Mount_Gryphon_01"),
    Aubergiste => (Service, 6, "b", "INV_Drink_04"),
    Banquier => (Service, 6, "B", "INV_Box_01"),
    Commissaire => (Service, 6, "H", "INV_Hammer_15"),
    Ecuries => (Service, 6, "E", "Ability_Mount_RidingHorse"),
    NoeudHerbes => (Noeud, 7, "h", "Trade_Herbalism"),
    NoeudMinerais => (Noeud, 7, "m", "Trade_Mining"),
}

/// ID `SkillLine.dbc` 3.3.5a -> role de metier (verifie contre le client WotLK, test
/// `ids_skillline_du_tableau_existent_dans_le_client`).
pub fn role_de_metier(skill_id: u32) -> Option<RoleId> {
    Some(match skill_id {
        182 => RoleId::MetierHerboristerie,
        186 => RoleId::MetierMinage,
        393 => RoleId::MetierDepecage,
        164 => RoleId::MetierForge,
        165 => RoleId::MetierCuir,
        197 => RoleId::MetierCouture,
        202 => RoleId::MetierIngenierie,
        171 => RoleId::MetierAlchimie,
        333 => RoleId::MetierEnchantement,
        755 => RoleId::MetierJoaillerie,
        773 => RoleId::MetierCalligraphie,
        129 => RoleId::MetierSecourisme,
        185 => RoleId::MetierCuisine,
        356 => RoleId::MetierPeche,
        _ => return None,
    })
}

/// `SpellFamilyName` de `Spell.dbc` 3.3.5a -> ID de classe du joueur (1 guerrier ... 11 druide).
pub fn classe_de_famille(famille: u32) -> Option<u8> {
    Some(match famille {
        4 => 1,   // guerrier
        10 => 2,  // paladin
        9 => 3,   // chasseur
        8 => 4,   // voleur
        6 => 5,   // pretre
        15 => 6,  // chevalier de la mort
        11 => 7,  // chaman
        3 => 8,   // mage
        5 => 9,   // demoniste
        7 => 11,  // druide
        _ => return None,
    })
}

pub fn role_de_classe(classe: u8) -> RoleId {
    match classe {
        1 => RoleId::ClasseGuerrier,
        2 => RoleId::ClassePaladin,
        3 => RoleId::ClasseChasseur,
        4 => RoleId::ClasseVoleur,
        5 => RoleId::ClassePretre,
        6 => RoleId::ClasseChevalierMort,
        7 => RoleId::ClasseChaman,
        8 => RoleId::ClasseMage,
        9 => RoleId::ClasseDemoniste,
        11 => RoleId::ClasseDruide,
        _ => RoleId::ClasseInconnue,
    }
}

/// Ce que la liste d'entraineur a appris d'un PNJ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resolution {
    pub metier: Option<u32>,
    pub classe: Option<u8>,
}

/// Valeur la plus frequente d'un lot (egalite : la plus petite, pour rester deterministe).
fn majoritaire(valeurs: impl Iterator<Item = u32>) -> Option<u32> {
    let mut n: HashMap<u32, u32> = HashMap::new();
    for v in valeurs {
        *n.entry(v).or_default() += 1;
    }
    n.into_iter().max_by_key(|&(v, c)| (c, std::cmp::Reverse(v))).map(|(v, _)| v)
}

/// Deduit metier et classe d'une liste d'entraineur. `sorts` : `(spell_id, req_skill_id)`.
pub fn resoudre_liste(sorts: &[(u32, u32)], famille_du_sort: impl Fn(u32) -> Option<u32>) -> Resolution {
    let metier = majoritaire(sorts.iter().map(|s| s.1).filter(|s| role_de_metier(*s).is_some()));
    let classe = majoritaire(sorts.iter().filter_map(|s| famille_du_sort(s.0)).filter(|f| classe_de_famille(*f).is_some()))
        .and_then(classe_de_famille);
    Resolution { metier, classe }
}

/// Le decodeur unique : `npc_flags` (+ resolution du maitre) -> role d'icone de plus haute
/// priorite (nombre le plus petit ; a egalite, ordre de declaration). Les marchands
/// specialises l'emportent sur le general. Pas de role : `None` (les `!`/`?` de quete ne
/// sont pas des roles).
pub fn decoder_role(flags: u32, res: Option<Resolution>) -> Option<RoleId> {
    let mut candidats: Vec<RoleId> = Vec::new();
    if flags & NPC_ENTRAINEUR_CLASSE != 0 {
        candidats.push(res.and_then(|r| r.classe).map(role_de_classe).unwrap_or(RoleId::ClasseInconnue));
    }
    if flags & NPC_ENTRAINEUR_METIER != 0 {
        candidats.push(res.and_then(|r| r.metier).and_then(role_de_metier).unwrap_or(RoleId::MetierInconnu));
    }
    if flags & NPC_REPARATEUR != 0 {
        candidats.push(RoleId::Reparateur);
    }
    if flags & NPC_MARCHAND != 0 || flags & (NPC_MUNITIONS | NPC_NOURRITURE | NPC_POISONS | NPC_REACTIFS) != 0 {
        candidats.push(if flags & NPC_MUNITIONS != 0 {
            RoleId::MarchandMunitions
        } else if flags & NPC_NOURRITURE != 0 {
            RoleId::MarchandNourriture
        } else if flags & (NPC_POISONS | NPC_REACTIFS) != 0 {
            RoleId::MarchandReactifs
        } else {
            RoleId::MarchandGeneral
        });
    }
    for (bit, role) in [
        (NPC_MAITRE_DE_VOL, RoleId::MaitreDeVol),
        (NPC_AUBERGISTE, RoleId::Aubergiste),
        (NPC_BANQUIER, RoleId::Banquier),
        (NPC_COMMISSAIRE, RoleId::Commissaire),
        (NPC_ECURIES, RoleId::Ecuries),
    ] {
        if flags & bit != 0 {
            candidats.push(role);
        }
    }
    candidats.into_iter().min_by_key(|r| r.def().priorite)
}

// --- Pistage (TSK-759) ------------------------------------------------------------------

/// Un type du menu de pistage de la minicarte. Les noms `MINIMAP_TRACKING_*` suivent la langue
/// du client ; `nom` ne sert que s'ils manquent (types propres a Quest3D).
pub struct PistageDef {
    pub cle: &'static str,
    pub nom: &'static str,
    pub nom_global: Option<&'static str>,
    pub texture: &'static str,
}

/// Types de pistage : ceux du client d'origine d'abord (noms `MINIMAP_TRACKING_*`), ceux de
/// Quest3D (marchands, noeuds) en fin de liste.
pub const PISTAGES: &[PistageDef] = &[
    PistageDef { cle: "commissaire", nom: "Commissaire-priseur", nom_global: Some("MINIMAP_TRACKING_AUCTIONEER"), texture: "Interface\\Minimap\\Tracking\\Auctioneer" },
    PistageDef { cle: "banquier", nom: "Banquier", nom_global: Some("MINIMAP_TRACKING_BANKER"), texture: "Interface\\Minimap\\Tracking\\Banker" },
    PistageDef { cle: "maitre_de_vol", nom: "Maitre de vol", nom_global: Some("MINIMAP_TRACKING_FLIGHTMASTER"), texture: "Interface\\Minimap\\Tracking\\FlightMaster" },
    PistageDef { cle: "aubergiste", nom: "Aubergiste", nom_global: Some("MINIMAP_TRACKING_INNKEEPER"), texture: "Interface\\Minimap\\Tracking\\Innkeeper" },
    PistageDef { cle: "reparateur", nom: "Reparateur", nom_global: Some("MINIMAP_TRACKING_REPAIR"), texture: "Interface\\Minimap\\Tracking\\Repair" },
    PistageDef { cle: "ecuries", nom: "Maitre des ecuries", nom_global: Some("MINIMAP_TRACKING_STABLEMASTER"), texture: "Interface\\Minimap\\Tracking\\StableMaster" },
    PistageDef { cle: "classe", nom: "Maitre de classe", nom_global: Some("MINIMAP_TRACKING_TRAINER_CLASS"), texture: "Interface\\Minimap\\Tracking\\Class" },
    PistageDef { cle: "metier", nom: "Maitre de metier", nom_global: Some("MINIMAP_TRACKING_TRAINER_PROFESSION"), texture: "Interface\\Minimap\\Tracking\\Profession" },
    PistageDef { cle: "munitions", nom: "Munitions", nom_global: Some("MINIMAP_TRACKING_VENDOR_AMMO"), texture: "Interface\\Minimap\\Tracking\\Ammunition" },
    PistageDef { cle: "nourriture", nom: "Nourriture et boisson", nom_global: Some("MINIMAP_TRACKING_VENDOR_FOOD"), texture: "Interface\\Minimap\\Tracking\\Food" },
    PistageDef { cle: "reactifs", nom: "Reactifs et poisons", nom_global: Some("MINIMAP_TRACKING_VENDOR_REAGENT"), texture: "Interface\\Minimap\\Tracking\\Reagents" },
    // Propres a Quest3D.
    PistageDef { cle: "marchands", nom: "Marchands", nom_global: None, texture: "Interface\\Icons\\INV_Misc_Coin_01" },
    PistageDef { cle: "herbes", nom: "Noeuds d'herboristerie", nom_global: None, texture: "Interface\\Icons\\Trade_Herbalism" },
    PistageDef { cle: "minerais", nom: "Noeuds de minerai", nom_global: None, texture: "Interface\\Icons\\Trade_Mining" },
];

/// Type de pistage qui montre ce role sur la minicarte (la meme table que le monde 3D).
pub fn cle_de_pistage(role: RoleId) -> &'static str {
    match role {
        RoleId::MarchandGeneral => "marchands",
        RoleId::MarchandMunitions => "munitions",
        RoleId::MarchandNourriture => "nourriture",
        RoleId::MarchandReactifs => "reactifs",
        RoleId::Reparateur => "reparateur",
        RoleId::MaitreDeVol => "maitre_de_vol",
        RoleId::Aubergiste => "aubergiste",
        RoleId::Banquier => "banquier",
        RoleId::Commissaire => "commissaire",
        RoleId::Ecuries => "ecuries",
        RoleId::NoeudHerbes => "herbes",
        RoleId::NoeudMinerais => "minerais",
        r if r.def().famille == Famille::Classe => "classe",
        _ => "metier",
    }
}

// --- CVar, etat, sonde ------------------------------------------------------------------

/// CVar `quest3dNpcRoleIcons` (0/1, defaut 1), lue a chaque image.
#[derive(Resource)]
pub struct RoleIconsOption(pub bool);

impl Default for RoleIconsOption {
    fn default() -> Self {
        Self(true)
    }
}

#[derive(Resource, Default)]
pub struct RoleIconState {
    /// Maitres resolus, par `entry` de creature.
    pub par_entree: HashMap<u32, Resolution>,
    /// Sondes envoyees et sans reponse : guid -> (entry, secondes d'envoi).
    en_attente: HashMap<u64, (u32, f32)>,
    essais: HashMap<u32, u8>,
    /// Listes recues (sondees ou ouvertes a la main) pas encore rattachees a une `entry`.
    recues: Vec<(u64, Vec<(u32, u32)>)>,
}

impl RoleIconState {
    /// Appele par `world_events_system` a chaque `SMSG_TRAINER_LIST`. Memorise la liste ;
    /// rend `true` si c'etait une de nos sondes (la fenetre d'entraineur ne doit alors PAS
    /// s'ouvrir). N'envoie rien : pas de `world_conn.send` sous le verrou.
    pub fn sur_liste(&mut self, liste: &TrainerList) -> bool {
        let sorts = liste.spells.iter().map(|s| (s.spell_id, s.req_skill_id)).collect();
        self.recues.push((liste.trainer_guid, sorts));
        self.en_attente.remove(&liste.trainer_guid).is_some()
    }
}

/// Famille de sort (`Spell.dbc`) lue dans l'`IconCache` deja charge.
fn famille_via_cache(cache: &crate::icon_cache::IconCache) -> impl Fn(u32) -> Option<u32> + '_ {
    move |spell| cache.famille_du_sort(spell)
}

/// Rattache les listes recues a leur `entry` et resout metier/classe.
pub fn resoudre_listes_system(
    mut etat: ResMut<RoleIconState>,
    cache: Option<Res<crate::icon_cache::IconCache>>,
    remote_q: Query<&RemoteEntity>,
) {
    if etat.recues.is_empty() {
        return;
    }
    let recues = std::mem::take(&mut etat.recues);
    for (guid, sorts) in recues {
        let Some(entry) = remote_q.iter().find(|r| r.guid == guid).and_then(|r| match r.name_key {
            Some(NameKey::Creature(e)) => Some(e),
            _ => None,
        }) else {
            continue;
        };
        let res = match cache.as_deref() {
            Some(c) => resoudre_liste(&sorts, famille_via_cache(c)),
            None => resoudre_liste(&sorts, |_| None),
        };
        info!("RoleIcons: maitre entry={entry} -> metier={:?} classe={:?}", res.metier, res.classe);
        etat.par_entree.insert(entry, res);
    }
}

/// Interroge, tout pres, les maitres de classe/metier pas encore resolus.
#[derive(Resource)]
pub struct SondeMaitres(pub Timer);

impl Default for SondeMaitres {
    fn default() -> Self {
        Self(Timer::from_seconds(INTERVALLE_SONDE_SECS, TimerMode::Repeating))
    }
}

pub fn sonder_maitres_system(
    time: Res<Time>,
    option: Res<RoleIconsOption>,
    mut timer: ResMut<SondeMaitres>,
    mut etat: ResMut<RoleIconState>,
    world_conn: Res<WorldConnection>,
    avatar_q: Query<&Transform, With<crate::camera_follow::Avatar>>,
    remote_q: Query<(&RemoteEntity, &NameplateStats, &GlobalTransform)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("sonder_maitres");
    // CVar a 0 : aucune requete reseau.
    if !option.0 || !timer.0.tick(time.delta()).just_finished() {
        return;
    }
    let Ok(avatar) = avatar_q.single() else { return };
    let maintenant = time.elapsed_secs();
    etat.en_attente.retain(|_, (_, t)| maintenant - *t < 5.0);
    if !etat.en_attente.is_empty() {
        return;
    }
    let cible = remote_q.iter().find_map(|(remote, stats, tf)| {
        let flags = stats.npc_flags?;
        if flags & (NPC_ENTRAINEUR_CLASSE | NPC_ENTRAINEUR_METIER) == 0 {
            return None;
        }
        let Some(NameKey::Creature(entry)) = remote.name_key else { return None };
        if etat.par_entree.contains_key(&entry) || etat.essais.get(&entry).copied().unwrap_or(0) >= ESSAIS_MAX {
            return None;
        }
        (tf.translation().distance(avatar.translation) <= PORTEE_SONDE).then_some((remote.guid, entry))
    });
    let Some((guid, entry)) = cible else { return };
    let Ok(garde) = world_conn.handle.lock() else { return };
    let Some(handle) = garde.as_ref() else { return };
    let _ = handle.commands_tx.send(WorldCommand::TrainerList(guid));
    *etat.essais.entry(entry).or_default() += 1;
    etat.en_attente.insert(guid, (entry, maintenant));
}

/// Projette un point monde (+ hauteur) en coordonnees `Transform` 2D (origine au centre de la
/// fenetre). Partage avec les fleches de noeuds (TSK-757) : un seul calcul de marqueur
/// « au-dessus d'une entite ».
///
/// TSK-991 (decision du 2026-12-02) : `moitie` est la zone du joueur 1 en ecran partage
/// (`MoitieDuJoueur1::zone`), `None` sinon. Avec elle, le point est rapporte au centre de sa moitie
/// (repere de sa `GuiCamera`) et `None` hors d'elle ; sans elle, le calcul d'avant. Conversion :
/// `quest3d_multi::interface::projection::au_dessus_en_unites`.
pub fn projeter_au_dessus(
    window: &Window,
    moitie: Option<ZoneDeLInterface>,
    camera: &Camera,
    cam_global: &GlobalTransform,
    monde: Vec3,
    hauteur: f32,
    z: f32,
) -> Option<Vec3> {
    let vp = camera.world_to_viewport(cam_global, monde + Vec3::Y * hauteur).ok()?;
    // La caméra 2D de l'interface montre toujours `HAUTEUR_VIRTUELLE` unités de haut
    // (TSK-594) : convertir les pixels, sinon l'icône sort de l'écran hors d'une
    // fenêtre de 768 px de haut.
    quest3d_multi::interface::projection::au_dessus_en_unites(vp, window.width(), window.height(), moitie).map(|p| p.extend(z))
}

/// La zone du joueur 1 a passer aux projections monde -> ecran (`None` hors ecran partage).
pub use quest3d_multi::interface::curseur::ZoneDeLInterface;

// --- Rendu ------------------------------------------------------------------------------

/// Marqueur de role au-dessus d'un PNJ (entite racine = fond colore, enfant = icone).
#[derive(Component)]
pub struct RoleMarker {
    pub guid: u64,
    pub role: RoleId,
}

/// Images d'icones decodees depuis les MPQ, par nom de BLP ; `None` = introuvable (journalise
/// une fois, repli glyphe).
#[derive(Resource, Default)]
pub struct RoleIconImages(HashMap<&'static str, Option<Handle<Image>>>);

impl RoleIconImages {
    /// TSK-991 etape 9 : l'image d'une icone (decodee une fois), partagee par les marques des deux joueurs.
    pub(crate) fn image(&mut self, cache: Option<&crate::icon_cache::IconCache>, images: &mut Assets<Image>, nom: &'static str) -> Option<Handle<Image>> {
        self.0.entry(nom).or_insert_with(|| icone_depuis_mpq(cache, images, nom)).clone()
    }
}

pub(crate) fn icone_depuis_mpq(
    cache: Option<&crate::icon_cache::IconCache>,
    images: &mut Assets<Image>,
    nom: &str,
) -> Option<Handle<Image>> {
    let mpq = cache?.mpq()?;
    let octets = mpq.read(&format!("Interface\\Icons\\{nom}.blp"))?;
    let (rgba, l, h) = quest3d_formats::blp::decode_blp(&octets).ok()?;
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    Some(images.add(Image::new(
        Extent3d { width: l, height: h, depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )))
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn render_role_icons_system(
    mut commands: Commands,
    option: Res<RoleIconsOption>,
    etat: Res<RoleIconState>,
    statuses: Res<QuestgiverStatuses>,
    cache: Option<Res<crate::icon_cache::IconCache>>,
    mut images: ResMut<Assets<Image>>,
    mut icones: ResMut<RoleIconImages>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    // TSK-991 etape 9 : jamais une entite de la carte du joueur 2 (a +100 000 unites, elle se
    // projetait pres de l'horizon de la vue du joueur 1) ; a un joueur, aucune n'existe.
    remote_q: Query<(&RemoteEntity, &NameplateStats, &GlobalTransform), Without<quest3d_multi::cartes::DeLaCarte2>>,
    mut marqueurs: Query<(Entity, &mut Transform, &mut RoleMarker)>,
    gui: Option<Res<quest3d_gui::GuiState>>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("icones_de_role");
    // TSK-1132 : sans fenetre ou camera du monde (deconnexion, avant-jeu), plus aucune marque : elles restaient
    // dessinees par-dessus la selection des personnages.
    let (Some(window), Ok((camera, cam_global))) = (windows.iter().next(), camera_q.single()) else {
        for (entite, _, _) in &marqueurs {
            commands.entity(entite).despawn();
        }
        return;
    };
    let mut actifs = std::collections::HashSet::new();
    let zone = moitie.zone(window);

    // TSK-761 : les marques du monde ne se dessinent pas par-dessus la carte du monde (ni l'armurerie, TSK-1032).
    let carte_ouverte = gui.as_deref().is_some_and(crate::questgiver_status::ecran_plein_ouvert);
    if option.0 && !carte_ouverte {
        for (remote, stats, tf) in &remote_q {
            let Some(flags) = stats.npc_flags else { continue };
            let res = match remote.name_key {
                Some(NameKey::Creature(e)) => etat.par_entree.get(&e).copied(),
                _ => None,
            };
            let Some(role) = decoder_role(flags, res) else { continue };
            let Some(mut pos) = projeter_au_dessus(window, zone, camera, cam_global, tf.translation(), HAUTEUR_ICONE, 120.0) else { continue };
            // Un `!`/`?` de quete occupe deja la place : l'icone de role monte au-dessus.
            if statuses.0.get(&remote.guid).is_some_and(|s| matches!(*s, 2..=10)) {
                pos.y += DECALAGE_QUETE_PX;
            }
            actifs.insert(remote.guid);

            if let Some((_, mut t, mut slot)) = marqueurs.iter_mut().find(|(_, _, s)| s.guid == remote.guid) {
                t.translation = pos;
                slot.role = role;
                continue;
            }
            let def = role.def();
            let [r, g, b] = def.famille.couleur();
            let image = icones
                .0
                .entry(def.icone)
                .or_insert_with(|| {
                    let img = icone_depuis_mpq(cache.as_deref(), &mut images, def.icone);
                    if img.is_none() {
                        warn!("RoleIcons: icone {} introuvable dans les MPQ, repli glyphe", def.icone);
                    }
                    img
                })
                .clone();
            let mut racine = commands.spawn((
                Sprite::from_color(Color::srgb_u8(r, g, b), Vec2::splat(28.0)),
                Transform::from_translation(pos),
                RoleMarker { guid: remote.guid, role },
            ));
            racine.with_children(|p| match image {
                Some(handle) => {
                    p.spawn((Sprite { image: handle, custom_size: Some(Vec2::splat(24.0)), ..default() }, Transform::from_xyz(0.0, 0.0, 0.1)));
                }
                None => {
                    p.spawn((Text2d::new(def.glyphe), TextColor(Color::BLACK), TextFont::from_font_size(20.0), Transform::from_xyz(0.0, 0.0, 0.1)));
                }
            });
        }
    }
    for (entite, _, slot) in &marqueurs {
        if !actifs.contains(&slot.guid) {
            commands.entity(entite).despawn();
        }
    }
}

pub struct RoleIconsPlugin;

impl Plugin for RoleIconsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RoleIconsOption>()
            .init_resource::<RoleIconState>()
            .init_resource::<SondeMaitres>()
            .init_resource::<RoleIconImages>()
            .add_systems(Update, (sonder_maitres_system, resoudre_listes_system, render_role_icons_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(f: u32) -> Option<RoleId> {
        decoder_role(f, None)
    }

    #[test]
    fn bits_classe_et_metier_sont_distincts() {
        assert_eq!(role(0x10 | NPC_ENTRAINEUR_CLASSE), Some(RoleId::ClasseInconnue));
        assert_eq!(role(0x10 | NPC_ENTRAINEUR_METIER), Some(RoleId::MetierInconnu));
        assert_ne!(role(NPC_ENTRAINEUR_CLASSE), role(NPC_ENTRAINEUR_METIER));
    }

    #[test]
    fn chaque_bit_isole() {
        assert_eq!(role(NPC_MARCHAND), Some(RoleId::MarchandGeneral));
        assert_eq!(role(NPC_MARCHAND | NPC_MUNITIONS), Some(RoleId::MarchandMunitions));
        assert_eq!(role(NPC_MARCHAND | NPC_NOURRITURE), Some(RoleId::MarchandNourriture));
        assert_eq!(role(NPC_MARCHAND | NPC_POISONS), Some(RoleId::MarchandReactifs));
        assert_eq!(role(NPC_MARCHAND | NPC_REACTIFS), Some(RoleId::MarchandReactifs));
        assert_eq!(role(NPC_REPARATEUR), Some(RoleId::Reparateur));
        assert_eq!(role(NPC_MAITRE_DE_VOL), Some(RoleId::MaitreDeVol));
        assert_eq!(role(NPC_AUBERGISTE), Some(RoleId::Aubergiste));
        assert_eq!(role(NPC_BANQUIER), Some(RoleId::Banquier));
        assert_eq!(role(NPC_COMMISSAIRE), Some(RoleId::Commissaire));
        assert_eq!(role(NPC_ECURIES), Some(RoleId::Ecuries));
        assert_eq!(role(0), None);
        // Un donneur de quete seul n'a pas d'icone de role.
        assert_eq!(role(NPC_QUETE), None);
        // Entraineur generique (0x10) seul : ni classe ni metier, pas d'icone.
        assert_eq!(role(0x10), None);
    }

    #[test]
    fn multi_roles_une_seule_icone_la_plus_prioritaire() {
        // marchand + reparateur : le reparateur (4) bat le marchand (5)
        assert_eq!(role(NPC_MARCHAND | NPC_REPARATEUR), Some(RoleId::Reparateur));
        // metier (3) bat marchand (5)
        let herbo = Resolution { metier: Some(182), classe: None };
        assert_eq!(decoder_role(NPC_ENTRAINEUR_METIER | NPC_MARCHAND, Some(herbo)), Some(RoleId::MetierHerboristerie));
        // classe (2) bat metier (3) et marchand
        assert_eq!(role(NPC_ENTRAINEUR_CLASSE | NPC_ENTRAINEUR_METIER | NPC_MARCHAND), Some(RoleId::ClasseInconnue));
        // marchand (5) bat service (6)
        assert_eq!(role(NPC_MARCHAND | NPC_AUBERGISTE), Some(RoleId::MarchandGeneral));
        // tout allume : la classe l'emporte
        assert_eq!(role(u32::MAX), Some(RoleId::ClasseInconnue));
    }

    #[test]
    fn metiers_et_classes_resolus() {
        for (skill, attendu) in [
            (182, RoleId::MetierHerboristerie), (186, RoleId::MetierMinage), (393, RoleId::MetierDepecage),
            (164, RoleId::MetierForge), (165, RoleId::MetierCuir), (197, RoleId::MetierCouture),
            (202, RoleId::MetierIngenierie), (171, RoleId::MetierAlchimie), (333, RoleId::MetierEnchantement),
            (755, RoleId::MetierJoaillerie), (773, RoleId::MetierCalligraphie), (129, RoleId::MetierSecourisme),
            (185, RoleId::MetierCuisine), (356, RoleId::MetierPeche),
        ] {
            let r = Resolution { metier: Some(skill), classe: None };
            assert_eq!(decoder_role(NPC_ENTRAINEUR_METIER, Some(r)), Some(attendu), "skill {skill}");
        }
        // metier inconnu -> icone neutre, sans erreur
        let r = Resolution { metier: Some(9999), classe: None };
        assert_eq!(decoder_role(NPC_ENTRAINEUR_METIER, Some(r)), Some(RoleId::MetierInconnu));
        for classe in [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 11] {
            let r = Resolution { metier: None, classe: Some(classe) };
            let id = decoder_role(NPC_ENTRAINEUR_CLASSE, Some(r)).unwrap();
            assert_ne!(id, RoleId::ClasseInconnue, "classe {classe}");
        }
        assert_eq!(role_de_classe(10), RoleId::ClasseInconnue);
    }

    #[test]
    fn la_resolution_de_liste_prend_la_majorite() {
        // 3 sorts d'herboristerie, 1 sort sans metier
        let sorts = [(2366, 182), (2368, 182), (3570, 182), (1, 0)];
        let r = resoudre_liste(&sorts, |_| None);
        assert_eq!(r, Resolution { metier: Some(182), classe: None });
        // famille 3 (mage) majoritaire, bruit de famille 0
        let r = resoudre_liste(&[(10, 0), (11, 0), (12, 0)], |s| Some(if s == 12 { 0 } else { 3 }));
        assert_eq!(r.classe, Some(8));
        // liste vide : rien, sans erreur
        assert_eq!(resoudre_liste(&[], |_| None), Resolution::default());
    }

    #[test]
    fn la_sonde_silencieuse_ne_ouvre_pas_la_fenetre() {
        let mut etat = RoleIconState::default();
        let liste = TrainerList { trainer_guid: 7, ..Default::default() };
        // liste non sollicitee (ouverte par le joueur) : la fenetre doit s'ouvrir
        assert!(!etat.sur_liste(&liste));
        etat.en_attente.insert(7, (123, 0.0));
        assert!(etat.sur_liste(&liste), "reponse a une sonde : pas de fenetre");
        assert_eq!(etat.recues.len(), 2);
    }

    #[test]
    fn la_table_est_complete_et_coherente() {
        for id in RoleId::TOUS {
            let d = id.def();
            assert!(!d.glyphe.is_empty() && !d.icone.is_empty(), "{id:?}");
            let attendu = match d.famille {
                Famille::Classe => 2,
                Famille::Metier => 3,
                Famille::Service => 6,
                Famille::Noeud => 7,
                Famille::Marchand => if *id == RoleId::Reparateur { 4 } else { 5 },
            };
            assert_eq!(d.priorite, attendu, "{id:?}");
        }
        assert_eq!(Famille::Marchand.couleur(), [0xFF, 0xD2, 0x4A]);
        assert_eq!(Famille::Classe.couleur(), [0x4A, 0x90, 0xFF]);
        assert_eq!(Famille::Metier.couleur(), [0x3F, 0xBF, 0x5F]);
        assert_eq!(Famille::Service.couleur(), [0x8F, 0xA3, 0xB8]);
    }

    #[test]
    fn chaque_role_a_un_type_de_pistage_declare() {
        for id in RoleId::TOUS {
            let cle = cle_de_pistage(*id);
            assert!(PISTAGES.iter().any(|p| p.cle == cle), "{id:?} -> {cle}");
        }
        // cles uniques
        let mut cles: Vec<_> = PISTAGES.iter().map(|p| p.cle).collect();
        cles.sort_unstable();
        cles.dedup();
        assert_eq!(cles.len(), PISTAGES.len());
        // ceux du client d'origine d'abord, les notres (sans nom global) a la fin
        let premier_propre = PISTAGES.iter().position(|p| p.nom_global.is_none()).unwrap();
        assert!(PISTAGES[premier_propre..].iter().all(|p| p.nom_global.is_none()));
    }

    fn client_wotlk() -> Option<quest3d_mpq::MpqSet> {
        // Client 3.3.5a explicite d'abord : le repertoire resolu par defaut peut etre un autre client.
        let dir = [
            quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT").ok().map(std::path::PathBuf::from),
            Some(std::path::PathBuf::from(quest3d_mpq::chemin_du_client_de_test())),
        ]
        .into_iter()
        .flatten()
        .find(|d| d.est_dossier())?;
        quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]).ok()
    }

    /// C02/C04 : les ID du tableau existent dans `SkillLine.dbc` du client, avec le bon nom ;
    /// les icones existent dans les MPQ ; `SpellFamilyName` verifie sur des sorts connus.
    #[test]
    fn ids_skillline_du_tableau_existent_dans_le_client() {
        let Some(mpq) = client_wotlk() else { return };
        let t = quest3d_formats::dbc::DbcTable::parse(&mpq.read(r"DBFilesClient\SkillLine.dbc").unwrap()).unwrap();
        for (id, nom) in [
            (182, "Herbalism"), (186, "Mining"), (393, "Skinning"), (164, "Blacksmithing"), (165, "Leatherworking"),
            (197, "Tailoring"), (202, "Engineering"), (171, "Alchemy"), (333, "Enchanting"), (755, "Jewelcrafting"),
            (773, "Inscription"), (129, "First Aid"), (185, "Cooking"), (356, "Fishing"),
        ] {
            let r = t.get_row(id).unwrap_or_else(|| panic!("SkillLine {id} absent"));
            assert_eq!(r.get_string(3), nom, "SkillLine {id}");
            assert!(role_de_metier(id).is_some());
        }
        let sp = quest3d_formats::dbc::DbcTable::parse(&mpq.read(r"DBFilesClient\Spell.dbc").unwrap()).unwrap();
        assert_eq!(sp.field_count, 234);
        for (spell, classe) in [(133, 8), (78, 1), (585, 5), (2098, 4), (5185, 11), (172, 9), (1978, 3), (635, 2), (324, 7), (45477, 6)] {
            let fam = sp.get_row(spell).unwrap().get_u32(208);
            assert_eq!(classe_de_famille(fam), Some(classe), "sort {spell} famille {fam}");
        }
        for p in PISTAGES {
            let chemin = format!("{}.blp", p.texture);
            assert!(mpq.read(&chemin).is_some(), "texture de pistage absente du client : {chemin}");
        }
        for id in RoleId::TOUS {
            let p = format!("Interface\\Icons\\{}.blp", id.def().icone);
            assert!(mpq.read(&p).is_some(), "icone absente du client : {p}");
        }
    }

    /// TSK-991 (decision du 2026-12-02) : `projeter_au_dessus` avec une vraie camera 3D. Hors ecran
    /// partage (camera sur toute la fenetre), le point droit devant tombe au centre du repere ; en
    /// ecran partage (camera 1 sur la moitie gauche, `world_to_viewport` rend une position de la
    /// fenetre), il tombe aussi au centre du repere de la `GuiCamera` du joueur 1, et non un quart de
    /// fenetre a gauche comme avec l'ancien calcul ; un point projete hors de la moitie est masque.
    #[test]
    fn projeter_au_dessus_suit_la_moitie_du_joueur_1() {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo, Viewport};
        let camera = |viewport: Option<(UVec2, UVec2)>| {
            let taille = viewport.map_or(UVec2::new(1920, 1080), |(_, t)| t);
            Camera {
                viewport: viewport.map(|(p, t)| Viewport { physical_position: p, physical_size: t, ..default() }),
                computed: ComputedCameraValues {
                    clip_from_view: bevy::camera::CameraProjection::get_clip_from_view(&PerspectiveProjection { aspect_ratio: taille.x as f32 / taille.y as f32, ..default() }),
                    target_info: Some(RenderTargetInfo { physical_size: UVec2::new(1920, 1080), scale_factor: 1.0 }),
                    ..default()
                },
                ..default()
            }
        };
        let mut fenetre = Window { resolution: bevy::window::WindowResolution::new(1920, 1080), ..default() };
        fenetre.resolution.set_scale_factor_override(Some(1.0));
        let oeil = GlobalTransform::IDENTITY;
        let devant = Vec3::new(0.0, 0.0, -10.0);

        // Hors ecran partage : le calcul d'avant (centre de la fenetre).
        let seul = camera(None);
        let p = projeter_au_dessus(&fenetre, None, &seul, &oeil, devant, 0.0, 7.0).unwrap();
        assert!(p.truncate().length() < 1e-3 && p.z == 7.0, "{p}");

        // Ecran partage : moitie gauche.
        let (pos, taille) = crate::ecran_partage::viewport_de(0, UVec2::new(1920, 1080));
        let gauche = camera(Some((pos, taille)));
        let zone = Some(ZoneDeLInterface::du_viewport(gauche.viewport.as_ref().unwrap(), 1.0));
        let vp = gauche.world_to_viewport(&oeil, devant).unwrap();
        assert!((vp - Vec2::new(480.0, 540.0)).length() < 1e-2, "Bevy rend une position de la fenetre : {vp}");
        let p = projeter_au_dessus(&fenetre, zone, &gauche, &oeil, devant, 0.0, 7.0).unwrap();
        assert!(p.truncate().length() < 1e-3, "centre de la moitie : {p}");
        let k = quest3d_gui::ui_scale::pixels_vers_unites(1080.0);
        let ancien = projeter_au_dessus(&fenetre, None, &gauche, &oeil, devant, 0.0, 7.0).unwrap();
        assert!((ancien.x + 480.0 * k).abs() < 1e-2, "ancien calcul : un quart de fenetre a gauche : {ancien}");
        // Hors du champ de la camera 1 (projete a droite de sa moitie) : masque.
        let a_droite = Vec3::new(30.0, 0.0, -10.0);
        assert!(gauche.world_to_viewport(&oeil, a_droite).unwrap().x >= 960.0);
        assert_eq!(projeter_au_dessus(&fenetre, zone, &gauche, &oeil, a_droite, 0.0, 7.0), None);
    }

    /// TSK-991 : les systemes qui projettent au-dessus des entites, avec leur nouveau parametre
    /// (`MoitieDuJoueur1` ou `Souris`), s'initialisent sans conflit d'acces.
    #[test]
    fn les_projections_modifiees_s_initialisent_sans_conflit() {
        let mut w = World::new();
        let mut programme = bevy::ecs::schedule::Schedule::default();
        programme.add_systems((
            render_role_icons_system,
            crate::noeuds_recolte::rendre_fleches_system,
            crate::chat_ui::render_chat_bubbles_system,
            crate::questgiver_status::render_questgiver_status_system,
            crate::nameplates::plaques_lua_system,
            crate::nameplates::nameplate_ui_system,
        ));
        programme.initialize(&mut w).expect("programme initialise");
    }
}
