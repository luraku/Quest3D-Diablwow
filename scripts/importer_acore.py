#!/usr/bin/env python3
"""TSK-984 -- importe les tables monde d'AzerothCore (dumps MySQL `data/sql/base/db_world/*.sql`)
dans une base SQLite, filtree par zone, pour le futur `quest3d-serveur` et les outils Rust (rusqlite).

Usage :
    python3 scripts/importer_acore.py --source <dossier des .sql> --zone 12 --sortie elwynn.sqlite
    python3 scripts/importer_acore.py --source <dossier des .sql> --sortie monde_complet.sqlite
    python3 scripts/importer_acore.py --indexer <base.sqlite>
    python3 scripts/importer_acore.py --autotest

Sans `--zone`, tout est importe (base complete du solo, TSK-1427 : `monde_complet.sqlite`, ~80 Mo).
Les index des colonnes lues par le serveur local sont toujours crees ; `--indexer` les ajoute a une base
existante. Le resultat contient des textes Blizzard : il reste hors depot.
Aucune dependance hors de la bibliotheque standard. Les fichiers lus : creature, creature_template,
creature_template_model, creature_template_addon, creature_template_movement, creature_addon,
creature_equip_template, creature_loot_template, creature_queststarter, creature_questender,
gameobject, gameobject_template, waypoint_data, npc_text, broadcast_text, gossip_menu,
gossip_menu_option, quest_template, game_event_creature, game_event_gameobject (les absents sont
signales et sautes).
"""

import argparse
import os
import re
import sqlite3
import sys
import tempfile

TABLES = [
    "creature", "creature_template", "creature_template_model", "creature_template_addon",
    "creature_template_movement", "creature_addon", "creature_equip_template", "creature_loot_template",
    "creature_queststarter", "creature_questender", "gameobject", "gameobject_template", "waypoint_data",
    "npc_text", "broadcast_text", "gossip_menu", "gossip_menu_option", "quest_template",
    # TSK-984 suite 3 : butin en objets (tables de reference et gabarits des objets references).
    "reference_loot_template", "item_template",
    # TSK-1064 : apparitions liees aux evenements (fetes) ; le serveur local ecarte celles d'un evenement.
    "game_event_creature", "game_event_gameobject",
    # TSK-1190 C04 : sorts des creatures (boss de la survie).
    "creature_template_spell",
]

# Armes de depart des classes (quest3d-serveur/src/personnages.rs), toujours exportees.
ARMES_DE_DEPART = {25, 2361, 37, 2092, 36, 38632, 35, 3661}


def colonnes_de(sql, table):
    """Les noms de colonnes du `CREATE TABLE` d'un dump MySQL."""
    m = re.search(r"CREATE TABLE `%s` \((.*?)\n\)" % re.escape(table), sql, re.S)
    if not m:
        raise ValueError("CREATE TABLE `%s` introuvable" % table)
    noms = []
    for ligne in m.group(1).split("\n"):
        ligne = ligne.strip()
        if ligne.startswith("`"):
            noms.append(ligne[1:ligne.index("`", 1)])
    return noms


def lire_les_valeurs(texte, pos):
    """Lit une ligne `(v1, v2, ...)` a partir de `pos` (sur la parenthese ouvrante) ; rend (valeurs, position apres)."""
    assert texte[pos] == "("
    pos += 1
    valeurs = []
    n = len(texte)
    while pos < n:
        c = texte[pos]
        if c in " \n\t":
            pos += 1
            continue
        if c == "'":
            pos += 1
            morceaux = []
            while True:
                j = pos
                while texte[j] not in "'\\":
                    j += 1
                morceaux.append(texte[pos:j])
                if texte[j] == "\\":
                    e = texte[j + 1]
                    morceaux.append({"n": "\n", "r": "\r", "t": "\t", "0": "\0", "Z": "\x1a"}.get(e, e))
                    pos = j + 2
                else:
                    pos = j + 1
                    break
            valeurs.append("".join(morceaux))
        else:
            j = pos
            while texte[j] not in ",)":
                j += 1
            brut = texte[pos:j].strip()
            if brut == "NULL":
                valeurs.append(None)
            else:
                try:
                    valeurs.append(int(brut))
                except ValueError:
                    try:
                        valeurs.append(float(brut))
                    except ValueError:
                        valeurs.append(brut)
            pos = j
        if texte[pos] == ",":
            pos += 1
        elif texte[pos] == ")":
            return valeurs, pos + 1
        else:
            raise ValueError("ligne de valeurs mal formee vers %d" % pos)
    raise ValueError("fin de fichier dans une ligne de valeurs")


