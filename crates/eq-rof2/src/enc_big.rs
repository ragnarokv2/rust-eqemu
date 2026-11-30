//! The login / zone-in packets (OP_SendCharInfo, OP_PlayerProfile, OP_ZoneSpawns) and the item
//! packets that run SerializeItem.

use super::*;
use crate::buf::{cstr_at, field_str};
use crate::cereal;
use crate::item::{ItemInstance, serialize_item};
use crate::structs_extra::EvolveXPWindowSendDetails_Struct;

fn item<'a>(ctx: &'a Context, ptr: u64) -> Result<&'a ItemInstance> {
    ctx.items
        .and_then(|r| r.resolve(ptr))
        .ok_or(Error::NoItem(ptr))
}

pub(super) fn char_inventory(ctx: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    if d.is_empty() {
        o.push((op, vec![0; 4]));
        return Ok(());
    }
    let sz = pod::size::<emu::InternalSerializedItem_Struct>();
    let n = d.len() / sz;
    if n == 0 || !d.len().is_multiple_of(sz) {
        return Err(Error::BadSize {
            op,
            got: d.len(),
            want: sz,
        });
    }
    let mut w = W::grow();
    w.u32(n as u32)?;
    for i in 0..n {
        let e: emu::InternalSerializedItem_Struct = pod::read_at(d, i * sz)?;
        serialize_item(
            &mut w,
            item(ctx, e.inst)?,
            e.slot_id,
            0,
            ec::ItemPacketCharInventory,
        )?;
    }
    o.push((op, w.into_vec()));
    Ok(())
}

