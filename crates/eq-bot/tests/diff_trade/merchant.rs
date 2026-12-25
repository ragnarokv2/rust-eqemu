//! Merchants (`tmerch`) and alternate currency merchants (`tmerchx`): the window and its price list, buying one item, a
//! stack and what a client may not (or may, by the slot number) buy, selling and what the merchant keeps, a second
//! player looking at the merchant afterwards, a merchant that refuses, one that is on a faction the character does not
//! like, and the alternate currency requests.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::{Npc, window};
use crate::diff_economy::{Window, give, nap, rows, second_character};

const CLOTH_CAP: u32 = 1001;
const CLOTH_VEIL: u32 = 1002;
const CLOTH_CHOKER: u32 = 1003;
const CLOTH_SHIRT: u32 = 1004;
const CLOTH_SHAWL: u32 = 1005;
const CLOTH_CAPE: u32 = 1006;
const SHURIKEN: u32 = 6915;
const BARBS: u32 = 5598;
const BOULDER: u32 = 8013;
/// 315 platinum: more than the character has.
const SWORD: u32 = 33716;
/// A lore item that costs nothing (the character holds one).
const LORE: u32 = 55622;
const SATCHEL: u32 = 17310;
const SATCHEL2: u32 = 57262;
/// A charged item (3 charges).
const KHUKRI: u32 = 5126;
const CUTLASS: u32 = 5377;
const NO_PRICE: u32 = 1115;
/// The two factions the merchants stand for, and the standing the character has with each.
const FRIENDLY_ISH: u32 = 219;
const HOSTILE: u32 = 220;

pub fn npcs(kind: &str) -> Vec<Npc> {
    let n = |id, name, class, dy, merchant, faction, keeps, alt| Npc {
        id,
        name,
        class,
        dy,
        merchant,
        faction,
        keeps,
        alt,
    };
    if kind == "tmerchx" {
        return vec![n(99_991_006, "Tmerchx", 70, 12.0, 99_991_006, 0, 0, 4)];
    }
    vec![
        n(99_991_001, "Tmerch", 41, 12.0, 99_991_001, 0, 1, 0),
        n(
            99_991_002, "Tmerchh", 41, 14.0, 99_991_002, 99_991_002, 1, 0,
        ),
        n(
            99_991_003, "Tmerchf", 41, 16.0, 99_991_003, 99_991_003, 1, 0,
        ),
        n(99_991_005, "Tmerchn", 41, 18.0, 0, 0, 0, 0),
        n(99_991_007, "Tdummy", 1, 20.0, 0, 0, 0, 0),
    ]
}