def lignes_du_dump(sql, table):
    """Toutes les lignes des `INSERT INTO \\`table\\` VALUES (...),(...);` du dump."""
    motif = "INSERT INTO `%s` VALUES" % table
    pos = 0
    while True:
        i = sql.find(motif, pos)
        if i < 0:
            return
        pos = i + len(motif)
        while True:
            while sql[pos] in " \n\t":
                pos += 1
            if sql[pos] != "(":
                break
            valeurs, pos = lire_les_valeurs(sql, pos)
            yield valeurs
            while sql[pos] in " \n\t":
                pos += 1
            if sql[pos] == ",":
                pos += 1
                continue
            if sql[pos] == ";":
                pos += 1
            break


def charger(dossier, table):
    chemin = os.path.join(dossier, table + ".sql")
    if not os.path.exists(chemin):
        return None, []
    with open(chemin, encoding="utf-8", errors="replace") as f:
        sql = f.read()
    return colonnes_de(sql, table), list(lignes_du_dump(sql, table))


# TSK-1427 suite (2026-11-30) : index des colonnes que le serveur local interroge (`quest3d-serveur/src/base.rs`).
# Sans eux, une base complete (sans `--zone`) charge une carte en minutes : chaque creature relit
# `creature_template_model` et `creature_equip_template` en entier.
INDEX = [
    ("creature", "map"), ("creature", "guid"), ("creature_template", "entry"),
    ("creature_template_model", "CreatureID, Idx"), ("creature_equip_template", "CreatureID, ID"),
    ("creature_addon", "guid"), ("creature_template_addon", "entry"), ("creature_template_movement", "CreatureId"),
    ("creature_loot_template", "Entry"), ("reference_loot_template", "Entry"), ("item_template", "entry"),
    ("creature_queststarter", "id"), ("creature_questender", "id"), ("gameobject", "map"),
    ("gameobject_template", "entry"), ("waypoint_data", "id, point"), ("npc_text", "ID"), ("broadcast_text", "ID"),
    ("gossip_menu", "MenuID"), ("gossip_menu_option", "MenuID, OptionID"), ("quest_template", "ID"),
    ("quest_template", "RewardNextQuest"), ("game_event_creature", "eventEntry"), ("game_event_gameobject", "eventEntry"),
    ("creature_template_spell", "CreatureID"),
]


def indexer(conn):
    """Cree les index de `INDEX` sur les tables presentes (idempotent) ; rend leur nombre."""
    tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
    n = 0
    for table, colonnes in INDEX:
        if table not in tables:
            continue
        presentes = {r[1] for r in conn.execute("PRAGMA table_info(%s)" % table)}
        if not all(c.strip() in presentes for c in colonnes.split(",")):
            continue
        nom = "q3d_%s_%s" % (table, "_".join(c.strip() for c in colonnes.split(",")))
        conn.execute('CREATE INDEX IF NOT EXISTS "%s" ON %s (%s)' % (nom, table, ", ".join('"%s"' % c.strip() for c in colonnes.split(","))))
        n += 1
    conn.execute("ANALYZE")
    conn.commit()
    return n


def creer(conn, table, colonnes):
    conn.execute("DROP TABLE IF EXISTS %s" % table)
    conn.execute("CREATE TABLE %s (%s)" % (table, ", ".join('"%s"' % c for c in colonnes)))


