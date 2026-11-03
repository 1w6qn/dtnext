# 02b · 真实存档形状快照（自动生成）

> 来源：D:/develop/DoctorateTs/data/user/databases/1.json（uid=1，1,319,799 字节）。
> 生成方式：tmp/inventory/save-shape.mjs（只读；本文件由脚本生成，勿手改）。扫描全部 52 个分区的二级形状。
> 本文件是**经验形状**；类型定义与语义以 02-player-state.md 为准，内存预算见 02 §6。

## 总览

| 指标 | 值 |
| --- | --- |
| 顶层分区数 | 52 |
| 顶层 JSON 字节（重新序列化） | 1319181 |
| 最大分区 | dungeon（263408B） |
| 键名占字节（引号+冒号开销前） | 691,336B（见 02 §0，52.4%） |

## 分区清单（按字节排序）

| # | 分区 | 类型 | 字节 | 一级子项 | 最大深度 | 一级子项样例 |
| ---: | --- | --- | ---: | ---: | ---: | --- |
| 1 | dungeon | object | 263408 | 4 | 5 | stages:object, cowLevel:object, hideStages:object, mainlineBannedStages:array |
| 2 | troop | object | 196986 | 7 | 7 | curCharInstId:number, curSquadCount:number, squads:object, chars:object, addon:object, charGroup:object, charMission:object |
| 3 | building | object | 190842 | 9 | 8 | status:object, chars:object, roomSlots:object, rooms:object, furniture:object, diyPresetSolutions:object, assist:array, solution:object, ... |
| 4 | rlv2 | object | 129624 | 3 | 8 | outer:object, current:object, pinned:string |
| 5 | medal | object | 110027 | 2 | 5 | medals:object, custom:object |
| 6 | dexNav | object | 69133 | 4 | 4 | character:object, formula:object, enemy:object, teamV2:object |
| 7 | storyreview | object | 61433 | 2 | 5 | groups:object, tags:object |
| 8 | status | object | 53577 | 43 | 2 | nickName:string, nickNumber:string, level:number, exp:number, socialPoint:number, gachaTicket:number, tenGachaTicket:number, instantFinishTicket:number, ... |
| 9 | tshop | object | 47258 | 82 | 4 | shop_act9d0:object, shop_act10d5:object, shop_act11d0:object, shop_act12d0:object, shop_act13d0:object, shop_act13d2:object, shop_act13d5:object, shop_act15d0:object, ... |
| 10 | mission | object | 39816 | 3 | 6 | missions:object, missionRewards:object, missionGroups:object |
| 11 | shop | object | 34587 | 10 | 5 | LS:object, HS:object, ES:object, CASH:object, GP:object, FURNI:object, SOCIAL:object, EPGS:object, ... |
| 12 | crisis | object | 25082 | 8 | 7 | current:string, lst:number, nst:number, map:object, shop:object, training:object, season:object, box:array |
| 13 | gacha | object | 12916 | 8 | 5 | newbee:object, normal:object, limit:object, linkage:object, attain:object, single:object, fesClassic:object, special:object |
| 14 | deepSea | object | 11123 | 8 | 3 | places:object, nodes:object, choices:object, events:object, treasures:object, stories:object, techTrees:object, logs:object |
| 15 | skin | object | 9395 | 2 | 2 | characterSkins:object, skinTs:object |
| 16 | siracusaMap | object | 8517 | 4 | 8 | select:null, card:object, opera:object, area:object |
| 17 | inventory | object | 7870 | 400 | 1 | 2001:number, 2002:number, 2003:number, 2004:number, 3003:number, 3105:number, 3112:number, 3113:number, ... |
| 18 | tower | object | 7214 | 3 | 7 | current:object, outer:object, season:object |
| 19 | retro | object | 6631 | 7 | 3 | coin:number, supplement:number, block:object, lst:number, nst:number, trail:object, rewardPerm:array |
| 20 | crisisV2 | object | 5727 | 5 | 6 | current:string, seasons:object, shop:object, newRecordTs:number, nst:number |
| 21 | consumable | object | 4129 | 110 | 3 | LIMITED_TKT_GACHA_10_903:object, LMTGS_COIN_903:object, ap_supply_lt_100:object, ap_supply_lt_010:object, randomMaterial_3:object, randomMaterial_1:object, randomMaterialRune_1:object, randomMaterialRune_2:object, ... |
| 22 | mainline | object | 3798 | 6 | 9 | record:object, cache:array, version:number, additionalMission:object, charVoiceRecord:object, explore:object |
| 23 | avatar | object | 3731 | 1 | 3 | avatar_icon:object |
| 24 | campaignsV2 | object | 2674 | 7 | 4 | campaignCurrentFee:number, campaignTotalFee:number, lastRefreshTs:number, instances:object, open:object, missions:object, sweepMaxKills:object |
| 25 | carousel | object | 2310 | 1 | 3 | furnitureShop:object |
| 26 | car | object | 2157 | 3 | 3 | battleCar:object, exhibitionCar:object, accessories:object |
| 27 | activity | object | 1393 | 52 | 5 | LOGIN_ONLY:object, CHECKIN_ONLY:object, TYPE_ACT9D0:object, AVG_ONLY:object, TYPE_ACT4D0:object, COLLECTION:object, TYPE_ACT5D1:object, TYPE_ACT5D0:object, ... |
| 28 | charm | object | 1213 | 2 | 2 | charms:object, squad:array |
| 29 | aprilFool | object | 1051 | 3 | 5 | act3fun:object, act4fun:object, act5fun:object |
| 30 | background | object | 915 | 2 | 5 | selected:string, bgs:object |
| 31 | social | object | 694 | 5 | 3 | assistCharList:array, yesterdayReward:object, yCrisisSs:string, medalBoard:object, yCrisisV2Ss:string |
| 32 | charRotation | object | 612 | 2 | 5 | current:string, preset:object |
| 33 | recruit | object | 609 | 1 | 5 | normal:object |
| 34 | nameCardStyle | object | 435 | 3 | 6 | componentOrder:array, skin:object, misc:object |
| 35 | homeTheme | object | 420 | 2 | 5 | selected:string, themes:object |
| 36 | trainingGround | object | 383 | 1 | 3 | stages:object |
| 37 | npcAudio | object | 285 | 5 | 2 | char_511_asnipe:object, char_510_amedic:object, char_508_aguard:object, char_509_acast:object, char_513_apionr:object |
| 38 | checkIn | object | 225 | 5 | 2 | canCheckIn:number, checkInGroupId:string, checkInRewardIndex:number, checkInHistory:array, newbiePackage:object |
| 39 | openServer | object | 218 | 3 | 3 | checkIn:object, chainLogin:object, fullOpen:object |
| 40 | collectionReward | object | 198 | 1 | 2 | team:object |
| 41 | templateTrap | object | 141 | 1 | 5 | domains:object |
| 42 | pushFlags | object | 87 | 5 | 1 | hasGifts:number, hasFriendRequest:number, hasClues:number, hasFreeLevelGP:number, status:number |
| 43 | limitedBuff | object | 86 | 2 | 3 | dailyUsage:object, inventory:object |
| 44 | sandboxPerm | object | 46 | 2 | 2 | template:object, isClose:boolean |
| 45 | ticket | object | 45 | 1 | 2 | et_ObsidianPass_rep_1:object |
| 46 | checkMeta | object | 33 | 2 | 1 | version:number, ts:number |
| 47 | roguelike | object | 30 | 2 | 1 | current:null, stable:null |
| 48 | backflow | object | 29 | 2 | 1 | open:boolean, current:null |
| 49 | event | object | 23 | 1 | 1 | building:number |
| 50 | setting | object | 23 | 1 | 2 | perf:object |
| 51 | share | object | 20 | 1 | 1 | shareMissions:object |
| 52 | equipment | object | 2 | 0 | 0 |  |

