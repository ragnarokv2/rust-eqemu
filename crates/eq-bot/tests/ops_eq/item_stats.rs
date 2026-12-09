//! `eq.get_item_stat(item_id, identifier)` against `InventoryProfile::GetItemStatValue` (zone/inventory.cpp):
//! every identifier of its table that is a plain integer column of `items` (the same name, or `heroic_x` for
//! `heroicx`, `augslotNtype`, the click, proc, worn, focus and scroll effect columns) is read for a few items
//! with different stats, in any letter case, and an unknown identifier, an empty one or an item that does not
//! exist gives 0. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;
use mysql_async::prelude::Queryable;

/// (identifier, column of `items`)
const STATS: &[(&str, &str)] = &[
    ("itemclass", "itemclass"),
    ("id", "id"),
    ("weight", "weight"),
    ("norent", "norent"),
    ("nodrop", "nodrop"),
    ("size", "size"),
    ("slots", "slots"),
    ("price", "price"),
    ("icon", "icon"),
    ("loregroup", "loregroup"),
    ("pendingloreflag", "pendingloreflag"),
    ("artifactflag", "artifactflag"),
    ("summonedflag", "summonedflag"),
    ("fvnodrop", "fvnodrop"),
    ("favor", "favor"),
    ("guildfavor", "guildfavor"),
    ("pointtype", "pointtype"),
    ("bagtype", "bagtype"),
    ("bagslots", "bagslots"),
    ("bagsize", "bagsize"),
    ("bagwr", "bagwr"),
    ("benefitflag", "benefitflag"),
    ("tradeskills", "tradeskills"),
    ("cr", "cr"),
    ("dr", "dr"),
    ("pr", "pr"),
    ("mr", "mr"),
    ("fr", "fr"),
    ("astr", "astr"),
    ("asta", "asta"),
    ("aagi", "aagi"),
    ("adex", "adex"),
    ("acha", "acha"),
    ("aint", "aint"),
    ("awis", "awis"),
    ("hp", "hp"),
    ("mana", "mana"),
    ("ac", "ac"),
    ("deity", "deity"),
    ("skillmodvalue", "skillmodvalue"),
    ("skillmodtype", "skillmodtype"),
    ("banedmgrace", "banedmgrace"),
    ("banedmgamt", "banedmgamt"),
    ("banedmgbody", "banedmgbody"),
    ("magic", "magic"),
    ("casttime_", "casttime_"),
    ("reqlevel", "reqlevel"),
    ("bardtype", "bardtype"),
    ("bardvalue", "bardvalue"),
    ("light", "light"),
    ("delay", "delay"),
    ("reclevel", "reclevel"),
    ("recskill", "recskill"),
    ("elemdmgtype", "elemdmgtype"),
    ("elemdmgamt", "elemdmgamt"),
    ("range", "range"),
    ("damage", "damage"),
    ("color", "color"),
    ("classes", "classes"),
    ("races", "races"),
    ("maxcharges", "maxcharges"),
    ("itemtype", "itemtype"),
    ("material", "material"),
    ("casttime", "casttime"),
    ("elitematerial", "elitematerial"),
    ("herosforgemodel", "herosforgemodel"),
    ("procrate", "procrate"),
    ("shielding", "shielding"),
    ("stunresist", "stunresist"),
    ("strikethrough", "strikethrough"),
    ("extradmgskill", "extradmgskill"),
    ("extradmgamt", "extradmgamt"),
    ("spellshield", "spellshield"),
    ("avoidance", "avoidance"),
    ("accuracy", "accuracy"),
    ("factionmod1", "factionmod1"),
    ("factionmod2", "factionmod2"),
    ("factionmod3", "factionmod3"),
    ("factionmod4", "factionmod4"),
    ("factionamt1", "factionamt1"),
    ("factionamt2", "factionamt2"),
    ("factionamt3", "factionamt3"),
    ("factionamt4", "factionamt4"),
    ("augtype", "augtype"),
    ("ldontheme", "ldontheme"),
    ("ldonprice", "ldonprice"),
    ("ldonsold", "ldonsold"),
    ("banedmgraceamt", "banedmgraceamt"),
    ("augrestrict", "augrestrict"),
    ("endur", "endur"),
    ("dotshielding", "dotshielding"),
    ("attack", "attack"),
    ("regen", "regen"),
    ("manaregen", "manaregen"),
    ("enduranceregen", "enduranceregen"),
    ("haste", "haste"),
    ("damageshield", "damageshield"),
    ("recastdelay", "recastdelay"),
    ("recasttype", "recasttype"),
    ("augdistiller", "augdistiller"),
    ("attuneable", "attuneable"),
    ("nopet", "nopet"),
    ("potionbelt", "potionbelt"),
    ("stackable", "stackable"),
    ("notransfer", "notransfer"),
    ("questitemflag", "questitemflag"),
    ("stacksize", "stacksize"),
    ("potionbeltslots", "potionbeltslots"),
    ("book", "book"),
    ("booktype", "booktype"),
    ("svcorruption", "svcorruption"),
    ("purity", "purity"),
    ("backstabdmg", "backstabdmg"),
    ("dsmitigation", "dsmitigation"),
    ("healamt", "healamt"),
    ("spelldmg", "spelldmg"),
    ("ldonsellbackrate", "ldonsellbackrate"),
    ("scriptfileid", "scriptfileid"),
    ("expendablearrow", "expendablearrow"),
    ("clairvoyance", "clairvoyance"),
    ("clickeffect", "clickeffect"),
    ("clicktype", "clicktype"),
    ("clicklevel", "clicklevel"),
    ("clicklevel2", "clicklevel2"),
    ("proceffect", "proceffect"),
    ("proctype", "proctype"),
    ("proclevel", "proclevel"),
    ("proclevel2", "proclevel2"),
    ("worneffect", "worneffect"),
    ("worntype", "worntype"),
    ("wornlevel", "wornlevel"),
    ("wornlevel2", "wornlevel2"),
    ("focuseffect", "focuseffect"),
    ("focustype", "focustype"),
    ("focuslevel", "focuslevel"),
    ("focuslevel2", "focuslevel2"),
    ("scrolleffect", "scrolleffect"),
    ("scrolltype", "scrolltype"),
    ("scrolllevel", "scrolllevel"),
    ("scrolllevel2", "scrolllevel2"),
    ("augslot1type", "augslot1type"),
    ("augslot1visible", "augslot1visible"),
    ("augslot2type", "augslot2type"),
    ("augslot2visible", "augslot2visible"),
    ("augslot3type", "augslot3type"),
    ("augslot3visible", "augslot3visible"),
    ("augslot4type", "augslot4type"),
    ("augslot4visible", "augslot4visible"),
    ("augslot5type", "augslot5type"),
    ("augslot5visible", "augslot5visible"),
    ("augslot6type", "augslot6type"),
    ("augslot6visible", "augslot6visible"),
    ("heroicstr", "heroic_str"),
    ("heroicint", "heroic_int"),
    ("heroicwis", "heroic_wis"),
    ("heroicagi", "heroic_agi"),
    ("heroicdex", "heroic_dex"),
    ("heroicsta", "heroic_sta"),
    ("heroiccha", "heroic_cha"),
    ("heroicmr", "heroic_mr"),
    ("heroicfr", "heroic_fr"),
    ("heroiccr", "heroic_cr"),
    ("heroicdr", "heroic_dr"),
    ("heroicpr", "heroic_pr"),
    ("heroicsvcorrup", "heroic_svcorrup"),
];