def inserer(conn, table, colonnes, lignes):
    if not lignes:
        return 0
    marques = ", ".join("?" for _ in colonnes)
    conn.executemany("INSERT INTO %s VALUES (%s)" % (table, marques), [tuple(l[: len(colonnes)]) for l in lignes])
    return len(lignes)


# Zones de depart : (carte, zoneId, x_min, x_max, y_min, y_max) en coordonnees serveur, d'apres les
# bornes de `WorldMapArea.dbc` (LocBottom..LocTop pour x, LocRight..LocLeft pour y). Les dumps
# AzerothCore laissent `zoneId` a 0 pour la plupart des creatures : la boite fait foi, et une ligne dont
# `zoneId` ou `areaId` vaut la zone est gardee aussi.
ZONES = {
    "elwynn": (0, 12, -10254.2, -7939.6, -1935.4, 1535.4),
    # TSK-1046 : boite d'apres WorldMapArea.dbc (x de bas a haut, y de droite a gauche) ; l'ancienne
    # couvrait Mulgore et les Tarides, sans aucune creature de Durotar.
    "durotar": (1, 14, -1716.7, 1808.3, -7250.0, -1962.5),
}


def importer(dossier, sortie, zone=None, carte=None, boite=None, journal=print):
    """Importe les tables ; avec `zone` (zoneId), `carte` (map) et/ou `boite` (x_min, x_max, y_min, y_max),
    ne garde que les creatures et objets de la zone et ce qu'ils referencent."""
    if os.path.exists(sortie):
        os.remove(sortie)
    conn = sqlite3.connect(sortie)
    donnees = {}
    for t in TABLES:
        colonnes, lignes = charger(dossier, t)
        if colonnes is None:
            journal("[importer] %s.sql absent : saute" % t)
            continue
        donnees[t] = (colonnes, lignes)
    bilan = {}

    def idx(t, nom):
        return donnees[t][0].index(nom)

    def filtre_simple(t, test):
        colonnes, lignes = donnees[t]
        return colonnes, [l for l in lignes if test(l)]

    gardees = {}
    if zone is None and carte is None and boite is None:
        gardees = {t: donnees[t] for t in donnees}
    else:
        def dans_la_zone(t):
            iz = idx(t, "zoneId")
            ia = idx(t, "areaId")
            im = idx(t, "map")
            ix = idx(t, "position_x")
            iy = idx(t, "position_y")

            def test(l):
                if carte is not None and l[im] != carte:
                    return False
                if zone is not None and (l[iz] == zone or l[ia] == zone):
                    return True
                if zone is not None and l[iz] and l[iz] != zone:
                    # Une zone connue et differente (Hurlevent dans la boite d'Elwynn) : exclue.
                    return False
                if boite is not None:
                    x_min, x_max, y_min, y_max = boite
                    return x_min <= l[ix] <= x_max and y_min <= l[iy] <= y_max
                return zone is None
            return test

        if "creature" in donnees:
            gardees["creature"] = filtre_simple("creature", dans_la_zone("creature"))
        if "gameobject" in donnees:
            gardees["gameobject"] = filtre_simple("gameobject", dans_la_zone("gameobject"))
        creatures = gardees.get("creature", ([], []))[1]
        ic = [idx("creature", n) for n in ("id1", "id2", "id3")] if creatures else []
        entrees = {l[i] for l in creatures for i in ic if l[i]}
        guids = {l[idx("creature", "guid")] for l in creatures}
        objets = {l[idx("gameobject", "id")] for l in gardees.get("gameobject", ([], []))[1]}
        for t, cle in (("creature_template", "entry"), ("creature_template_model", "CreatureID"), ("creature_template_addon", "entry"),
                       ("creature_template_movement", "CreatureId"), ("creature_equip_template", "CreatureID"),
                       ("creature_loot_template", "Entry"), ("creature_queststarter", "id"), ("creature_questender", "id"),
                       ("creature_template_spell", "CreatureID")):
            if t in donnees:
                i = idx(t, cle)
                gardees[t] = filtre_simple(t, lambda l, i=i: l[i] in entrees)
        if "gameobject_template" in donnees:
            i = idx("gameobject_template", "entry")
            gardees["gameobject_template"] = filtre_simple("gameobject_template", lambda l: l[i] in objets)
        objets_poses = {l[idx("gameobject", "guid")] for l in gardees.get("gameobject", ([], []))[1]}
        for t, poses in (("game_event_creature", guids), ("game_event_gameobject", objets_poses)):
            if t in donnees:
                i = idx(t, "guid")
                gardees[t] = filtre_simple(t, lambda l, i=i, poses=poses: l[i] in poses)
        if "creature_addon" in donnees:
            i = idx("creature_addon", "guid")
            gardees["creature_addon"] = filtre_simple("creature_addon", lambda l: l[i] in guids)
        chemins = set()
        for t in ("creature_addon", "creature_template_addon"):
            if t in gardees and "path_id" in donnees[t][0]:
                i = idx(t, "path_id")
                chemins |= {l[i] for l in gardees[t][1] if l[i]}
        if "waypoint_data" in donnees:
            i = idx("waypoint_data", "id")
            gardees["waypoint_data"] = filtre_simple("waypoint_data", lambda l: l[i] in chemins)
        quetes = set()
        for t in ("creature_queststarter", "creature_questender"):
            if t in gardees:
                i = idx(t, "quest")
                quetes |= {l[i] for l in gardees[t][1]}
        if "quest_template" in donnees:
            i = idx("quest_template", "ID")
            gardees["quest_template"] = filtre_simple("quest_template", lambda l: l[i] in quetes)
        # TSK-984 suite 3 : references de butin (trois niveaux) puis gabarits des objets cites.
        objets_cites = set(ARMES_DE_DEPART)
        references = set()
        if "creature_loot_template" in gardees:
            ii, ir = idx("creature_loot_template", "Item"), idx("creature_loot_template", "Reference")
            for l in gardees["creature_loot_template"][1]:
                if l[ir]:
                    references.add(l[ir])
                elif l[ii]:
                    objets_cites.add(l[ii])
        if "reference_loot_template" in donnees:
            ie, ii, ir = (idx("reference_loot_template", n) for n in ("Entry", "Item", "Reference"))
            lignes_de_reference = []
            a_voir, vues = set(references), set()
            for _ in range(3):
                nouvelles = set()
                for l in donnees["reference_loot_template"][1]:
                    if l[ie] in a_voir:
                        lignes_de_reference.append(l)
                        if l[ir]:
                            nouvelles.add(l[ir])
                        elif l[ii]:
                            objets_cites.add(l[ii])
                vues |= a_voir
                a_voir = nouvelles - vues
                if not a_voir:
                    break
            gardees["reference_loot_template"] = (donnees["reference_loot_template"][0], lignes_de_reference)
        if "creature_equip_template" in gardees:
            for n in ("ItemID1", "ItemID2", "ItemID3"):
                i = idx("creature_equip_template", n)
                objets_cites |= {l[i] for l in gardees["creature_equip_template"][1] if l[i]}
        if "quest_template" in gardees:
            for n in [c for c in donnees["quest_template"][0] if c.startswith(("RewardItem", "RewardChoiceItemID", "RequiredItemId", "StartItem"))]:
                i = idx("quest_template", n)
                objets_cites |= {l[i] for l in gardees["quest_template"][1] if l[i]}
        if "item_template" in donnees:
            i = idx("item_template", "entry")
            gardees["item_template"] = filtre_simple("item_template", lambda l: l[i] in objets_cites)
        menus = set()
        if "creature_template" in gardees:
            i = idx("creature_template", "gossip_menu_id")
            menus = {l[i] for l in gardees["creature_template"][1] if l[i]}
        textes = set()
        if "gossip_menu" in donnees:
            i = idx("gossip_menu", "MenuID")
            it = idx("gossip_menu", "TextID")
            gardees["gossip_menu"] = filtre_simple("gossip_menu", lambda l: l[i] in menus)
            textes = {l[it] for l in gardees["gossip_menu"][1]}
        if "gossip_menu_option" in donnees:
            i = idx("gossip_menu_option", "MenuID")
            gardees["gossip_menu_option"] = filtre_simple("gossip_menu_option", lambda l: l[i] in menus)
        diffusions = set()
        if "npc_text" in donnees:
            i = idx("npc_text", "ID")
            gardees["npc_text"] = filtre_simple("npc_text", lambda l: l[i] in textes)
            cols = donnees["npc_text"][0]
            ib = [cols.index(c) for c in cols if c.startswith("BroadcastTextID")]
            diffusions = {l[j] for l in gardees["npc_text"][1] for j in ib if l[j]}
        if "gossip_menu_option" in gardees:
            cols = donnees["gossip_menu_option"][0]
            for c in ("OptionBroadcastTextID", "BoxBroadcastTextID"):
                if c in cols:
                    j = cols.index(c)
                    diffusions |= {l[j] for l in gardees["gossip_menu_option"][1] if l[j]}
        if "broadcast_text" in donnees:
            i = idx("broadcast_text", "ID")
            gardees["broadcast_text"] = filtre_simple("broadcast_text", lambda l: l[i] in diffusions)
    for t, (colonnes, lignes) in gardees.items():
        creer(conn, t, colonnes)
        bilan[t] = inserer(conn, t, colonnes, lignes)
    conn.execute("CREATE TABLE IF NOT EXISTS quest3d_import (cle TEXT PRIMARY KEY, valeur TEXT)")
    conn.execute("INSERT OR REPLACE INTO quest3d_import VALUES ('zone', ?)", (str(zone),))
    conn.execute("INSERT OR REPLACE INTO quest3d_import VALUES ('carte', ?)", (str(carte),))
    conn.commit()
    indexer(conn)
    conn.close()
    for t in TABLES:
        if t in bilan:
            journal("[importer] %-28s %7d lignes" % (t, bilan[t]))
    return bilan


