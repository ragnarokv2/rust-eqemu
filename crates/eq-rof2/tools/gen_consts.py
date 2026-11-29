# Emit harness/oracle_consts.inc: C++ that prints every constant rof2.cpp uses, as Rust source
# (exact C++ type -> Rust type). The oracle's output becomes src/consts.rs.
import os, re
src=open(os.environ['EQEMU_CPP_DIR']+'/common/patches/rof2.cpp',encoding='utf-8',errors='replace').read()
src=re.sub(r'#if 0.*?#endif','',src,flags=re.S)
src = re.sub(r'//[^\n]*', '', src)
src = re.sub(r'/\*.*?\*/', '', src, flags=re.S)
q=set(re.findall(r'\b((?:EQ::)?(?:structs::)?(?:invtype|invslot|invbag|invaug|spells|profile|constants|textures|item|RoF2BuyerActions|RoF2BazaarTraderBuyerActions|AppearanceType|Class|Race|AlternateCurrencyMode|EvolvingItems::Actions)::[A-Za-z_]\w*)\b',src))
q -= {'EQ::spells::CastingSlot','spells::CastingSlot'}
macros=['BLOCKED_BUFF_COUNT','BUFF_COUNT','MAX_PP_AA_ARRAY','MAX_PP_DISCIPLINES','MAX_PP_LANGUAGE','MAX_PP_SKILL','MAX_PP_INNATE_SKILL','PET_BUFF_COUNT','MAX_RECAST_TYPES','MAX_LEADERSHIP_AA_ARRAY','MAX_TRIBUTE_TIERS','PARCEL_MONEY_ITEM_ID','INVALID_INDEX']
rof2_arr=['structs::BLOCKED_BUFF_COUNT','structs::BUFF_COUNT','structs::MAX_PP_AA_ARRAY','structs::MAX_PP_DISCIPLINES','structs::MAX_PP_LANGUAGE','structs::MAX_PP_SKILL','structs::MAX_PP_INNATE_SKILL','IINVALID','INULL','invtype::POSSESSIONS_SIZE','invslot::GENERAL_END','invtype::MERCHANT_SIZE']
enums=sorted(set(re.findall(r'\b((?:raid|groupAct|Barter_|BazaarPriceChange_)\w+)\b',src)) - {'raidGen','raid_gen','raid_leadership_exp','raid_leadership_points','raidAutoconsent'})
enums+=['TraderOn','TraderOff','ListTraderItems','TraderAck2','PriceUpdate','BuyTraderItem','AddTraderToBazaarWindow','RemoveTraderFromBazaarWindow','ClickTrader','BazaarSearch','BazaarInspect','WelcomeMessage','DeliveryCostUpdate','BazaarInspectItem','RaidCommandAcceptInvite',
        'ItemPacketCharInventory','ItemPacketInvalid','ItemPacketLoot','ItemPacketMerchant','ItemPacketParcel','ItemPacketTrade']
items=[]
def add(expr):
    if expr.startswith('EQ::') or expr in macros or expr in enums or expr.split('::')[0] in ('Class','Race','AppearanceType','AlternateCurrencyMode','EvolvingItems'):
        path=expr[4:] if expr.startswith('EQ::') else expr
        items.append((expr,'eq',path.replace('EvolvingItems::Actions','EvolvingItemsActions')))
    else:
        items.append((expr,'rof2',expr.replace('structs::','')))
for e in sorted(q)+macros+rof2_arr+enums: add(e)
for n in ['AA_Ability','BuyerItemSearchResultEntry_Struct','GuildMembers_Struct','GuildMemberEntry_Struct','MercenaryDataUpdate_Struct','MercenaryData_Struct','MercenaryListEntry_Struct','MercenaryMerchantList_Struct','MercenaryStance_Struct','NoMercenaryHired_Struct','SendAA_Struct','VeteranReward','VeteranRewardEntry','VeteranRewardItem','ZonePlayerToBind_Struct','CharacterSelect_Struct','CharacterSelectEntry_Struct','TributeAbility_Struct','ZonePoints','ZonePoint_Entry','Door_Struct','ItemSerializationHeader','EvolvingItem_Struct','ItemSerializationHeaderFinish','ItemBodyStruct','ItemSecondaryBodyStruct','ItemTertiaryBodyStruct','ClickEffectStruct','ProcEffectStruct','WornEffectStruct','ItemQuaternaryBodyStruct']:
    items.append((f'sizeof(structs::{n})','rof2',f'size::{n}'))
for n in ['EvolveXPWindowSendDetails_Struct','EQ::InternalSerializedItem_Struct','ItemPacket_Struct','BuyerGeneric_Struct','BazaarSearchMessaging_Struct','Internal_GuildMembers_Struct','Internal_GuildMemberEntry_Struct','InternalVeteranReward','Track_Struct','WhoAllReturnStruct','TaskDescriptionHeader_Struct','TaskDescriptionData1_Struct','TaskDescriptionData2_Struct','TaskDescriptionTrailer_Struct','CharacterSelect_Struct','CharacterSelectEntry_Struct','Spawn_Struct','PlayerProfile_Struct','AARankInfo_Struct','AARankEffect_Struct','Door_Struct','ZonePoints','TributeAbility_Struct','GroupUpdate2_Struct','GroupJoin_Struct','GroupLeadershipAAUpdate_Struct','MercenaryMerchantList_Struct','MercenaryDataUpdate_Struct','EQ::ItemData']:
    items.append((f'sizeof({n})','eq',f'size::{n.split("::")[-1]}'))
seen=set(); out=['template<typename T, bool = std::is_enum_v<T>> struct ut { using type = T; }; template<typename T> struct ut<T, true> { using type = std::underlying_type_t<T>; };','template<typename T> static const char *rty() { if (std::is_floating_point_v<T>) return "f64"; switch (sizeof(T)) { case 1: return std::is_signed_v<T> ? "i8" : "u8"; case 2: return std::is_signed_v<T> ? "i16" : "u16"; case 4: return std::is_signed_v<T> ? "i32" : "u32"; default: return std::is_signed_v<T> ? "i64" : "u64"; } }',
     '#define C(mod, path, expr) printf("%s %s %s %lld\\n", mod, path, rty<typename ut<std::remove_cv_t<std::remove_reference_t<decltype(expr)>>>::type>(), (long long)(expr));',
     'namespace RoF2 { static void dump_consts() {']
for expr,mod,path in items:
    if (mod,path) in seen: continue
    seen.add((mod,path)); out.append(f'\tC("{mod}", "{path}", {expr})')
out.append('} }')
open('harness/oracle_consts.inc','w').write('\n'.join(out)+'\n')
print(len(seen))
