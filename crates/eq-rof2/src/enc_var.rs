//! Variable-length ENCODE handlers.

use super::*;
use crate::buf::{R, cstr_at};
use crate::cereal;

/// Allocation guard for sizes computed from emu fields (the C++ would allocate them blindly).
fn fixed(n: i64) -> Result<W> {
    if !(0..=1 << 24).contains(&n) {
        return Err(Error::Malformed("computed packet size out of range"));
    }
    Ok(W::fixed(n as usize))
}

fn at<T: Pod>(d: &[u8], off: usize) -> Result<T> {
    pod::read_at(d, off)
}

/// OP_BuffCreate and OP_TargetBuffs
pub(super) fn buff_create(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::BuffIcon_Struct;
    let emu: T = pod::read(d)?;
    let sz = (12 + 17 * emu.count as i32).wrapping_add(emu.name_lengths) as u32;
    let mut w = fixed(sz as i64)?;
    w.u32(emu.entity_id)?;
    w.u32(emu.tic_timer as u32)?;
    w.u8(emu.all_buffs)?;
    w.u16(emu.count)?;
    let esz = pod::size::<emu::BuffIconEntry_Struct>();
    for i in 0..emu.count as usize {
        let off = offset_of!(T, entries) + i * esz;
        let e: emu::BuffIconEntry_Struct = at(d, off)?;
        let slot = if emu.r#type == 0 {
            server_to_rof2_buff_slot(e.buff_slot as i32) as u32
        } else {
            e.buff_slot
        };
        w.u32(slot)?;
        w.u32(e.spell_id)?;
        w.u32(e.tics_remaining as u32)?;
        w.u32(e.num_hits)?;
        w.cstr(cstr_at(
            d,
            off + offset_of!(emu::BuffIconEntry_Struct, caster),
        )?)?;
    }
    w.u8(emu.r#type)?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn channel_message(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::ChannelMessage_Struct;
    let emu: T = pod::read(d)?;
    let sender = cstr_at(d, offset_of!(T, sender))?;
    let target = cstr_at(d, offset_of!(T, targetname))?;
    let msg = cstr_at(d, offset_of!(T, message))?; // ServerToRoF2SayLink is identity (77 == 77)
    let mut w = W::fixed(sender.len() + target.len() + msg.len() + 39);
    w.cstr(sender)?;
    w.cstr(target)?;
    w.u32(0)?;
    w.u32(emu.language)?;
    w.u32(emu.chan_num)?;
    w.u32(0)?;
    w.u8(0)?;
    w.u32(emu.skill_in_language)?;
    w.cstr(msg)?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn dz_choose_zone(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::DynamicZoneChooseZone_Struct;
    type En = emu::DynamicZoneChooseZoneEntry_Struct;
    let emu: T = pod::read(d)?;
    let mut w = W::grow();
    w.u32(emu.client_id)?;
    w.u32(emu.count)?;
    for i in 0..emu.count as usize {
        let off = offset_of!(T, choices) + i * pod::size::<En>();
        let e: En = at(d, off)?;
        w.u16(e.dz_zone_id)?;
        w.u16(e.dz_instance_id)?;
        w.u32(e.unknown_id1)?;
        w.u32(e.dz_type)?;
        w.u32(e.unknown_id2)?;
        w.cstr(cstr_at(d, off + offset_of!(En, description))?)?;
        w.cstr(cstr_at(d, off + offset_of!(En, leader_name))?)?;
    }
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn dz_lockout_timers(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::ExpeditionLockoutTimers_Struct;
    type En = emu::ExpeditionLockoutTimerEntry_Struct;
    let emu: T = pod::read(d)?;
    let mut w = W::grow();
    w.u32(emu.client_id)?;
    w.u32(emu.count)?;
    for i in 0..emu.count as usize {
        let off = offset_of!(T, timers) + i * pod::size::<En>();
        let e: En = at(d, off)?;
        w.cstr(cstr_at(d, off + offset_of!(En, expedition_name))?)?;
        w.u32(e.seconds_remaining)?;
        w.i32(e.event_type)?;
        w.cstr(cstr_at(d, off + offset_of!(En, event_name))?)?;
    }
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn dz_member_list(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::DynamicZoneMemberList_Struct;
    type En = emu::DynamicZoneMemberEntry_Struct;
    let emu: T = pod::read(d)?;
    let mut w = W::grow();
    w.u32(emu.client_id)?;
    w.u32(emu.member_count)?;
    for i in 0..emu.member_count as usize {
        let off = offset_of!(T, members) + i * pod::size::<En>();
        let e: En = at(d, off)?;
        w.cstr(cstr_at(d, off + offset_of!(En, name))?)?;
        w.u8(e.online_status)?;
    }
    o.push((op, w.into_vec()));
    Ok(())
}

/// Forwards to OP_DzMemberList only for a single-member update; otherwise nothing is sent.
pub(super) fn dz_member_list_status(ctx: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::DynamicZoneMemberList_Struct = pod::read(d)?;
    if emu.member_count == 1 {
        dz_member_list(ctx, op, d, o)?;
    }
    Ok(())
}

pub(super) fn emote(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    // `Handle_OP_Emote` sends the packet at its real length (type, name and text, not a whole 1028 byte
    // Emote_Struct), and ENCODE(OP_Emote) reads the text as a C string: no full struct is required
    let ty = d.get(..4).ok_or(Error::Short {
        need: 4,
        got: d.len(),
    })?;
    let ty = u32::from_le_bytes([ty[0], ty[1], ty[2], ty[3]]);
    let msg = cstr_at(d, offset_of!(emu::Emote_Struct, message))?;
    let mut w = W::fixed(msg.len() + 5);
    w.u32(ty)?;
    w.cstr(msg)?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn formatted_message(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::FormattedMessage_Struct;
    let emu: T = pod::read(d)?;
    let mut msgs = vec![];
    let mut r = R::at(d, pod::size::<T>());
    for _ in 0..9 {
        if *d
            .get(r.pos)
            .ok_or(Error::Malformed("unterminated message list"))?
            == 0
        {
            break;
        }
        msgs.push(r.cstr()?);
    }
    let total: usize = msgs.iter().map(|m| m.len() + 1).sum();
    let mut w = W::fixed(pod::size::<T>() + total + 1);
    w.u32(emu.unknown0)?;
    w.u32(emu.string_id)?;
    w.u32(emu.r#type)?;
    for m in msgs {
        w.cstr(m)?;
    }
    w.u8(0)?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn ground_spawn(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::Object_Struct;
    let emu: T = pod::read(d)?;
    let name = cstr_at(d, offset_of!(T, object_name))?;
    let mut w = W::fixed(name.len() + pod::size::<T>() - 1);
    w.u32(emu.drop_id)?;
    w.cstr(name)?;
    w.u16(emu.zone_id)?;
    w.u16(emu.zone_instance)?;
    w.u32(emu.drop_id)?;
    w.u32(0)?;
    w.f32(emu.heading)?;
    w.f32(emu.tilt_x)?;
    w.f32(emu.tilt_y)?;
    let size = emu.size;
    w.f32(if size != 0.0 && size < 5000.0 {
        size / 100.0
    } else {
        1.0
    })?;
    w.f32(emu.y)?;
    w.f32(emu.x)?;
    w.f32(emu.z)?;
    w.u32(emu.object_type)?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn group_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type GJ = emu::GroupJoin_Struct;
    type GU = emu::GroupUpdate2_Struct;
    let action: u32 = pod::read(d)?;
    let gg_size = pod::size::<rof2::GroupGeneric_Struct>();
    let glaa_size = pod::size::<emu::GroupLeadershipAAUpdate_Struct>();
    if action == ec::groupActLeave as u32 || action == ec::groupActDisband as u32 {
        let you = cstr_at(d, offset_of!(GJ, yourname))?;
        let member = cstr_at(d, offset_of!(GJ, membername))?;
        let mut gg = vec![0u8; gg_size];
        memcpy(&mut gg[0..64], d, offset_of!(GJ, yourname))?;
        memcpy(&mut gg[64..128], d, offset_of!(GJ, membername))?;
        if action == ec::groupActDisband as u32 || you == member {
            o.push((OP_GroupDisbandYou, gg));
            o.push((OP_GroupLeadershipAAUpdate, vec![0; glaa_size]));
        } else {
            o.push((OP_GroupDisbandOther, gg));
        }
        return Ok(());
    }
    if d.len() == pod::size::<GU>() {
        let gu: GU = pod::read(d)?;
        let leader = cstr_at(d, offset_of!(GU, leadersname))?;
        let you = cstr_at(d, offset_of!(GU, yourname))?;
        let members: Vec<&[u8]> = (0..5)
            .map(|i| cstr_at(d, offset_of!(GU, membername) + i * 64))
            .collect::<Result<_>>()?;
        let present: Vec<&[u8]> = (0..5)
            .filter(|&i| gu.membername[i][0] != 0)
            .map(|i| members[i])
            .collect();
        let len = 8
            + leader.len()
            + 1
            + 22
            + you.len()
            + 1
            + present.iter().map(|m| 22 + m.len() + 1).sum::<usize>();
        let mut w = W::fixed(len);
        w.u32(0)?;
        w.u32(1 + present.len() as u32)?;
        w.cstr(leader)?;
        let member = |w: &mut W, idx: u32, name: &[u8], level: u32| -> Result<()> {
            w.u32(idx)?;
            w.cstr(name)?;
            w.u16(0)?;
            w.u8(0)?;
            w.u32(level)?;
            w.bytes(&[0, 0, 0])?;
            w.u32(0)?;
            w.u32(0)
        };
        member(&mut w, 0, you, 0x46)?;
        for (n, m) in present.iter().enumerate() {
            member(&mut w, n as u32 + 1, m, 0x41)?;
        }
        o.push((OP_GroupUpdateB, w.into_vec()));
        let mut gl: emu::GroupLeadershipAAUpdate_Struct = zeroed();
        gl.NPCMarkerID = gu.NPCMarkerID;
        gl.LeaderAAs = gu.leader_aas;
        push(o, OP_GroupLeadershipAAUpdate, &gl);
        return Ok(());
    }
    let emu: GJ = exact(op, d)?;
    let mut eq: rof2::GroupJoin_Struct = zeroed();
    eq.membername = emu.membername;
    let mut gl: emu::GroupLeadershipAAUpdate_Struct = zeroed();
    gl.NPCMarkerID = emu.NPCMarkerID;
    gl.LeaderAAs = emu.leader_aas;
    push(o, op, &eq);
    push(o, OP_GroupLeadershipAAUpdate, &gl);
    Ok(())
}

pub(super) fn guild_bank(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let mut r = R::new(d);
    let mut out = W::fixed(d.len() + 4);
    match r.u32()? {
        10 => {
            out.u32(9)?;
            out.u32(r.u32()?)?;
            out.u32(0)?;
        }
        5 => {
            out.u32(4)?;
            out.u32(r.u32()?)?;
            out.u32(0)?;
            out.u32(r.u32()?)?;
        }
        1 => {
            type T = emu::GuildBankItemUpdate_Struct;
            let emu: T = pod::read(d)?;
            let mut eq: rof2::GuildBankItemUpdate_Struct = zeroed();
            eq.action = 0;
            cp!(
                eq,
                emu,
                display,
                slot_id,
                area,
                item_id,
                icon_id,
                quantity,
                permissions,
                allow_merge,
                is_useable
            );
            out_str!(eq, d, T, item_name);
            out_str!(eq, d, T, donator);
            out_str!(eq, d, T, who_for);
            // eq is overlaid on the zeroed out buffer; bytes beyond the struct stay 0
            let n = pod::size::<rof2::GuildBankItemUpdate_Struct>();
            out.b
                .get_mut(..n)
                .ok_or(Error::Overflow {
                    need: n,
                    cap: d.len() + 4,
                })?
                .copy_from_slice(pod::bytes(&eq));
        }
        _ => {}
    }
    o.push((op, out.into_vec()));
    Ok(())
}

pub(super) fn guild_member_list(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::Internal_GuildMembers_Struct;
    type En = emu::Internal_GuildMemberEntry_Struct;
    let emu: T = pod::read(d)?;
    let pname = cstr_at(d, offset_of!(T, player_name))?;
    let len = crate::consts::rof2::size::GuildMembers_Struct as i64
        + pname.len() as i64
        + emu.count as i64 * pod::size::<rof2::GuildMemberEntry_Struct>() as i64
        + emu.name_length as i64
        + emu.note_length as i64;
    let mut w = fixed(len as u32 as i64)?;
    w.cstr(pname)?;
    w.skip(4)?;
    w.bytes(&emu.count.to_be_bytes())?;
    if emu.count > 0 {
        let esz = pod::size::<En>();
        let hdr = pod::size::<T>();
        let mut names = R::at(d, hdr + emu.count as usize * esz);
        let mut notes = R::at(d, names.pos + emu.name_length as usize + emu.count as usize);
        for r in 0..emu.count as usize {
            let e: En = at(d, hdr + r * esz)?;
            w.cstr(names.cstr()?)?;
            for v in [
                e.level,
                e.banker,
                e.class_,
                e.rank,
                e.time_last_on,
                e.tribute_enable,
                0,
                e.total_tribute,
                e.last_tribute,
                1,
            ] {
                w.bytes(&v.to_be_bytes())?;
            }
            w.cstr(notes.cstr()?)?;
            w.u16(0)?;
            w.bytes(&e.zone_id.to_be_bytes())?;
            w.bytes(&1u32.to_be_bytes())?;
            w.u32(0)?;
        }
    }
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn guilds_list(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let mut a = cereal::In::new(d);
    a.raw(64)?;
    let no_of_guilds = a.u32()?;
    let string_length = a.u32()?;
    let n = a.len(12)?;
    let mut guilds = Vec::with_capacity(n);
    for _ in 0..n {
        guilds.push((a.u32()?, a.string()?));
    }
    let size = 64 + 4 + guilds.len() as i64 * 4 + string_length as i64;
    let mut w = fixed(size)?;
    w.skip(64)?;
    w.u32(no_of_guilds)?;
    for (id, name) in &guilds {
        if *id < rc::constants::MAX_GUILD_ID {
            w.u32(*id)?;
            // strn0cpy(buf, name, len + 1): stops at an embedded NUL but advances len + 1
            let start = w.pos;
            w.skip(name.len() + 1)?;
            let mut tmp = vec![0u8; name.len() + 1];
            buf::strncpy_from(&mut tmp, name);
            w.overwrite(start, &tmp)?;
        }
    }
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn mercenary_data_response(
    _: &Context,
    _op: EmuOp,
    d: &[u8],
    o: &mut Out,
) -> Result<()> {
    type T = emu::MercenaryMerchantList_Struct;
    type En = emu::MercenaryListEntry_Struct;
    let emu: T = pod::read(d)?;
    let esz = pod::size::<En>();
    let entry = |r: usize| -> Result<En> { at(d, offset_of!(T, Mercs) + r * esz) };
    let stance_sz = crate::structs_extra::MERCENARY_STANCE as i64;
    let mut size = rs_size(crate::consts::rof2::size::MercenaryMerchantList_Struct) - 4
        + emu.MercTypeCount as i64 * 4;
    size += (rs_size(crate::consts::rof2::size::MercenaryListEntry_Struct) - stance_sz)
        * emu.MercCount as i64;
    for r in 0..emu.MercCount as usize {
        size += stance_sz * entry(r)?.StanceCount as i64;
    }
    let mut w = fixed(size as i32 as i64)?;
    w.u32(emu.MercTypeCount)?;
    for r in 0..emu.MercTypeCount as usize {
        w.u32(at(d, offset_of!(T, MercGrades) + r * 4)?)?;
    }
    w.u32(emu.MercCount)?;
    for r in 0..emu.MercCount as usize {
        let m = entry(r)?;
        for v in [
            m.MercID,
            m.MercType,
            m.MercSubType,
            m.PurchaseCost,
            m.UpkeepCost,
            m.Status,
            m.AltCurrencyCost,
            m.AltCurrencyUpkeep,
            m.AltCurrencyType,
        ] {
            w.u32(v)?;
        }
        w.u8(m.MercUnk01)?;
        w.i32(m.TimeLeft)?;
        w.u32(m.MerchantSlot)?;
        w.u32(m.MercUnk02)?;
        w.u32(m.StanceCount)?;
        w.u32(m.MercUnk03 as u32)?;
        w.u8(m.MercUnk04)?;
        w.u8(0)?;
        let base = offset_of!(T, Mercs) + r * esz + offset_of!(En, Stances);
        for k in 0..m.StanceCount as usize {
            let s: emu::MercenaryStance_Struct = at(d, base + k * 8)?;
            w.u32(s.StanceIndex)?;
            w.u32(s.Stance)?;
        }
    }
    o.push((OP_MercenaryDataResponse, w.into_vec()));
    Ok(())
}

fn rs_size(v: u64) -> i64 {
    v as i64
}

pub(super) fn mercenary_data_update(_: &Context, _op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::MercenaryDataUpdate_Struct;
    type En = emu::MercenaryData_Struct;
    // only the head: the "no mercenary" packet is the 12 bytes of NoMercenaryHired_Struct
    let (status, count): (i32, u32) = (at(d, 0)?, at(d, 4)?);
    let esz = pod::size::<En>();
    let off = |r: usize| offset_of!(T, MercData) + r * esz;
    let stance_sz = crate::structs_extra::MERCENARY_STANCE as u32;
    let mut w;
    if status >= 0 {
        // per merc: the struct minus Stances[1] and MercUnk05, plus the real stances and name;
        // MercUnk05 is one trailing u32 after all mercs
        let mut size = rs_size(crate::consts::rof2::size::MercenaryDataUpdate_Struct) as u32;
        for r in 0..count as usize {
            let m: En = at(d, off(r))?;
            size = size.wrapping_add(
                crate::consts::rof2::size::MercenaryData_Struct as u32 - stance_sz - 4,
            );
            size = size.wrapping_add(stance_sz.wrapping_mul(m.StanceCount));
            size = size.wrapping_add(cstr_at(d, off(r) + offset_of!(En, MercName))?.len() as u32);
        }
        size = size.wrapping_add(4);
        w = fixed(size as i64)?;
        w.i32(status)?;
        w.u32(count)?;
        for r in 0..count as usize {
            let m: En = at(d, off(r))?;
            for v in [
                m.MercID,
                m.MercType,
                m.MercSubType,
                m.PurchaseCost,
                m.UpkeepCost,
                m.Status,
                m.AltCurrencyCost,
                m.AltCurrencyUpkeep,
                m.AltCurrencyType,
            ] {
                w.u32(v)?;
            }
            w.u8(m.MercUnk01)?;
            w.i32(m.TimeLeft)?;
            w.u32(m.MerchantSlot)?;
            w.u32(m.MercUnk02)?;
            w.u32(m.StanceCount)?;
            w.i32(m.MercUnk03)?;
            w.u8(m.MercUnk04)?;
            w.cstr(cstr_at(d, off(r) + offset_of!(En, MercName))?)?;
            let base = off(r) + offset_of!(En, Stances);
            for k in 0..m.StanceCount as usize {
                let s: emu::MercenaryStance_Struct = at(d, base + k * 8)?;
                w.u32(s.StanceIndex)?;
                w.u32(s.Stance)?;
            }
        }
        let first: En = at(d, off(0))?;
        w.u32(first.MercUnk05)?;
    } else {
        w = W::fixed(crate::consts::rof2::size::NoMercenaryHired_Struct as usize);
        w.i32(status)?;
        w.u32(count)?;
        w.u32(1)?;
    }
    o.push((OP_MercenaryDataUpdate, w.into_vec()));
    Ok(())
}

pub(super) fn pet_buff_window(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let emu: emu::PetBuff_Struct = pod::read(d)?;
    let mut w = fixed(12 + 17 * emu.buffcount as u32 as i64)?;
    w.u32(emu.petid)?;
    w.u32(0)?;
    w.u8(1)?;
    w.u16(emu.buffcount as u16)?;
    let (ids, tics) = (emu.spellid, emu.ticsremaining);
    for i in 0..ec::PET_BUFF_COUNT as usize {
        if ids[i] != 0 {
            w.u32(i as u32)?;
            w.u32(ids[i])?;
            w.u32(tics[i] as u32)?;
            w.u32(0)?;
            w.u8(0)?;
        }
    }
    w.u8(0)?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn raid_join(_: &Context, _op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::RaidCreate_Struct;
    let _: T = pod::read(d)?;
    let mut g: rof2::RaidGeneral_Struct = zeroed();
    g.action = ec::raidCreate as u32;
    g.parameter = ec::RaidCommandAcceptInvite as u32;
    buf::strn0cpy(chars_mut(&mut g.leader_name), d, offset_of!(T, leader_name))?;
    buf::strn0cpy(chars_mut(&mut g.player_name), d, offset_of!(T, leader_name))?;
    push(o, OP_RaidUpdate, &g);
    Ok(())
}

pub(super) fn raid_update(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let action: u32 = pod::read(d)?;
    match action as i32 {
        ec::raidAdd => {
            type T = emu::RaidAddMember_Struct;
            let emu: T = pod::read(d)?;
            let mut eq: rof2::RaidAddMember_Struct = zeroed();
            cp!(eq, emu, raidGen.action, raidGen.parameter);
            out_str!(eq, d, T, raidGen.leader_name);
            out_str!(eq, d, T, raidGen.player_name);
            cp!(eq, emu, _class, level, isGroupLeader);
            eq.flags = emu.flags;
            push(o, OP_RaidUpdate, &eq);
        }
        ec::raidSetMotd => {
            type T = emu::RaidMOTD_Struct;
            let emu: T = pod::read(d)?;
            let mut eq: rof2::RaidMOTD_Struct = zeroed();
            eq.general.action = emu.general.action;
            out_str!(eq, d, T, general.player_name);
            out_str!(eq, d, T, general.leader_name);
            out_str!(eq, d, T, motd);
            push(o, OP_RaidUpdate, &eq);
        }
        ec::raidSetLeaderAbilities | ec::raidMakeLeader => {
            type T = emu::RaidLeadershipUpdate_Struct;
            let emu: T = pod::read(d)?;
            let mut eq: rof2::RaidLeadershipUpdate_Struct = zeroed();
            eq.action = emu.action;
            out_str!(eq, d, T, player_name);
            out_str!(eq, d, T, leader_name);
            eq.raid = pod::read(pod::bytes(&emu.raid))?;
            push(o, OP_RaidUpdate, &eq);
        }
        ec::raidSetNote => {
            type T = emu::RaidNote_Struct;
            let emu: T = pod::read(d)?;
            let mut eq: rof2::RaidNote_Struct = zeroed();
            eq.general.action = emu.general.action;
            out_str!(eq, d, T, general.leader_name);
            out_str!(eq, d, T, general.player_name);
            out_str!(eq, d, T, note);
            push(o, OP_RaidUpdate, &eq);
        }
        ec::raidNoRaid => o.push((op, d.to_vec())),
        _ => {
            type T = emu::RaidGeneral_Struct;
            let emu: T = pod::read(d)?;
            let mut eq: rof2::RaidGeneral_Struct = zeroed();
            cp!(eq, emu, action, parameter);
            out_str!(eq, d, T, leader_name);
            out_str!(eq, d, T, player_name);
            push(o, OP_RaidUpdate, &eq);
        }
    }
    Ok(())
}

pub(super) fn send_aa_table(_: &Context, _op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::AARankInfo_Struct;
    let emu: T = pod::read(d)?;
    let hdr = pod::size::<T>();
    let (effects, prereqs) = (emu.total_effects as i32, emu.total_prereqs as i32);
    let prereq_size = if emu.total_prereqs > 1 {
        (emu.total_prereqs - 1) as i64 * 8
    } else {
        0
    };
    let size = crate::consts::rof2::size::SendAA_Struct as i64
        + (emu.total_effects as i64 * crate::consts::rof2::size::AA_Ability as i64)
        + prereq_size;
    let mut w = fixed(size as u32 as i64)?;
    let mut r = R::at(d, hdr + (emu.total_effects as usize).wrapping_mul(16));
    let (mut skill, mut points) = (vec![], vec![]);
    for _ in 0..prereqs.max(0) {
        skill.push(r.u32()?);
        points.push(r.u32()?);
    }
    w.u32(emu.id)?;
    w.u8(1)?;
    for v in [
        emu.upper_hotkey_sid,
        emu.lower_hotkey_sid,
        emu.title_sid,
        emu.desc_sid,
        emu.level_req,
        emu.cost,
    ] {
        w.i32(v)?;
    }
    w.u32(emu.seq)?;
    w.u32(emu.current_level)?;
    if emu.total_prereqs != 0 {
        w.u32(emu.total_prereqs)?;
        for s in &skill {
            w.u32(*s)?;
        }
        w.u32(emu.total_prereqs)?;
        for p in &points {
            w.u32(*p)?;
        }
    } else {
        for v in [1, 0, 1, 0] {
            w.u32(v)?;
        }
    }
    w.i32(emu.r#type as i32)?;
    w.i32(emu.spell)?;
    w.i32(1)?;
    for v in [
        emu.spell_type,
        emu.spell_refresh,
        emu.classes,
        emu.max_level,
        emu.prev_id,
        emu.next_id,
        emu.total_cost,
    ] {
        w.i32(v)?;
    }
    w.u8(0)?;
    w.u8(emu.grant_only)?;
    w.u8(0)?;
    w.u32(emu.charges)?;
    w.i32(emu.expansion)?;
    w.i32(emu.category)?;
    w.bytes(&[0; 4])?;
    w.u32(emu.total_effects)?;
    let mut r = R::at(d, hdr);
    for _ in 0..effects.max(0) {
        for _ in 0..4 {
            w.u32(r.u32()?)?;
        }
    }
    o.push((OP_SendAATable, w.into_vec()));
    Ok(())
}

pub(super) fn send_zonepoints(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::ZonePoints;
    let emu: T = pod::read(d)?;
    let esz = pod::size::<rof2::ZonePoint_Entry>();
    let hdr = pod::size::<rof2::ZonePoints>();
    let mut out = fixed(hdr as i64 + esz as i64 * (emu.count as i64 + 1))?.into_vec();
    out[..4].copy_from_slice(&emu.count.to_le_bytes());
    for i in 0..emu.count as usize {
        let s: emu::ZonePoint_Entry = at(
            d,
            offset_of!(T, zpe) + i * pod::size::<emu::ZonePoint_Entry>(),
        )?;
        let mut e: rof2::ZonePoint_Entry = zeroed();
        cp!(e, s, iterator, x, y, z, heading, zoneid, zoneinstance);
        pod::write_at(&mut out, hdr + i * esz, &e)?;
    }
    o.push((op, out));
    Ok(())
}

pub(super) fn spawn_door(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let n = d.len() / pod::size::<emu::Door_Struct>();
    let mut out = Vec::with_capacity(n * pod::size::<rof2::Door_Struct>());
    for r in 0..n {
        let off = r * pod::size::<emu::Door_Struct>();
        let s: emu::Door_Struct = at(d, off)?;
        let mut e: rof2::Door_Struct = zeroed();
        buf::strncpy(chars_mut(&mut e.name), d, off)?;
        cp!(
            e,
            s,
            xPos,
            yPos,
            zPos,
            heading,
            incline,
            size,
            doorId,
            opentype,
            state_at_spawn,
            invert_state,
            door_param
        );
        (e.unknown0081, e.unknown0083) = (1, 1);
        out.extend_from_slice(pod::bytes(&e));
    }
    o.push((op, out));
    Ok(())
}

pub(super) fn special_mesg(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let mut r = R::new(d);
    let mut w = W::grow();
    for _ in 0..3 {
        w.u8(r.u8()?)?;
    }
    w.u32(r.u32()?)?;
    w.u32(r.u32()?)?;
    w.cstr(r.cstr()?)?;
    for _ in 0..3 {
        w.u32(r.u32()?)?;
    }
    w.cstr(r.cstr()?)?;
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn task_description(ctx: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    use crate::consts::eq::size as es;
    let mut d = d.to_vec();
    let mut r = R::at(&d, es::TaskDescriptionHeader_Struct as usize);
    r.cstr()?; // title
    let start_off = r.pos + offset_of!(emu::TaskDescriptionData1_Struct, StartTime);
    r.skip(es::TaskDescriptionData1_Struct as usize)?;
    r.cstr()?; // description
    r.skip(es::TaskDescriptionData2_Struct as usize)?;
    r.cstr()?; // reward
    let prefix = r.pos;
    let link = r.cstr()?.to_vec();
    let trailer = r.take(es::TaskDescriptionTrailer_Struct as usize)?.to_vec();
    // RoF2 has elapsed time here rather than start time
    let start: u32 = pod::read_at(&d, start_off)?;
    let elapsed = ctx.now.wrapping_sub(start as i64) as u32;
    d[start_off..start_off + 4].copy_from_slice(&elapsed.to_le_bytes());
    let mut out = d[..prefix].to_vec();
    out.extend_from_slice(&link);
    out.push(0);
    out.extend_from_slice(&trailer);
    o.push((op, out));
    Ok(())
}

pub(super) fn task_history_reply(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    let mut r = R::at(d, 4);
    let count = r.u32()?;
    let mut size: u32 = 8;
    for _ in 0..count {
        r.u32()?;
        let t1 = r.cstr()?.len() as u32;
        let t2 = r.cstr()?.len() as u32;
        r.skip(12)?;
        let zone = r.u32()? as i32;
        r.u32()?;
        let t3 = r.cstr()?.len() as u32;
        let zn = zone.to_string().len() as u32;
        size = size.wrapping_add(24 + t1 + 1 + t2 + t3 + 1 + 7 + zn * 2);
    }
    let mut w = fixed(size as i64)?;
    let mut r = R::new(d);
    w.u32(r.u32()?)?;
    w.u32(r.u32()?)?;
    for _ in 0..count {
        w.u32(r.u32()?)?;
        w.cstr(r.cstr()?)?;
        let t2 = r.cstr()?;
        w.u32(t2.len() as u32)?;
        w.bytes(t2)?;
        w.u32(r.u32()?)?; // goal count
        r.skip(8)?;
        let zone = r.u32()? as i32;
        r.u32()?;
        let zn = zone.to_string();
        w.u32(2)?;
        w.bytes(b"-1")?;
        w.u32(2)?;
        w.bytes(b"-1")?;
        w.cstr(zn.as_bytes())?;
        w.u32(0)?;
        w.cstr(r.cstr()?)?;
        w.u8(b'1')?;
        w.cstr(zn.as_bytes())?;
    }
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn track(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::Track_Struct;
    let sz = pod::size::<T>();
    let n = d.len() / sz;
    if n == 0 || !d.len().is_multiple_of(sz) {
        return Err(Error::BadSize {
            op,
            got: d.len(),
            want: sz,
        });
    }
    let mut w = W::grow();
    w.u16(n as u16)?;
    for i in 0..n {
        let e: T = at(d, i * sz)?;
        w.u32(e.entityid)?;
        w.f32(e.distance)?;
        w.u8(e.level)?;
        w.u8(e.is_npc)?;
        w.cstr(cstr_at(d, i * sz + offset_of!(T, name))?)?;
        w.u8(e.is_pet)?;
        w.u8(e.is_merc)?;
    }
    o.push((op, w.into_vec()));
    Ok(())
}

pub(super) fn tribute_info(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::TributeAbility_Struct;
    let emu: T = atleast(op, d)?;
    let name = cstr_at(d, offset_of!(T, name))?;
    let mut eq: rof2::TributeAbility_Struct = zeroed();
    cp!(eq, emu, tribute_id, tier_count);
    for i in 0..ec::MAX_TRIBUTE_TIERS as usize {
        let (s, mut t) = (emu.tiers[i], eq.tiers[i]);
        cp!(t, s, level, tribute_item_id, cost);
        eq.tiers[i] = t;
    }
    let mut out = pod::to_vec(&eq);
    out.extend_from_slice(name);
    out.push(0);
    o.push((op, out));
    Ok(())
}

pub(super) fn vet_rewards_available(_: &Context, _op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::InternalVeteranReward;
    type It = emu::InternalVeteranRewardItem;
    let rsz = pod::size::<T>();
    let isz = pod::size::<It>();
    let count = d.len() / rsz;
    let name_at =
        |r: usize, j: usize| r * rsz + offset_of!(T, items) + j * isz + offset_of!(It, item_name);
    let mut lens = vec![];
    for r in 0..count {
        let v: T = at(d, r * rsz)?;
        for j in 0..v.claim_count as usize {
            let off = name_at(r, j);
            let s = d.get(off..).ok_or(Error::Short {
                need: off,
                got: d.len(),
            })?;
            let n = s
                .iter()
                .take(63)
                .position(|&c| c == 0)
                .unwrap_or(63.min(s.len()));
            if n > 0 {
                lens.push(n);
            }
        }
    }
    let size = lens.iter().sum::<usize>()
        + crate::consts::rof2::size::VeteranReward as usize
        + crate::consts::rof2::size::VeteranRewardEntry as usize * count
        + crate::consts::rof2::size::VeteranRewardItem as usize * lens.len();
    let mut w = W::fixed(size);
    w.u32(count as u32)?;
    let mut it = lens.iter();
    for r in 0..count {
        let v: T = at(d, r * rsz)?;
        w.u32(v.claim_id)?;
        w.u32(v.number_available)?;
        w.u32(v.claim_count)?;
        w.u8(1)?;
        for j in 0..v.claim_count as usize {
            // the C++ asserts the name list and items line up (assert is compiled out)
            let n = *it
                .next()
                .ok_or(Error::Malformed("veteran reward with an empty item name"))?;
            let item: It = at(d, r * rsz + offset_of!(T, items) + j * isz)?;
            w.u32(n as u32)?;
            let off = name_at(r, j);
            w.bytes(d.get(off..off + n).ok_or(Error::Short {
                need: off + n,
                got: d.len(),
            })?)?;
            w.u32(item.item_id)?;
            w.u32(item.charges)?;
        }
    }
    o.push((OP_VetRewardsAvaliable, w.into_vec()));
    Ok(())
}

pub(super) fn who_all_response(_: &Context, _op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::WhoAllReturnStruct;
    let mut hdr: T = pod::read(d)?;
    let count = hdr.playercount as i32;
    let size = d.len() as i64 + count as i64 * 4;
    let mut w = fixed(size)?;
    hdr.unknown44[0] = count as u32;
    hdr.unknown52 = 0;
    w.bytes(pod::bytes(&hdr))?;
    let mut r = R::at(d, pod::size::<T>());
    let name = |r: &mut R| -> Result<Vec<u8>> {
        let s = r.cstr()?;
        if s.len() >= 64 {
            return Err(Error::Malformed("who name overflows char[64]"));
        }
        Ok(s.to_vec())
    };
    for _ in 0..count.max(0) {
        w.u32(r.u32()?)?;
        r.skip(4)?;
        w.u32(0)?;
        w.u32(0xffff_ffff)?;
        w.cstr(&name(&mut r)?)?;
        w.u32(r.u32()?)?;
        w.cstr(&name(&mut r)?)?;
        for _ in 0..7 {
            w.u32(r.u32()?)?;
        }
        w.cstr(&name(&mut r)?)?;
        w.u32(r.u32()?)?;
    }
    o.push((OP_WhoAllResponse, w.into_vec()));
    Ok(())
}

pub(super) fn zone_player_to_bind(_: &Context, op: EmuOp, d: &[u8], o: &mut Out) -> Result<()> {
    type T = emu::ZonePlayerToBind_Struct;
    let emu: T = pod::read(d)?;
    let name = cstr_at(d, offset_of!(T, zone_name))?;
    let mut w = W::fixed(crate::consts::rof2::size::ZonePlayerToBind_Struct as usize + name.len());
    w.u16(emu.bind_zone_id)?;
    w.u16(emu.bind_instance_id)?;
    w.f32(emu.x)?;
    w.f32(emu.y)?;
    w.f32(emu.z)?;
    w.f32(emu.heading)?;
    w.cstr(name)?;
    w.u8(1)?;
    w.u32(0)?;
    w.u32(0)?;
    w.u32(0)?;
    o.push((op, w.into_vec()));
    Ok(())
}
