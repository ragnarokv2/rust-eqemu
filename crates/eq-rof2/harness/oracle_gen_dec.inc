// Decoder input generators (one block per DECODE in rof2.cpp). Wire structs are RoF2::structs::*.
namespace S = RoF2::structs;

static S::InventorySlot_Struct rnd_rslot() {
	S::InventorySlot_Struct s; fill(&s, sizeof(s));
	if (rr(3)) { s.Type = (int16)rr(13) - 1; s.Slot = (int16)rr(60) - 1; s.SubIndex = rr(2) ? -1 : (int16)rr(201) - 1; s.AugIndex = rr(3) ? -1 : (int16)rr(8) - 1; }
	return s;
}
static S::TypelessInventorySlot_Struct rnd_tslot() {
	S::TypelessInventorySlot_Struct s; fill(&s, sizeof(s));
	if (rr(3)) { s.Slot = (int16)rr(60) - 1; s.SubIndex = rr(2) ? -1 : (int16)rr(201) - 1; s.AugIndex = rr(3) ? -1 : (int16)rr(8) - 1; }
	return s;
}

static void gen_decodes() {
	for (int i = 0; i < 30; ++i) { auto s = rnd_struct<S::Adventure_Sell_Struct>(); s.inventory_slot = rnd_tslot(); dec(OP_AdventureMerchantSell, bytes_of(s)); }
	dec_fixed<S::Adventure_Sell_Struct>(OP_AdventureMerchantSell, 1);
	for (int i = 0; i < 30; ++i) { auto s = rnd_struct<S::AltCurrencySellItem_Struct>(); s.inventory_slot = rnd_tslot(); dec(OP_AltCurrencySell, bytes_of(s)); }
	dec_fixed<S::AltCurrencySellItem_Struct>(OP_AltCurrencySell, 1);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::AltCurrencySelectItem_Struct>(); s.inventory_slot = rnd_tslot(); dec(OP_AltCurrencySellSelection, bytes_of(s)); }
	dec_fixed<S::AltCurrencySelectItem_Struct>(OP_AltCurrencySellSelection, 1);
	dec_fixed<S::Animation_Struct>(OP_Animation, 10);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::ApplyPoison_Struct>(); s.inventorySlot = rnd_tslot(); dec(OP_ApplyPoison, bytes_of(s)); }
	dec_fixed<S::ApplyPoison_Struct>(OP_ApplyPoison, 1);
	dec_fixed<S::AugmentInfo_Struct>(OP_AugmentInfo, 10);
	for (int i = 0; i < 30; ++i) { auto s = rnd_struct<S::AugmentItem_Struct>(); s.container_slot = rnd_rslot(); s.augment_slot = rnd_rslot(); dec(OP_AugmentItem, bytes_of(s)); }
	dec_fixed<S::AugmentItem_Struct>(OP_AugmentItem, 1);
	for (int i = 0; i < 30; ++i) { // OP_Barter
		static const uint32 acts[] = {S::RoF2BuyerActions::BuyerRemoveItem, S::RoF2BuyerActions::BuyerInspectBegin, S::RoF2BuyerActions::BuyerInspectEnd, S::RoF2BuyerActions::BuyerWelcomeMessage, S::RoF2BuyerActions::BuyerItemInspect, 99};
		dec(OP_Barter, with_action<S::BuyerWelcomeMessageUpdate_Struct>(acts[rr(6)]));
	}
	for (int i = 0; i < 15; ++i) { // OP_BazaarSearch
		auto s = rnd_struct<S::NewBazaarInspect_Struct>(); if (rr(3)) s.Beginning.Action = BazaarInspectItem;
		auto v = bytes_of(s); if (rr(4) == 0) v.push_back(0); dec(OP_BazaarSearch, v);
	}
	dec_fixed<S::BlockedBuffs_Struct>(OP_BlockedBuffs, 10);
	dec_fixed<S::BlockedBuffs_Struct>(OP_RemoveBlockedBuffs, 5);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::BookButton_Struct>(); s.slot = rnd_tslot(); dec(OP_BookButton, bytes_of(s)); }
	dec_fixed<S::BookButton_Struct>(OP_BookButton, 1);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::SpellBuffPacket_Struct>(); s.slotid = rr(80); dec(OP_Buff, bytes_of(s)); }
	dec_fixed<S::SpellBuffPacket_Struct>(OP_Buff, 1);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::BuffRemoveRequest_Struct>(); s.SlotID = rr(80); dec(OP_BuffRemoveRequest, bytes_of(s)); }
	dec_fixed<S::BuffRemoveRequest_Struct>(OP_BuffRemoveRequest, 1);
	for (int i = 0; i < 30; ++i) { // OP_BuyerItems (client wire format)
		uint32 a = rr(4) == 0 ? 77 : (rr(3) == 0 ? S::RoF2BuyerActions::BuyerSellItem : (rr(2) ? S::RoF2BuyerActions::BuyerModifyBuyLine : S::RoF2BuyerActions::BuyerBuyLine));
		std::vector<uint8_t> v; app32(v, a);
		auto trades = [&](uint32 n) { for (uint32 x = 0; x < n; ++x) { app32(v, rnd()); app32(v, rnd()); app32(v, rnd()); appstr(v, rs(20)); } };
		if (a == S::RoF2BuyerActions::BuyerModifyBuyLine || a == S::RoF2BuyerActions::BuyerBuyLine) {
			uint32 n = 1; if (a == S::RoF2BuyerActions::BuyerBuyLine) { n = rr(3); app16(v, (uint16)n); }
			for (uint32 k = 0; k < n; ++k) {
				app32(v, rnd()); app8(v, (uint8)rnd()); app32(v, rnd()); appstr(v, rs(30)); app32(v, rnd()); app32(v, rnd()); app8(v, (uint8)rnd()); app32(v, rnd());
				uint32 t = rr(3); app32(v, t); trades(t); for (int z = 0; z < 13; ++z) app8(v, (uint8)rnd());
			}
		} else if (a == S::RoF2BuyerActions::BuyerSellItem) {
			uint32 pm = rr(2); app32(v, pm); app32(v, rnd()); app32(v, rnd()); app32(v, rnd()); for (int z = 0; z < 11; ++z) app8(v, (uint8)rnd());
			app32(v, rnd()); app8(v, (uint8)rnd()); app32(v, rnd()); appstr(v, rs(40)); app32(v, rnd()); app32(v, rnd()); app8(v, (uint8)rnd()); app32(v, rnd());
			uint32 t = rr(3); app32(v, t); trades(t);
			if (pm) { app32(v, rnd()); app32(v, rnd()); app32(v, rnd()); appstr(v, rs(20)); } else for (int z = 0; z < 13; ++z) app8(v, (uint8)rnd());
			app32(v, rnd()); app32(v, rnd());
		} else { app32(v, rnd()); }
		dec(OP_BuyerItems, v);
	}
	for (int i = 0; i < 30; ++i) { auto s = rnd_struct<S::CastSpell_Struct>(); s.inventory_slot = rnd_rslot(); if (rr(2)) s.slot = rr(16); if (rr(5) == 0) s.slot = 255; dec(OP_CastSpell, bytes_of(s)); }
	dec_fixed<S::CastSpell_Struct>(OP_CastSpell, 1);
	for (int i = 0; i < 30; ++i) { // OP_ChannelMessage
		std::vector<uint8_t> v; appstr(v, rs(63)); appstr(v, rs(63)); app32(v, rnd()); app32(v, rnd()); app32(v, rnd()); for (int z = 0; z < 5; ++z) app8(v, (uint8)rnd()); app32(v, rnd()); appstr(v, rs(300));
		dec(OP_ChannelMessage, v);
	}
	dec_fixed<S::CharCreate_Struct>(OP_CharacterCreate, 10);
	dec_fixed<S::Consider_Struct>(OP_Consider, 10);
	dec_fixed<S::Consider_Struct>(OP_ConsiderCorpse, 5);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::Consume_Struct>(); s.inventory_slot = rnd_rslot(); dec(OP_Consume, bytes_of(s)); }
	dec_fixed<S::Consume_Struct>(OP_Consume, 1);
	dec_fixed<S::CombatDamage_Struct>(OP_Damage, 10);
	for (int i = 0; i < 30; ++i) { auto s = rnd_struct<S::DeleteItem_Struct>(); s.from_slot = rnd_rslot(); s.to_slot = rnd_rslot(); dec(OP_DeleteItem, bytes_of(s)); }
	dec_fixed<S::DeleteItem_Struct>(OP_DeleteItem, 1);
	dec_fixed<S::ExpeditionCommand_Struct>(OP_DzAddPlayer, 5);
	dec_fixed<S::DynamicZoneChooseZoneReply_Struct>(OP_DzChooseZoneReply, 5);
	dec_fixed<S::ExpeditionInviteResponse_Struct>(OP_DzExpeditionInviteResponse, 5);
	dec_fixed<S::ExpeditionCommand_Struct>(OP_DzMakeLeader, 5);
	dec_fixed<S::ExpeditionCommand_Struct>(OP_DzRemovePlayer, 5);
	dec_fixed<S::ExpeditionCommandSwap_Struct>(OP_DzSwapPlayer, 5);
	for (int i = 0; i < 20; ++i) { std::vector<uint8_t> v; app32(v, rnd()); auto m = rs(rr(4) == 0 ? 1500 : 100); appstr(v, m); dec(OP_Emote, v); }
	dec_fixed<S::EnvDamage2_Struct>(OP_EnvDamage, 5);
	dec_fixed<S::FaceChange_Struct>(OP_FaceChange, 5);
	dec_fixed<S::FindPersonRequest_Struct>(OP_FindPersonRequest, 5);
	dec_fixed<S::GMLastName_Struct>(OP_GMLastName, 5);
	dec_fixed<S::GroupCancel_Struct>(OP_GroupCancelInvite, 5);
	dec_fixed<S::GroupGeneric_Struct>(OP_GroupDisband, 5);
	dec_fixed<S::GroupFollow_Struct>(OP_GroupFollow, 5);
	dec_fixed<S::GroupFollow_Struct>(OP_GroupFollow2, 5);
	dec_fixed<S::GroupInvite_Struct>(OP_GroupInvite, 5);
	dec_fixed<S::GroupInvite_Struct>(OP_GroupInvite2, 5);
	for (int i = 0; i < 40; ++i) { // OP_GuildBank
		uint32 a = rr(10);
		std::vector<uint8_t> v;
		switch (a) {
		case 2: v = with_action<S::GuildBankPromote_Struct>(a); break;
		case 3: v = with_action<S::GuildBankViewItem_Struct>(a); break;
		case 5: v = with_action<S::GuildBankPermissions_Struct>(a); break;
		case 6: case 7: case 8: v = with_action<S::GuildBankWithdrawItem_Struct>(a); break;
		default: v = with_action<S::GuildBankPromote_Struct>(a); break;
		}
		if (rr(8) == 0) v.push_back(0);
		dec(OP_GuildBank, v);
	}
	dec_fixed<S::GuildDemoteStruct>(OP_GuildDemote, 5);
	dec_fixed<S::GuildCommand_Struct>(OP_GuildRemove, 5);
	dec_fixed<S::GuildStatus_Struct>(OP_GuildStatus, 5);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::GuildTributeDonateItemRequest_Struct>(); if (rr(2)) { auto r = rnd_rslot(); s.type = (uint32)r.Type; s.slot = r.Slot; s.sub_index = r.SubIndex; s.aug_index = r.AugIndex; } dec(OP_GuildTributeDonateItem, bytes_of(s)); }
	dec_fixed<S::GuildTributeDonateItemRequest_Struct>(OP_GuildTributeDonateItem, 1);
	dec_fixed<S::Inspect_Struct>(OP_InspectRequest, 5);
	dec_fixed<S::ItemViewRequest_Struct>(OP_ItemLinkClick, 5);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::ItemVerifyRequest_Struct>(); s.inventory_slot = rnd_rslot(); dec(OP_ItemVerifyRequest, bytes_of(s)); }
	dec_fixed<S::ItemVerifyRequest_Struct>(OP_ItemVerifyRequest, 1);
	dec_fixed<S::LoadSpellSet_Struct>(OP_LoadSpellSet, 10);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::LootingItem_Struct>(); s.slot_id = rr(2) ? rr(70) : (uint16)rnd(); dec(OP_LootItem, bytes_of(s)); }
	dec_fixed<S::LootingItem_Struct>(OP_LootItem, 1);
	for (int i = 0; i < 60; ++i) { auto s = rnd_struct<S::MoveItem_Struct>(); s.from_slot = rnd_rslot(); s.to_slot = rnd_rslot(); dec(OP_MoveItem, bytes_of(s)); }
	dec_fixed<S::MoveItem_Struct>(OP_MoveItem, 1);
	dec_fixed<S::PetCommand_Struct>(OP_PetCommands, 5);
	for (int i = 0; i < 30; ++i) { // OP_RaidInvite
		static const uint32 acts[] = {raidSetMotd, raidSetNote, raidAdd, 5};
		uint32 a = acts[rr(4)];
		std::vector<uint8_t> v;
		if (a == raidSetMotd) { auto s = rnd_struct<S::RaidMOTD_Struct>(); s.general.action = a; RSTR(s.motd); v = bytes_of(s); }
		else if (a == raidSetNote) { auto s = rnd_struct<S::RaidNote_Struct>(); s.general.action = a; RSTR(s.note); v = bytes_of(s); }
		else v = with_action<S::RaidGeneral_Struct>(a);
		if (rr(6) == 0) v.resize(100);
		dec(OP_RaidInvite, v);
	}
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::BookRequest_Struct>(); s.invslot = rnd_tslot(); RSTR(s.txtfile); dec(OP_ReadBook, bytes_of(s)); }
	dec_fixed<S::BookRequest_Struct>(OP_ReadBook, 1);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::RecipeAutoCombine_Struct>(); s.container_slot = rnd_rslot(); dec(OP_RecipeAutoCombine, bytes_of(s)); }
	dec_fixed<S::RecipeAutoCombine_Struct>(OP_RecipeAutoCombine, 1);
	dec_fixed<S::Resurrect_Struct>(OP_RezzAnswer, 5);
	dec_fixed<S::Save_Struct>(OP_Save, 3);
	dec_fixed<S::SetServerFilter_Struct>(OP_SetServerFilter, 5);
	dec_fixed<S::Merchant_Sell_Struct>(OP_ShopPlayerBuy, 5);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::Merchant_Purchase_Struct>(); s.inventory_slot = rnd_tslot(); dec(OP_ShopPlayerSell, bytes_of(s)); }
	dec_fixed<S::Merchant_Purchase_Struct>(OP_ShopPlayerSell, 1);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::Parcel_Struct>(); s.inventory_slot = rnd_tslot(); dec(OP_ShopSendParcel, bytes_of(s)); }
	dec_fixed<S::Parcel_Struct>(OP_ShopSendParcel, 1);
	auto serial = [](char *dst, size_t cap) { auto s = rr(4) == 0 ? rs(cap - 1) : (rr(4) == 0 ? "-" + std::to_string(rr(100000)) : (rr(5) == 0 ? std::string("99999999999999999999999") : std::to_string((uint64)rnd() * rr(5000)))); memset(dst, 0, cap); memcpy(dst, s.data(), std::min(s.size(), cap - 1)); };
	for (int i = 0; i < 40; ++i) { // OP_Trader
		static const uint32 acts[] = {S::RoF2BazaarTraderBuyerActions::BeginTraderMode, S::RoF2BazaarTraderBuyerActions::EndTraderMode, S::RoF2BazaarTraderBuyerActions::ListTraderItems, S::RoF2BazaarTraderBuyerActions::PriceUpdate, 44};
		uint32 a = acts[rr(5)];
		std::vector<uint8_t> v;
		if (a == S::RoF2BazaarTraderBuyerActions::BeginTraderMode) { auto s = std::make_unique<S::BeginTrader_Struct>(); fill(s.get(), sizeof(*s)); s->action = a; for (auto &it : s->items) { serial(it.serial_number, sizeof(it.serial_number)); it.unknown_018 = 0; } v.assign((uint8_t *)s.get(), (uint8_t *)s.get() + sizeof(*s)); }
		else if (a == S::RoF2BazaarTraderBuyerActions::EndTraderMode) v = with_action<S::Trader_ShowItems_Struct>(a);
		else if (a == S::RoF2BazaarTraderBuyerActions::PriceUpdate) { auto s = rnd_struct<S::TraderPriceUpdate_Struct>(); s.action = a; serial(s.serial_number, sizeof(s.serial_number)); v = bytes_of(s); }
		else v = with_action<S::Trader_ShowItems_Struct>(a);
		if (rr(8) == 0) v.push_back(0);
		dec(OP_Trader, v);
	}
	dec_fixed<S::TraderBuy_Struct>(OP_TraderBuy, 10);
	for (int i = 0; i < 40; ++i) { // OP_TraderShop
		static const uint32 acts[] = {S::RoF2BazaarTraderBuyerActions::BazaarSearch, S::RoF2BazaarTraderBuyerActions::ClickTrader, S::RoF2BazaarTraderBuyerActions::BazaarInspect, S::RoF2BazaarTraderBuyerActions::FirstOpenSearch, S::RoF2BazaarTraderBuyerActions::WelcomeMessage, S::RoF2BazaarTraderBuyerActions::BuyTraderItem, 61};
		uint32 a = acts[rr(7)];
		std::vector<uint8_t> v;
		if (a == S::RoF2BazaarTraderBuyerActions::BazaarSearch) { auto s = rnd_struct<S::BazaarSearch_Struct>(); s.action = a; if (rr(2)) s.type = UINT32_MAX; v = bytes_of(s); }
		else if (a == S::RoF2BazaarTraderBuyerActions::ClickTrader) v = with_action<S::TraderClick_Struct>(a);
		else if (a == S::RoF2BazaarTraderBuyerActions::BazaarInspect) { auto s = rnd_struct<S::BazaarInspect_Struct>(); s.action = a; serial(s.serial_number, sizeof(s.serial_number)); v = bytes_of(s); }
		else if (a == S::RoF2BazaarTraderBuyerActions::BuyTraderItem) v = with_action<S::TraderBuy_Struct>(a);
		else v = with_action<S::TraderClick_Struct>(a);
		if (rr(8) == 0) v.push_back(0);
		dec(OP_TraderShop, v);
	}
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::NewCombine_Struct>(); s.container_slot = rnd_rslot(); s.guildtribute_slot = rnd_rslot(); dec(OP_TradeSkillCombine, bytes_of(s)); }
	dec_fixed<S::NewCombine_Struct>(OP_TradeSkillCombine, 1);
	for (int i = 0; i < 20; ++i) { auto s = rnd_struct<S::TributeItem_Struct>(); s.inventory_slot = rnd_rslot(); dec(OP_TributeItem, bytes_of(s)); }
	dec_fixed<S::TributeItem_Struct>(OP_TributeItem, 1);
	dec_fixed<S::Who_All_Struct>(OP_WhoAllRequest, 5);
	dec_fixed<S::VeteranClaim>(OP_VetClaimRequest, 5);
	dec_fixed<S::ZoneChange_Struct>(OP_ZoneChange, 5);
	dec_fixed<S::ClientZoneEntry_Struct>(OP_ZoneEntry, 5);
	// pass-through decoders
	for (EmuOpcode op : {OP_ClientUpdate, OP_TargetCommand, OP_Camp, OP_Jump}) { std::vector<uint8_t> v(1 + rr(40)); fill(v.data(), v.size()); dec(op, v); }
}
