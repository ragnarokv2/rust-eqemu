//! Hand-written extensions (`common/repositories/<table>_repository.h`).
//! Each is an `impl Repo<Table>` block, so it honours `with_table`.
//!
//! Where the C++ pastes a value into SQL without `Strings::Escape` (account UpdatePassword,
//! rule_sets CreateNewRuleSet, rule_values DeleteOrphanedRules/InjectRules/UpdateRuleNote) the
//! Rust escapes it: same text for ordinary values, no injection.

pub mod aa;
pub mod account;
pub mod account_features;
pub mod bazaar;
pub mod character_corpses;
pub mod character_data;
pub mod character_items;
pub mod content;
pub mod dynamic_zones;
pub mod factions_pets;
pub mod groups_raids;
pub mod guild;
pub mod instances;
pub mod login;
pub mod loot_merchants;
pub mod mercs_bots;
pub mod rules;
pub mod spells_buffs;
pub mod tasks;
pub mod zone_content;
pub mod zone_spawns;

/// `Strings::IsNumber`: digits, where any `-` passes when the string starts with one.
fn is_number(s: &str) -> bool {
    let neg = s.starts_with('-');
    s.chars().all(|c| c.is_ascii_digit() || (neg && c == '-'))
}

/// `Strings::ToInt` (IsNumber, then std::stoi; 0 on failure). 32-bit long, as on Windows.
pub fn to_int(s: &str) -> i32 {
    let b = s.as_bytes();
    let digits = b
        .iter()
        .skip(usize::from(s.starts_with('-')))
        .take_while(|c| c.is_ascii_digit())
        .count();
    if !is_number(s) || digits == 0 {
        return 0;
    }
    let v = crate::cparse::strtoll(b);
    i32::try_from(v).unwrap_or(0)
}

/// `Strings::ToUnsignedInt` (IsNumber, then std::stoul; 0 on failure).
pub fn to_uint(s: &str) -> u32 {
    let b = s.as_bytes();
    let digits = b
        .iter()
        .skip(usize::from(s.starts_with('-')))
        .take_while(|c| c.is_ascii_digit())
        .count();
    if !is_number(s) || digits == 0 {
        return 0;
    }
    let mag = crate::cparse::strtoull(b.strip_prefix(b"-").unwrap_or(b));
    match u32::try_from(mag) {
        Ok(m) if s.starts_with('-') => m.wrapping_neg(),
        Ok(m) => m,
        Err(_) => 0,
    }
}

/// First cell of a text row as a String ("" for NULL).
fn cell(r: &mysql_async::Row, i: usize) -> String {
    crate::Cells(r).string(i, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_to_int() {
        assert_eq!(to_int("42"), 42);
        assert_eq!(to_int("-7"), -7);
        assert_eq!(to_int("4x"), 0);
        assert_eq!(to_int(""), 0);
        assert_eq!(to_int("99999999999"), 0);
        assert_eq!(to_uint("4294967295"), u32::MAX);
        assert_eq!(to_uint("4294967296"), 0);
        assert_eq!(to_uint("-1"), u32::MAX);
    }
}