## 全部 52 个分区的二级形状

### dungeon（263408B，object，4 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| stages | object | 262626 | 1922 | main_00-01:object, wk_melee_1:object, wk_armor_1:object, wk_kc_1:object, ... |
| cowLevel | object | 542 | 6 | spst_08-02:object, spst_08-04:object, spst_08-01:object, spst_08-03:object, ... |
| hideStages | object | 177 | 2 | act19side_s01:object, act19side_s02:object |
| mainlineBannedStages | array | 2 | 0 | [] |

### troop（196986B，object，7 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| chars | object | 168781 | 317 | 1:object, 2:object, 3:object, 4:object, ... |
| addon | object | 12340 | 83 | char_180_amgoat:object, char_009_12fce:object, char_285_medic2:object, char_208_melan:object, ... |
| charGroup | object | 11177 | 294 | char_002_amiya:object, char_502_nblade:object, char_500_noirc:object, char_503_rang:object, ... |
| squads | object | 2998 | 4 | 0:object, 1:object, 2:object, 3:object |
| charMission | object | 1595 | 20 | char_121_lava:object, char_1011_lava2:object, char_263_skadi:object, char_1012_skadi2:object, ... |
| curCharInstId | number | 3 | 0 | 318 |
| curSquadCount | number | 1 | 0 | 4 |

