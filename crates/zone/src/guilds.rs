#![allow(clippy::collapsible_if, clippy::manual_range_contains)]
//! Guild management for zone (zone/guild.cpp, zone/guild_mgr.cpp, common/guild_base.cpp).
//! Handles guild loading, rank permissions, member management, invite/accept/remove/promote/demote,
//! MOTD, packet generation (OP_GuildsList, OP_GuildMemberList, OP_GuildMOTD, OP_GuildUpdate),
//! and world servertalk synchronization.

use std::collections::{BTreeMap, HashMap};

use eq_rof2::EmuOp;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::{Internal_GuildMemberEntry_Struct, Internal_GuildMembers_Struct};

use crate::db::{Db, cell};
use crate::pod::{self, strcpy, to_vec, zeroed};

crate::pod::pod!(Internal_GuildMembers_Struct {
    player_name,
    count,
    name_length,
    note_length,
    member
});
crate::pod::pod!(Internal_GuildMemberEntry_Struct {
    level,
    banker,
    class_,
    rank,
    time_last_on,
    tribute_enable,
    total_tribute,
    last_tribute,
    zoneinstance,
    zone_id,
    online
});

pub const GUILD_NONE: u32 = 0xFFFF_FFFF;

/// Whether `actor` may put someone at rank `new`: a real rank strictly below the actor's own, for
/// someone who is strictly below the actor now (upstream takes any rank from the packet).
pub fn may_set_rank(actor: u8, target_current: u8, new: u8) -> bool {
    (GUILD_LEADER..=GUILD_RECRUIT).contains(&new) && new > actor && target_current > actor
}

/// The rank of a demotion packet: a real one below the rank the member has (upstream only refuses one past Recruit)
pub fn demoted_rank(current: u8, new: u32) -> Option<u8> {
    let new = u8::try_from(new).ok()?;
    (new > current && new <= GUILD_RECRUIT).then_some(new)
}

pub const GUILD_RANK_NONE: u8 = 0;
pub const GUILD_LEADER: u8 = 1;
pub const GUILD_SENIOR_OFFICER: u8 = 2;
pub const GUILD_OFFICER: u8 = 3;
pub const GUILD_SENIOR_MEMBER: u8 = 4;
pub const GUILD_MEMBER: u8 = 5;
pub const GUILD_JUNIOR_MEMBER: u8 = 6;
pub const GUILD_INITIATE: u8 = 7;
pub const GUILD_RECRUIT: u8 = 8;
pub const GUILD_MAX_RANK: u8 = 8;

pub const GUILD_MAX_FUNCTIONS: u32 = 30;
pub const GUILD_INVITE_ACCEPT: u32 = 1;
pub const GUILD_INVITE_DECLINE: u32 = 9;

pub const MAX_GUILD_ID: u32 = 50_000;

// Actions from common/guilds.h (GuildAction)
pub const GUILD_ACTION_BANNER_CHANGE: u32 = 1;
pub const GUILD_ACTION_BANNER_PLANT: u32 = 2;
pub const GUILD_ACTION_BANNER_REMOVE: u32 = 3;
pub const GUILD_ACTION_DISPLAY_GUILD_NAME: u32 = 4;
pub const GUILD_ACTION_RANKS_CHANGE_PERMISSIONS: u32 = 5;
pub const GUILD_ACTION_RANKS_CHANGE_RANK_NAMES: u32 = 6;
pub const GUILD_ACTION_MEMBERS_INVITE: u32 = 7;
pub const GUILD_ACTION_MEMBERS_PROMOTE: u32 = 8;
pub const GUILD_ACTION_MEMBERS_DEMOTE: u32 = 9;
pub const GUILD_ACTION_MEMBERS_REMOVE: u32 = 10;
pub const GUILD_ACTION_EDIT_RECRUITING_SETTINGS: u32 = 11;
pub const GUILD_ACTION_EDIT_PUBLIC_NOTES: u32 = 12;
pub const GUILD_ACTION_BANK_DEPOSIT_ITEMS: u32 = 13;
pub const GUILD_ACTION_BANK_WITHDRAW_ITEMS: u32 = 14;
pub const GUILD_ACTION_BANK_VIEW_ITEMS: u32 = 15;
pub const GUILD_ACTION_BANK_PROMOTE_ITEMS: u32 = 16;
pub const GUILD_ACTION_BANK_CHANGE_ITEM_PERMISSIONS: u32 = 17;
pub const GUILD_ACTION_CHANGE_THE_MOTD: u32 = 18;
pub const GUILD_ACTION_GUILD_CHAT_SEE: u32 = 19;
pub const GUILD_ACTION_GUILD_CHAT_SPEAK_IN: u32 = 20;
pub const GUILD_ACTION_SEND_THE_WHOLE_GUILD_E_MAIL: u32 = 21;
pub const GUILD_ACTION_TRIBUTE_CHANGE_FOR_OTHERS: u32 = 22;
pub const GUILD_ACTION_TRIBUTE_CHANGE_ACTIVE_BENEFIT: u32 = 23;
pub const GUILD_ACTION_TROPHY_TRIBUTE_CHANGE_FOR_OTHERS: u32 = 24;
pub const GUILD_ACTION_TROPHY_TRIBUTE_CHANGE_ACTIVE_BENEFIT: u32 = 25;
pub const GUILD_ACTION_MEMBERS_CHANGE_ALT_FLAG_FOR_OTHER: u32 = 26;
pub const GUILD_ACTION_REAL_ESTATE_GUILD_PLOT_BUY: u32 = 27;
pub const GUILD_ACTION_REAL_ESTATE_GUILD_PLOT_SELL: u32 = 28;
pub const GUILD_ACTION_REAL_ESTATE_MODIFY_TROPHIES: u32 = 29;
pub const GUILD_ACTION_MEMBERS_DEMOTE_SELF: u32 = 30;

// GuildInformationActions
pub const GUILD_UPDATE_URL: u32 = 0;
pub const GUILD_UPDATE_CHANNEL: u32 = 1;
pub const GUILD_UPDATE_RANKS: u32 = 4;
pub const GUILD_UPDATE_PERMISSIONS: u32 = 5;

// Appearance Types
pub const APPEARANCE_GUILD_ID: u16 = 22;
pub const APPEARANCE_GUILD_RANK: u16 = 23;
pub const APPEARANCE_GUILD_SHOW: u16 = 52;

pub const DEFAULT_PERMISSIONS: &[(u32, u8)] = &[
    (GUILD_ACTION_BANNER_CHANGE, 224),
    (GUILD_ACTION_BANNER_PLANT, 224),
    (GUILD_ACTION_BANNER_REMOVE, 224),
    (GUILD_ACTION_DISPLAY_GUILD_NAME, 255),
    (GUILD_ACTION_RANKS_CHANGE_PERMISSIONS, 128),
    (GUILD_ACTION_RANKS_CHANGE_RANK_NAMES, 128),
    (GUILD_ACTION_MEMBERS_INVITE, 224),
    (GUILD_ACTION_MEMBERS_PROMOTE, 224),
    (GUILD_ACTION_MEMBERS_DEMOTE, 128),
    (GUILD_ACTION_MEMBERS_REMOVE, 128),
    (GUILD_ACTION_EDIT_RECRUITING_SETTINGS, 224),
    (GUILD_ACTION_EDIT_PUBLIC_NOTES, 224),
    (GUILD_ACTION_BANK_DEPOSIT_ITEMS, 248),
    (GUILD_ACTION_BANK_WITHDRAW_ITEMS, 224),
    (GUILD_ACTION_BANK_VIEW_ITEMS, 248),
    (GUILD_ACTION_BANK_PROMOTE_ITEMS, 128),
    (GUILD_ACTION_BANK_CHANGE_ITEM_PERMISSIONS, 128),
    (GUILD_ACTION_CHANGE_THE_MOTD, 224),
    (GUILD_ACTION_GUILD_CHAT_SEE, 255),
    (GUILD_ACTION_GUILD_CHAT_SPEAK_IN, 255),
    (GUILD_ACTION_SEND_THE_WHOLE_GUILD_E_MAIL, 224),
    (GUILD_ACTION_TRIBUTE_CHANGE_FOR_OTHERS, 224),
    (GUILD_ACTION_TRIBUTE_CHANGE_ACTIVE_BENEFIT, 224),
    (GUILD_ACTION_TROPHY_TRIBUTE_CHANGE_FOR_OTHERS, 224),
    (GUILD_ACTION_TROPHY_TRIBUTE_CHANGE_ACTIVE_BENEFIT, 224),
    (GUILD_ACTION_MEMBERS_CHANGE_ALT_FLAG_FOR_OTHER, 224),
    (GUILD_ACTION_REAL_ESTATE_GUILD_PLOT_BUY, 128),
    (GUILD_ACTION_REAL_ESTATE_GUILD_PLOT_SELL, 128),
    (GUILD_ACTION_REAL_ESTATE_MODIFY_TROPHIES, 224),
    (GUILD_ACTION_MEMBERS_DEMOTE_SELF, 224),
];

pub const DEFAULT_RANK_NAMES: &[(u8, &str)] = &[
    (1, "Leader"),
    (2, "Senior Officer"),
    (3, "Officer"),
    (4, "Senior Member"),
    (5, "Member"),
    (6, "Junior Member"),
    (7, "Initiate"),
    (8, "Recruit"),
];

