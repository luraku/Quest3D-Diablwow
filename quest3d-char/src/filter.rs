//! TSK-375 : filtrage des sous-maillages (geosets) actifs pour un personnage/PNJ humanoïde,
//! extrait de `src/m2_loader.rs` (TSK-366) pour être partagé entre le client Bevy et tout
//! autre consommateur (ex. `npc_preview.rs`, outil CLI de validation visuelle autonome) sans
//! dupliquer -- ni faire diverger -- cette logique subtile.

/// Contexte de résolution nécessaire pour décider quels sous-maillages garder.
#[derive(Debug, Clone, Copy, Default)]
pub struct GeosetContext {
    /// Une texture de cape a été résolue pour cette entité (équipée ou par défaut)
    pub has_cape_texture: bool,
    /// TSK-1429 : gants (groupe 4), manches (groupe 8) et robe (groupe 13) imposés par l'équipement,
    /// cf. [`geosets_d_equipement`].
    pub equipement: GeosetsDEquipement,
    /// Un tabard 3D (geoset 1201) est équipé
    pub has_tabard: bool,
    /// PNJ humanoïde sans `CreatureDisplayInfoExtra` (ex. Frang, `extra_id == 0`)
    pub bare_npc: bool,
    /// `(hair_scalp_sid, (facial100_sid, facial200_sid, facial300_sid))` résolu depuis `CharGeosetIndex`
    pub selected: Option<(u16, (u16, u16, u16))>,
    /// TSK-1035 : boucle de ceinture 3D (`1801 + geosetGroup[0]` de la ceinture portée,
    /// cf. WoWee `equipment::kBeltBase`) ; `None` = pas de ceinture 3D, la taille nue 1801.
    pub belt_geoset: Option<u16>,
}

/// TSK-1035 : sous-maillage de boucle (groupe 18) d'une ceinture, d'apres son `geosetGroup[0]`.
pub fn belt_geoset_for(geoset_group_1: u32) -> Option<u16> {
    (geoset_group_1 > 0).then(|| 1801 + geoset_group_1 as u16)
}

/// TSK-1429 : géosets des gants, des manches et de la robe d'un personnage 3.3.5a habillé.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GeosetsDEquipement {
    /// `401 + geosetGroup[0]` des gants ; `None` = l'avant-bras nu 401.
    pub gants: Option<u16>,
    /// `801 + geosetGroup[0]` du torse, sinon de la chemise ; `None` = pas de manches (801 n'existe pas).
    pub manches: Option<u16>,
    /// `1301 + geosetGroup[2]` du torse, sinon des jambes (1302 = robe) ; `None` = jambes nues 1301.
    pub robe: Option<u16>,
    /// `501 + geosetGroup[0]` des bottes ; `None` = tibias nus 501 (rien sous une robe).
    pub bottes: Option<u16>,
    /// `901 + geosetGroup[1]` des jambes (genouillères) ; `None` = rien (901 n'existe pas).
    pub genouilleres: Option<u16>,
    /// `1101 + geosetGroup[0]` des jambes (jupette 1102, lourd 1104) ; `None` = rien (1101 n'existe pas).
    pub pantalon: Option<u16>,
}

impl GeosetsDEquipement {
    /// Une robe 3D est portée : genoux, pan de chemise et cuisses sont masqués.
    pub fn a_une_robe(&self) -> bool {
        self.robe.is_some()
    }
}

