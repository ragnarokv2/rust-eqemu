// Encoder input generators (one block per ENCODE in rof2.cpp).

static std::vector<uint8_t> cereal_bytes(std::function<void(cereal::BinaryOutputArchive &)> f) {
	std::stringstream ss; { cereal::BinaryOutputArchive ar(ss); f(ar); }
	auto s = ss.str(); return std::vector<uint8_t>(s.begin(), s.end());
}
static BuyerLineTradeItems_Struct rnd_trade() { BuyerLineTradeItems_Struct t{}; t.item_id = rr(3) ? rnd() : 0; t.item_quantity = rnd(); t.item_icon = rnd(); t.item_name = rs(20); return t; }
static BuyerLineItems_Struct rnd_buyline() {
	BuyerLineItems_Struct b{}; b.slot = rnd(); b.enabled = (uint8)rnd(); b.item_id = rnd(); b.item_name = rs(30); b.item_icon = rnd();
	b.item_quantity = rnd(); b.item_toggle = (uint8)rnd(); b.item_cost = rnd(); for (int i = 0, n = rr(4); i < n; ++i) b.trade_items.push_back(rnd_trade()); return b;
}
static std::vector<uint8_t> generic_payload(uint32 action, const std::vector<uint8_t> &payload) { std::vector<uint8_t> v; app32(v, action); app(v, payload.data(), payload.size()); return v; }

static Spawn_Struct rnd_spawn() {
	Spawn_Struct s; fill(&s, sizeof(s));
	RSTR(s.name); RSTR(s.lastName); RSTR(s.DestructibleModel); RSTR(s.DestructibleName2); RSTR(s.DestructibleString);
	fill(s.title, sizeof(s.title)); fill(s.suffix, sizeof(s.suffix)); // encoder terminates these at [31]
	if (rr(2)) s.title[0] = 0;
	if (rr(2)) s.suffix[0] = 0;
	s.DestructibleObject = rr(4) == 0;
	// bool members must hold 0/1 (anything else is UB in C++)
	s.targetable_with_hotkey = rr(2); s.show_name = rr(2); s.guild_show = rr(2); s.trader = rr(2); s.buyer = rr(2); s.untargetable = rr(2);
	s.class_ = rr(5) == 0 ? Class::LDoNTreasure : (uint8)rr(20);
	s.NPC = (uint8)rr(3);
	static const uint32 races[] = {1, 12, 13, 128, 130, 330, 522, 127, 600, 75};
	s.race = races[rr(10)];
	s.bodytype = rr(4) == 0 ? (uint8)(66 + rr(10)) : (uint8)rr(66);
	if (rr(3) == 0) s.size = 0;
	return s;
}

