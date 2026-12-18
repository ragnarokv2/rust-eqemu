//! Readers for the RoF2 packets the servers send (the inverse of eq-rof2's encoders; eq-rof2 itself
//! only decodes client -> server). Every reader is bounds-checked: a short or odd packet is `None`,
//! never a panic. Layouts come from `common/patches/rof2.cpp` as ported in eq-rof2's `enc_big.rs`.

use eq_rof2::structs::rof2::CharacterSelectEntry_Struct;

/// Position values are EQ19 fixed point (value * 8), heading is EQ12 (0..4096).
pub fn eq19(v: i32) -> f32 {
    v as f32 / 8.0
}
pub fn eq12_to_heading(v: i32) -> f32 {
    v as f32 / 4.0
}

/// Sign-extended bit field of a little endian u32.
fn bits(w: u32, shift: u32, width: u32) -> i32 {
    ((w << (32 - shift - width)) as i32) >> (32 - width)
}

/// A bounds-checked cursor.
pub struct Cur<'a> {
    pub b: &'a [u8],
    pub at: usize,
}

impl<'a> Cur<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Cur { b, at: 0 }
    }
    pub fn skip(&mut self, n: usize) -> Option<()> {
        (self.at.checked_add(n)? <= self.b.len()).then(|| self.at += n)
    }
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    pub fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.u32()?))
    }
    /// A NUL terminated string (lossy UTF-8).
    pub fn cstr(&mut self) -> Option<String> {
        let rest = self.b.get(self.at..)?;
        let n = rest.iter().position(|&c| c == 0)?;
        self.at += n + 1;
        Some(String::from_utf8_lossy(&rest[..n]).into_owned())
    }
}

pub fn cstr_fixed(b: &[u8]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}

pub fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// One entry of OP_SendCharInfo.
#[derive(Clone, Debug, PartialEq)]
pub struct CharEntry {
    pub name: String,
    pub class: u8,
    pub race: u32,
    pub level: u8,
    pub zone: u32,
    pub gender: u8,
}

/// OP_SendCharInfo: u32 count, then per character the name and a CharacterSelectEntry_Struct
/// whose first byte is the name's terminator.
pub fn char_select(d: &[u8]) -> Option<Vec<CharEntry>> {
    let mut c = Cur::new(d);
    let n = c.u32()?;
    let sz = eq_rof2::pod::size::<CharacterSelectEntry_Struct>();
    let mut out = vec![];
    for _ in 0..n.min(20) {
        let rest = d.get(c.at..)?;
        let nl = rest.iter().position(|&x| x == 0)?;
        let name = String::from_utf8_lossy(&rest[..nl]).into_owned();
        let e: CharacterSelectEntry_Struct = eq_rof2::pod::read_at(d, c.at + nl).ok()?;
        c.skip(nl + sz)?;
        out.push(CharEntry {
            name,
            class: e.Class,
            race: e.Race,
            level: e.Level,
            zone: e.Zone as u32,
            gender: e.Gender,
        });
    }
    Some(out)
}

/// OP_ZoneServerInfo: ip[128], port u16.
pub fn zone_server_info(d: &[u8]) -> Option<(String, u16)> {
    let ip = cstr_fixed(d.get(..128)?);
    Some((ip, u16::from_le_bytes(d.get(128..130)?.try_into().ok()?)))
}

/// A spawn as the client sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpawnInfo {
    pub id: u32,
    pub name: String,
    pub last_name: String,
    pub level: u8,
    pub is_npc: bool,
    pub race: u32,
    pub class: u8,
    pub gender: u8,
    pub hp_pct: u8,
    pub body_type: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
}

/// One RoF2 OP_ZoneEntry spawn (`zone_spawns` in eq-rof2's enc_big.rs). The position sits just before
/// the optional title/suffix strings and a fixed 63 byte tail, so it is read from the end.
pub fn spawn(d: &[u8]) -> Option<SpawnInfo> {
    let mut c = Cur::new(d);
    let mut s = SpawnInfo {
        name: c.cstr()?,
        id: c.u32()?,
        level: c.u8()?,
        ..Default::default()
    };
    c.skip(4)?; // size
    s.is_npc = c.u8()? != 0;
    let bf = c.u32()?;
    s.gender = (bf & 3) as u8;
    let other = c.u8()?;
    c.skip(8)?;
    let destructible = other & 0xe0 == 0xe0;
    if destructible || other & 4 != 0 {
        c.cstr()?;
        c.cstr()?;
        c.cstr()?;
        c.skip(12 * 4 + 1 + 4)?;
    }
    if !destructible {
        c.skip(1)?;
        s.body_type = c.u32()?;
    } else {
        c.skip(1)?;
    }
    s.hp_pct = c.u8()?;
    c.skip(6 + 12 + 4)?; // haircolor..beard, drakkin x3, mount_color/0/0/helm
    c.skip(4 + 1 + 4 + 4)?; // size, face, walkspeed, runspeed
    s.race = c.u32()?;
    c.skip(1 + 4 + 4 + 4)?; // 0, deity, guild, guild rank
    s.class = c.u8()?;
    c.skip(4)?; // 0, standstate, light, flymode
    s.last_name = c.cstr()?;
    // position, read from the end
    let mut tail = 63usize;
    if !destructible {
        // the title and suffix strings (flags 16 / 32) sit between the position and the tail
        let mut end = d.len().checked_sub(tail)?;
        for flag in [32u8, 16] {
            if other & flag != 0 {
                let body = d.get(..end.checked_sub(1)?)?;
                let start = body.iter().rposition(|&x| x == 0).map_or(0, |p| p + 1);
                tail += end - start;
                end = start;
            }
        }
    }
    let pos_at = d.len().checked_sub(tail + 20)?;
    let p = d.get(pos_at..pos_at + 20)?;
    let w = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]);
    // Spawn_Struct_Position: [0] angle:12 y:19; [4] deltaZ:13 deltaX:13; [8] x:19 heading:12;
    // [12] deltaHeading:10 z:19; [16] animation:10 deltaY:13
    s.y = eq19(bits(w(0), 12, 19));
    s.x = eq19(bits(w(8), 0, 19));
    s.heading = eq12_to_heading(bits(w(8), 19, 12));
    s.z = eq19(bits(w(12), 10, 19));
    Some(s)
}

