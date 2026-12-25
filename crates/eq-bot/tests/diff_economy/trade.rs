//! The player trade window (`etrade`): two players trade items and coin both ways, one cancels, a no-drop item is
//! refused, a bag with an item in it changes hands.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use eq_rof2::ops;

use super::{Window, give, mark, nap, rows, second_character, see, since};

/// Coin and three kinds of item for A: a tradeable item (slot 30), a no-drop item (31) and a bag (23) with a tradeable
/// item in it (4010); B gets coin and a tradeable stack of its own.
pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    vec![
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
             SELECT id, 100, 50, 20, 10 FROM {p}character_data WHERE name = '{name}'"
        ),
        give(
            p,
            name,
            30,
            1,
            "itemclass = 0 AND nodrop = 1 AND norent = 1 AND stackable = 0 AND size <= 2 AND weight <= 10 AND (slots & 8192) <> 0",
        ),
        give(
            p,
            name,
            31,
            1,
            "itemclass = 0 AND nodrop = 0 AND stackable = 0 AND size <= 2 AND weight <= 10 AND (slots & 8192) <> 0",
        ),
        give(
            p,
            name,
            23,
            1,
            "itemclass = 1 AND bagslots >= 4 AND bagtype = 0 AND bagsize >= 3 AND nodrop = 1 AND weight <= 10",
        ),
        give(
            p,
            name,
            4010,
            1,
            "itemclass = 0 AND nodrop = 1 AND stackable = 0 AND size <= 1 AND weight <= 1 AND id > 1000",
        ),
    ]
}

fn seed_b() -> Vec<String> {
    vec![
        "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
         SELECT id, 5, 0, 30, 0 FROM {p}character_data WHERE name = '{name}'"
            .to_string(),
        give(
            "{p}",
            "{name}",
            30,
            20,
            "stackable = 1 AND stacksize >= 20 AND nodrop = 1 AND itemclass = 0",
        ),
    ]
}

