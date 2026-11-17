> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../../data/01-tables.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# 01 · 官方游戏表清单（63 JSON / 61 FBS / FBO）

> 调研对象（只读）：`D:\develop\DoctorateTs\data\excel`（63 表）、`reference\OpenArknightsFBS-main\FBS`（61 个 .fbs）、`scripts/vendor/fbs-schemas`（61 个 schema JSON）、`app/game/excel/excel.ts`、`types_excel_gen.ts`（15,948 行）、`scripts/official-excel.ts` / `excel-convert.ts` / `excel-server-adapt.ts`。
> 数据快照：convertedAt=2026-11-01、csSource=`com.hypergryph.arknights_2.7.91.cs`、converterVersion=4、`gamedata_const.dataVersion=79.0.0`；本地最新热更清单 `hot_update_list_26-10-29-15-35-15-96278206.json`。
> 证据等级：【读码】= 源码/管线代码；【统计】= 本轮对 JSON/schema/代码的只读量测；【文档】= 仓库文档；【推断】= 由结构推出未运行验证；【未验证】= 无环境复现。

---

## 一、结论先行

1. **63 张表就是管线白名单本身**：`scripts/official-excel.ts:81-98` 的 `TABLE_WHITELIST` 与 `data/excel/*.json` 一一对应（63 张，无多无少）；总大小 **98.6MB**。它不是"服务端需要的表"，而是"官方热更包里会被转换的 excel 表"。
2. **格式只有两类**：57 张 FBO（98.4MB）+ 6 张 AES-CBC JSON（276KB）；**没有任何 BSON 产物**——管线的 AES 分支解出非 JSON 时直接返回 null（`official-excel.ts:196-201,219-221`），BSON 表会被静默丢弃，因此不会出现在 63 张清单里。
3. **61 个 FBS = 57 张表 + 4 个非 excel 资产**：`bake_muzzle_data`、`buff_table`、`prts___levels`、`resource_manifest` 有 schema 但不在 63 表内（分别属于客户端战斗/关卡/资源清单资产）；新数据包若要发关卡或资源清单，需要单独纳入（§七）。
4. **服务端实际加载 52 张、其中仅 35 张有引用**：eager 27 个 excel 文件 + 4.8MB 的 `data/gacha_detail_table.json` ≈46.0MB；lazy 25 个文件 ≈51.4MB；11 张完全未加载（audio/building_local/cooperate/handbook/init_text/legion/level_script/main_text/tech_buff/tip/token），另有 17 张虽加载但服务端 0 处引用（列表见 §八-5）。
5. **体量高度集中**：最大 12 张占 78.9% 字节——stage 11.9MB、roguelike_topic 10.9MB、character 8.3MB、charword 8.1MB、skill 6.8MB、activity 6.4MB、enemy_database 6.4MB…… 其中 charword/handbook_info/enemy_handbook 主要是客户端展示数据，服务端可直接跳过。
6. **形态与主键高度规律**：12 张字典表的顶层键就是记录主键（character/skill/chapter/replicate/story/story_review/battle_equip/range/token/handbook_table/handbook_team/char_master），另有 6 张顶层是分区/枚举键的字典；其余多为"包装对象 + 具名 id 字典子根"（stage.stages、item.items、zone.zones、activity.basicInfo…）；顶层直接是数组的 0 张（数组都在包装对象内，如 charmList/medalList/tips）。这决定了 sidecar 索引基本只需一种 string→record 形式。
7. **关键引用链**（构建期可展开为偏移）：character→skill / uniequip（`charEquip`）→battle_equip；item→`stageDropList[].stageId`→stage；activity→`zoneToActivity`/mission→stage；roguelike_topic→stage/item/relic；sandbox_perm→itemData；zone→stage。逐条见 §四。
8. **对新 data-package 的结论**：不要沿用 JSON 物化（98.6MB parse 是旧管线成本）；直接 mmap 官方 FBO + 构建期 sidecar 索引；AES 6 张要么转成统一 FlatBuffer、要么保留原始字节 + 生成访问器。manifest 必须同时绑定 `resVersion`（热更）、`dataVersion`、`schema hash` 与 `clientVersion` 四个版本维度。

---

## 二、逐表清单（63）

字段说明：`KB`= 当前 JSON 字节；`格式`：FBO=FlatBuffers（有 vendor schema），AES=AES-CBC JSON（无 schema，meta.schemaMtime=null）；`加载`：E=eager（启动期并行读）、L=lazy（首次访问读 + listen 后预热 + 5 分钟空闲驱逐）、—=服务端不加载；`引用`= `app/**` 中 `excel.X`（含 `charData/getItem/makeItem/stageData` 等 helper）的静态出现次数【统计】。