### building（190842B，object，9 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| chars | object | 76769 | 312 | 1:object, 2:object, 3:object, 4:object, ... |
| furniture | object | 73373 | 1424 | furni_warehouse_cardboard_01:object, furni_warehouse_storageshelf_01:object, furni_warehouse_boxes_01:object, furni_warehouse_boxes_02:object, ... |
| rooms | object | 32526 | 12 | CONTROL:object, ELEVATOR:object, POWER:object, MANUFACTURE:object, ... |
| roomSlots | object | 4926 | 48 | slot_34:object, slot_37:object, slot_38:object, slot_33:object, ... |
| solution | object | 1754 | 1 | furnitureTs:object |
| music | object | 1203 | 3 | inUse:boolean, selected:string, state:object |
| status | object | 161 | 2 | labor:object, workshop:object |
| assist | array | 20 | 5 | [5 items] |
| diyPresetSolutions | object | 2 | 0 |  |

### rlv2（129624B，object，3 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| outer | object | 128794 | 6 | rogue_1:object, rogue_2:object, rogue_3:object, rogue_4:object, ... |
| current | object | 790 | 8 | player:object, record:object, map:object, inventory:object, ... |
| pinned | string | 9 | 0 | "rogue_4" |

### medal（110027B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| medals | object | 109956 | 1190 | medal_player_lv_01:object, medal_player_lv_02:object, medal_player_lv_03:object, medal_player_joingame_01:object, ... |
| custom | object | 50 | 2 | currentIndex:string, customs:object |

### dexNav（69133B，object，4 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| enemy | object | 46800 | 2 | enemies:object, stage:object |
| character | object | 18183 | 317 | char_002_amiya:object, char_502_nblade:object, char_500_noirc:object, char_503_rang:object, ... |
| teamV2 | object | 3538 | 43 | rhodes:object, action4:object, victoria:object, reserve1:object, ... |
| formula | object | 568 | 3 | shop:object, manufacture:object, workshop:object |

### storyreview（61433B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| groups | object | 61386 | 58 | 1stact:object, act3d0:object, act5d0:object, act9d0:object, ... |
| tags | object | 28 | 1 | knownStoryAcceleration:number |

### status（53577B，object，43 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| flags | object | 52648 | 1217 | init:number, obt/guide/l0-0/0_home_ui:number, obt/guide/l0-0/1_recruit_adv:number, obt/guide/l0-0/2_make_squad:number, ... |
| avatar | object | 40 | 2 | type:string, id:string |
| secretarySkinId | string | 20 | 0 | "char_1012_skadi2#2" |
| birthday | object | 20 | 2 | month:number, day:number |
| secretary | string | 18 | 0 | "char_1012_skadi2" |
| globalVoiceLan | string | 13 | 0 | "CN_MANDARIN" |
| lastRefreshTs | number | 10 | 0 | 1786248546 |
| lastApAddTime | number | 10 | 0 | 1786442344 |
| registerTs | number | 10 | 0 | 1588414598 |
| lastOnlineTs | number | 10 | 0 | 1786248546 |
| resume | string | 10 | 0 | "20120712" |
| serverName | string | 8 | 0 | "泰拉" |
| nickName | string | 7 | 0 | "1w6qn" |
| gold | number | 7 | 0 | 5729506 |
| nickNumber | string | 6 | 0 | "5561" |
| exp | number | 5 | 0 | 14864 |
| progress | number | 5 | 0 | 30000 |
| lggShard | number | 4 | 0 | 1733 |
| diamondShard | number | 4 | 0 | 1570 |
| mainStageProgress | null | 4 | 0 | null |
| level | number | 3 | 0 | 112 |
| instantFinishTicket | number | 3 | 0 | 639 |
| hggShard | number | 3 | 0 | 161 |
| recruitLicense | number | 3 | 0 | 112 |
| ...（19 个更多子键） | | | | |

