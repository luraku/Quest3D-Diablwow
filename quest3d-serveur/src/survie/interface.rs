//! TSK-1157 : ce que le serveur dit a l'interface de survie du client. Des messages systeme
//! `Q3DS|...` que le client retire du chat (`chat_ui::ChatLog::push`) et lit avec `lire`. Le meme
//! module ecrit et lit : le client depend de ce crate (partie solo).

use super::butin::{Objet, Rarete, TablesDeButin};
use super::partie::Carte;

pub const PREFIXE: &str = "Q3DS|";

#[derive(Debug, Clone, PartialEq)]
pub enum Ligne {
    Debut { archetype: u32, duree_s: f32, boss_s: Vec<f32> },
    /// `or_` : TSK-1189 C02, cuivre gagne dans la partie.
    Etat { temps_s: f32, niveau: u32, xp: u32, xp_suivant: u32, vie: u32, vie_max: u32, tues: u32, or_: u32 },
    /// (sort, rang).
    Sorts(Vec<(u32, u32)>),
    Cartes(Vec<Carte>),
    Boss { entree: u32, final_: bool },
    Annonce(String),
    /// `origine` : « partie » (trouve a l'instant), « reserve » (parties precedentes).
    /// TSK-1446 C03 : `ecart`, pour un objet du coffre, ce qu'il change face a l'objet porte au meme emplacement
    /// (« +12 % de dégâts, -30 points de vie, Gagne : ... », `ecart_d_objet`) ; vide ailleurs.
    Objet { origine: String, rarete: u32, emplacement: String, niveau: u32, nom: String, affixes: String, ecart: String },
    Fin { victoire: bool, temps_s: f32, niveau: u32, tues: u32, objets: u32, or_: u32 },
    Ensemble { nom: String, bonus: Vec<String> },
    Legendaire { nom: String, emplacement: String, effet: String },
    Profil { parties: u32, victoires: u32, meilleur_temps_s: f32, meilleur_niveau: u32, reserve: u32, or_: u64 },
    /// TSK-1190 C06 : suivi d'un heros : XP et niveau (les siens), parties, or, zones ouvertes (celles du
    /// compte depuis TSK-1157 Q3), zones que ce heros a finies.
    Archetype { id: u32, xp: u64, niveau: u32, parties: u32, victoires: u32, or_: u64, zones: Vec<u32>, boss: Vec<u32> },
    /// TSK-1157 Q3 : progression des zones du compte (reponse a `.survie zones`) : zones ouvertes a
    /// tous les heros et zones finies.
    Zones { ouvertes: Vec<u32>, terminees: Vec<u32> },
    /// Fin d'une reponse a `.survie objets`.
    ObjetsFin,
    /// TSK-1157 Q1 : eclats gagnes par la partie qui finit, et nouveau solde du heros (apres `fin`).
    /// TSK-1157 : `niveau` du heros, dont le bonus (+1 par niveau, avant le multiplicateur de zone) est
    /// compris dans `gagnes` (0 : ligne d'avant le bonus).
    Eclats { gagnes: u64, solde: u64, niveau: u32 },
    /// TSK-1157 Q1 : l'arbre d'un heros (reponse a `.survie arbre <a>`, et apres un achat) : solde, sorts
    /// des branches (sort de depart d'abord), et chaque noeud : code, cout, etat (`ETAT_*`).
    Arbre { archetype: u32, eclats: u64, sorts: Vec<u32>, noeuds: Vec<(String, u64, u8)> },
    /// TSK-1157 Q1 : relances de cartes restantes dans la partie (noeud Relance).
    Relances(u32),
}

/// Etats d'un noeud de la ligne `arbre`.
pub const ETAT_VERROUILLE: u8 = 0;
pub const ETAT_DISPONIBLE: u8 = 1;
pub const ETAT_ACQUIS: u8 = 2;

