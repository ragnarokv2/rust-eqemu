//! `EvolveXPWindowSendDetails_Struct` (a header the layout dump does not reach), written by hand,
//! plus cross-checks: generated layouts against `sizeof` printed by the C++ oracle
//! compiled from the current headers (`consts::*::size`).
#![allow(non_camel_case_types, non_snake_case)]

use crate::consts::{eq::size as es, rof2::size as rs};
use crate::structs::{emu, rof2};
use core::mem::size_of;

/// `RoF2::structs::EvolveXPWindowSendDetails_Struct` header (serialize_data follows)
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct EvolveXPWindowSendDetails_Struct {
    pub action: u32,
    pub item1_unique_id: u64,
    pub item2_unique_id: u64,
    pub compatibility: u32,
    pub max_transfer_level: u32,
    pub item1_present: u8,
    pub item2_present: u8,
}
crate::pod::pod!(EvolveXPWindowSendDetails_Struct {
    action,
    item1_unique_id,
    item2_unique_id,
    compatibility,
    max_transfer_level,
    item1_present,
    item2_present
});

// sizeof-only RoF2 wire structs: sizes from the oracle, element layouts are what rof2.cpp writes.
pub const MERCENARY_STANCE: usize = rs::MercenaryStance_Struct as usize;

const _: () = {
    assert!(
        size_of::<EvolveXPWindowSendDetails_Struct>()
            == es::EvolveXPWindowSendDetails_Struct as usize
    );
    // PDB-generated layouts vs. a fresh MSVC compile of the same headers
    assert!(size_of::<emu::Spawn_Struct>() == es::Spawn_Struct as usize);
    assert!(size_of::<emu::PlayerProfile_Struct>() == es::PlayerProfile_Struct as usize);
    assert!(size_of::<emu::ItemData>() == es::ItemData as usize);
    assert!(
        size_of::<emu::InternalSerializedItem_Struct>()
            == es::InternalSerializedItem_Struct as usize
    );
    assert!(size_of::<emu::CharacterSelect_Struct>() == es::CharacterSelect_Struct as usize);
    assert!(
        size_of::<emu::CharacterSelectEntry_Struct>() == es::CharacterSelectEntry_Struct as usize
    );
    assert!(size_of::<emu::Door_Struct>() == es::Door_Struct as usize);
    assert!(size_of::<emu::Track_Struct>() == es::Track_Struct as usize);
    assert!(size_of::<emu::TributeAbility_Struct>() == es::TributeAbility_Struct as usize);
    assert!(size_of::<emu::InternalVeteranReward>() == es::InternalVeteranReward as usize);
    assert!(size_of::<emu::WhoAllReturnStruct>() == es::WhoAllReturnStruct as usize);
    assert!(
        size_of::<emu::Internal_GuildMembers_Struct>() == es::Internal_GuildMembers_Struct as usize
    );
    assert!(
        size_of::<emu::Internal_GuildMemberEntry_Struct>()
            == es::Internal_GuildMemberEntry_Struct as usize
    );
    assert!(size_of::<emu::AARankInfo_Struct>() == es::AARankInfo_Struct as usize);
    assert!(size_of::<emu::AARankEffect_Struct>() == es::AARankEffect_Struct as usize);
    assert!(size_of::<emu::GroupUpdate2_Struct>() == es::GroupUpdate2_Struct as usize);
    assert!(size_of::<emu::GroupJoin_Struct>() == es::GroupJoin_Struct as usize);
    assert!(
        size_of::<emu::GroupLeadershipAAUpdate_Struct>()
            == es::GroupLeadershipAAUpdate_Struct as usize
    );
    assert!(
        size_of::<emu::MercenaryMerchantList_Struct>() == es::MercenaryMerchantList_Struct as usize
    );
    assert!(
        size_of::<emu::MercenaryDataUpdate_Struct>() == es::MercenaryDataUpdate_Struct as usize
    );
    assert!(
        size_of::<emu::TaskDescriptionHeader_Struct>() == es::TaskDescriptionHeader_Struct as usize
    );
    assert!(
        size_of::<emu::TaskDescriptionData1_Struct>() == es::TaskDescriptionData1_Struct as usize
    );
    assert!(
        size_of::<emu::TaskDescriptionData2_Struct>() == es::TaskDescriptionData2_Struct as usize
    );
    assert!(
        size_of::<emu::TaskDescriptionTrailer_Struct>()
            == es::TaskDescriptionTrailer_Struct as usize
    );
    assert!(size_of::<emu::ZonePoints>() == es::ZonePoints as usize);
    assert!(size_of::<rof2::CharacterSelect_Struct>() == rs::CharacterSelect_Struct as usize);
    assert!(
        size_of::<rof2::CharacterSelectEntry_Struct>() == rs::CharacterSelectEntry_Struct as usize
    );
    assert!(size_of::<rof2::Door_Struct>() == rs::Door_Struct as usize);
    assert!(size_of::<rof2::TributeAbility_Struct>() == rs::TributeAbility_Struct as usize);
    assert!(size_of::<rof2::ZonePoints>() == rs::ZonePoints as usize);
    assert!(size_of::<rof2::ZonePoint_Entry>() == rs::ZonePoint_Entry as usize);
    assert!(size_of::<rof2::GuildMemberEntry_Struct>() == rs::GuildMemberEntry_Struct as usize);
    assert!(size_of::<rof2::ItemSerializationHeader>() == rs::ItemSerializationHeader as usize);
    assert!(
        size_of::<rof2::ItemSerializationHeaderFinish>()
            == rs::ItemSerializationHeaderFinish as usize
    );
    assert!(size_of::<rof2::EvolvingItem_Struct>() == rs::EvolvingItem_Struct as usize);
    assert!(size_of::<rof2::ItemBodyStruct>() == rs::ItemBodyStruct as usize);
    assert!(size_of::<rof2::ItemSecondaryBodyStruct>() == rs::ItemSecondaryBodyStruct as usize);
    assert!(size_of::<rof2::ItemTertiaryBodyStruct>() == rs::ItemTertiaryBodyStruct as usize);
    assert!(size_of::<rof2::ClickEffectStruct>() == rs::ClickEffectStruct as usize);
    assert!(size_of::<rof2::ProcEffectStruct>() == rs::ProcEffectStruct as usize);
    assert!(size_of::<rof2::WornEffectStruct>() == rs::WornEffectStruct as usize);
    assert!(size_of::<rof2::ItemQuaternaryBodyStruct>() == rs::ItemQuaternaryBodyStruct as usize);
};
