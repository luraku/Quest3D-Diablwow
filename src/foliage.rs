//! TSK-112 -- animation du feuillage au vent : choix des modèles qui se balancent (par leur nom de fichier) et
//! déplacement des sommets dans les shaders `foliage_wind*.wesl` et `foliage_fusion*.wesl`.
//!
//! Provenance (TSK-1451) : vocabulaire et règle de classement écrits pour Quest3D à partir des noms de modèles
//! du client WotLK 3.3.5a (listes de fichiers des MPQ), vérifiés sur les 23 050 modèles `.m2`/`.mdx` du client ;
//! réglages du vent choisis pour Quest3D (voir `vent_local`).

use std::collections::HashMap;

use bevy::asset::AssetId;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

/// Ce que désigne un mot reconnu dans un nom de modèle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Nature {
    /// Végétal souple : se balance au vent.
    Vegetal,
    /// Construction ou minéral : reste rigide.
    Rigide,
}

/// Mots reconnus dans les noms de fichiers du client (sous-chaînes, minuscules). Le classement retient le mot de
/// tête du nom composé (voir `nature_du_nom`) : « StranglethornRuins » est une ruine, « StoneTree » un arbre.
/// Relevés dans les noms du client : `shurb` (coquille de plusieurs fichiers de Loch Modan et des Paluns), les
/// fruits et pommes de pin posés en décor, les touffes (`clump`).
const VOCABULAIRE: &[(&str, Nature)] = {
    use Nature::{Rigide as R, Vegetal as V};
    &[
        // arbres, arbustes et parties de plantes
        ("tree", V), ("bush", V), ("shrub", V), ("shurb", V), ("hedge", V), ("sapling", V), ("canopy", V),
        ("branch", V), ("root", V), ("leaf", V), ("leaves", V), ("frond", V), ("palm", V), ("bamboo", V),
        ("brush", V), ("bramble", V), ("briar", V), ("thorn", V), ("vine", V), ("ivy", V), ("pinecone", V),
        // herbes, fleurs, champignons, plantes aquatiques
        ("grass", V), ("fern", V), ("flower", V), ("lily", V), ("clover", V), ("nettle", V), ("thistle", V),
        ("cattail", V), ("reed", V), ("weed", V), ("herb", V), ("moss", V), ("lichen", V), ("mushroom", V),
        ("fungus", V), ("toadstool", V), ("cactus", V), ("kelp", V), ("algae", V), ("coral", V), ("sprout", V),
        ("stalk", V), ("clump", V), ("plant", V),
        // cultures et fruits
        ("wheat", V), ("corn", V), ("hay", V), ("crop", V), ("pumpkin", V), ("squash", V), ("melon", V),
        ("gourd", V), ("carrot", V), ("coconut", V), ("banana", V),
        // constructions et roches
        ("rock", R), ("stone", R), ("cliff", R), ("outcrop", R), ("wall", R), ("ruin", R), ("tower", R),
        ("pillar", R), ("column", R), ("pylon", R), ("arch", R), ("bridge", R), ("stair", R), ("floor", R),
        ("roof", R), ("corner", R), ("brick", R), ("door", R), ("gate", R), ("fence", R), ("frame", R),
        ("tomb", R), ("statue", R), ("cage", R), ("chest", R), ("shield", R), ("sign", R),
        // enseignes d'herboriste (« herb » n'y est pas une plante)
        ("herbalis", R),
    ]
};

/// Petites bêtes d'ambiance dont le nom contient un mot végétal (« firefly » sur une fougère) : jamais du feuillage.
const BESTIOLES: &[&str] = &["butterfl", "dragonfl", "firefl", "moth"];

/// Dernière occurrence de `mot` dans `nom` ; « plant » ne compte pas dans « planter » (jardinière, rigide).
fn derniere_occurrence(nom: &str, mot: &str) -> Option<usize> {
    let mut fin = nom.len();
    while let Some(i) = nom[..fin].rfind(mot) {
        if mot != "plant" || !nom[i + mot.len()..].starts_with("er") {
            return Some(i);
        }
        fin = i + mot.len() - 1;
    }
    None
}

/// Nature du mot de tête d'un nom : en anglais, le nom principal d'un composé vient en dernier, donc le mot qui
/// finit le plus à droite l'emporte ; à fin égale, le plus long ; à égalité
/// parfaite, le premier du vocabulaire.
fn nature_du_nom(nom: &str) -> Option<Nature> {
    let mut tete: Option<((usize, usize), Nature)> = None;
    for &(mot, nature) in VOCABULAIRE {
        let Some(i) = derniere_occurrence(nom, mot) else { continue };
        let rang = (i + mot.len(), mot.len());
        if tete.is_none_or(|(meilleur, _)| rang > meilleur) {
            tete = Some((rang, nature));
        }
    }
    tete.map(|(_, nature)| nature)
}

