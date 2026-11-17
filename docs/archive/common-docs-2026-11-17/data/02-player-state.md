> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../../data/02-player-state.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# 02 · 玩家状态结构（存档树）清点

> 目的：为**状态树生成器与分片运行时**提供权威清单（分区、字段、值域、预算、dirty 粒度），不做实现。
> 数据源：真实存档 `D:\develop\DoctorateTs\data\user\databases\1.json`（1,319,799 B，客户端 2.7.91 期存档）；
> 类型源：`app\game\excel\types-playerdata.ts`（生成自客户端 CS 2.7.91，6,145 行 / 180,229 B / 829 个 `interface` / 956 个顶层声明）；
> 运行时源：`app\game\kernel\player-partitions.ts`（惰性分区默认形状）、`player-status.ts`（delta 引擎）、`app\game\modules\account\sync-actions.ts`（响应拼接）。
> 度量方法：只读 Node 脚本遍历存档（节点/键/字符级统计），脚本在系统临时目录生成、运行后删除，不写入仓库。
> 证据等级：【读码】= 源码/类型文件直读；【统计】= 本轮对存档的只读量测；【文档】= design.md / design-spec.md；【推断】= 由前两者推出、未运行验证。

---

## 0. 结论先行

| # | 事实 | 数值 | 证据 |
| --- | --- | --- | --- |
| 1 | 存档顶层分区数 | **52**（模型声明 68 个键，含 3 个 `*_FIELD` 伪键与 1 个内部 `deleted`） | 【统计】【读码】 |
| 2 | 存档体积 | **1,319,799 B**（紧凑 JSON；分区字节和 1,319,181） | 【统计】 |
| 3 | 全树键数 | **76,041** 个对象键 | 【统计】 |
| 4 | **键名占字节** | **691,336 B = 52.4%**（含引号与冒号的行内开销共 919,459 B = 69.7%） | 【统计】 |
| 5 | 值分布 | 数字 50,016 个（92,466 B，其中浮点仅 53）、字符串 11,048 个（166,642 B，其中 ID 类 9,555 个 / 155,470 B）、布尔 298、null 1,911 | 【统计】 |
| 6 | **类型化 + 整型 ID 化后的估算常驻** | **587,115 B ≈ 573 KiB/玩家**（对 600,000 B 目标余量 12,885 B = 2.1%；按 600 KiB 计余量 4.4%） | 【统计】+【推断】 |
| 7 | 最占字节的 5 个分区 | dungeon 263 KB、troop 197 KB、building 191 KB、rlv2 130 KB、medal 110 KB = **72%** | 【统计】 |
| 8 | 最占内存的 5 个分区 | building 97 KB、dungeon 92 KB、medal 81 KB、troop 76 KB、rlv2 48 KB = **69%** | 【统计】+【推断】 |
| 9 | delta 形状 | `{"playerDataDelta":{"modified":{…},"deleted":{…}}}`，路径 = 分区 → 字段 → 下标/实体键 | 【读码】 |
| 10 | syncData 响应形状 | 单层拼接：`{"result":0,"ts":<n>,"user":<全量>,"playerDataDelta":{…}}`（片段字符串拼接，非重新编码） | 【读码】 |

三条设计判断：

1. **键名就是最大的敌人**：52% 的存档字节是 map 键名。新设计只要坚持「字符串 ID 在内容包里 intern 成 u32、按 ID 稠密下标」，就能立刻消掉一半以上的字节与大部分堆对象；反之若保留 `HashMap<String, …>`，600 KB 预算必然失守（键名字节 + 每键哈希表头 ≈ +1.3-2.5 MB，【推断】）。
2. **状态里有一半是"派生视图"而不是事实**：`dexNav`（敌人 1,255 + 角色 317 条，值全是 1/count）、`storyreview.groups`、`medal.medals`（1,190 条中 496 条全默认）、`dungeon.stages`（1,922 条中 499 条全零）等，可由「内容包 + 位图/稀疏事实」在编码期重建。把这部分移出权威状态，是唯一能稳定压进 600 KB 的路。
3. **分区粒度够用，字段粒度是优化项**：delta 已经是路径级补丁；design.md 记 70% 请求 <1 KB、通常只改 1-3 个叶子（【推断】）。dirty 用「分区 bitset + 大分区字段 bitset」两档即可，不必一上来做全字段 PathId。

