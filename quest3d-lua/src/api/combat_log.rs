//! API C du journal de combat (TSK-675).
//!
//! `Blizzard_CombatLog` ne formate que ce qu'on lui donne : chaque ligne part
//! d'un `COMBAT_LOG_EVENT` (horodatage, sous-evenement, source, cible, puis
//! les champs propres au sous-evenement), et le refiltrage relit l'historique
//! par `CombatLogGetCurrentEntry`/`CombatLogAdvanceEntry`. Aucune de ces
//! fonctions n'existait : l'AddOn s'arretait des son `ADDON_LOADED` sur
//! `CombatLogResetFilter`.
//!
//! L'historique et les filtres vivent dans une table Lua (`__journal_de_combat`)
//! plutot que dans `LuaGameState` : les entrees sont des listes d'arguments Lua
//! heterogenes, rendues telles quelles a l'AddOn.

use mlua::prelude::*;

/// Nombre d'entrees gardees, comme la retention du client (300 s a quelques
/// lignes par seconde en combat).
pub const ENTREES_MAX: usize = 1000;

/// Un champ d'evenement, dans l'ordre ou le client le passe.
#[derive(Debug, Clone, PartialEq)]
pub enum Champ {
    Nombre(f64),
    Texte(String),
    Booleen(bool),
    Nil,
}

/// Une partie de l'evenement : GUID, nom et drapeaux `COMBATLOG_OBJECT_*`.
#[derive(Debug, Clone, PartialEq)]
pub struct Partie {
    pub guid: u64,
    pub nom: Option<String>,
    pub drapeaux: u32,
}

/// Un evenement du journal, tel que `COMBAT_LOG_EVENT` le porte.
#[derive(Debug, Clone, PartialEq)]
pub struct EvenementDeCombat {
    pub horodatage: f64,
    pub sous_evenement: String,
    pub source: Partie,
    pub cible: Partie,
    pub champs: Vec<Champ>,
}

impl EvenementDeCombat {
    fn en_valeurs(&self, lua: &Lua) -> LuaResult<Vec<LuaValue>> {
        let texte = |s: &str| lua.create_string(s).map(LuaValue::String);
        let partie = |p: &Partie| -> LuaResult<[LuaValue; 3]> {
            Ok([
                texte(&format!("0x{:016X}", p.guid))?,
                match &p.nom {
                    Some(n) => texte(n)?,
                    None => LuaValue::Nil,
                },
                LuaValue::Integer(p.drapeaux as mlua::Integer),
            ])
        };
        let mut valeurs = vec![LuaValue::Number(self.horodatage), texte(&self.sous_evenement)?];
        valeurs.extend(partie(&self.source)?);
        valeurs.extend(partie(&self.cible)?);
        for champ in &self.champs {
            valeurs.push(match champ {
                Champ::Nombre(n) => LuaValue::Number(*n),
                Champ::Texte(t) => texte(t)?,
                Champ::Booleen(b) => LuaValue::Boolean(*b),
                Champ::Nil => LuaValue::Nil,
            });
        }
        Ok(valeurs)
    }
}

/// Filtres, historique et curseur, en Lua pour que `CombatLog_Object_IsA`
/// et le test d'un filtre partagent le meme code.
const SOCLE: &str = r#"
local J = { entrees = {}, filtres = {}, courant = 0, max = ENTREES_MAX }
__journal_de_combat = J

-- Les quatre familles de drapeaux ; un masque qui en nomme une exige que
-- l'unite en porte au moins un bit (meme regle que le client).
local FAMILLES = { 0x0000000F, 0x000000F0, 0x00000300, 0x0000FC00 }

function CombatLog_Object_IsA(drapeaux, masque)
    if not drapeaux or not masque then return false end
    for _, famille in ipairs(FAMILLES) do
        local voulu = bit.band(masque, famille)
        if voulu ~= 0 and bit.band(drapeaux, voulu) == 0 then
            return false
        end
    end
    return true
end

local function passe(filtre, e)
    if filtre.evenements and not filtre.evenements[e[2]] then return false end
    if filtre.source and not CombatLog_Object_IsA(e[5], filtre.source) then return false end
    if filtre.cible and not CombatLog_Object_IsA(e[8], filtre.cible) then return false end
    return true
end

-- Sans filtre, tout passe : c'est l'etat apres `CombatLogResetFilter`.
function __journal_de_combat_passe(e)
    if #J.filtres == 0 then return true end
    for _, f in ipairs(J.filtres) do
        if passe(f, e) then return true end
    end
    return false
end

function CombatLogResetFilter()
    J.filtres = {}
end

function CombatLogAddFilter(liste, source, cible)
    local evenements = nil
    if liste and liste ~= "" then
        evenements = {}
        for nom in string.gmatch(liste, "[^,]+") do evenements[nom] = true end
    end
    table.insert(J.filtres, { evenements = evenements, source = source, cible = cible })
end