DUMP_DE_TEST = """-- MySQL dump
CREATE TABLE `creature` (
  `guid` int unsigned NOT NULL AUTO_INCREMENT,
  `id1` int unsigned NOT NULL DEFAULT '0',
  `id2` int unsigned NOT NULL DEFAULT '0',
  `id3` int unsigned NOT NULL DEFAULT '0',
  `map` smallint unsigned NOT NULL DEFAULT '0',
  `zoneId` smallint unsigned NOT NULL DEFAULT '0',
  `areaId` smallint unsigned NOT NULL DEFAULT '0',
  `position_x` float NOT NULL DEFAULT '0',
  `position_y` float NOT NULL DEFAULT '0',
  `Comment` text,
  PRIMARY KEY (`guid`)
) ENGINE=InnoDB;
INSERT INTO `creature` VALUES
(1,100,0,0,0,12,9,-8949.95,10,'Garde d\\'Elwynn, dit \\"salut\\"'),
(2,200,0,0,0,1,0,1.5,0,NULL),
(3,100,101,0,0,12,9,-9500,0,'ligne\\nsuivante');
CREATE TABLE `creature_template` (
  `entry` int unsigned NOT NULL,
  `gossip_menu_id` int unsigned NOT NULL DEFAULT '0',
  `name` char(100) NOT NULL DEFAULT '0'
) ENGINE=InnoDB;
INSERT INTO `creature_template` VALUES (100,50,'Garde'),(101,0,'Loup'),(200,0,'Nain');
CREATE TABLE `gossip_menu` (
  `MenuID` smallint unsigned NOT NULL DEFAULT '0',
  `TextID` mediumint unsigned NOT NULL DEFAULT '0'
) ENGINE=InnoDB;
INSERT INTO `gossip_menu` VALUES (50,7000),(60,7001);
CREATE TABLE `npc_text` (
  `ID` mediumint unsigned NOT NULL DEFAULT '0',
  `text0_0` longtext,
  `BroadcastTextID0` mediumint NOT NULL DEFAULT '0'
) ENGINE=InnoDB;
INSERT INTO `npc_text` VALUES (7000,'Bonjour $N.',900),(7001,'Autre',901);
CREATE TABLE `broadcast_text` (
  `ID` mediumint unsigned NOT NULL DEFAULT '0',
  `MaleText` longtext
) ENGINE=InnoDB;
INSERT INTO `broadcast_text` VALUES (900,'Bonjour $N.'),(901,'Autre');
"""