/// OP_ClientUpdate from the server (PlayerPositionUpdateServer_Struct, 24 bytes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosUpdate {
    pub id: u16,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
}

pub fn pos_update(d: &[u8]) -> Option<PosUpdate> {
    if d.len() < 24 {
        return None;
    }
    let w = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
    Some(PosUpdate {
        id: u16::from_le_bytes([d[0], d[1]]),
        y: eq19(bits(w(4), 12, 19)),
        x: eq19(bits(w(12), 0, 19)),
        heading: eq12_to_heading(bits(w(12), 19, 12)),
        z: eq19(bits(w(16), 10, 19)),
    })
}

/// OP_ClientUpdate from the client (PlayerPositionUpdateClient_Struct, 46 bytes): float coordinates.
pub fn client_update(
    seq: u16,
    id: u16,
    x: f32,
    y: f32,
    z: f32,
    heading: f32,
    vel: (f32, f32, f32),
) -> Vec<u8> {
    let mut b = vec![0u8; 46];
    b[0..2].copy_from_slice(&seq.to_le_bytes());
    b[2..4].copy_from_slice(&id.to_le_bytes());
    b[10..14].copy_from_slice(&vel.0.to_le_bytes()); // delta_x
    let h12 = ((heading * 4.0) as i64).rem_euclid(4096) as u32;
    b[14..18].copy_from_slice(&h12.to_le_bytes());
    b[18..22].copy_from_slice(&x.to_le_bytes());
    b[22..26].copy_from_slice(&vel.2.to_le_bytes()); // delta_z
    b[26..30].copy_from_slice(&z.to_le_bytes());
    b[30..34].copy_from_slice(&y.to_le_bytes());
    b[38..42].copy_from_slice(&vel.1.to_le_bytes()); // delta_y
    b
}

/// The player's own data from OP_PlayerProfile (RoF2's variable layout; only the parts that matter).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub gender: u8,
    pub race: u32,
    pub class: u8,
    pub level: u8,
    pub name: String,
    pub zone_id: u16,
    pub instance: u16,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
}

/// `name` is the character being played: the profile writes `u32 64` then the name, which anchors
/// the variable-length part.
pub fn player_profile(d: &[u8], name: &str) -> Option<Profile> {
    let mut p = Profile {
        gender: *d.get(16)?,
        race: u32_at(d, 17)?,
        class: *d.get(21)?,
        level: *d.get(22)?,
        name: name.to_string(),
        ..Default::default()
    };
    let mut anchor = 64u32.to_le_bytes().to_vec();
    anchor.extend(name.as_bytes());
    anchor.push(0);
    let at = d.windows(anchor.len()).rposition(|w| w == anchor)?;
    // name[64], u32 32 + last_name[32], 6 u32, u32 language count, languages
    let mut c = Cur::new(d);
    c.at = at + 4 + 64 + 4 + 32 + 6 * 4;
    let langs = c.u32()? as usize;
    c.skip(langs)?;
    p.zone_id = c.u16()?;
    p.instance = c.u16()?;
    p.y = c.f32()?;
    p.x = c.f32()?;
    p.z = c.f32()?;
    p.heading = c.f32()?;
    Some(p)
}

/// OP_ChannelMessage (server -> client): sender, target, 4 bytes, language, channel, 5 bytes, skill, text.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub sender: String,
    pub target: String,
    pub language: u32,
    pub channel: u32,
    pub text: String,
}

/// OP_SpecialMesg (Client::Message): speak mode, journal mode, language, type, target, sender,
/// location, text. Returns (chat color type, text).
pub fn special_mesg(d: &[u8]) -> Option<(u32, String)> {
    let mut c = Cur::new(d);
    c.skip(3)?;
    let typ = c.u32()?;
    c.skip(4)?;
    c.cstr()?;
    c.skip(12)?;
    Some((typ, c.cstr()?))
}

/// OP_OnLevelMessage as RoF2 has it on the wire (its OnLevelMessage_Struct): a count (128) and the
/// title, a count (4096) and the text. Returns the title and the text of the popup window, each up to
/// its first NUL.
pub fn popup_window(d: &[u8]) -> Option<(String, String)> {
    let field = |b: &[u8]| {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    };
    Some((field(d.get(4..132)?), field(d.get(136..4232)?)))
}

/// One window of OP_TaskSelectWindow (RoF2): the task type (2 quests), the giver's entity id and the offered
/// tasks (id, title).
#[derive(Clone, Debug, PartialEq)]
pub struct TaskOffer {
    pub kind: u32,
    pub giver: u32,
    pub tasks: Vec<(u32, String)>,
}

/// OP_TaskSelectWindow as `TaskManager::SendTaskSelector` writes it for RoF2: the number of tasks, the type, the
/// giver, and per task its id, a float, the duration and its code, the title and the description, a byte, and the
/// elements of the first step (an index and, for each, the activity type, a zero, the target name, the item list
/// (length and text), the goal count, the skill list and the spell list (length and text), the zones, the description
/// override and the zones again).
pub fn task_select_window(d: &[u8]) -> Option<TaskOffer> {
    let mut c = Cur::new(d);
    let (count, kind, giver) = (c.u32()?, c.u32()?, c.u32()?);
    let mut tasks = vec![];
    for _ in 0..count {
        let id = c.u32()?;
        c.skip(4 + 4 + 4)?; // reward multiplier, duration, duration code
        let title = c.cstr()?;
        c.cstr()?; // description
        c.skip(1)?; // reward preview
        let elements = c.u32()?;
        for _ in 0..elements {
            c.skip(4 + 4 + 4)?; // index, activity type, zero
            c.cstr()?; // target name
            let n = c.u32()? as usize;
            c.skip(n)?; // item list
            c.skip(4)?; // goal count
            let n = c.u32()? as usize;
            c.skip(n)?; // skill list
            let n = c.u32()? as usize;
            c.skip(n)?; // spell list
            c.cstr()?; // zones
            c.cstr()?; // description override
            c.cstr()?; // zones
        }
        tasks.push((id, title));
    }
    Some(TaskOffer { kind, giver, tasks })
}

