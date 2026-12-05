//! Zone client opcodes that no scenario sent, sent as a client would, with a zeroed body of several sizes (the
//! empty body, and the sizes of the structs the opcodes carry: 4 to 1024 bytes): each reaches the handler's
//! size and state checks, and the zone must go on serving the bot (a `#loc` answers after every opcode, and
//! the bot is still in the zone). A few opcodes answer in a way a bot can read: those are asserted. Runs a
//! real stack (scratch tables) with a bot speaking the RoF2 wire; skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use eq_bot::scenario::gm_say;
use eq_rof2::ops;

const SWEEP1: &[eq_rof2::EmuOp] = &[
    ops::OP_AdventureInfoRequest,
    ops::OP_AdventureLeaderboardRequest,
    ops::OP_AdventureMerchantPurchase,
    ops::OP_AdventureMerchantRequest,
    ops::OP_AdventureMerchantSell,
    ops::OP_AdventureStatsRequest,
    ops::OP_AggroMeterLockTarget,
    ops::OP_AltCurrencyMerchantRequest,
    ops::OP_AltCurrencyPurchase,
    ops::OP_AltCurrencyReclaim,
    ops::OP_AltCurrencySell,
    ops::OP_AltCurrencySellSelection,
    ops::OP_Animation,
    ops::OP_ApplyPoison,
    ops::OP_Assist,
    ops::OP_AssistGroup,
    ops::OP_AugmentInfo,
    ops::OP_AugmentItem,
    ops::OP_AutoAttack2,
    ops::OP_AutoFire,
    ops::OP_Bandolier,
    ops::OP_BankerChange,
    ops::OP_BazaarSearch,
    ops::OP_Begging,
    ops::OP_Bind_Wound,
    ops::OP_BlockedBuffs,
    ops::OP_BookButton,
    ops::OP_BuffRemoveRequest,
    ops::OP_ChangePetName,
    ops::OP_ClearBlockedBuffs,
    ops::OP_ClearNPCMarks,
    ops::OP_ClearSurname,
    ops::OP_CombatAbility,
    ops::OP_ConfirmDelete,
    ops::OP_Consent,
    ops::OP_ConsentDeny,
    ops::OP_Consider,
    ops::OP_ConsiderCorpse,
    ops::OP_ControlBoat,
    ops::OP_CorpseDrag,
    ops::OP_CorpseDrop,
    ops::OP_CrystalCreate,
    ops::OP_CrystalReclaim,
    ops::OP_DeleteSpell,
    ops::OP_Disarm,
    ops::OP_DisarmTraps,
    ops::OP_DuelDecline,
    ops::OP_Dye,
    ops::OP_DzAddPlayer,
    ops::OP_DzChooseZoneReply,
    ops::OP_DzExpeditionInviteResponse,
    ops::OP_DzListTimers,
    ops::OP_DzMakeLeader,
    ops::OP_DzPlayerList,
    ops::OP_DzQuit,
    ops::OP_DzSwapPlayer,
    ops::OP_Emote,
    ops::OP_EnvDamage,
    ops::OP_EvolveItem,
    ops::OP_FaceChange,
    ops::OP_Fishing,
    ops::OP_FloatListThing,
    ops::OP_Forage,
];
const SWEEP2: &[eq_rof2::EmuOp] = &[
    ops::OP_FriendsWho,
    ops::OP_GMEmoteZone,
    ops::OP_GMFind,
    ops::OP_GMHideMe,
    ops::OP_GMLastName,
    ops::OP_GMToggle,
    ops::OP_GMTrainSkill,
    ops::OP_GetGuildMOTD,
    ops::OP_GroupDelete,
    ops::OP_GroupFollow2,
    ops::OP_GroupInvite2,
    ops::OP_GroupMakeLeader,
    ops::OP_GroupMentor,
    ops::OP_GuildDemote,
    ops::OP_GuildLeader,
    ops::OP_GuildManageBanker,
    ops::OP_GuildModifyBenefits,
    ops::OP_GuildOptInOut,
    ops::OP_GuildPeace,
    ops::OP_GuildPublicNote,
    ops::OP_GuildRemove,
    ops::OP_GuildSaveActiveTributes,
    ops::OP_GuildSelectTribute,
    ops::OP_GuildStatus,
    ops::OP_GuildTributeDonateItem,
    ops::OP_GuildTributeDonatePlat,
    ops::OP_GuildTributeToggleReq,
    ops::OP_GuildUpdate,
    ops::OP_GuildWar,
    ops::OP_Hide,
    ops::OP_HideCorpse,
    ops::OP_Illusion,
    ops::OP_InspectAnswer,
    ops::OP_InspectMessageUpdate,
    ops::OP_InspectRequest,
    ops::OP_InstillDoubt,
    ops::OP_ItemLinkClick,
    ops::OP_ItemLinkResponse,
    ops::OP_ItemPreview,
    ops::OP_ItemPreviewRequest,
    ops::OP_ItemViewUnknown,
    ops::OP_Jump,
    ops::OP_LDoNInspect,
    ops::OP_LDoNOpen,
    ops::OP_LDoNPickLock,
    ops::OP_LFGCommand,
    ops::OP_LFGGetMatchesRequest,
    ops::OP_LFGuild,
    ops::OP_LFPCommand,
    ops::OP_LFPGetMatchesRequest,
    ops::OP_LeadershipExpToggle,
    ops::OP_LeaveAdventure,
    ops::OP_LeaveBoat,
    ops::OP_LoadSpellSet,
    ops::OP_ManaChange,
    ops::OP_MemorizeSpell,
    ops::OP_Mend,
    ops::OP_MercenaryCommand,
    ops::OP_MercenaryDataRequest,
    ops::OP_MercenaryDataUpdateRequest,
    ops::OP_MercenaryDismiss,
    ops::OP_MercenaryHire,
    ops::OP_MercenarySuspendRequest,
];
const SWEEP3: &[eq_rof2::EmuOp] = &[
    ops::OP_MercenarySwitch,
    ops::OP_MercenaryTimerRequest,
    ops::OP_MoveMultipleItems,
    ops::OP_OpenGuildTributeMaster,
    ops::OP_PVPLeaderBoardDetailsRequest,
    ops::OP_PVPLeaderBoardRequest,
    ops::OP_PickPocket,
    ops::OP_PlayerStateAdd,
    ops::OP_PlayerStateRemove,
    ops::OP_PopupResponse,
    ops::OP_PotionBelt,
    ops::OP_QueryUCSServerStatus,
    ops::OP_RandomReq,
    ops::OP_ReadBook,
    ops::OP_RecipeAutoCombine,
    ops::OP_RecipeDetails,
    ops::OP_RecipesFavorite,
    ops::OP_RecipesSearch,
    ops::OP_RemoveBlockedBuffs,
    ops::OP_RemoveTrap,
    ops::OP_Report,
    ops::OP_RequestGuildTributes,
    ops::OP_RequestTitles,
    ops::OP_RespawnWindow,
    ops::OP_Sacrifice,
    ops::OP_SafeFallSuccess,
    ops::OP_Save,
    ops::OP_SaveOnZoneReq,
    ops::OP_SelectTribute,
    ops::OP_SendExpZonein,
    ops::OP_SendTributes,
    ops::OP_SenseHeading,
    ops::OP_SenseTraps,
    ops::OP_SetRunMode,
    ops::OP_SetServerFilter,
    ops::OP_SetTitle,
    ops::OP_SharedTaskAcceptNew,
    ops::OP_SharedTaskMakeLeader,
    ops::OP_SharedTaskPlayerList,
    ops::OP_SharedTaskRemovePlayer,
    ops::OP_Shielding,
    ops::OP_Sneak,
    ops::OP_Split,
    ops::OP_Surname,
    ops::OP_SwapSpell,
    ops::OP_TGB,
    ops::OP_TaskHistoryRequest,
    ops::OP_TaskTimers,
    ops::OP_Taunt,
    ops::OP_TestBuff,
    ops::OP_Track,
    ops::OP_TrackTarget,
    ops::OP_TrackUnknown,
    ops::OP_TradeBusy,
    ops::OP_TradeSkillRecipeInspect,
    ops::OP_UpdateAura,
    ops::OP_VetClaimRequest,
    ops::OP_VoiceMacroIn,
    ops::OP_WhoAllRequest,
    ops::OP_WorldUnknown001,
    ops::OP_XTargetAutoAddHaters,
    ops::OP_XTargetOpen,
    ops::OP_YellForHelp,
];