local function visibles()
    local v = {}
    for _, e in ipairs(J.entrees) do
        if __journal_de_combat_passe(e) then v[#v + 1] = e end
    end
    return v
end

function CombatLogGetNumEntries()
    return #visibles()
end

-- 0 ou negatif : compte depuis la plus recente ; positif : depuis la plus
-- ancienne. Le refiltrage pose 0 puis recule de -1 en -1.
function CombatLogSetCurrentEntry(index)
    local n = #visibles()
    if index <= 0 then
        J.courant = n + index
    else
        J.courant = index
    end
end

function CombatLogGetCurrentEntry()
    local v = visibles()
    local e = v[J.courant]
    if not e then return nil end
    return unpack(e, 1, e.n)
end

function CombatLogAdvanceEntry(pas)
    J.courant = J.courant + (pas or 1)
    return visibles()[J.courant] ~= nil
end

function CombatLogClearEntries()
    J.entrees = {}
    J.courant = 0
end

function CombatLogGetRetentionTime() return 300 end
function CombatLogSetRetentionTime(_) end
"#;

pub fn register(lua: &Lua) -> LuaResult<()> {
    lua.globals().set("ENTREES_MAX", ENTREES_MAX)?;
    lua.load(SOCLE).set_name("combat_log").exec()?;
    lua.globals().set("ENTREES_MAX", LuaValue::Nil)?;
    Ok(())
}

/// Range l'evenement dans l'historique et dit s'il passe les filtres, donc
/// s'il doit partir en `COMBAT_LOG_EVENT`. Les valeurs rendues sont les
/// arguments de l'evenement.
pub fn ajouter(lua: &Lua, evenement: &EvenementDeCombat) -> LuaResult<(bool, LuaMultiValue)> {
    let valeurs = evenement.en_valeurs(lua)?;
    let entree = lua.create_table()?;
    for (i, v) in valeurs.iter().enumerate() {
        entree.raw_set(i + 1, v.clone())?;
    }
    entree.raw_set("n", valeurs.len())?;

    let journal: LuaTable = lua.globals().get("__journal_de_combat")?;
    // TSK-937 : `CombatLogGetCurrentEventInfo()` rend la derniere entree (addons ecrits pour 4.x+).
    journal.raw_set("dernier", entree.clone())?;
    let entrees: LuaTable = journal.get("entrees")?;
    entrees.raw_set(entrees.raw_len() + 1, entree.clone())?;
    if entrees.raw_len() > ENTREES_MAX {
        let retirer: LuaFunction = lua.globals().get::<LuaTable>("table")?.get("remove")?;
        retirer.call::<()>((entrees, 1))?;
    }

    let passe: LuaFunction = lua.globals().get("__journal_de_combat_passe")?;
    let visible = passe.call::<bool>(entree)?;
    Ok((visible, LuaMultiValue::from_vec(valeurs)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moteur() -> Lua {
        let lua = Lua::new();
        let bit = lua.create_table().unwrap();
        bit.set("band", lua.create_function(|_, (a, b): (i64, i64)| Ok(a & b)).unwrap()).unwrap();
        lua.globals().set("bit", bit).unwrap();
        register(&lua).unwrap();
        lua
    }

    fn coup(de: u32, sur: u32, montant: f64) -> EvenementDeCombat {
        EvenementDeCombat {
            horodatage: 1.0,
            sous_evenement: "SWING_DAMAGE".into(),
            source: Partie { guid: 1, nom: Some("Moi".into()), drapeaux: de },
            cible: Partie { guid: 2, nom: Some("Loup".into()), drapeaux: sur },
            champs: vec![Champ::Nombre(montant), Champ::Nombre(0.0), Champ::Nombre(1.0)],
        }
    }

    const MOI: u32 = 0x511;
    const MOB: u32 = 0xA48;
    const COMBATLOG_FILTER_MINE: i64 = 0x7D01 | 0x10;

    #[test]
    fn un_filtre_sur_la_source_ne_garde_que_mes_evenements() {
        let lua = moteur();
        lua.load(format!("CombatLogResetFilter(); CombatLogAddFilter(nil, {COMBATLOG_FILTER_MINE}, nil)"))
            .exec()
            .unwrap();
        let (mien, _) = ajouter(&lua, &coup(MOI, MOB, 10.0)).unwrap();
        let (subi, _) = ajouter(&lua, &coup(MOB, MOI, 7.0)).unwrap();
        assert!(mien, "mon coup passe le filtre « mes evenements »");
        assert!(!subi, "le coup du loup n'est pas de moi");
        assert_eq!(lua.load("return CombatLogGetNumEntries()").eval::<i64>().unwrap(), 1);
    }

    /// Le refiltrage pose 0 puis recule : il doit lire de la plus recente a
    /// la plus ancienne, et s'arreter apres la derniere.
    #[test]
    fn le_refiltrage_relit_du_plus_recent_au_plus_ancien() {
        let lua = moteur();
        for montant in [1.0, 2.0, 3.0] {
            ajouter(&lua, &coup(MOI, MOB, montant)).unwrap();
        }
        let lus: Vec<f64> = lua
            .load(
                r#"
                local lus = {}
                CombatLogSetCurrentEntry(0)
                local ok = CombatLogGetCurrentEntry() ~= nil
                while ok do
                    local _, _, _, _, _, _, _, _, montant = CombatLogGetCurrentEntry()
                    lus[#lus + 1] = montant
                    ok = CombatLogAdvanceEntry(-1)
                end
                return lus
            "#,
            )
            .eval()
            .unwrap();
        assert_eq!(lus, vec![3.0, 2.0, 1.0]);
    }
}