/// The merchants' lists, their factions, the currency.
pub async fn prepare(c: &mut mysql_async::Conn, kind: &str, spec: &CharSpec) -> Result<(), String> {
    // every class but the character's
    let others = 65535u32 & !(1u32 << (spec.class - 1));
    // merchant, slot, item, faction_required, level_required, min_status, classes_required, probability, alt cost
    #[allow(clippy::type_complexity)]
    let rows: Vec<(u32, u32, u32, i32, u32, u32, u32, u32, u32)> = if spec.class == 0 {
        vec![]
    } else {
        let all = 65535;
        vec![
            (99_991_001, 1, CLOTH_CAP, -100, 0, 0, all, 100, 0),
            (99_991_001, 2, SHURIKEN, -100, 0, 0, all, 100, 0),
            (99_991_001, 3, SWORD, -100, 0, 0, all, 100, 0),
            (99_991_001, 4, LORE, -100, 0, 0, all, 100, 0),
            (99_991_001, 5, CLOTH_SHIRT, -100, 60, 0, all, 100, 0),
            (99_991_001, 6, CLOTH_SHAWL, 1100, 0, 0, all, 100, 0),
            (99_991_001, 7, CLOTH_CAPE, -100, 0, 0, all, 0, 0),
            (99_991_001, 8, CLOTH_CHOKER, -100, 0, 0, others, 100, 0),
            (99_991_001, 9, SATCHEL, -100, 0, 100, all, 100, 0),
            (99_991_001, 10, SATCHEL2, -100, 0, 0, all, 100, 0),
            (99_991_001, 11, CLOTH_VEIL, -100, 0, 0, all, 100, 0),
            (99_991_001, 12, KHUKRI, -100, 0, 0, all, 100, 0),
            (99_991_002, 1, CLOTH_CAP, -100, 0, 0, all, 100, 0),
            (99_991_003, 1, CLOTH_CAP, -100, 0, 0, all, 100, 0),
            (99_991_003, 2, SHURIKEN, -100, 0, 0, all, 100, 0),
            // alternate currency: price in Radiant Crystals
            (99_991_006, 1, CLOTH_CAP, -100, 0, 0, all, 100, 5),
            (99_991_006, 2, SHURIKEN, -100, 0, 0, all, 100, 2),
            (99_991_006, 3, BARBS, -100, 0, 0, all, 100, 50),
            (99_991_006, 4, LORE, -100, 0, 0, all, 100, 1),
            (99_991_006, 5, CLOTH_SHIRT, -100, 60, 0, all, 100, 3),
            (99_991_006, 6, BOULDER, -100, 0, 0, all, 100, 4),
        ]
    };
    let mut qs = vec![
        // the rules of the price kinds: the classic price modifier (with a greedy merchant), and the plain multipliers
        match kind {
            "tmerchc" => "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Merchant:UseClassicPriceMod', 'true')".to_string(),
            "tmerchm" => "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Merchant:UsePriceMod', 'false'), (1, 'Merchant:SellCostMod', '1.2'), (1, 'Merchant:BuyCostMod', '0.8')".to_string(),
            _ => "SELECT 1".to_string(),
        },
        "UPDATE npc_types SET greed = 40 WHERE id = 99991001".to_string(),
        "DELETE FROM merchantlist WHERE merchantid >= 99991000".to_string(),
        "DELETE FROM merchantlist_temp".to_string(),
        format!(
            "REPLACE INTO npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES (99991002, 'tradeh', {HOSTILE}, 0), (99991003, 'tradef', {FRIENDLY_ISH}, 0)"
        ),
    ];
    for (m, slot, item, fac, lvl, status, classes, prob, alt) in rows {
        qs.push(format!(
            "INSERT INTO merchantlist (merchantid, slot, item, faction_required, level_required, min_status, max_status, alt_currency_cost, classes_required, probability) \
             VALUES ({m}, {slot}, {item}, {fac}, {lvl}, {status}, 255, {alt}, {classes}, {prob})"
        ));
    }
    for q in qs {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    Ok(())
}

/// The character: coin, things to sell, a lore item it holds, its standing with the two factions.
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let me = format!("SELECT id FROM {p}character_data WHERE name = '{name}'");
    let item = |slot: i32, id: u32, n: u32| give(p, name, slot, n, &format!("id = {id}"));
    let mut v = vec![
        format!("DELETE FROM {p}inventory WHERE character_id = ({me})"),
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) SELECT id, 100, 0, 0, 0 FROM {p}character_data WHERE name = '{name}'"
        ),
        give(
            p,
            name,
            23,
            1,
            "id > 1100 AND itemclass = 0 AND nodrop = 1 AND stackable = 0 AND price BETWEEN 100 AND 2000 AND lore NOT LIKE '*%'",
        ),
        give(
            p,
            name,
            24,
            1,
            "itemclass = 0 AND nodrop = 0 AND stackable = 0 AND price > 0 AND size <= 2",
        ),
        item(25, SHURIKEN, 20),
        item(26, SATCHEL, 1),
        item(27, NO_PRICE, 1),
        item(28, LORE, 1),
        item(29, CLOTH_VEIL, 1),
        item(30, CUTLASS, 1),
        item(31, BOULDER, 30),
        format!(
            "REPLACE INTO {p}faction_values (char_id, faction_id, current_value, temp) SELECT id, {FRIENDLY_ISH}, -300, 0 FROM {p}character_data WHERE name = '{name}'"
        ),
        format!(
            "REPLACE INTO {p}faction_values (char_id, faction_id, current_value, temp) SELECT id, {HOSTILE}, -2000, 0 FROM {p}character_data WHERE name = '{name}'"
        ),
    ];
    if matches!(kind, "tmerchc" | "tmerchm") {
        // a charisma below the formulas' break points
        v.push(format!(
            "UPDATE {p}character_data SET cha = 60 WHERE name = '{name}'"
        ));
    }
    if kind == "tmerchx" {
        v.push(format!(
            "REPLACE INTO {p}character_alt_currency (char_id, currency_id, amount) SELECT id, 4, 20 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------------
// The packets
// ---------------------------------------------------------------------------------------------------------------------

fn me(bot: &Bot) -> u32 {
    u32::from(bot.with_model(|m| m.me.id))
}

/// `Merchant_Sell_Struct` of RoF2 (32 bytes): the client's buy of a merchant slot.
fn buy(npc: u32, me: u32, slot: u32, qty: u32) -> Vec<u8> {
    let mut b = vec![];
    for v in [npc, me, slot, 0, qty, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    b
}

/// `Merchant_Purchase_Struct` of RoF2 (20 bytes): the sale of a possession slot.
fn sell(npc: u32, slot: u32, qty: u32) -> Vec<u8> {
    let s = eq_rof2::slots::server_to_rof2_typeless_slot(
        slot,
        eq_rof2::consts::eq::invtype::typePossessions,
    );
    let mut b = npc.to_le_bytes().to_vec();
    for v in [s.Slot, s.SubIndex, s.AugIndex, s.Unknown01] {
        b.extend(v.to_le_bytes());
    }
    b.extend(qty.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b
}

fn typeless(slot: u32) -> Vec<u8> {
    let s = eq_rof2::slots::server_to_rof2_typeless_slot(
        slot,
        eq_rof2::consts::eq::invtype::typePossessions,
    );
    [s.Slot, s.SubIndex, s.AugIndex, s.Unknown01]
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect()
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// What the character carries and owns, and what the merchants keep, as the database says.
async fn notes() -> Vec<String> {
    let mut v = rows(
        "SELECT i.slot_id, i.item_id, i.charges FROM {p}inventory i JOIN {p}character_data c ON c.id = i.character_id \
         WHERE c.name = 'Eqbotdiff' ORDER BY i.slot_id",
    )
    .await;
    v.extend(
        rows(
            "SELECT u.platinum, u.gold, u.silver, u.copper FROM {p}character_currency u \
             JOIN {p}character_data c ON c.id = u.id WHERE c.name = 'Eqbotdiff'",
        )
        .await,
    );
    v.extend(
        rows("SELECT a.currency_id, a.amount FROM {p}character_alt_currency a ORDER BY a.currency_id")
            .await,
    );
    v.extend(
        rows("SELECT npcid, slot, itemid, charges FROM {p}merchantlist_temp ORDER BY npcid, slot")
            .await,
    );
    v
}

async fn entity(bot: &Bot, name: &str) -> Result<u32, String> {
    bot.wait_until(|m| m.spawn_by_name(name).is_some(), Duration::from_secs(10))
        .await
        .map_err(|e| format!("{name} is not in sight: {e}"))?;
    bot.with_model(|m| m.spawn_by_name(name).map(|s| s.info.id))
        .ok_or_else(|| "no spawn".to_string())
}

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    let r = if kind == "tmerchx" {
        alt(bot, cap, &mut w).await
    } else {
        // a second player that looks at the merchant after the first sold to it
        match second_character(cfg_b, spec, &[]).await {
            Ok((mut b, _, cap_b)) => {
                let r = run(bot, cap, &mut b, &cap_b, &mut w).await;
                eq_bot::time::sleep(Duration::from_secs(1)).await;
                let _ = b.camp(Duration::from_millis(300)).await;
                r
            }
            Err(e) => Err(e),
        }
    };
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn run(
    a: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    nap().await;
    let m = entity(a, "Tmerch").await?;
    let hostile = entity(a, "Tmerchh").await?;
    let apprehensive = entity(a, "Tmerchf").await?;
    let empty = entity(a, "Tmerchn").await?;
    let dummy = entity(a, "Tdummy").await?;
    let me_a = me(a);
    window!(w, "open a merchant", [cap], notes().await, {
        a.open_shop(m);
    });
    // selling (first: the purse and the slots are free again for the buys)
    window!(w, "sell an item", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 23, 1));
    });
    window!(w, "sell a no-drop item", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 24, 1));
    });
    window!(
        w,
        "sell 5 of a stack the merchant lists",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerSell, sell(m, 25, 5));
        }
    );
    window!(w, "sell the rest of that stack", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 25, 15));
    });
    window!(w, "sell more than a stack holds", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 31, 40));
    });
    window!(w, "sell 5 of a stack", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 31, 5));
    });
    window!(w, "sell the rest of the stack", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 31, 25));
    });
    // empty: a filled bag is refused here, C++ destroys what is in it (`an_item_that_holds_others_is_not_bought`)
    window!(w, "sell a bag", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 26, 1));
    });
    window!(
        w,
        "sell an item that is worth nothing",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerSell, sell(m, 27, 1));
        }
    );
    window!(
        w,
        "sell an item the merchant has on its list",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerSell, sell(m, 29, 1));
        }
    );
    window!(w, "sell a charged item", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 30, 1));
    });
    window!(w, "sell from an empty slot", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerSell, sell(m, 32, 1));
    });
    window!(
        w,
        "sell to an NPC that is no merchant",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerSell, sell(dummy, 24, 1));
        }
    );
    window!(
        w,
        "sell to a merchant that keeps nothing",
        [cap],
        notes().await,
        {
            a.open_shop(empty);
            nap().await;
            a.send_raw(ops::OP_ShopPlayerSell, sell(empty, 28, 1));
        }
    );
    // a second player looks at the merchant: the list and what was sold
    window!(
        w,
        "another player opens the merchant",
        [cap, cap_b],
        notes().await,
        {
            b.open_shop(m);
        }
    );
    window!(
        w,
        "open the merchant again (the sold items are on the list)",
        [cap, cap_b],
        notes().await,
        {
            a.close_shop();
            nap().await;
            a.open_shop(m);
        }
    );
    // buying
    window!(w, "buy one item", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 1, 1));
    });
    window!(w, "buy 5 of a stack", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 2, 5));
    });
    window!(
        w,
        "buy more of a stack than it holds",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 2, 500));
        }
    );
    window!(w, "buy three of a plain item", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 11, 3));
    });
    window!(w, "buy a charged item", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 12, 1));
    });
    window!(
        w,
        "buy what costs more than the purse holds",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 3, 1));
        }
    );
    window!(w, "buy a lore item it holds", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 4, 1));
    });
    // rows the window did not list: only the level is checked again
    for (name, slot) in [
        ("buy a slot the level hides", 5),
        ("buy a slot the faction hides", 6),
        ("buy a slot with probability 0", 7),
        ("buy a slot another class may buy", 8),
        ("buy a slot the status hides", 9),
        ("buy a slot that is not on the list", 99),
    ] {
        window!(w, name, [cap], notes().await, {
            a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, slot, 1));
        });
    }
    window!(
        w,
        "buy from an NPC that is no merchant",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerBuy, buy(dummy, me_a, 1, 1));
        }
    );
    window!(w, "buy nothing (quantity 0)", [cap], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 1, 0));
    });
    // buying a sold item: the whole of its stock, and the item is taken off the lists of the zone when it is gone
    window!(w, "buy a sold item", [cap, cap_b], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 13, 1));
    });
    window!(
        w,
        "buy a sold stack in part",
        [cap, cap_b],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 14, 2));
        }
    );
    window!(w, "buy a sold charged item", [cap, cap_b], notes().await, {
        a.send_raw(ops::OP_ShopPlayerBuy, buy(m, me_a, 16, 1));
    });
    window!(w, "close the window", [cap, cap_b], notes().await, {
        a.close_shop();
        nap().await;
        b.close_shop();
    });
    // merchants that are not the plain one
    window!(
        w,
        "open a merchant on a faction the character dislikes",
        [cap],
        notes().await,
        {
            a.open_shop(hostile);
        }
    );
    window!(
        w,
        "open a merchant on a faction the character has doubts about",
        [cap],
        notes().await,
        {
            a.open_shop(apprehensive);
        }
    );
    window!(
        w,
        "buy from a merchant that refused",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_ShopPlayerBuy, buy(hostile, me_a, 1, 1));
        }
    );
    window!(w, "open a merchant with no list", [cap], notes().await, {
        a.open_shop(empty);
    });
    window!(
        w,
        "open an NPC that is no merchant",
        [cap],
        notes().await,
        {
            a.open_shop(dummy);
        }
    );
    window!(w, "close with no window open", [cap], notes().await, {
        a.close_shop();
    });
    Ok(())
}