### tshop（47258B，object，82 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| sandbox_1 | object | 4368 | 3 | coin:number, info:array, progressInfo:object |
| shop_act38side | object | 1218 | 3 | coin:number, info:array, progressInfo:object |
| shop_act31side | object | 1126 | 3 | coin:number, info:array, progressInfo:object |
| shop_act35side | object | 1086 | 3 | coin:number, info:array, progressInfo:object |
| shop_act20side | object | 913 | 3 | coin:number, info:array, progressInfo:object |
| shop_act12sre | object | 908 | 3 | coin:number, info:array, progressInfo:object |
| shop_act25side | object | 876 | 3 | coin:number, info:array, progressInfo:object |
| shop_act15side | object | 874 | 3 | coin:number, info:array, progressInfo:object |
| shop_act25sre | object | 855 | 3 | coin:number, info:array, progressInfo:object |
| shop_act17sre | object | 853 | 3 | coin:number, info:array, progressInfo:object |
| shop_act13d2 | object | 844 | 3 | coin:number, info:array, progressInfo:object |
| shop_act29sre | object | 841 | 3 | coin:number, info:array, progressInfo:object |
| shop_act26sre | object | 793 | 3 | coin:number, info:array, progressInfo:object |
| shop_act27sre | object | 793 | 3 | coin:number, info:array, progressInfo:object |
| shop_act17d5 | object | 770 | 3 | coin:number, info:array, progressInfo:object |
| shop_act28sre | object | 760 | 3 | coin:number, info:array, progressInfo:object |
| shop_act19side | object | 749 | 3 | coin:number, info:array, progressInfo:object |
| shop_act18sre | object | 749 | 3 | coin:number, info:array, progressInfo:object |
| shop_act10sre | object | 748 | 3 | coin:number, info:array, progressInfo:object |
| shop_act21side | object | 747 | 3 | coin:number, info:array, progressInfo:object |
| shop_act20sre | object | 747 | 3 | coin:number, info:array, progressInfo:object |
| shop_act30sre | object | 747 | 3 | coin:number, info:array, progressInfo:object |
| shop_act19sre | object | 728 | 3 | coin:number, info:array, progressInfo:object |
| shop_act17side | object | 723 | 3 | coin:number, info:array, progressInfo:object |
| ...（58 个更多子键） | | | | |

### mission（39816B，object，3 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| missions | object | 35652 | 7 | OPENSERVER:object, DAILY:object, WEEKLY:object, GUIDE:object, ... |
| missionGroups | object | 3554 | 270 | openseverTaskGroup1:number, guide_g_1:number, main_1:number, act9d0:number, ... |
| missionRewards | object | 562 | 3 | dailyPoint:number, weeklyPoint:number, rewards:object |

### shop（34587B，object，10 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| FURNI | object | 28005 | 2 | info:array, groupInfo:object |
| HS | object | 1541 | 3 | curShopId:string, info:array, progressInfo:object |
| ES | object | 927 | 3 | curShopId:string, info:array, lastClick:number |
| EPGS | object | 907 | 1 | info:array |
| GP | object | 905 | 5 | oneTime:object, level:object, weekly:object, monthly:object, ... |
| LS | object | 694 | 3 | curShopId:string, curGroupId:string, info:array |
| REP | object | 683 | 1 | info:array |
| SOCIAL | object | 448 | 3 | curShopId:string, info:array, charPurchase:object |
| CLASSIC | object | 388 | 2 | info:array, progressInfo:object |
| CASH | object | 11 | 1 | info:array |

### crisis（25082B，object，8 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| season | object | 19684 | 11 | rune_season_1_1:object, rune_season_2_1:object, rune_season_3_1:object, rune_season_4_1:object, ... |
| shop | object | 3057 | 3 | coin:number, info:array, progressInfo:object |
| map | object | 1141 | 30 | rune_01-02:object, rune_02-01:object, rune_02-02:object, rune_02-03:object, ... |
| training | object | 1106 | 3 | currentStage:array, stage:object, nst:number |
| lst | number | 10 | 0 | 1698539717 |
| nst | number | 10 | 0 | 1698609600 |
| current | string | 2 | 0 | "" |
| box | array | 2 | 0 | [] |