const SIZES: &[usize] = &[
    0, 4, 8, 12, 16, 20, 28, 36, 44, 64, 72, 100, 148, 156, 200, 524, 1024,
];

fn sweep_blocking(user: &str, name: &str, list: &'static [eq_rof2::EmuOp]) {
    let (user, name) = (user.to_string(), name.to_string());
    run_with(vec![], move |st| async move {
        let mut gm = st.new_gm(&user, &name).await;
        st.enter(&mut gm, &name).await;
        for (i, op) in list.iter().enumerate() {
            for sz in SIZES {
                gm.send_raw(*op, vec![0u8; *sz]);
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
            gm_say(&gm, "#loc", "Location for")
                .await
                .unwrap_or_else(|e| {
                    panic!("the zone stopped answering after opcode #{i} of the list ({op:?}): {e}")
                });
        }
        assert!(
            gm.with_model(|m| m.zoned_in()),
            "the bot is still in the zone"
        );
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn group7b_zone_opcodes_sweep_one() {
    sweep_blocking("sweepa", "Sweepa", SWEEP1);
}

#[test]
fn group7b_zone_opcodes_sweep_two() {
    sweep_blocking("sweepb", "Sweepb", SWEEP2);
}

#[test]
fn group7b_zone_opcodes_sweep_three() {
    sweep_blocking("sweepc", "Sweepc", SWEEP3);
}

/// Send `op` with an empty body and wait for a server text with `expect`.
async fn answer(gm: &eq_bot::Bot, op: eq_rof2::EmuOp, expect: &str) {
    let mut ev = gm.events();
    gm.send_raw(op, Vec::new());
    ev.wait_for(
        |e| matches!(e, eq_bot::Event::Text(_, t) if t.contains(expect)),
        Duration::from_secs(10),
    )
    .await
    .unwrap_or_else(|e| panic!("{op:?}: no text with {expect:?}: {e}"));
}

/// The opcodes whose empty-body answer is a text line.
#[test]
fn group7b_zone_opcodes_with_a_text_answer() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("opanswer", "Opanswer").await;
        st.enter(&mut gm, "Opanswer").await;
        answer(
            &gm,
            ops::OP_Bug,
            "Bug reporting is disabled on this server.",
        )
        .await;
        answer(&gm, ops::OP_GMServers, "World Locked: No").await;
        answer(&gm, ops::OP_GuildDelete, "You aren't in a guild!").await;
        answer(&gm, ops::OP_KeyRing, "Keys on Keyring:").await;
        answer(&gm, ops::OP_ResetAA, "Resetting AA points.").await;
        // the rewind moves the character to its old spot: the zone asks for a zone change into the same zone
        // (upstream: MovePC with the Rewind mode, ZonePC's RequestClientZoneChange), which a real client does
        // not answer; the bot does not either, and goes on being served in the same zone session
        let zone_ins = gm.op_count(ops::OP_NewZone);
        let mut ev = gm.events();
        gm.send_raw(ops::OP_Rewind, Vec::new());
        ev.wait_for(
            |e| matches!(e, eq_bot::Event::Text(_, t) if t.contains("Rewinding to previous location.")),
            Duration::from_secs(10),
        )
        .await
        .expect("the rewind text");
        ev.wait_for(
            |e| matches!(e, eq_bot::Event::ZoneChange { .. }),
            Duration::from_secs(10),
        )
        .await
        .expect("the zone asks for a zone change");
        gm_say(&gm, "#loc", "Location for")
            .await
            .expect("answered after the rewind");
        assert_eq!(gm.op_count(ops::OP_NewZone), zone_ins, "no second zone-in");
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