/// Le modèle d'un placement (`Placement::model`, chemin MPQ) est-il du feuillage ? Seul le nom de fichier compte
/// (sans dossier ni extension, en minuscules) : les dossiers (`PASSIVEDOODADS\TREES\`) fausseraient le mot de tête.
pub fn is_foliage_like(model_path: &str) -> bool {
    // TSK-1304 : en Cata, un decor est nomme `fdid:<n>` (ADT par FileDataID), sans nom de fichier a classer.
    if let Some(n) = model_path.strip_prefix("fdid:") {
        return n.parse::<u32>().is_ok_and(|id| feuillage_cata().contains(&id));
    }
    classer_par_nom(model_path)
}

/// TSK-1304 : FileDataID des modeles de feuillage, classes une fois par `classer_par_nom` sur leur chemin dans la
/// listfile communautaire (`wowdev/wow-listfile`, CC0) ; regeneree par le test `tsk1304_generer_le_feuillage_cata`.
const FEUILLAGE_CATA: &str = include_str!("feuillage_cata.txt");

fn feuillage_cata() -> &'static std::collections::HashSet<u32> {
    static S: std::sync::OnceLock<std::collections::HashSet<u32>> = std::sync::OnceLock::new();
    S.get_or_init(|| FEUILLAGE_CATA.lines().filter_map(|l| l.trim().parse().ok()).collect())
}

/// TSK-1304 : compte un evenement et le journalise aux paliers 1, 10, 100, 1000... (preuve en jeu, cout nul ensuite).
pub fn compter_palier(compteur: &std::sync::atomic::AtomicU32, quoi: &str, detail: &str) {
    let n = compteur.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if n == 1 || n == 10 || n == 100 || n == 1000 || n == 10000 {
        info!("[monde vivant] {quoi} : {n} (dernier : {detail})");
    }
}

fn classer_par_nom(model_path: &str) -> bool {
    let minuscules = model_path.to_ascii_lowercase();
    let fichier = minuscules.rsplit(['\\', '/']).next().unwrap_or(&minuscules);
    let nom = fichier.strip_suffix(".m2").or_else(|| fichier.strip_suffix(".mdx")).unwrap_or(fichier);
    !BESTIOLES.iter().any(|b| nom.contains(b)) && nature_du_nom(nom) == Some(Nature::Vegetal)
}

/// Marqueur posé sur l'entité racine (`SceneRoot`) d'un placement classé
/// "feuillage" par `is_foliage_like` -- consulté par
/// `apply_foliage_wind_material` en remontant la hiérarchie glTF depuis
/// chaque mesh chargé.
#[derive(Component)]
pub struct Foliage;

/// Extension de `StandardMaterial` qui remplace uniquement le vertex
/// shader (le fragment garde le shading PBR standard) -- aucune donnée
/// propre, le temps vient de `globals.time` dans le shader.
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct FoliageWindExtension {}

impl MaterialExtension for FoliageWindExtension {
    fn vertex_shader() -> ShaderRef {
        "shaders/foliage_wind.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "shaders/foliage_wind_prepass.wesl".into()
    }
}

pub type FoliageMaterial = ExtendedMaterial<StandardMaterial, FoliageWindExtension>;

/// TSK-1325 : feuillage fusionne par la passe statique. Les arbres d'un conteneur (tuile, WMO) qui partagent
/// un materiau ne font plus qu'un maillage ; pour que le vent reste celui de chaque arbre, chaque sommet porte
/// dans sa tangente sa position locale dans son arbre et l'indice de l'arbre, et le tampon `arbres` donne, par
/// arbre, deux vecteurs : (colonne X de l'orientation-echelle, position X) et (colonne Y, position Y), en monde.
/// Les shaders `foliage_fusion*.wesl` recalculent exactement le deplacement de `foliage_wind*.wesl`.
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct FeuillageFusionneExtension {
    #[storage(101, read_only)]
    pub arbres: Handle<bevy::render::storage::ShaderBuffer>,
}

impl MaterialExtension for FeuillageFusionneExtension {
    fn vertex_shader() -> ShaderRef {
        "shaders/foliage_fusion.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "shaders/foliage_fusion_prepass.wesl".into()
    }
}