---

## 1. 度量口径与复算方式

- 存档是**紧凑 JSON**（无缩进），因此"文件字节 ≈ 各分区 `JSON.stringify` 字节和"（差 618 B 来自 `{}` 顶层与外层分隔符）【统计】。
- 每个分区统计了：对象数、数组数、键数、数字/字符串/布尔/null 叶子数、ID 类/枚举类/其它字符串、数组最大长度、对象最大键数（全局最大键数对象是 `dungeon.stages`，**1,922 键**；注意：早前合计值 9,791 是逐分区最大值的**求和**，不是单对象宽度，勿误引）。
- 类型化内存估算公式（下称 EST，单位字节）：
  `EST = 数字数×4 + ID 类字符串数×4 + 枚举类字符串数×1 + (其它字符串数×16 + 其字节数) + 对象数×12 + 数组数×24 + null 数×1`
  即：整型 ID 4 B、枚举 1 B、自由文本 = 16 B 头 + 内容、容器头 12/24 B。**不含** map 条目开销（假设 ID 化后为稠密下标/开放寻址表），因此 EST 是**乐观值**；含字符串键的实现至少 +1 倍。
- 客户端类型名一律取自 `types-playerdata.ts` 的 `PlayerDataModel` 成员类型（【读码】，行 5854-5923）。

---

## 2. 顶层分区总表（52 个，按字节降序）

写点 = 全仓 `draft.<分区>` 字面量出现次数【统计·代理指标：原地写/markDirty 与子管理器写入无法计数，只能做分区间相对比较】。