static void gen_encodes() {
	// --- fixed-size direct encoders ---
	for (int i = 0; i < 30; ++i) {
		auto m = rnd_struct<Membership_Details_Struct>(); m.membership_setting_count = rr(67); m.race_entry_count = rr(16); m.class_entry_count = rr(16);
		enc(OP_SendMembershipDetails, bytes_of(m));
		auto s = rnd_struct<Membership_Struct>(); s.entrysize = rr(22); enc(OP_SendMembership, bytes_of(s));
	}
	enc_fixed<Action_Struct>(OP_Action, 60);
	enc_fixed<Adventure_Sell_Struct>(OP_AdventureMerchantSell, 40);
	enc_fixed<AltCurrencySellItem_Struct>(OP_AltCurrencySell, 40);
	enc_fixed<Animation_Struct>(OP_Animation, 20);
	enc_fixed<ApplyPoison_Struct>(OP_ApplyPoison, 40);
	enc_fixed<AugmentInfo_Struct>(OP_AugmentInfo, 20);
	enc_fixed<BeginCast_Struct>(OP_BeginCast, 20, false);
	enc_fixed<BlockedBuffs_Struct>(OP_BlockedBuffs, 20);
	enc_fixed<BlockedBuffs_Struct>(OP_RemoveBlockedBuffs, 10);
	for (int i = 0; i < 40; ++i) { auto b = rnd_struct<SpellBuffPacket_Struct>(); if (rr(2)) b.bufffade = 1; if (rr(3) == 0) b.buff.bard_modifier = 10; b.slotid = rr(80); enc(OP_Buff, bytes_of(b)); }
	enc_fixed<CancelTrade_Struct>(OP_CancelTrade, 20);
	for (int i = 0; i < 40; ++i) { auto c = rnd_struct<CastSpell_Struct>(); if (rr(2)) c.slot = rr(30); if (rr(4) == 0) c.slot = 255; if (rr(2)) c.inventoryslot = rnd_slot(); enc(OP_CastSpell, bytes_of(c)); }
	enc_fixed<ClickObjectAction_Struct>(OP_ClickObjectAction, 20);
	enc_fixed<Consider_Struct>(OP_Consider, 20);
	enc_fixed<CombatDamage_Struct>(OP_Damage, 20);
	for (EmuOpcode op : {OP_MoveItem, OP_DeleteCharge}) for (int i = 0; i < 60; ++i) { auto m = rnd_struct<MoveItem_Struct>(); m.from_slot = (uint32)(int32)rnd_slot(); m.to_slot = (uint32)(int32)rnd_slot(); enc(op, bytes_of(m)); }
	enc_fixed<MoveItem_Struct>(OP_MoveItem, 2);
	for (int i = 0; i < 40; ++i) { auto m = rnd_struct<DeleteItem_Struct>(); m.from_slot = (uint32)(int32)rnd_slot(); m.to_slot = (uint32)(int32)rnd_slot(); enc(OP_DeleteItem, bytes_of(m)); }
	enc_fixed<DeleteSpawn_Struct>(OP_DeleteSpawn, 10);
	enc_fixed<Disciplines_Struct>(OP_DisciplineUpdate, 5);
	enc_fixed<ExpeditionExpireWarning>(OP_DzExpeditionEndsWarning, 5);
	enc_fixed<DynamicZoneInfo_Struct>(OP_DzExpeditionInfo, 10);
	enc_fixed<ExpeditionInvite_Struct>(OP_DzExpeditionInvite, 10);
	enc_fixed<DynamicZoneLeaderName_Struct>(OP_DzSetLeaderName, 10);
	enc_fixed<DynamicZoneMemberListName_Struct>(OP_DzMemberListName, 10);
	enc_fixed<ExpansionInfo_Struct>(OP_ExpansionInfo, 5);
	enc_fixed<GMLastName_Struct>(OP_GMLastName, 10);
	enc_fixed<GMTrainSkillConfirm_Struct>(OP_GMTrainSkillConfirm, 10);
	enc_fixed<GroupCancel_Struct>(OP_GroupCancelInvite, 10);
	enc_fixed<GroupGeneric_Struct>(OP_GroupFollow, 10);
	enc_fixed<GroupGeneric_Struct>(OP_GroupFollow2, 10);
	enc_fixed<GroupGeneric_Struct>(OP_GroupInvite, 10);
	enc_fixed<GuildMemberUpdate_Struct>(OP_GuildMemberUpdate, 10, false);
	for (int i = 0; i < 30; ++i) { auto g = rnd_struct<GuildTributeDonateItemReply_Struct>(); g.slot = (uint16)rnd_slot(); enc(OP_GuildTributeDonateItem, bytes_of(g)); }
	enc_fixed<SpawnHPUpdate_Struct>(OP_HPUpdate, 10, false);
	enc_fixed<Illusion_Struct>(OP_Illusion, 10);
	enc_fixed<InspectBuffs_Struct>(OP_InspectBuffs, 5);
	enc_fixed<Inspect_Struct>(OP_InspectRequest, 5);
	for (int i = 0; i < 30; ++i) { auto v = rnd_struct<ItemVerifyReply_Struct>(); v.slot = rnd_slot(); enc(OP_ItemVerifyReply, bytes_of(v)); }
	enc_fixed<LeadershipExpUpdate_Struct>(OP_LeadershipExpUpdate, 10, false);
	enc_fixed<LogServer_Struct>(OP_LogServer, 10);
	for (int i = 0; i < 20; ++i) { auto l = rnd_struct<LootingItem_Struct>(); l.slot_id = rr(2) ? rr(70) : (uint16)rnd(); enc(OP_LootItem, bytes_of(l)); }
	enc_fixed<LootingItem_Struct>(OP_LootItem, 1);
	enc_fixed<NewZone_Struct>(OP_NewZone, 20, false);
	enc_fixed<OnLevelMessage_Struct>(OP_OnLevelMessage, 5);
	for (int i = 0; i < 20; ++i) {
		auto b = rnd_struct<BookText_Struct>(); if (rr(2)) b.window = 0xFF; b.invslot = rnd_slot();
		auto v = bytes_of(b); v.pop_back(); auto t = rs(60); appstr(v, t); enc(OP_ReadBook, v);
	}
	for (int i = 0; i < 20; ++i) { auto r = rnd_struct<RecipeAutoCombine_Struct>(); r.unknown1 = (uint32)(int32)rnd_slot(); enc(OP_RecipeAutoCombine, bytes_of(r)); }
	enc_fixed<RequestClientZoneChange_Struct>(OP_RequestClientZoneChange, 10);
	enc_fixed<AATable_Struct>(OP_RespondAA, 5, false);
	enc_fixed<Resurrect_Struct>(OP_RezzRequest, 10, false);
	enc_fixed<GuildSetRank_Struct>(OP_SetGuildRank, 10);
	enc_fixed<Merchant_Sell_Struct>(OP_ShopPlayerBuy, 10);
	for (int i = 0; i < 20; ++i) { auto m = rnd_struct<Merchant_Purchase_Struct>(); m.itemslot = (uint32)(int32)rnd_slot(); enc(OP_ShopPlayerSell, bytes_of(m)); }
	enc_fixed<SkillUpdate_Struct>(OP_SkillUpdate, 10);
	enc_fixed<Arrow_Struct>(OP_SomeItemPacketMaybe, 10);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<SpawnAppearance_Struct>(); if (rr(2)) s.type = AppearanceType::Size; enc(OP_SpawnAppearance, bytes_of(s)); }
	enc_fixed<Stun_Struct>(OP_Stun, 5);
	for (int i = 0; i < 20; ++i) { auto t = rnd_struct<TributeItem_Struct>(); t.slot = (uint32)(int32)rnd_slot(); enc(OP_TributeItem, bytes_of(t)); }
	enc_fixed<VeteranClaim>(OP_VetClaimReply, 5);
	enc_fixed<WearChange_Struct>(OP_WearChange, 10);
	for (int i = 0; i < 20; ++i) { auto z = rnd_struct<ZoneChange_Struct>(); if (rr(2)) z.success = -(int32)rr(10); enc(OP_ZoneChange, bytes_of(z)); }
	enc_fixed<ZoneChange_Struct>(OP_ZoneChange, 1);
	enc_fixed<ZoneServerInfo_Struct>(OP_ZoneServerInfo, 10, false);
	enc_fixed<CrystalCountUpdate_Struct>(OP_CrystalCountUpdate, 5);
	enc_fixed<TraderBuy_Struct>(OP_TraderBuy, 10);
	enc_fixed<TraderDelItem_Struct>(OP_TraderDelItem, 10);

	// --- variable-length / dispatching encoders ---
	for (int i = 0; i < 20; ++i) { // OP_AltCurrency
		std::vector<uint8_t> v;
		if (rr(2)) { uint32 n = rr(5); app32(v, AlternateCurrencyMode::Populate); app32(v, n); for (uint32 k = 0; k < n; ++k) { auto e = rnd_struct<AltCurrencyPopulateEntry_Struct>(); if (rr(2)) e.stack_size = 0; app(v, &e, sizeof(e)); } }
		else v = bytes_of(rnd_struct<AltCurrencyUpdate_Struct>());
		enc(OP_AltCurrency, v);
	}
	for (int i = 0; i < 40; ++i) { // OP_BuffCreate / OP_TargetBuffs
		std::vector<uint8_t> v(sizeof(BuffIcon_Struct)); auto h = (BuffIcon_Struct *)v.data(); fill(h, sizeof(*h));
		h->count = (uint16)rr(6); h->type = (uint8)rr(2); int names = 0;
		std::vector<uint8_t> es;
		for (int k = 0; k < h->count; ++k) { auto e = rnd_struct<BuffIconEntry_Struct>(); RSTR(e.caster); names += (int)strlen(e.caster); e.buff_slot = rr(80); app(es, &e, sizeof(e)); }
		h->name_lengths = names; app(v, es.data(), es.size());
		enc(i & 1 ? OP_TargetBuffs : OP_BuffCreate, v);
	}
	for (int i = 0; i < 30; ++i) { // OP_ChannelMessage
		auto c = rnd_struct<ChannelMessage_Struct>(); RSTR(c.targetname); RSTR(c.sender);
		auto v = bytes_of(c); auto m = rs(200); if (rr(3) == 0) m += "\x12" "00000000000000000000000000000000000000000000000000000000000000000000000000000" "link\x12 tail"; appstr(v, m);
		enc(OP_ChannelMessage, v);
	}
	for (int i = 0; i < 15; ++i) { // OP_DzChooseZone
		std::vector<uint8_t> v; uint32 n = rr(4); app32(v, rnd()); app32(v, n);
		for (uint32 k = 0; k < n; ++k) { auto e = rnd_struct<DynamicZoneChooseZoneEntry_Struct>(); RSTR(e.description); RSTR(e.leader_name); app(v, &e, sizeof(e)); }
		enc(OP_DzChooseZone, v);
	}
	for (int i = 0; i < 15; ++i) { // OP_DzExpeditionLockoutTimers
		std::vector<uint8_t> v; uint32 n = rr(4); app32(v, rnd()); app32(v, n);
		for (uint32 k = 0; k < n; ++k) { auto e = rnd_struct<ExpeditionLockoutTimerEntry_Struct>(); RSTR(e.expedition_name); RSTR(e.event_name); app(v, &e, sizeof(e)); }
		enc(OP_DzExpeditionLockoutTimers, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_DzMemberList / OP_DzMemberListStatus
		std::vector<uint8_t> v; uint32 n = rr(4); app32(v, rnd()); app32(v, n);
		for (uint32 k = 0; k < n; ++k) { auto e = rnd_struct<DynamicZoneMemberEntry_Struct>(); RSTR(e.name); app(v, &e, sizeof(e)); }
		enc(i & 1 ? OP_DzMemberListStatus : OP_DzMemberList, v);
	}
	for (int i = 0; i < 20; ++i) { auto e = rnd_struct<Emote_Struct>(); RSTR(e.message); enc(OP_Emote, bytes_of(e)); }
	for (int i = 0; i < 20; ++i) { // OP_FormattedMessage
		std::vector<uint8_t> v; auto h = rnd_struct<FormattedMessage_Struct>(); app(v, &h, sizeof(h));
		for (int k = 0, n = rr(11); k < n; ++k) { auto s = rs(30); if (s.empty()) s = "x"; appstr(v, s); }
		app8(v, 0); enc(OP_FormattedMessage, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_GroundSpawn
		auto o = rnd_struct<Object_Struct>(); RSTR(o.object_name);
		switch (rr(4)) { case 0: o.size = 0; break; case 1: o.size = 6000.0f; break; case 2: o.size = 150.0f; break; }
		enc(OP_GroundSpawn, bytes_of(o));
	}
	for (int i = 0; i < 40; ++i) { // OP_GroupUpdate
		if (rr(2)) {
			auto g = rnd_struct<GroupJoin_Struct>(); RSTR(g.yourname); RSTR(g.membername);
			switch (rr(4)) { case 0: g.action = groupActLeave; break; case 1: g.action = groupActDisband; break; case 2: g.action = groupActLeave; strcpy(g.membername, g.yourname); break; }
			auto v = bytes_of(g); if (rr(5) == 0) v.push_back(0); enc(OP_GroupUpdate, v);
		} else {
			auto g = rnd_struct<GroupUpdate2_Struct>(); RSTR(g.yourname); RSTR(g.leadersname); for (auto &m : g.membername) { RSTR(m); if (rr(2)) m[0] = 0; }
			if (g.action == groupActLeave || g.action == groupActDisband) g.action = 99;
			enc(OP_GroupUpdate, bytes_of(g));
		}
	}
	for (int i = 0; i < 20; ++i) { // OP_GuildBank
		static const uint32 acts[] = {10, 5, 1, 3};
		auto g = rnd_struct<GuildBankItemUpdate_Struct>(); g.action = acts[rr(4)]; RSTR(g.item_name); RSTR(g.donator); RSTR(g.who_for);
		enc(OP_GuildBank, bytes_of(g));
	}
	for (int i = 0; i < 20; ++i) { // OP_GuildMemberList
		uint32 n = rr(5); std::vector<std::string> names, notes; uint32 nl = 0, tl = 0;
		for (uint32 k = 0; k < n; ++k) { names.push_back(rs(20)); notes.push_back(rs(40)); nl += (uint32)names.back().size(); tl += (uint32)notes.back().size(); }
		auto h = rnd_struct<Internal_GuildMembers_Struct>(); RSTR(h.player_name); h.count = n; h.name_length = nl; h.note_length = tl;
		std::vector<uint8_t> v = bytes_of(h);
		for (uint32 k = 0; k < n; ++k) { auto e = rnd_struct<Internal_GuildMemberEntry_Struct>(); app(v, &e, sizeof(e)); }
		for (auto &s : names) appstr(v, s);
		for (auto &s : notes) appstr(v, s);
		enc(OP_GuildMemberList, v);
	}
	for (int i = 0; i < 15; ++i) { // OP_GuildsList (cereal)
		GuildsListMessaging_Struct g{}; fill(g.header, 64); g.no_of_guilds = rnd(); uint32 sl = 0;
		for (int k = 0, n = rr(6); k < n; ++k) { GuildsListMessagingEntry_Struct e; e.guild_id = rr(3) ? rr(60000) : rnd(); e.guild_name = rs(20); if (e.guild_id < RoF2::constants::MAX_GUILD_ID) sl += (uint32)e.guild_name.size() + 1; g.guild_detail.push_back(e); }
		g.string_length = sl;
		enc(OP_GuildsList, cereal_bytes([&](auto &ar) { ar(g); }));
	}
	for (int i = 0; i < 20; ++i) { // OP_MercenaryDataResponse
		auto m = std::make_unique<MercenaryMerchantList_Struct>(); fill(m.get(), sizeof(*m)); m->MercTypeCount = rr(11); m->MercCount = rr(5);
		for (uint32 k = 0; k < 100; ++k) m->Mercs[k].StanceCount = rr(11);
		enc(OP_MercenaryDataResponse, std::vector<uint8_t>((uint8_t *)m.get(), (uint8_t *)m.get() + sizeof(*m)));
	}
	for (int i = 0; i < 20; ++i) { // OP_MercenaryDataUpdate
		auto m = std::make_unique<MercenaryDataUpdate_Struct>(); fill(m.get(), sizeof(*m)); m->MercStatus = rr(2) ? (int32)rr(5) : -1; m->MercCount = rr(5);
		for (uint32 k = 0; k < 100; ++k) { m->MercData[k].StanceCount = rr(11); RSTR(m->MercData[k].MercName); }
		enc(OP_MercenaryDataUpdate, std::vector<uint8_t>((uint8_t *)m.get(), (uint8_t *)m.get() + sizeof(*m)));
	}
	for (int i = 0; i < 20; ++i) { // OP_PetBuffWindow
		auto p = rnd_struct<PetBuff_Struct>(); uint32 n = 0; for (auto &s : p.spellid) { if (rr(3)) s = 0; if (s) ++n; } p.buffcount = n;
		enc(OP_PetBuffWindow, bytes_of(p));
	}
	enc_fixed<RaidCreate_Struct>(OP_RaidJoin, 10, false);
	for (int i = 0; i < 40; ++i) { // OP_RaidUpdate
		static const uint32 acts[] = {raidAdd, raidSetMotd, raidSetLeaderAbilities, raidMakeLeader, raidSetNote, raidNoRaid, 3, 7};
		auto m = rnd_struct<RaidMOTD_Struct>(); m.general.action = acts[rr(8)];
		enc(OP_RaidUpdate, bytes_of(m));
	}
	for (int i = 0; i < 20; ++i) { // OP_SendAATable
		auto a = rnd_struct<AARankInfo_Struct>(); a.total_effects = rr(4); a.total_prereqs = rr(4);
		auto v = bytes_of(a); for (uint32 k = 0; k < a.total_effects * 16 + a.total_prereqs * 8; ++k) app8(v, (uint8)rnd());
		enc(OP_SendAATable, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_SendCharInfo
		uint32 n = rr(3) ? rr(14) : 0; CharacterSelect_Struct h; memset(&h, 0, sizeof(h)); h.CharCount = n; h.TotalChars = rnd();
		auto v = bytes_of(h); for (uint32 k = 0; k < n; ++k) { auto e = rnd_struct<CharacterSelectEntry_Struct>(); RSTR(e.Name); app(v, &e, sizeof(e)); }
		enc(OP_SendCharInfo, v);
	}
	for (int i = 0; i < 15; ++i) { // OP_SendZonepoints
		std::vector<uint8_t> v; uint32 n = rr(5); app32(v, n); for (uint32 k = 0; k < n; ++k) { auto e = rnd_struct<ZonePoint_Entry>(); app(v, &e, sizeof(e)); }
		enc(OP_SendZonepoints, v);
	}
	for (int i = 0; i < 15; ++i) { // OP_SpawnDoor
		std::vector<uint8_t> v; for (int k = 0, n = rr(5); k < n; ++k) { auto d = rnd_struct<Door_Struct>(); app(v, &d, sizeof(d)); }
		if (v.empty()) app8(v, 0);
		enc(OP_SpawnDoor, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_SpecialMesg
		std::vector<uint8_t> v; app8(v, (uint8)rnd()); app8(v, (uint8)rnd()); app8(v, (uint8)rnd()); app32(v, rnd()); app32(v, rnd());
		appstr(v, rs(63)); app32(v, rnd()); app32(v, rnd()); app32(v, rnd()); appstr(v, rs(200));
		enc(OP_SpecialMesg, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_TaskDescription
		std::vector<uint8_t> v; auto h = rnd_struct<TaskDescriptionHeader_Struct>(); app(v, &h, sizeof(h)); appstr(v, rs(30));
		auto d1 = rnd_struct<TaskDescriptionData1_Struct>(); app(v, &d1, sizeof(d1)); appstr(v, rs(100));
		auto d2 = rnd_struct<TaskDescriptionData2_Struct>(); app(v, &d2, sizeof(d2)); appstr(v, rs(30)); appstr(v, rs(60));
		auto t = rnd_struct<TaskDescriptionTrailer_Struct>(); app(v, &t, sizeof(t));
		enc(OP_TaskDescription, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_TaskHistoryReply
		std::vector<uint8_t> v; uint32 n = rr(4); app32(v, rnd()); app32(v, n);
		for (uint32 k = 0; k < n; ++k) { app32(v, rnd()); appstr(v, rs(20)); appstr(v, rs(20)); app32(v, rnd()); app32(v, rnd()); app32(v, rnd()); app32(v, rr(2) ? rr(900) : rnd()); app32(v, rnd()); appstr(v, rs(20)); }
		enc(OP_TaskHistoryReply, v);
	}
	for (int i = 0; i < 15; ++i) { // OP_Track
		std::vector<uint8_t> v; for (int k = 0, n = rr(4); k < n; ++k) { auto t = rnd_struct<Track_Struct>(); RSTR(t.name); app(v, &t, sizeof(t)); }
		if (v.empty() || rr(5) == 0) app8(v, 0);
		enc(OP_Track, v);
	}
	for (int i = 0; i < 15; ++i) { auto t = rnd_struct<TributeAbility_Struct>(); auto v = bytes_of(t); appstr(v, rs(40)); enc(OP_TributeInfo, v); }
	for (int i = 0; i < 15; ++i) { // OP_VetRewardsAvaliable
		std::vector<uint8_t> v;
		for (int k = 0, n = 1 + rr(3); k < n; ++k) {
			auto r = rnd_struct<InternalVeteranReward>(); r.claim_count = rr(9);
			for (auto &it : r.items) { RSTR(it.item_name); if (!it.item_name[0]) strcpy(it.item_name, "x"); }
			app(v, &r, sizeof(r));
		}
		enc(OP_VetRewardsAvaliable, v);
	}
	for (int i = 0; i < 15; ++i) { // OP_WhoAllResponse
		auto h = rnd_struct<WhoAllReturnStruct>(); uint32 n = rr(4); h.playercount = n; auto v = bytes_of(h);
		for (uint32 k = 0; k < n; ++k) { app32(v, rnd()); app32(v, rnd()); appstr(v, rs(40)); app32(v, rnd()); appstr(v, rs(40)); for (int j = 0; j < 7; ++j) app32(v, rnd()); appstr(v, rs(40)); app32(v, rnd()); }
		enc(OP_WhoAllResponse, v);
	}
	for (int i = 0; i < 15; ++i) { auto z = rnd_struct<ZonePlayerToBind_Struct>(); auto v = bytes_of(z); v.pop_back(); appstr(v, rs(30)); enc(OP_ZonePlayerToBind, v); }
	for (EmuOpcode op : {OP_ZoneSpawns, OP_NewSpawn, OP_ZoneEntry}) for (int i = 0; i < 60; ++i) {
		std::vector<uint8_t> v; for (int k = 0, n = 1 + rr(3); k < n; ++k) { auto s = rnd_spawn(); app(v, &s, sizeof(s)); }
		enc(op, v);
	}
	enc(OP_ZoneSpawns, std::vector<uint8_t>(sizeof(Spawn_Struct) + 1));
	for (int i = 0; i < 25; ++i) { // OP_PlayerProfile
		auto p = std::make_unique<PlayerProfile_Struct>(); fill(p.get(), sizeof(*p));
		RSTR(p->name); RSTR(p->last_name);
		for (auto &b : p->bandoliers) { RSTR(b.Name); for (auto &it : b.Items) { RSTR(it.Name); if (rr(2)) it.Icon = 0; } }
		for (auto &it : p->potionbelt.Items) { RSTR(it.Name); if (rr(2)) it.Icon = 0; }
		RSTR(p->PVPLastKill.Name); RSTR(p->PVPLastDeath.Name); for (auto &k : p->PVPRecentKills) RSTR(k.Name);
		for (auto &b : p->buffs) if (rr(2)) b.spellid = rr(2) ? 0 : 0xFFFF;
		for (auto &s : p->spell_book) if (rr(2)) s = rr(50000);
		if (i == 0) { memset(p->name, 'n', 64); } // unterminated 64-char name runs into last_name
		enc(OP_PlayerProfile, std::vector<uint8_t>((uint8_t *)p.get(), (uint8_t *)p.get() + sizeof(*p)));
	}

	// --- trading / bazaar / barter ---
	for (int i = 0; i < 30; ++i) { // OP_Barter
		static const uint32 acts[] = {Barter_BuyerAppearance, Barter_BuyerItemRemove, Barter_BuyerInspectBegin, Barter_BuyerInspectEnd, Barter_SellerBrowsing, Barter_BuyerSearchResults, 77};
		uint32 a = acts[rr(7)];
		if (a == Barter_BuyerSearchResults) {
			BuyerItemSearchResults_Struct r{}; r.action = a;
			for (int k = 0, n = rr(4); k < n; ++k) { BuyerItemSearchResultEntry_Struct e{}; fill(e.item_name, 64); if (rr(2)) RSTR(e.item_name); e.item_id = rnd(); e.item_icon = rnd(); e.unknown_072 = rnd(); r.results.push_back(e); }
			r.result_count = (uint32)r.results.size();
			enc(OP_Barter, generic_payload(a, cereal_bytes([&](auto &ar) { ar(r); })));
		} else enc(OP_Barter, with_action<BuyerInspectRequest_Struct>(a));
	}
	for (int i = 0; i < 25; ++i) { // OP_BazaarSearch
		static const uint32 acts[] = {BazaarSearch, BazaarInspect, WelcomeMessage, DeliveryCostUpdate, 55};
		uint32 a = acts[rr(5)];
		if (a == BazaarSearch) {
			std::vector<BazaarSearchResultsFromDB_Struct> res;
			for (int k = 0, n = 1 + rr(3); k < n; ++k) { BazaarSearchResultsFromDB_Struct b{}; fill(&b, offsetof(BazaarSearchResultsFromDB_Struct, stackable)); b.stackable = rr(2); b.item_name = rs(30); b.serial_number_RoF = fmt::format("{:016}", rnd()); b.trader_name = rs(20); res.push_back(b); }
			enc(OP_BazaarSearch, generic_payload(a, cereal_bytes([&](auto &ar) { ar(res); })));
		} else enc(OP_BazaarSearch, with_action<BazaarWelcome_Struct>(a));
	}
	for (int i = 0; i < 25; ++i) { // OP_BecomeTrader
		static const uint32 acts[] = {TraderOff, TraderOn, AddTraderToBazaarWindow, RemoveTraderFromBazaarWindow, 5};
		auto b = rnd_struct<BecomeTrader_Struct>(); b.action = acts[rr(5)]; enc(OP_BecomeTrader, bytes_of(b));
	}
	for (int i = 0; i < 30; ++i) { // OP_BuyerItems
		static const uint32 acts[] = {Barter_BuyerItemUpdate, Barter_BuyerInspectBegin, Barter_BuyerSearch, Barter_RemoveFromMerchantWindow, Barter_BuyerTransactionComplete, Barter_SellerTransactionComplete, 99};
		uint32 a = acts[rr(7)];
		std::vector<uint8_t> v;
		if (a == Barter_BuyerItemUpdate || a == Barter_BuyerInspectBegin) { auto b = rnd_buyline(); v = generic_payload(a, cereal_bytes([&](auto &ar) { ar(b); })); }
		else if (a == Barter_BuyerSearch) {
			BuyerLineSearch_Struct s{}; s.action = a; s.no_items = rnd(); s.search_string = rs(20); s.transaction_id = rnd();
			for (int k = 0, n = rr(3); k < n; ++k) {
				BuyerLineItemsSearch_Struct b{}; fill(&b, offsetof(BuyerLineItemsSearch_Struct, buyer_name)); RSTR(b.item_name); b.buyer_name = rs(20);
				for (int j = 0, m = rr(3); j < m; ++j) { auto t = rnd_trade(); t.item_id = rnd() | 1; b.trade_items.push_back(t); }
				s.buy_line.push_back(b);
			}
			v = generic_payload(a, cereal_bytes([&](auto &ar) { ar(s); }));
		} else if (a == Barter_BuyerTransactionComplete || a == Barter_SellerTransactionComplete) {
			BuyerLineSellItem_Struct s{}; s.action = a; s.sub_action = rnd(); s.error_code = rnd(); s.buyer_name = rs(20); s.seller_name = rs(20); RSTR(s.item_name);
			s.item_cost = rnd(); s.seller_quantity = rnd(); for (int j = 0, m = rr(3); j < m; ++j) s.trade_items.push_back(rnd_trade()); s.no_trade_items = (uint32)s.trade_items.size();
			v = generic_payload(a, cereal_bytes([&](auto &ar) { ar(s); }));
		} else v = with_action<BuyerRemoveItemFromMerchantWindow_Struct>(a);
		enc(OP_BuyerItems, v);
	}
	for (int i = 0; i < 30; ++i) { // OP_Trader
		static const uint32 acts[] = {TraderOn, TraderOff, ListTraderItems, TraderAck2, PriceUpdate, BuyTraderItem, 66};
		uint32 a = acts[rr(7)];
		std::vector<uint8_t> v;
		if (a == ListTraderItems) v = with_action<Trader_Struct>(a);
		else if (a == PriceUpdate) { auto p = rnd_struct<TraderPriceUpdate_Struct>(); p.Action = a; p.SubAction = rr(5); v = bytes_of(p); }
		else if (a == BuyTraderItem) v = with_action<TraderBuy_Struct>(a);
		else v = with_action<Trader_ShowItems_Struct>(a);
		enc(OP_Trader, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_TraderShop
		uint32 a = rr(3) == 0 ? 3 : (rr(2) ? ClickTrader : RoF2::structs::RoF2BazaarTraderBuyerActions::BuyTraderItem);
		enc(OP_TraderShop, a == ClickTrader ? with_action<TraderClick_Struct>(a) : with_action<TraderBuy_Struct>(a));
	}

	// --- item packets ---
	for (int i = 0; i < 180; ++i) { // OP_ItemPacket / OP_ItemLinkResponse
		auto it = rnd_item(); g_items.push_back(it);
		static const int32 types[] = {ItemPacketViewLink, ItemPacketMerchant, ItemPacketTradeView, ItemPacketLoot, ItemPacketTrade, ItemPacketCharInventory, ItemPacketLimbo, ItemPacketInvalid, ItemPacketParcel};
		int32 t = types[rr(9)];
		std::vector<uint8_t> v;
		if (t == ItemPacketParcel) {
			ParcelMessaging_Struct pm{}; pm.packet_type = (ItemPacketType)t; auto s = isi(rnd_slot(), it); pm.serialized_item.assign((char *)s.data(), s.size());
			pm.sent_time = rnd(); pm.player_name = rs(20); pm.note = rs(40); pm.slot_id = (uint32)(int32)rnd_slot();
			v = cereal_bytes([&](auto &ar) { ar(pm); });
		} else { app32(v, (uint32)t); auto s = isi(rnd_slot(), it); app(v, s.data(), s.size()); }
		enc(i & 1 ? OP_ItemLinkResponse : OP_ItemPacket, v);
	}
	for (int i = 0; i < 20; ++i) { // OP_CharInventory
		std::vector<uint8_t> v; for (int k = 0, n = rr(4); k < n; ++k) { auto it = rnd_item(); g_items.push_back(it); auto s = isi(rnd_slot(), it); app(v, s.data(), s.size()); }
		if (i == 1) v.push_back(0);
		enc(OP_CharInventory, v);
	}
	for (int i = 0; i < 10; ++i) { auto it = rnd_item(); g_items.push_back(it); enc(OP_ItemPreviewRequest, isi(rnd_slot(), it)); }
	for (int i = 0; i < 10; ++i) { // OP_EvolveItem
		std::vector<uint8_t> v;
		if (rr(3)) {
			EvolveXPWindowSend e{}; e.action = EvolvingItems::Actions::TRANSFER_WINDOW_DETAILS; e.item1_unique_id = ((uint64)rnd() << 32) | rnd(); e.item2_unique_id = rnd();
			e.compatibility = rnd(); e.max_transfer_level = rnd(); e.item1_present = (uint8)rnd(); e.item2_present = (uint8)rnd();
			auto a = rnd_item(); auto b = rnd_item(); g_items.push_back(a); g_items.push_back(b);
			auto s1 = isi(0, a), s2 = isi(0, b); e.serialize_item_1.assign((char *)s1.data(), s1.size()); e.serialize_item_2.assign((char *)s2.data(), s2.size());
			v = generic_payload(e.action, cereal_bytes([&](auto &ar) { ar(e); }));
		} else { app32(v, 7); app32(v, rnd()); }
		enc(OP_EvolveItem, v);
	}

	// pass-through opcodes (no encoder): bytes unchanged
	for (EmuOpcode op : {OP_ClientUpdate, OP_Death, OP_ApproveWorld, OP_EnterWorld, OP_TimeOfDay, OP_Weather}) { std::vector<uint8_t> v(1 + rr(40)); fill(v.data(), v.size()); enc(op, v); }
}