### gacha（12916B，object，8 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| normal | object | 9818 | 158 | LIMITED_9_0_3:object, NORM_9_0_5:object, NORM_9_0_4:object, NORM_9_0_6:object, ... |
| limit | object | 818 | 20 | LIMITED_9_0_3:object, LIMITED_14_0_1:object, LIMITED_16_0_1:object, LIMITED_16_0_4:object, ... |
| single | object | 802 | 8 | SINGLE_37_0_1:object, SINGLE_40_0_1:object, SINGLE_45_0_1:object, SINGLE_45_0_4:object, ... |
| linkage | object | 653 | 5 | LINKAGE_17_0_1:object, LINKAGE_36_0_1:object, LINKAGE_48_0_1:object, LINKAGE_48_0_3:object, ... |
| fesClassic | object | 401 | 3 | FESCLASSIC_38_0_2:object, FESCLASSIC_41_0_2:object, FESCLASSIC_52_0_2:object |
| special | object | 153 | 1 | SPECIAL_54_0_5:object |
| attain | object | 141 | 4 | ATTAIN_24_0_3:object, ATTAIN_34_0_3:object, ATTAIN_45_0_5:object, ATTAIN_57_0_4:object |
| newbee | object | 44 | 3 | openFlag:number, cnt:number, poolId:string |

### deepSea（11123B，object，8 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| logs | object | 3231 | 22 | chapter_1:array, chapter_2:array, chapter_3:array, chapter_4:array, ... |
| nodes | object | 3146 | 161 | node_landmark1_1:number, node_s_st01:number, node_event1_1:number, node_battle_1:number, ... |
| events | object | 1293 | 88 | p1_4_lock:number, event1_1:number, event1_2:number, event1_4:number, ... |
| places | object | 1203 | 124 | p1_1:number, p2_1:number, p3_1:number, p4_1:number, ... |
| choices | object | 889 | 40 | node_choice1_1:array, node_choice1_2:array, node_choice1_3:array, node_choice1_4:array, ... |
| treasures | object | 733 | 42 | treasure1_1:number, treasure1_2:number, treasure1_3:number, treasure1_4:number, ... |
| stories | object | 301 | 12 | level_act17side_st01:number, level_act17side_st02:number, level_act17side_st03:number, level_act17side_st04:number, ... |
| techTrees | object | 241 | 5 | tech_1:object, tech_2:object, tech_3:object, tech_4:object, ... |

### skin（9395B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| skinTs | object | 5277 | 141 | char_164_nightm@epoque#5:number, char_212_ansel@summer#1:number, char_147_shining@summer#1:number, char_337_utage@summer#4:number, ... |
| characterSkins | object | 4089 | 144 | char_123_fang@winter#1:number, char_002_amiya@epoque#4:number, char_122_beagle@boc#1:number, char_164_nightm@epoque#5:number, ... |

### siracusaMap（8517B，object，4 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| card | object | 7927 | 10 | char_card_Texas:object, char_card_Lavinia:object, char_card_Leontuzzo:object, char_card_Lappland:object, ... |
| opera | object | 400 | 4 | total:number, show:null, release:object, like:object |
| area | object | 150 | 9 | area_centro:number, area_rione:number, area_saluzzo:number, area_teatro:number, ... |
| select | null | 4 | 0 | null |

### inventory（7870B，object，400 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| 2001 | number | 4 | 0 | 2023 |
| 2002 | number | 4 | 0 | 2036 |
| 3003 | number | 4 | 0 | 2140 |
| 3112 | number | 4 | 0 | 1948 |
| 2003 | number | 3 | 0 | 112 |
| 3301 | number | 3 | 0 | 815 |
| 3302 | number | 3 | 0 | 321 |
| 3303 | number | 3 | 0 | 154 |
| 4006 | number | 3 | 0 | 652 |
| 30011 | number | 3 | 0 | 728 |
| 30021 | number | 3 | 0 | 290 |
| 30022 | number | 3 | 0 | 265 |
| 30031 | number | 3 | 0 | 822 |
| 30032 | number | 3 | 0 | 519 |
| 30043 | number | 3 | 0 | 230 |
| 30051 | number | 3 | 0 | 342 |
| 30052 | number | 3 | 0 | 202 |
| 30083 | number | 3 | 0 | 103 |
| 31033 | number | 3 | 0 | 173 |
| 31043 | number | 3 | 0 | 131 |
| 31053 | number | 3 | 0 | 150 |
| 31063 | number | 3 | 0 | 106 |
| EPGS_COIN | number | 3 | 0 | 934 |
| mod_update_token_1 | number | 3 | 0 | 389 |
| ...（376 个更多子键） | | | | |

