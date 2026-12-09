//! The data bucket reads of `eq` against `DataBucket::GetDataExpires` / `GetDataRemaining` / `DeleteData`
//! (common/data_bucket.cpp): a bucket set with "10m" expires about 600 s from now, one with no expiry has the
//! expiry "0" and (a quirk of the C++) a remaining time of `0 - now`, a missing key answers "" and "0", and
//! `eq.delete_data` answers whether a row went. `eq.clock()` is the epoch in seconds with a fraction
//! (`lua_clock`). Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;

#[test]
fn data_bucket_expiry_remaining_and_delete() {
    run_with(vec![], |st| async move {
        let cases: Vec<(String, String)> = [
            ("(function() local c = eq.clock() return c > 1.7e9 and c < 4e9 end)()", "true"),
            ("(function() eq.set_data(\"oetimed\", \"v\", \"10m\") return eq.get_data(\"oetimed\") end)()", "v"),
            ("(function() local x = tonumber(eq.get_data_expires(\"oetimed\")) local c = eq.clock() return x >= c + 595 and x <= c + 605 end)()", "true"),
            ("(function() local r = tonumber(eq.get_data_remaining(\"oetimed\")) return r >= 595 and r <= 600 end)()", "true"),
            ("(function() eq.set_data(\"oeplain\", \"w\") return eq.get_data_expires(\"oeplain\") end)()", "0"),
            ("tonumber(eq.get_data_remaining(\"oeplain\")) < -1.7e9", "true"),
            ("eq.get_data_expires(\"oemissing\")", ""),
            ("eq.get_data_remaining(\"oemissing\")", "0"),
            ("eq.delete_data(\"oetimed\")", "true"),
            ("eq.delete_data(\"oetimed\")", "false"),
            ("eq.get_data(\"oetimed\")", ""),
            ("eq.get_data_expires(\"oetimed\")", ""),
            ("eq.delete_data(\"oeplain\")", "true"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_cases(&st, "Bucketone", "", &cases).await;
    });
}