/// TSK-1429 : règle du client 3.3.5a pour les groupes 4, 5, 8, 9, 11 et 13.
///
/// `groupes(emplacement)` rend le `ItemDisplayInfo.geosetGroup[0..3]` de l'objet porté à
/// l'emplacement d'inventaire (3 chemise, 4 torse, 6 jambes, 7 pieds, 9 mains) ; `present(id)` dit si le
/// modèle de la race a ce sous-maillage. Sources :
/// - wowdev.wiki `DB/ItemDisplayInfo` (priorités) : « Gloves geosetGroup[0] (401 set) > Chest
///   geosetGroup[0] (801 set) > Shirt geosetGroup[0] (801 set) » et « Chest geosetGroup[2] (1301 set)
///   > Pants geosetGroup[2] (1301 set) > Boots geosetGroup[0] (501 set) » ;
/// - WoW Model Viewer (`WoWModel::refresh`) : « gloves - this is so gloves have preference over
///   shirt sleeves » : `if (cd.geosets[CG_GLOVES] > 1) cd.geosets[CG_WRISTBANDS] = 0;` ;
///   `WoWItem::load` : chemise/torse `CG_WRISTBANDS = 1 + geosetGroup[0]`, `CG_TROUSERS = 1 +
///   geosetGroup[2]`, gants `CG_GLOVES = 1 + geosetGroup[0]`, jambes `CG_TROUSERS = 1 + geosetGroup[2]`
///   (sauf sous une robe) ;
/// - wowdev, suite de la même chaîne : « Chest geosetGroup[2] (1301 set) > Pants geosetGroup[2] (1301 set)
///   > Boots geosetGroup[0] (501 set) > Pants geosetGroup[1] (901 set) » ; table des groupes : jambes
///   `geosetGroup[0]` -> 11, `[1]` -> 9, `[2]` -> 13 ; 9 et 11 {1: Default (No Geoset)}, 13 {1: Default}.
///   Une robe masque donc bottes, genouillères et groupe 11 ; des bottes à géoset masquent les genouillères.
///   Modèles 3.3.5a mesurés : 501-505, 902-903, 1102 et 1104, 1301-1302 (ni 901 ni 1101 : nus, ces
///   groupes ne dessinent rien ; jambes nues = 1301, comme WoWee `kGeosetBarePants`).
///
/// Des gants à géoset (`geosetGroup[0] > 0`) masquent donc les manches, même si leur géoset
/// n'existe pas dans le modèle (les gants retombent alors sur l'avant-bras nu 401 plutôt que de
/// laisser un bras sans main). Une manche ou une robe absente du modèle n'est pas dessinée
/// (wowdev : `801` est « none (DNE) »).
pub fn geosets_d_equipement(groupes: impl Fn(usize) -> Option<[u32; 3]>, present: impl Fn(u16) -> bool) -> GeosetsDEquipement {
    let valeur = |emplacement: usize, rang: usize| groupes(emplacement).map_or(0, |g| g[rang]).min(98) as u16;
    let gants_portes = valeur(9, 0);
    let gants = (gants_portes > 0).then(|| 401 + gants_portes).filter(|&id| present(id));
    let manches = if gants_portes > 0 {
        None
    } else {
        [4, 3].into_iter().map(|e| valeur(e, 0)).find(|&v| v > 0).map(|v| 801 + v).filter(|&id| present(id))
    };
    let robe = [4, 6].into_iter().map(|e| valeur(e, 2)).find(|&v| v > 0).map(|v| 1301 + v).filter(|&id| present(id));
    let sous_robe = |id: Option<u16>| id.filter(|_| robe.is_none());
    let bottes_portees = valeur(7, 0);
    let bottes = sous_robe((bottes_portees > 0).then(|| 501 + bottes_portees).filter(|&id| present(id)));
    let genouilleres = sous_robe((valeur(6, 1) > 0 && bottes_portees == 0).then(|| 901 + valeur(6, 1)).filter(|&id| present(id)));
    let pantalon = sous_robe((valeur(6, 0) > 0).then(|| 1101 + valeur(6, 0)).filter(|&id| present(id)));
    GeosetsDEquipement { gants, manches, robe, bottes, genouilleres, pantalon }
}