| 表 | KB | 格式 | 加载 | 主键/形态 | 引用 | 主要消费方 |
| --- | ---: | --- | --- | --- | ---: | --- |
| activity_table | 6563 | FBO | L | activity(actId)/basicInfo(id)/zoneToActivity(zoneId)/missionData(id)（wrapper 37 根） | 101 | activities、inventory、quest |
| arkvent_table | 488 | FBO | E | arkventDataMap/odcDataMap(actId)（multi-root(2 根)） | 3 | arkodc |
| audio_data | 4932 | FBO | — | bgmBanks/soundFXBanks/musics 等数组（wrapper 10 根） | 0 | 客户端音频，服务端未消费 |
| battle_equip_table | 2643 | FBO | L | uniEquipId（dict 521） | 0 | 客户端战斗（未消费） |
| building_data | 3593 | FBO | L | rooms(roomId)/chars(charId)/buffs(buffId)（wrapper 88 根） | 18 | building、battle |
| building_local_data | 649 | FBO | — | 家具/房间 LOD 配置（furniId）（dict 3 根） | 0 | 客户端渲染，未消费 |
| campaign_table | 195 | FBO | E | campaigns(groupId)/campaignGroups/zones（wrapper 10 根） | 4 | campaignV2 |
| chapter_table | 1 | FBO | L | chapterId（dict 4） | 0 | 客户端章节（未消费） |
| char_master_table | 4 | FBO | L | master_<charId>（dict 3） | 0 | 未消费 |
| char_meta_table | 39 | FBO | E | spCharGroups(charId)/spCharMissions（wrapper 5 根） | 1 | character |
| char_patch_table | 24 | FBO | E | patchChars/patchDetailInfoList(charId)（dict 4 根） | 1 | character |
| character_table | 8475 | FBO | E | charId（char_/token_/trap_）（dict 1403） | 93 | character、char-skills、autochess、activities |
| charm_table | 70 | FBO | E | charmList[].id（wrapper(数组 48)） | 3 | charm、activities |
| charword_table | 8259 | FBO | L | charWords(charWordId)（wrapper(18,617 条)） | 1 | activities(unlockActivity) |
| checkin_table | 83 | FBO | E | groups(groupId)（wrapper(数组 48)） | 6 | checkin、admin |
| climb_tower_table | 410 | FBO | E | towers/levels(id)（wrapper 10 根） | 16 | tower |
| clue_data | 5 | FBO | L | clues[].clueId（wrapper(数组 49)） | 1 | building(线索) |
| cooperate_battle_table | 4 | FBO | — | 按玩法名多根（wrapper 10 根） | 0 | 未消费 |
| crisis_table | 4 | FBO | L | seasonInfo[].seasonId（wrapper 10 根） | 0 | 客户端（未消费） |
| crisis_v2_table | 254 | FBO | E | seasonInfoDataMap(seasonId)（dict 5 根） | 2 | crisis |
| display_meta_table | 334 | FBO | E | 各子表按 id/groupId（wrapper 10 根） | 8 | home、mail、social |
| enemy_database | 6520 | FBO | L | enemyId（值=按等级序号的对象）（wrapper(2,216)） | 0 | 客户端/未消费 |
| enemy_handbook_table | 1349 | FBO | L | enemyData(enemyId)/levelInfoList（wrapper 3 根） | 0 | 客户端（未消费） |
| ep_breakbuff_table | 0 | FBO | L | 元素枚举(SANITY/WATER/…)（dict 5） | 0 | 未消费 |
| extra_battlelog_table | 45 | FBO | L | 日志类型枚举（dict 4） | 0 | 未消费 |
| favor_table | 14 | FBO | E | favorFrames[].level（wrapper(数组 201)） | 7 | inventory、character、medal |
| gacha_table | 370 | FBO | E | gachaPoolClient(gachaPoolId)/gachaTags(tagId)（wrapper 19 根） | 34 | gacha、character、shop |
| gamedata_const | 44 | FBO | E | 单例常量（127 顶层键）（wrapper 标量/映射） | 21 | inventory、battle、gacha、building |
| handbook_info_table | 4730 | FBO | L | handbookDict(charId)/handbookStageData（wrapper 6 根） | 4 | battle、character、user |
| handbook_table | 9 | AES | — | charId（仅 1 条）（dict 1（AES）） | 0 | 未消费 |
| handbook_team_table | 7 | FBO | L | 势力/队伍 id（dict 47） | 0 | 未消费 |
| hotupdate_meta_table | 14 | FBO | L | picList[].picId（wrapper 2 根） | 0 | 未消费 |
| init_text | 41 | FBO | — | strings[key]（981 条 UI 文本）（wrapper(字符串表)） | 0 | 客户端 UI |
| item_table | 1370 | FBO | E | items(itemId)+12 个分类根（multi-root 13 根） | 96 | inventory、item 管道、building、shop、activities |
| legion_mode_buff_table | 20 | FBO | — | 职业枚举（dict 8） | 0 | 未消费 |
| level_script_table | 0 | FBO | — | 关卡/角色/敌人/玩法字典（wrapper 5 根） | 0 | 客户端关卡脚本 |
| main_text | 577 | FBO | — | strings[key]（11,917 条文案）（wrapper(字符串表)） | 0 | 客户端 UI |
| medal_table | 1134 | FBO | E | medalList[].medalId（wrapper(数组 1,679)） | 15 | medal、activities |
| meta_ui_table | 4 | FBO | L | 各数组按 id（wrapper 6 根） | 0 | 未消费 |
| mission_table | 665 | FBO | E | missions(id)/missionGroups(id)（wrapper 11 根） | 24 | mission、user、activities |
| open_server_table | 113 | FBO | E | schedule/dataMap/playerReturn（wrapper 7 根） | 7 | user、checkin、activities |
| player_avatar_table | 6 | AES | L | avatarList[].avatarId（wrapper(数组 20，AES)） | 0 | 未消费 |
| range_table | 18 | AES | L | rangeId（如 3-6）（dict 74（AES）） | 0 | 未消费 |
| replicate_table | 78 | FBO | L | actId（act44sre…）（dict 43） | 0 | 未消费 |
| retro_table | 3622 | FBO | L | retroActList(retroId)/stageList(stageId)（wrapper 9 根） | 4 | retro |
| roguelike_table | 233 | AES | L | 多根（旧版肉鸽客户端表）（dict 9 根（AES）） | 0 | 未消费 |
| roguelike_topic_table | 11128 | FBO | E | topics(rogue_N)/details/modules/customizeData(theme)（multi-root 5 根） | 203 | roguelike（202 处） |
| sandbox_perm_table | 2705 | FBO | L | basicInfo(sandbox_1/2)/itemData(itemId)（multi-root 3 根） | 19 | sandbox |
| sandbox_table | 410 | FBO | E | sandboxActTables(actId)/itemDatas(itemId)（multi-root 2 根） | 4 | sandbox（活动沙盒） |
| shop_client_table | 1285 | FBO | E | shopGPDataDict/shopUnlockDict(goodId)（wrapper 14 根） | 1 | shop |
| skill_table | 7003 | FBO | L | skillId（dict 1,846） | 0 | 被 character.skills 引用（服务端 0 直读） |
| skin_table | 2612 | FBO | L | charSkins(skinId)（wrapper 7 根） | 11 | character、shop |
| special_operator_table | 107 | FBO | E | operatorBasicData/DetailData/modeData（wrapper 6 根） | 5 | mission、user |
| stage_table | 12170 | FBO | E | stages(stageId)/zoneToActivity 关联（wrapper 31 根） | 42 | stage-unlock、battle、activities |
| story_review_meta_table | 351 | FBO | E | miniActTrialData/actArchiveData（dict 4 根） | 5 | storyreview、activities |
| story_review_table | 1246 | FBO | E | actId（1stact/act3d0…）（dict 491） | 5 | storyreview、medal |
| story_table | 1106 | FBO | E | story key（obt/guide/...）（dict 2,482） | 2 | story、user |
| tech_buff_table | 4 | AES | — | runes[].id（wrapper(数组 10，AES)） | 0 | 未消费 |
| tip_table | 16 | FBO | — | tips[].tip（wrapper(数组 95)） | 0 | 未消费 |
| token_table | 9 | FBO | — | trapId（仅 4 条）（dict 4） | 0 | 未消费 |
| uniequip_data | 7 | AES | E | equipDict/missionList/charEquip（dict 4 根（AES）） | 0 | 未消费（旧版） |
| uniequip_table | 2574 | FBO | L | equipDict(uniEquipId)/missionList(id)/charEquip(charId)（wrapper 7 根） | 15 | character、equipmentMission、char-skills |
| zone_table | 267 | FBO | E | zones(zoneID)（wrapper 8 根） | 1 | quest |