### tower（7214B，object，3 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| season | object | 3494 | 6 | id:string, finishTs:number, missions:object, passWithGodCard:object, ... |
| outer | object | 3358 | 7 | training:object, towers:object, hasTowerPass:number, pickedGodCard:object, ... |
| current | object | 331 | 6 | status:object, layer:array, cards:object, godCard:object, ... |

### retro（6631B，object，7 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| trail | object | 4540 | 23 | permanent_sidestory_2_Heart_Of_Surging_Flame:object, permanent_sidestory_1_Grani_And_The_Treasure_Of_Knights:object, permanent_sidestory_3_Code_Of_Brawl:object, permanent_sub_1_Darknights_Memoir:object, ... |
| block | object | 1998 | 31 | permanent_sub_1_Darknights_Memoir:object, permanent_sub_2_A_Walk_In_The_Dust:object, permanent_sidestory_1_Grani_And_The_Treasure_Of_Knights:object, permanent_sidestory_2_Heart_Of_Surging_Flame:object, ... |
| lst | number | 10 | 0 | 1737728926 |
| nst | number | 10 | 0 | 1737748800 |
| rewardPerm | array | 2 | 0 | [] |
| coin | number | 1 | 0 | 2 |
| supplement | number | 1 | 0 | 1 |

### crisisV2（5727B，object，5 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| seasons | object | 3665 | 2 | crisis_v2_season_1_1:object, crisis_v2_season_2_1:object |
| shop | object | 1995 | 3 | coin:number, info:array, progressInfo:object |
| newRecordTs | number | 10 | 0 | 1711839732 |
| current | string | 2 | 0 | "" |
| nst | number | 2 | 0 | -1 |

### consumable（4129B，object，110 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| ap_supply_lt_120 | object | 103 | 3 | 594:object, 595:object, 596:object |
| EXTERMINATION_AGENT | object | 69 | 2 | 593:object, 597:object |
| LMTGS_COIN_5801 | object | 36 | 1 | 599:object |
| ap_supply_lt_100_2024_6 | object | 35 | 1 | 590:object |
| randomMaterialRune_5 | object | 27 | 1 | 104:object |
| randomMaterialRune_6 | object | 27 | 1 | 124:object |
| randomMaterialRune_8 | object | 27 | 1 | 142:object |
| randomMaterial_6 | object | 27 | 1 | 148:object |
| voucher_recruitR5_pick2701 | object | 27 | 1 | 152:object |
| randomMaterialRune_9 | object | 27 | 1 | 170:object |
| randomMaterialRune_10 | object | 27 | 1 | 216:object |
| randomMaterial_7 | object | 27 | 1 | 234:object |
| randomMaterialRune_11 | object | 27 | 1 | 275:object |
| randomMaterialRune_12 | object | 27 | 1 | 338:object |
| randomMaterial_8 | object | 27 | 1 | 339:object |
| voucher_recruitR5_pick3801 | object | 27 | 1 | 349:object |
| randomMaterial_rhine2 | object | 27 | 1 | 351:object |
| randomMaterial_siesta2 | object | 27 | 1 | 385:object |
| randomMaterial_9 | object | 27 | 1 | 409:object |
| randomMaterial_leith2 | object | 27 | 1 | 419:object |
| voucher_recruitR5_pick5001 | object | 27 | 1 | 494:object |
| randomMaterial_10 | object | 27 | 1 | 497:object |
| voucher_elite_II_4 | object | 27 | 1 | 523:object |
| voucher_skill_specialLevelMax_5 | object | 27 | 1 | 524:object |
| ...（86 个更多子键） | | | | |

### mainline（3798B，object，6 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| explore | object | 2306 | 2 | game:null, outer:object |
| record | object | 1070 | 70 | easy_10-01:number, main_10-01:number, tough_10-01:number, easy_10-06:number, ... |
| additionalMission | object | 178 | 3 | tough_12-06:object, tough_12-11:object, tough_12-18:object |
| charVoiceRecord | object | 159 | 1 | mission_archive_main_14:object |
| cache | array | 2 | 0 | [] |
| version | number | 1 | 0 | 1 |

