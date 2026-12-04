//! The bandolier and potion belt reads of `Lua_Client` (`GetBandolierName`, `GetBandolierItemName`,
//! `GetBandolierItemIcon`, `GetPotionBeltItemName`, `GetPotionBeltItemIcon`) over the player profile.
//!
//! Fixed vs C++: `Client::GetPotionBeltItemName` returns `0` as a std::string (a null pointer, a crash)
//! for a slot outside the belt; here it is an empty name.

use crate::Server;

/// A fixed `i8` name field as text: up to the first NUL
fn text(raw: &[i8]) -> String {
    let bytes: Vec<u8> = raw
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

impl Server {
    /// `QuestHost::mob_get_str` keys of a client's bandolier and belt names
    pub(crate) fn quest_client_str(&self, id: u16, key: &str, args: [f64; 2]) -> Option<String> {
        let c = self.entity.clients.get(&id)?;
        let band = usize::try_from(args[0] as i64).ok().filter(|&b| b <= 3);
        let item = usize::try_from(args[1] as i64).ok().filter(|&i| i <= 3);
        Some(match key {
            "GetBandolierName" => {
                band.map_or_else(String::new, |b| text(&{ c.pp.bandoliers }[b].Name))
            }
            "GetBandolierItemName" => match (band, item) {
                (Some(b), Some(i)) => text(&{ c.pp.bandoliers }[b].Items[i].Name),
                _ => String::new(),
            },
            "GetPotionBeltItemName" => usize::try_from(args[0] as i64)
                .ok()
                .filter(|&s| s < 5)
                .map_or_else(String::new, |s| text(&{ c.pp.potionbelt }.Items[s].Name)),
            _ => return None,
        })
    }

    /// `QuestHost::mob_get` keys of a client's bandolier and belt icons
    pub(crate) fn quest_client_num(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let c = self.entity.clients.get(&id)?;
        let band = usize::try_from(args[0] as i64).ok().filter(|&b| b <= 3);
        let item = usize::try_from(args[1] as i64).ok().filter(|&i| i <= 3);
        Some(match key {
            "GetBandolierItemIcon" => match (band, item) {
                (Some(b), Some(i)) => f64::from({ c.pp.bandoliers }[b].Items[i].Icon),
                _ => 0.0,
            },
            "GetPotionBeltItemIcon" => usize::try_from(args[0] as i64)
                .ok()
                .filter(|&s| s < 5)
                .map_or(0.0, |s| f64::from({ c.pp.potionbelt }.Items[s].Icon)),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_icons_read_the_profile_and_stop_at_the_ranges() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let mut pp = c.pp;
        for (d, b) in pp.bandoliers[2].Name.iter_mut().zip(b"Melee set") {
            *d = *b as i8;
        }
        for (d, b) in pp.bandoliers[2].Items[1]
            .Name
            .iter_mut()
            .zip(b"Rusty Sword")
        {
            *d = *b as i8;
        }
        pp.bandoliers[2].Items[1].Icon = 77;
        for (d, b) in pp.potionbelt.Items[4]
            .Name
            .iter_mut()
            .zip(b"Healing Draught")
        {
            *d = *b as i8;
        }
        pp.potionbelt.Items[4].Icon = 88;
        c.pp = pp;
        let id = s.entity.add_client(c);
        let st = |k: &str, a: f64, b: f64| s.quest_client_str(id, k, [a, b]);
        let nu = |k: &str, a: f64, b: f64| s.quest_client_num(id, k, [a, b]);
        assert_eq!(
            st("GetBandolierName", 2.0, 0.0).as_deref(),
            Some("Melee set")
        );
        assert_eq!(st("GetBandolierName", 4.0, 0.0).as_deref(), Some(""));
        assert_eq!(
            st("GetBandolierItemName", 2.0, 1.0).as_deref(),
            Some("Rusty Sword")
        );
        assert_eq!(st("GetBandolierItemName", 2.0, 4.0).as_deref(), Some(""));
        assert_eq!(nu("GetBandolierItemIcon", 2.0, 1.0), Some(77.0));
        assert_eq!(nu("GetBandolierItemIcon", 9.0, 1.0), Some(0.0));
        assert_eq!(
            st("GetPotionBeltItemName", 4.0, 0.0).as_deref(),
            Some("Healing Draught")
        );
        // past the belt: an empty name here, a crash upstream
        assert_eq!(st("GetPotionBeltItemName", 5.0, 0.0).as_deref(), Some(""));
        assert_eq!(nu("GetPotionBeltItemIcon", 4.0, 0.0), Some(88.0));
        assert_eq!(nu("GetPotionBeltItemIcon", 5.0, 0.0), Some(0.0));
        assert_eq!(st("Bogus", 0.0, 0.0), None);
    }
}