外部表（不在 63 内但同属运行期数据）：`data/gacha_detail_table.json`（4.8MB，eager，9 处引用，`admin official gacha-sync` 维护）；`data/arkhub/arkdex.json`（lazy，9 处）；`data/shop/*.json` 11 文件（`ShopData` 37 处）；`data/crisisV2/*.json` 19 个、`data/rlv2.json`、`data/building.json`、`data/depot/*`、`data/tower/*`、`data/announce/*`、`data/mapviz/*`——**这些不是官方 excel 表**，见 §八-7。

---

## 三、格式分类与解析路径

### 3.1 三类编码（以官方 TextAsset 为准）

| 类别 | 识别/解码 | 本仓产物 | 证据 |
| --- | --- | --- | --- |
| **FlatBuffers（FBO）** | AB 内 TextAsset = `[128B 头（首字节 0x80）][FlatBuffer]`；探针读 `script[128:132]` 的 uoffset，落在合理区间即按 FBO 解码 | 57 张表（98.4MB）；每表一个 vendor schema | 【读码】`official-excel.ts:204-218`；【文档】`docs/research/08-obs-tooling.md` §2.2 |
| **AES-CBC JSON** | 同一 128B 头之后是 `[16B IV⊕mask][AES-128-CBC(PKCS7) 密文]`；key=mask 前 16B；解密后 JSON.parse | 6 张：`handbook_table`、`player_avatar_table`、`range_table`、`roguelike_table`、`tech_buff_table`、`uniequip_data`（合计 276KB） | 【读码】`official-excel.ts:184-202`；【统计】6 张 meta `schemaMtime=null` |
| **BSON/其他** | AES 解密成功但 JSON.parse 失败 → 返回 `{bson}`；调用方 `decodeBundle` 只取 json，**BSON 表被丢弃** | 63 表中 0 张（如官方新增 BSON 表，当前管线会静默缺表） | 【读码】`official-excel.ts:196-201,219-221` |