| 分区 | JSON B | 一级字段 | 客户端类型 | 写点 | 可变性（推断） |
| --- | --- | --- | --- | --- | --- |
| dungeon | 263,408 | 4 | `PlayerDungeon` | 31 | 中（通关时） |
| troop | 196,986 | 7 | `PlayerTroop` | 79 | 高（练级/编队） |
| building | 190,842 | 9 | `PlayerBuilding` | 190 | **极高（每次进基建）** |
| rlv2 | 129,624 | 3 | `PlayerRoguelikeV2` | 3 | 高但集中（局内） |
| medal | 110,027 | 2 | `PlayerMedal` | 17 | 中 |
| dexNav | 69,133 | 4 | `PlayerDexNav` | 6 | 低（可派生） |
| storyreview | 61,433 | 2 | `PlayerStoryReview` | 7 | 低（可派生） |
| status | 53,577 | 43 | `PlayerStatus` | 125 | **极高（每请求）** |
| tshop | 47,258 | 82 | `{[k]: PlayerTemplateShop}` | 11 | 中（活动期） |
| mission | 39,816 | 3 | `MissionPlayerData` | 36 | 高 |
| shop | 34,587 | 10 | `PlayerShop` | 12 | 中 |
| crisis | 25,082 | 8 | `PlayerCrisis` | 16 | 低-中 |
| gacha | 12,916 | 8 | `PlayerGacha` | 12 | 中 |
| deepSea | 11,123 | 8 | `PlayerDeepSea` | 11 | 低-中 |
| skin | 9,395 | 2 | `PlayerSkins` | 3 | 低 |
| siracusaMap | 8,517 | 4 | `PlayerSiracusaMap` | 6 | 低 |
| inventory | 7,870 | 400 | `{[k]: number}` | 45 | 高 |
| tower | 7,214 | 3 | `PlayerTower` | 46 | 中 |
| retro | 6,631 | 7 | `PlayerRetro` | 16 | 低 |
| crisisV2 | 5,727 | 5 | `PlayerCrisisV2` | 8 | 低 |
| consumable | 4,129 | 110 | `{[k]:{[n]:PlayerConsumableItem}}` | 9 | 中 |
| mainline | 3,798 | 6 | `PlayerMainlineRecord` | 10 | 低 |
| avatar | 3,731 | 1 | `PlayerAvatar` | 1 | 极低 |
| campaignsV2 | 2,674 | 7 | `PlayerCampaign` | 2 | 低-中 |
| carousel | 2,310 | 1 | `PlayerCarousel` | 0 | 低 |
| car | 2,157 | 3 | `PlayerCartInfo` | 1 | 低 |
| activity | 1,393 | 52 | `PlayerActivity` | 177 | **极高（活动期）** |
| charm | 1,213 | 2 | `CharmStatus` | 5 | 低 |
| aprilFool | 1,051 | 3 | `PlayerAprilFool` | 0 | 极低（限时） |
| background | 915 | 2 | `PlayerHomeBackground` | 7 | 低 |
| social | 694 | 5 | `PlayerSocial` | 9 | 中（跨玩家） |
| charRotation | 612 | 2 | `PlayerCharRotation` | 7 | 低 |
| recruit | 609 | 1 | `PlayerRecruit` | 13 | 中（公招） |
| nameCardStyle | 435 | 3 | `PlayerNameCardStyle` | 6 | 极低 |
| homeTheme | 420 | 2 | `PlayerHomeTheme` | 7 | 极低 |
| trainingGround | 383 | 1 | `PlayerTrainingCamp` | 1 | 低 |
| npcAudio | 285 | 5 | `{[k]: PlayerNpcWithAudio}` | 3 | 极低 |
| checkIn | 225 | 5 | `PlayerCheckIn` | 23 | 低（每日） |
| openServer | 218 | 3 | `PlayerOpenServer` | 4 | 低 |
| collectionReward | 198 | 1 | `PlayerCollection` | 4 | 极低 |
| templateTrap | 141 | 1 | `PlayerTemplateTrap` | 2 | 极低 |
| pushFlags | 87 | 5 | `PlayerPushFlags` | 9 | **每请求（红点）** |
| limitedBuff | 86 | 2 | `PlayerLimitedDropBuff` | 1 | 极低 |
| sandboxPerm | 46 | 2 | `PlayerSandboxPerm` | 54 | 中（生息演算） |
| ticket | 45 | 1 | `{[k]: PlayerTicketItem}` | 0 | 低 |
| checkMeta | 33 | 2 | `{version;ts}`（内联） | 0 | 极低 |
| roguelike | 30 | 2 | `PlayerRoguelike` | 0 | 遗留（全 null） |
| backflow | 29 | 2 | `PlayerReturnData` | 1 | 低（回流活动） |
| event | 23 | 1 | `PlayerEvents` | 4 | **每请求（调度）** |
| setting | 23 | 1 | `PlayerSetting` | 1 | 极低 |
| share | 20 | 1 | `PlayerCrossAppShare` | 2 | 极低 |
| equipment | 2 | 0 | `PlayerEquipment` | 3 | 空分区（`{}`） |

**模型有、存档无的 13 个键**（生成器必须知道它们"可以缺席"）：
`monthlySub`、`openServerV3`、`invite`、`recalRune`、`autochessPerm`、`firework`(可选)、`emoticon`、`gallery`、`arkodc`、`reslock`、`performanceStory`、`autochessSeason`(2.7.91 前的旧名，只读迁移)、`deleted`(协议内部遗留)。其中 8 个在 `player-partitions.ts` 有登记的默认形状（`arkodc/autochessPerm/firework/gallery/invite/performanceStory/recalRune/reslock`），其余为"服务端从未创建"。【读码】

---

## 3. 关键分区的一级字段表

> 只列"模型字段 → 存档中是否存在 → 值形态"。`Map{n}` = 以字符串 ID 为键的字典（n = 条目数），`Arr{n}` = 数组。

### 3.1 `dungeon`（263,408 B / 4 字段；模型另有 `zones`、`sixStar` 缺席）

| 字段 | 值形态 | 语义 | 备注 |
| --- | --- | --- | --- |
| stages | `Map{1922}` → `PlayerStage`{stageId,completeTimes,state,hasBattleReplay,noCostCnt,startTimes,practiceTimes} | 全部关卡进度 | 1,922 条中 499 条**全零**；键名 ~10 字符 × 1,922 |
| cowLevel | `Map{6}` → `PlayerSpecialStage` | 剿灭作战 | 小 |
| hideStages | `Map{2}` → `PlayerHiddenStage` | 隐藏关 | 小 |
| mainlineBannedStages | `Arr{0}`（string[]） | 主线屏蔽关 | 空数组也必须保留 |

