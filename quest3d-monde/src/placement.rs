//! TSK-313 puis TSK-1426 : enregistrement de placement (M2/WMO d'une tuile), produit par les deux
//! backends de monde : lu dans `adt_<tx>_<ty>.json` par `quest3d-bake`, ou assemble en memoire depuis
//! le MDDF/MODF de l'ADT par le chargement natif du client.

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Placement {
    pub hash: String,
    pub kind: String,
    /// Chemin MPQ du modèle (ex. `WORLD/AZEROTH/ELWYNN/PASSIVEDOODADS/
    /// STATUE/LIONSTATUE.m2`) -- utilisé pour les overrides d'orientation
    /// spécifiques à certains jeux de modèles (cf. `statue_yaw_flip`,
    /// TSK-081).
    #[serde(default)]
    pub model: String,
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub scale: f32,
    /// TSK-767 : `unique_id` du WMO dont ce placement fait partie (le bâtiment lui-même ou l'un
    /// de ses doodads). Un grand WMO figure dans le MODF de chaque tuile qu'il recouvre ; ce
    /// champ permet de ne l'instancier qu'une fois (comme `preparedWmoUniqueIds_` de WoWee).
    /// Absent du JSON baké : `None`, aucun partage.
    #[serde(default)]
    pub wmo_unique_id: Option<u32>,
    /// MODF `nameSet` du WMO : avec `WMOID`, cle de `WMOAreaTable.dbc` (meme batiment, autre ville).
    #[serde(default)]
    pub name_set: u16,
}

impl Placement {
    /// TSK-932 : un seul test « est un WMO » (par `kind` ou par extension du modele).
    pub fn est_un_wmo(&self) -> bool {
        self.kind.eq_ignore_ascii_case("wmo") || self.model.to_ascii_lowercase().ends_with(".wmo")
    }

    /// TSK-932 : un seul test « est un M2 » (`kind`, `.m2` ou `.mdx`).
    pub fn est_un_m2(&self) -> bool {
        if self.kind.eq_ignore_ascii_case("m2") {
            return true;
        }
        let m = self.model.to_ascii_lowercase();
        m.ends_with(".m2") || m.ends_with(".mdx")
    }
}
