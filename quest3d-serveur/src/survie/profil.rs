//! TSK-1157 : ce qui survit d'une partie de survie a l'autre (fiche § 4 et § 9) : la reserve des
//! objets trouves, l'etat du butin (compteur de malchance des legendaires) et des statistiques.
//! Fichier JSON local, a cote des personnages du serveur.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::arbre::{eclats_de_partie, Noeud};
use super::butin::{EtatDuButin, Objet};

/// TSK-1190 : la progression d'un archetype (un heros par classe, TSK-1157 Q2) : son coffre (tout ce
/// qu'il a gagne), son XP propre (non partagee entre heros) et les zones qu'il a finies.
/// L'ouverture des zones n'est plus ici mais dans `Profil::zones_terminees` (progression du compte).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilDArchetype {
    pub coffre: Vec<Objet>,
    /// XP du heros (son niveau : `niveau`). Deja par archetype avant TSK-1157 : un ancien profil la
    /// garde telle quelle, au heros qui l'a gagnee.
    pub xp: u64,
    /// Zones que ce heros a finies (boss final vaincu) : suivi seulement, l'ouverture est celle du compte.
    pub boss_battus: BTreeSet<u32>,
    pub parties: u32,
    pub victoires: u32,
    /// TSK-1189 C02 : or gagne par cet archetype (cuivre).
    pub or_: u64,
    /// TSK-1189 C04 : objets equipes (un par emplacement), sortis du coffre.
    pub equipe: Vec<Objet>,
    /// TSK-1157 Q1 : solde d'eclats du heros (un ancien profil : 0).
    pub eclats: u64,
    /// TSK-1157 Q1 : noeuds achetes de son arbre (codes de `arbre::Noeud`).
    pub arbre: BTreeSet<String>,
}

impl ProfilDArchetype {
    /// TSK-1189 C04 : equipe l'objet `i` du coffre ; celui du meme emplacement retourne au coffre.
    pub fn equiper(&mut self, i: usize) -> Result<&Objet, String> {
        if i >= self.coffre.len() {
            return Err(format!("Pas d'objet {i} dans le coffre ({} objet(s)).", self.coffre.len()));
        }
        let o = self.coffre.remove(i);
        if let Some(k) = self.equipe.iter().position(|e| e.emplacement == o.emplacement) {
            let ancien = self.equipe.remove(k);
            self.coffre.push(ancien);
        }
        self.equipe.push(o);
        Ok(self.equipe.last().unwrap())
    }

    /// TSK-1189 C04 : retire l'objet equipe `i`, qui retourne au coffre.
    pub fn retirer(&mut self, i: usize) -> Result<&Objet, String> {
        if i >= self.equipe.len() {
            return Err(format!("Pas d'objet equipe {i}."));
        }
        let o = self.equipe.remove(i);
        self.coffre.push(o);
        Ok(self.coffre.last().unwrap())
    }

    /// TSK-1157 Q1 : le noeud `n` est achete.
    pub fn a_le_noeud(&self, n: Noeud) -> bool {
        self.arbre.contains(&n.code())
    }

    /// TSK-1157 Q1 : achat du noeud `n` pour un heros a `branches` branches de sort. Refuse un noeud
    /// inconnu de ce heros, deja achete, dont le prerequis (noeud precedent de la branche) manque, ou
    /// trop cher pour le solde.
    pub fn acheter(&mut self, n: Noeud, branches: usize) -> Result<u64, String> {
        if n.branche().is_some_and(|b| usize::from(b) >= branches) {
            return Err(format!("Pas de branche {} pour ce héros ({branches} sorts).", n.branche().unwrap_or(0)));
        }
        if self.a_le_noeud(n) {
            return Err(format!("{} : déjà acquis.", n.nom()));
        }
        if let Some(p) = n.prerequis().filter(|p| !self.a_le_noeud(*p)) {
            return Err(format!("{} : achetez d'abord {} ({}).", n.nom(), p.nom(), p.code()));
        }
        if self.eclats < n.cout() {
            return Err(format!("{} : {} éclats requis, {} en réserve.", n.nom(), n.cout(), self.eclats));
        }
        self.eclats -= n.cout();
        self.arbre.insert(n.code());
        Ok(self.eclats)
    }