### 3.2 `troop`（196,986 B / 7 字段；模型另有 `troopCapacity/spOperator/sixStarReward` 缺席）

| 字段 | 值形态 | 语义 |
| --- | --- | --- |
| chars | `Map{317}` → `PlayerCharacter`（19 字段：instId/charId/level/exp/evolvePhase/potentialRank/favorPoint/mainSkillLvl/gainTime/skin/defaultSkillIndex/skills[]/voiceLan/currentEquip/equip/…） | 干员实例（最大单条 ~530 B） |
| charGroup | `Map{294}` → `{favorPoint}` | 干员信赖 |
| addon | `Map{83}` → `PlayerHandBookAddon`{stage,story} | 密录/图鉴附加 |
| charMission | `Map{20}` → `Map{n}`(number) | 干员任务进度 |
| squads | `Map{4}` → `PlayerSquad`{squadId,name,slots[]} | 编队 |
| curCharInstId / curSquadCount | number | 自增 ID 游标（**强约束**：必须与 chars 最大 instId 一致） |

### 3.3 `building`（190,842 B / 9 字段；与模型同构，无缺席）

| 字段 | 值形态 | 语义 |
| --- | --- | --- |
| furniture | `Map{1424}` → `{count,…}` | 家具库存（1,424 条全部 count>0） |
| chars | `Map{312}` → `PlayerBuildingChar`{charId,lastApAddTime,ap,roomSlotId,index,changeScale,bubble,workTime,privateRooms[]} | 基建干员状态（含心情/工时） |
| roomSlots | `Map{48}` / rooms | 房间槽位与 12 类房间（CONTROL/ELEVATOR/POWER/…/PRIVATE） |
| status / assist / solution / music / diyPresetSolutions | 结构 / `Arr{5}` / 结构 / 结构 / `Map{0}` | 基建全局态、助战、方案、音乐 |

> 注：`rooms` 是**按房间类型再分桶的两层 map**，且多个桶的字段全部可选（`state?: number` 等），生成器须支持嵌套可选结构。

### 3.4 `rlv2`（129,624 B / 3 字段；**1,600 个 null = 全树 null 的 84%**）

| 字段 | 值形态 | 语义 |
| --- | --- | --- |
| outer | `Map{6}` → `PlayerRoguelikeV2_OuterData`（bp/buff/mission/collect/bank/record/monthTeam/challenge/activity 9 个子结构） | 每主题的**永久**进度 |
| current | `PlayerRoguelikeV2_CurrentData` | 当前局（8 个一级键）；未开局时整棵是占位结构 |
| pinned | string | 置顶主题 |

> 关键契约：`current` 在未开局时**不是缺席而是显式 null 填充**（1,600 个 null）。类型化状态必须区分"缺失"与"JSON null"，编码器要能逐字节复现 null，否则客户端侧反序列化行为变化。

### 3.5 `medal` / `dexNav` / `storyreview`（均为"可派生视图"候选）

| 分区 | 字段 | 值形态 | 可派生性 |
| --- | --- | --- | --- |
| medal | medals | `Map{1190}` → `{id,val:number[][],fts,rts,reward?}` | 694 条有 fts/rts，496 条全默认；`val` 是二维数组 → 位图/定点可行 |
| medal | custom | `{…}` | 名片展示 |
| dexNav | enemy | `{enemies: Map{1255}→number(=1), stage: Map{78}}` | **纯派生**：拥有干员/通关表 → 反查即可 |
| dexNav | character / formula / teamV2 | `Map{317}`→`{charInstId,count,classicCount?}` / `Map{3}` / `Map{43}` | 派生（character 亦可由 troop.chars 推出） |
| storyreview | groups | `Map{58}` → `{rts,stories:[…],trailRewards:[…]}` | **纯派生**：unlock 位图 + 领奖位图 → 由表重建 |
| storyreview | tags | `Map{1}` → number | 稀疏事实 |

### 3.6 `status`（53,577 B / 43 字段 / 但 `flags` 一个字段占 52,648 B）

