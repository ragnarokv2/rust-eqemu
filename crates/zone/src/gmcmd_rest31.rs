//! #set zone (SetZoneData, zone/gm_commands/set/set_zone.cpp, upstream 1d9cb5c): clipping, color, header,
//! locked, safe_coordinates, sky and underworld. The zone's `NewZone_Struct` changes and goes to every client
//! (without the character name, as upstream copies `zone->newzone_data`). Kept from C++: `header` sends the
//! old struct before it reloads the config. Not ported: `ZoneStore::LoadZones` (the store is not reloaded).

use eq_rof2::ops::OP_NewZone;

use crate::Server;
use crate::gmcmd::{Sep, to_bool, to_float, to_int};

const USAGE: [&str; 7] = [
    "Usage: #set zone clipping [Minimum Clip] [Maximum Clip] [Fog Minimum Clip] [Fog Maximum Clip] [Permanent (0 = False, 1 = True)] (Permanent is optional)",
    "Usage: #set zone color [Red] [Green] [Blue] [Permanent (0 = False, 1 = True)] (Permanent is optional)",
    "Usage: #set zone header [Zone ID|Zone Short Name] [Version]",
    "Usage: #set zone locked [on|off] [Zone ID|Zone Short Name]",
    "Usage: #set zone safe_coordinates [X] [Y] [Z] [Heading] [Permanent (0 = False, 1 = True)] (Permanent is optional)",
    "Usage: #set zone sky [Sky Type] [Permanent (0 = False, 1 = True)] (Permanent is optional)",
    "Usage: #set zone underworld [Z] [Permanent (0 = False, 1 = True)] (Permanent is optional)",
];

fn yes(b: bool) -> &'static str {
    if b { "Yes" } else { "No" }
}