    /// TSK-1157 Q1 : remboursement de tout l'arbre (entre les parties) : les eclats depenses reviennent
    /// en totalite. Rend le montant rendu.
    pub fn rembourser(&mut self) -> u64 {
        let rendu: u64 = std::mem::take(&mut self.arbre).iter().filter_map(|c| Noeud::lire(c)).map(Noeud::cout).sum();
        self.eclats += rendu;
        rendu
    }

    /// Niveau du heros, d'apres sa seule XP.
    pub fn niveau(&self) -> u32 {
        super::zones::niveau_du_heros(self.xp)
    }
}

/// XP de heros rapportee par une partie : un point par ennemi vaincu, 10 par niveau de partie
/// atteint, 200 pour une victoire (le boss final de la zone).
pub fn xp_de_partie(tues: u32, niveau: u32, victoire: bool) -> u64 {
    u64::from(tues) + 10 * u64::from(niveau) + if victoire { 200 } else { 0 }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profil {
    /// TSK-1190 : progression par identifiant d'archetype.
    pub archetypes: BTreeMap<u32, ProfilDArchetype>,
    pub reserve: Vec<Objet>,
    pub etat_du_butin: EtatDuButin,
    pub parties: u32,
    pub victoires: u32,
    pub meilleur_temps_s: f32,
    pub meilleur_niveau: u32,
    /// TSK-1189 C02 : or de toutes les parties (cuivre).
    pub or_: u64,
    /// TSK-1157 Q3 : zones finies par un heros quelconque (boss final vaincu). La zone N+1 est ouverte
    /// a tous les heros des que N y est (`zones::ouverte`).
    pub zones_terminees: BTreeSet<u32>,
}

impl Profil {
    /// Le profil enregistre, ou un profil vide (fichier absent ou illisible).
    pub fn charger(chemin: &Path) -> Self {
        let mut p: Self = std::fs::read_to_string(chemin).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        p.migrer();
        p
    }

    /// TSK-1157 : migration douce d'un profil d'avant les decisions du 2026-11-30. Les zones finies par
    /// chaque archetype (`boss_battus`) deviennent des zones finies du compte ; l'XP reste a l'archetype
    /// qui l'a gagnee. Les zones qu'un archetype avait ouvertes par son seul niveau (regle abandonnee)
    /// ne sont pas reprises. Idempotente : relancee a chaque chargement, elle ne fait qu'une union.
    pub fn migrer(&mut self) {
        let finies: Vec<u32> = self.archetypes.values().flat_map(|a| a.boss_battus.iter().copied()).collect();
        self.zones_terminees.extend(finies);
    }

    /// TSK-1157 Q3 : la zone `n` est ouverte pour tous les heros du compte.
    pub fn zone_ouverte(&self, n: u32) -> bool {
        super::zones::ouverte(n, &self.zones_terminees)
    }

    /// Les zones ouvertes, dans l'ordre.
    pub fn zones_ouvertes(&self) -> Vec<u32> {
        super::zones::ZONES.iter().map(|z| z.n).filter(|n| self.zone_ouverte(*n)).collect()
    }

    pub fn enregistrer(&self, chemin: &Path) -> std::io::Result<()> {
        if let Some(d) = chemin.parent() {
            std::fs::create_dir_all(d)?;
        }
        let texte = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        // Ecrit a cote puis renomme : un arret au milieu ne perd pas la reserve.
        let provisoire = chemin.with_extension("json.tmp");
        std::fs::write(&provisoire, texte)?;
        std::fs::rename(provisoire, chemin)
    }

    /// Fin d'une partie : les objets trouves entrent dans la reserve, les records sont mis a jour.
    pub fn clore(&mut self, objets: &[Objet], etat: &EtatDuButin, victoire: bool, temps_s: f32, niveau: u32) {
        self.reserve.extend(objets.iter().cloned());
        self.etat_du_butin = etat.clone();
        self.parties += 1;
        self.victoires += u32::from(victoire);
        self.meilleur_temps_s = self.meilleur_temps_s.max(temps_s);
        self.meilleur_niveau = self.meilleur_niveau.max(niveau);
    }

    /// TSK-1189 C02 : l'or d'une partie s'ajoute au total, et a l'archetype qui l'a gagne.
    pub fn gagner_de_l_or(&mut self, archetype: u32, cuivre: u32) {
        self.or_ += u64::from(cuivre);
        if archetype != 0 {
            self.archetypes.entry(archetype).or_default().or_ += u64::from(cuivre);
        }
    }

    /// TSK-1157 Q1 : verse au heros `archetype` les eclats d'une partie (meme une defaite) et les rend.
    /// `zone` : la zone de la partie (son rang multiplie le gain) ; la prime de premiere fin vaut si la
    /// partie est une victoire dans une zone qu'aucun heros du compte n'avait finie : a appeler AVANT
    /// `clore_l_archetype`, qui la marque finie. Sans heros (0), rien.
    /// TSK-1157 (« Donne un bonus », 2026-11-30) : + 1 eclat par niveau du heros, son niveau au debut de
    /// la partie (avant l'XP qu'elle rapporte, d'ou l'appel avant `clore_l_archetype`).
    pub fn verser_les_eclats(&mut self, archetype: u32, zone: Option<u32>, temps_s: f32, boss: u32, victoire: bool) -> u64 {
        if archetype == 0 {
            return 0;
        }
        let rang = zone.and_then(super::zones::rang);
        let premiere_fin = victoire && zone.is_some_and(|z| !self.zones_terminees.contains(&z));
        let niveau = self.archetypes.get(&archetype).map_or(1, |a| a.niveau());
        let gagnes = eclats_de_partie(temps_s, boss, victoire, premiere_fin, rang, niveau);
        self.archetypes.entry(archetype).or_default().eclats += gagnes;
        gagnes
    }

    /// TSK-1190 : fin d'une partie de l'archetype `archetype` (0 : sans archetype, rien a ranger) dans la
    /// zone `zone` (si elle est connue) : ses objets vont dans son coffre, son XP (a lui seul) monte, et
    /// une victoire marque la zone comme finie, pour lui (suivi) et pour le compte (ouverture de la
    /// suivante pour tous les heros, TSK-1157 Q3).
    pub fn clore_l_archetype(&mut self, archetype: u32, zone: Option<u32>, objets: &[Objet], victoire: bool, tues: u32, niveau: u32) {
        if archetype == 0 {
            return;
        }
        let a = self.archetypes.entry(archetype).or_default();
        a.coffre.extend(objets.iter().cloned());
        a.xp += xp_de_partie(tues, niveau, victoire);
        a.parties += 1;
        a.victoires += u32::from(victoire);
        if let (true, Some(z)) = (victoire, zone) {
            a.boss_battus.insert(z);
            self.zones_terminees.insert(z);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survie::butin::{Emplacement, Rarete};

    #[test]
    fn la_reserve_s_accumule_et_survit_a_l_enregistrement() {
        let dossier = std::env::temp_dir().join(format!("q3d_profil_{}", std::process::id()));
        let chemin = dossier.join("survie_profil.json");
        let objet = Objet { emplacement: Emplacement::Arme, rarete: Rarete::Rare, niveau: 14, affixes: vec![], ensemble: None, legendaire: None };
        let mut p = Profil::charger(&chemin);
        assert_eq!(p.parties, 0);
        p.clore(std::slice::from_ref(&objet), &EtatDuButin { coffres_sans_legendaire: 4, legendaires_obtenus: vec![] }, false, 312.0, 7);
        p.clore(std::slice::from_ref(&objet), &EtatDuButin::default(), true, 900.0, 15);
        p.enregistrer(&chemin).unwrap();
        let relu = Profil::charger(&chemin);
        assert_eq!((relu.reserve.len(), relu.parties, relu.victoires, relu.meilleur_niveau), (2, 2, 1, 15));
        assert_eq!(relu.meilleur_temps_s, 900.0);
        let _ = std::fs::remove_dir_all(dossier);
    }

    /// TSK-1189 C04 : equiper prend l'objet du coffre et rend au coffre celui du meme emplacement ;
    /// retirer le rend au coffre ; un indice hors limites est refuse.
    #[test]
    fn equiper_et_retirer_passent_par_le_coffre() {
        let o = |e, n| Objet { emplacement: e, rarete: Rarete::Rare, niveau: n, affixes: vec![], ensemble: None, legendaire: None };
        let mut a = ProfilDArchetype { coffre: vec![o(Emplacement::Arme, 10), o(Emplacement::Arme, 12), o(Emplacement::Pieds, 11)], ..Default::default() };
        a.equiper(0).unwrap();
        a.equiper(0).unwrap();
        assert_eq!(a.equipe.iter().map(|o| o.niveau).collect::<Vec<_>>(), vec![12], "une seule arme : la seconde remplace la premiere");
        assert_eq!(a.coffre.iter().map(|o| o.niveau).collect::<Vec<_>>(), vec![11, 10]);
        assert!(a.equiper(9).is_err());
        a.retirer(0).unwrap();
        assert!(a.equipe.is_empty());
        assert_eq!(a.coffre.len(), 3);
    }

    /// TSK-1189 C02 : l'or d'une partie s'ajoute au total et a son archetype, et survit au fichier.
    #[test]
    fn l_or_s_accumule_par_archetype() {
        let mut p = Profil::default();
        p.gagner_de_l_or(8, 1500);
        p.gagner_de_l_or(8, 500);
        p.gagner_de_l_or(0, 7);
        assert_eq!((p.or_, p.archetypes[&8].or_), (2007, 2000));
        let relu: Profil = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(relu.archetypes[&8].or_, 2000);
    }

    /// TSK-1190 / TSK-1157 Q2 : chaque heros a son coffre et son XP, non partagee.
    #[test]
    fn chaque_heros_a_son_coffre_et_son_xp_non_partagee() {
        let objet = Objet { emplacement: Emplacement::Arme, rarete: Rarete::Rare, niveau: 14, affixes: vec![], ensemble: None, legendaire: None };
        let mut p = Profil::default();
        p.clore_l_archetype(10, Some(1), std::slice::from_ref(&objet), false, 140, 5);
        p.clore_l_archetype(8, Some(1), &[objet.clone(), objet.clone()], true, 900, 19);
        p.clore_l_archetype(0, Some(1), &[objet], true, 10, 1);
        let druide = &p.archetypes[&10];
        let mage = &p.archetypes[&8];
        assert_eq!((druide.coffre.len(), druide.xp, druide.parties), (1, 190, 1));
        assert_eq!((mage.coffre.len(), mage.xp, mage.victoires), (2, 900 + 190 + 200, 1));
        assert_eq!((druide.niveau(), mage.niveau()), (1, 3), "l'XP du mage ne monte pas le druide");
        assert!(!p.archetypes.contains_key(&1), "un heros qui n'a pas joue n'a rien");
        let relu: Profil = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(relu.archetypes[&8].boss_battus, BTreeSet::from([1]));
        assert_eq!(relu.archetypes[&10].xp, 190);
        assert_eq!(p.archetypes.len(), 2);
    }

    /// TSK-1157 Q3 : finir la zone 1 avec un heros ouvre la zone 2 a tout le compte, y compris aux
    /// heros qui n'ont jamais joue ; une defaite n'ouvre rien ; une partie sans zone non plus.
    #[test]
    fn finir_une_zone_avec_un_heros_ouvre_la_suivante_a_tous() {
        let mut p = Profil::default();
        assert_eq!(p.zones_ouvertes(), vec![1]);
        p.clore_l_archetype(3, Some(1), &[], false, 500, 12);
        p.clore_l_archetype(3, None, &[], true, 500, 12);
        assert_eq!(p.zones_ouvertes(), vec![1], "defaite en zone 1, victoire sans zone : rien");
        p.clore_l_archetype(3, Some(1), &[], true, 900, 20);
        assert_eq!(p.zones_ouvertes(), vec![1, 2]);
        // Le druide (jamais joue, niveau 1) a la zone 2 ; il finit la 2, le chasseur a la suivante
        // (TSK-1427 : le Gouffre de Ragefeu, zone 21, qui suit Durotar dans la progression).
        assert!(p.zone_ouverte(2));
        p.clore_l_archetype(10, Some(2), &[], true, 300, 10);
        assert_eq!(p.zones_ouvertes(), vec![1, 2, 21]);
        assert_eq!(p.archetypes[&10].niveau(), 2, "le druide n'a que sa propre XP (310)");
        let relu: Profil = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(relu.zones_terminees, BTreeSet::from([1, 2]));
    }

    /// TSK-1157 : un profil d'avant les decisions du 2026-11-30 (zones par archetype, sans
    /// `zones_terminees`) se charge : ses zones finies deviennent celles du compte, l'XP reste au heros.
    #[test]
    fn un_ancien_profil_se_migre_en_douceur() {
        let dossier = std::env::temp_dir().join(format!("q3d_profil_migr_{}", std::process::id()));
        let chemin = dossier.join("survie_profil.json");
        std::fs::create_dir_all(&dossier).unwrap();
        let ancien = r#"{"archetypes":{"8":{"coffre":[],"xp":2000,"boss_battus":[1,2],"parties":5,"victoires":2},"1":{"xp":300,"boss_battus":[]}},"parties":7,"victoires":2}"#;
        std::fs::write(&chemin, ancien).unwrap();
        let p = Profil::charger(&chemin);
        assert_eq!(p.zones_terminees, BTreeSet::from([1, 2]));
        // TSK-1427 : apres Durotar vient le Gouffre de Ragefeu (21).
        assert_eq!(p.zones_ouvertes(), vec![1, 2, 21]);
        assert_eq!((p.archetypes[&8].xp, p.archetypes[&1].xp), (2000, 300));
        assert_eq!((p.archetypes[&8].niveau(), p.archetypes[&1].niveau()), (4, 2));
        p.enregistrer(&chemin).unwrap();
        assert_eq!(Profil::charger(&chemin).zones_terminees, BTreeSet::from([1, 2]), "relance sans effet");
        let _ = std::fs::remove_dir_all(dossier);
    }

    /// TSK-1157 Q1 : eclats verses au heros joue, meme en defaite ; prime de premiere fin une seule fois
    /// par zone pour le compte (avant `clore_l_archetype`) ; rang de la zone ; sans heros, rien.
    /// Bonus de niveau (2026-11-30) : + niveau du heros (1 au depart), avant le multiplicateur.
    #[test]
    fn les_eclats_se_versent_au_heros_joue() {
        let mut p = Profil::default();
        // Defaite a 8 min en zone 1 avec un boss, heros niveau 1 : 8 + 5 + 1.
        assert_eq!(p.verser_les_eclats(3, Some(1), 490.0, 1, false), 14);
        p.clore_l_archetype(3, Some(1), &[], false, 50, 5);
        // Premiere victoire en zone 1 : 50 + 25 + 1.
        assert_eq!(p.verser_les_eclats(3, Some(1), 900.0, 4, true), 76);
        p.clore_l_archetype(3, Some(1), &[], true, 500, 15);
        assert_eq!(p.archetypes[&3].niveau(), 3, "950 XP");
        // Une autre victoire en zone 1, par un autre heros (niveau 1) : sans prime (deja finie sur le compte).
        assert_eq!(p.verser_les_eclats(8, Some(1), 900.0, 4, true), 51);
        assert_eq!((p.archetypes[&3].eclats, p.archetypes[&8].eclats), (90, 51), "eclats par heros");
        // Zone 21 (Gouffre de Ragefeu, rang 3) : (10 + 10 + 1) x 1,2 = 25,2.
        assert_eq!(p.verser_les_eclats(8, Some(21), 600.0, 2, false), 25);
        // Heros niveau 3 : + 3 ; sans zone : x 1 ; sans heros : rien.
        assert_eq!(p.verser_les_eclats(3, None, 900.0, 4, true), 53);
        assert_eq!(p.verser_les_eclats(3, Some(21), 600.0, 2, false), 28, "(10 + 10 + 3) x 1,2 = 27,6");
        assert_eq!(p.verser_les_eclats(0, Some(1), 900.0, 4, true), 0);
        assert!(!p.archetypes.contains_key(&0));
    }

    /// TSK-1157 Q1 : achat d'un noeud : solde, ordre de la branche, refus (eclats, prerequis, deja
    /// acquis, branche absente), remboursement total ; l'arbre survit au fichier.
    #[test]
    fn l_arbre_s_achete_dans_l_ordre_et_se_rembourse() {
        use crate::survie::arbre::Noeud;
        let mut a = ProfilDArchetype { eclats: 100, ..Default::default() };
        assert!(a.acheter(Noeud::Eveil(1), 4).unwrap_err().contains("Maîtrise"), "prerequis manquant");
        assert_eq!(a.acheter(Noeud::Maitrise(1), 4), Ok(85));
        assert!(a.acheter(Noeud::Maitrise(1), 4).unwrap_err().contains("déjà"));
        assert_eq!(a.acheter(Noeud::Eveil(1), 4), Ok(45));
        assert!(a.acheter(Noeud::Apogee(1), 4).unwrap_err().contains("90 éclats requis, 45"), "eclats insuffisants");
        assert!(a.acheter(Noeud::Maitrise(4), 4).is_err(), "le guerrier n'a que quatre branches");
        assert!(a.acheter(Noeud::Relance, 4).unwrap_err().contains("Choix"));
        assert_eq!(a.acheter(Noeud::Maitrise(4), 5), Ok(30), "le mage en a cinq");
        assert_eq!(a.eclats, 30);
        let relu: ProfilDArchetype = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert!(relu.a_le_noeud(Noeud::Eveil(1)) && relu.eclats == 30);
        assert_eq!(a.rembourser(), 70);
        assert_eq!((a.eclats, a.arbre.len()), (100, 0), "tout revient");
    }

    /// TSK-1157 Q1 : un profil d'avant les eclats se charge avec 0 eclat et un arbre vide, sans perte.
    #[test]
    fn un_profil_sans_eclats_se_charge_a_zero() {
        let dossier = std::env::temp_dir().join(format!("q3d_profil_eclats_{}", std::process::id()));
        let chemin = dossier.join("survie_profil.json");
        std::fs::create_dir_all(&dossier).unwrap();
        let ancien = r#"{"archetypes":{"8":{"coffre":[],"xp":2000,"boss_battus":[1],"parties":5,"victoires":1,"or_":300,"equipe":[]}},"zones_terminees":[1]}"#;
        std::fs::write(&chemin, ancien).unwrap();
        let mut p = Profil::charger(&chemin);
        let mage = &p.archetypes[&8];
        assert_eq!((mage.eclats, mage.arbre.len(), mage.xp, mage.or_), (0, 0, 2000, 300));
        p.verser_les_eclats(8, Some(2), 600.0, 2, false);
        p.enregistrer(&chemin).unwrap();
        assert_eq!(Profil::charger(&chemin).archetypes[&8].eclats, 26, "(10 + 10 + niveau 4) x 1,1 = 26,4");
        let _ = std::fs::remove_dir_all(dossier);
    }
}