/// The alternate currency merchant.
async fn alt(a: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    nap().await;
    let m = entity(a, "Tmerchx").await?;
    window!(w, "ask for the list", [cap], notes().await, {
        a.send_raw(ops::OP_AltCurrencyMerchantRequest, words(&[m]));
    });
    window!(w, "buy an item", [cap], notes().await, {
        a.send_raw(ops::OP_AltCurrencyPurchase, words(&[m, CLOTH_CAP, 1]));
    });
    window!(
        w,
        "buy an item that costs more than the character has",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_AltCurrencyPurchase, words(&[m, BARBS, 1]));
        }
    );
    window!(
        w,
        "buy an item that is not on the list",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_AltCurrencyPurchase, words(&[m, CLOTH_VEIL, 1]));
        }
    );
    window!(w, "buy an item the level hides", [cap], notes().await, {
        a.send_raw(ops::OP_AltCurrencyPurchase, words(&[m, CLOTH_SHIRT, 1]));
    });
    window!(w, "buy a lore item that is held", [cap], notes().await, {
        a.send_raw(ops::OP_AltCurrencyPurchase, words(&[m, LORE, 1]));
    });
    window!(w, "buy a stackable item", [cap], notes().await, {
        a.send_raw(ops::OP_AltCurrencyPurchase, words(&[m, SHURIKEN, 1]));
    });
    // the item to the cursor off again, so that the next buys have a free cursor
    window!(w, "ask what an item would bring", [cap], notes().await, {
        let mut b = words(&[m]);
        b.extend(typeless(23));
        b.extend(words(&[0; 17]));
        a.send_raw(ops::OP_AltCurrencySellSelection, b);
    });
    window!(w, "sell an item for the currency", [cap], notes().await, {
        let mut b = words(&[m]);
        b.extend(typeless(23));
        b.extend(words(&[1, 0]));
        a.send_raw(ops::OP_AltCurrencySell, b);
    });
    window!(w, "sell a stack for the currency", [cap], notes().await, {
        let mut b = words(&[m]);
        b.extend(typeless(31));
        b.extend(words(&[10, 0]));
        a.send_raw(ops::OP_AltCurrencySell, b);
    });
    window!(
        w,
        "sell an item the merchant does not list",
        [cap],
        notes().await,
        {
            let mut b = words(&[m]);
            b.extend(typeless(29));
            b.extend(words(&[1, 0]));
            a.send_raw(ops::OP_AltCurrencySell, b);
        }
    );
    window!(
        w,
        "take 3 of the currency as items",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_AltCurrencyReclaim, words(&[4, 0, 3, 0]));
        }
    );
    window!(w, "take more than there is", [cap], notes().await, {
        a.send_raw(ops::OP_AltCurrencyReclaim, words(&[4, 0, 500, 0]));
    });
    window!(
        w,
        "turn the items back into currency",
        [cap],
        notes().await,
        {
            a.send_raw(ops::OP_AltCurrencyReclaim, words(&[4, 0, 0, 1]));
        }
    );
    Ok(())
}