/// Checks permission: ((perm_value >> (8 - rank)) & 1) != 0.
/// Ranks range from 1 (Leader) to 8 (Recruit). Rank 0 (none) is denied.
pub fn check_permission_val(perm_value: u8, rank: u8) -> bool {
    if rank == 0 || rank > GUILD_MAX_RANK {
        return false;
    }
    ((perm_value >> (8 - rank)) & 1) != 0
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildMOTD_Struct {
    pub unknown0: u32,
    pub name: [i8; 64],
    pub setby_name: [i8; 64],
    pub unknown132: u32,
    pub motd: [i8; 512],
}
const _: () = {
    assert!(core::mem::size_of::<GuildMOTD_Struct>() == 648);
    assert!(core::mem::offset_of!(GuildMOTD_Struct, unknown0) == 0);
    assert!(core::mem::offset_of!(GuildMOTD_Struct, name) == 4);
    assert!(core::mem::offset_of!(GuildMOTD_Struct, setby_name) == 68);
    assert!(core::mem::offset_of!(GuildMOTD_Struct, unknown132) == 132);
    assert!(core::mem::offset_of!(GuildMOTD_Struct, motd) == 136);
};
crate::pod::pod!(GuildMOTD_Struct {
    unknown0,
    name,
    setby_name,
    unknown132,
    motd
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
#[allow(non_snake_case)]
pub struct GuildUpdateRanks_Struct {
    pub Action: u32,
    pub Unknown0004: u32,
    pub Unknown0008: u32,
    pub Unknown0012: [i8; 64],
    pub GuildID: u32,
    pub RankID: u32,
    pub PermissionID: u32,
    pub PermissionVal: u8,
    pub Unknown0089: [u8; 3],
}
const _: () = {
    assert!(core::mem::size_of::<GuildUpdateRanks_Struct>() == 92);
    assert!(core::mem::offset_of!(GuildUpdateRanks_Struct, Action) == 0);
    assert!(core::mem::offset_of!(GuildUpdateRanks_Struct, Unknown0012) == 12);
    assert!(core::mem::offset_of!(GuildUpdateRanks_Struct, GuildID) == 76);
    assert!(core::mem::offset_of!(GuildUpdateRanks_Struct, RankID) == 80);
    assert!(core::mem::offset_of!(GuildUpdateRanks_Struct, PermissionID) == 84);
    assert!(core::mem::offset_of!(GuildUpdateRanks_Struct, PermissionVal) == 88);
    assert!(core::mem::offset_of!(GuildUpdateRanks_Struct, Unknown0089) == 89);
};
crate::pod::pod!(GuildUpdateRanks_Struct {
    Action,
    Unknown0004,
    Unknown0008,
    Unknown0012,
    GuildID,
    RankID,
    PermissionID,
    PermissionVal,
    Unknown0089
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildUpdateUCPStruct {
    pub action: u32,
    pub unknown: [u8; 76],
    pub payload: [u8; 512],
}
const _: () = {
    assert!(core::mem::size_of::<GuildUpdateUCPStruct>() == 592);
    assert!(core::mem::offset_of!(GuildUpdateUCPStruct, action) == 0);
    assert!(core::mem::offset_of!(GuildUpdateUCPStruct, unknown) == 4);
    assert!(core::mem::offset_of!(GuildUpdateUCPStruct, payload) == 80);
};
crate::pod::pod!(GuildUpdateUCPStruct {
    action,
    unknown,
    payload
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildInviteAccept_Struct {
    pub inviter: [i8; 64],
    pub new_member: [i8; 64],
    pub response: u32,
    pub guild_id: u32,
}
const _: () = {
    assert!(core::mem::size_of::<GuildInviteAccept_Struct>() == 136);
    assert!(core::mem::offset_of!(GuildInviteAccept_Struct, inviter) == 0);
    assert!(core::mem::offset_of!(GuildInviteAccept_Struct, new_member) == 64);
    assert!(core::mem::offset_of!(GuildInviteAccept_Struct, response) == 128);
    assert!(core::mem::offset_of!(GuildInviteAccept_Struct, guild_id) == 132);
};
crate::pod::pod!(GuildInviteAccept_Struct {
    inviter,
    new_member,
    response,
    guild_id
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildPromoteStruct {
    pub target: [i8; 64],
    pub name: [i8; 64],
    pub rank: u32,
    pub myrank: u32,
}
const _: () = {
    assert!(core::mem::size_of::<GuildPromoteStruct>() == 136);
    assert!(core::mem::offset_of!(GuildPromoteStruct, target) == 0);
    assert!(core::mem::offset_of!(GuildPromoteStruct, name) == 64);
    assert!(core::mem::offset_of!(GuildPromoteStruct, rank) == 128);
    assert!(core::mem::offset_of!(GuildPromoteStruct, myrank) == 132);
};
crate::pod::pod!(GuildPromoteStruct {
    target,
    name,
    rank,
    myrank
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildDemoteStruct {
    pub name: [i8; 64],
    pub target: [i8; 64],
    pub rank: u32,
}
const _: () = {
    assert!(core::mem::size_of::<GuildDemoteStruct>() == 132);
    assert!(core::mem::offset_of!(GuildDemoteStruct, name) == 0);
    assert!(core::mem::offset_of!(GuildDemoteStruct, target) == 64);
    assert!(core::mem::offset_of!(GuildDemoteStruct, rank) == 128);
};
crate::pod::pod!(GuildDemoteStruct { name, target, rank });

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildCommand_Struct {
    pub othername: [i8; 64],
    pub myname: [i8; 64],
    pub guildeqid: u16,
    pub unknown: [u8; 2],
    pub officer: u32,
}
const _: () = {
    assert!(core::mem::size_of::<GuildCommand_Struct>() == 136);
    assert!(core::mem::offset_of!(GuildCommand_Struct, othername) == 0);
    assert!(core::mem::offset_of!(GuildCommand_Struct, myname) == 64);
    assert!(core::mem::offset_of!(GuildCommand_Struct, guildeqid) == 128);
    assert!(core::mem::offset_of!(GuildCommand_Struct, officer) == 132);
};
crate::pod::pod!(GuildCommand_Struct {
    othername,
    myname,
    guildeqid,
    unknown,
    officer
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildMemberDelete_Struct {
    pub guild_id: u32,
    pub player_name: [i8; 64],
}
const _: () = {
    assert!(core::mem::size_of::<GuildMemberDelete_Struct>() == 68);
    assert!(core::mem::offset_of!(GuildMemberDelete_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(GuildMemberDelete_Struct, player_name) == 4);
};
crate::pod::pod!(GuildMemberDelete_Struct {
    guild_id,
    player_name
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildMemberAdd_Struct {
    pub guild_id: u32,
    pub unknown04: u32,
    pub unknown08: u32,
    pub unknown12: u32,
    pub level: u32,
    pub class_: u32,
    pub rank_: u32,
    pub guild_show: u32,
    pub zone_id: u32,
    pub last_on: u32,
    pub player_name: [i8; 64],
}
const _: () = {
    assert!(core::mem::size_of::<GuildMemberAdd_Struct>() == 104);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, level) == 16);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, class_) == 20);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, rank_) == 24);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, guild_show) == 28);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, zone_id) == 32);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, last_on) == 36);
    assert!(core::mem::offset_of!(GuildMemberAdd_Struct, player_name) == 40);
};
crate::pod::pod!(GuildMemberAdd_Struct {
    guild_id,
    unknown04,
    unknown08,
    unknown12,
    level,
    class_,
    rank_,
    guild_show,
    zone_id,
    last_on,
    player_name
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGuildMemberUpdate_Struct {
    pub guild_id: u32,
    pub member_name: [i8; 64],
    pub zone_id: u32,
    pub last_seen: u32,
}
const _: () = {
    assert!(core::mem::size_of::<ServerGuildMemberUpdate_Struct>() == 76);
    assert!(core::mem::offset_of!(ServerGuildMemberUpdate_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(ServerGuildMemberUpdate_Struct, member_name) == 4);
    assert!(core::mem::offset_of!(ServerGuildMemberUpdate_Struct, zone_id) == 68);
    assert!(core::mem::offset_of!(ServerGuildMemberUpdate_Struct, last_seen) == 72);
};
crate::pod::pod!(ServerGuildMemberUpdate_Struct {
    guild_id,
    member_name,
    zone_id,
    last_seen
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGuildRankUpdate_Struct {
    pub guild_id: u32,
    pub member_name: [i8; 64],
    pub rank: u32,
    pub banker: u32,
    pub alt: u32,
    pub no_update: u8,
}
const _: () = {
    assert!(core::mem::size_of::<ServerGuildRankUpdate_Struct>() == 81);
    assert!(core::mem::offset_of!(ServerGuildRankUpdate_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(ServerGuildRankUpdate_Struct, member_name) == 4);
    assert!(core::mem::offset_of!(ServerGuildRankUpdate_Struct, rank) == 68);
    assert!(core::mem::offset_of!(ServerGuildRankUpdate_Struct, banker) == 72);
    assert!(core::mem::offset_of!(ServerGuildRankUpdate_Struct, alt) == 76);
    assert!(core::mem::offset_of!(ServerGuildRankUpdate_Struct, no_update) == 80);
};
crate::pod::pod!(ServerGuildRankUpdate_Struct {
    guild_id,
    member_name,
    rank,
    banker,
    alt,
    no_update
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerOP_GuildMessage_Struct {
    pub guild_id: u32,
    pub player_name: [i8; 64],
    pub player_level: u32,
    pub player_class: u32,
    pub player_rank: u32,
    pub player_zone_id: u32,
    pub player_offline: u8,
    pub player_new_name: [i8; 64],
    pub new_guild_name: [i8; 64],
    pub note: [i8; 256],
    pub channel: [i8; 2048],
    pub url: [i8; 2048],
}
const _: () = {
    assert!(core::mem::size_of::<ServerOP_GuildMessage_Struct>() == 4565);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, player_name) == 4);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, player_level) == 68);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, player_class) == 72);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, player_rank) == 76);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, player_zone_id) == 80);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, player_offline) == 84);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, player_new_name) == 85);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, new_guild_name) == 149);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, note) == 213);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, channel) == 469);
    assert!(core::mem::offset_of!(ServerOP_GuildMessage_Struct, url) == 2517);
};
crate::pod::pod!(ServerOP_GuildMessage_Struct {
    guild_id,
    player_name,
    player_level,
    player_class,
    player_rank,
    player_zone_id,
    player_offline,
    player_new_name,
    new_guild_name,
    note,
    channel,
    url
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGuildRefresh_Struct {
    pub guild_id: u32,
    pub name: u8,
    pub motd: u8,
    pub rank: u8,
    pub relation: u8,
}
const _: () = {
    assert!(core::mem::size_of::<ServerGuildRefresh_Struct>() == 8);
    assert!(core::mem::offset_of!(ServerGuildRefresh_Struct, guild_id) == 0);
};
crate::pod::pod!(ServerGuildRefresh_Struct {
    guild_id,
    name,
    motd,
    rank,
    relation
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerRequestOnlineGuildMembers_Struct {
    pub from_id: u32,
    pub guild_id: u32,
}
const _: () = {
    assert!(core::mem::size_of::<ServerRequestOnlineGuildMembers_Struct>() == 8);
    assert!(core::mem::offset_of!(ServerRequestOnlineGuildMembers_Struct, from_id) == 0);
    assert!(core::mem::offset_of!(ServerRequestOnlineGuildMembers_Struct, guild_id) == 4);
};
crate::pod::pod!(ServerRequestOnlineGuildMembers_Struct { from_id, guild_id });

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGuildCharRefresh_Struct {
    pub guild_id: u32,
    pub old_guild_id: u32,
    pub char_id: u32,
}
const _: () = {
    assert!(core::mem::size_of::<ServerGuildCharRefresh_Struct>() == 12);
    assert!(core::mem::offset_of!(ServerGuildCharRefresh_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(ServerGuildCharRefresh_Struct, old_guild_id) == 4);
    assert!(core::mem::offset_of!(ServerGuildCharRefresh_Struct, char_id) == 8);
};
crate::pod::pod!(ServerGuildCharRefresh_Struct {
    guild_id,
    old_guild_id,
    char_id
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGuildPermissionUpdate_Struct {
    pub guild_id: u32,
    pub member_name: [i8; 64],
    pub rank: u32,
    pub function_id: u32,
    pub function_value: u32,
}
const _: () = {
    assert!(core::mem::size_of::<ServerGuildPermissionUpdate_Struct>() == 80);
    assert!(core::mem::offset_of!(ServerGuildPermissionUpdate_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(ServerGuildPermissionUpdate_Struct, member_name) == 4);
    assert!(core::mem::offset_of!(ServerGuildPermissionUpdate_Struct, rank) == 68);
    assert!(core::mem::offset_of!(ServerGuildPermissionUpdate_Struct, function_id) == 72);
    assert!(core::mem::offset_of!(ServerGuildPermissionUpdate_Struct, function_value) == 76);
};
crate::pod::pod!(ServerGuildPermissionUpdate_Struct {
    guild_id,
    member_name,
    rank,
    function_id,
    function_value
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGuildRankNameChange {
    pub guild_id: u32,
    pub rank: u32,
    pub rank_name: [i8; 51],
}
const _: () = {
    assert!(core::mem::size_of::<ServerGuildRankNameChange>() == 59);
    assert!(core::mem::offset_of!(ServerGuildRankNameChange, guild_id) == 0);
    assert!(core::mem::offset_of!(ServerGuildRankNameChange, rank) == 4);
    assert!(core::mem::offset_of!(ServerGuildRankNameChange, rank_name) == 8);
};
crate::pod::pod!(ServerGuildRankNameChange {
    guild_id,
    rank,
    rank_name
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildMemberUpdate_Struct {
    pub guild_id: u32,
    pub member_name: [i8; 64],
    pub zone_id: u16,
    pub instance_id: u16,
    pub last_seen: u32,
}
const _: () = {
    assert!(core::mem::size_of::<GuildMemberUpdate_Struct>() == 76);
    assert!(core::mem::offset_of!(GuildMemberUpdate_Struct, guild_id) == 0);
    assert!(core::mem::offset_of!(GuildMemberUpdate_Struct, member_name) == 4);
    assert!(core::mem::offset_of!(GuildMemberUpdate_Struct, zone_id) == 68);
    assert!(core::mem::offset_of!(GuildMemberUpdate_Struct, instance_id) == 70);
    assert!(core::mem::offset_of!(GuildMemberUpdate_Struct, last_seen) == 72);
};
crate::pod::pod!(GuildMemberUpdate_Struct {
    guild_id,
    member_name,
    zone_id,
    instance_id,
    last_seen
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildPermission_Struct {
    pub action: u32,
    pub unknown0004: [i8; 76],
    pub rank: u32,
    pub function_id: u32,
    pub value: u32,
}
const _: () = {
    assert!(core::mem::size_of::<GuildPermission_Struct>() == 92);
    assert!(core::mem::offset_of!(GuildPermission_Struct, action) == 0);
    assert!(core::mem::offset_of!(GuildPermission_Struct, unknown0004) == 4);
    assert!(core::mem::offset_of!(GuildPermission_Struct, rank) == 80);
    assert!(core::mem::offset_of!(GuildPermission_Struct, function_id) == 84);
    assert!(core::mem::offset_of!(GuildPermission_Struct, value) == 88);
};
crate::pod::pod!(GuildPermission_Struct {
    action,
    unknown0004,
    rank,
    function_id,
    value
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GuildUpdateURLAndChannel_Struct {
    pub action: u32,
    pub unknown0004: [i8; 76],
    pub text: [i8; 512],
    pub unknown0592: [i8; 3584],
}
const _: () = {
    assert!(core::mem::size_of::<GuildUpdateURLAndChannel_Struct>() == 4176);
    assert!(core::mem::offset_of!(GuildUpdateURLAndChannel_Struct, action) == 0);
    assert!(core::mem::offset_of!(GuildUpdateURLAndChannel_Struct, unknown0004) == 4);
    assert!(core::mem::offset_of!(GuildUpdateURLAndChannel_Struct, text) == 80);
    assert!(core::mem::offset_of!(GuildUpdateURLAndChannel_Struct, unknown0592) == 592);
};
crate::pod::pod!(GuildUpdateURLAndChannel_Struct {
    action,
    unknown0004,
    text,
    unknown0592
});

#[derive(Clone, Debug, Default)]
pub struct CharGuildInfo {
    pub char_id: u32,
    pub char_name: String,
    pub class_: u8,
    pub level: u16,
    pub time_last_on: u32,
    pub zone_id: u32,
    pub guild_id: u32,
    pub rank: u8,
    pub tribute_enable: bool,
    pub total_tribute: u32,
    pub last_tribute: u32,
    pub banker: bool,
    pub alt: bool,
    pub public_note: String,
    pub online: bool,
}

#[derive(Clone, Debug)]
pub struct Guild {
    pub id: u32,
    pub name: String,
    pub leader: u32,
    pub minstatus: u8,
    pub motd: String,
    pub motd_setter: String,
    pub channel: String,
    pub url: String,
    pub rank_names: [String; 9],
    pub permissions: [u8; 31],
    pub tribute: crate::guild_tribute::GuildTribute,
}

/// C++: `1 << (8 - rank)` into a uint8 (rank 0 shifts the bit out; a rank above 8 is undefined there and
/// changes nothing here: the shift used to overflow and panic).
pub(crate) fn rank_permission_bit(rank: u32) -> u8 {
    8u32.checked_sub(rank)
        .and_then(|n| 1u32.checked_shl(n))
        .map_or(0, |v| v as u8)
}

impl Default for Guild {
    fn default() -> Self {
        let mut rank_names: [String; 9] = Default::default();
        for &(r, n) in DEFAULT_RANK_NAMES {
            rank_names[r as usize] = n.to_string();
        }
        let mut permissions = [0u8; 31];
        for &(action, val) in DEFAULT_PERMISSIONS {
            if (action as usize) < permissions.len() {
                permissions[action as usize] = val;
            }
        }
        Self {
            id: 0,
            name: String::new(),
            leader: 0,
            minstatus: 0,
            motd: String::new(),
            motd_setter: String::new(),
            channel: String::new(),
            url: String::new(),
            rank_names,
            permissions,
            tribute: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct GuildManager {
    pub guilds: BTreeMap<u32, Guild>,
    /// Pending invites: invitee char_id -> (guild_id, rank)
    pub pending_invites: HashMap<u32, (u32, u8)>,
    /// The guild banks read so far (guild hall zone only)
    pub banks: crate::guild_bank::Banks,
}

impl GuildManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn guild_exists(&self, guild_id: u32) -> bool {
        self.guilds.contains_key(&guild_id)
    }

    pub fn get_guild(&self, guild_id: u32) -> Option<&Guild> {
        self.guilds.get(&guild_id)
    }

    pub fn get_guild_name(&self, guild_id: u32) -> Option<&str> {
        self.guilds.get(&guild_id).map(|g| g.name.as_str())
    }

    pub fn get_guild_id_by_name(&self, name: &str) -> Option<u32> {
        self.guilds
            .values()
            .find(|g| g.name.eq_ignore_ascii_case(name))
            .map(|g| g.id)
    }

    pub fn find_guild_by_leader(&self, leader: u32) -> Option<u32> {
        self.guilds
            .values()
            .find(|g| g.leader == leader)
            .map(|g| g.id)
    }

    pub fn get_rank_name(&self, guild_id: u32, rank: u8) -> &str {
        if rank > GUILD_MAX_RANK {
            return "Invalid Rank";
        }
        let Some(g) = self.guilds.get(&guild_id) else {
            return "Invalid Guild Rank";
        };
        let n = &g.rank_names[rank as usize];
        if n.is_empty() { "Member" } else { n.as_str() }
    }

    /// BaseGuildManager::GetGuildBankerStatus: the leader, or a rank with all four bank
    /// permissions.
    pub fn get_guild_banker_status(&self, guild_id: u32, rank: u8) -> bool {
        if self.get_guild(guild_id).is_none() {
            return false;
        }
        rank == GUILD_LEADER
            || [
                GUILD_ACTION_BANK_DEPOSIT_ITEMS,
                GUILD_ACTION_BANK_PROMOTE_ITEMS,
                GUILD_ACTION_BANK_VIEW_ITEMS,
                GUILD_ACTION_BANK_WITHDRAW_ITEMS,
            ]
            .iter()
            .all(|&a| self.check_permission(guild_id, rank, a))
    }

    pub fn check_permission(&self, guild_id: u32, rank: u8, action: u32) -> bool {
        if rank == 0 || rank > GUILD_MAX_RANK {
            return false;
        }
        let Some(g) = self.guilds.get(&guild_id) else {
            return false;
        };
        if action == 0 || action as usize >= g.permissions.len() {
            return false;
        }
        let perm_value = g.permissions[action as usize];
        check_permission_val(perm_value, rank)
    }

    pub fn get_motd(&self, guild_id: u32) -> Option<(&str, &str)> {
        self.guilds
            .get(&guild_id)
            .map(|g| (g.motd.as_str(), g.motd_setter.as_str()))
    }

    pub fn record_invite(&mut self, char_id: u32, guild_id: u32, rank: u8) {
        self.pending_invites.insert(char_id, (guild_id, rank));
    }

    pub fn verify_and_clear_invite(&mut self, char_id: u32, guild_id: u32) -> Option<u8> {
        if let Some(&(gid, rank)) = self.pending_invites.get(&char_id) {
            if gid == guild_id {
                self.pending_invites.remove(&char_id);
                return Some(rank);
            }
        }
        None
    }

    /// Loads all guilds from database.
    pub async fn load_guilds(&mut self, db: &Db) {
        self.guilds.clear();
        let rows = db
            .raw(&format!(
                "SELECT id, name, leader, minstatus, motd, motd_setter, channel, url, favor FROM {} WHERE `id` < '{MAX_GUILD_ID}'",
                db.t("guilds")
            ))
            .await;
        for r in rows {
            let id = num(cell(&r, 0)) as u32;
            let name = str_val(cell(&r, 1));
            let leader = num(cell(&r, 2)) as u32;
            let minstatus = num(cell(&r, 3)) as u8;
            let motd = str_val(cell(&r, 4));
            let motd_setter = str_val(cell(&r, 5));
            let channel = str_val(cell(&r, 6));
            let url = str_val(cell(&r, 7));
            let tribute = crate::guild_tribute::GuildTribute {
                favor: num(cell(&r, 8)) as u32,
                ..Default::default()
            };

            let g = Guild {
                id,
                name,
                leader,
                minstatus,
                motd,
                motd_setter,
                channel,
                url,
                tribute,
                ..Default::default()
            };

            self.guilds.insert(id, g);
        }

        // Load the guild tributes (a time_remaining of 0 or above the rule keeps the stored value, as upstream)
        for r in db
            .raw(&format!(
                "SELECT guild_id, tribute_id_1, tribute_id_2, tribute_id_1_tier, tribute_id_2_tier, enabled, time_remaining FROM {}",
                db.t("guild_tributes")
            ))
            .await
        {
            let gid = num(cell(&r, 0)) as u32;
            if let Some(g) = self.guilds.get_mut(&gid) {
                g.tribute.id_1 = num(cell(&r, 1)) as u32;
                g.tribute.id_2 = num(cell(&r, 2)) as u32;
                g.tribute.id_1_tier = num(cell(&r, 3)) as u32;
                g.tribute.id_2_tier = num(cell(&r, 4)) as u32;
                g.tribute.enabled = num(cell(&r, 5)) as u32;
                g.tribute.time_remaining = num(cell(&r, 6)) as u32;
            }
        }

        // Load ranks
        let rank_rows = db
            .raw(&format!(
                "SELECT guild_id, `rank`, title FROM {} WHERE `guild_id` < '{MAX_GUILD_ID}'",
                db.t("guild_ranks")
            ))
            .await;
        for r in rank_rows {
            let gid = num(cell(&r, 0)) as u32;
            let rank = num(cell(&r, 1)) as u8;
            let title = str_val(cell(&r, 2));
            if let Some(g) = self.guilds.get_mut(&gid) {
                if (rank as usize) < g.rank_names.len() && !title.is_empty() {
                    g.rank_names[rank as usize] = title;
                }
            }
        }

        // Load permissions
        let perm_rows = db
            .raw(&format!(
                "SELECT guild_id, perm_id, permission FROM {} WHERE `guild_id` < '{MAX_GUILD_ID}'",
                db.t("guild_permissions")
            ))
            .await;
        for r in perm_rows {
            let gid = num(cell(&r, 0)) as u32;
            let perm_id = num(cell(&r, 1)) as u32;
            let perm_val = num(cell(&r, 2)) as u8;
            if let Some(g) = self.guilds.get_mut(&gid) {
                if (perm_id as usize) < g.permissions.len() {
                    g.permissions[perm_id as usize] = perm_val;
                }
            }
        }
    }

    /// Re-reads one guild from database.
    pub async fn read_guild(db: &Db, guild_id: u32) -> Option<Guild> {
        if guild_id == 0 {
            return None;
        }
        let rows = db
            .raw(&format!(
                "SELECT id, name, leader, minstatus, motd, motd_setter, channel, url, favor FROM {} WHERE `id` = {guild_id}",
                db.t("guilds")
            ))
            .await;
        let r = rows.first()?;
        let mut g = Guild {
            id: num(cell(r, 0)) as u32,
            name: str_val(cell(r, 1)),
            leader: num(cell(r, 2)) as u32,
            minstatus: num(cell(r, 3)) as u8,
            motd: str_val(cell(r, 4)),
            motd_setter: str_val(cell(r, 5)),
            channel: str_val(cell(r, 6)),
            url: str_val(cell(r, 7)),
            ..Default::default()
        };
        g.tribute.favor = num(cell(r, 8)) as u32;
        for r in db
            .raw(&format!(
                "SELECT tribute_id_1, tribute_id_2, tribute_id_1_tier, tribute_id_2_tier, enabled FROM {} WHERE guild_id = {guild_id}",
                db.t("guild_tributes")
            ))
            .await
        {
            g.tribute.id_1 = num(cell(&r, 0)) as u32;
            g.tribute.id_2 = num(cell(&r, 1)) as u32;
            g.tribute.id_1_tier = num(cell(&r, 2)) as u32;
            g.tribute.id_2_tier = num(cell(&r, 3)) as u32;
            g.tribute.enabled = num(cell(&r, 4)) as u32;
        }

        // Ranks
        for r in db
            .raw(&format!(
                "SELECT `rank`, title FROM {} WHERE guild_id = {guild_id}",
                db.t("guild_ranks")
            ))
            .await
        {
            let rank = num(cell(&r, 0)) as u8;
            let title = str_val(cell(&r, 1));
            if (rank as usize) < g.rank_names.len() && !title.is_empty() {
                g.rank_names[rank as usize] = title;
            }
        }

        // Permissions
        for r in db
            .raw(&format!(
                "SELECT perm_id, permission FROM {} WHERE guild_id = {guild_id}",
                db.t("guild_permissions")
            ))
            .await
        {
            let perm_id = num(cell(&r, 0)) as u32;
            let perm_val = num(cell(&r, 1)) as u8;
            if (perm_id as usize) < g.permissions.len() {
                g.permissions[perm_id as usize] = perm_val;
            }
        }

        Some(g)
    }

    /// A guild read elsewhere (see `read_guild`) goes in.
    pub fn insert_guild(&mut self, guild_id: u32, guild: Guild) {
        self.guilds.insert(guild_id, guild);
    }

    /// RefreshGuild: the guild is read again (or forgotten when it is gone).
    pub async fn refresh_guild(&mut self, db: &Db, guild_id: u32) -> bool {
        match Self::read_guild(db, guild_id).await {
            Some(g) => {
                self.guilds.insert(guild_id, g);
                true
            }
            None => {
                self.guilds.remove(&guild_id);
                false
            }
        }
    }

    /// Creates a guild in the database with default ranks and permissions.
    pub async fn create_guild(&mut self, db: &Db, name: &str, leader: u32) -> Result<u32, String> {
        if name.trim().is_empty() {
            return Err("Guild name cannot be empty.".to_string());
        }
        if self.get_guild_id_by_name(name).is_some() {
            return Err("Guild name already in use.".to_string());
        }
        if let Some(existing) = self.find_guild_by_leader(leader) {
            let existing_name = self.get_guild_name(existing).unwrap_or("Unknown");
            return Err(format!(
                "Character is already leader of guild {existing_name} ({existing})."
            ));
        }

        let esc_name = eq_db_repos::escape(name);
        db.raw(&format!(
            "INSERT INTO {} (`name`, `leader`, `minstatus`, `motd`, `motd_setter`, `channel`, `url`) VALUES ('{esc_name}', {leader}, 0, '', '', '', '')",
            db.t("guilds")
        ))
        .await;

        let rows = db
            .raw(&format!(
                "SELECT id FROM {} WHERE `name` = '{esc_name}'",
                db.t("guilds")
            ))
            .await;
        let Some(r) = rows.first() else {
            return Err("Failed to retrieve created guild ID.".to_string());
        };
        let guild_id = num(cell(r, 0)) as u32;

        // Insert default rank names
        for &(r, t) in DEFAULT_RANK_NAMES {
            db.raw(&format!(
                "INSERT INTO {} (`guild_id`, `rank`, `title`) VALUES ({guild_id}, {r}, '{t}')",
                db.t("guild_ranks")
            ))
            .await;
        }

        // Insert default permissions
        for &(action, val) in DEFAULT_PERMISSIONS {
            db.raw(&format!(
                "INSERT INTO {} (`guild_id`, `perm_id`, `permission`) VALUES ({guild_id}, {action}, {val})",
                db.t("guild_permissions")
            ))
            .await;
        }

        self.refresh_guild(db, guild_id).await;
        Ok(guild_id)
    }

    /// Deletes a guild from the database and local cache.
    pub async fn delete_guild(&mut self, db: &Db, guild_id: u32) -> bool {
        // UpdateDbDeleteGuild: not while the bank holds anything (a failed read is not an empty bank). The check
        // and the deletes are one transaction, so no deposit lands between them.
        let bank = format!(
            "SELECT 1 FROM {} WHERE `guild_id` = {guild_id} LIMIT 1 FOR UPDATE",
            db.t("guild_bank")
        );
        let deletes = [
            ("guild_tributes", "guild_id"),
            ("guilds", "id"),
            ("guild_ranks", "guild_id"),
            ("guild_permissions", "guild_id"),
            ("guild_members", "guild_id"),
        ]
        .map(|(t, key)| format!("DELETE FROM {} WHERE `{key}` = {guild_id}", db.t(t)));
        let done = async {
            use mysql_async::prelude::Queryable;
            let mut c = db.conn().await?;
            let mut tx = c.start_transaction(mysql_async::TxOpts::default()).await?;
            if tx.query_first::<i64, _>(&bank).await?.is_some() {
                return Ok::<bool, mysql_async::Error>(false);
            }
            for q in &deletes {
                tx.query_drop(q).await?;
            }
            tx.commit().await?;
            Ok(true)
        }
        .await;
        match done {
            Ok(true) => {}
            Ok(false) => return false,
            Err(e) => {
                crate::log!(Error, "Guild {guild_id} was not deleted: {e}");
                return false;
            }
        }
        self.guilds.remove(&guild_id);
        true
    }

    /// Puts a character into a guild with a specified rank.
    pub async fn set_guild(&mut self, db: &Db, char_id: u32, guild_id: u32, rank: u8) -> bool {
        // an invitation from before a change of membership is void
        self.pending_invites.remove(&char_id);
        let banker = if rank == GUILD_LEADER { 1 } else { 0 };
        db.raw(&format!(
            "REPLACE INTO {} (`char_id`, `guild_id`, `rank`, `tribute_enable`, `total_tribute`, `last_tribute`, `banker`, `public_note`, `alt`, `online`) VALUES ({char_id}, {guild_id}, {rank}, 0, 0, 0, {banker}, '', 0, 1)",
            db.t("guild_members")
        ))
        .await;
        true
    }

    /// Updates member rank in the database.
    pub async fn set_guild_rank(&mut self, db: &Db, char_id: u32, rank: u8) -> bool {
        db.raw(&format!(
            "UPDATE {} SET `rank` = {rank} WHERE `char_id` = {char_id}",
            db.t("guild_members")
        ))
        .await;
        true
    }

    /// Removes a member from their guild.
    pub async fn remove_member(&mut self, db: &Db, char_id: u32) -> bool {
        self.pending_invites.remove(&char_id);
        db.raw(&format!(
            "DELETE FROM {} WHERE `char_id` = {char_id}",
            db.t("guild_members")
        ))
        .await;
        true
    }

    /// Updates MOTD in database and local cache.
    pub async fn set_motd(&mut self, db: &Db, guild_id: u32, motd: &str, setter: &str) -> bool {
        let esc_motd = eq_db_repos::escape(motd);
        let esc_setter = eq_db_repos::escape(setter);
        db.raw(&format!(
            "UPDATE {} SET `motd` = '{esc_motd}', `motd_setter` = '{esc_setter}' WHERE `id` = {guild_id}",
            db.t("guilds")
        ))
        .await;
        if let Some(g) = self.guilds.get_mut(&guild_id) {
            g.motd = motd.to_string();
            g.motd_setter = setter.to_string();
        }
        true
    }

    /// Sets member public note.
    pub async fn set_public_note(&mut self, db: &Db, char_id: u32, note: &str) -> bool {
        let esc_note = eq_db_repos::escape(note);
        db.raw(&format!(
            "UPDATE {} SET `public_note` = '{esc_note}' WHERE `char_id` = {char_id}",
            db.t("guild_members")
        ))
        .await;
        true
    }

    /// Sets member online status.
    pub async fn update_member_online(&self, db: &Db, char_id: u32, online: bool) {
        let status = if online { 1 } else { 0 };
        db.raw(&format!(
            "UPDATE {} SET `online` = {status} WHERE `char_id` = {char_id}",
            db.t("guild_members")
        ))
        .await;
    }

    /// `update_member_online` through the write queue (the zone loop does not wait for it).
    /// Tests run it inline.
    pub async fn queue_member_online_with(
        writer: &crate::writer::DbWriter,
        char_id: u32,
        online: bool,
    ) {
        writer
            .submit(char_id, move |db| async move {
                let status = i32::from(online);
                db.raw(&format!(
                    "UPDATE {} SET `online` = {status} WHERE `char_id` = {char_id}",
                    db.t("guild_members")
                ))
                .await;
            })
            .await;
    }

    /// Gets guild member info for a character by ID.
    /// (`BaseGuildManager::GetGuildIDByCharacterID`)
    pub async fn get_char_info(db: &Db, char_id: u32) -> Option<CharGuildInfo> {
        let rows = db
            .raw(&format!(
                "SELECT c.`id`, c.`name`, c.`class`, c.`level`, c.`last_login`, c.`zone_id`, \
                 g.`guild_id`, g.`rank`, g.`tribute_enable`, g.`total_tribute`, g.`last_tribute`, \
                 g.`banker`, g.`public_note`, g.`alt`, g.`online` \
                 FROM `{}` AS c LEFT JOIN `{}` AS g ON c.`id` = g.`char_id` \
                 WHERE c.`id` = {char_id} AND c.deleted_at IS NULL",
                db.t("character_data"),
                db.t("guild_members")
            ))
            .await;
        rows.first().map(|r| process_guild_member_row(r))
    }

    /// Gets guild member info for a character by name.
    pub async fn get_char_info_by_name(db: &Db, char_name: &str) -> Option<CharGuildInfo> {
        let esc_name = eq_db_repos::escape(char_name);
        let rows = db
            .raw(&format!(
                "SELECT c.`id`, c.`name`, c.`class`, c.`level`, c.`last_login`, c.`zone_id`, \
                 g.`guild_id`, g.`rank`, g.`tribute_enable`, g.`total_tribute`, g.`last_tribute`, \
                 g.`banker`, g.`public_note`, g.`alt`, g.`online` \
                 FROM `{}` AS c LEFT JOIN `{}` AS g ON c.`id` = g.`char_id` \
                 WHERE c.`name` = '{esc_name}' AND c.deleted_at IS NULL",
                db.t("character_data"),
                db.t("guild_members")
            ))
            .await;
        rows.first().map(|r| process_guild_member_row(r))
    }

    /// Retrieves all members of a guild from database.
    pub async fn get_entire_guild(db: &Db, guild_id: u32) -> Vec<CharGuildInfo> {
        let rows = db
            .raw(&format!(
                "SELECT c.`id`, c.`name`, c.`class`, c.`level`, c.`last_login`, c.`zone_id`, \
                 g.`guild_id`, g.`rank`, g.`tribute_enable`, g.`total_tribute`, g.`last_tribute`, \
                 g.`banker`, g.`public_note`, g.`alt`, g.`online` \
                 FROM `{}` AS c LEFT JOIN `{}` AS g ON c.`id` = g.`char_id` \
                 WHERE g.`guild_id` = {guild_id} AND c.deleted_at IS NULL",
                db.t("character_data"),
                db.t("guild_members")
            ))
            .await;
        rows.iter().map(|r| process_guild_member_row(r)).collect()
    }

    /// Builds cereal binary format for OP_GuildsList.
    pub fn make_guild_list(&self) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        let strlen: u32 = self.guilds.values().map(|g| g.name.len() as u32 + 1).sum();
        b.extend((self.guilds.len() as u32).to_le_bytes());
        b.extend(strlen.to_le_bytes());
        b.extend((self.guilds.len() as u64).to_le_bytes());
        for (id, g) in &self.guilds {
            b.extend(id.to_le_bytes());
            b.extend((g.name.len() as u64).to_le_bytes());
            b.extend_from_slice(g.name.as_bytes());
        }
        b
    }

    /// Builds OP_GuildMemberList wire buffer (Internal_GuildMembers_Struct + members + strings).
    pub async fn make_guild_members(db: &Db, guild_id: u32, prefix_name: &str) -> Option<Vec<u8>> {
        let members = Self::get_entire_guild(db, guild_id).await;
        let count = members.len();

        let name_len: usize = members.iter().map(|m| m.char_name.len()).sum();
        let note_len: usize = members.iter().map(|m| m.public_note.len()).sum();

        let hdr_sz = core::mem::size_of::<Internal_GuildMembers_Struct>();
        let entry_sz = core::mem::size_of::<Internal_GuildMemberEntry_Struct>();
        let fixed_len = hdr_sz + count * entry_sz;
        let total_len = fixed_len + name_len + note_len + count * 2; // + null terminators

        let mut buf = vec![0u8; total_len];

        // Header
        let mut hdr: Internal_GuildMembers_Struct = zeroed();
        strcpy(&mut hdr.player_name, prefix_name.as_bytes());
        hdr.count = count as u32;
        hdr.name_length = name_len as u32;
        hdr.note_length = note_len as u32;

        let hdr_bytes = pod::bytes(&hdr);
        buf[..hdr_bytes.len()].copy_from_slice(hdr_bytes);

        // String buffers positions
        let mut name_offset = fixed_len;
        let mut note_offset = fixed_len + name_len + count;

        for (i, m) in members.iter().enumerate() {
            let mut entry: Internal_GuildMemberEntry_Struct = zeroed();
            entry.level = m.level as u32;
            entry.banker = (m.banker as u32) + ((m.alt as u32) * 2);
            entry.class_ = m.class_ as u32;
            entry.rank = m.rank as u32;
            entry.time_last_on = m.time_last_on;
            entry.tribute_enable = if m.tribute_enable { 1 } else { 0 };
            entry.total_tribute = m.total_tribute;
            entry.last_tribute = m.last_tribute;
            entry.zoneinstance = 0;
            entry.zone_id = if m.online { m.zone_id as u16 } else { 0 };
            entry.online = if m.online { 1 } else { 0 };

            let entry_bytes = pod::bytes(&entry);
            let pos = hdr_sz + i * entry_sz;
            buf[pos..pos + entry_sz].copy_from_slice(entry_bytes);

            // Write name
            let n_bytes = m.char_name.as_bytes();
            buf[name_offset..name_offset + n_bytes.len()].copy_from_slice(n_bytes);
            buf[name_offset + n_bytes.len()] = 0;
            name_offset += n_bytes.len() + 1;

            // Write note
            let nt_bytes = m.public_note.as_bytes();
            buf[note_offset..note_offset + nt_bytes.len()].copy_from_slice(nt_bytes);
            buf[note_offset + nt_bytes.len()] = 0;
            note_offset += nt_bytes.len() + 1;
        }

        Some(buf)
    }

    /// Builds OP_GuildMOTD packet buffer.
    /// Client::SendGuildURL / SendGuildChannel's packet: OP_GuildUpdate with the guild's URL or
    /// channel (`GetGuildURL` / `GetGuildChannel`: none for an unknown guild).
    pub fn url_channel_packet(&self, guild_id: u32, url: bool) -> Option<Vec<u8>> {
        let g = self.get_guild(guild_id)?;
        let mut p: GuildUpdateURLAndChannel_Struct = zeroed();
        if url {
            p.action = GUILD_UPDATE_URL;
            strcpy(&mut p.text, g.url.as_bytes());
        } else {
            p.action = GUILD_UPDATE_CHANNEL;
            strcpy(&mut p.text, g.channel.as_bytes());
        }
        Some(to_vec(&p))
    }

    pub fn make_guild_motd(&self, guild_id: u32, viewer_name: &[u8]) -> Vec<u8> {
        let mut motd_struct: GuildMOTD_Struct = zeroed();
        strcpy(&mut motd_struct.name, viewer_name);

        if guild_id != GUILD_NONE && guild_id != 0 {
            if let Some((motd, setter)) = self.get_motd(guild_id) {
                strcpy(&mut motd_struct.motd, motd.as_bytes());
                strcpy(&mut motd_struct.setby_name, setter.as_bytes());
            } else {
                strcpy(&mut motd_struct.motd, b"ERROR GETTING MOTD!");
            }
        }
        to_vec(&motd_struct)
    }

    /// Builds OP_GuildUpdate packets for rank permissions (RoF2 client).
    pub fn make_guild_ranks_packets(
        &self,
        guild_id: u32,
        client_name: &[u8],
    ) -> Vec<(EmuOp, Vec<u8>)> {
        let mut out = Vec::new();
        if guild_id == GUILD_NONE || guild_id == 0 {
            return out;
        }
        for rank in 1..=GUILD_MAX_RANK {
            for action in 1..=GUILD_MAX_FUNCTIONS {
                let mut pkt: GuildUpdateRanks_Struct = zeroed();
                strcpy(&mut pkt.Unknown0012, client_name);
                pkt.Action = GUILD_UPDATE_PERMISSIONS;
                pkt.RankID = rank as u32;
                pkt.GuildID = guild_id;
                pkt.PermissionID = action;
                pkt.PermissionVal = if self.check_permission(guild_id, rank, action) {
                    1
                } else {
                    0
                };
                pkt.Unknown0089 = [0x2c, 0x01, 0x00];
                out.push((OP_GuildUpdate, to_vec(&pkt)));
            }
        }
        out
    }

    /// Builds OP_GuildUpdate packets for rank names (RoF2 client).
    pub fn make_guild_rank_names_packets(&self, guild_id: u32) -> Vec<(EmuOp, Vec<u8>)> {
        let mut out = Vec::new();
        let Some(g) = self.guilds.get(&guild_id) else {
            return out;
        };
        for rank in 1..=GUILD_MAX_RANK {
            let name = &g.rank_names[rank as usize];
            if name.is_empty() {
                continue;
            }
            let mut pkt: GuildUpdateUCPStruct = zeroed();
            pkt.action = GUILD_UPDATE_RANKS;
            // First 4 bytes of payload = rank: u32
            let r_bytes = (rank as u32).to_le_bytes();
            pkt.payload[0..4].copy_from_slice(&r_bytes);
            // Next 76 bytes = rank_name
            let n_bytes = name.as_bytes();
            let limit = n_bytes.len().min(75);
            pkt.payload[4..4 + limit].copy_from_slice(&n_bytes[..limit]);
            pkt.payload[4 + limit] = 0;
            out.push((OP_GuildUpdate, to_vec(&pkt)));
        }
        out
    }

    pub fn send_member_update_to_world(
        world: &crate::servertalk::Link,
        name: &[u8],
        guild_id: u32,
        zone_id: u16,
        last_seen: u32,
    ) {
        let mut s: ServerGuildMemberUpdate_Struct = zeroed();
        s.guild_id = guild_id;
        s.zone_id = zone_id as u32;
        s.last_seen = last_seen;
        strcpy(&mut s.member_name, name);
        world.send(crate::servertalk::OP_GUILD_MEMBER_UPDATE, pod::bytes(&s));
    }

    pub fn request_online_guild_members(
        world: &crate::servertalk::Link,
        from_id: u32,
        guild_id: u32,
    ) {
        let mut s: ServerRequestOnlineGuildMembers_Struct = zeroed();
        s.from_id = from_id;
        s.guild_id = guild_id;
        world.send(
            crate::servertalk::OP_REQUEST_ONLINE_GUILD_MEMBERS,
            pod::bytes(&s),
        );
    }

    pub fn send_guild_refresh(
        world: &crate::servertalk::Link,
        guild_id: u32,
        name: bool,
        motd: bool,
        rank: bool,
        relation: bool,
    ) {
        let mut s: ServerGuildRefresh_Struct = zeroed();
        s.guild_id = guild_id;
        s.name = name as u8;
        s.motd = motd as u8;
        s.rank = rank as u8;
        s.relation = relation as u8;
        world.send(crate::servertalk::OP_REFRESH_GUILD, pod::bytes(&s));
    }

    pub fn send_to_world_send_guild_list(world: &crate::servertalk::Link) {
        world.send(crate::servertalk::OP_GUILD_SEND_GUILD_LIST, &[]);
    }

    pub fn send_char_refresh(
        world: &crate::servertalk::Link,
        old_guild_id: u32,
        guild_id: u32,
        char_id: u32,
    ) {
        let mut s: ServerGuildCharRefresh_Struct = zeroed();
        s.old_guild_id = old_guild_id;
        s.guild_id = guild_id;
        s.char_id = char_id;
        world.send(crate::servertalk::OP_GUILD_CHAR_REFRESH, pod::bytes(&s));
    }

    pub fn send_guild_delete(world: &crate::servertalk::Link, guild_id: u32) {
        world.send(crate::servertalk::OP_DELETE_GUILD, &guild_id.to_le_bytes());
    }

    pub fn send_rank_update(
        world: &crate::servertalk::Link,
        guild_id: u32,
        char_name: &[u8],
        rank: u8,
        banker: bool,
        alt: bool,
    ) {
        Self::send_rank_update_flag(world, guild_id, char_name, rank, banker, alt, true);
    }

    /// ZoneGuildManager::MemberRankUpdate with its `no_update` argument.
    pub fn send_rank_update_flag(
        world: &crate::servertalk::Link,
        guild_id: u32,
        char_name: &[u8],
        rank: u8,
        banker: bool,
        alt: bool,
        no_update: bool,
    ) {
        let mut s: ServerGuildRankUpdate_Struct = zeroed();
        s.guild_id = guild_id;
        s.rank = rank as u32;
        s.banker = if banker { 1 } else { 0 };
        s.alt = if alt { 1 } else { 0 };
        s.no_update = no_update as u8;
        strcpy(&mut s.member_name, char_name);
        world.send(crate::servertalk::OP_GUILD_RANK_UPDATE, pod::bytes(&s));
    }
}

impl crate::Server {
    /// BaseGuildManager::SetGuildURL / BaseGuildManager::SetGuildChannel (the row and the cache,
    /// then the guild refresh), then ZoneGuildManager::SendToWorldGuildURL /
    /// ZoneGuildManager::SendToWorldGuildChannel.
    pub(crate) async fn set_guild_url_or_channel(&mut self, gid: u32, url: bool, text: &str) {
        let Some(g) = self.guilds.guilds.get_mut(&gid) else {
            return;
        };
        if url {
            g.url = text.to_string();
        } else {
            g.channel = text.to_string();
        }
        let col = if url { "url" } else { "channel" };
        self.db
            .raw(&format!(
                // BaseGuildManager::UpdateDbGuildChannel, BaseGuildManager::UpdateDbGuildURL
                "UPDATE {} SET `{col}` = '{}' WHERE `id` = {gid}",
                self.db.t("guilds"),
                eq_db_repos::escape(text)
            ))
            .await;
        GuildManager::send_guild_refresh(&self.world, gid, false, true, false, false);
        let mut m: ServerOP_GuildMessage_Struct = zeroed();
        m.guild_id = gid;
        let (field, op) = if url {
            (&mut m.url, crate::servertalk::OP_GUILD_URL)
        } else {
            (&mut m.channel, crate::servertalk::OP_GUILD_CHANNEL)
        };
        strcpy(field, text.as_bytes());
        self.world.send(op, pod::bytes(&m));
    }

    /// EntityList::SendGuildURL / EntityList::SendGuildChannel: Client::SendGuildURL / SendGuildChannel to
    /// the guild's clients here (OP_GuildUpdate with the guild's current text).
    pub(crate) fn send_guild_url_or_channel(&mut self, gid: u32, url: bool) {
        if gid == GUILD_NONE {
            return;
        }
        let Some(b) = self.guilds.url_channel_packet(gid, url) else {
            return;
        };
        for c in self.entity.clients.values_mut() {
            if c.guild_id == gid {
                c.queue(OP_GuildUpdate, b.clone());
            }
        }
    }

    /// EntityList::GuildSetPreRoFBankerFlag: the banker flag of each member of that rank in
    /// this zone, saved and sent to world as a rank update (no rank change).
    async fn guild_set_pre_rof_banker_flag(&mut self, gid: u32, rank: u8, on: bool) {
        let members: Vec<(u32, Vec<u8>)> = self
            .entity
            .clients
            .values()
            .filter(|c| c.guild_id == gid && c.guildrank == rank)
            .map(|c| (c.character_id, c.name.clone()))
            .collect();
        for (char_id, name) in members {
            self.db
                .raw(&format!(
                    "UPDATE {} SET `banker` = {} WHERE `char_id` = {char_id}",
                    self.db.t("guild_members"),
                    u8::from(on)
                ))
                .await;
            let alt = GuildManager::get_char_info(&self.db, char_id)
                .await
                .is_some_and(|c| c.alt);
            GuildManager::send_rank_update_flag(&self.world, gid, &name, rank, on, alt, true);
        }
    }

    /// ZoneGuildManager::DescribeGuild: the "Guild Information" popup: name, leader, the count of
    /// each rank (GuildMembersRepository::GetGuildMembershipStats), tribute on and the favor.
    pub(crate) async fn describe_guild(&mut self, id: u16, gid: u32) {
        let Some(g) = self.guilds.get_guild(gid).cloned() else {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(0, &format!("Guild ID {gid} could not be found."));
            }
            return;
        };
        let sql = format!(
            "SELECT {}, SUM(CASE WHEN gm.tribute_enable = 1 THEN 1 ELSE 0 END) FROM {} gm WHERE gm.guild_id = '{gid}'",
            (1..=8)
                .map(|r| format!("SUM(CASE WHEN gm.`rank` = {r} THEN 1 ELSE 0 END)"))
                .collect::<Vec<_>>()
                .join(", "),
            self.db.t("guild_members")
        );
        let row = self
            .db
            .raw(&sql)
            .await
            .into_iter()
            .next()
            .unwrap_or_default();
        let stat = |i: usize| num(cell(&row, i));
        let leader = self.char_name_by_id(g.leader).await;
        let mut t = String::from("<table>");
        t += &format!(
            "<tr><td>Name</td><td><c \"#00FF00\">{}</c></td><td>Guild ID</td><td><c \"#00FF00\">{gid}</c></td></tr>",
            g.name
        );
        t += &format!(
            "<tr><td>Leader</td><td><c \"#F62217\">{leader}</c></td><td>Character ID</td><td><c \"#00FF00\">{}</c></td></tr>",
            g.leader
        );
        t += "<tr><td>.</td></tr><tr><td>Ranks</td><td>Quantity</td></tr>";
        for (i, name) in g.rank_names.iter().enumerate().skip(1) {
            t += &format!(
                "<tr><td>{name}</td><td><c \"#00FF00\">{}</c></td></tr>",
                stat(i - 1)
            );
        }
        t += "<tr><td>.</td></tr>";
        t += &format!(
            "<tr><td>Tribute On</td><td><c \"#F62217\">{}</c></td></tr>",
            stat(8)
        );
        t += &format!(
            "<tr><td>Total Tribute</td><td><c \"#F62217\">{}</c></td></tr></table>",
            g.tribute.favor
        );
        // strn0cpy into 4096 bytes
        let mut end = t.len().min(4095);
        while !t.is_char_boundary(end) {
            end -= 1;
        }
        t.truncate(end);
        self.send_popup_to_client(id, "Guild Information", &t, 0, 0, 0);
    }

    /// `ZoneGuildManager::ProcessWorldPacket` (zone/guild_mgr.cpp): the guild messages of world.
    pub async fn world_handle_guild_message(&mut self, op: u16, d: &[u8]) {
        use crate::servertalk::*;
        match op {
            OP_REFRESH_GUILD => {
                let Some(s) = pod::read::<ServerGuildRefresh_Struct>(d) else {
                    return;
                };
                self.guilds.refresh_guild(&self.db, s.guild_id).await;
                if s.motd != 0 {
                    self.send_guild_motd_to_guild(s.guild_id);
                }
                if s.name != 0 {
                    let list = self.guilds.make_guild_list();
                    for c in self.entity.clients.values_mut() {
                        c.queue(OP_GuildsList, list.clone());
                    }
                }
                if s.rank != 0 {
                    self.send_guild_spawn_appearance_for_guild(s.guild_id);
                }
            }
            OP_GUILD_CHAR_REFRESH => {
                let Some(s) = pod::read::<ServerGuildCharRefresh_Struct>(d) else {
                    return;
                };
                let gid = s.guild_id;
                let old_gid = s.old_guild_id;
                // the change of membership was made elsewhere: its open invitations here are void too
                self.guilds.pending_invites.remove(&{ s.char_id });
                let mut hall_bank = None;
                self.guilds.refresh_guild(&self.db, gid).await;
                if let Some(id) = self.entity.by_char_id(s.char_id) {
                    let was = self.cl(id).map_or(GUILD_NONE, |c| c.guild_id);
                    // Client::RefreshGuildInfo: the rank from the character's row (the guild is
                    // the message's, as world sent it)
                    if let Some(info) = GuildManager::get_char_info(&self.db, s.char_id).await
                        && let Some(c) = self.cl(id)
                    {
                        c.guildrank = if info.guild_id == GUILD_NONE {
                            GUILD_RANK_NONE
                        } else {
                            info.rank
                        };
                    }
                    if gid != was
                        && gid != GUILD_NONE
                        && gid != 0
                        && self
                            .zone
                            .as_ref()
                            .is_some_and(|z| z.zone_id == crate::guild_bank::GUILDHALL)
                    {
                        hall_bank = Some(id);
                    }
                    let c_name = self.cl(id).map(|c| c.name.clone());
                    if let Some(name) = c_name {
                        let motd = if gid == GUILD_NONE || gid == 0 {
                            self.guilds.make_guild_motd(GUILD_NONE, &name)
                        } else {
                            self.guilds.make_guild_motd(gid, &name)
                        };
                        let ranks = if gid != GUILD_NONE && gid != 0 {
                            self.guilds.make_guild_ranks_packets(gid, &name)
                        } else {
                            vec![]
                        };
                        let rank_names = if gid != GUILD_NONE && gid != 0 {
                            self.guilds.make_guild_rank_names_packets(gid)
                        } else {
                            vec![]
                        };
                        if let Some(c) = self.cl(id) {
                            c.guild_id = gid;
                            if gid == GUILD_NONE || gid == 0 {
                                c.guildrank = GUILD_RANK_NONE;
                            }
                            c.queue(OP_GuildMOTD, motd);
                            for (op, pkt) in ranks {
                                c.queue(op, pkt);
                            }
                            for (op, pkt) in rank_names {
                                c.queue(op, pkt);
                            }
                        }
                    }
                    self.send_appearance(id, APPEARANCE_GUILD_ID, gid, true);
                    self.client_update_who(id, 0);
                }
                if let Some(id) = hall_bank {
                    self.send_guild_bank(id).await;
                }
                // shortcut: joins send the whole member list, not OP_GuildMemberAdd
                // (ZoneGuildManager::MemberAdd); upgrade if a client shows stale rows
                if gid != GUILD_NONE && gid != 0 {
                    self.send_guild_members_list_to_guild(gid).await;
                }
                if old_gid != 0 && old_gid != GUILD_NONE && old_gid != gid {
                    self.send_guild_members_list_to_guild(old_gid).await;
                }
            }
            OP_DELETE_GUILD => {
                if d.len() < 4 {
                    return;
                }
                let gid = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                self.guilds.guilds.remove(&gid);
                let list = self.guilds.make_guild_list();
                let ids: Vec<u16> = self
                    .entity
                    .clients
                    .values()
                    .filter(|c| c.guild_id == gid)
                    .map(|c| c.id)
                    .collect();
                for id in ids {
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.guild_id = GUILD_NONE;
                        c.guildrank = GUILD_RANK_NONE;
                        c.guild_tribute_opt_in = false;
                    }
                    self.send_guild_active_tributes(id, GUILD_NONE);
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        // Client::SendGuildDeletePacket: GuildDelete_Struct {guild_id}
                        c.queue(OP_GuildDeleteGuild, gid.to_le_bytes().to_vec());
                        // GUILD_DISBANDED
                        c.message_string(259, 1377);
                        c.queue(OP_GuildsList, list.clone());
                    }
                    // Client::RefreshGuildInfo: the tag goes, and /who hears it
                    self.send_appearance(id, APPEARANCE_GUILD_ID, GUILD_NONE, true);
                    self.client_update_who(id, 0);
                }
            }
            // ServerOP_GuildRankUpdate: EntityList::SendGuildMemberRankAltBanker
            OP_GUILD_RANK_UPDATE => {
                let Some(s) = pod::read::<ServerGuildRankUpdate_Struct>(d) else {
                    return;
                };
                let name = pod::cstr(&s.member_name);
                let mut p = vec![0u8; 80];
                p[0..4].copy_from_slice(&s.guild_id.to_le_bytes());
                p[4..8].copy_from_slice(&s.rank.to_le_bytes());
                let n = name.len().min(63);
                p[8..8 + n].copy_from_slice(&name[..n]);
                let ab = (if s.alt != 0 { 2u32 } else { 0 }) | u32::from(s.banker != 0);
                p[72..76].copy_from_slice(&ab.to_le_bytes());
                let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
                for id in ids {
                    let Some(c) = self.cl(id) else { continue };
                    if c.guild_id == s.guild_id {
                        c.queue(OP_GuildMemberRankAltBanker, p.clone());
                    }
                    // a late update for a guild the character has since left must not change the rank in its new one
                    if c.name == name && c.guild_id == s.guild_id {
                        c.guildrank = s.rank as u8;
                        let gid = c.guild_id;
                        self.send_appearance(id, APPEARANCE_GUILD_RANK, s.rank, false);
                        let show = self.guilds.check_permission(
                            gid,
                            s.rank as u8,
                            GUILD_ACTION_DISPLAY_GUILD_NAME,
                        );
                        self.send_appearance(id, APPEARANCE_GUILD_SHOW, u32::from(show), true);
                    }
                }
            }
            OP_GUILD_MEMBER_UPDATE => {
                let Some(s) = pod::read::<ServerGuildMemberUpdate_Struct>(d) else {
                    return;
                };
                let mut gmus: GuildMemberUpdate_Struct = pod::zeroed();
                gmus.guild_id = s.guild_id;
                gmus.zone_id = s.zone_id as u16;
                gmus.instance_id = 0;
                gmus.last_seen = s.last_seen;
                gmus.member_name = s.member_name;
                let pkt = pod::to_vec(&gmus);
                for c in self.entity.clients.values_mut() {
                    if c.guild_id == s.guild_id {
                        c.queue(OP_GuildMemberUpdate, pkt.clone());
                    }
                }
            }
            OP_ONLINE_GUILD_MEMBERS_RESPONSE => {
                if d.len() < 8 {
                    return;
                }
                let from_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                let count = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
                let Some(cid) = self.entity.by_char_id(from_id) else {
                    return;
                };
                let Some(client) = self.cl(cid) else { return };
                let gid = client.guild_id;
                let mut offset = 8;
                for _ in 0..count {
                    let mut end = offset;
                    while end < d.len() && d[end] != 0 {
                        end += 1;
                    }
                    if end + 1 + 4 > d.len() {
                        break;
                    }
                    let name_bytes = &d[offset..end];
                    let zid = u32::from_le_bytes([d[end + 1], d[end + 2], d[end + 3], d[end + 4]]);
                    offset = end + 1 + 4;

                    let mut gmus: GuildMemberUpdate_Struct = pod::zeroed();
                    gmus.guild_id = gid;
                    gmus.zone_id = zid as u16;
                    gmus.instance_id = 1;
                    gmus.last_seen = crate::unix_now() as u32;
                    crate::pod::strcpy(&mut gmus.member_name, name_bytes);
                    client.queue(OP_GuildMemberUpdate, pod::to_vec(&gmus));
                }
            }
            OP_GUILD_PERMISSION_UPDATE => {
                let Some(s) = pod::read::<ServerGuildPermissionUpdate_Struct>(d) else {
                    return;
                };
                let gid = s.guild_id;
                let rank = s.rank;
                let func_id = s.function_id;
                let func_val = s.function_value;
                if let Some(g) = self.guilds.guilds.get_mut(&gid) {
                    if (func_id as usize) < g.permissions.len() {
                        let bit = rank_permission_bit(rank);
                        if func_val != 0 {
                            g.permissions[func_id as usize] |= bit;
                        } else {
                            g.permissions[func_id as usize] &= !bit;
                        }
                    }
                }
                let mut gu: GuildPermission_Struct = pod::zeroed();
                gu.action = GUILD_UPDATE_PERMISSIONS;
                gu.rank = rank;
                gu.function_id = func_id;
                gu.value = func_val;
                let pkt = pod::to_vec(&gu);
                for c in self.entity.clients.values_mut() {
                    if c.guild_id == gid {
                        c.queue(OP_GuildUpdate, pkt.clone());
                    }
                }
                if func_id == GUILD_ACTION_DISPLAY_GUILD_NAME {
                    self.send_guild_spawn_appearance_for_guild(gid);
                }
                // ZoneGuildManager::IsActionABankAction: a bank permission change sets the
                // banker flag of the rank's members here to whether the rank has all four
                if (GUILD_ACTION_BANK_DEPOSIT_ITEMS..=GUILD_ACTION_BANK_PROMOTE_ITEMS)
                    .contains(&func_id)
                {
                    let on = self.guilds.get_guild_banker_status(gid, rank as u8);
                    self.guild_set_pre_rof_banker_flag(gid, rank as u8, on)
                        .await;
                }
            }
            OP_GUILD_RANK_NAME_CHANGE => {
                let Some(s) = pod::read::<ServerGuildRankNameChange>(d) else {
                    return;
                };
                let gid = s.guild_id;
                let rank = s.rank;
                let rank_name = pod::cstr(&s.rank_name);
                let name_str = String::from_utf8_lossy(&rank_name).to_string();
                if let Some(g) = self.guilds.guilds.get_mut(&gid) {
                    if (rank as usize) < g.rank_names.len() {
                        g.rank_names[rank as usize] = name_str;
                    }
                }
                let mut pkt: GuildUpdateUCPStruct = pod::zeroed();
                pkt.action = GUILD_UPDATE_RANKS;
                pkt.payload[0..4].copy_from_slice(&rank.to_le_bytes());
                let limit = rank_name.len().min(75);
                pkt.payload[4..4 + limit].copy_from_slice(&rank_name[..limit]);
                let b = pod::to_vec(&pkt);
                for c in self.entity.clients.values_mut() {
                    if c.guild_id == gid {
                        c.queue(OP_GuildUpdate, b.clone());
                    }
                }
            }
            // EntityList::SendGuildMemberPublicNote: GuildMemberPublicNote_Struct {guild_id,
            // player_name[64], public_note[256]} to the guild's clients here
            OP_GUILD_MEMBER_PUBLIC_NOTE => {
                let Some(m) = pod::read::<ServerOP_GuildMessage_Struct>(d) else {
                    return;
                };
                let gid = m.guild_id;
                let mut b = vec![0u8; 324];
                b[..4].copy_from_slice(&gid.to_le_bytes());
                let name = pod::cstr(&m.player_name);
                let note = pod::cstr(&m.note);
                b[4..4 + name.len().min(63)].copy_from_slice(&name[..name.len().min(63)]);
                b[68..68 + note.len().min(255)].copy_from_slice(&note[..note.len().min(255)]);
                for c in self.entity.clients.values_mut() {
                    if c.guild_id == gid {
                        c.queue(OP_GuildMemberPublicNote, b.clone());
                    }
                }
            }
            OP_GUILD_URL | OP_GUILD_CHANNEL => {
                if let Some(m) = pod::read::<ServerOP_GuildMessage_Struct>(d) {
                    self.send_guild_url_or_channel(m.guild_id, op == OP_GUILD_URL);
                }
            }
            OP_GUILD_SEND_GUILD_LIST => {
                let list = self.guilds.make_guild_list();
                for c in self.entity.clients.values_mut() {
                    c.queue(OP_GuildsList, list.clone());
                }
            }
            // EntityList::SendGuildMemberLevel: GuildMemberLevel_Struct {guild_id, player_name[64], level}
            // to the guild's clients here
            OP_GUILD_MEMBER_LEVEL_UPDATE => {
                let Some(s) = pod::read::<ServerOP_GuildMessage_Struct>(d) else {
                    return;
                };
                let (gid, level) = (s.guild_id, s.player_level);
                let mut b = gid.to_le_bytes().to_vec();
                let mut name = [0u8; 64];
                let n = pod::cstr(&s.player_name);
                name[..n.len().min(63)].copy_from_slice(&n[..n.len().min(63)]);
                b.extend(name);
                b.extend(level.to_le_bytes());
                for c in self.entity.clients.values_mut() {
                    if c.guild_id == gid {
                        c.queue(OP_GuildMemberLevel, b.clone());
                    }
                }
            }
            OP_GUILD_MEMBER_REMOVE => {
                if let Some(s) = pod::read::<ServerOP_GuildMessage_Struct>(d) {
                    let name = pod::cstr(&s.player_name);
                    self.guild_member_removed(s.guild_id, &name);
                }
            }
            OP_GUILD_MEMBERS_LIST | OP_GUILD_MEMBER_ADD if d.len() >= 4 => {
                let gid = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                self.send_guild_members_list_to_guild(gid).await;
            }
            crate::lfg::OP_LFGUILD_UPDATE => self.world_lfguild_update(d),
            0x0070 | 0x0072 | 0x0073 | 0x0074 | 0x0075 | 0x0076 | 0x0077 => {
                self.world_guild_tribute_message(op, d).await;
            }
            _ => {}
        }
    }

    /// `EntityList::SendGuildMemberRemove`: the guild here is told (OP_GuildMemberDelete
    /// {guild_id, name[64]}), and the named client is out of it
    pub(crate) fn guild_member_removed(&mut self, gid: u32, name: &[u8]) {
        let mut b = gid.to_le_bytes().to_vec();
        b.resize(68, 0);
        let n = name.len().min(63);
        b[4..4 + n].copy_from_slice(&name[..n]);
        let ids: Vec<u16> = self
            .entity
            .clients
            .values()
            .filter(|c| c.guild_id == gid)
            .map(|c| c.id)
            .collect();
        for id in ids {
            let Some(c) = self.entity.clients.get_mut(&id) else {
                continue;
            };
            c.queue(OP_GuildMemberDelete, b.clone());
            if !c.name.eq_ignore_ascii_case(name) {
                continue;
            }
            c.guild_id = GUILD_NONE;
            c.guildrank = GUILD_RANK_NONE;
            c.guild_tribute_opt_in = false;
            self.send_guild_active_tributes(id, GUILD_NONE);
            let list = self.guilds.make_guild_list();
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.queue(OP_GuildsList, list);
            }
            self.send_appearance(id, APPEARANCE_GUILD_ID, GUILD_NONE, true);
            self.send_appearance(id, APPEARANCE_GUILD_RANK, u32::from(GUILD_RANK_NONE), true);
            self.client_update_who(id, 0);
        }
    }

    /// `ZoneGuildManager::SendToWorldMemberRemove`
    pub(crate) fn send_guild_member_remove(&mut self, gid: u32, name: &[u8]) {
        // a guildless character has nothing to be removed from (guild_mgr.cpp:1729): every guildless client would be told
        if gid == GUILD_NONE || gid == 0 {
            return;
        }
        let mut s: ServerOP_GuildMessage_Struct = pod::zeroed();
        s.guild_id = gid;
        strcpy(&mut s.player_name, name);
        // world's echo takes the guild from the client; without world it is done here (the member row is gone)
        if !self
            .world
            .send(crate::servertalk::OP_GUILD_MEMBER_REMOVE, pod::bytes(&s))
        {
            self.guild_member_removed(gid, name);
        }
    }

    /// ZoneGuildManager::SendToWorldMemberLevelUpdate for a client in a guild (Client::SetLevel): world
    /// passes it to every zone with members of the guild.
    pub(crate) fn guild_member_level_update(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !c.is_in_a_guild() {
            return;
        }
        let mut s: ServerOP_GuildMessage_Struct = pod::zeroed();
        s.guild_id = c.guild_id;
        s.player_level = u32::from(c.level);
        strcpy(&mut s.player_name, &crate::npc::remove_numbers(&c.name));
        self.world.send(
            crate::servertalk::OP_GUILD_MEMBER_LEVEL_UPDATE,
            pod::bytes(&s),
        );
    }

    pub fn send_guild_motd_to_guild(&mut self, guild_id: u32) {
        if guild_id == GUILD_NONE || guild_id == 0 {
            return;
        }
        for c in self.entity.clients.values_mut() {
            if c.guild_id == guild_id {
                let motd = self.guilds.make_guild_motd(guild_id, &c.name);
                c.queue(OP_GuildMOTD, motd);
            }
        }
    }

    pub fn send_guild_spawn_appearance_for_guild(&mut self, guild_id: u32) {
        if guild_id == GUILD_NONE || guild_id == 0 {
            return;
        }
        let client_ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| c.guild_id == guild_id)
            .map(|(&id, _)| id)
            .collect();
        for id in client_ids {
            let Some(c) = self.cl(id) else { continue };
            let rank = c.guildrank;
            let display =
                if self
                    .guilds
                    .check_permission(guild_id, rank, GUILD_ACTION_DISPLAY_GUILD_NAME)
                {
                    1
                } else {
                    0
                };
            self.send_appearance(id, APPEARANCE_GUILD_ID, guild_id, true);
            self.send_appearance(id, APPEARANCE_GUILD_RANK, rank as u32, true);
            self.send_appearance(id, APPEARANCE_GUILD_SHOW, display, true);
            self.client_update_who(id, 0);
        }
    }

    /// EntityList::SendGuildMembersList: Client::SendGuildMembersList to the guild's clients
    /// here: the member list headed by the guild's name, then the MOTD, the channel and the URL
    /// (the list clears those in the client).
    pub async fn send_guild_members_list_to_guild(&mut self, guild_id: u32) {
        if guild_id == GUILD_NONE || guild_id == 0 {
            return;
        }
        let gname = self
            .guilds
            .get_guild_name(guild_id)
            .unwrap_or_default()
            .to_string();
        let Some(buf) = GuildManager::make_guild_members(&self.db, guild_id, &gname).await else {
            return;
        };
        let extra: Vec<Vec<u8>> = [false, true]
            .iter()
            .filter_map(|&url| self.guilds.url_channel_packet(guild_id, url))
            .collect();
        for c in self.entity.clients.values_mut() {
            if c.guild_id == guild_id {
                c.queue(OP_GuildMemberList, buf.clone());
                c.queue(OP_GuildMOTD, self.guilds.make_guild_motd(guild_id, &c.name));
                for p in &extra {
                    c.queue(OP_GuildUpdate, p.clone());
                }
            }
        }
    }
}

fn num(c: Option<String>) -> i64 {
    c.and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0)
}

fn str_val(c: Option<String>) -> String {
    c.unwrap_or_default()
}

fn process_guild_member_row(row: &[Option<Vec<u8>>]) -> CharGuildInfo {
    let mut info = CharGuildInfo {
        char_id: num(cell(row, 0)) as u32,
        char_name: str_val(cell(row, 1)),
        class_: num(cell(row, 2)) as u8,
        level: num(cell(row, 3)) as u16,
        time_last_on: num(cell(row, 4)) as u32,
        zone_id: num(cell(row, 5)) as u32,
        guild_id: num(cell(row, 6)) as u32,
        rank: num(cell(row, 7)) as u8,
        tribute_enable: num(cell(row, 8)) != 0,
        total_tribute: num(cell(row, 9)) as u32,
        last_tribute: num(cell(row, 10)) as u32,
        banker: num(cell(row, 11)) != 0,
        public_note: str_val(cell(row, 12)),
        alt: num(cell(row, 13)) != 0,
        online: num(cell(row, 14)) != 0,
    };
    if info.guild_id == 0 {
        info.guild_id = GUILD_NONE;
    }
    if info.rank > GUILD_MAX_RANK + 1 {
        info.rank = GUILD_RANK_NONE;
    }
    info
}

impl crate::Server {
    /// GuildManager::GetCharInfo: other characters' rows are read after the queued saves.
    pub(crate) async fn char_info(&self, char_id: u32) -> Option<CharGuildInfo> {
        self.writer.flush_all().await.ok()?;
        GuildManager::get_char_info(&self.db, char_id).await
    }

    pub(crate) async fn char_info_by_name(&self, name: &str) -> Option<CharGuildInfo> {
        self.writer.flush_all().await.ok()?;
        GuildManager::get_char_info_by_name(&self.db, name).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guild a client joins or leaves reaches world's who list (`SendGuildSpawnAppearance` ends with
    /// `UpdateWho`): world picks the zones of a guild message by the guild ids of that list, so without it
    /// a new member's zone got no guild chat from elsewhere until the member zoned.
    #[tokio::test(flavor = "current_thread")]
    async fn a_guild_change_reaches_world_s_who_list() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::servertalk::{LinkEvent, OP_CLIENT_LIST, OP_GUILD_CHAR_REFRESH};
        use crate::structs::emu::ServerClientList_Struct;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Joiner".to_vec();
        c.account_id = 7;
        c.character_id = 9;
        c.guild_id = GUILD_NONE;
        c.data_loaded = true;
        let id = s.entity.add_client(c);
        // the guild ids world was told for the client, in order
        let mut told = |s: &mut crate::Server| -> Vec<u32> {
            let _ = s;
            let mut out = vec![];
            while let Ok(f) = rx.try_recv() {
                if let Some((op, d)) = eq_servertalk::parse_message(&f[5..])
                    && op == OP_CLIENT_LIST
                {
                    let who: ServerClientList_Struct = pod::read(d).unwrap();
                    out.push({ who.guild_id });
                }
            }
            out
        };
        // ServerOP_GuildCharRefresh: the character is in guild 5 now, then in none
        let refresh = |guild_id: u32, old_guild_id: u32| {
            pod::to_vec(&ServerGuildCharRefresh_Struct {
                guild_id,
                old_guild_id,
                char_id: 9,
            })
        };
        s.world_handle_guild_message(OP_GUILD_CHAR_REFRESH, &refresh(5, GUILD_NONE))
            .await;
        assert_eq!(s.entity.clients[&id].guild_id, 5);
        assert_eq!(told(&mut s), [5]);
        // a permission change that shows or hides the guild's name, a rank change of the guild
        s.send_guild_spawn_appearance_for_guild(5);
        assert_eq!(told(&mut s), [5]);
        s.world_handle_guild_message(OP_GUILD_CHAR_REFRESH, &refresh(GUILD_NONE, 5))
            .await;
        assert_eq!(told(&mut s), [GUILD_NONE]);
    }

    /// `ZoneGuildManager::RemoveMember` -> `ServerOP_GuildMemberRemove` -> `EntityList::SendGuildMemberRemove`
    /// (guild.cpp:740): a member removed from another zone is out of the guild there and the guild there is told.
    /// Before, the removed member kept tag, rank, chat and bank rights until zoning.
    #[tokio::test(flavor = "current_thread")]
    async fn a_member_removed_from_another_zone_is_out_of_the_guild() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = vec![];
        for n in ["Gone", "Stays"] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = n.into();
            c.guild_id = 5;
            c.guildrank = 8;
            ids.push(s.entity.add_client(c));
        }
        let mut m: ServerOP_GuildMessage_Struct = pod::zeroed();
        m.guild_id = 5;
        strcpy(&mut m.player_name, b"Gone");
        s.world_handle_guild_message(crate::servertalk::OP_GUILD_MEMBER_REMOVE, pod::bytes(&m))
            .await;
        assert_eq!(s.entity.clients[&ids[0]].guild_id, GUILD_NONE);
        assert_eq!(s.entity.clients[&ids[1]].guild_id, 5);
        for id in ids {
            let out = &s.entity.clients[&id].outbox;
            assert!(
                out.iter()
                    .any(|(o, d)| *o == OP_GuildMemberDelete && d.len() == 68)
            );
        }
    }

    /// `BaseGuildManager::UpdateDbDeleteGuild` (guild_base.cpp:545-595): a guild with items in its bank is not
    /// deleted, and a deleted one takes its `guild_tributes` row. Before, the items were left behind for good.
    #[tokio::test]
    async fn a_guild_with_a_full_bank_is_not_deleted() {
        let tables = [
            ("guilds", "1 = 0"),
            ("guild_ranks", "1 = 0"),
            ("guild_permissions", "1 = 0"),
            ("guild_members", "1 = 0"),
            ("guild_bank", "1 = 0"),
            ("guild_tributes", "1 = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let mut m = GuildManager::new();
            db.raw(&format!(
                "INSERT INTO {} (`id`, `name`, `leader`, `motd`, `motd_setter`, `channel`, `url`, `favor`) VALUES (5, 'Kept', 1, '', '', '', '', 0)",
                db.t("guilds")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (`guild_id`, `area`, `slot`, `item_id`, `quantity`) VALUES (5, 1, 0, 1001, 1)",
                db.t("guild_bank")
            ))
            .await;
            assert!(!m.delete_guild(&db, 5).await);
            let left = |t: &str| format!("SELECT COUNT(*) FROM {}", db.t(t));
            assert_eq!(db.raw(&left("guilds")).await[0][0].as_deref(), Some(&b"1"[..]));
            db.raw(&format!("DELETE FROM {}", db.t("guild_bank"))).await;
            assert!(m.delete_guild(&db, 5).await);
            assert_eq!(db.raw(&left("guilds")).await[0][0].as_deref(), Some(&b"0"[..]));
        })
        .await;
    }

    /// `GuildUpdateRanks` (client_packet.cpp:8819): the rank and its name are in the payload at offset 80, like the
    /// permissions. Before, they were read from the unused bytes before it, and renaming a rank did not work.
    #[tokio::test(flavor = "current_thread")]
    async fn a_renamed_rank_is_read_from_the_payload() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut g = Guild {
            id: 5,
            ..Default::default()
        };
        g.permissions[GUILD_ACTION_RANKS_CHANGE_RANK_NAMES as usize] = 0xFF;
        s.guilds.guilds.insert(5, g);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.guild_id = 5;
        c.guildrank = GUILD_LEADER;
        let id = s.entity.add_client(c);
        let mut p = vec![0u8; 160];
        p[..4].copy_from_slice(&GUILD_UPDATE_RANKS.to_le_bytes());
        p[80..84].copy_from_slice(&3u32.to_le_bytes());
        p[84..91].copy_from_slice(b"Keepers");
        s.handle_guild_update(id, &p).await;
        assert_eq!(s.guilds.get_guild(5).unwrap().rank_names[3], "Keepers");
    }

    /// `ServerOP_DeleteGuild` (guild_mgr.cpp:386-420) is what clears a deleted guild's members, in the deleting zone
    /// too. Before, that zone cleared them first, so they got no delete packet and kept the guild tag.
    #[tokio::test(flavor = "current_thread")]
    async fn deleting_a_guild_leaves_the_members_to_worlds_message() {
        use crate::client::{Client, ClientState, ConnState};
        let tables = [
            ("guilds", "1 = 0"),
            ("guild_ranks", "1 = 0"),
            ("guild_permissions", "1 = 0"),
            ("guild_members", "1 = 0"),
            ("guild_bank", "1 = 0"),
            ("guild_tributes", "1 = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) = crate::itest::server(0, db, vec![]);
            s.guilds.guilds.insert(
                5,
                Guild {
                    id: 5,
                    ..Default::default()
                },
            );
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.guild_id = 5;
            c.guildrank = GUILD_LEADER;
            let id = s.entity.add_client(c);
            s.handle_guild_delete(id, &[]).await;
            s.world_handle_guild_message(crate::servertalk::OP_DELETE_GUILD, &5u32.to_le_bytes())
                .await;
            let c = &s.entity.clients[&id];
            assert_eq!(c.guild_id, GUILD_NONE);
            let ops: Vec<_> = c.outbox.iter().map(|o| o.0).collect();
            assert!(ops.contains(&OP_GuildDeleteGuild));
            assert!(ops.contains(&OP_SpawnAppearance), "the tag goes");
        })
        .await;
    }

    /// `Handle_OP_GuildDemote` (client_packet.cpp:8064): the banker flag follows the new rank. Before, a demoted
    /// member stayed a banker and could still take banker-only items.
    #[tokio::test(flavor = "current_thread")]
    async fn a_demoted_member_stops_being_a_banker() {
        use crate::client::{Client, ClientState, ConnState};
        let tables = [("guild_members", "1 = 0"), ("character_data", "1 = 0")];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            db.raw(&format!(
                "INSERT INTO {} (`id`, `account_id`, `name`) VALUES (2, 9002, 'Second')",
                db.t("character_data")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (`char_id`, `guild_id`, `rank`, `tribute_enable`, `total_tribute`, `last_tribute`, `banker`, `public_note`, `alt`, `online`) VALUES (2, 5, 2, 0, 0, 0, 1, '', 0, 0)",
                db.t("guild_members")
            ))
            .await;
            s.guilds.guilds.insert(
                5,
                Guild {
                    id: 5,
                    ..Default::default()
                },
            );
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = b"Second".to_vec();
            c.character_id = 2;
            c.guild_id = 5;
            c.guildrank = 2;
            let id = s.entity.add_client(c);
            // GuildDemoteStruct: name[64], target[64], rank
            let mut d = vec![0u8; 132];
            d[..6].copy_from_slice(b"Second");
            d[64..70].copy_from_slice(b"Second");
            d[128..132].copy_from_slice(&3u32.to_le_bytes());
            s.handle_guild_demote(id, &d).await;
            let row = db
                .raw(&format!("SELECT `rank`, `banker` FROM {}", db.t("guild_members")))
                .await;
            assert_eq!(row[0][0].as_deref(), Some(&b"3"[..]));
            assert_eq!(row[0][1].as_deref(), Some(&b"0"[..]));
        })
        .await;
    }

    /// Handle_OP_GuildUpdate (GuildUpdateURL): the URL is kept and world told
    /// (ServerOP_RefreshGuild, ServerOP_GuildURL); world's ServerOP_GuildURL then sends it to the
    /// guild's clients (EntityList::SendGuildURL). Before, the change was dropped.
    #[tokio::test(flavor = "current_thread")]
    async fn a_new_guild_url_is_kept_and_reaches_the_guild() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::servertalk::{OP_GUILD_URL, OP_REFRESH_GUILD};
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.guilds.guilds.insert(
            5,
            Guild {
                id: 5,
                ..Default::default()
            },
        );
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.guild_id = 5;
        let id = s.entity.add_client(c);
        let mut p: GuildUpdateURLAndChannel_Struct = zeroed();
        p.action = GUILD_UPDATE_URL;
        strcpy(&mut p.text, b"https://guild.example");
        s.handle_guild_update(id, pod::bytes(&p)).await;
        assert_eq!(s.guilds.get_guild(5).unwrap().url, "https://guild.example");
        let sent: Vec<(u16, Vec<u8>)> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| (u16::from_le_bytes([f[9], f[10]]), f[11..].to_vec()))
            .collect();
        let ops: Vec<u16> = sent.iter().map(|x| x.0).collect();
        assert_eq!(ops, [OP_REFRESH_GUILD, OP_GUILD_URL]);
        s.world_handle_guild_message(OP_GUILD_URL, &sent[1].1).await;
        let out: Vec<&Vec<u8>> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_GuildUpdate)
            .map(|(_, d)| d)
            .collect();
        assert_eq!(out.len(), 1);
        assert_eq!(&out[0][..4], &GUILD_UPDATE_URL.to_le_bytes());
        assert!(out[0][80..].starts_with(b"https://guild.example\0"));
    }

    /// Handle_OP_GuildPublicNote reads the target from `GuildUpdate_PublicNote.target` (offset
    /// 68) and world's ServerOP_GuildMemberPublicNote sends OP_GuildMemberPublicNote to the
    /// guild. Before, the target was read from the note's bytes and only this zone's member list
    /// was sent again.
    #[tokio::test(flavor = "current_thread")]
    async fn a_public_note_names_its_target_and_reaches_the_guild() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::servertalk::OP_GUILD_MEMBER_PUBLIC_NOTE;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.guild_id = 5;
        let id = s.entity.add_client(c);
        let mut p = vec![0u8; 388];
        p[4..9].copy_from_slice(b"Owner");
        p[68..74].copy_from_slice(b"Target");
        p[132..136].copy_from_slice(b"note");
        s.handle_guild_public_note(id, &p).await;
        // no database here: the target is not found, by its name
        let said: Vec<String> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_SpecialMesg)
            .map(|(_, d)| String::from_utf8_lossy(d).to_string())
            .collect();
        assert!(
            said.iter().any(|m| m.contains("Unable to find 'Target'")),
            "{said:?}"
        );
        let mut m: ServerOP_GuildMessage_Struct = zeroed();
        m.guild_id = 5;
        strcpy(&mut m.player_name, b"Target");
        strcpy(&mut m.note, b"a fine tank");
        s.world_handle_guild_message(OP_GUILD_MEMBER_PUBLIC_NOTE, pod::bytes(&m))
            .await;
        let out: Vec<&Vec<u8>> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_GuildMemberPublicNote)
            .map(|(_, d)| d)
            .collect();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].len(), 324);
        assert_eq!(&out[0][..4], &5u32.to_le_bytes());
        assert!(out[0][4..].starts_with(b"Target\0"));
        assert!(out[0][68..].starts_with(b"a fine tank\0"));
    }

    /// ServerOP_DeleteGuild: a member here is told with OP_GuildDeleteGuild and GUILD_DISBANDED
    /// and leaves the guild tribute. Before, it got a plain text message only.
    #[tokio::test(flavor = "current_thread")]
    async fn a_deleted_guild_sends_the_delete_packet() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.guild_id = 5;
        c.guild_tribute_opt_in = true;
        let id = s.entity.add_client(c);
        s.world_handle_guild_message(crate::servertalk::OP_DELETE_GUILD, &5u32.to_le_bytes())
            .await;
        let c = &s.entity.clients[&id];
        assert_eq!((c.guild_id, c.guild_tribute_opt_in), (GUILD_NONE, false));
        let del: Vec<&Vec<u8>> = c
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_GuildDeleteGuild)
            .map(|(_, d)| d)
            .collect();
        assert_eq!(del, [&5u32.to_le_bytes().to_vec()]);
        assert!(
            c.outbox
                .iter()
                .any(|(o, d)| *o == OP_SimpleMessage && d[..4] == 1377u32.to_le_bytes())
        );
    }

    /// EntityList::SendGuildMembersList: the list is headed by the guild's name and followed by
    /// the MOTD, the channel and the URL. Before, it carried the member's own name and nothing
    /// followed, so the guild window lost its channel and URL.
    #[tokio::test(flavor = "current_thread")]
    async fn the_member_list_names_the_guild_and_resends_motd_channel_url() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.guilds.guilds.insert(
            5,
            Guild {
                id: 5,
                name: "Fivers".into(),
                url: "u".into(),
                channel: "c".into(),
                ..Default::default()
            },
        );
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.name = b"Member".to_vec();
        c.guild_id = 5;
        let id = s.entity.add_client(c);
        s.send_guild_members_list_to_guild(5).await;
        let out = &s.entity.clients[&id].outbox;
        let ops: Vec<_> = out.iter().map(|(o, _)| *o).collect();
        assert_eq!(
            ops,
            [
                OP_GuildMemberList,
                OP_GuildMOTD,
                OP_GuildUpdate,
                OP_GuildUpdate
            ]
        );
        assert!(out[0].1.starts_with(b"Fivers\0"));
        assert_eq!(&out[2].1[..4], &GUILD_UPDATE_CHANNEL.to_le_bytes());
        assert_eq!(&out[3].1[..4], &GUILD_UPDATE_URL.to_le_bytes());
    }

    /// ServerOP_GuildPermissionUpdate of a bank permission: the members of that rank here get
    /// their banker flag from whether the rank now has all four bank permissions
    /// (EntityList::GuildSetPreRoFBankerFlag). Before, the flag never followed the permissions.
    #[tokio::test(flavor = "current_thread")]
    async fn a_bank_permission_change_sets_the_rank_s_banker_flag() {
        use crate::client::Client;
        use crate::servertalk::{OP_GUILD_PERMISSION_UPDATE, OP_GUILD_RANK_UPDATE};
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let mut g = Guild {
            id: 5,
            ..Default::default()
        };
        // rank 3 has deposit, promote and view, not withdraw
        g.permissions[GUILD_ACTION_BANK_WITHDRAW_ITEMS as usize] &= !rank_permission_bit(3);
        for a in [
            GUILD_ACTION_BANK_DEPOSIT_ITEMS,
            GUILD_ACTION_BANK_PROMOTE_ITEMS,
            GUILD_ACTION_BANK_VIEW_ITEMS,
        ] {
            g.permissions[a as usize] |= rank_permission_bit(3);
        }
        s.guilds.guilds.insert(5, g);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.name = b"Banky".to_vec();
        c.guild_id = 5;
        c.guildrank = 3;
        s.entity.add_client(c);
        let update = |value: u32| {
            let mut u: ServerGuildPermissionUpdate_Struct = zeroed();
            u.guild_id = 5;
            u.rank = 3;
            u.function_id = GUILD_ACTION_BANK_WITHDRAW_ITEMS;
            u.function_value = value;
            pod::to_vec(&u)
        };
        let banker = |rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>| {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter(|f| u16::from_le_bytes([f[9], f[10]]) == OP_GUILD_RANK_UPDATE)
                .map(|f| {
                    pod::read::<ServerGuildRankUpdate_Struct>(&f[11..])
                        .unwrap()
                        .banker
                })
                .collect::<Vec<u32>>()
        };
        s.world_handle_guild_message(OP_GUILD_PERMISSION_UPDATE, &update(1))
            .await;
        assert_eq!(banker(&mut rx), [1]);
        s.world_handle_guild_message(OP_GUILD_PERMISSION_UPDATE, &update(0))
            .await;
        assert_eq!(banker(&mut rx), [0]);
    }

    /// #guild info [id] -> ZoneGuildManager::DescribeGuild: a popup with the guild, its leader,
    /// the ranks and the tribute; an unknown id is named. Before, one line with the MOTD.
    #[tokio::test(flavor = "current_thread")]
    async fn guild_info_shows_the_guild_information_popup() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.guilds.guilds.insert(
            5,
            Guild {
                id: 5,
                name: "Fivers".into(),
                ..Default::default()
            },
        );
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.gm = 1;
        let id = s.entity.add_client(c);
        s.handle_gm_guild_command(id, "info 5").await;
        let popup = s.entity.clients[&id]
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_OnLevelMessage)
            .map(|(_, d)| String::from_utf8_lossy(d).to_string())
            .expect("a popup");
        assert!(popup.contains("Guild Information") && popup.contains("Fivers"));
        assert!(popup.contains("Recruit"), "the rank names");
        s.handle_gm_guild_command(id, "info 6").await;
        assert!(s.entity.clients[&id].outbox.iter().any(|(_, d)| {
            String::from_utf8_lossy(d).contains("Guild ID 6 could not be found.")
        }));
    }

    /// ServerOP_GuildCharRefresh -> Client::RefreshGuildInfo: a character put into a guild from
    /// another zone gets its rank from its guild_members row. Before, it kept no rank (0) here.
    #[tokio::test(flavor = "current_thread")]
    async fn a_char_refresh_reads_the_rank_from_the_row() {
        use mysql_async::prelude::Queryable;
        let Some(pool) = crate::itest::db_pool().await else {
            return;
        };
        let cid: Option<u32> = pool
            .get_conn()
            .await
            .unwrap()
            .query_first(
                "SELECT id FROM character_data WHERE deleted_at IS NULL ORDER BY id LIMIT 1",
            )
            .await
            .unwrap();
        pool.disconnect().await.ok();
        let Some(cid) = cid else { return };
        let filter = format!("id = {cid}");
        let tables = [
            ("character_data", filter.as_str()),
            ("guild_members", "char_id = 0"),
            ("guilds", "id = 0"),
            ("guild_ranks", "guild_id = 0"),
            ("guild_permissions", "guild_id = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let mut conn = db.conn().await.unwrap();
            conn.query_drop(format!(
                "INSERT INTO {} (char_id, guild_id, `rank`, tribute_enable, total_tribute, last_tribute, banker, public_note, alt, online) VALUES ({cid}, 5, 3, 0, 0, 0, 0, '', 0, 0)",
                db.t("guild_members")
            ))
            .await
            .unwrap();
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.character_id = cid;
            c.guild_id = GUILD_NONE;
            let id = s.entity.add_client(c);
            let refresh = pod::to_vec(&ServerGuildCharRefresh_Struct {
                guild_id: 5,
                old_guild_id: GUILD_NONE,
                char_id: cid,
            });
            s.world_handle_guild_message(crate::servertalk::OP_GUILD_CHAR_REFRESH, &refresh)
                .await;
            let c = &s.entity.clients[&id];
            assert_eq!((c.guild_id, c.guildrank), (5, 3));
        })
        .await;
    }

    #[test]
    fn permission_bit_checks_all_ranks() {
        // perm_value = 128 (0b10000000): rank 1 only
        assert!(check_permission_val(128, 1));
        assert!(!check_permission_val(128, 2));
        assert!(!check_permission_val(128, 3));
        assert!(!check_permission_val(128, 4));
        assert!(!check_permission_val(128, 5));
        assert!(!check_permission_val(128, 6));
        assert!(!check_permission_val(128, 7));
        assert!(!check_permission_val(128, 8));

        // perm_value = 224 (0b11100000): ranks 1, 2, 3 (Leader, Senior Officer, Officer)
        assert!(check_permission_val(224, 1));
        assert!(check_permission_val(224, 2));
        assert!(check_permission_val(224, 3));
        assert!(!check_permission_val(224, 4));
        assert!(!check_permission_val(224, 5));
        assert!(!check_permission_val(224, 6));
        assert!(!check_permission_val(224, 7));
        assert!(!check_permission_val(224, 8));

        // perm_value = 248 (0b11111000): ranks 1..=5
        assert!(check_permission_val(248, 1));
        assert!(check_permission_val(248, 2));
        assert!(check_permission_val(248, 3));
        assert!(check_permission_val(248, 4));
        assert!(check_permission_val(248, 5));
        assert!(!check_permission_val(248, 6));
        assert!(!check_permission_val(248, 7));
        assert!(!check_permission_val(248, 8));

        // perm_value = 255 (0b11111111): ranks 1..=8
        for rank in 1..=8 {
            assert!(check_permission_val(255, rank));
        }

        // Rank 0 (none) and rank > 8 must always be denied
        assert!(!check_permission_val(255, 0));
        assert!(!check_permission_val(255, 9));
        assert!(!check_permission_val(128, 0));
        assert!(!check_permission_val(224, 0));
    }

    #[test]
    fn default_permissions_verify_upstream_behavior() {
        let mut mgr = GuildManager::new();
        let g = Guild {
            id: 1,
            name: "Test Guild".to_string(),
            leader: 100,
            ..Default::default()
        };
        mgr.guilds.insert(1, g);

        // MembersInvite (7): default 224 -> Leader (1), Sr Officer (2), Officer (3) allowed; Member (5) denied
        assert!(mgr.check_permission(1, GUILD_LEADER, GUILD_ACTION_MEMBERS_INVITE));
        assert!(mgr.check_permission(1, GUILD_SENIOR_OFFICER, GUILD_ACTION_MEMBERS_INVITE));
        assert!(mgr.check_permission(1, GUILD_OFFICER, GUILD_ACTION_MEMBERS_INVITE));
        assert!(!mgr.check_permission(1, GUILD_MEMBER, GUILD_ACTION_MEMBERS_INVITE));
        assert!(!mgr.check_permission(1, GUILD_RECRUIT, GUILD_ACTION_MEMBERS_INVITE));

        // MembersDemote (9): default 128 -> Leader (1) only
        assert!(mgr.check_permission(1, GUILD_LEADER, GUILD_ACTION_MEMBERS_DEMOTE));
        assert!(!mgr.check_permission(1, GUILD_OFFICER, GUILD_ACTION_MEMBERS_DEMOTE));

        // GuildChatSpeakIn (20): default 255 -> everyone in guild allowed
        for rank in 1..=8 {
            assert!(mgr.check_permission(1, rank, GUILD_ACTION_GUILD_CHAT_SPEAK_IN));
        }
        assert!(!mgr.check_permission(1, GUILD_RANK_NONE, GUILD_ACTION_GUILD_CHAT_SPEAK_IN));
    }

    #[test]
    fn rank_changes_only_go_below_the_actor() {
        assert!(may_set_rank(
            GUILD_LEADER,
            GUILD_OFFICER,
            GUILD_SENIOR_OFFICER
        ));
        assert!(may_set_rank(GUILD_OFFICER, GUILD_RECRUIT, GUILD_MEMBER));
        // an officer cannot make someone leader, equal to himself, or touch a peer or superior
        assert!(!may_set_rank(GUILD_OFFICER, GUILD_RECRUIT, GUILD_LEADER));
        assert!(!may_set_rank(GUILD_OFFICER, GUILD_RECRUIT, GUILD_OFFICER));
        assert!(!may_set_rank(GUILD_OFFICER, GUILD_OFFICER, GUILD_MEMBER));
        assert!(!may_set_rank(GUILD_OFFICER, GUILD_LEADER, GUILD_MEMBER));
        // not a rank at all
        assert!(!may_set_rank(GUILD_LEADER, GUILD_RECRUIT, 0));
        assert!(!may_set_rank(GUILD_LEADER, GUILD_RECRUIT, 9));
    }

    #[test]
    fn a_demotion_only_goes_down() {
        assert_eq!(
            demoted_rank(GUILD_OFFICER, u32::from(GUILD_MEMBER)),
            Some(GUILD_MEMBER)
        );
        // the leader's rank, the rank held, past Recruit, and values that a cast turns into 0 and 1
        for new in [1, 3, 9, 256, 257] {
            assert_eq!(demoted_rank(GUILD_OFFICER, new), None, "{new}");
        }
    }

    #[test]
    fn guild_list_cereal_serialization() {
        let mut mgr = GuildManager::new();
        mgr.guilds.insert(
            10,
            Guild {
                id: 10,
                name: "Knights".to_string(),
                ..Default::default()
            },
        );
        let b = mgr.make_guild_list();
        assert_eq!(b.len(), 64 + 4 + 4 + 8 + 4 + 8 + 7);
        assert_eq!(&b[64..68], &1u32.to_le_bytes()); // 1 guild
        assert_eq!(&b[68..72], &8u32.to_le_bytes()); // "Knights\0" len = 8
        assert_eq!(&b[72..80], &1u64.to_le_bytes()); // vector count = 1
        assert_eq!(&b[80..84], &10u32.to_le_bytes()); // id = 10
        assert_eq!(&b[84..92], &7u64.to_le_bytes()); // string len = 7
        assert_eq!(&b[92..], b"Knights");
    }

    /// a rank update for a guild the character no longer belongs to leaves the rank alone
    #[tokio::test(flavor = "current_thread")]
    async fn a_late_rank_update_of_another_guild_changes_nothing() {
        let (mut s, _rx) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.name = b"Ann".to_vec();
        c.guild_id = 6;
        c.guildrank = GUILD_MEMBER;
        let id = s.entity.add_client(c);
        let mut u: ServerGuildRankUpdate_Struct = zeroed();
        strcpy(&mut u.member_name, b"Ann");
        u.rank = u32::from(GUILD_LEADER);
        // an update for guild 5 (her old guild) arrives
        u.guild_id = 5;
        s.world_handle_guild_message(crate::servertalk::OP_GUILD_RANK_UPDATE, pod::bytes(&u))
            .await;
        assert_eq!(s.entity.clients[&id].guildrank, GUILD_MEMBER);
        // one for her own guild applies
        u.guild_id = 6;
        s.world_handle_guild_message(crate::servertalk::OP_GUILD_RANK_UPDATE, pod::bytes(&u))
            .await;
        assert_eq!(s.entity.clients[&id].guildrank, GUILD_LEADER);
    }
    /// found by the world-link fuzz: a permission update with a rank above 8 (or 0) shifted a u8 by a
    /// negative or too large amount and panicked. Ranks 1-8 set or clear their bit, others change nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_permission_update_with_an_extreme_rank_does_not_panic() {
        let (mut s, _rx) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.guilds.guilds.insert(
            3,
            Guild {
                id: 3,
                ..Guild::default()
            },
        );
        let before = s.guilds.guilds[&3].permissions;
        let mut u: ServerGuildPermissionUpdate_Struct = zeroed();
        u.guild_id = 3;
        u.function_id = 2;
        u.function_value = 1;
        for rank in [0u32, 9, 100, u32::MAX] {
            u.rank = rank;
            s.world_handle_guild_message(
                crate::servertalk::OP_GUILD_PERMISSION_UPDATE,
                pod::bytes(&u),
            )
            .await;
        }
        assert_eq!(s.guilds.guilds[&3].permissions, before);
        u.rank = 8;
        s.world_handle_guild_message(
            crate::servertalk::OP_GUILD_PERMISSION_UPDATE,
            pod::bytes(&u),
        )
        .await;
        assert_eq!(s.guilds.guilds[&3].permissions[2], before[2] | 1);
    }
}