/// OP_ItemPacket and OP_ItemLinkResponse
pub(super) fn item_packet(ctx: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let packet_type: i32 = pod::read(d)?;
    let mut w = W::grow();
    if packet_type == ec::ItemPacketParcel {
        let mut a = cereal::In::new(d);
        let pt = a.u32()?;
        let ser = a.string()?;
        let sent_time = a.u32()?;
        let player = a.string()?;
        let note = a.string()?;
        let slot_id = a.u32()?;
        let isi: emu::InternalSerializedItem_Struct = pod::read(&ser)?;
        w.u32(pt)?;
        serialize_item(
            &mut w,
            item(ctx, isi.inst)?,
            slot_id as i16,
            0,
            ec::ItemPacketParcel,
        )?;
        w.u32(sent_time)?;
        w.u32(player.len() as u32)?;
        w.bytes(&player)?;
        w.u32(note.len() as u32)?;
        w.bytes(&note)?;
    } else {
        let isi: emu::InternalSerializedItem_Struct = pod::read_at(d, 4)?;
        w.bytes(&d[..4])?;
        serialize_item(&mut w, item(ctx, isi.inst)?, isi.slot_id, 0, packet_type)?;
    }
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn item_preview_request(ctx: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let isi: emu::InternalSerializedItem_Struct = pod::read(d)?;
    let mut w = W::grow();
    serialize_item(
        &mut w,
        item(ctx, isi.inst)?,
        isi.slot_id,
        0,
        ec::ItemPacketInvalid,
    )?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn evolve_item(ctx: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let action: u32 = pod::read(d)?;
    if action != ec::EvolvingItemsActions::TRANSFER_WINDOW_DETAILS as u32 {
        o.push((op, d.to_vec()));
        return Ok(());
    }
    let mut a = cereal::In::new(&d[4..]);
    let mut h: EvolveXPWindowSendDetails_Struct = zeroed();
    h.action = a.u32()?;
    h.item1_unique_id = a.u64()?;
    h.item2_unique_id = a.u64()?;
    h.compatibility = a.u32()?;
    h.max_transfer_level = a.u32()?;
    h.item1_present = a.u8()?;
    h.item2_present = a.u8()?;
    let s1 = a.string()?;
    let s2 = a.string()?;
    let i1: emu::InternalSerializedItem_Struct = pod::read(&s1)?;
    let i2: emu::InternalSerializedItem_Struct = pod::read(&s2)?;
    let mut w = W::grow();
    w.bytes(pod::bytes(&h))?;
    serialize_item(&mut w, item(ctx, i1.inst)?, 0, 0, ec::ItemPacketMerchant)?;
    serialize_item(&mut w, item(ctx, i2.inst)?, 0, 0, ec::ItemPacketMerchant)?;
    o.push((OP_EvolveItem, w.into_vec()));
    Ok(())
}

pub(super) fn send_char_info(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type CS = emu::CharacterSelect_Struct;
    type CE = emu::CharacterSelectEntry_Struct;
    let emu: CS = atleast(op, d)?;
    let hdr = pod::size::<CS>();
    if emu.CharCount == 0 {
        o.push((op, vec![0; pod::size::<rof2::CharacterSelect_Struct>()]));
        return Ok(());
    }
    let n = (emu.CharCount as usize).min(rc::constants::CHARACTER_CREATION_LIMIT as usize);
    let mut out = (n as u32).to_le_bytes().to_vec();
    for i in 0..n {
        let off = hdr + i * pod::size::<CE>();
        let e: CE = pod::read_at(d, off)?;
        out.extend_from_slice(cstr_at(d, off + offset_of!(CE, Name))?);
        let mut q: rof2::CharacterSelectEntry_Struct = zeroed();
        q.Class = e.Class as u8;
        cp!(
            q,
            e,
            Race,
            Level,
            ShroudClass,
            ShroudRace,
            Zone,
            Instance,
            Gender,
            Face
        );
        for k in 0..ec::textures::materialCount as usize {
            let (s, mut t) = (e.Equip[k], q.Equip[k]);
            t._base0.Material = s._base0.Material;
            t._base0.Unknown1 = s._base0.Unknown1;
            t._base0.EliteMaterial = s._base0.EliteModel;
            t._base0.HeroForgeModel = s._base0.HerosForgeModel;
            t._base0.Material2 = s._base0.Unknown2;
            t._base20.Color = s._base20.Color;
            q.Equip[k] = t;
        }
        cp!(
            q,
            e,
            Unknown15,
            Unknown19,
            DrakkinTattoo,
            DrakkinDetails,
            Deity,
            PrimaryIDFile,
            SecondaryIDFile,
            HairColor,
            BeardColor,
            EyeColor1,
            EyeColor2,
            HairStyle,
            Beard,
            GoHome,
            Tutorial,
            DrakkinHeritage,
            Unknown1,
            Enabled,
            LastLogin,
            Unknown2
        );
        out.extend_from_slice(pod::bytes(&q)); // Name[0] is the name's terminator
    }
    o.push((op, out));
    Ok(())
}

/// `CRC32::SetEQChecksum`: reflected CRC-32 (no final xor) over [start, len), stored at offset 0.
fn set_eq_checksum(b: &mut [u8], len: usize, start: usize) {
    let mut check: u32 = 0xffff_ffff;
    for &c in &b[start..len] {
        let mut x = (check ^ c as u32) & 0xff;
        for _ in 0..8 {
            x = if x & 1 != 0 {
                (x >> 1) ^ 0xEDB8_8320
            } else {
                x >> 1
            };
        }
        check = (check >> 8) ^ x;
    }
    b[..4].copy_from_slice(&check.to_le_bytes());
}

// Loops mirror the C++ (server and client sizes can differ; today some ranges are empty).
#[allow(clippy::needless_range_loop, clippy::reversed_empty_ranges)]
pub(super) fn player_profile(ctx: &Context, _op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type P = emu::PlayerProfile_Struct;
    let e: P = pod::read(d)?;
    let mut w = W::fixed(40000);
    for _ in 0..4 {
        w.u32(0)?;
    }
    w.u8(e.gender as u8)?;
    w.u32(e.race)?;
    w.u8(e.class_ as u8)?;
    w.u8(e.level as u8)?;
    w.u8(e.level as u8)?;
    w.u32(5)?;
    for b in e.binds {
        w.u32(b.zone_id)?;
        w.f32(b.x)?;
        w.f32(b.y)?;
        w.f32(b.z)?;
        w.f32(b.heading)?;
    }
    w.u32(e.deity)?;
    w.u32(e.intoxication)?;
    w.u32(10)?;
    w.skip(40)?;
    w.u32(22)?;
    let mats = e.item_material.Slot;
    for m in mats {
        w.u32(m.Material)?;
        w.skip(16)?;
    }
    w.skip(13 * 20)?;
    let mc = ec::textures::materialCount as usize;
    w.u32(mc as u32)?;
    w.skip(mc * 20)?;
    let tints = e.item_tint.Slot;
    for _ in 0..2 {
        w.u32(mc as u32)?;
        for t in &tints[..7] {
            w.u32(t.Color)?;
        }
        w.skip(8)?;
    }
    w.u8(e.haircolor)?;
    w.u8(e.beardcolor)?;
    w.u32(0)?;
    for v in [e.eyecolor1, e.eyecolor2, e.hairstyle, e.beard, e.face] {
        w.u8(v)?;
    }
    w.u32(e.drakkin_heritage)?;
    w.u32(e.drakkin_tattoo)?;
    w.u32(e.drakkin_details)?;
    w.bytes(&[0, 0xff, 1, 0xff, 1])?;
    for f in [5.0f32, 3.0, 2.5, 5.5] {
        w.f32(f)?;
    }
    w.u32(0)?;
    w.u32(0)?;
    for v in [
        e.points, e.mana, e.cur_hp, e.STR, e.STA, e.CHA, e.DEX, e.INT, e.AGI, e.WIS,
    ] {
        w.u32(v)?;
    }
    w.skip(28)?;
    w.u32(300)?;
    for a in e.aa_array {
        w.u32(a.AA)?;
        w.u32(a.value)?;
        w.u32(a.charges)?;
    }
    // entries the emu struct has no room for: the server's extra_aa, else zeros
    for i in 0..(rc::MAX_PP_AA_ARRAY - ec::MAX_PP_AA_ARRAY) as usize {
        let a = ctx.extra_aa.get(i).copied().unwrap_or_else(zeroed);
        w.u32(a.AA)?;
        w.u32(a.value)?;
        w.u32(a.charges)?;
    }
    w.u32(rc::MAX_PP_SKILL)?;
    for v in &{ e.skills }[..rc::MAX_PP_SKILL as usize] {
        w.u32(*v)?;
    }
    w.u32(rc::MAX_PP_INNATE_SKILL)?;
    for v in &{ e.InnateSkills }[..rc::MAX_PP_INNATE_SKILL as usize] {
        w.u32(*v)?;
    }
    w.u32(rc::MAX_PP_DISCIPLINES)?;
    for v in &{ e.disciplines.values }[..ec::MAX_PP_DISCIPLINES as usize] {
        w.u32(*v)?;
    }
    w.skip((rc::MAX_PP_DISCIPLINES - ec::MAX_PP_DISCIPLINES) as usize * 4)?;
    w.u32(20)?;
    w.skip(80)?;
    w.u32(ec::MAX_RECAST_TYPES)?;
    for v in &{ e.recastTimers }[..ec::MAX_RECAST_TYPES as usize] {
        w.u32(*v)?;
    }
    w.u32(100)?;
    w.skip(400)?;
    w.u32(rc::spells::SPELLBOOK_SIZE as u32)?;
    // RoF2 SPELLBOOK_SIZE <= emu SPELLBOOK_SIZE, so only the first branch of the C++ applies
    const _: () = assert!(rc::spells::SPELLBOOK_SIZE <= ec::spells::SPELLBOOK_SIZE);
    for v in &{ e.spell_book }[..rc::spells::SPELLBOOK_SIZE as usize] {
        w.u32(if *v <= rc::spells::SPELL_ID_MAX as u32 {
            *v
        } else {
            0xFFFF_FFFF
        })?;
    }
    w.u32(rc::spells::SPELL_GEM_COUNT as u32)?;
    for v in &{ e.mem_spells }[..ec::spells::SPELL_GEM_COUNT as usize] {
        w.u32(*v)?;
    }
    for _ in 0..(rc::spells::SPELL_GEM_COUNT - ec::spells::SPELL_GEM_COUNT) {
        w.u32(0xFFFF_FFFF)?;
    }
    w.u32(13)?;
    for v in &{ e.spellSlotRefresh }[..ec::spells::SPELL_GEM_COUNT as usize] {
        w.u32(*v)?;
    }
    w.u32(0)?;
    w.u8(0)?;
    w.u32(rc::BUFF_COUNT)?;
    for b in &{ e.buffs }[..ec::BUFF_COUNT as usize] {
        let active = b.spellid != 0xFFFF && b.spellid != 0;
        let im = if active {
            1.0 + (b.bard_modifier as i32 - 10) as f32 / 10.0
        } else {
            0.0
        };
        let et: u8 = if active { 2 } else { 0 };
        let pid = if active { 0x000717fd } else { b.player_id };
        w.u8(0)?;
        w.f32(im)?;
        w.u32(pid)?;
        w.u8(0)?;
        w.u32(b.counters)?;
        w.u32(b.duration as u32)?;
        w.u8(b.level)?;
        w.u32(b.spellid)?;
        w.u8(et)?;
        w.u32(b.num_hits)?;
        w.u32(0)?;
        w.u32(b.counters)?;
        w.skip(44)?;
    }
    w.skip((rc::BUFF_COUNT - ec::BUFF_COUNT) as usize * 80)?;
    for v in [
        e.platinum,
        e.gold,
        e.silver,
        e.copper,
        e.platinum_cursor,
        e.gold_cursor,
        e.silver_cursor,
        e.copper_cursor,
    ] {
        w.i32(v)?;
    }
    w.skip(12)?;
    w.i32(e.thirst_level)?;
    w.i32(e.hunger_level)?;
    w.u32(e.aapoints_spent)?;
    w.u32(5)?;
    w.skip(20)?;
    w.u32(e.aapoints)?;
    w.skip(2)?;
    let s = |off: usize| cstr_at(d, off);
    w.u32(rc::profile::BANDOLIERS_SIZE as u32)?;
    let bsz = pod::size::<emu::Bandolier_Struct>();
    let isz = pod::size::<emu::BandolierItem_Struct>();
    let n = ec::profile::BANDOLIERS_SIZE.min(rc::profile::BANDOLIERS_SIZE) as usize;
    for r in 0..n {
        let boff = offset_of!(P, bandoliers) + r * bsz;
        w.cstr(s(boff + offset_of!(emu::Bandolier_Struct, Name))?)?;
        let b = e.bandoliers[r];
        for j in 0..rc::profile::BANDOLIER_ITEM_COUNT as usize {
            let it = b.Items[j];
            w.cstr(s(boff
                + offset_of!(emu::Bandolier_Struct, Items)
                + j * isz
                + offset_of!(emu::BandolierItem_Struct, Name))?)?;
            w.u32(it.ID)?;
            w.i32(if it.Icon != 0 { it.Icon as i32 } else { -1 })?;
        }
    }
    for _ in ec::profile::BANDOLIERS_SIZE..rc::profile::BANDOLIERS_SIZE {
        w.u8(0)?;
        for _ in 0..rc::profile::BANDOLIER_ITEM_COUNT {
            w.u8(0)?;
            w.u32(0)?;
            w.i32(-1)?;
        }
    }
    w.u32(rc::profile::POTION_BELT_SIZE as u32)?;
    let psz = pod::size::<emu::PotionBeltItem_Struct>();
    for r in 0..ec::profile::POTION_BELT_SIZE.min(rc::profile::POTION_BELT_SIZE) as usize {
        let it = e.potionbelt.Items[r];
        w.cstr(s(offset_of!(P, potionbelt)
            + r * psz
            + offset_of!(emu::PotionBeltItem_Struct, Name))?)?;
        w.u32(it.ID)?;
        w.i32(if it.Icon != 0 { it.Icon as i32 } else { -1 })?;
    }
    for _ in ec::profile::POTION_BELT_SIZE..rc::profile::POTION_BELT_SIZE {
        w.u8(0)?;
        w.u32(0)?;
        w.i32(-1)?;
    }
    for v in [-1, 123, 234, 345] {
        w.i32(v)?;
    }
    for v in [
        0x19, 0x19, 0x19, 0xf, 0xf, 0xf, 0xf, 0, 0, 0, 0, 0, 20, 0, 0, 0, 0,
    ] {
        w.u32(v)?;
    }
    w.u32(e.endurance)?;
    w.u32(0)?;
    w.u32(0)?;
    w.u32(64)?;
    let p = w.pos;
    w.cstr(s(offset_of!(P, name))?)?;
    w.set_pos(p + 64);
    w.u32(32)?;
    let p = w.pos;
    w.cstr(s(offset_of!(P, last_name))?)?;
    w.set_pos(p + 32);
    for v in [
        e.birthday,
        e.birthday,
        e.lastlogin,
        e.timePlayedMin,
        e.timeentitledonaccount,
        e.expansions,
    ] {
        w.u32(v)?;
    }
    w.u32(rc::MAX_PP_LANGUAGE)?;
    w.bytes(&{ e.languages })?;
    w.skip((rc::MAX_PP_LANGUAGE - ec::MAX_PP_LANGUAGE) as usize)?;
    w.u16(e.zone_id)?;
    w.u16(e.zoneInstance)?;
    for f in [e.y, e.x, e.z, e.heading] {
        w.f32(f)?;
    }
    w.u8(0)?;
    w.u8(e.pvp)?;
    w.u8(0)?;
    w.u8(e.gm)?;
    w.u32(e.guild_id)?;
    w.u8(e.guildrank)?;
    w.u32(0)?;
    w.u8(0)?;
    w.u32(0)?;
    w.u64(e.exp as u64)?;
    w.u8(5)?;
    for v in [
        e.platinum_bank,
        e.gold_bank,
        e.silver_bank,
        e.copper_bank,
        e.platinum_shared,
    ] {
        w.i32(v)?;
    }
    w.skip(16)?;
    w.i32(-1)?;
    w.i32(-1)?;
    w.u32(e.career_tribute_points)?;
    w.u32(0)?;
    w.u32(e.tribute_points)?;
    w.u32(0)?;
    w.skip(2)?;
    w.u32(ec::invtype::TRIBUTE_SIZE as u32)?;
    for t in &{ e.tributes }[..ec::invtype::TRIBUTE_SIZE as usize] {
        w.u32(t.tribute)?;
        w.u32(t.tier)?;
    }
    w.u32(10)?;
    for _ in 0..10 {
        w.u32(0xffff_ffff)?;
        w.u32(0)?;
    }
    w.skip(24 + 125 + 8)?;
    for v in [
        e.currentRadCrystals,
        e.careerRadCrystals,
        e.currentEbonCrystals,
        e.careerEbonCrystals,
    ] {
        w.u32(v)?;
    }
    w.skip(12)?;
    w.u32(64)?;
    w.skip(64 + 3 + 8 + 3 + 4 + 3 + 4 + 1 + 4)?;
    w.u32(64)?;
    w.skip(64)?;
    w.u32(64)?;
    w.skip(64 + 4 + 320 + 343)?;
    w.u32(e.char_id)?;
    w.u8(e.leadAAActive as u8)?;
    w.u32(6)?;
    w.u32(0)?;
    for v in [
        e.ldon_points_guk,
        e.ldon_points_mir,
        e.ldon_points_mmc,
        e.ldon_points_ruj,
        e.ldon_points_tak,
        e.ldon_points_available,
    ] {
        w.i32(v)?;
    }
    w.f64(e.group_leadership_exp as f64)?;
    w.f64(e.raid_leadership_exp as f64)?;
    w.u32(e.group_leadership_points)?;
    w.u32(e.raid_leadership_points)?;
    w.u32(64)?;
    for v in &{ e.leader_abilities.ranks }[..ec::MAX_LEADERSHIP_AA_ARRAY as usize] {
        w.u32(*v)?;
    }
    w.skip((64 - ec::MAX_LEADERSHIP_AA_ARRAY) as usize * 4)?;
    w.u32(e.air_remaining)?;
    for v in [
        e.PVPKills,
        e.PVPDeaths,
        e.PVPCurrentPoints,
        e.PVPCareerPoints,
        e.PVPBestKillStreak,
        e.PVPWorstDeathStreak,
        e.PVPCurrentKillStreak,
    ] {
        w.u32(v)?;
    }
    let pvp_sz = pod::size::<emu::PVPStatsEntry_Struct>();
    let pvp = |w: &mut W, off: usize, k: emu::PVPStatsEntry_Struct| -> Result<()> {
        w.cstr(s(off + offset_of!(emu::PVPStatsEntry_Struct, Name))?)?;
        for v in [k.Level, k.Race, k.Class, k.Zone, k.Time, k.Points] {
            w.u32(v)?;
        }
        Ok(())
    };
    pvp(&mut w, offset_of!(P, PVPLastKill), e.PVPLastKill)?;
    pvp(&mut w, offset_of!(P, PVPLastDeath), e.PVPLastDeath)?;
    w.u32(e.PVPNumberOfKillsInLast24Hours)?;
    w.u32(50)?;
    for r in 0..50 {
        pvp(
            &mut w,
            offset_of!(P, PVPRecentKills) + r * pvp_sz,
            e.PVPRecentKills[r],
        )?;
    }
    w.u32(e.expAA)?;
    w.skip(16)?;
    w.u8(e.groupAutoconsent)?;
    w.u8(e.raidAutoconsent)?;
    w.u8(e.guildAutoconsent)?;
    w.u8(0)?;
    w.u32(e.level)?;
    w.u8(e.showhelm as u8)?;
    w.u32(e.RestTimer)?;
    w.u32(1024)?;
    w.skip(1024 + 8 + 1)?;

    let size = w.pos;
    let mut b = w.into_vec();
    b.truncate(size);
    b[4..8].copy_from_slice(&(size as u32).wrapping_sub(9).to_le_bytes());
    set_eq_checksum(&mut b, size - 1, 8);
    o.push((OP_PlayerProfile, b));
    Ok(())
}

fn player_race(npc: u8, race: u32) -> bool {
    use ec::Race;
    npc == 0
        || race <= Race::Gnome as u32
        || race == Race::Iksar as u32
        || race == Race::VahShir as u32
        || race == Race::Froglok2 as u32
        || race == Race::Drakkin as u32
}

/// OP_ZoneSpawns, OP_NewSpawn and OP_ZoneEntry: one OP_ZoneEntry packet per Spawn_Struct.
pub(super) fn zone_spawns(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type S = emu::Spawn_Struct;
    let sz = pod::size::<S>();
    let n = d.len() / sz;
    if n == 0 || !d.len().is_multiple_of(sz) {
        return Err(Error::BadSize {
            op,
            got: d.len(),
            want: sz,
        });
    }
    for r in 0..n {
        let base = r * sz;
        let mut e: S = pod::read_at(d, base)?;
        let st = |f: usize| cstr_at(d, base + f);
        let name = st(offset_of!(S, name))?;
        let last = st(offset_of!(S, lastName))?;
        e.title[31] = 0;
        e.suffix[31] = 0;
        let title = field_str(pod::chars(&e.title)).to_vec();
        let suffix = field_str(pod::chars(&e.suffix)).to_vec();
        let destructible = e.DestructibleObject != 0;
        let ldon = e.class_ == ec::Class::LDoNTreasure;
        let mut size = 206 + name.len() + last.len();
        if !title.is_empty() {
            size += title.len() + 1;
        }
        if !suffix.is_empty() {
            size += suffix.len() + 1;
        }
        let (dmodel, dname2, dstring) = (
            st(offset_of!(S, DestructibleModel))?,
            st(offset_of!(S, DestructibleName2))?,
            st(offset_of!(S, DestructibleString))?,
        );
        if destructible || ldon {
            if destructible {
                size -= 4;
            }
            size += 53 + dmodel.len() + 1 + dname2.len() + 1 + dstring.len() + 1;
        }
        let mut show_name = e.show_name != 0;
        if e.bodytype >= 66 {
            e.race = 127;
            e.bodytype = 11;
            e.gender = 0;
            show_name = false;
        }
        let mut spawn_size = e.size;
        let pc_model = player_race(e.NPC, e.race);
        if !pc_model {
            size += 60;
            if e.size == 0.0 {
                e.size = 6.0;
                spawn_size = 6.0;
            }
        } else {
            size += 216;
        }
        if spawn_size == 0.0 {
            spawn_size = 3.0;
        }
        let mut w = W::fixed(size);
        w.cstr(name)?;
        w.u32(e.spawnId)?;
        w.u8(e.level)?;
        w.f32(if destructible {
            10.0
        } else {
            (spawn_size as f64 - 0.7) as f32
        })?;
        w.u8(e.NPC)?;
        let mut bf: rof2::Spawn_Struct_Bitfields = zeroed();
        bf.set_gender(e.gender as u32);
        bf.set_ispet(e.is_pet as u32);
        bf.set_afk(e.afk as u32);
        bf.set_anon(e.anon as u32);
        bf.set_gm(e.gm as u32);
        bf.set_sneak(0);
        bf.set_lfg(e.lfg as u32);
        bf.set_invis(e.invis as u32);
        bf.set_linkdead(0);
        bf.set_showhelm(e.showhelm as u32);
        bf.set_trader((e.trader != 0) as u32);
        bf.set_targetable(if e.NPC != 0 { e.untargetable as u32 } else { 1 });
        bf.set_targetable_with_hotkey((e.targetable_with_hotkey != 0) as u32);
        bf.set_showname(show_name as u32);
        if destructible {
            bf._bits0 = 0x1d60_0000;
        }
        w.bytes(pod::bytes(&bf))?;
        let mut other = 0u8;
        if ldon {
            other |= 0x04;
        }
        if !title.is_empty() {
            other |= 16;
        }
        if !suffix.is_empty() {
            other |= 32;
        }
        if destructible {
            other |= 0xe1;
        }
        if e.buyer != 0 {
            other |= 0x01;
        }
        w.u8(other)?;
        if destructible {
            w.u32(0)?;
        } else {
            w.f32(-1.0)?;
        }
        w.f32(0.0)?;
        if destructible || ldon {
            w.cstr(dmodel)?;
            w.cstr(dname2)?;
            w.cstr(dstring)?;
            for v in [
                e.DestructibleAppearance,
                e.DestructibleUnk1,
                e.DestructibleID1,
                e.DestructibleID2,
                e.DestructibleID3,
                e.DestructibleID4,
                e.DestructibleUnk2,
                e.DestructibleUnk3,
                e.DestructibleUnk4,
                e.DestructibleUnk5,
                e.DestructibleUnk6,
                e.DestructibleUnk7,
            ] {
                w.u32(v)?;
            }
            w.u8(e.DestructibleUnk8)?;
            w.u32(e.DestructibleUnk9)?;
        }
        if !destructible {
            w.u8(1)?;
            w.u32(e.bodytype as u32)?;
        } else {
            w.u8(0)?;
        }
        for v in [
            e.curHp,
            e.haircolor,
            e.beardcolor,
            e.eyecolor1,
            e.eyecolor2,
            e.hairstyle,
            e.beard,
        ] {
            w.u8(v)?;
        }
        w.u32(e.drakkin_heritage)?;
        w.u32(e.drakkin_tattoo)?;
        w.u32(e.drakkin_details)?;
        w.u8(e.mount_color)?; // equip_chest2 (same byte)
        w.u8(0)?;
        w.u8(0)?;
        w.u8(e.helm)?;
        w.f32(e.size)?;
        w.u8(e.face)?;
        w.f32(e.walkspeed)?;
        w.f32(e.runspeed)?;
        w.u32(e.race)?;
        w.u8(0)?;
        w.u32(e.deity as u32)?;
        if e.NPC != 0 {
            w.u32(0xFFFF_FFFF)?;
            w.u32(0)?;
        } else {
            w.u32(e.guildID)?;
            w.u32(e.guildrank as u32)?;
        }
        for v in [e.class_, 0, e.StandState, e.light, e.flymode] {
            w.u8(v)?;
        }
        w.cstr(last)?;
        w.u32(0)?;
        w.u8(e.guild_show)?;
        w.u8(0)?;
        w.u32(e.petOwnerId)?;
        w.u8(0)?;
        w.u32(e.PlayerState)?;
        w.u32(e.npc_tint_id)?;
        w.u32(0)?;
        w.u32(0)?;
        w.u32(0xffff_ffff)?;
        w.u32(0xffff_ffff)?;
        let eqp = e.equipment.Slot;
        if pc_model {
            let tint = e.equipment_tint.Slot;
            for t in &tint {
                w.u32(t.Color)?;
            }
            for t in &eqp {
                let mut x: rof2::Texture_Struct = zeroed();
                x.Material = t.Material;
                x.Unknown1 = t.Unknown1;
                x.EliteMaterial = t.EliteModel;
                x.HeroForgeModel = t.HerosForgeModel;
                x.Material2 = t.Unknown2;
                w.bytes(pod::bytes(&x))?;
            }
        } else {
            w.skip(20)?;
            w.u32(eqp[7].Material)?; // Primary
            w.skip(16)?;
            w.u32(eqp[8].Material)?; // Secondary
            w.skip(16)?;
        }
        let mut pos: rof2::Spawn_Struct_Position = zeroed();
        pos.set_y(e.y());
        pos.set_deltaZ(e.deltaZ());
        pos.set_deltaX(e.deltaX());
        pos.set_x(e.x());
        pos.set_heading(e.heading());
        pos.set_deltaHeading(e.deltaHeading());
        pos.set_z(e.z());
        pos.set_animation(e.animation());
        pos.set_deltaY(e.deltaY());
        w.bytes(pod::bytes(&pos))?;
        if !title.is_empty() {
            w.cstr(&title)?;
        }
        if !suffix.is_empty() {
            w.cstr(&suffix)?;
        }
        w.skip(8)?;
        w.u8(e.IsMercenary)?;
        w.cstr(b"0000000000000000")?;
        w.u32(0xffff_ffff)?;
        w.u32(0xffff_ffff)?;
        w.skip(29)?;
        o.push((OP_ZoneEntry, w.into_vec()));
    }
    Ok(())
}