### avatar（3731B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| avatar_icon | object | 3715 | 70 | avatar_def_01:object, avatar_def_02:object, avatar_def_03:object, avatar_def_04:object, ... |

### campaignsV2（2674B，object，7 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| instances | object | 1793 | 29 | camp_01:object, camp_02:object, camp_03:object, camp_r_01:object, ... |
| sweepMaxKills | object | 412 | 26 | camp_r_10:number, camp_r_06:number, camp_03:number, camp_r_02:number, ... |
| open | object | 236 | 6 | permanent:array, rotate:string, rGroup:string, training:array, ... |
| missions | object | 105 | 4 | exterminateActivity_1:number, exterminateActivity_2:number, exterminateActivity_3:number, exterminateActivity_4:number |
| lastRefreshTs | number | 10 | 0 | 1737666647 |
| campaignCurrentFee | number | 4 | 0 | 1800 |
| campaignTotalFee | number | 4 | 0 | 1800 |

### carousel（2310B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| furnitureShop | object | 2292 | 2 | goods:object, groups:object |

### car（2157B，object，3 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| accessories | object | 1831 | 34 | durcar_gear_c_3_1:object, durcar_soft_4_1:object, durcar_gear_b_2_1:object, durcar_gear_c_2_1:object, ... |
| battleCar | object | 184 | 6 | ROOF:string, HEADSTOCK:string, TRUNK_01:string, CAR_OS_01:string, ... |
| exhibitionCar | object | 96 | 6 | ROOF:null, HEADSTOCK:null, TRUNK_01:null, CAR_OS_01:null, ... |

### activity（1393B，object，52 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| PRAY_ONLY | object | 223 | 1 | act10pray:object |
| TYPE_ACT9D0 | object | 138 | 1 | act40side:object |
| BLESS_ONLY | object | 72 | 1 | act2blessing:object |
| LOGIN_ONLY | object | 27 | 1 | act23login:object |
| APRIL_FOOL | object | 27 | 1 | act5fun:object |
| CHECKIN_ONLY | object | 2 | 0 |  |
| AVG_ONLY | object | 2 | 0 |  |
| TYPE_ACT4D0 | object | 2 | 0 |  |
| COLLECTION | object | 2 | 0 |  |
| TYPE_ACT5D1 | object | 2 | 0 |  |
| TYPE_ACT5D0 | object | 2 | 0 |  |
| TYPE_ACT3D0 | object | 2 | 0 |  |
| DEFAULT | object | 2 | 0 |  |
| MISSION_ONLY | object | 2 | 0 |  |
| MINISTORY | object | 2 | 0 |  |
| ROGUELIKE | object | 2 | 0 |  |
| MULTIPLAY | object | 2 | 0 |  |
| TYPE_ACT17D7 | object | 2 | 0 |  |
| GRID_GACHA | object | 2 | 0 |  |
| INTERLOCK | object | 2 | 0 |  |
| TYPE_ACT12SIDE | object | 2 | 0 |  |
| GRID_GACHA_V2 | object | 2 | 0 |  |
| TYPE_ACT13SIDE | object | 2 | 0 |  |
| TYPE_ACT17SIDE | object | 2 | 0 |  |
| ...（28 个更多子键） | | | | |

### charm（1213B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| charms | object | 1084 | 48 | level_cost_1:number, charm_coin_1:number, charm_coin_2:number, melee_drowning_atk_1:number, ... |
| squad | array | 109 | 5 | [5 items] |

### aprilFool（1051B，object，3 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| act4fun | object | 809 | 6 | stages:object, liveEndings:object, cameraLv:number, fans:number, ... |
| act3fun | object | 140 | 1 | stages:object |
| act5fun | object | 68 | 2 | stageState:object, highScore:number |

### background（915B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| bgs | object | 883 | 22 | bg_rhodes_day:object, bg_rhodes_night:object, bg_main_victoria_1:object, bg_siesta_1:object, ... |
| selected | string | 12 | 0 | "bg_rogue_2" |

### social（694B，object，5 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| medalBoard | object | 334 | 4 | type:string, custom:null, template:string, templateMedalList:array |
| assistCharList | array | 212 | 3 | [3 items] |
| yesterdayReward | object | 64 | 4 | canReceive:number, assistAmount:number, comfortAmount:number, first:number |
| yCrisisSs | string | 2 | 0 | "" |
| yCrisisV2Ss | string | 2 | 0 | "" |