#[cfg(test)]
mod task_select_tests {
    /// A window of two tasks, the first with one element, the second with none.
    #[test]
    fn a_task_select_window_is_read_past_its_elements() {
        let mut d = vec![];
        for v in [2u32, 2, 77] {
            d.extend(v.to_le_bytes());
        }
        // task 9501, one element
        d.extend(9501u32.to_le_bytes());
        d.extend(1.0f32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(b"First\0A description\0");
        d.push(0);
        d.extend(1u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(4u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(b"target\0");
        d.extend(2u32.to_le_bytes());
        d.extend(b"12");
        d.extend(1u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(1u32.to_le_bytes());
        d.extend(b"0");
        d.extend(b"\0\0\0");
        // task 9502, no element
        d.extend(9502u32.to_le_bytes());
        d.extend(1.0f32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(b"Second\0\0");
        d.push(0);
        d.extend(0u32.to_le_bytes());
        let o = super::task_select_window(&d).unwrap();
        assert_eq!(
            (o.kind, o.giver, o.tasks),
            (
                2,
                77,
                vec![(9501, "First".to_string()), (9502, "Second".to_string())]
            )
        );
        assert_eq!(super::task_select_window(&d[..40]), None);
    }
}

#[cfg(test)]
mod popup_tests {
    /// The layout the zone's RoF2 encoder writes: Title_Count, Title[128], Text_Count, Text[4096].
    #[test]
    fn a_popup_window_is_read_past_its_two_counts() {
        let mut d = vec![0u8; 4300];
        d[0..4].copy_from_slice(&128u32.to_le_bytes());
        d[4..9].copy_from_slice(b"Gmbot");
        d[132..136].copy_from_slice(&4096u32.to_le_bytes());
        d[136..144].copy_from_slice(b"Level: 8");
        assert_eq!(
            super::popup_window(&d),
            Some(("Gmbot".to_string(), "Level: 8".to_string()))
        );
        assert_eq!(super::popup_window(&d[..200]), None);
    }
}

/// OP_XTargetResponse: max slots, count, then count x (slot u32, state u8, id u32, name). Returns the
/// slots in the packet as (slot, spawn id, name).
/// (slot, spawn id, name) of one extended target slot
pub type XSlot = (u32, u32, String);

pub fn xtarget_response(d: &[u8]) -> Option<(u32, Vec<XSlot>)> {
    let mut c = Cur::new(d);
    let max = c.u32()?;
    let count = c.u32()?;
    let mut v = vec![];
    for _ in 0..count {
        let slot = c.u32()?;
        c.u8()?;
        let id = c.u32()?;
        let name = c.cstr()?;
        v.push((slot, id, name));
    }
    Some((max, v))
}

/// The DelegateAbility_Struct the client sends (OP_DelegateAbility, OP_RaidDelegateAbility).
pub fn delegate_ability(ability: u32, name: &str) -> Vec<u8> {
    let mut b = vec![0u8; 92];
    b[..4].copy_from_slice(&ability.to_le_bytes());
    let n = name.as_bytes();
    b[28..28 + n.len().min(63)].copy_from_slice(&n[..n.len().min(63)]);
    b
}

/// A DelegateAbility_Struct from the server: (ability, member number, action, entity id, name).
pub fn delegate_ability_in(d: &[u8]) -> Option<(u32, u32, u32, u32, String)> {
    let mut c = Cur::new(d);
    let ability = c.u32()?;
    let member = c.u32()?;
    let action = c.u32()?;
    c.skip(8)?;
    let entity = c.u32()?;
    c.skip(4)?;
    Some((ability, member, action, entity, cstr_fixed(d.get(28..)?)))
}

/// A MarkNPC_Struct from the server (OP_MarkNPC, OP_MarkRaidNPC, OP_SetGroupTarget): target id,
/// number, name.
pub fn mark_npc_in(d: &[u8]) -> Option<(u32, u32, String)> {
    let mut c = Cur::new(d);
    let target = c.u32()?;
    let number = c.u32()?;
    Some((target, number, cstr_fixed(d.get(8..).unwrap_or_default())))
}

/// The GroupRole_Struct the client sends (OP_GroupRoles): name, role number, toggle.
pub fn group_role(name: &str, role: u32, toggle: u8) -> Vec<u8> {
    let mut b = vec![0u8; 148];
    let n = name.as_bytes();
    b[..n.len().min(63)].copy_from_slice(&n[..n.len().min(63)]);
    b[140..144].copy_from_slice(&role.to_le_bytes());
    b[144] = toggle;
    b
}

/// A GroupRole_Struct from the server: (name, leader, role number, toggle).
pub fn group_role_in(d: &[u8]) -> Option<(String, String, u32, u8)> {
    if d.len() < 145 {
        return None;
    }
    Some((
        cstr_fixed(&d[..64]),
        cstr_fixed(&d[64..128]),
        u32::from_le_bytes(d[140..144].try_into().ok()?),
        d[144],
    ))
}

/// The DoGroupLeadershipAbility_Struct the client sends (ability, parameter).
pub fn do_group_leadership_ability(ability: u32, parameter: u32) -> Vec<u8> {
    let mut b = ability.to_le_bytes().to_vec();
    b.extend(parameter.to_le_bytes());
    b
}

/// OP_XTargetRequest: one slot, its type and a name.
pub fn xtarget_request(slot: u32, ty: u32, name: &str) -> Vec<u8> {
    let mut b = 1u32.to_le_bytes().to_vec();
    b.extend(slot.to_le_bytes());
    b.extend(ty.to_le_bytes());
    b.extend(name.as_bytes());
    b.push(0);
    b
}

pub fn channel_message(d: &[u8]) -> Option<Chat> {
    let mut c = Cur::new(d);
    let sender = c.cstr()?;
    let target = c.cstr()?;
    c.skip(4)?;
    let language = c.u32()?;
    let channel = c.u32()?;
    c.skip(5 + 4)?;
    let text = c
        .cstr()
        .unwrap_or_else(|| String::from_utf8_lossy(d.get(c.at..).unwrap_or_default()).into_owned());
    Some(Chat {
        sender,
        target,
        language,
        channel,
        text,
    })
}

/// The packet the bot sends for /say, /shout, /ooc, /tell (the layout itest_client's `say` uses).
pub fn channel_message_out(channel: u32, target: &str, text: &str) -> Vec<u8> {
    let mut b = b"\0".to_vec();
    b.extend_from_slice(target.as_bytes());
    b.push(0);
    b.extend([0u8; 4]);
    b.extend(0u32.to_le_bytes());
    b.extend(channel.to_le_bytes());
    b.extend([0u8; 5]);
    b.extend(100u32.to_le_bytes());
    b.extend_from_slice(text.as_bytes());
    b.push(0);
    b
}

/// RoF2 SpawnHPUpdate_Struct: spawn_id i16, cur_hp u32, max_hp i32.
pub fn hp_update(d: &[u8]) -> Option<(u16, u32, i32)> {
    Some((
        u16::from_le_bytes(d.get(0..2)?.try_into().ok()?),
        u32_at(d, 2)?,
        u32_at(d, 6)? as i32,
    ))
}

/// OP_MobHealth: spawn_id u16, hp percent u8.
pub fn mob_health(d: &[u8]) -> Option<(u16, u8)> {
    Some((
        u16::from_le_bytes(d.get(0..2)?.try_into().ok()?),
        *d.get(2)?,
    ))
}

/// OP_NewZone: (short name, long name) from the RoF2 NewZone_Struct (char_name[64], short[128], long[128]).
pub fn new_zone(d: &[u8]) -> Option<(String, String)> {
    Some((cstr_fixed(d.get(64..192)?), cstr_fixed(d.get(192..320)?)))
}

/// OP_SendZonepoints: u32 count, then RoF2 ZonePoint_Entry (32 bytes): iterator, y, x, z, heading, zone, instance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZonePoint {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub zone_id: u16,
    pub instance: u16,
}

pub fn zone_points(d: &[u8]) -> Option<Vec<ZonePoint>> {
    let mut c = Cur::new(d);
    let n = c.u32()?;
    let mut v = vec![];
    for _ in 0..n.min(1000) {
        let id = c.u32()?;
        let (y, x, z) = (c.f32()?, c.f32()?, c.f32()?);
        c.skip(4)?;
        let (zone_id, instance) = (c.u16()?, c.u16()?);
        c.skip(8)?;
        v.push(ZonePoint {
            id,
            x,
            y,
            z,
            zone_id,
            instance,
        });
    }
    Some(v)
}

/// OP_ZoneChange (RoF2, 100 bytes): char_name[64], zone u16, instance u16, 2 unknown u32, y, x, z,
/// reason u32, success i32, unknown u32.
pub fn zone_change(name: &str, zone_id: u16, instance: u16, y: f32, x: f32, z: f32) -> Vec<u8> {
    let mut b = vec![0u8; 100];
    let n = name.len().min(63);
    b[..n].copy_from_slice(&name.as_bytes()[..n]);
    b[64..66].copy_from_slice(&zone_id.to_le_bytes());
    b[66..68].copy_from_slice(&instance.to_le_bytes());
    b[76..80].copy_from_slice(&y.to_le_bytes());
    b[80..84].copy_from_slice(&x.to_le_bytes());
    b[84..88].copy_from_slice(&z.to_le_bytes());
    b
}

/// (zone, instance, success) of a server OP_ZoneChange.
pub fn zone_change_reply(d: &[u8]) -> Option<(u16, u16, i32)> {
    Some((
        u16::from_le_bytes(d.get(64..66)?.try_into().ok()?),
        u16::from_le_bytes(d.get(66..68)?.try_into().ok()?),
        u32_at(d, 92)? as i32,
    ))
}

/// OP_RequestClientZoneChange (RoF2, 176 bytes): zone u16, instance u16, an unknown u32 (0xffffffff), y, x, z, heading,
/// type u32. Returns (zone, instance, y, x, z).
pub fn request_zone_change(d: &[u8]) -> Option<(u16, u16, f32, f32, f32)> {
    let mut c = Cur::new(d);
    let (z, i) = (c.u16()?, c.u16()?);
    c.u32()?;
    Some((z, i, c.f32()?, c.f32()?, c.f32()?))
}

/// OP_CharInventory: the item count (u32) and the first item's slot (type, slot) from its
/// ItemSerializationHeader. Item bodies are not decoded.
pub fn inventory_summary(d: &[u8]) -> Option<(u32, Option<(u8, u16)>)> {
    let n = u32_at(d, 0)?;
    let first = d
        .get(4 + 25..4 + 28)
        .map(|h| (h[0], u16::from_le_bytes([h[1], h[2]])));
    Some((n, first))
}

/// Where an item is and what it is: the part of an item serialization (`ItemSerializationHeader`, then the
/// strings and the body) a bot's inventory model needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemRef {
    /// RoF2 inventory type: 0 possessions, 1 bank, 2 shared bank, 3 trade, ...
    pub slot_type: u8,
    pub slot: u16,
    /// the slot inside the bag (0xffff: not in a bag)
    pub sub: u16,
    pub item_id: u32,
    pub stack: u32,
}

/// The items serialized in an OP_CharInventory (after its count) or an OP_ItemPacket (after its type): each one
/// starts with its serial number as 16 digits and a NUL, so the items (and the contents of their bags) are found by
/// scanning for that. An evolving item is skipped (its body has an extra block).
pub fn item_refs(d: &[u8]) -> Vec<ItemRef> {
    const HEADER: usize = 77;
    const HEADER_FINISH: usize = 26;
    let cstr_end = |from: usize| {
        d.get(from..)
            .and_then(|r| r.iter().position(|&b| b == 0))
            .map(|n| from + n + 1)
    };
    let mut out = vec![];
    let mut i = 0;
    while i + HEADER <= d.len() {
        let digits = d[i..i + 16].iter().all(u8::is_ascii_digit);
        if !(digits && d[i + 16] == 0) {
            i += 1;
            continue;
        }
        let stack = u32::from_le_bytes([d[i + 17], d[i + 18], d[i + 19], d[i + 20]]);
        let slot_type = d[i + 25];
        let slot = u16::from_le_bytes([d[i + 26], d[i + 27]]);
        let sub = u16::from_le_bytes([d[i + 28], d[i + 29]]);
        let evolving = d[i + 76] != 0;
        i += HEADER;
        if evolving {
            continue;
        }
        // the two ornament strings, the finish header, the name, the lore and the id file, one byte, the body
        let Some(p) = cstr_end(i).and_then(&cstr_end) else {
            break;
        };
        let p = p + HEADER_FINISH;
        let Some(p) = cstr_end(p)
            .and_then(&cstr_end)
            .and_then(&cstr_end)
            .map(|x| x + 1)
        else {
            break;
        };
        let Some(id) = d.get(p..p + 4) else { break };
        out.push(ItemRef {
            slot_type,
            slot,
            sub,
            item_id: u32::from_le_bytes([id[0], id[1], id[2], id[3]]),
            stack,
        });
        i = p + 4;
    }
    out
}

/// The unique item serial numbers of an OP_CharInventory: every item is serialized with its serial as
/// 16 decimal digits (RoF2 `serial_number_rof`). Found by scanning, so the order is the packet's.
pub fn item_serials(d: &[u8]) -> Vec<u64> {
    let mut out = vec![];
    let mut i = 0;
    while i + 16 <= d.len() {
        let run = d[i..].iter().take_while(|b| b.is_ascii_digit()).count();
        if run == 16 {
            if let Some(n) = std::str::from_utf8(&d[i..i + 16])
                .ok()
                .and_then(|s| s.parse().ok())
            {
                out.push(n);
            }
            i += 16;
        } else {
            i += run.max(1);
        }
    }
    out
}

/// A door from OP_SpawnDoor (RoF2 Door_Struct, 100 bytes each).
#[derive(Clone, Debug, PartialEq)]
pub struct DoorInfo {
    pub id: u8,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    pub open_type: u8,
    pub invert: bool,
    /// the state the server spawned it in
    pub open: bool,
}

pub fn doors(d: &[u8]) -> Vec<DoorInfo> {
    let f = |c: &[u8], at: usize| f32::from_le_bytes([c[at], c[at + 1], c[at + 2], c[at + 3]]);
    d.as_chunks::<100>()
        .0
        .iter()
        .map(|c| DoorInfo {
            id: c[60],
            name: cstr_fixed(&c[..32]),
            y: f(c, 32),
            x: f(c, 36),
            z: f(c, 40),
            heading: f(c, 44),
            open_type: c[61],
            invert: c[63] != 0,
            // state_at_spawn is "open" XOR invert
            open: (c[62] != 0) != (c[63] != 0),
        })
        .collect()
}

/// A world object or ground spawn from OP_GroundSpawn (the RoF2 layout of `ground_spawn` in eq-rof2).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectInfo {
    pub drop_id: u32,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    /// ObjectTypes: 1 is a ground spawn / dropped item, higher ones tradeskill containers
    pub kind: u32,
}

pub fn ground_spawn(d: &[u8]) -> Option<ObjectInfo> {
    let mut c = Cur::new(d);
    let drop_id = c.u32()?;
    let name = c.cstr()?;
    c.skip(2 + 2 + 4 + 4)?; // zone, instance, drop id, 0
    let heading = c.f32()?;
    c.skip(4 + 4 + 4)?; // tilt x, tilt y, size
    let (y, x, z) = (c.f32()?, c.f32()?, c.f32()?);
    Some(ObjectInfo {
        drop_id,
        name,
        x,
        y,
        z,
        heading,
        kind: c.u32()?,
    })
}

/// The OP_ClickDoor the client sends (ClickDoor_Struct, 16 bytes).
pub fn click_door(door_id: u8, player_id: u16) -> Vec<u8> {
    let mut b = vec![0u8; 16];
    b[0] = door_id;
    b[12..14].copy_from_slice(&player_id.to_le_bytes());
    b
}

/// The OP_DeleteItem for the cursor item (DeleteItem_Struct: from slot, an invalid to slot, count).
pub fn destroy_cursor() -> Vec<u8> {
    let mut b = Vec::with_capacity(28);
    for v in [0i16, 0, 33, -1, -1, 0, -1, 0, -1, -1, -1, 0] {
        b.extend(v.to_le_bytes());
    }
    b.extend(1u32.to_le_bytes());
    b
}

/// The OP_AcceptNewTask the client sends: task type, task id, task master spawn id.
pub fn accept_new_task(task_id: u32) -> Vec<u8> {
    let mut b = 0u32.to_le_bytes().to_vec();
    b.extend(task_id.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b
}

/// The OP_SharedTaskAcceptNew the client sends: two unknown words, the task master's entity id, the task id and the
/// reward multiplier.
pub fn shared_task_accept(task_id: u32, master: u32) -> Vec<u8> {
    let mut b = vec![0u8; 8];
    b.extend(master.to_le_bytes());
    b.extend(task_id.to_le_bytes());
    b.extend(1.0f32.to_le_bytes());
    b
}

/// The OP_TradeSkillCombine the client sends (NewCombine_Struct: the container slot and an
/// invalid guild tribute slot, two RoF2 InventorySlot_Structs).
pub fn combine(container_slot: i16) -> Vec<u8> {
    let mut b = Vec::with_capacity(24);
    for v in [0i16, 0, container_slot, -1, -1, 0, -1, 0, -1, -1, -1, 0] {
        b.extend(v.to_le_bytes());
    }
    b
}

/// The OP_TradeSkillCombine of a container at any server slot (1000: the world container the client has
/// open): NewCombine_Struct, the container's InventorySlot_Struct then the guild tribute one (unused).
pub fn combine_slot(server_slot: u32) -> Vec<u8> {
    let s = eq_rof2::slots::server_to_rof2_slot(server_slot);
    let mut b = Vec::with_capacity(24);
    for v in [
        s.Type,
        s.Unknown02,
        s.Slot,
        s.SubIndex,
        s.AugIndex,
        s.Unknown01,
    ] {
        b.extend(v.to_le_bytes());
    }
    for v in [-1i16, 0, -1, -1, -1, 0] {
        b.extend(v.to_le_bytes());
    }
    b
}

/// The OP_ClickObject the client sends (ClickObject_Struct: drop id, player id).
pub fn click_object(drop_id: u32, player_id: u32) -> Vec<u8> {
    let mut b = drop_id.to_le_bytes().to_vec();
    b.extend(player_id.to_le_bytes());
    b
}

fn str_to_i8_slice(dest: &mut [i8], s: &str) {
    for (d, &b) in dest.iter_mut().zip(s.as_bytes().iter()) {
        *d = b as i8;
    }
}

pub fn loot_item(lootee: u32, looter: u32, slot_id: u16) -> Vec<u8> {
    let mut item: eq_rof2::structs::rof2::LootingItem_Struct = eq_rof2::pod::zeroed();
    item.lootee = lootee;
    item.looter = looter;
    item.slot_id = slot_id;
    eq_rof2::pod::bytes(&item).to_vec()
}

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MerchantClick_Struct {
    pub npc_id: u32,
    pub player_id: u32,
    pub command: u32,
    pub rate: f32,
    pub tab_display: u32,
    pub unknown020: u32,
}
unsafe impl eq_rof2::pod::Pod for MerchantClick_Struct {}

pub fn click_merchant(npc_id: u32, player_id: u32) -> Vec<u8> {
    let click = MerchantClick_Struct {
        npc_id,
        player_id,
        command: 1, // MERCHANT_OPEN
        rate: 1.0,
        tab_display: 0,
        unknown020: 0,
    };
    eq_rof2::pod::bytes(&click).to_vec()
}

pub fn buy_item(merchant_id: u32, slot_id: u32) -> Vec<u8> {
    let mut buy: eq_rof2::structs::rof2::Merchant_Sell_Struct = eq_rof2::pod::zeroed();
    buy.npcid = merchant_id;
    buy.itemslot = slot_id;
    buy.quantity = 1;
    eq_rof2::pod::bytes(&buy).to_vec()
}

pub fn sell_item(merchant_id: u32, inventory_slot: u32) -> Vec<u8> {
    let mut sell: eq_rof2::structs::rof2::Merchant_Purchase_Struct = eq_rof2::pod::zeroed();
    sell.npcid = merchant_id;
    sell.inventory_slot = eq_rof2::slots::server_to_rof2_typeless_slot(
        inventory_slot,
        eq_rof2::consts::eq::invtype::typePossessions,
    );
    sell.quantity = 1;
    eq_rof2::pod::bytes(&sell).to_vec()
}

pub fn cast_spell(spell_id: u32, target_id: u32, slot: u32) -> Vec<u8> {
    let mut packet: eq_rof2::structs::rof2::CastSpell_Struct = eq_rof2::pod::zeroed();
    packet.slot = slot;
    packet.spell_id = spell_id;
    packet.target_id = target_id;
    eq_rof2::pod::bytes(&packet).to_vec()
}

/// OP_AAAction (AA_Action): `action` 0 activates the AA rank `ability` on `target_id` (uint32 x4, no patch translation).
pub fn aa_action(action: u32, ability: u32, target_id: u32, exp_value: u32) -> Vec<u8> {
    [action, ability, target_id, exp_value]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

pub fn group_invite(invitee: &str, inviter: &str) -> Vec<u8> {
    let mut gi: eq_rof2::structs::rof2::GroupInvite_Struct = eq_rof2::pod::zeroed();
    str_to_i8_slice(&mut gi.invitee_name, invitee);
    str_to_i8_slice(&mut gi.inviter_name, inviter);
    eq_rof2::pod::bytes(&gi).to_vec()
}

pub fn group_follow(inviter: &str, invitee: &str) -> Vec<u8> {
    let mut gf: eq_rof2::structs::rof2::GroupFollow_Struct = eq_rof2::pod::zeroed();
    str_to_i8_slice(&mut gf.name1, inviter);
    str_to_i8_slice(&mut gf.name2, invitee);
    eq_rof2::pod::bytes(&gf).to_vec()
}

/// OP_RaidInvite (RoF2 RaidGeneral_Struct): the raid commands the client sends
pub fn raid_general(action: u32, player: &str, leader: &str, parameter: u32) -> Vec<u8> {
    let mut g: eq_rof2::structs::rof2::RaidGeneral_Struct = eq_rof2::pod::zeroed();
    g.action = action;
    str_to_i8_slice(&mut g.player_name, player);
    str_to_i8_slice(&mut g.leader_name, leader);
    g.parameter = parameter;
    eq_rof2::pod::bytes(&g).to_vec()
}

/// OP_RaidUpdate (server -> client): (action, player name, leader name, parameter)
pub fn raid_update(d: &[u8]) -> Option<(u32, String, String, u32)> {
    Some((
        u32_at(d, 0)?,
        cstr_fixed(d.get(4..68)?),
        cstr_fixed(d.get(72..136)?),
        u32_at(d, 136)?,
    ))
}

/// OP_DzExpeditionInfo (RoF2): (assigned, expedition name, leader name)
pub fn dz_info(d: &[u8]) -> Option<(bool, String, String)> {
    Some((
        u32_at(d, 8)? != 0,
        cstr_fixed(d.get(16..144)?),
        cstr_fixed(d.get(144..208)?),
    ))
}

/// OP_DzMemberList (RoF2): {client_id, count, count x (name cstr, status u8)}
pub fn dz_member_list(d: &[u8]) -> Option<Vec<(String, u8)>> {
    let n = u32_at(d, 4)? as usize;
    let mut at = 8;
    let mut v = vec![];
    for _ in 0..n {
        let end = at + d.get(at..)?.iter().position(|&c| c == 0)?;
        let name = String::from_utf8_lossy(&d[at..end]).into_owned();
        v.push((name, *d.get(end + 1)?));
        at = end + 2;
    }
    Some(v)
}

/// OP_DzExpeditionLockoutTimers (RoF2): {client_id, count, count x (expedition cstr, seconds u32,
/// type i32, event cstr)}: (expedition, event, seconds remaining)
pub fn dz_lockout_timers(d: &[u8]) -> Option<Vec<(String, String, u32)>> {
    let n = u32_at(d, 4)? as usize;
    let mut at = 8;
    let cstr = |at: &mut usize| -> Option<String> {
        let end = *at + d.get(*at..)?.iter().position(|&c| c == 0)?;
        let s = String::from_utf8_lossy(&d[*at..end]).into_owned();
        *at = end + 1;
        Some(s)
    };
    let mut v = vec![];
    for _ in 0..n {
        let exp = cstr(&mut at)?;
        let secs = u32_at(d, at)?;
        at += 8;
        let event = cstr(&mut at)?;
        v.push((exp, event, secs));
    }
    Some(v)
}

/// OP_GroupDisband of a member leaving: name2 is the member being removed (`Handle_OP_GroupDisband` looks it up when there is no
/// target), here the one who sends it.
pub fn group_disband(name: &str) -> Vec<u8> {
    let mut gd: eq_rof2::structs::rof2::GroupGeneric_Struct = eq_rof2::pod::zeroed();
    str_to_i8_slice(&mut gd.name1, name);
    str_to_i8_slice(&mut gd.name2, name);
    eq_rof2::pod::bytes(&gd).to_vec()
}

pub fn group_invite_names(d: &[u8]) -> (String, String) {
    if let Ok(gi) = eq_rof2::pod::read::<eq_rof2::structs::rof2::GroupInvite_Struct>(d) {
        let inviter = cstr_fixed(unsafe {
            std::slice::from_raw_parts(gi.inviter_name.as_ptr() as *const u8, 64)
        });
        let invitee = cstr_fixed(unsafe {
            std::slice::from_raw_parts(gi.invitee_name.as_ptr() as *const u8, 64)
        });
        (inviter, invitee)
    } else {
        (String::new(), String::new())
    }
}

/// OP_GroupUpdateB as the RoF2 encoder writes it (eq-rof2 enc_var.rs `group_update`): a zero, the member
/// count, the leader's name, then per member (the receiver first) an index, the name and 18 more bytes.
/// The names in member order; empty for a packet that is too short.
pub fn group_update_b_names(d: &[u8]) -> Vec<String> {
    let cstr = |at: usize| -> Option<(String, usize)> {
        let end = d.get(at..)?.iter().position(|&b| b == 0)? + at;
        Some((String::from_utf8_lossy(&d[at..end]).into_owned(), end + 1))
    };
    let mut names = vec![];
    let Some(count) = d
        .get(4..8)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    else {
        return names;
    };
    let Some((_leader, mut at)) = cstr(8) else {
        return names;
    };
    for _ in 0..count {
        // index (4), name, then u16 + u8 + level u32 + 3 bytes + 2 u32 = 18
        let Some((name, next)) = cstr(at + 4) else {
            break;
        };
        names.push(name);
        at = next + 18;
    }
    names
}

/// TradeRequest_Struct / CancelTrade_Struct: two entity ids.
pub fn trade_pair(a: u32, b: u32) -> Vec<u8> {
    let mut v = a.to_le_bytes().to_vec();
    v.extend(b.to_le_bytes());
    v
}

/// MoveItem_Struct (RoF2 slot structs).
pub fn move_item_slot(from: u32, to: u32, count: u32) -> Vec<u8> {
    use eq_rof2::slots::server_to_rof2_slot;
    let m = eq_rof2::structs::rof2::MoveItem_Struct {
        from_slot: server_to_rof2_slot(from),
        to_slot: server_to_rof2_slot(to),
        number_in_stack: count,
    };
    eq_rof2::pod::bytes(&m).to_vec()
}

/// MoveCoin_Struct {from_slot, to_slot, cointype1, cointype2, amount}.
pub fn move_coin(from: i32, to: i32, coin_type: i32, amount: i32) -> Vec<u8> {
    let mut v = vec![];
    for x in [from, to, coin_type, coin_type, amount] {
        v.extend(x.to_le_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    /// eq-rof2 enc_var.rs `group_update`: leader "Lead", the receiver "You" and one member "Botone".
    #[test]
    fn group_update_b_lists_the_members() {
        let mut d = vec![0u8; 4];
        d.extend(2u32.to_le_bytes());
        d.extend(b"Lead\0");
        for (i, n) in ["You", "Botone"].iter().enumerate() {
            d.extend((i as u32).to_le_bytes());
            d.extend(n.as_bytes());
            d.push(0);
            d.extend([0u8; 18]);
        }
        assert_eq!(group_update_b_names(&d), ["You", "Botone"]);
        assert!(group_update_b_names(&d[..6]).is_empty());
    }

    use super::*;

    #[test]
    fn bitfield_sign_extension() {
        assert_eq!(bits(0x7ffff000, 12, 19), -1);
        assert_eq!(bits(1 << 12, 12, 19), 1);
    }

    #[test]
    fn client_update_layout() {
        let b = client_update(7, 12, 1.5, -2.5, 3.0, 128.0, (0.0, 0.0, 0.0));
        assert_eq!(b.len(), 46);
        assert_eq!(&b[2..4], &12u16.to_le_bytes());
        assert_eq!(&b[18..22], &1.5f32.to_le_bytes());
        assert_eq!(&b[30..34], &(-2.5f32).to_le_bytes());
        assert_eq!(
            u32::from_le_bytes(b[14..18].try_into().unwrap()) & 0xfff,
            512
        );
    }

    #[test]
    fn server_position_update_round_trip() {
        // the bit packing the zone sends (zone/src/structs.rs PlayerPositionUpdateServer_Struct)
        let mut d = vec![0u8; 24];
        d[0..2].copy_from_slice(&5u16.to_le_bytes());
        let y: i32 = -162;
        let (x, z, h): (i32, i32, i32) = (84, 24, 512);
        d[4..8].copy_from_slice(&(((y & 0x7ffff) as u32) << 12).to_le_bytes());
        d[12..16]
            .copy_from_slice(&((x & 0x7ffff) as u32 | ((h as u32 & 0xfff) << 19)).to_le_bytes());
        d[16..20].copy_from_slice(&(((z & 0x7ffff) as u32) << 10).to_le_bytes());
        let u = pos_update(&d).unwrap();
        assert_eq!(
            (u.id, u.x, u.y, u.z, u.heading),
            (5, 10.5, -20.25, 3.0, 128.0)
        );
        assert!(pos_update(&d[..23]).is_none());
    }

    #[test]
    fn chat_round_trip() {
        let m = channel_message_out(8, "", "hello there");
        let c = channel_message(&m).unwrap();
        assert_eq!((c.channel, c.text.as_str()), (8, "hello there"));
    }

    #[test]
    fn door_and_object_readers() {
        let mut d = vec![0u8; 100];
        d[..5].copy_from_slice(b"DOOR1");
        d[32..36].copy_from_slice(&2.0f32.to_le_bytes());
        d[36..40].copy_from_slice(&1.0f32.to_le_bytes());
        d[60] = 9;
        d[61] = 5;
        d[62] = 1;
        let v = doors(&d);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].id, v[0].x, v[0].y, v[0].open), (9, 1.0, 2.0, true));
        assert!(doors(&d[..99]).is_empty());
        let mut o = 12u32.to_le_bytes().to_vec();
        o.extend(b"IT63_ACTORDEF\x00");
        o.extend([0u8; 12]);
        o.extend(64.0f32.to_le_bytes());
        o.extend([0u8; 12]);
        for v in [4.0f32, 3.0, 5.0] {
            o.extend(v.to_le_bytes());
        }
        o.extend(1u32.to_le_bytes());
        let g = ground_spawn(&o).unwrap();
        assert_eq!(
            (g.drop_id, g.name.as_str(), g.x, g.y, g.z, g.kind),
            (12, "IT63_ACTORDEF", 3.0, 4.0, 5.0, 1)
        );
        assert!(ground_spawn(&o[..20]).is_none());
        assert_eq!(click_door(3, 7).len(), 16);
        assert_eq!(click_object(1, 2).len(), 8);
    }

    #[test]
    fn short_packets_are_none() {
        assert!(spawn(&[1, 2, 3]).is_none());
        assert!(char_select(&[5, 0, 0, 0]).is_none());
        assert!(player_profile(&[0; 10], "x").is_none());
        assert!(zone_points(&[9, 0, 0, 0]).is_none());
        assert!(zone_server_info(&[0; 10]).is_none());
    }
}

#[cfg(test)]
mod item_ref_tests {
    use super::*;
    use eq_rof2::buf::W;
    use eq_rof2::item::{ItemInstance, serialize_item};

    fn inst(id: u32, serial: i32, charges: i16) -> ItemInstance {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        for (i, b) in b"Test Item".iter().enumerate() {
            d.Name[i] = *b as i8;
        }
        let mut i = ItemInstance::new(d);
        i.serial_number = serial;
        i.charges = charges;
        i
    }

    #[test]
    fn the_slot_and_the_item_id_of_an_item_packet_are_read_back() {
        for (slot, id) in [(23i16, 1_900_101u32), (30, 1000), (33, 1_900_102)] {
            let mut w = W::grow();
            serialize_item(&mut w, &inst(id, 77, 1), slot, 0, 103).unwrap();
            let refs = item_refs(&w.into_vec());
            assert_eq!(refs.len(), 1, "slot {slot}");
            assert_eq!(
                (refs[0].slot_type, refs[0].slot, refs[0].item_id),
                (0, slot as u16, id)
            );
            assert_eq!(refs[0].sub, 0xffff);
        }
        // an item in a bag is in the bag's slot, with its index
        let mut w = W::grow();
        serialize_item(&mut w, &inst(1000, 5, 1), 4010, 0, 103).unwrap();
        let r = item_refs(&w.into_vec());
        assert_eq!(
            (r[0].slot_type, r[0].slot, r[0].sub, r[0].item_id),
            (0, 23, 0, 1000)
        );
    }

    #[test]
    fn two_items_in_a_row_and_noise_are_told_apart() {
        let mut w = W::grow();
        serialize_item(&mut w, &inst(11, 1, 1), 23, 0, 103).unwrap();
        serialize_item(&mut w, &inst(22, 2, 1), 24, 0, 103).unwrap();
        let refs = item_refs(&w.into_vec());
        assert_eq!(
            refs.iter().map(|r| (r.slot, r.item_id)).collect::<Vec<_>>(),
            vec![(23, 11), (24, 22)]
        );
        assert!(item_refs(&[1, 2, 3]).is_empty());
        assert!(item_refs(b"0000000000000001\0 truncated").is_empty());
    }
}