### 3.2 FBS 语料与覆盖

- 社区 schema 来源：`OpenArknightsFBS`（文件头标注 auto-generated），本仓 `reference\OpenArknightsFBS-main\FBS` 61 个、`scripts/vendor/fbs-schemas` 61 个 JSON（两者集合相同）【统计】。
- 覆盖：63 表中 57 张有同名 schema；4 个 schema 无对应 excel 表：`bake_muzzle_data`、`buff_table`、`prts___levels`、`resource_manifest`【统计】。
- 生成类型：`types_excel_gen.ts` 15,948 行、2,000 个 export，来自 `com.hypergryph.arknights_2.7.91.cs` 反编译类闭包 + `excel-server-adapt.ts` 适配；`EXCEL_TABLE_ROOTS` 把 49 张表映射到 CS 根类（`CharacterData`/`StageTable`/`InventoryData`…），其余 14 张无根类映射（3 张 AES：handbook_table/tech_buff_table/uniequip_data，加 11 张客户端侧/字符串/多根表）【读码】【统计】。
- 枚举归一：FBO 数值 → TS 字符串枚举；`excel-convert.ts` 有全量枚举兜底 + `PATH_ENUM_OVERRIDES` 的路径级覆盖（如 `stageType` 0=MAIN、肉鸽 `modeId`、`scrapItemToType`）【读码】`excel-convert.ts:27-70`。

---

## 四、关键表结构（服务端实际要用到的）

**character_table**（8.3MB，FBO，dict 1,403）：键=`charId`（char_ 467 / token_ 74 / trap_ 862 三类混放）。记录 36 字段：`rarity`、`profession`、`subProfessionId`、`nationId/groupId/teamId`、`phases[]`（`attributesKeyFrames`、`evolveCost`）、`skills[]`（`skillId`、`specializeLevelUpData`、`initialUnlockCond`）、`talents[].candidates[].blackboard`、`potentialRanks`、`favorKeyFrames`、`allSkillLvlup`、`isNotObtainable/isSpChar`。引用：skill_table、item（潜能/精英化材料）。索引：charId；profession/rarity 分组；token/trap 与干员分命名空间。【统计】

**item_table**（1.3MB，FBO，multi-root 13 根）：`items`(1,593, key=itemId)、`expItems`(4)、`potentialItems`(5)、`apSupplies`(58)、`charVoucherItems`(45)、`uniqueInfo`(2,365)、`itemTimeLimit`(24)、`uniCollectionInfo`(55)、`itemPackInfos`(31)、`fullPotentialCharacters`(38)等。items 记录 21 字段：`itemType/classifyType/rarity`、`stageDropList[]{stageId,occPer,sortId,expectPerAp}`（161 件物品共 3,276 条引用）、`buildingProductList[]{roomType,formulaId}`、`voucherRelateList`、`shopRelateInfoList`。索引：itemId；itemType 分组；stageId→物品（掉落反查）；formula/roomType。【统计】

**stage_table**（11.9MB，FBO，wrapper 31 根）：`stages`(3,658, key=stageId)、`stageValidInfo`(2,701)、`tileInfo`(92)、`mapThemes`(52)、`timelyStageDropInfo`(34)、`forceOpenTable`(27) 等。stage 记录 40 字段：`stageType/difficulty/code/levelId/zoneId/apCost/practiceTicketCost` 等；distinct `zoneId` 267 个。引用：zone_table、uniequip/mission 的 jumpStageId、charm dropStages。索引：stageId、zoneId→stages、code、levelId。【统计】

**skill_table**（6.8MB，FBO，dict 1,846）：键=`skillId`；记录 `{skillId, iconId, hidden, levels[7]}`，levels 记录含 `name/rangeId/description/skillType/durationType/spData/prefabId/duration/blackboard`。被 character.skills 引用；服务端 0 处直读（技能升级规则用 character/allSkillLvlup 与 skill 等级表）。索引：skillId；rangeId 反查可选。【统计】

**building_data**（3.5MB，FBO，wrapper 88 根）：`rooms`(13, roomId)、`chars`(438, charId)、`buffs`(778, buffId)、`workshopFormulas`(68)、`manufactFormulas`(14)、`roomUnlockConds`(37)、`prefabs/layouts`、`musicData` 等。buff 记录：`buffId/buffCategory/roomType/efficiency/targetGroupSortId/targets`；chars 记录：`charId/maxManpower/buffChar[].buffData`。索引：buffId、charId、roomType 分组（基建产能计算按房间类型取 buff）。【统计】

**gacha_table**（370KB，FBO，wrapper 19 根）：`gachaPoolClient`(457 数组, key=gachaPoolId，字段含 `openTime/endTime/gachaRuleType/limitParam/guarantee*`)、`newbeeGachaPoolClient`(3)、`gachaTags`(31)、`recruitPool.recruitTimeTable`(54)/`recruitConstants`、`recruitRarityTable`(54)、`carousel`(361)、`freeGacha/limitTenGachaItem/...`（时间窗数组）。索引：poolId、openTime 时间窗、tagId。【统计】