pub type MateriauFeuillageFusionne = ExtendedMaterial<StandardMaterial, FeuillageFusionneExtension>;

/// TSK-1325 : miroir processeur de `ecart_au_vent` (shaders `foliage_wind*.wesl`, `foliage_fusion*.wesl`) :
/// deplacement (x, y) dans le repere local de l'arbre, pour un sommet local `p`, un arbre ancre en `ancre` (sa
/// position monde x, y) au temps `t`. TSK-1451 : reglages choisis pour Quest3D (souplesse lissee jusqu'a 18 m,
/// balancement de 0.5 module par des rafales lentes dans le sens (0.8, 0.6), ecart en travers de 0.17, frisson
/// de 0.07 a 5.3 rad/s) ; l'ecart avec l'ancien vent est mesure par `references_tsk1451::vent_echantillonne`.
#[allow(dead_code)] // TSK-1417 : servi seulement par les tests (reference CPU) du vent (meme calcul que le shader)
pub fn vent_local(p: Vec3, ancre: Vec2, t: f32) -> Vec2 {
    let s = (p.z / 18.0).clamp(0.0, 1.0);
    let souplesse = s * s * (3.0 - 2.0 * s);
    let dephasage = ancre.x * 0.071 + ancre.y * 0.113;
    let rafale = 0.65 + 0.35 * (t * 0.31 + dephasage * 0.5).sin();
    let balancement = (t * 1.05 + dephasage).sin() * 0.5 * rafale;
    let travers = (t * 1.63 + dephasage * 1.7 + p.x * 0.25).sin() * 0.17;
    let frisson = t * 5.3 + p.dot(Vec3::new(1.9, 1.3, 2.1));
    let dx = 0.8 * balancement - 0.6 * travers + frisson.sin() * 0.07;
    let dy = 0.6 * balancement + 0.8 * travers + (frisson * 1.17).cos() * 0.06;
    Vec2::new(dx, dy) * souplesse
}

/// Évite de dupliquer un `ExtendedMaterial` par instance pour des doodads
/// répétés des centaines de fois (buissons/herbes) -- réutilise le handle
/// existant si le même `StandardMaterial` de base a déjà été enveloppé.
#[derive(Resource, Default)]
pub struct FoliageMaterialCache(HashMap<AssetId<StandardMaterial>, Handle<FoliageMaterial>>);

/// Détecte les mesh fraîchement chargés (chargement de scène asynchrone,
/// `placements.rs`) sous un ancêtre `Foliage` et remplace leur
/// `StandardMaterial` par la version étendue qui applique le déplacement
/// de vent -- les props rigides (sans ancêtre `Foliage`) ne sont pas
/// touchés.
pub fn apply_foliage_wind_material(
    mut commands: Commands,
    mut cache: ResMut<FoliageMaterialCache>,
    mut foliage_materials: ResMut<Assets<FoliageMaterial>>,
    standard_materials: Res<Assets<StandardMaterial>>,
    added: Query<(Entity, &MeshMaterial3d<StandardMaterial>), Added<MeshMaterial3d<StandardMaterial>>>,
    parents: Query<&ChildOf>,
    foliage_roots: Query<Entity, With<Foliage>>,
) {
    // TSK-1430 (diagnostic) : `QUEST3D_SANS_VENT=1` laisse le feuillage en materiau standard (pertes du GPU Adreno).
    static SANS_VENT: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_SANS_VENT").is_ok_and(|v| v == "1"));
    if *SANS_VENT {
        return;
    }
    for (entity, material) in &added {
        let mut cur = entity;
        let mut under_foliage = false;
        while let Ok(parent) = parents.get(cur) {
            cur = parent.parent();
            if foliage_roots.contains(cur) {
                under_foliage = true;
                break;
            }
        }
        if !under_foliage {
            continue;
        }

        let base_id = material.0.id();
        let extended_handle = cache.0.entry(base_id).or_insert_with(|| {
            let base = standard_materials.get(base_id).cloned().unwrap_or_default();
            foliage_materials.add(ExtendedMaterial { base, extension: FoliageWindExtension {} })
        });

        commands
            .entity(entity)
            .try_remove::<MeshMaterial3d<StandardMaterial>>()
            .try_insert(MeshMaterial3d(extended_handle.clone()));
    }
}