def autotest():
    with tempfile.TemporaryDirectory() as d:
        for t in ("creature", "creature_template", "gossip_menu", "npc_text", "broadcast_text"):
            with open(os.path.join(d, t + ".sql"), "w", encoding="utf-8") as f:
                f.write(DUMP_DE_TEST)
        sortie = os.path.join(d, "zone.sqlite")
        bilan = importer(d, sortie, zone=12, journal=lambda *_: None)
        assert bilan["creature"] == 2, bilan
        assert bilan["creature_template"] == 2, bilan
        assert bilan["gossip_menu"] == 1 and bilan["npc_text"] == 1 and bilan["broadcast_text"] == 1, bilan
        conn = sqlite3.connect(sortie)
        commentaires = [r[0] for r in conn.execute("SELECT Comment FROM creature ORDER BY guid")]
        assert commentaires == ["Garde d'Elwynn, dit \"salut\"", "ligne\nsuivante"], commentaires
        assert conn.execute("SELECT position_x FROM creature WHERE guid = 1").fetchone()[0] == -8949.95
        noms = sorted(r[0] for r in conn.execute("SELECT name FROM creature_template"))
        assert noms == ["Garde", "Loup"], noms
        conn.close()
        bilan_boite = importer(d, sortie, carte=0, boite=(-9000.0, -8000.0, -100.0, 100.0), journal=lambda *_: None)
        assert bilan_boite["creature"] == 1, bilan_boite
        bilan = importer(d, sortie, journal=lambda *_: None)
        assert bilan["creature"] == 3 and bilan["creature_template"] == 3, bilan
        conn = sqlite3.connect(sortie)
        index = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type = 'index'")}
        assert {"q3d_creature_map", "q3d_creature_template_entry", "q3d_npc_text_ID"} <= index, index
        assert indexer(conn) == len(index & {"q3d_%s_%s" % (t, "_".join(c.strip() for c in cs.split(","))) for t, cs in INDEX}), "idempotent"
        conn.close()
    print("autotest : ok")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--source", help="dossier des .sql (data/sql/base/db_world d'AzerothCore)")
    p.add_argument("--sortie", help="fichier SQLite a produire")
    p.add_argument("--zone", type=int, help="zoneId a garder (12 Elwynn, 1 Dun Morogh, 14 Durotar, 215 Mulgore)")
    p.add_argument("--carte", type=int, help="map a garder (0 Azeroth, 1 Kalimdor)")
    p.add_argument("--boite", type=float, nargs=4, metavar=("X_MIN", "X_MAX", "Y_MIN", "Y_MAX"), help="boite de positions a garder (coordonnees serveur)")
    p.add_argument("--zone-nom", choices=sorted(ZONES), help="zone de depart predefinie (carte, zoneId et boite)")
    p.add_argument("--autotest", action="store_true")
    p.add_argument("--indexer", metavar="BASE", help="ajoute seulement les index du serveur local a une base deja importee")
    a = p.parse_args()
    if a.autotest:
        autotest()
        return
    if a.indexer:
        conn = sqlite3.connect(a.indexer)
        print("[importer] %d index sur %s" % (indexer(conn), a.indexer))
        conn.close()
        return
    if not a.source or not a.sortie:
        p.error("--source et --sortie sont requis (ou --autotest)")
    zone, carte, boite = a.zone, a.carte, tuple(a.boite) if a.boite else None
    if a.zone_nom:
        carte, zone, x0, x1, y0, y1 = ZONES[a.zone_nom]
        boite = (x0, x1, y0, y1)
    importer(a.source, a.sortie, zone, carte, boite)


if __name__ == "__main__":
    main()