**activity_table**（6.4MB，FBO，wrapper 37 根）：`activity`(50, actId)、`basicInfo`(327, id)、`zoneToActivity`(315, zoneId→actId)、`missionData`(3,701, id)、`missionGroup`(130)、`dynActs`(41)、`actThemes`(167)、`activityItems`(165)、`autoChessData`(34)、`siracusaData`(16) 等。`basicInfo` 含 `startTime/endTime/hasStage/templateShopId/medalGroupId/needFixedSync`；`missionData` 与 mission_table.missions 同形（type/template/templateType/param/unlockCondition/rewards/missionGroup）。索引：actId、zoneId→actId（开战归属）、时间窗、missionId（**必须与 mission_table 命名空间区分**）。【统计】

**roguelike_topic_table**（10.9MB，FBO，multi-root 5 根）：`topics`(6：rogue_1..rogue_6)、`constant`(11)、`details`(6)、`modules`(6)、`customizeData`(6，原始键 rl01..rl06，加载期 normalize 成 rogue_N)。rogue_6.details 有 54 个子表：`stages`(184)/`zones`(27)/`relics`(395)/`items`(706)/`choices`(420)/`choiceScenes`(357)/`recruitGrps`(14)/`endings`(4)/`bandRef`(27)/`gameConst`(93)；`modules.rogue_6` 16 个子模块（dice/totemBuff/vision/fragment/weather/gridZone…）。索引：theme→子表偏移、各子表 id。【统计】

**sandbox_perm_table**（2.6MB，FBO，multi-root 3 根）：`basicInfo`(sandbox_1/sandbox_2)、`detail`(sandboxV2TemplateData→sandbox_1 / sandboxV3TemplateData→sandbox_2)、`itemData`(632, itemId)。itemData 记录 `itemType/itemRarity/sortId/obtainApproach`。索引：itemId；sandbox 版本→模板。【统计】

**enemy_database**（6.4MB，FBO）：`enemies`(2,216, key=enemyId) → 值是按等级序号的对象（`{0:{level,enemyData},...}`，**不是数组**）；enemyData 内为完整敌人定义（本轮未逐字段展开）。服务端当前 0 引用（客户端展示/离线用）。【统计】

**battle_equip_table**（2.6MB，FBO，dict 521）：键=`uniEquipId`；值 `{phases[3]{equipLevel, parts[], attributeBlackboard, tokenAttributeBlackboard}}`。模组 ID 与 `uniequip_table.equipDict`(924) 同命名空间；521 < 924，推断只有带战斗表现的模组才有此表记录。服务端 0 引用。【统计】【推断】

**uniequip_table**（2.6MB，FBO，wrapper 7 根）：`equipDict`(924, uniEquipId；含 `charId/unlockEvolvePhase/showEvolvePhase/missionList/itemCost/type`)、`missionList`(978, uniEquipMissionId)、`subProfDict`(77)、`subProfToProfDict`(73)、`charEquip`(403, charId→[uniEquipId])、`equipTypeInfos`(6)、`equipTrackDict`(65)。索引：uniEquipId、charId→模组列表、missionId。【统计】

**mission_table**（665KB，FBO，wrapper 11 根）：`missions`(1,208, id)、`missionGroups`(209, id + `missionIds[]` + `startTs/endTs`)、`periodicalRewards`(266)、`weeklyRewards`(25)、`soCharMissionGroupInfo`(2)、`dailyMissionPeriodInfo`(12)、`crossAppShareMissions`(9)。missions 记录 19 字段（同 activity.missionData）。索引：missionId；groupId→missions；template 分派。【统计】

**shop_client_table**（1.3MB，FBO，wrapper 14 根）：`recommendList`(1,195, tagId)、`carousels`(723)、`chooseShopRelations`(9)、`chooseOptionToGoodDict`(27)、`shopUnlockDict`(880, goodId)、`shopGPDataDict`(880, goodId，同键集)、`tabDisplayData`(183)、`limitedShopSchedule`(27, gachaPoolId/startTime/endTime)、`shopMonthlySubGoodId`。索引：goodId、tagId、时间窗；GP 商品与 item_table 无直接映射（旧实现另用 `data/shop/*.json`）。【统计】

其余关键表（简）：`gamedata_const`（127 顶层常量/映射，`dataVersion=79.0.0`，`initCharIdList`/等级/AP 曲线）；`zone_table`（492 个 zone，`zoneID`+`bindMainlineZoneId`）；`skin_table`（2,442 skin，`charId`→skin）；`charword_table`（18,617 条语音，服务端仅 unlockActivity 用 1 处）；`handbook_info_table`（448 条档案，4 处）；`medal_table`（1,679 枚，15 处）；`story_review_table`(491)/`display_meta_table`(8 处)/`open_server_table`(7 处)/`retro_table`/`crisis_v2_table` 按模块消费。完整的"加载/引用"见 §二。【统计】

---

## 五、索引需求（构建期 sidecar 候选）