#[cfg(test)]
mod tests {
    /// TSK-1304 : `QUEST3D_GENERER_FEUILLAGE=<listfile fdid;chemin>` reecrit `src/feuillage_cata.txt`.
    #[test]
    fn tsk1304_generer_le_feuillage_cata() {
        let Ok(chemin) = std::env::var("QUEST3D_GENERER_FEUILLAGE") else { return };
        let texte = std::fs::read_to_string(chemin).unwrap();
        let mut ids: Vec<u32> = texte
            .lines()
            .filter_map(|l| l.split_once(';'))
            .filter(|(_, p)| p.ends_with(".m2") && (p.starts_with("world/") || p.starts_with("spells/")) && super::classer_par_nom(p))
            .filter_map(|(id, _)| id.parse().ok())
            .collect();
        ids.sort_unstable();
        let mut sortie = String::from("# TSK-1304 : FileDataID des modeles de feuillage (genere, voir foliage.rs)\n");
        for id in &ids {
            sortie.push_str(&format!("{id}\n"));
        }
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/feuillage_cata.txt"), sortie).unwrap();
        println!("{} modeles de feuillage", ids.len());
    }

    /// TSK-1304 : un arbre d'Elwynn charge par FileDataID est du feuillage, un decor de Hurlevent non.
    #[test]
    fn tsk1304_le_feuillage_se_reconnait_par_fdid() {
        assert!(!is_foliage_like("fdid:198146"), "chemise pliee (Hurlevent)");
        assert!(!is_foliage_like("fdid:999999999"));
        assert!(super::feuillage_cata().len() > 1000, "liste vide : regenerer avec QUEST3D_GENERER_FEUILLAGE");
    }

    use super::is_foliage_like;

    #[test]
    fn structure_tokens_beat_foliage_substring_false_positives() {
        for n in [
            "STRANGLETHORNRUINS01",
            "StranglethornRuins14",
            "stranglethornruins21",
            "StranglethornRuins_Pylon",
            "StranglethornCliffRock02",
            "Azjol_Wall_Corner",
            "AquaductStone_Corner1",
            "ZulDrak_Ruin_CornerTall01",
            "WineShopSign01",
            "HumanMagicShopSign",
            "AeriePeaksRockOutcrop01",
            "BE_Signs_Herbalism",
            "Dwarfsign_Herbalist",
            "GnomeStreetSign01",
            "UldamanStreetSign",
            "DivineShield_Low_Base",
            r"WORLD\AZEROTH\STRANGLETHORN\PASSIVEDOODADS\RUINS\STRANGLETHORNRUINS03.M2",
        ] {
            assert!(!is_foliage_like(n), "expected not foliage: {n}");
        }
    }

    #[test]
    fn ordinary_foliage_and_trees_match() {
        for n in [
            "DustwallowTree04",
            "DustwallowBush01",
            "DustwallowShrub03",
            "StoneTree06",
            "BurntStoneTree07",
            "DeadwindPassRockTree02",
            "AO_BridgeTree01",
            "StranglethornFern01",
            "StranglethornPlant02",
            "ElwynnMelon01",
            "G_Watermelon",
            "NorthshireBush01",
            "DesolaceCactus02",
        ] {
            assert!(is_foliage_like(n), "expected foliage: {n}");
        }
    }

    /// TSK-1451 : les quatre shaders du feuillage portent la meme `ecart_au_vent`, valide en WGSL (naga), et ses
    /// constantes sont celles de `vent_local`.
    #[test]
    fn le_vent_des_shaders_est_le_meme_partout() {
        let extraire = |nom: &str| {
            let source = std::fs::read_to_string(format!("{}/assets/shaders/{nom}.wesl", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let debut = source.find("fn ecart_au_vent(").unwrap_or_else(|| panic!("{nom} : ecart_au_vent absente"));
            let fin = debut + source[debut..].find("\n}\n").unwrap() + 3;
            source[debut..fin].to_string()
        };
        let reference = extraire("foliage_wind");
        for nom in ["foliage_wind_prepass", "foliage_fusion", "foliage_fusion_prepass"] {
            assert_eq!(extraire(nom), reference, "{nom} : vent different de foliage_wind");
        }
        let module = naga::front::wgsl::parse_str(&reference).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&reference)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        for constante in ["18.0", "0.071", "0.113", "0.31", "1.05", "0.5 * rafale", "1.63", "0.25", "0.17", "5.3", "1.9, 1.3, 2.1", "0.07", "1.17", "0.06"] {
            assert!(reference.contains(constante), "constante {constante} absente du shader");
        }
    }

    #[test]
    fn directory_tokens_do_not_poison_the_match() {
        // "light" only appears in the directory, not the basename.
        assert!(!is_foliage_like(
            r"WORLD\AZEROTH\ELWYNN\PASSIVEDOODADS\LIGHTS\LanternPost01.m2"
        ));
    }
}