#[test]
fn item_stats_by_identifier() {
    // Cloth Cap, then the first item with a heroic stat, a click effect, a proc, a focus effect and augment slots
    let picks = [
        "id = 1001",
        "heroic_str > 0",
        "clickeffect > 0 AND clicktype > 0",
        "proceffect > 0 AND proctype > 0",
        "focuseffect > 0",
        "augslot1type > 0 AND augslot2type > 0",
        "scrolleffect > 0",
        "ac > 20 AND hp > 20 AND mana > 20",
    ];
    let tweaks: Vec<String> = picks
        .iter()
        .map(|w| {
            format!(
                "INSERT IGNORE INTO {{p}}items SELECT * FROM items WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE id < 100000 AND ({w})) t)"
            )
        })
        .collect();
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let rows: Vec<mysql_async::Row> = c
            .query(format!("SELECT * FROM {p}items ORDER BY id LIMIT 12"))
            .await
            .unwrap();
        assert!(rows.len() >= 6, "{} items", rows.len());
        let mut cases: Vec<(String, String)> = Vec::new();
        for r in &rows {
            let id: i64 = r.get("id").unwrap();
            let want: Vec<String> = STATS
                .iter()
                // static_cast<int> of an unsigned column (color) wraps
                .map(|(_, col)| {
                    (r.get::<Option<i64>, _>(*col).flatten().unwrap_or(0) as i32).to_string()
                })
                .collect();
            let idents: Vec<String> = STATS.iter().map(|(i, _)| format!("\"{i}\"")).collect();
            // the identifiers whose answer differs from the column, as name=got/want
            cases.push((
                format!(
                    "(function() local w = {{{}}} local bad = {{}} for i, n in ipairs({{{}}}) do local g = eq.get_item_stat({id}, n) if g ~= w[i] then bad[#bad + 1] = n .. '=' .. g .. '/' .. w[i] end end return table.concat(bad, ' ') end)()",
                    want.join(","),
                    idents.join(",")
                ),
                String::new(),
            ));
            // the identifier is not case sensitive
            cases.push((
                format!(
                    "eq.get_item_stat({id}, \"AC\") .. \",\" .. eq.get_item_stat({id}, \"Hp\")"
                ),
                format!(
                    "{},{}",
                    r.get::<Option<i64>, _>("ac").flatten().unwrap_or(0),
                    r.get::<Option<i64>, _>("hp").flatten().unwrap_or(0)
                ),
            ));
        }
        for (e, w) in [
            ("eq.get_item_stat(1001, \"\")", "0"),
            ("eq.get_item_stat(1001, \"nosuchstat\")", "0"),
            ("eq.get_item_stat(2000000000, \"ac\")", "0"),
            ("eq.get_item_stat(0, \"id\")", "0"),
        ] {
            cases.push((e.to_string(), w.to_string()));
        }
        run_cases(&st, "Itemstatone", "", &cases).await;
    });
}