设计前提（`docs/design.md` §7.2）：跨表引用在构建期展开成偏移数组，运行期 O(1)/O(log n)，不做对象物化。按服务端读取模式列出**必须**的索引；其余可运行时线性扫描（表小或冷路径）。

| # | 索引 | 键→值 | 规模 | 用途 | 必有 |
| --- | --- | --- | --- | --- | --- |
| 1 | 全表主键 | string → record offset | 12 张顶层主键字典表 + 包装表主根（估算 2–3 万个键） | 一切 `getById`（char/item/stage/skill/skin/uniequip/zone/…） | 是 |
| 2 | stage:zoneId | string(zone) → [stage] | 3,658→267 桶 | 关卡列表/章节解锁/活动关卡校验 | 是 |
| 3 | stage:code / levelId | string → stage | 3,658 | 客户端只给 code/levelId 时反查 stageId | 是 |
| 4 | char:class/rarity | enum/number → [charId] | 467 干员 | 干员列表/招募/图鉴过滤 | 可选 |
| 5 | char→skill | charId → [skill offset] | 467 × ≤3 | 战斗/升级/专精（消除运行期 join） | 是 |
| 6 | char→uniequip | charId → [equip offset] | 403 条 | 模组界面/属性计算 | 是 |
| 7 | equip→battleEquip | uniEquipId → record | 521 | 带模组战斗属性 | 是 |
| 8 | item→stageDrop | itemId → [stage] | 161×3,276 | 掉落预览/理智规划（若实现） | 可选 |
| 9 | zone→activity | zoneId → actId | 315 | 开战归属、活动期关卡校验 | 是 |
| 10 | activity 时间窗 | [start,end] → actId | 50+327 | 当前活动列表/开关 | 是 |
| 11 | mission 命名空间 | missionId → record | 1,208 + 3,701 | 任务领取/解锁链；需两张表分开或加命名空间前缀 | 是 |
| 12 | gacha 时间窗 | [openTime,endTime] → pool | 457 | 卡池列表/当前池 | 是 |
| 13 | roguelike theme→子表 | theme → {stages/zones/relics/items/...} 偏移表 | 6 主题（rogue_6 最多 54 子表） | 肉鸽全流程按主题访问 | 是 |
| 14 | sandbox 版本→模板 | sandbox_1/2 → template | 2 | 沙盒初始化 | 是 |
| 15 | building:roomType→buff | roomType → [buff] | 778 | 基建产能计算（每请求可能查） | 是 |
| 16 | shop:goodId | goodId → record | 880+880 | 商店购买/解锁 | 是 |

索引体积估算：约 2–3 万条 × 16B ≈ 0.3–0.5MB（string hash 8B + key 4B + record offset 4B），远小于数据本体；可全部常驻 L2。**string 键一律在构建期排序/哈希，运行期不分配字符串**（表的 key arena 直接指向 mmap 数据）。

---

## 六、版本、来源与 meta.json

- **官方来源链**【读码】：`https://ak-conf.hypergryph.com/config/prod/official/Windows/version` → `resVersion` → `https://ak.hycdn.cn/assetbundle/official/Windows/assets/<resVersion>/hot_update_list.json` → 各 `.dat`（ZIP）→ AB → TextAsset（`official-excel.ts:23-24,125-145`）。
- **本地快照**：`reference/hotupdate/hot_update_list_<resVersion>.json`（7 个历史快照，最新 26-10-29）；解码缓存 `reference/hotupdate/excel_json(_src)/` 用"解码产物存在 + 源 bundle 映射一致"判跳过（`lib/excel-decode-cache.ts`）。
- **.meta.json**：每表旁挂 `{sourceMtime, schemaMtime, csSource, convertedAt, converterVersion}`（例：`activity_table.json.meta.json`）；`schemaMtime=null` 即 AES 表；`isUpToDate` 用内容级判据，未变更的表跳过转换（`official-excel.ts:545-554`）。
- **当前版本事实**：`csSource=com.hypergryph.arknights_2.7.91.cs`、converterVersion=4、`convertedAt=2026-11-01T03:08:47Z`、`gamedata_const.dataVersion=79.0.0`、最新 HUL `26-10-29-15-35-15`【统计】。`data/excel/data_version.txt` 记录 `VersionControl:79.0.0`（内容 `Stream://torappu-data/v079/rel79.0`、Change 0、2026/11/01），供启动一致性校验；`gamedata_const.dataVersion` 是同源真值。
- **随活动/时间切换的表**（字段实测）：activity_table.basicInfo(`startTime/endTime`)、gacha_table.gachaPoolClient(`openTime/endTime`)、checkin_table.groups(`signStartTime/signEndTime`)、crisis_table.seasonInfo(`startTs/endTs`)、retro_table.retroActList(`startTime/trailStartTime`)、shop_client_table.limitedShopSchedule(`startTime/endTime`)、open_server_table.schedule(`startTs/endTs`)、roguelike_topic_table.topics(`startTime/disappearTimeOnMainScreen`)、mission_table.missionGroups(`startTs/endTs`)。**官方没有"按活动分表"**——活动是同一张表里的时间窗数据；切活动 = 换整个 resVersion 数据包，因此内容包必须按 `content_hash` 不可变、旧包保留（设计 §7.3）。