### charRotation（612B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| preset | object | 587 | 2 | 1:object, 3:object |
| current | string | 3 | 0 | "1" |

### recruit（609B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| normal | object | 598 | 1 | slots:object |

### nameCardStyle（435B，object，3 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| skin | object | 329 | 2 | selected:string, state:object |
| misc | object | 41 | 2 | showDetail:boolean, showBirthday:boolean |
| componentOrder | array | 30 | 2 | [2 items] |

### homeTheme（420B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| themes | object | 385 | 9 | tm_rhodes_day:object, tm_rhodes_night:object, tm_rogue_3:object, tm_mainline_1:object, ... |
| selected | string | 12 | 0 | "tm_rogue_4" |

### trainingGround（383B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| stages | object | 372 | 7 | ch_1:object, ch_2:object, ch_3:object, ch_4:object, ... |

### npcAudio（285B，object，5 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| char_511_asnipe | object | 38 | 1 | npcShowAudioInfoFlag:string |
| char_510_amedic | object | 38 | 1 | npcShowAudioInfoFlag:string |
| char_508_aguard | object | 38 | 1 | npcShowAudioInfoFlag:string |
| char_509_acast | object | 38 | 1 | npcShowAudioInfoFlag:string |
| char_513_apionr | object | 38 | 1 | npcShowAudioInfoFlag:string |

### checkIn（225B，object，5 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| newbiePackage | object | 73 | 5 | open:boolean, groupId:string, finish:number, stopSale:number, ... |
| checkInHistory | array | 49 | 24 | [24 items] |
| checkInGroupId | string | 10 | 0 | "signin77" |
| checkInRewardIndex | number | 2 | 0 | 23 |
| canCheckIn | number | 1 | 0 | 0 |

### openServer（218B，object，3 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| checkIn | object | 61 | 2 | isAvailable:boolean, history:array |
| chainLogin | object | 60 | 3 | isAvailable:boolean, nowIndex:number, history:array |
| fullOpen | object | 59 | 4 | isAvailable:boolean, startTs:number, today:boolean, remain:number |

### collectionReward（198B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| team | object | 189 | 13 | reward9_1:number, reward12_1:number, reward1_1:number, reward3_1:number, ... |

### templateTrap（141B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| domains | object | 129 | 1 | act32side:object |

### pushFlags（87B，object，5 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| status | number | 10 | 0 | 1786508384 |
| hasGifts | number | 1 | 0 | 0 |
| hasFriendRequest | number | 1 | 0 | 0 |
| hasClues | number | 1 | 0 | 0 |
| hasFreeLevelGP | number | 1 | 0 | 0 |

### limitedBuff（86B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| inventory | object | 56 | 1 | Logistics_Special_Permit:object |
| dailyUsage | object | 2 | 0 |  |

### sandboxPerm（46B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| template | object | 17 | 1 | SANDBOX_V2:object |
| isClose | boolean | 5 | 0 | false |

### ticket（45B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| et_ObsidianPass_rep_1 | object | 19 | 2 | ts:number, count:number |

### checkMeta（33B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| ts | number | 10 | 0 | 1618408737 |
| version | number | 5 | 0 | 40830 |

### roguelike（30B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| current | null | 4 | 0 | null |
| stable | null | 4 | 0 | null |

### backflow（29B，object，2 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| open | boolean | 5 | 0 | false |
| current | null | 4 | 0 | null |

### event（23B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| building | number | 10 | 0 | 1738221855 |

### setting（23B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| perf | object | 14 | 1 | lowPower:number |

### share（20B，object，1 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |
| shareMissions | object | 2 | 0 |  |

### equipment（2B，object，0 个一级子项）

| 子键 | 类型 | 字节 | 元素数 | 样例 |
| --- | --- | ---: | ---: | --- |

## 说明与未验证

- 字节数为 JSON.stringify 后的 UTF-8 字节，与线上线格式（含 delta 投影）不完全相同。
- 深度为采样上限 8 层的近似值；样例只取前若干子键。
- 该存档是 DoctorateTs 生成/维护的实例，可能与官方原始存档存在字段差异（未知字段策略见 02 §7.3）。
- 若需要机器可读版本，可由同一脚本输出 JSON（当前只输出 Markdown）。