/// What both characters hold and own, as the database says.
async fn notes() -> Vec<String> {
    let mut v = rows(
        "SELECT c.name, i.slot_id, i.item_id, i.charges FROM {p}inventory i \
         JOIN {p}character_data c ON c.id = i.character_id ORDER BY c.name, i.slot_id",
    )
    .await;
    v.extend(
        rows(
            "SELECT c.name, u.platinum, u.gold, u.silver, u.copper FROM {p}character_currency u \
             JOIN {p}character_data c ON c.id = u.id ORDER BY c.name",
        )
        .await,
    );
    v
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    let (mut b, name_b, cap_b) = match second_character(cfg_b, spec, &seed_b()).await {
        Ok(x) => x,
        Err(e) => return Err((w, e)),
    };
    let r = run(bot, cap, &mut b, &cap_b, &name_b, &mut w).await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

/// One window: the script `f` runs between two marks of both captures.
macro_rules! window {
    ($w:ident, $name:expr, $cap:expr, $cap_b:expr, $body:block) => {{
        let (fa, fb) = (mark($cap), mark($cap_b));
        $body
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        $w.push(Window {
            name: $name.into(),
            notes: notes().await,
            bots: vec![since($cap, fa), since($cap_b, fb)],
        });
    }};
}

async fn run(
    a: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    name_b: &str,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name_a = a.with_model(|m| m.me.name.clone());
    let id_b = see(a, name_b).await?;
    let id_a = see(b, &name_a).await?;
    // slots: the cursor 33, the trade window 3000..3007; coin: from the purse (1) to the trade window (3)
    window!(w, "A asks, B agrees", cap, cap_b, {
        let asked = b.op_count(ops::OP_TradeRequest);
        a.trade_request(id_b);
        if !b
            .wait_op(ops::OP_TradeRequest, asked, Duration::from_secs(3))
            .await
        {
            eprintln!("etrade: B was not asked");
        }
        b.trade_request_ack(id_a);
    });
    window!(w, "A puts an item and coin in the window", cap, cap_b, {
        a.move_item_slot(30, 33, 0);
        nap().await;
        a.move_item_slot(33, 3000, 0);
        nap().await;
        a.move_coin(1, 3, 3, 3);
        nap().await;
        a.move_coin(1, 3, 2, 2);
    });
    window!(
        w,
        "B puts coin and a part of its stack in the window",
        cap,
        cap_b,
        {
            b.move_coin(1, 3, 3, 1);
            nap().await;
            b.move_coin(1, 3, 1, 4);
            nap().await;
            // 5 of the 20: the stack is split onto the cursor first, then the window
            b.move_item_slot(30, 33, 5);
            nap().await;
            b.move_item_slot(33, 3000, 0);
        }
    );
    window!(w, "A accepts", cap, cap_b, {
        a.trade_accept(id_b);
    });
    window!(
        w,
        "B takes more coin out and puts it back (the accept is reset)",
        cap,
        cap_b,
        {
            // coin moved out of the window is not possible for the client, only another item in: B adds a copper
            b.move_coin(1, 3, 0, 7);
        }
    );
    window!(w, "both accept: the trade is done", cap, cap_b, {
        let done = a.op_count(ops::OP_FinishTrade);
        a.trade_accept(id_b);
        nap().await;
        b.trade_accept(id_a);
        if !a
            .wait_op(ops::OP_FinishTrade, done, Duration::from_secs(3))
            .await
        {
            eprintln!("etrade: the trade did not finish");
        }
    });
    // a second trade: A offers the bag and cancels
    window!(w, "a second trade is asked and agreed", cap, cap_b, {
        let asked = b.op_count(ops::OP_TradeRequest);
        a.trade_request(id_b);
        if !b
            .wait_op(ops::OP_TradeRequest, asked, Duration::from_secs(3))
            .await
        {
            eprintln!("etrade: B was not asked the second time");
        }
        b.trade_request_ack(id_a);
    });
    window!(w, "A offers the bag with its item", cap, cap_b, {
        a.move_item_slot(23, 33, 0);
        nap().await;
        a.move_item_slot(33, 3000, 0);
    });
    // the real client answers a cancel with a cancel of its own, which the C++ waits for before it returns the
    // other side (the Rust zone returns both at once: a client that never answers must not keep the coin)
    window!(w, "A cancels, B's client answers", cap, cap_b, {
        a.trade_cancel(id_b);
        nap().await;
        b.trade_cancel(id_a);
    });
    // a third trade for the bag: B takes it
    window!(w, "a third trade for the bag", cap, cap_b, {
        let asked = b.op_count(ops::OP_TradeRequest);
        a.trade_request(id_b);
        if !b
            .wait_op(ops::OP_TradeRequest, asked, Duration::from_secs(3))
            .await
        {
            eprintln!("etrade: B was not asked the third time");
        }
        b.trade_request_ack(id_a);
        nap().await;
        a.move_item_slot(23, 33, 0);
        nap().await;
        a.move_item_slot(33, 3000, 0);
    });
    window!(w, "the bag changes hands", cap, cap_b, {
        let done = a.op_count(ops::OP_FinishTrade);
        a.trade_accept(id_b);
        nap().await;
        b.trade_accept(id_a);
        if !a
            .wait_op(ops::OP_FinishTrade, done, Duration::from_secs(3))
            .await
        {
            eprintln!("etrade: the bag trade did not finish");
        }
    });
    // a fourth trade: B puts a no-drop item in the window, which the zone takes for a hacked client and kicks
    window!(w, "a fourth trade is asked and agreed", cap, cap_b, {
        let asked = b.op_count(ops::OP_TradeRequest);
        a.trade_request(id_b);
        if !b
            .wait_op(ops::OP_TradeRequest, asked, Duration::from_secs(3))
            .await
        {
            eprintln!("etrade: B was not asked the fourth time");
        }
        b.trade_request_ack(id_a);
    });
    window!(
        w,
        "B puts a no-drop item in the window (kicked)",
        cap,
        cap_b,
        {
            b.move_item_slot(31, 33, 0);
            nap().await;
            b.move_item_slot(33, 3001, 0);
        }
    );
    Ok(())
}