fn liste(v: &[u32]) -> String {
    v.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

fn propre(t: &str) -> String {
    t.replace('|', "/").replace(';', ",")
}

fn carte(c: &Carte) -> String {
    match c {
        Carte::Apprendre(s) => format!("A{s}"),
        Carte::Ameliorer(s) => format!("M{s}"),
        Carte::Vie => "V".into(),
        Carte::Vitesse => "S".into(),
        Carte::Ramassage => "R".into(),
        Carte::Critique => "C".into(),
    }
}

fn lire_carte(t: &str) -> Option<Carte> {
    let (genre, reste) = t.split_at(t.len().min(1));
    Some(match genre {
        "A" => Carte::Apprendre(reste.parse().ok()?),
        "M" => Carte::Ameliorer(reste.parse().ok()?),
        "V" => Carte::Vie,
        "S" => Carte::Vitesse,
        "R" => Carte::Ramassage,
        "C" => Carte::Critique,
        _ => return None,
    })
}

pub fn ecrire(l: &Ligne) -> String {
    let corps = match l {
        Ligne::Debut { archetype, duree_s, boss_s } => {
            format!("debut|{archetype}|{duree_s:.0}|{}", boss_s.iter().map(|t| format!("{t:.0}")).collect::<Vec<_>>().join(","))
        }
        Ligne::Etat { temps_s, niveau, xp, xp_suivant, vie, vie_max, tues, or_ } => format!("etat|{temps_s:.1}|{niveau}|{xp}|{xp_suivant}|{vie}|{vie_max}|{tues}|{or_}"),
        Ligne::Sorts(v) => format!("sorts|{}", v.iter().map(|(s, r)| format!("{s}:{r}")).collect::<Vec<_>>().join(",")),
        Ligne::Cartes(v) => format!("cartes|{}", v.iter().map(carte).collect::<Vec<_>>().join(";")),
        Ligne::Boss { entree, final_ } => format!("boss|{entree}|{}", u8::from(*final_)),
        Ligne::Annonce(t) => format!("annonce|{}", propre(t)),
        Ligne::Objet { origine, rarete, emplacement, niveau, nom, affixes, ecart } => {
            format!("objet|{}|{rarete}|{}|{niveau}|{}|{}|{}", propre(origine), propre(emplacement), propre(nom), propre(affixes), propre(ecart))
        }
        Ligne::Fin { victoire, temps_s, niveau, tues, objets, or_ } => format!("fin|{}|{temps_s:.0}|{niveau}|{tues}|{objets}|{or_}", u8::from(*victoire)),
        Ligne::Ensemble { nom, bonus } => format!("ensemble|{}|{}", propre(nom), bonus.iter().map(|b| propre(b)).collect::<Vec<_>>().join(";")),
        Ligne::Legendaire { nom, emplacement, effet } => format!("legendaire|{}|{}|{}", propre(nom), propre(emplacement), propre(effet)),
        Ligne::Profil { parties, victoires, meilleur_temps_s, meilleur_niveau, reserve, or_ } => {
            format!("profil|{parties}|{victoires}|{meilleur_temps_s:.0}|{meilleur_niveau}|{reserve}|{or_}")
        }
        Ligne::Archetype { id, xp, niveau, parties, victoires, or_, zones, boss } => {
            format!("archetype|{id}|{xp}|{niveau}|{parties}|{victoires}|{or_}|{}|{}", liste(zones), liste(boss))
        }
        Ligne::Zones { ouvertes, terminees } => format!("zones|{}|{}", liste(ouvertes), liste(terminees)),
        Ligne::ObjetsFin => "objets_fin".into(),
        Ligne::Eclats { gagnes, solde, niveau } => format!("eclats|{gagnes}|{solde}|{niveau}"),
        Ligne::Arbre { archetype, eclats, sorts, noeuds } => {
            format!("arbre|{archetype}|{eclats}|{}|{}", liste(sorts), noeuds.iter().map(|(c, k, e)| format!("{}:{k}:{e}", propre(c).replace(':', "/"))).collect::<Vec<_>>().join(";"))
        }
        Ligne::Relances(n) => format!("relances|{n}"),
    };
    format!("{PREFIXE}{corps}")
}

pub fn lire(texte: &str) -> Option<Ligne> {
    let c: Vec<&str> = texte.strip_prefix(PREFIXE)?.split('|').collect();
    let n = |i: usize| c.get(i).and_then(|v| v.parse::<u32>().ok());
    let f = |i: usize| c.get(i).and_then(|v| v.parse::<f32>().ok());
    let s = |i: usize| c.get(i).map(|v| v.to_string()).unwrap_or_default();
    Some(match *c.first()? {
        "debut" => Ligne::Debut { archetype: n(1)?, duree_s: f(2)?, boss_s: s(3).split(',').filter_map(|t| t.parse().ok()).collect() },
        "etat" => Ligne::Etat { temps_s: f(1)?, niveau: n(2)?, xp: n(3)?, xp_suivant: n(4)?, vie: n(5)?, vie_max: n(6)?, tues: n(7)?, or_: n(8).unwrap_or(0) },
        "sorts" => Ligne::Sorts(
            s(1).split(',').filter_map(|p| p.split_once(':')).filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).collect(),
        ),
        "cartes" => Ligne::Cartes(s(1).split(';').filter_map(lire_carte).collect()),
        "boss" => Ligne::Boss { entree: n(1)?, final_: n(2)? == 1 },
        "annonce" => Ligne::Annonce(s(1)),
        "objet" => Ligne::Objet { origine: s(1), rarete: n(2)?, emplacement: s(3), niveau: n(4)?, nom: s(5), affixes: s(6), ecart: s(7) },
        "fin" => Ligne::Fin { victoire: n(1)? == 1, temps_s: f(2)?, niveau: n(3)?, tues: n(4)?, objets: n(5)?, or_: n(6).unwrap_or(0) },
        "ensemble" => Ligne::Ensemble { nom: s(1), bonus: s(2).split(';').filter(|b| !b.is_empty()).map(str::to_string).collect() },
        "legendaire" => Ligne::Legendaire { nom: s(1), emplacement: s(2), effet: s(3) },
        "profil" => Ligne::Profil { parties: n(1)?, victoires: n(2)?, meilleur_temps_s: f(3)?, meilleur_niveau: n(4)?, reserve: n(5)?, or_: c.get(6).and_then(|v| v.parse().ok()).unwrap_or(0) },
        "archetype" => {
            let g = |i: usize| c.get(i).and_then(|v| v.parse::<u64>().ok());
            let liste = |i: usize| s(i).split(',').filter_map(|t| t.parse().ok()).collect();
            Ligne::Archetype { id: n(1)?, xp: g(2)?, niveau: n(3)?, parties: n(4)?, victoires: n(5)?, or_: g(6)?, zones: liste(7), boss: liste(8) }
        }
        "zones" => {
            let liste = |i: usize| s(i).split(',').filter_map(|t| t.parse().ok()).collect();
            Ligne::Zones { ouvertes: liste(1), terminees: liste(2) }
        }
        "objets_fin" => Ligne::ObjetsFin,
        "eclats" => {
            let g = |i: usize| c.get(i).and_then(|v| v.parse::<u64>().ok());
            Ligne::Eclats { gagnes: g(1)?, solde: g(2)?, niveau: g(3).unwrap_or(0) as u32 }
        }
        "arbre" => {
            let noeuds = s(4)
                .split(';')
                .filter_map(|t| {
                    let mut p = t.split(':');
                    Some((p.next()?.to_string(), p.next()?.parse().ok()?, p.next()?.parse().ok()?))
                })
                .collect();
            Ligne::Arbre { archetype: n(1)?, eclats: c.get(2)?.parse().ok()?, sorts: s(3).split(',').filter_map(|t| t.parse().ok()).collect(), noeuds }
        }
        "relances" => Ligne::Relances(n(1)?),
        _ => return None,
    })
}