- 43 个一级字段中 39 个是标量（nickName/level/exp/gold/diamondShard/ap/maxAp/lastApAddTime/lastRefreshTs/lastOnlineTs/registerTs/uid/…），1 个 null（`mainStageProgress` 在本档为空），3 个对象（`avatar`、`birthday`、`flags`）。
- `flags`：`Map{1217}` → number（**每个键都非零**，是"标志名 → 时间戳"），是 status 里绝对大头；生成期应枚举化为 `u16 flagId → u64 ts` 的稠密数组（1,217×8 ≈ 9.7 KB），键名全部消失。
- 模型有 `secretarySkinSp/payDiamond/freeDiamond/assistUsedDay?/maxAccountResVersion?` 等字段在本档缺席 → 可选字段多。

### 3.7 其余分区的一级字段（紧凑清单）

```
activity(52): LOGIN_ONLY/TYPE_ACT9D0/APRIL_FOOL/PRAY_ONLY/BLESS_ONLY… 各活动一个子对象（47 个为空 {}）
tshop(82):  shop_<活动ID> → {…3 个字段}（活动模板商店，82 个键全为字符串 ID）
inventory(400): <itemId> → number     consumable(110): <itemId> → {<instId>: PlayerConsumableItem}
shop(10): LS/HS/ES/CASH/GP/FURNI/SOCIAL/EPGS/REP/CLASSIC  mission(3): missions/missionRewards/missionGroups(270)
crisis(8): current/lst/nst/map(30)/shop/training/season(11)/box   crisisV2(5): current/seasons(2)/shop/newRecordTs/nst
gacha(8): newbee/normal(158)/limit(20)/linkage/attain/single/fesClassic/special   deepSea(8): places(124)/nodes(161)/choices/events/treasures/stories/techTrees/logs
skin(2): characterSkins(144)/skinTs(141)   siracusaMap(4): select(null)/card/opera/area   tower(3): current/outer/season
retro(7): coin/supplement/block(31)/lst/nst/trail(23)/rewardPerm   mainline(6): record(70)/cache/version/additionalMission/charVoiceRecord/explore
avatar(1): avatar_icon(70)   campaignsV2(7): campaignCurrentFee/campaignTotalFee/lastRefreshTs/instances(29)/open/missions/sweepMaxKills(26)
carousel(1)   car(3): battleCar/exhibitionCar/accessories(34)   charm(2): charms(48)/squad(5)   aprilFool(3): act3fun/act4fun/act5fun
background(2)/homeTheme(2): selected + 集合   social(5): assistCharList/socialPoint 类   charRotation(2): current/preset(2)
recruit(1): normal   nameCardStyle(3)   trainingGround(1): stages(7)   npcAudio(5): char_xxx → {…}
checkIn(5): canCheckIn/checkInGroupId/checkInRewardIndex/checkInHistory(24)/newbiePackage   openServer(3)   collectionReward(1): team(13)
templateTrap(1): domains(1)   pushFlags(5): 5 个 number 红点   limitedBuff(2)   sandboxPerm(2): template/isClose
ticket(1)   checkMeta(2): version/ts   roguelike(2): current(null)/stable(null)   backflow(2): open/current(null)
event(1): building   setting(1): perf   share(1): shareMissions   equipment(0): {}
```

---

## 4. 值类型约定

