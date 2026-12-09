//! `eq.send_parcel` against `lua_send_parcel` (zone/lua_general.cpp): a table with a character (by id or name),
//! an item id and a quantity inserts a `character_parcels` row in the next free slot (from PARCEL_BEGIN_SLOT, 1) and answers true; a missing
//! field, an unknown character or something that is not a table answers false. `eq.send_mail` goes to the UCS
//! (not part of this stack), so it is only called and must not raise an error. Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;
use mysql_async::prelude::Queryable;

#[test]
fn parcels_are_inserted_and_refused() {
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let setup = [
            "local c, n = e.self:CharacterID(), e.self:GetCleanName()",
            "eq.set_data('oe:p1', tostring(eq.send_parcel({character_id = c, item_id = 1001, quantity = 1, from_name = 'Oe Sender', note = 'oe note'})))",
            "eq.set_data('oe:p2', tostring(eq.send_parcel({name = n, item_id = 1002, quantity = 3})))",
            "eq.set_data('oe:p3', tostring(eq.send_parcel({character_id = c, quantity = 1})))",
            "eq.set_data('oe:p4', tostring(eq.send_parcel({name = 'Nobodyhere', item_id = 1001, quantity = 1})))",
            "eq.set_data('oe:p5', tostring(eq.send_parcel(5)))",
            "eq.set_data('oe:p6', tostring(eq.send_parcel({item_id = 1001, quantity = 1})))",
            "local ok, err = pcall(function() eq.send_mail('Nobodyhere', 'Oesender', 'oe subject', 'oe body') end)",
            "eq.set_data('oe:mail', ok and 'ok' or tostring(err))",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_data('oe:p1')", "true"),
            ("eq.get_data('oe:p2')", "true"),
            ("eq.get_data('oe:p3')", "false"),
            ("eq.get_data('oe:p4')", "false"),
            ("eq.get_data('oe:p5')", "false"),
            ("eq.get_data('oe:p6')", "false"),
            ("eq.get_data('oe:mail')", "ok"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Parcelone", "", &setup, &cases).await;
        let rows: Vec<(i64, i64, i64, String, String)> = st
            .conn()
            .await
            .query(format!(
                "SELECT slot_id, item_id, quantity, from_name, note FROM {p}character_parcels ORDER BY slot_id"
            ))
            .await
            .unwrap();
        assert_eq!(
            rows,
            vec![
                (1, 1001, 1, "Oe Sender".to_string(), "oe note".to_string()),
                (2, 1002, 3, String::new(), String::new()),
            ]
        );
    });
}