/// Un objet du butin en ligne d'interface : le nom de son legendaire ou de son ensemble.
pub fn ligne_d_objet(o: &Objet, origine: &str, tables: &TablesDeButin) -> Ligne {
    let nom = o
        .legendaire
        .as_ref()
        .and_then(|id| tables.legendaires.iter().find(|l| &l.id == id).map(|l| l.nom.clone()))
        .or_else(|| o.ensemble.as_ref().and_then(|id| tables.ensembles.iter().find(|e| &e.id == id).map(|e| e.nom.clone())))
        // TSK-1189 C03 : sans nom d'ensemble ni de legendaire, l'objet et son affixe principal.
        .unwrap_or_else(|| match o.affixes.first() {
            Some((a, _)) => format!("{} {}", o.emplacement.objet(), a.suffixe()),
            None => o.emplacement.objet().to_string(),
        });
    let affixes = o.affixes.iter().map(|(a, v)| a.texte(*v)).collect::<Vec<_>>().join(", ");
    let rarete = Rarete::TOUTES.iter().position(|r| *r == o.rarete).unwrap_or(0) as u32;
    Ligne::Objet { origine: origine.into(), rarete, emplacement: o.emplacement.libelle().into(), niveau: o.niveau, nom, affixes, ecart: String::new() }
}