| 约定 | 事实（【统计】/【读码】） | 对生成器的含义 |
| --- | --- | --- |
| **字符串 ID 主导** | 11,048 个字符串中 9,555 个是 ID 类（`char_xxx`/`stage_xxx`/活动/物品/皮肤），占字符串字节 93%（155,470/166,642） | 必须 intern → u32；intern 表来自内容包（构建期建立） |
| **枚举以字符串出现在类型层** | `types-playerdata.ts` 有 956 个顶层声明，其中大量 `type XxxState = "LOCK" | "CONFIRMED" …`（如 `PlayerAvatarType`、`PlayerCampaign_MissionState`） | 枚举 → `u8`；编码期查回字符串，值集合逐字复现（含大小写混排如 `"Error"/"InProgress"`） |
| **数字几乎全整数** | 50,016 个数字里浮点仅 **53** 个 | 状态用 i32/i64；浮点单独标注（编码必须逐字节对拍） |
| **时间戳有 10 位与 13 位混用** | `fts/rts/uts`(秒级) 与 `lastRefreshTs/lastApAddTime/gainTime`(毫秒/秒不统一)；`checkMeta.ts` 为秒 | 生成期逐字段标注单位；不要假设统一 ms |
| **null 是语义占位** | 全树 1,911 个 null，其中 rlv2 1,600、troop 250、building 29、tower 12 | 可选字段 = `Option<T>`，**null 与缺失必须分别可编码** |
| **空对象/空数组同样有语义** | `equipment={}`、`dungeon.mainlineBannedStages=[]`、`activity` 47 个空子对象、`diyPresetSolutions={}` | 生成期区分"缺省省略"与"显式空"；投影必须能复现原形状 |
| **Map 有两种语义** | ①实体表（`stages/chars/medals/furniture/enemies`，键=表主键，值=记录）→ 稠密下标；②自由键表（`status.flags`、`tshop`、`consumable` 的实例键）→ 需要显式 `HashMap<K,V>` 或开放寻址 | 生成器要按字段标注 key 域（表主键 / 枚举 / 实例自增 ID / 自由字符串） |
| **自增游标是强约束** | `status.maxAccountResVersion?`、`troop.curCharInstId`、`curSquadCount`、`consumable.<item>.{instId}` | 必须与实体表一致，属"派生但必须持久化"的元数据（不能纯派生） |
| **私有态** | 本存档内未见客户端不认的字段；服务端内部状态（secret、seqnum、replay 索引、抓包）**不在**这份存档里，而在 users 表/独立文件【读码】 | 新设计应把"客户端可见状态"与"服务端私有状态（auth/限流/幂等表）"分成两棵树，只有前者进 user 投影 |

---

## 5. 序列化形状

### 5.1 `user` 全量 JSON

- 顶层 = **52 个分区键的扁平对象**，没有包装层（`PlayerDataModel` 直接就是 `user` 的值）。
- 键序：存档文件里是"插入序"，客户端按字段名解析，**无顺序要求**【推断】；但新设计的片段拼接要求**固定顺序**（否则字节缓存与 golden 对拍失效）。
- 编码走紧凑 JSON（无缩进、无空格），UTF-8；客户端 gzip 由魔数嗅探【文档 design.md §1.1】。
- 一份实测形状（`sync-actions.ts:77` 的拼接证据）【读码】：
  ```
  {"result":0,"ts":<ts>,"user":<userJson>,"playerDataDelta":{"modified":{…},"deleted":{…}}}
  ```
  即：**user 全量在 `user` 键下、delta 在顶层 `playerDataDelta` 下**（delta 的 `{"playerDataDelta":{…}}` 被 `slice(1,-1)` 内联拼接，不重新编码）。

### 5.2 delta

- `DeltaView = { modified: DeltaTree; deleted: DeltaTree }`（`app/core/utils/delta.ts:32-35`）；`DeltaTree` 是"路径下钻对象，叶子是补丁值"的递归结构。
- 路径约定：补丁路径来自 mutative（`enablePatches, pathAsArray=true`，path 为数组）【读码】；展平后按路径下钻写树，数组元素用**数字下标**（写出到 JSON 后表现为字符串键）【推断】。
- 触发时机：`get delta` 读取即清空；**仅当存在非空补丁或 `markDirty()` 才视为变更**（同值写入不产生补丁，2026-10-21 修复）【读码 `player-status.ts:63-81`】。
- 空 delta 时 `deltaJson === "{}"`，响应里就不出现 `playerDataDelta`（拼接条件）【读码】。
- 逆补丁（`inversePatches`）当前只累积、未用于回滚 —— 新设计要的是"命令级 undo"，不能依赖它【读码 + 推断】。

---

## 6. 每玩家内存预算（类型化 + 整型 ID 化）

口径见 §1 的 EST 公式；这是**乐观下限**，不含 map 条目开销与分配器碎片（Rust 侧实际再乘 1.1-1.3，【推断】）。