---

## 七、对新 data-package 工具的输入/输出契约

### 7.1 输入

- 官方热更清单（`hot_update_list.json` + `resVersion`）；可直接从 CDN 下载，也可指向本地快照做离线构建。
- 61 个 schema JSON（`scripts/vendor/fbs-schemas`）与其来源 FBS（`reference/OpenArknightsFBS-main/FBS`）；构建前必须校验 schema 集 hash，schema 漂移时 fail-fast。
- 63 张表的白名单（`official-excel.ts:81-98` 语义）+ 每表期望的记录数下限（用于识别"下载到旧 resVersion"）。
- 可选的官方 JSON 转换语料（`data/excel/*.json`）：仅用于差分/回放验证，不是运行期输入。

### 7.2 输出

```text
pkg/<contentHash>/
  manifest.json          # 版本、哈希、表清单、格式、索引入口
  tables/<name>.fbo      # 57 张：原始 FlatBuffer（mmap 零拷贝；保留 128B 头，payloadOffset 指明根偏移）
  tables/<name>.aesbin   # 6 张：原始 AES 载荷（构建期解一次转 FlatBuffer，或运行期解一次并缓存）
  index/<name>.<key>.idx # sidecar：排序键 → record offset
  aux/…                  # 非官方表：gacha_detail_table、arkdex、shop/crisisV2/rlv2 等（可选）
  manifest.sha256        # 整包校验
```

### 7.3 manifest 字段（建议）

```json
{
  "formatVersion": 1,
  "contentHash": "sha256:…",
  "clientVersion": "2.7.91", "majorVersion": "…", "resVersion": "26-10-29-15-35-15",
  "dataVersion": "79.0.0", "schemaSetHash": "sha256:…", "converterVersion": 4,
  "builtAt": "2026-11-03T…Z", "source": {"kind":"official-cdn|offline-snapshot","hul":"…","bundleHashes":{…}},
  "tables": [{"name":"stage_table","format":"fbo|aes-json","bytes":12462242,"sha256":"…",
             "recordCount":3658,"primaryKey":"stageId","rootClass":"StageTable",
             "payloadOffset":128,"index":{"key":"stageId","file":"index/stage_table.stageId.idx","entries":3658},
             "flags":{"signed":false,"encrypted":false}}],
  "aux": [{"name":"gacha_detail_table","format":"json","sha256":"…"}],
  "limits": {"maxTableBytes":…, "maxTotalBytes":…}
}
```

### 7.4 index.bin 格式（建议）

- 头：`magic "DNXIDX1\0"`(8B) + `version u16` + `flags u16` + `tableCount u16` + `reserved u16` + `arenaSize u64` + `headerCrc32 u32`。
- 表目录（tableCount 项）：`tableId u16, keyKind u8(0=string/1=u32/2=u64), flags u8, entryCount u32, entriesOffset u64, arenaOffset u64`。
- 条目：string 键 = `hash u64 + keyOffset u32 + recOffset u32`（16B，按 hash 排序，冲突区间再 memcmp arena）；u32 键 = `key u32 + recOffset u32`（8B，升序二分）。`recOffset` 相对 `payloadOffset`（manifest 字段：FBO 保留 128B 头时为 128，剥离后为 0），运行期 `payload.as_ptr().add(recOffset)`。
- 运行期：mmap 包 → 校验 manifest.sha256（可配置 full/page） → 读 index 头 → 二分/哈希查找；**无 JSON 解析、无对象物化**。

### 7.5 失败模式（全部 fail-fast、不产出半个包）

| 失败 | 处理 |
| --- | --- |
| 热更清单缺失/过期、bundle 404、ZIP/AB 损坏 | 中止；不覆盖 current |
| FBO 表缺 schema 或 schema hash 变化 | 中止（提示跑 schema:check，不静默用旧 schema） |
| AES 解密失败 / 解出非 JSON（BSON） | 中止并报告表名（当前设计不支持 BSON） |
| 记录数低于预期下限（如 char<400、stage<3,000、item<1,000） | 中止（多半是旧 resVersion 或部分解码） |
| 主键重复/空键/键超长 | 中止（索引无法构建） |
| 表清单与白名单不一致（多出/缺失） | 中止（官方增删表必须显式更新 schema 集） |
| `dataVersion`/`resVersion` 与目标客户端不匹配 | 拒绝出包（版本绑定，设计 §7.4） |
| 构建后 manifest 哈希校验失败 | 丢弃临时目录；`pkg/<hash>` 与 current 指针原子切换 |

---

## 八、未验证与风险