/// TSK-1446 C03 : ce que `o` change face a `porte` (l'objet du meme emplacement, s'il y en a) : par affixe, l'ecart
/// des valeurs, « + » pour un gain et « - » pour une perte (la recharge comprise : « +5 % de réduction de
/// recharge » est un gain), puis l'effet legendaire et l'ensemble gagnes ou perdus.
pub fn ecart_d_objet(o: &Objet, porte: Option<&Objet>, tables: &TablesDeButin) -> String {
    use super::butin::Affixe;
    let somme = |x: Option<&Objet>, a: Affixe| x.map_or(0.0, |x| x.affixes.iter().filter(|(b, _)| *b == a).map(|(_, v)| v).sum::<f32>());
    let mut vus = Vec::new();
    let mut v = Vec::new();
    for a in o.affixes.iter().chain(porte.into_iter().flat_map(|p| p.affixes.iter())).map(|(a, _)| *a) {
        if vus.contains(&a) {
            continue;
        }
        vus.push(a);
        let d = (somme(Some(o), a) - somme(porte, a)).round();
        if d == 0.0 {
            continue;
        }
        let libelle = if a == Affixe::Recharge { format!("{} % de réduction de recharge", d.abs()) } else { a.texte(d.abs()).trim_start_matches(['+', '-']).to_string() };
        v.push(format!("{}{libelle}", if d > 0.0 { '+' } else { '-' }));
    }
    let effet = |x: Option<&Objet>| x.and_then(|x| x.legendaire.as_ref()).and_then(|id| tables.legendaires.iter().find(|l| &l.id == id)).map(|l| l.effet.clone());
    let ensemble = |x: Option<&Objet>| x.and_then(|x| x.ensemble.as_ref()).and_then(|id| tables.ensembles.iter().find(|e| &e.id == id)).map(|e| e.nom.clone());
    for (nouveau, ancien) in [(effet(Some(o)), effet(porte)), (ensemble(Some(o)), ensemble(porte))] {
        if nouveau != ancien {
            v.extend(nouveau.map(|e| format!("Gagne : {e}")));
            v.extend(ancien.map(|e| format!("Perd : {e}")));
        }
    }
    v.join(", ")
}

/// Le catalogue de ce qu'on peut gagner : ensembles et legendaires.
pub fn catalogue(tables: &TablesDeButin) -> Vec<Ligne> {
    let mut v: Vec<Ligne> = tables
        .ensembles
        .iter()
        .map(|e| Ligne::Ensemble { nom: e.nom.clone(), bonus: e.bonus.iter().map(|(n, d, _)| format!("{n} pieces : {d}")).collect() })
        .collect();
    v.extend(tables.legendaires.iter().map(|l| Ligne::Legendaire { nom: l.nom.clone(), emplacement: format!("{:?}", l.emplacement), effet: l.effet.clone() }));
    v
}