| 分区 | EST B | 占比 | 备注 |
| --- | --- | --- | --- |
| building | 96,821 | 16.5% | 3,791 对象 + 12,713 键 |
| dungeon | 92,248 | 15.7% | 1,938 对象 / 15,430 键 |
| medal | 80,563 | 13.7% | 1,919 个数组（val 二维数组）占 46 KB |
| troop | 75,936 | 12.9% | 317 个 PlayerCharacter 是大头 |
| rlv2 | 48,125 | 8.2% | 1,600 null + 9 个子结构 ×6 主题 |
| mission | 36,368 | 6.2% | 1,284 对象 |
| tshop | 31,316 | 5.3% | 82 个活动商店 |
| storyreview | 24,768 | 4.2% | 可派生 |
| dexNav | 19,908 | 3.4% | 可派生 |
| shop | 22,346 | 3.8% | |
| crisis | 10,694 | 1.8% | |
| siracusaMap | 6,162 | 1.0% | |
| 其余 40 个分区合计 | 41,860 | 7.1% | 单个均 <6 KB |
| **合计** | **587,115** | 100% | ≈ **573 KiB** |

**最占内存 5 分区**：building 97 KB → dungeon 92 KB → medal 81 KB → troop 76 KB → rlv2 48 KB（合计 394 KB = 69%）。

**与目标（design.md §5.6「≤600KB」）的差距**：587,115 B vs 600,000 B，只剩 **12,885 B（2.1%）**；若目标按 600 KiB（614,400 B）计则有 27,285 B（4.4%）。而且下列开销还没算进去：① 玩家对象自身的元数据（uid/版本/日志位点/dirty bitset，~1-2 KB）；② 单机多分片下的 LRU 槽位表；③ 响应片段缓存（每个分区一个 `Option<Bytes>`，syncData 全命中时约 1.3 MB **字节**，但可共享/不入常驻预算）。因此**必须做减法**，可选压缩项（本轮可量化的）：

| 手段 | 目标 | 预计省 | 依据 |
| --- | --- | --- | --- |
| dexNav 全分区改位图派生 | 19,908 → ~2,000 | **−18 KB** | 1,255 敌人值全是 1；317 角色可由 troop.chars 推【统计】 |
| storyreview.groups 改"解锁位图 + 领奖位图" | 24,768 → ~1,500 | **−23 KB** | 58 组内容是表驱动的【统计】+【推断】 |
| medal.val 二维数组改定长 u16/位图 | 80,563 → ~30,000 | **−50 KB** | 1,190 条中 496 条全默认；val 是小数数组【统计】 |
| dungeon.stages 稀疏化（默认零不落槽） | 92,248 → ~70,000 | **−22 KB** | 499/1,922 全零【统计】 |
| status.flags 枚举化稠密数组 | 键名消失 | 已在 EST 内；若保留字符串键则 +~30 KB | 1,217 键全非零【统计】 |
| 合计（前四项） | — | **−113 KB → ≈460 KiB** | 给 600 KB 目标留 23% 余量 |

---

## 7. 对新设计的契约（生成器 / dirty / 未知字段）

### 7.1 状态树如何分区、如何生成

1. **分区来源 = `PlayerDataModel` 的顶层成员**（68 个键 → 去掉 3 个 `*_FIELD` 伪键后 65 个；其中 `deleted` 为协议内部遗留，客户端可见 64 个），**不是** 52。理由：缺席的 13 个键是"客户端契约的一部分"，生成器必须能回答"新号该不该有它"；否则会在首个写入点触发与旧实现相同的 `undefined` 崩溃（`player-partitions.ts` 的教训）。
2. **每个分区产出一个生成结构体** `Part_<Name>` + 编码器 `encode_part_<name>`；顶层 `PlayerState` 持 64 个 `Option<Part>`（`None` = 缺席，与 JSON 缺失一一对应）。
3. **字段标注三元组（由生成器从 CS 类型推断，人工复核）**：`wire_name`（JSON 键）、`key_domain`（表主键 / 枚举 / 自增 / 自由）、`null_policy`（可缺席 / 可为 null / 必填）。
4. **派生视图白名单**：`dexNav`、`storyreview.groups`、`medal`（部分）、`activity` 的空子对象 —— 不进权威状态，编码期由表+位图重建；对应读取端点需要"物化视图"接口。
5. **种子/模板**：新号 = 一组合成常量（`checkMeta.version`、`status.uid/registerTs`、`equipment={}`、`activity` 的 47 个空子对象…）+ 内容包派生。模板必须与内容包版本绑定，不能是"某份旧存档"。

### 7.2 dirty 粒度候选