/// Décide si le sous-maillage d'id `sid` (`M2Submesh::id`) doit être rendu.
pub fn should_render_geoset(sid: u16, ctx: &GeosetContext) -> bool {
    let group = sid / 100;

    // Groupe 17 = overlay "yeux brillants" (DK/Night Elf), jamais activé faute de câblage
    if group == 17 {
        return false;
    }

    // TSK-1035 : groupe 18 = taille (1801, nue) ou boucle de ceinture 3D (1801 + valeur).
    // Toutes les variantes etaient dessinees l'une sur l'autre : chaque personnage portait
    // une grosse ceinture couleur chair. Sur les modeles HD, 1801 EST la taille : la
    // retirer ouvre un trou entre le torse et les jambes (cf. WoWee).
    if group == 18 {
        return sid == ctx.belt_geoset.unwrap_or(1801);
    }

    // Groupe 15 = mesh 3D de cape, affiché seulement si une texture de cape a été résolue
    if group == 15 && !ctx.has_cape_texture {
        return false;
    }

    // Groupe 13 = jambes (TSK-1429 : le seul `1301 + geosetGroup[2]` porté, 1302 la robe ; nues 1301).
    if group == 13 {
        return sid == ctx.equipement.robe.unwrap_or(1301);
    }

    // Groupe 12 = tabard 3D (1201), uniquement si un tabard est équipé
    if group == 12 && !ctx.has_tabard {
        return false;
    }

    // Groupe 4 (gants/poignets) : 401 est le poignet/avant-bras nu standard ; TSK-1429 : des gants
    // à géoset le remplacent par `401 + geosetGroup[0]`.
    if group == 4 {
        return sid == ctx.equipement.gants.unwrap_or(401);
    }

    // Groupe 5 (bottes/pieds) : 501 est le pied/cheville nu standard ; TSK-1429 : des bottes à géoset le
    // remplacent par `501 + geosetGroup[0]`, et une robe (jusqu'au sol) les masque.
    if group == 5 {
        return !ctx.equipement.a_une_robe() && sid == ctx.equipement.bottes.unwrap_or(501);
    }

    // Groupe 7 (oreilles, cf. WoWee `kGeosetDefaultEars=702`) : 702 est l'oreille standard
    // (701 est la variante masquée/trouée sans texture qui créait un trou noir sur la tempe)
    if group == 7 && sid != 702 {
        return false;
    }

    // Groupe 8 (manches 3D, TSK-1429) : le seul `801 + geosetGroup[0]` du torse ou de la chemise,
    // rien sans manches ou sous des gants à géoset.
    if group == 8 {
        return Some(sid) == ctx.equipement.manches;
    }

    // TSK-1035 : groupe 10 = pan de chemise (1002, seule variante du modele HD humain : un
    // rabat devant la taille, texture du bas du torse). Ce n'est pas un genou : dessine pour
    // tous, il faisait une bande couleur chair qui depasse sous la taille. WoWee ne le met
    // jamais dans le jeu nu (`bareCharacterGeosets`) ni ne l'ajoute pour un objet.
    if group == 10 {
        return false;
    }

    // TSK-1429 : groupes 9 (genouillères) et 11 (jupette, lourd) : le seul géoset de l'équipement, rien
    // sinon. Avant, 902 et 903, 1102 et 1104 étaient tous dessinés, l'un sur l'autre.
    if group == 9 {
        return Some(sid) == ctx.equipement.genouilleres;
    }
    if group == 11 {
        return Some(sid) == ctx.equipement.pantalon;
    }

    // Un seul geoset actif par canal cheveux (groupe 0) / pilosité faciale (groupes 1/2/3).
    if let Some((hair_sid, (f100, f200, f300))) = ctx.selected {
        if sid < 100 && sid != 0 && sid != hair_sid {
            return false;
        }
        if group == 1 && sid != f100 {
            return false;
        }
        if group == 2 && sid != f200 {
            return false;
        }
        if group == 3 && sid != f300 {
            return false;
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk1035_ceinture_3d_seulement_si_portee() {
        let nu = GeosetContext::default();
        assert!(should_render_geoset(1801, &nu), "la taille nue doit rester");
        assert!(!should_render_geoset(1802, &nu) && !should_render_geoset(1803, &nu));
        let ceinture = GeosetContext { belt_geoset: belt_geoset_for(1), ..Default::default() };
        assert!(should_render_geoset(1802, &ceinture));
        assert!(!should_render_geoset(1801, &ceinture) && !should_render_geoset(1803, &ceinture));
        assert_eq!(belt_geoset_for(0), None);
    }

    /// Les sous-maillages des groupes 4, 8 et 13 du modèle humain 3.3.5a (mesurés, TSK-1429).
    fn present_humain(id: u16) -> bool {
        matches!(id, 401..=404 | 501..=505 | 802 | 803 | 902 | 903 | 1102 | 1104 | 1301 | 1302)
    }

    fn rendus(ctx: &GeosetContext, groupe: u16) -> Vec<u16> {
        (groupe * 100..groupe * 100 + 100).filter(|&s| should_render_geoset(s, ctx)).collect()
    }

    fn habille(chemise: [u32; 3], torse: [u32; 3], jambes: [u32; 3], gants: [u32; 3]) -> GeosetContext {
        chausse(chemise, torse, jambes, [0; 3], gants)
    }

    fn chausse(chemise: [u32; 3], torse: [u32; 3], jambes: [u32; 3], bottes: [u32; 3], gants: [u32; 3]) -> GeosetContext {
        let equipement = geosets_d_equipement(
            |e| match e {
                3 => Some(chemise),
                4 => Some(torse),
                6 => Some(jambes),
                7 => Some(bottes),
                9 => Some(gants),
                _ => None,
            },
            present_humain,
        );
        GeosetContext { equipement, ..Default::default() }
    }

    #[test]
    fn tsk1429_manches_du_torse_sinon_de_la_chemise() {
        let rien = [0; 3];
        assert_eq!(rendus(&GeosetContext::default(), 8), Vec::<u16>::new(), "nu : aucune manche");
        assert_eq!(rendus(&habille(rien, [1, 0, 0], rien, rien), 8), vec![802]);
        assert_eq!(rendus(&habille([2, 0, 0], [1, 0, 0], rien, rien), 8), vec![802], "le torse passe avant la chemise");
        assert_eq!(rendus(&habille([2, 0, 0], rien, rien, rien), 8), vec![803], "sans manches au torse, celles de la chemise");
        assert_eq!(rendus(&habille(rien, rien, rien, rien), 8), Vec::<u16>::new());
        // 804 n'existe pas dans le modèle : rien plutôt qu'une autre manche.
        assert_eq!(rendus(&habille(rien, [3, 0, 0], rien, rien), 8), Vec::<u16>::new());
    }

    #[test]
    fn tsk1429_les_gants_passent_avant_les_manches() {
        let rien = [0; 3];
        let ctx = habille([1, 0, 0], [2, 0, 0], rien, [2, 0, 0]);
        assert_eq!(rendus(&ctx, 8), Vec::<u16>::new(), "des gants à géoset masquent les manches");
        assert_eq!(rendus(&ctx, 4), vec![403]);
        // Gants sans géoset : manches et avant-bras nu.
        let ctx = habille(rien, [2, 0, 0], rien, [0, 1, 0]);
        assert_eq!((rendus(&ctx, 8), rendus(&ctx, 4)), (vec![803], vec![401]));
        // Gants dont le géoset manque au modèle : avant-bras nu, manches toujours masquées.
        let ctx = habille(rien, [1, 0, 0], rien, [5, 0, 0]);
        assert_eq!((rendus(&ctx, 8), rendus(&ctx, 4)), (vec![], vec![401]));
    }

    #[test]
    fn tsk1429_robe_du_torse_sinon_des_jambes_un_seul_geoset() {
        let rien = [0; 3];
        let ctx = habille(rien, [1, 0, 1], rien, rien);
        assert_eq!(rendus(&ctx, 13), vec![1302], "1301 et 1302 ne sont plus dessinés ensemble");
        assert_eq!(rendus(&ctx, 8), vec![802], "une robe garde ses manches");
        assert!(rendus(&ctx, 9).is_empty() && rendus(&ctx, 11).is_empty());
        assert_eq!(rendus(&habille(rien, rien, [0, 0, 1], rien), 13), vec![1302], "jambes en robe (kilt)");
        assert_eq!(rendus(&habille(rien, [1, 0, 0], rien, rien), 13), vec![1301], "sans robe, les jambes nues 1301");
        assert_eq!(rendus(&habille(rien, rien, rien, rien), 5), vec![501], "sans bottes, tibias nus");
    }

    /// TSK-1429 suite : bottes (groupe 5), genouillères (9), groupe 11, et leurs priorités avec la robe.
    #[test]
    fn tsk1429_bottes_genouilleres_et_groupe_11() {
        let rien = [0; 3];
        let nu = GeosetContext::default();
        assert_eq!((rendus(&nu, 5), rendus(&nu, 9), rendus(&nu, 11), rendus(&nu, 13)), (vec![501], vec![], vec![], vec![1301]), "nu");
        // Bottes hautes (geosetGroup[0] = 1) : 502 seul.
        assert_eq!(rendus(&chausse(rien, rien, rien, [1, 0, 0], rien), 5), vec![502]);
        // Genouillères : 901 + geosetGroup[1] des jambes, seulement sans bottes à géoset.
        let jambes = [0, 2, 0];
        assert_eq!(rendus(&habille(rien, rien, jambes, rien), 9), vec![903]);
        assert_eq!(rendus(&chausse(rien, rien, jambes, [2, 0, 0], rien), 9), Vec::<u16>::new(), "les bottes passent avant");
        assert_eq!(rendus(&chausse(rien, rien, jambes, [0, 1, 0], rien), 9), vec![903], "bottes sans géoset");
        // Groupe 11 : 1101 + geosetGroup[0] des jambes ; 1103 n'existe pas.
        assert_eq!(rendus(&habille(rien, rien, [1, 0, 0], rien), 11), vec![1102]);
        assert_eq!(rendus(&habille(rien, rien, [3, 0, 0], rien), 11), vec![1104]);
        assert_eq!(rendus(&habille(rien, rien, [2, 0, 0], rien), 11), Vec::<u16>::new());
        // Sous une robe (torse ou jambes « Robe_*_Pant » [3, 1, 1]) : ni bottes, ni genouillères, ni groupe 11.
        for ctx in [chausse(rien, [1, 0, 1], [3, 1, 0], [1, 0, 0], rien), chausse(rien, rien, [3, 1, 1], [1, 0, 0], rien)] {
            assert_eq!((rendus(&ctx, 5), rendus(&ctx, 9), rendus(&ctx, 11), rendus(&ctx, 13)), (vec![], vec![], vec![], vec![1302]));
        }
    }

    #[test]
    fn tsk1035_pan_de_chemise_jamais_dessine() {
        assert!(!should_render_geoset(1002, &GeosetContext::default()));
        assert!(should_render_geoset(1301, &GeosetContext::default()), "les cuisses restent (1301, TSK-1429)");
    }

    #[test]
    fn eye_glow_group_always_hidden() {
        let ctx = GeosetContext::default();
        assert!(!should_render_geoset(1701, &ctx));
    }

    #[test]
    fn cape_group_hidden_without_cape_texture() {
        let ctx = GeosetContext { has_cape_texture: false, ..Default::default() };
        assert!(!should_render_geoset(1501, &ctx));
        let ctx_with_cape = GeosetContext { has_cape_texture: true, ..Default::default() };
        assert!(should_render_geoset(1501, &ctx_with_cape));
    }

    #[test]
    fn bare_npc_keeps_only_default_ear_variant() {
        let ctx = GeosetContext { bare_npc: true, ..Default::default() };
        assert!(should_render_geoset(702, &ctx));
        assert!(!should_render_geoset(701, &ctx));
    }

    #[test]
    fn bare_npc_hides_equipment_groups() {
        let ctx = GeosetContext { bare_npc: true, ..Default::default() };
        assert!(should_render_geoset(401, &ctx)); // poignet nu de base conservé
        assert!(!should_render_geoset(402, &ctx)); // gants 3D masqués
        assert!(should_render_geoset(1301, &ctx)); // jambes nues (TSK-1429)
        assert!(!should_render_geoset(1302, &ctx)); // robe 3D masquée
        assert!(!should_render_geoset(1201, &ctx)); // tabard 3D masqué
    }

    #[test]
    fn hair_and_facial_channels_keep_only_selected_variant() {
        let ctx = GeosetContext { selected: Some((5, (101, 200, 300))), ..Default::default() };
        assert!(should_render_geoset(5, &ctx));
        assert!(!should_render_geoset(6, &ctx));
        assert!(should_render_geoset(0, &ctx)); // toujours conservé
        assert!(should_render_geoset(101, &ctx));
        assert!(!should_render_geoset(102, &ctx));
        assert!(should_render_geoset(200, &ctx));
        assert!(should_render_geoset(300, &ctx));
    }
}
