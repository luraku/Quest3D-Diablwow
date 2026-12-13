//! TSK-1009 etape 5 -- les effets de sorts (`assets/vfx/<profil>`), portage de la chaine Python
//! `wow_spell_visuals.py`, `wow_spell_vfx_table.py`, `wow_spell_vfx_geometry_patch.py`,
//! `wow_spell_textures.py` et `wow_vfx_profiles.py`, morceau par morceau :
//! 1. `chaine` : sorts -> modeles d'effet par phase ;
//! 2. `emetteurs` : particules et rubans des modeles, table `spell_vfx_full_table.json` ;
//! 3. `geometrie` : maillages des modeles, `spell_vfx_geometry_table.json` ;
//! 4. `textures` : BLP en PNG, `vfx_textures.pak` ;
//! 5. `publication` : generation immuable et `manifest.json`, lus par `quest3d_vfx::datasets`.

pub mod chaine;
pub mod emetteurs;
pub mod geometrie;
pub mod publication;
pub mod textures;