/// TSK-1157 Q1 : la ligne `arbre` d'un heros (`archetype`, son profil `a`).
pub fn ligne_d_arbre(archetype: u32, a: &super::profil::ProfilDArchetype) -> Ligne {
    use super::arbre::{noeuds, sorts_des_branches};
    let classe = super::archetypes::archetype(archetype).map_or(8, |x| x.classe);
    let sorts = sorts_des_branches(&super::session::modele_de_classe(classe));
    let noeuds = noeuds(sorts.len())
        .into_iter()
        .map(|n| {
            let etat = if a.a_le_noeud(n) {
                ETAT_ACQUIS
            } else if n.prerequis().is_none_or(|p| a.a_le_noeud(p)) {
                ETAT_DISPONIBLE
            } else {
                ETAT_VERROUILLE
            };
            (n.code(), n.cout(), etat)
        })
        .collect();
    Ligne::Arbre { archetype, eclats: a.eclats, sorts, noeuds }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survie::butin::Emplacement;

    /// TSK-1446 C03 : l'ecart d'un objet du coffre face a l'objet porte : gains en +, pertes en -, la recharge
    /// comptee comme un gain, rien pour une valeur egale ; seul face a un emplacement vide.
    #[test]
    fn ecart_d_un_objet_face_au_porte() {
        use crate::survie::butin::{Affixe::*, Rarete};
        let o = |affixes: Vec<(crate::survie::butin::Affixe, f32)>| Objet { emplacement: Emplacement::Arme, rarete: Rarete::Rare, niveau: 10, affixes, ensemble: None, legendaire: None };
        let porte = o(vec![(Vie, 30.0), (Critique, 3.0)]);
        let nouveau = o(vec![(DegatsPourcent, 12.0), (Vie, 10.0), (Critique, 3.0), (Recharge, 5.0)]);
        let t = TablesDeButin::default();
        assert_eq!(ecart_d_objet(&nouveau, Some(&porte), &t), "+12 % de dégâts, -20 points de vie, +5 % de réduction de recharge");
        assert_eq!(ecart_d_objet(&porte, None, &t), "+30 points de vie, +3 % de chances de critique");
        let l = Ligne::Objet { origine: "coffre".into(), rarete: 2, emplacement: "Arme".into(), niveau: 10, nom: "Lame".into(), affixes: String::new(), ecart: "+1 points de vie".into() };
        assert_eq!(lire(&ecrire(&l)), Some(l));
    }

    /// TSK-1189 C03 : un objet ordinaire porte un nom (objet de l'emplacement et affixe principal).
    #[test]
    fn un_objet_ordinaire_est_nomme() {
        use crate::survie::butin::{Affixe, Objet, Rarete};
        let o = Objet { emplacement: Emplacement::Pieds, rarete: Rarete::Inhabituel, niveau: 12, affixes: vec![(Affixe::VitesseDeCourse, 4.0)], ensemble: None, legendaire: None };
        let Ligne::Objet { nom, .. } = ligne_d_objet(&o, "partie", &TablesDeButin::default()) else { panic!() };
        assert_eq!(nom, "Bottes du vent");
        let nu = Objet { affixes: vec![], ..o };
        let Ligne::Objet { nom, .. } = ligne_d_objet(&nu, "partie", &TablesDeButin::default()) else { panic!() };
        assert_eq!(nom, "Bottes");
    }

    #[test]
    fn chaque_ligne_se_relit_telle_quelle() {
        let lignes = [
            Ligne::Debut { archetype: 8, duree_s: 900.0, boss_s: vec![180.0, 360.0, 900.0] },
            Ligne::Etat { temps_s: 12.5, niveau: 3, xp: 4, xp_suivant: 13, vie: 150, vie_max: 190, tues: 21, or_: 1234 },
            Ligne::Sorts(vec![(133, 2), (116, 1)]),
            Ligne::Cartes(vec![Carte::Apprendre(116), Carte::Ameliorer(133), Carte::Vie, Carte::Vitesse, Carte::Ramassage, Carte::Critique]),
            Ligne::Boss { entree: 448, final_: true },
            Ligne::Annonce("Une meute arrive".into()),
            Ligne::Objet { origine: "partie".into(), rarete: 4, emplacement: "Arme".into(), niveau: 18, nom: "Lame".into(), affixes: "Vie +12, Critique +3".into(), ecart: "+3 points de vie".into() },
            Ligne::Fin { victoire: false, temps_s: 312.0, niveau: 7, tues: 140, objets: 3, or_: 56789 },
            Ligne::Ensemble { nom: "Atours".into(), bonus: vec!["2 pieces : a".into(), "4 pieces : b".into()] },
            Ligne::Legendaire { nom: "Plume".into(), emplacement: "Epaules".into(), effet: "une resurrection".into() },
            Ligne::Profil { parties: 3, victoires: 1, meilleur_temps_s: 900.0, meilleur_niveau: 15, reserve: 9, or_: 9_000_000_000 },
            Ligne::Archetype { id: 1, xp: 1250, niveau: 3, parties: 4, victoires: 1, or_: 12345, zones: vec![1, 2], boss: vec![1] },
            Ligne::Archetype { id: 2, xp: 0, niveau: 1, parties: 0, victoires: 0, or_: 0, zones: vec![1], boss: vec![] },
            Ligne::Zones { ouvertes: vec![1, 2, 3], terminees: vec![1, 2] },
            Ligne::Zones { ouvertes: vec![1], terminees: vec![] },
            Ligne::ObjetsFin,
            Ligne::Eclats { gagnes: 13, solde: 140, niveau: 4 },
            Ligne::Arbre { archetype: 8, eclats: 55, sorts: vec![133, 116], noeuds: vec![("m0".into(), 15, ETAT_ACQUIS), ("e0".into(), 40, ETAT_DISPONIBLE), ("h3".into(), 120, ETAT_VERROUILLE)] },
            Ligne::Relances(1),
        ];
        for l in lignes {
            let t = ecrire(&l);
            assert!(t.starts_with(PREFIXE));
            assert_eq!(lire(&t), Some(l), "{t}");
        }
        assert_eq!(lire("[Survie] texte"), None);
        assert_eq!(lire("Q3DS|inconnu|1"), None);
        // Un separateur dans un texte ne casse pas la ligne.
        assert_eq!(lire(&ecrire(&Ligne::Annonce("a|b".into()))), Some(Ligne::Annonce("a/b".into())));
    }

    #[test]
    fn un_objet_porte_le_nom_de_son_legendaire_et_le_catalogue_liste_tout() {
        let t = TablesDeButin::default();
        let o = Objet { emplacement: Emplacement::Epaules, rarete: Rarete::Legendaire, niveau: 20, affixes: vec![], ensemble: None, legendaire: Some("phenix".into()) };
        assert!(matches!(ligne_d_objet(&o, "partie", &t), Ligne::Objet { rarete: 4, ref nom, .. } if nom == "Plume du phénix"));
        // TSK-1189 : emplacement et affixes en clair, pas les noms internes.
        let simple = Objet { emplacement: super::super::butin::Emplacement::Epaules, rarete: Rarete::Rare, niveau: 14, affixes: vec![(super::super::butin::Affixe::VitesseDAttaque, 3.0), (super::super::butin::Affixe::CibleSupplementaire, 1.0)], ensemble: None, legendaire: None };
        let Ligne::Objet { emplacement, affixes, .. } = ligne_d_objet(&simple, "partie", &t) else { unreachable!() };
        assert_eq!(emplacement, "Épaules");
        assert_eq!(affixes, "+3 % de vitesse d'attaque, +1 cible(s) supplémentaire(s)");
        assert_eq!(catalogue(&t).len(), t.ensembles.len() + t.legendaires.len());
    }
}