impl Server {
    pub(crate) async fn run_sub_rest31(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetZoneData" => self.set_zone_cmd(id, sep).await,
            _ => return false,
        }
        true
    }

    /// OP_NewZone with `zone->newzone_data` to every client
    fn send_newzone_data(&mut self) {
        if let Some(z) = self.zone.as_ref() {
            let p = crate::pod::to_vec(&z.newzone_data);
            self.entity.queue_clients(None, false, OP_NewZone, &p);
        }
    }

    /// `UPDATE zone SET <set> WHERE zoneidnumber = .. AND version = ..`
    async fn update_zone_row(&mut self, id: u16, set: &str) -> bool {
        let Some((zid, ver)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_version)) else {
            return false;
        };
        let sql = format!(
            "UPDATE {} SET {set} WHERE zoneidnumber = {zid} AND version = {ver}",
            self.db.t("zone")
        );
        self.gm_write(id, &sql).await
    }

    async fn set_zone_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let sub = sep.a(2).to_lowercase();
        let Some(desc) = self.zone.as_ref().map(|z| z.description()) else {
            return;
        };
        let f = |i: usize| to_float(&sep.a(i));
        match sub.as_str() {
            "clipping" => {
                let (min, max, fog_min, fog_max) = (f(3), f(4), f(5), f(6));
                let permanent = to_bool(&sep.a(7));
                if min < 0.0 || max < 0.0 {
                    self.gm_msg(
                        id,
                        "Minimum Clip and Maximum Clip must be greater than or equal 0.0.",
                    );
                    return;
                }
                if min > max {
                    self.gm_msg(
                        id,
                        "Minimum Clip must be less than or equal to Maximum Clip!",
                    );
                    return;
                }
                if let Some(z) = self.zone.as_mut() {
                    z.newzone_data.minclip = min;
                    z.newzone_data.maxclip = max;
                    if fog_min != 0.0 {
                        z.newzone_data.fog_minclip = [fog_min; 4];
                    }
                    if fog_max != 0.0 {
                        z.newzone_data.fog_maxclip = [fog_max; 4];
                    }
                }
                if permanent {
                    if !self
                        .update_zone_row(id, &format!("minclip = {min:.2}, maxclip = {max:.2}"))
                        .await
                    {
                        return;
                    }
                    if fog_min != 0.0 {
                        if !self
                            .update_zone_row(id, &format!("fog_minclip = {fog_min:.2}"))
                            .await
                        {
                            return;
                        }
                    }
                    if fog_max != 0.0 {
                        if !self
                            .update_zone_row(id, &format!("fog_maxclip = {fog_max:.2}"))
                            .await
                        {
                            return;
                        }
                    }
                }
                self.send_newzone_data();
                self.gm_msg(
                    id,
                    &format!(
                        "Clipping Changed | Zone: {desc} Permanent: {}",
                        yes(permanent)
                    ),
                );
                self.gm_msg(
                    id,
                    &format!("Clipping Changed | Minimum Clip: {min:.2} Maximum Clip: {max:.2}"),
                );
                if fog_min != 0.0 || fog_max != 0.0 {
                    self.gm_msg(
                        id,
                        &format!(
                            "Clipping Changed | Fog Minimum Clip: {fog_min:.2} Fog Maximum Clip: {fog_max:.2}"
                        ),
                    );
                }
            }
            "color" => {
                if !(3..=5).all(|i| sep.is_number(i)) {
                    self.gm_msg(
                        id,
                        "Usage: #set zone color [Red] [Green] [Blue] [Permanent (0 = False, 1 = True)]",
                    );
                    return;
                }
                // the C++ narrows to uint8 first
                let c = |i: usize| to_int(&sep.a(i)) as u8;
                let (r, g, b) = (c(3), c(4), c(5));
                let permanent = to_bool(&sep.a(6));
                if permanent {
                    if !self
                        .update_zone_row(
                            id,
                            &format!("fog_red = {r}, fog_green = {g}, fog_blue = {b}"),
                        )
                        .await
                    {
                        return;
                    }
                }
                if let Some(z) = self.zone.as_mut() {
                    z.newzone_data.fog_red = [r; 4];
                    z.newzone_data.fog_green = [g; 4];
                    z.newzone_data.fog_blue = [b; 4];
                }
                self.send_newzone_data();
                self.gm_msg(
                    id,
                    &format!(
                        "Fog Color Changed | Zone: {desc} Red: {r} Green: {g} Blue: {b} Permanent: {}",
                        yes(permanent)
                    ),
                );
            }
            "header" => {
                let zone_id = if sep.is_number(3) {
                    to_int(&sep.a(3)) as u32
                } else {
                    self.store.zone_id(&sep.a(3))
                };
                if zone_id == 0 {
                    self.gm_msg(id, &format!("Zone ID {zone_id} could not be found."));
                    return;
                }
                let short = self
                    .store
                    .zone_name(zone_id)
                    .unwrap_or("unknown")
                    .to_string();
                let long = self
                    .store
                    .zone_long_name(zone_id)
                    .unwrap_or("unknown")
                    .to_string();
                let version = if sep.is_number(4) {
                    to_int(&sep.a(4)) as u16
                } else {
                    0
                };
                // upstream sends the struct before the reload
                self.send_newzone_data();
                let ok = match self.zone.take() {
                    Some(mut z) => {
                        let ok = z.load_zone_cfg(&self.store, &self.rules, &short, version);
                        self.zone = Some(z);
                        ok
                    }
                    None => false,
                };
                let ver = if version != 0 {
                    format!(" Version: {version}")
                } else {
                    String::new()
                };
                self.gm_msg(
                    id,
                    &format!(
                        "Zone Header Load {} | Zone: {long} ({short}){ver}",
                        if ok { "Succeeded" } else { "Failed" }
                    ),
                );
            }
            "locked" => {
                if sep.argnum < 4 {
                    self.gm_msg(id, USAGE[3]);
                    return;
                }
                let lock = to_bool(&sep.a(3));
                let zone_id = if sep.is_number(4) {
                    to_int(&sep.a(4)) as u32
                } else {
                    self.store.zone_id(&sep.a(4))
                };
                let unknown = self
                    .store
                    .zone_name(zone_id)
                    .is_none_or(|n| n.eq_ignore_ascii_case("unknown"));
                if zone_id == 0 || unknown {
                    self.gm_msg(id, USAGE[3]);
                    return;
                }
                // ServerLockZone_Struct: op, adminname[64], zoneID
                let mut p = vec![0u8; 67];
                p[0] = if lock { 1 } else { 2 };
                let name = self.name_of(id);
                let n = name.len().min(63);
                p[1..1 + n].copy_from_slice(&name.as_bytes()[..n]);
                p[65..67].copy_from_slice(&(zone_id as u16).to_le_bytes());
                self.world.send(0x002B, &p);
            }
            "safe_coordinates" => {
                if !(3..=5).all(|i| sep.is_number(i)) {
                    self.gm_msg(
                        id,
                        "Usage: #set zone safe_coordinates [X] [Y] [Z] [Heading] [Permanent (0 = False, 1 = True)]",
                    );
                    self.gm_msg(
                        id,
                        "Not sending Heading defaults to current Heading and the change is temporary.",
                    );
                    return;
                }
                let (x, y, z) = (f(3), f(4), f(5));
                // the C++ tests arg[6] (always set): a missing heading reads as 0
                let heading = f(6);
                let permanent = to_bool(&sep.a(7));
                if permanent {
                    if !self.update_zone_row(id, &format!(
                        "safe_x = {x:.2}, safe_y = {y:.2}, safe_z = {z:.2}, safe_heading = {heading:.2}"
                    )).await {
                        return;
                    }
                }
                if let Some(zn) = self.zone.as_mut() {
                    zn.newzone_data.safe_x = x;
                    zn.newzone_data.safe_y = y;
                    zn.newzone_data.safe_z = z;
                    zn.newzone_data.safe_heading = heading;
                }
                self.send_newzone_data();
                self.gm_msg(
                    id,
                    &format!(
                        "Safe Coordinates Changed | Zone: {desc} XYZ: {x:.2}, {y:.2}, {z:.2} Heading: {heading:.2} Permanent: {} ",
                        yes(permanent)
                    ),
                );
            }
            "sky" => {
                if !sep.is_number(3) {
                    self.gm_msg(
                        id,
                        "Usage: #set zone sky [Sky Type] [Permanent (0 = False, 1 = True)]",
                    );
                    return;
                }
                let sky = to_int(&sep.a(3)) as u8;
                let permanent = to_bool(&sep.a(4));
                if permanent {
                    if !self.update_zone_row(id, &format!("sky = {sky}")).await {
                        return;
                    }
                }
                if let Some(z) = self.zone.as_mut() {
                    z.newzone_data.sky = sky;
                }
                self.send_newzone_data();
                self.gm_msg(
                    id,
                    &format!(
                        "Sky Changed | Zone: {desc} Sky Type: {sky} Permanent: {}",
                        yes(permanent)
                    ),
                );
            }
            "underworld" => {
                if !sep.is_number(3) {
                    self.gm_msg(
                        id,
                        "Usage: #set zone underworld [Z] [Permanent (0 = False, 1 = True)]",
                    );
                    return;
                }
                let z = f(3);
                let permanent = to_bool(&sep.a(4));
                if permanent {
                    if !self
                        .update_zone_row(id, &format!("underworld = {z:.2}"))
                        .await
                    {
                        return;
                    }
                }
                if let Some(zn) = self.zone.as_mut() {
                    zn.newzone_data.underworld = z;
                }
                self.send_newzone_data();
                self.gm_msg(
                    id,
                    &format!(
                        "Underworld Z Changed | Zone: {desc} Z: {z:.2} Permanent: {}",
                        yes(permanent)
                    ),
                );
            }
            _ => {
                for m in USAGE {
                    self.gm_msg(id, m);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn set_zone_changes_the_newzone_data_and_validates() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#set zone").await.len(), 7);
        assert_eq!(run(&mut s, a, "#set zone nonsense 1").await.len(), 7);
        assert_eq!(
            run(&mut s, a, "#set zone clipping 500 100").await,
            ["Minimum Clip must be less than or equal to Maximum Clip!"]
        );
        let said = run(&mut s, a, "#set zone sky 7").await;
        assert!(said[0].ends_with("Sky Type: 7 Permanent: No"), "{said:?}");
        assert_eq!({ s.zone.as_ref().unwrap().newzone_data.sky }, 7);
        run(&mut s, a, "#set zone color 1 2 3").await;
        assert_eq!({ s.zone.as_ref().unwrap().newzone_data.fog_green }, [2; 4]);
        run(&mut s, a, "#set zone clipping 10 200 5 50").await;
        let n = &s.zone.as_ref().unwrap().newzone_data;
        assert_eq!(
            (n.minclip, n.maxclip, n.fog_minclip, n.fog_maxclip),
            (10.0, 200.0, [5.0; 4], [50.0; 4])
        );
        run(&mut s, a, "#set zone underworld -250.5").await;
        assert_eq!({ s.zone.as_ref().unwrap().newzone_data.underworld }, -250.5);
        let said = run(&mut s, a, "#set zone safe_coordinates 1 2 3 4").await;
        assert!(
            said[0].contains("XYZ: 1.00, 2.00, 3.00 Heading: 4.00 Permanent: No"),
            "{said:?}"
        );
        assert_eq!(
            run(&mut s, a, "#set zone locked on").await,
            ["Usage: #set zone locked [on|off] [Zone ID|Zone Short Name]"]
        );
    }
}