| 方案 | 粒度 | 优点 | 缺点 | 结论 |
| --- | --- | --- | --- | --- |
| A. 分区级 bitset | 64 位 | 生成最简单；delta 直接从"脏分区"重算 | `status`(43 字段)/`building`(3,791 对象) 每次全量重编码；一次红点写入会让 `status` 全分区进 delta | 作为**兜底** |
| B. 一级字段级 PathId | 实测 **849**（52 个分区一级字段数之和；含缺席分区约 900） | 命中率已覆盖 70% 请求（改 1-3 叶子）；delta 天然是"字段树" | 大分区（`dungeon.stages`/`building.furniture`）仍需二级定位 | **推荐主方案** |
| C. 全叶子 PathId | 76,041（当前存档规模） | 理论最省 | PathId 空间随内容包增长（新关卡/新干员要重排），且编码器要为每个叶子生成路径常量，代码体积爆炸 | 不做 |
| D. 按"实体表 + 实体 ID" | 表级（stages[stageId]） | 适合"只改一条记录" | 需要把 delta 路径拼回 `map[key].field` | B 的补充，只对 5 个超大 Map 启用 |

建议：**B + D**。dirty 结构 = `分区 bitset(u64) + 大分区(5~8 个)的实体 dirty set`；`status.flags` 这类"1,217 键但全非零"的表，用"字段级"就够（整个 flags 一起变，delta 一次下发）。

### 7.3 未知字段策略

- **分区级 `extra: Bytes`**（design.md §5.5）对 52 个分区够用，但**不足**以覆盖三类情况，需要在生成器里显式建模：
  1. `activity` 的 47 个空子对象 + 新活动子对象 —— 必须能"原样透传未知活动键"（新增活动时服务端不重编）；
  2. `rlv2.outer.<theme>` 与 `rlv2.current` —— 主题随版本增加，且 null 占位必须逐字节复现；
  3. `consumable.<itemId>.<instId>` 与 `ticket` —— 值类型本身是"自由字典"，键不是表主键时无法 intern。
- 规则：**只读透传**（不参与 dirty、不改写、不排序），且透传块必须记录"原始字节 + 其在分区片段中的偏移"，否则片段缓存拼接会破坏顺序。
- 反例警戒：旧实现 `toJSONString()` 对 `rlv2.current.player` 做了**删除字段的投影**（`runProgress/runResult/innerMission/…`）【读码 `player-status.ts:195-212`】，说明"存档视图"与"响应投影"确实不同，新设计必须把投影做成显式的、可测试的一层，而不是藏在序列化函数里。

---

## 8. 未验证与风险

1. **EST 是乐观下限**：公式不计 map 条目、分配器碎片、字符串池引用计数。Rust 实测通常会高 10-30%【推断】；若不做 §6 的压缩项，600 KB 预算大概率超标。
2. **只量了 1 份存档**（1.32 MB，属"中后期账号"）。活跃度更高（更多干员/家具/关卡/活动）的账号会更大；上限未知，需要用 `data/user/databases` 全量分布再校准【未验证】。
3. **`draft.<分区>` 写点计数只是代理指标**：原地写（`markDirty`）、子管理器写、`ensurePartition` 播种都不计入；`rlv2` 只有 3 次但实际每局高频写。可变性列仅供参考方向。
4. **本档是 2.7.91 期存档**，`autochessSeason→autochessPerm` 改名、2.7.91 新增字段的覆盖度未逐字段核对；`types-playerdata.ts` 是"客户端闭包 + 服务端适配 + 线格式适配"的合成结果，个别字段的真实线格式需抓包确认【读码 + 未验证】。
5. **`null` vs 缺失**的客户端语义未做真机验证：本档 rlv2 有 1,600 个 null 占位，但"服务端省略某字段时客户端行为"未知（旧实现全量下发，天然回避了这个问题）。
6. **`status.flags` 的 1,217 个键名域未取证**：它们看起来是"标志名 → 时间戳"，但键集合由客户端版本决定，需要从 CS 枚举或抓包固化；否则无法枚举化。
7. **delta 路径的数组下标语义**：补丁用数字下标，若服务端对数组做插入/删除，客户端如何应用（覆盖 vs 重建）未验证；建议规则层避免对数组做非尾部插入。