1. **FBS 版本未验证对齐**：61 个 schema 来自社区 `OpenArknightsFBS`（文件头 auto-generated；仓库 README 自称从 CN 2.0.01 起、标注版本停在 2.0.40，但目录已含 61 个表 schema，版本标注明显陈旧）；本仓数据由 2.7.91 CS 反编译类型 + 2026-11-01 热更数据转换而来。每个 schema 对应的客户端版本未在本轮验证。上线前需跑 `schema:check`（CS 签名对 schema）与 `schema:audit`（报文 vtable），并对 57 张 FBO 表做全表 no-op 解码回归（OBS 的 `test_known_table.py` 等价物）。
2. **6 张 AES 表没有 FBS**：`handbook_table`/`player_avatar_table`/`range_table`/`roguelike_table`/`tech_buff_table`/`uniequip_data`。新设计要么为它们定义统一 FlatBuffer schema（转换后与 FBO 同构），要么保留原始字节 + 专用 accessor；AES key/IV 来自逆向常量，产品化时不得随包分发（合规风险，见 `docs/research/08-obs-tooling.md` §四-2）。
3. **BSON 静默缺口**：管线对 BSON 表返回 null（`official-excel.ts:200`），当前 63 表无 BSON；若新 resVersion 引入 BSON 表，当前清单不会报错、只会缺表——新工具必须把"白名单里应有但产物缺失"列为失败。
4. **14 张表无 CS 根类映射**（`EXCEL_TABLE_ROOTS` 49/63）：这 14 张（含 3 张 AES：handbook_table/tech_buff_table/uniequip_data，以及 audio_data/building_local_data/clue_data/cooperate_battle_table/init_text/legion_mode_buff_table/level_script_table/main_text/sandbox_table/tip_table/token_table 等客户端侧/多根表）没有完整生成类型；如果契约生成器假设"每张表都有强类型"，会在这 14 张上失败。**服务端只需要其中少数几张**（如 uniequip_data 旧版已 0 引用），可先显式声明"不建模"。
5. **服务端实际不消费 17 张已加载表**（battle_equip_table/chapter_table/char_master_table/crisis_table/enemy_database/enemy_handbook_table/ep_breakbuff_table/extra_battlelog_table/handbook_team_table/hotupdate_meta_table/meta_ui_table/player_avatar_table/range_table/replicate_table/roguelike_table/skill_table/uniequip_data 等）：这些表当前是"管线顺手转换"，新数据包不必全部纳入；但 `skill_table` 虽 0 直读却是 char.skills 的引用目标，如果实现技能数值查询就必需——**不要按"旧实现引用数 0"裁剪**。
6. **数据体量集中且变更频繁**：stage/roguelike_topic/activity 三张 10MB 级表几乎每个活动版本都会变，content_hash 必然变化 → 每个新 resVersion 就是一份新内容包；需保留旧包以支持进行中战斗/肉鸽续局（设计 §7.3）。
7. **非官方 excel 数据是第二事实源**：`data/shop/*.json`(21 文件/1.0MB)、`data/crisisV2/*.json`(19/12.8MB)、`data/rlv2.json`、`data/building.json`、`data/depot`、`data/tower`、`data/announce`、`data/arkhub`、`data/mapviz` 由服务端另行维护，**不在 63 表内**；新 data-package 若不纳入这些，商店/危机合约/肉鸽/活动会缺数据。建议 manifest 用 `aux` 段显式列出并给每项 hash。
8. **gacha_detail_table 在管线外**：`data/gacha_detail_table.json`(4.8MB) 由 `admin official gacha-sync` 维护、非 `official-excel.ts` 产出，旧实现 eager 加载（9 处引用）；新包必须单独生成/校验，不能假定它随 63 表一起刷新。
9. **记录数是快照**：§二/§四中全部记录数（stage 3,658、item 1,593、char 1,403…）与引用数均来自 2026-11-01 转换产物；官方每次热更都会变。data-package 的"记录数下限"只能作为版本识别阈值，不能写成断言常量。
10. **FBO 直读的字段缺省语义未验证**：FBO decoder 对 slot 超出 vtable 的字段按缺省值（false/0/null），旧 JSON 转换已把缺省补全；若新设计直接读 FBO，必须复刻"官方序列化器省略默认值"的语义（`fbo.ts` 已实现，但本设计尚未做端到端对拍）。【未验证】

---

## 九、关键文件索引

- 管线与白名单：`scripts/official-excel.ts:81-98`（63 表）、`:184-222`（AES/FBO 分派）、`:23-24,125-145`（CDN/HUL）；`scripts/excel-convert.ts`（枚举/键名）、`scripts/excel-server-adapt.ts:14-67`（49 根类）、`scripts/vendor/fbo.ts`（FBO 读取）。
- schema：`scripts/vendor/fbs-schemas/*.json`（61）、`reference/OpenArknightsFBS-main/FBS/*.fbs`（61）。
- 加载与生成：`app/game/excel/excel.ts:141-171`（EAGER_TABLES 29 项）、`:185-212`（LazyTableTypes 26 项）、`:545-555`（lazy 读）、`:596-612`（空闲驱逐）、`:638-655`（预热）；`types_excel_gen.ts`（15,948 行）；`generate-types.ts`。
- 文档：`docs/data-workflow.md`（更新/生成/schema 校验）、`docs/research/08-obs-tooling.md` §2.2（三类表编码）、`docs/research/05-doctorate-ts-baseline.md` §2.4（旧数据层）、`docs/design.md` §7（数据包设计）。
