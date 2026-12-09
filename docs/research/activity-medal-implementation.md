# 活动/沙盒勋章模板实现可行性调研（内容包 2026-11 / 真实档 1190 枚）

> **当前对照（2026-12-09）**：历史表中 `CrisisUseAssist` 未接结算已过时，两代危机结算都有助战勋章写入。活动模板以[当前对照](../roadmap.md#文档未接项复核)和实际期次规则为准。

别传模板的晦明之印、护盾、国度及芦苇统计已有客户端资源证据和结算实现，见[现行限时活动规则](../design.md#限时活动)。

> 目的：回答「`medal_table` 里剩余活动/沙盒模板能否回算、需要什么事件、哪些没有数据源」，给实现切片提供可执行的最小落点与优先级。
>
> 范围：只读调研，不改 `crates/` 与 `docs/audit/`。唯一交付：本文件 + `tmp/slice-medal-activity/NOTES.md`。
>
> 数据源：内容包 `data/pkg/7b477ef3…`（`medal_table.MedalList`、`activity_table.BasicInfo`）；真实官服存档 `D:/develop/DoctorateTs/data/user/databases/1.json`；参考实现 `D:/develop/DoctorateTs/app/game/modules/medal/handlers/`；本仓 `crates/dtnext-rules/src/progression/medal_progress.rs`；战报样本 `D:/develop/DoctorateTs/data/battledata.json`。
>
> **实施状态（第一百三十五切片，2026-11-11）**：P2 的 3 个只读存档模板已落地（`ActivityFinishCharCardTask` 2 枚、`GainCarAccessories` 2 枚、`ActVecBreakV2PassStageBeforeTime` 2 枚，见 `docs/audit/mission.md` 细节 17）；口径为「官服 val 是事件时点冻结值，回算只保证达成正确」。P2 剩余 `ActivityHoldTaichi`、`ActVecBreakV2PassStageWithBuff` 调研中。
> **获得事件（官服存档，2026-11-12）**：官服档持满 48 个标志物、34 件自走车装备，勋章进度为 `[[1,48]]`、`[[0,20]]`、`[[0,30]]`，均未达成。多索雷斯假日现按活动窗口内实际新增的标志物结算 `CharmUnlock`。理想城在首开和复刻领取窗口按新装备获取推进 `GainCarAccessories`，别传补齐配件不会推进勋章。[存档证据](official-save-medal-recalc.md) · [多索雷斯假日实现](../design.md#限时活动)
>> **实施状态（第一百三十二切片，2026-11-11）**：§1.2 P0 的 4 个活动模板（`ActivityUnlockSiracusaArea` / `ActivityLikeOperaComment` / `ActivityTechTreeActive` / `ActivityTreasureGain`）+ 相邻 `CharmUnlock` 已落地（5 模板 5 枚，真实档零差异，`tmp/slice-medal-area/probe.mjs` 55 断言）；`ActivityFinishCharCardTask` / `GainCarAccessories` 待 val 口径裁决，需事件族与无数据源族仍按 §8 优先级待做。
>
> 证据标记：**[读码]** 本仓/参考实现源码或内容包字段直读；**[统计]** 脚本对 excel + 真实存档的统计；**[实测]** 战报/存档样本直接观测；**[推断]** 未验证假设。
> `Act1FootballScores` 已实现，判定取活动存档中非教学关的最高净胜球，按内容表分别统计达到 3 球的 5 关和 8 关。[阵地足球锦标](../design.md#阵地足球锦标)

## 1. 结论摘要

### 1.1 精确口径（与 `medal-template-roadmap.md` 的漂移已在 §2.2 说明）

| 集合 | 模板 | 枚数 | 真实档已达成 |
| --- | --- | --- | --- |
| `activityMedal` 类型未支持（全部） | 73 | 148 | 47 |
| ↳ 其中 `Act*` / `Activity*` 前缀 | **64** | **109** | **36** |
| ↳ 相邻非前缀 `activityMedal`（危机/战斗/杂项） | 9 | 39 | 11 |
| `rlv2` / `sbv` 未支持 | 39 | 89 | 53 |
| 其它残留（3 肉鸽杂项 + 成长/关卡/隐藏各 1） | 6 | 18 | 8 |
| 合计未支持 | 118 | 255 | 108 |

**判定（64 个 `Act*`/`Activity*` 模板）：可回算 6 模板 / 8 枚 / 6 枚已达成；需事件 12 / 20 / 5；无数据源 46 / 81 / 25。**

### 1.2 TOP5 建议

1. **P0（约 30 行改动，真实档可零差异对拍）**：`ActivityUnlockSiracusaArea`、`ActivityLikeOperaComment`、`ActivityTechTreeActive`、`ActivityTreasureGain` 共 4 枚。只读 `siracusaMap` / `deepSea` 顶层分区，在 `evaluate()` 加分支即可，不需要事件、WAL 或新端点。
2. **P1（复用现有战报统计管线）**：`ActivityKilledTotal`、`ActivityBattleHeal`、`ActivityCutTree`、`ActivityConfinementTotal`、`ActivityPassStageWithSimpleTokenCountMore`、`Act25SideSimpleEventAtLeast` + 矢量突破 4 个 `ActVecBreakV2*`（SimpleEvent/LevelSimpleEvent/EnemyKilled/SkillUsed），共 10 模板 / 18 枚。战斗结算已解析 `enemyStats` 与 `extraBattleInfo`，缺的是累计计数器键与 `totalHeal` 透传。
3. **P2（口径/补落盘件）**：`ActivityFinishCharCardTask`（存档两种计数口径分别得 7/10，正好对应两枚官服 val，需裁决「按 `taskRing.state==3` 计数 + 已达成后冻结 val」）、`ActVecBreakV2PassStageBeforeTime`（缺首通时间戳）、`ActVecBreakV2PassStageWithBuff`（缺逐关 buff 快照）、`ActivityHoldTaichi`（部署计数键语义待实测）。
4. **相邻活动勋章里 2 个可回算**：`CharmUnlock`（`charm.charms` 48/48 零差异）、`GainCarAccessories`（`car.accessories` 34 件；官服 val 是事件时点 20/30，回算会超目标，达成状态一致）。
5. **P3（46 模板 / 81 枚）不要在本层做桩**：全部卡在未实现的活动玩法路由（多人 12、卫戍 5、小游戏 6、活动商店/剧情 14、生息/尖灭 6、里程碑 2、主线玩法 1），必须等活动切片把状态写进 `activity.*`/`sandboxPerm` 后才能回算。

## 2. 数据与口径

### 2.1 内容包与真实档

| 项 | 数值 | 说明 |
| --- | --- | --- |
| 勋章总数 / 有 `Template` | 1679 / 1599 | 空模板 80 枚 = 集齐章（已支持，见 `activity-medal-spec.md`） |
| 不同 `Template` | 174 | roadmap 写 175，当前内容包实测 174 |
| 引擎已支持模板 | 56 个 / 覆盖 1344 枚（+集齐章 80 = 1424，84.8%） | `medal_progress.rs` 三处 match 分支 |
| 未支持：有模板 | 118 模板 / **255 枚** / 真实档已达成 108 | 见 §1.1 分解 |
| 真实档 `medal.medals` | 1190 条，`fts>0` 694 条 | 军衔页实际条目数少于表总数 |
| 真实档活动分区 | 52 个 type 仅 5 个非空 | `LOGIN_ONLY`、`TYPE_ACT9D0`(act40side)、`PRAY_ONLY`、`APRIL_FOOL`、`BLESS_ONLY`；多数活动玩法状态在活动结束后被清空 |

§2.1 的关键含义：**真实档对多数活动模板没有 oracle**（活动分区已空，只剩勋章 val 冻结值）。因此只有「存档型 store」（`siracusaMap` / `deepSea` / `car` / `charm`）能直接做「真实档零差异」对拍；事件族必须自造种子 + 构造战报。

### 2.2 与 `medal-template-roadmap.md` 的口径差异（[统计]）

- roadmap 的「未支持 166 枚 / 117 模板」「活动 120 枚 / 40 达成」是更早切片按当时 match 分支的估算；以现内容包精确 join：未支持 **255 枚 / 118 模板**，`Act*`/`Activity*` **109 枚 / 36 达成**（若把相邻 9 个非前缀 activityMedal 也算入则 148 / 47）。
- 差异不影响优先级判断，但后续文档引用数字请以本文件 §1.1 为准（或重跑 §10 脚本）。

### 2.3 参考实现的用途（仅作线索）

参考实现对 73 个活动模板全部有 handler（`activity.ts` 57、`sandbox.ts` 23、`roguelike.ts` 19、`stage.ts` 36、`growth.ts` 21、`crisis.ts` 10）。三种风格：
- 纯回算读存档（如 siracusa/deepSea/`activity.TYPE_ACTxx`）；
- 事件驱动（`val += 1` 或读 battle payload 的 `extraBattleInfo`/`enemyStats`/`stageStat`）；
- 日期占位（`moment().diff(registerTs, days)`，用于尚未接玩法真实状态的模板，如 `ActivityAct38d1*`、`ActivityFinishCharCardTask`、`ActivityHoldTaichi`、`ActivityCasimirReadNews`、`ActivityReachPrestigeLevel`）。占位 handler 不能作为放行依据。

## 3. 逐模板判定总表

### 3.1 可回算（6 模板 / 8 枚 / 6 枚已达成）

口径：只用当前存档已有字段，不依赖新事件、不需要活动路由写盘。

| 模板 | 枚/达成 | 活动 | 存档数据源与回算方式 | 关键参数 | 真实档 val | 落点 |
| --- | --- | --- | --- | --- | --- | --- |
| `ActivityUnlockSiracusaArea` | 1/1 | — | `siracusaMap.area`：清单内 area_* 值 > 0 计数（真实档 9/9=1） | `[区域清单; 9]` | `[[9,9]]` | P0；目标 9，回算 9 → 零差异 |
| `ActivityLikeOperaComment` | 1/1 | — | `siracusaMap.opera.like`：键数（真实档 10） | `[10]` | `[[10,10]]` | P0；零差异 |
| `ActivityTechTreeActive` | 1/1 | — | `deepSea.techTrees`：与清单求交（真实档 5/5） | `[tech_1..tech_5; 5]` | `[[5,5]]` | P0；零差异 |
| `ActivityTreasureGain` | 1/1 | — | `deepSea.treasures`：清单去 `_rep` 后缀后求交（42 键 → 36/36） | `[36 个 *_rep 宝箱; 36]` | `[[36,36]]` | P0；_rep 归一后零差异 |
| `ActivityFinishCharCardTask` | 2/2 | — | `siracusaMap.card.*.taskRing`：口径二选一（全 task state==2 → 7；全 ring state==3 → 10） | `[7] / [10]` | `[[7,7]] / [[10,10]]` | P2；见 §4.1 口径裁决 |
| `ActVecBreakV2PassStageBeforeTime` | 2/0 | act1break(VEC_BREAK_V2)<br>act2break(VEC_BREAK_V2) | `dungeon.stages.<id>.state >= 3` 计数；缺首通时间戳 → 无法验 param[3] 截止 | `[actXbreak; 3; 12 关; deadline]` | `[]（0 达成）` | P2；近似或不点 |

### 3.2 需事件（12 模板 / 20 枚 / 5 枚已达成）

口径：需要战斗结算 payload 在活动窗口内累加（或单场判定）；数据源已在现有战报里，但必须先补事件计数器/判定分支。

| 模板 | 枚/达成 | 活动 | 战报数据源 | 关键参数 | 真实档 val | 优先级 |
| --- | --- | --- | --- | --- | --- | --- |
| `ActivityKilledTotal` | 3/1 | act48side(TYPE_ACT9D0)<br>act41sre(TYPE_ACT9D0)<br>act7sre(TYPE_ACT9D0) | `stats.enemyStats`（counterType=HP_ZERO）按敌人清单求和 | `[活动; 敌人清单; 目标]` | `[[101,100]]` | P1；累计计数器 |
| `ActivityBattleHeal` | 1/0 | act48side(TYPE_ACT9D0) | `stats.totalHeal`（战报顶层数值） | `[活动; 500000]` | `[]` | P1；需给 BattleMedalStats 加字段 |
| `ActivityConfinementTotal` | 1/0 | act8sre(TYPE_ACT9D0) | `stats.extraBattleInfo` 键名含 `trap_025_prison` 的计数 | `[act8sre; trap_025_prison; 50]` | `[]` | P1；累计计数器 |
| `ActivityCutTree` | 1/0 | act6sre(TYPE_ACT9D0) | `stats.extraBattleInfo` 键名含 `trap_016_peon` 的计数 | `[act6sre; trap_016_peon; 50]` | `[]` | P1；累计计数器 |
| `ActivityPassStageWithSimpleTokenCountMore` | 2/2 | act35sre(TYPE_ACT35SIDE) | 单场：门槛 ≥3、指定关、`extraBattleInfo` 含 `eliminate` ≥40 | `[活动; 3; act35side_ex01; eliminate; 40]` | `[[1,1]]` | P1；达成型 Flag |
| `Act25SideSimpleEventAtLeast` | 1/1 | act25sre(TYPE_ACT25SIDE) | `extraBattleInfo` 中 `gravity_change` 累计 | `[act25sre; gravity_change; 30]` | `[[30,30]]` | P1；累计计数器 |
| `ActVecBreakV2SimpleEventAtLeast` | 3/0 | act3break(VEC_BREAK_V2)<br>act2break(VEC_BREAK_V2)<br>act1break(VEC_BREAK_V2) | `extraBattleInfo` 中 `etouch_abnormal_hit` 累计 | `[act3break; 1; etouch_abnormal_hit; 5]` | `[]` | P1；累计计数器 |
| `ActVecBreakV2LevelSimpleEventAtLeast` | 4/0 | act3break(VEC_BREAK_V2)<br>act2break(VEC_BREAK_V2) | 单场：指定关 + `trap_tchray_built` ≥1 | `[act3break; 3; act3break_07; trap_tchray_built; 1]` | `[]` | P1；达成型 Flag |
| `ActVecBreakV2PassStageWithEnemyKilled` | 1/0 | — | 单场：`enemyStats` 中 enemyId 的 FALLDOWN 计数 ≥3 | `[act1break_02; enemy_1327_cbrokt; FALLDOWN; 3]` | `[]` | P1；达成型 Flag |
| `ActVecBreakV2PassStageWithSkillUsed` | 1/0 | — | 单场：`extraBattleInfo` 中 `sktok_trbox_1` 计数 ≥3（语义为开宝箱，键名待实测） | `[act1break_07; sktok_trbox_1; 3]` | `[]` | P2；键名待验证 |
| `ActVecBreakV2PassStageWithBuff` | 1/0 | — | 需逐关通关时的 activatedBuff 快照；现只存赛季最新 activatedBuff | `[3; 12 关; 12; 8 个 buff]` | `[]` | P3；需补落盘 |
| `ActivityHoldTaichi` | 1/1 | act9sre(TYPE_ACT9D0) | `stats.charStats`（SPAWN/部署类计数）语义待实测；参考实现日期占位 | `[act9sre; 150]` | `[[300,300]]` | P3；待实测 |

### 3.3 无数据源（46 模板 / 81 枚 / 25 枚已达成）

口径：既无当前存档字段，也无现有事件源；根因都是对应活动玩法路由未实现（无法产生数据）。

| 模板 | 枚/达成 | 活动(类型) | GetMethod 摘要 | 无数据源原因 |
| --- | --- | --- | --- | --- |
| `ActMultiV3StageStar` | 6/0 | act2multi(MULTIPLAY_V3)<br>act1multi(MULTIPLAY_V3) | 促融共竞#2活动期间，以3枚嘉奖印章完成3次[常规项目·初级赛] | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `ActivityAutoChessPassGame` | 5/2 | act2autochess(DEFAULT)<br>act1autochess(DEFAULT)<br>act1vautochess(AUTOCHESS_VERIFY1) | 卫戍协议:盟约下半期活动期间，通关1次[险境模拟] | 卫戍协议路由未实现 |
| `ActMultiV3GainTitle` | 4/0 | act2multi(MULTIPLAY_V3)<br>act1multi(MULTIPLAY_V3) | 促融共竞#2活动期间，累计获得20个称号 | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `ActivityEnemyDuelRank` | 3/0 | act3enemyduel(ENEMY_DUEL)<br>act2enemyduel(ENEMY_DUEL)<br>act1enemyduel(ENEMY_DUEL) | 争锋频道：绿藤城活动期间，在任意模式中获得1次前三名 | 已接入[争锋频道单人与多人结算](../design.md#限时活动) |
| `ActivityMilestonePoint` | 3/2 | act44sre(TYPE_ACT44SIDE)<br>act2vmulti(MULTIPLAY_VERIFY2)<br>act27sre(TYPE_ACT27SIDE) | 在[相谈室·御影]中，获取87500个“宝物袋” | 相谈室·御影和汐斯塔风情街在营业结算时推进。罗德岛促融共竞按已累计的参赛纪念推进。 |
| `ActMultiplayVerify2PassStageWithScore` | 3/3 | act2vmulti(MULTIPLAY_VERIFY2) | 促融共竞活动期间，在常规项目初级赛中，任一比赛表现评级达到3枚嘉奖印章 | 按指定关卡的最高成绩统计达标关数，含高级赛镀层。 |
| `Act55sideNewspaperScore` | 2/0 | act55side(69) | 《求真报》销量达到 4000，镀层要求 5000 | 已接入[战时新闻委员会印刷结算](../design.md#9-规则层) |
| `Act1ArcadeCollectAllBadge` | 2/1 | act1museum(ARCADE)<br>act1arcade(ARCADE) | 活动期间解锁秘籍打印卡中的全部名人堂珐琅 | 已实现，见[视相博物馆规则与存档](../design.md#9-规则层) |
| `Act1FootballScores` | 2/0 | act1football(ACT_FOOTBALL) | 阵地足球锦标活动期间，5 关及 8 关最高净胜球达到 3（不包含教学关） | 已实现，见[阵地足球锦标](../design.md#阵地足球锦标) |
| `ActivityAutoChessPassWithBandAccumulative` | 2/0 | act2autochess(DEFAULT) | 卫戍协议:盟约下半期活动期间，以5种不同的策略通关过任意模拟（不包含入门协议） | 卫戍协议路由未实现 |
| `ActivityAutoChessBandBadgeCount` | 2/0 | act1autochess(DEFAULT) | 卫戍协议:盟约活动期间，累计1个策略在任意模拟下通关3次（不包含入门协议） | 卫戍协议路由未实现 |
| `ActMultiV3TotalStar` | 2/0 | act2multi(MULTIPLAY_V3)<br>act1multi(MULTIPLAY_V3) | 促融共竞#2活动期间，[常规项目]累计获得50枚嘉奖印章 | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `ActMultiV3CommitAlbum` | 2/0 | act2multi(MULTIPLAY_V3)<br>act1multi(MULTIPLAY_V3) | 促融共竞#2活动期间，提交2套照片 | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `Act1HalfidleUpgradeChar` | 2/0 | act1vhalfidle(HALFIDLE_VERIFY1) | 次生预案活动期间，使战备中的8名干员达到2级精英职称 | 次生预案路由未实现 |
| `Act42sideUnlockGunCnt` | 2/0 | act42sre(TYPE_ACT42SIDE) | 完成制铳师之夜指定数量客户的全部订单并领取奖励 | 已接入，见[众生行记活动规则](../design.md#限时活动) |
| `Act38SideCompletePuzzle` | 2/2 | act38side、act38sre（TYPE_ACT38SIDE） | 完成烟花筹委会委托 2 次，镀层 5 次 | 委托按期独立，首开与复刻各自完成数可满足共享勋章。两期集市门槛为 4000／2400，气球为 200／150。狂欢盛放要求三星通关 PV-SP-1 和战报 `SIMPLE,firework_animal_4,carnival`。依据为 [2024 首开内容表](https://github.com/Kengxxiao/ArknightsGameData/blob/1eeec77077b053b538407ed1aa16073c3458ca48/zh_CN/gamedata/excel/medal_table.json#L12086-L12369)、现行复刻内容表与 PC 客户端 `LOG_CARNIVAL`。 |
| `Act35SideFinishCarving` | 2/2 | act35sre(TYPE_ACT35SIDE) | 达到 2 门课程结课，镀层要求 6 门 | 已接入课程结算，见[规则层设计](../design.md#9-规则层) |
| `Act29SideSyncthesizeMelody` | 2/2 | act29sre(TYPE_ACT29SIDE) | 在[循心觅迹]中累计解锁10种不同的情绪映相 | 已接入[循心觅迹](../design.md#9-规则层) |
| `Act42D0UnlockArea` | 2/2 | act42d0(TYPE_ACT42D0) | 纷争演绎活动期间，解锁拟构战场中的 A 区和 S 区 | 已接入[纷争演绎](../design.md#限时活动)的区域解锁结算 |
| `Act42D0FinishChallenge` | 2/0 | act42d0(TYPE_ACT42D0) | 纷争演绎活动期间，完成创伤干预内 3 个作战，镀层要求 5 个 | 已接入[纷争演绎](../design.md#限时活动)的波次结算，按完成全部目标的不同关卡累计 |
| `Act25SideFinInvestigation` | 2/2 | 首开与复刻分别结算 | 领取 2／4 个区域最后一份委托的奖励 | [孤星专项调查](../design.md#9-规则层)保存当前期次的委托领奖状态，领奖后立即结算 |
| `ActivityReachPrestigeLevel` | 2/0 | act13sre(TYPE_ACT13SIDE) | 长夜临光活动期间，三大阵营中的任意阵营的声望到达[尊敬] | 已接入[长夜临光](../design.md#限时活动)的阵营声望，三个阵营均达标时结算镀层 |
| `ActivitySandboxCreateItem` | 2/2 | act1sandbox(DEFAULT) | 生息演算：沙中之火活动期间，累计制作60个食品 | 生息演算数据在 sandboxPerm（仅空模板）；rlv2/sbv 路由未实现 |
| `Act55sideCompleteAllNewspaper` | 1/0 | act55side(69) | 完成五份报纸的组版发布 | 已接入[战时新闻委员会印刷结算](../design.md#9-规则层) |
| `ActivityArkhubPixelCollect` | 1/0 | act1arkhub(ARK_HUB) | 从任意途径收集到4幅画像 | 奇象巡展路由未实现 |
| `ActivityArkhubCreatureCollect` | 1/0 | act1arkhub(ARK_HUB) | 收录10种不同的奇象生物数据 | 奇象巡展路由未实现 |
| `ActivityAutoChessPassWithBondAccumulative` | 1/0 | act2autochess(DEFAULT) | 卫戍协议:盟约下半期活动期间，累计使用过8种不同的盟约通关过任意模拟 | 卫戍协议路由未实现 |
| `Act46sidePassMonopolyStage` | 1/0 | 首开与复刻分别计数 | 在喀兰贸易技术研发部中累计通关 8 次可重建区域 | 已接入[雪山降临1101](../design.md#限时活动)重建结算，成功后推进当期进度 |
| `ActMultiV3StageDefenceDamage` | 1/0 | act2multi(MULTIPLAY_V3) | 促融共竞#2活动期间，在堡垒守御中与2个不同的试炼丰碑发生过战斗 | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `ActMultiV3CompleteSimpleEvent` | 1/0 | act2multi(MULTIPLAY_V3) | 促融共竞#2活动期间，在障碍漂航中通关时漂流艇上有2个物资浮板 | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `ActMultiV3DefenceWave` | 1/0 | act1multi(MULTIPLAY_V3) | 促融共竞#1活动期间，在堡垒守御中，累计抵御20个波次 | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `ActMultiV3FootballGoal` | 1/0 | act1multi(MULTIPLAY_V3) | 促融共竞#1活动期间，在阵地足球中，进球总数量达到20个 | 已接入[促融共竞赛季进度与联机结算](../design.md#限时活动) |
| `ActivityAutoChessCharChessUpgrade` | 1/0 | act1vautochess(AUTOCHESS_VERIFY1) | 卫戍协议活动期间，累计晋级50次干员 | 卫戍协议路由未实现 |
| `ActMultiplayVerify2StageTotalScore` | 1/1 | act2vmulti(MULTIPLAY_VERIFY2) | 促融共竞活动期间，常规项目总嘉奖印章达到21枚 | 汇总指定关卡各自的最高嘉奖印章数。 |
| `Act29SideInvestigateDailyNPC` | 1/0 | act29sre(TYPE_ACT29SIDE) | 崔林特尔梅之金活动期间，在[循心觅迹]中累计完成10个例行查访 | 已接入[循心觅迹](../design.md#9-规则层) |
| `Act42D0UseAssistPassStage` | 1/0 | act42d0(TYPE_ACT42D0) | 纷争演绎活动期间，使用助战完成任意关卡不小于5次 | 已接入[纷争演绎](../design.md#限时活动)的通关结算，助战取开战凭证 |
| `ActivityAct38d1DimScoreTotal` | 1/0 | act38d1(DEFAULT) | 在尖灭测试作战中，圣所判定的最高评分总分达到600分 | 尖灭测试无路由；参考实现为日期占位 |
| `ActivityAct38d1DimScoreSome` | 1/0 | act38d1(DEFAULT) | 在尖灭测试作战中，圣所判定的六项分数历史最高分均达到100分 | 尖灭测试无路由；参考实现为日期占位 |
| `ActivityAct38d1UnlockNodeSome` | 1/0 | act38d1(DEFAULT) | 在尖灭测试作战中，激活全部三个测试地块 | 尖灭测试无路由；参考实现为日期占位 |
| `ActivityAct38d1UseAssist` | 1/0 | act38d1(DEFAULT) | 在尖灭测试作战中，使用助战并通关任意测试不小于5次 | 尖灭测试无路由；参考实现为日期占位 |
| `ActivityCostAgenda` | 1/0 | act13sre(TYPE_ACT13SIDE) | 长夜临光活动期间，在[博士的办公桌]中累计消耗20次议程提案完成每日事务 | 已接入[长夜临光](../design.md#限时活动)的每日事务提交，按实际消耗的议程提案累计 |
| `ActivityMilestoneReward` | 1/1 | act12side / act12sre | 收集荣誉陈列区全部照片 | 按对应版本的照片里程碑领取记录结算 |
| `ActivityCharmRecycleReward` | 1/1 | act12side / act12sre | 在回收柜台获得埃内斯托的礼物 | 按实发礼物计数，首开 10 次、复刻 5 次 |
| `ActivityCasimirReadNews` | 1/1 | act13d5 / act7sre (TYPE_ACT9D0) | 阅读玛莉娅·临光活动中的15条新闻 | 已接入[玛莉娅·临光新闻进度](../design.md#限时活动) |
| `ActivitySandboxAchieveEnding` | 1/1 | act1sandbox(DEFAULT) | 生息演算：沙中之火活动期间，累计达成1次胜利结局 | 生息演算数据在 sandboxPerm（仅空模板）；rlv2/sbv 路由未实现 |
| `ActivityArkhubAlterCollect` | 1/0 | act1arkhub(ARK_HUB) | 收录10种不同的奇象生物数据，并且至少收录1只亚种版本奇象生物数据 | 奇象巡展路由未实现 |

## 4. 可回算族细节与最小落点

### 4.1 `siracusaMap`（3 模板）

- **[统计]** `siracusaMap` 8517 B：`area` 9 个区域全部 =1；`opera.total=10 / release=5 / like` 键数 10；`card` 10 个角色。
- **[统计]** `card.*.taskRing` 结构：每个角色多条 ring，每条 ring 含若干 task（`state` 1/2）+ ring `state`。当前 10 个角色的所有 ring `state` 全为 3；按「每个 task 的 state==2」计，10 人中 7 人全完成（`char_card_Texas` 15/16、`char_card_Leontuzzo` 14/15、`char_card_Ben` 3/4，其余 7 人全完成）。
- **[统计]** 官服 val：`ActivityUnlockSiracusaArea` = `[[9,9]]`（fts 1667566576）、`ActivityLikeOperaComment` = `[[10,10]]`、`ActivityFinishCharCardTask` 两枚分别 `[[7,7]]`（fts 1668467868）与 `[[10,10]]`（fts 1668468303，相差 7 分钟）。
- **[推断/裁决]** 两枚卡片任务章分别达到 7 与 10，说明官方口径不是「纯静态任务完成数」（静态只能得 7，第二枚不可能 10）：更可能是「每完成一名角色的待办事项 +1」的事件累加，存档只剩最终 card 状态；参考实现是日期占位（[读码]，无帮助）。
- **建议口径**：进度 = 角色 `taskRing` 全部 `state==3` 的人数（当前 10）；对这两枚「`fts>0` 已达成后不覆盖 val」做 3 行特判（保留官服冻结值 7/7、10/10）。若不做特判，首枚会被回算成 `[[10,7]]`（超目标、达成状态仍正确但破坏真实档零差异）。
- **落点**：`medal_progress.rs:952 evaluate()` 新增模板分支，读 `state.get(&["siracusaMap", "area"|"opera"|"card"])`；`PlayerState::get` 支持任意顶层分区（`dtnext-state/src/lib.rs:427`），不需要改 state 层。target 取 `unlockParam` 最后一/首字段（area/like/card 的形状见 §3.1）。

### 4.2 `deepSea`（2 模板）

- **[统计]** `deepSea` 11 KB：`techTrees` 5 键（tech_1..tech_5）、`treasures` 42 键。
- `ActivityTechTreeActive`：清单 5 个 tech id 全命中，官服 `[[5,5]]` → 零差异。
- `ActivityTreasureGain`：勋章清单 36 项全部带 `_rep` 后缀，而存档键不带；**清单项去掉 `_rep` 后与 `treasures` 键求交 = 36/36**，官服 `[[36,36]]` → 零差异。存档另 6 键不在清单（升级/额外宝箱），不影响。
- **落点**：同 §4.1，`evaluate()` 加 2 分支；treasure 先做 `trim_end_matches("_rep")` 归一。

### 4.3 `car` / `charm`（相邻 2 模板）

- `GainCarAccessories`：`car.accessories` 34 键，与 34 项清单全命中（交集 34）；官服两枚 val `[[20,20]]`、`[[30,30]]`（目标是 20/30）。回算 34 会写 `[[34,20]]`/`[[34,30]]`；引擎明确「进度不夹到目标」（`medal_progress.rs:1814`），因此与官服 val 有差、但达成状态一致。若要零差异，套用 §4.1 的「`fts>0` 冻结 val」策略。
- `CharmUnlock`：`charm.charms` 48 键 = 清单 48 项全命中，官服 `[[48,48]]` → 零差异

### 4.4 `ActVecBreakV2PassStageBeforeTime`（近似）

- **[读码]** 参数 `[活动, 门槛(3), 关卡清单, deadline]`；可读 `dungeon.stages.<id>.state >= 3` 计完成数。真实档两枚均 0 达成（act1break / act2break），无 oracle。
- **[读码]** 存档 stage 条目没有首通时间戳（字段见 `battle.rs:291 default_stage_state`：`stageId/completeTimes/startTimes/practiceTimes/state/hasBattleReplay/noCostCnt`），因此 **deadline 无法验真**；参考实现同样只数关卡、忽略 deadline。
- **建议**：`now <= deadline` 时直接回算完成数；`now > deadline` 且无持久化首通时间时，保守不点亮（或按完成数点亮，二选一需产品口径）。要精确判定需在 `vec_break::offense_milestone`（`vec_break.rs:751`）首次通关时把 `passTs[stageId]` 写进 `activity.VEC_BREAK_V2.<season>`，并让 WAL op205 payload 能重放该字段。P2。

### 4.5 实施与验证（P0）

- 最小改动：只在 `medal_progress.rs:952 evaluate()` 加 6 个分支；`refresh_medals`（:1723）负责写 `val/fts`；无 WAL、无端点/契约改动、无 `#[cfg(test)]`。
- 性能：refresh 单次遍历约百枚勋章，直接 `state.get` 即可；若嫌重复解析可仿 `Ctx.activity_windows`（:196）加缓存。
- 注意 `current.is_none() && progress < target` 时不建条目（:1819），所以导入真实档不会凭空补出半程 0 进度；fresh minimal save（无这些分区）也不会误点亮。
- 验收：① 真实档 seed refresh 两次，A 族 4 枚 val/fts 与官服零差异；② car/charm 记录差异（若冻结则零差异）；③ 最小档不 panic、不新增条目；④ 二次 refresh 幂等。

## 5. 需事件族细节与最小落点

### 5.1 战报 payload 可用字段（[实测] `battledata.json` + [读码]）

- `battleData.stats` 共 31 键；本族可用：
  - `enemyStats`：数组，行形如 `{"Key":{"enemyId":"enemy_1007_slime","counterType":"ENCOUNTER|HP_ZERO|FALLDOWN|…","isInvalidKilled":0},"Value":N}`；
  - `extraBattleInfo`：map，键是复合键（实测 `KILL_COUNT,char_4123_ela`），值是计数；
  - `charStats`：`{"Key":{"charId","counterType":"SPAWN"},"Value":N}`（部署/生成类计数候选）；
  - 顶层 `killedEnemiesCnt`、`totalHeal`、`totalDamage`、`beginTs/endTs`。
- 本仓当前只把 `enemyStats` 与 `extraBattleInfo` 转成 `BattleMedalStats`（`battle.rs:1320 battle_stats_payload`、`:1627-1641` 调 `record_battle_stats`；结构见 `medal_progress.rs:1919`）。`totalHeal` 与 `charStats` 已在 stats 里但未透传，需小改。

### 5.2 12 个模板的判定方式

| 模板 | 语义 | 判定（建议） |
| --- | --- | --- |
| `ActivityKilledTotal` | 活动中累计击杀清单内敌人 N | 累计：`enemyStats` 按 enemyId 过滤、取 `counterType==HP_ZERO` 求和（不要混入 ENCOUNTER，会双计）；窗口 = 本场 stage 所属活动 == param[0] |
| `ActivityBattleHeal` | 活动中累计治疗量 N | 累计：`stats.totalHeal`；窗口同活动 |
| `ActivityCutTree` / `ActivityConfinementTotal` | 累计清理/禁锢 N 次 | 累计：`extraBattleInfo` 键名含 trap id 的计数（复用 `battle_info_stat`，语义同已支持 `PassStageWithCutTree`） |
| `ActivityPassStageWithSimpleTokenCountMore` | 3 星完成指定关且单场消除 N 块结晶 | 单场 Flag：complete_state>=param[1]、stage 在清单、`battle_info_stat(param[3])>=param[4]`；官服 val `[[1,1]]` |
| `Act25SideSimpleEventAtLeast` | 活动期间累计触发 N 次重力变化 | 累计：`battle_info_stat("gravity_change")` 求和；官服 `[[30,30]]` |
| `ActVecBreakV2SimpleEventAtLeast` | 对指定敌人施加异常状态累计 N 次 | 累计：`battle_info_stat(param[2])` 求和（param 形状 `[活动, 1, stat, 目标]`，param[1] 含义待核） |
| `ActVecBreakV2LevelSimpleEventAtLeast` | 3 星通关指定关且至少使用 1 次某装置 | 单场 Flag：关/门槛/统计 >= 目标 |
| `ActVecBreakV2PassStageWithEnemyKilled` | 通关指定关且使某敌人 FALLDOWN N 次 | 单场 Flag：`enemy_stat_row(enemy, "FALLDOWN") >= param[3]` |
| `ActVecBreakV2PassStageWithSkillUsed` | 通关 VEC-07 且开取所有宝箱 | 单场 Flag：`battle_info_stat("sktok_trbox_1") >= 目标`（键名待实测，模板名与 getMethod 不符） |
| `ActVecBreakV2PassStageWithBuff` | 完成全部核心关且仅携带某日期前开放的补给 | 需逐关通关时的 buff 快照；当前只有赛季最新 `activatedBuff` → 见 §5.4 |
| `ActivityHoldTaichi` | 累计在晦明之印部署 N 次我方单位 | `charStats` SPAWN/部署计数语义待实测；官服 val `[[300,300]]`（超目标样本） |

### 5.3 代码落点（[读码] 行号为本文件写作时）

- `BattleMedalStats`（`medal_progress.rs:1919`）加 `total_heal: i64`（或直接持有 `stats: &Value`）；`battle_stats_payload`（`battle.rs:1320`）返回 `totalHeal`，`battle.rs:1627` 传入。
- `counter_key`（:538）加键：`ActivityKilledTotal|{activity}`、`ActivityBattleHeal|{activity}`、`ActivityCutTree|{activity}|{stat}`、`ActivityConfinementTotal|{activity}|{stat}`、`Act25SideSimpleEventAtLeast|{activity}|{stat}`、`ActVecBreakV2SimpleEventAtLeast|{activity}|{stat}`。
- `CUMULATIVE_BATTLE_TEMPLATES`（:1912）、`cumulative_target`（:2276）、`cumulative_battle_delta`（:2299）加对应分支；refresh 侧在 `evaluate_progress`（:1249）加 `counter_progress(...)` 分支。
- 单场 Flag：`battle_template_done`（:2121）加分支；官方 val 为 `[[1,1]]` 的模板加入 `battle_template_writes_val`（:2089）。
- `record_battle_stats`（:2346）已有「单场达成 + 累计计数 + vals 冻结」框架，新模板只要返回 `achieved/counters/vals` 即自动进入 WAL `OP_MEDAL_BATTLE_ACHIEVE=210`（`persist.rs:1205`；shard 记录 `lib.rs:4583`；重放 `lib.rs:12636-12701`，`apply_battle_medal_vals` :12701）→ 崩溃重放无需新代码。
- 活动窗口：`stage_activity_id`（:712）、`activity_window`（:723）、`in_activity_window`（:732）；活动关卡->activity 反查用 `activity_table.BasicInfo`，不要依赖存档 `activity` 分区（多数为空）。

### 5.4 两个特殊件

- **`ActVecBreakV2PassStageWithBuff`**：语义（getMethod 原文）：完成[核心突破]内全部关卡，且通关时仅携带 **2026.10.06 16:00:00 前**开放的战备补给（参数形状 `[门槛, 关卡清单, 12, rune 清单]`）。目前 `activity.VEC_BREAK_V2.<season>.activatedBuff` 只存最新列表（`vec_break.rs:448-464` `change_buff`），没有逐关快照；须在 `offense_milestone`（:751）首次通关时写 `passStage[stageId] = {ts, buff}`（并让 WAL op205 重放该字段），之后才能判。P2。
- **`ActivityHoldTaichi`**：先打一场活动关抓战报，确认 `charStats` 的部署计数键与「晦明之印」的关联，再决定是否能做；否则按无源记录。P2。

### 5.5 「墟」蚀刻章（简中首开与复刻）

首开（2025 年 8 月）与复刻（2026 年 8 月）共用 `medal_activity_44side_*`。现行简中包的 `medal_table.MedalList` 记录复刻参数，首开门槛已与首开英文 `medal_table` 交叉核对。各期日期与关卡归属以简中 `activity_table.BasicInfo` 和关卡表为准。复刻沿用关卡 ID，御机便览与相谈室营业进度按期重置。复刻公告确认此前已满足调整后条件的玩家可在登录时获得相应蚀刻章。[首开公告](https://ak.hypergryph.com/news/6277)、[复刻公告](https://ak.hypergryph.com/news/7369)、[PRTS 首开](https://prts.wiki/w/%E5%A2%9F?oldid=447041)、[PRTS 复刻](https://prts.wiki/w/%E5%A2%9F2026?oldid=447042)

| 章后缀 | 首开 / 复刻 | 结算条件 |
| --- | --- | --- |
| `02` | 当期兑换期截止 | 获得松桐 |
| `03` | 4000 / 2400 | 特典中古市场消耗艺人见面抽选券，分别统计两期商店，复刻评估首开或复刻独立累计是否达标 |
| `04` | 28 / 28 | 当期御机便览全部任务已领奖 |
| `05` | 175000 / 87500 | 相谈室日结算累计宝物袋 |
| `06` | 20 / 20 | 累计主动激活天命来袭，统计事件 `pckstp_manual_active` |
| `07`–`09` | 8 / 8、8 / 8、4 / 4 | 不夜街区三星通关、锻冶旧迹突袭、绝缘石阶突袭，匹配勋章表列出的关卡 ID |
| `10`、`105` | 30 / 15、50 / 25 | 用某种天命摧毁尚未解压的压力舒缓帮手，统计事件 `trap_boxnma_killed`，排除 `act44side_tr02` 和 `act44side_sp01` 至 `sp03` |
| `01` | 集齐 `02`–`10` | 复用集齐章结算 |

战斗章按开战时间限定当期战斗窗口。战斗累计取 `extraBattleInfo` 中的精确事件名或 `SIMPLE,<主体>,<事件>`，计数和勋章进度随战斗结果一并写入 WAL。两期使用同一统计键保留已累计的战斗进度，复刻登录按降低的门槛回算。失败战报缺少官服对拍，当前沿用通用的成功结算条件。

## 6. `rlv2` / `sbv`（单列：39 模板 / 89 枚 / 53 枚已达成）

**单列原因**：这批勋章读取集成战略（`Rlv2*`）与生息演算（`Sbv2*`/`Sbv3*`）的玩法状态，不属于 §3 的活动族。本次调研未逐端点核对写入路径；不能据此断定未实现。具体路由见[端点契约](../../contracts/endpoints.json)，勋章回算见[规则实现](../../crates/dtnext-rules/src/progression/medal_progress.rs)。

**数据落点（[统计]）**：真实档 `save.rlv2` 约 129 KB，含 `outer`（按主题的静态记录，如 `bank.current/record=430`、`bp.point=55000`、`ending` 收集）、`current`（当前局状态）、`pinned`（当前锁定主题，真实档为 `rogue_4`）。参考实现 `roguelike.ts`（19 个 handler）与 `sandbox.ts`（23 个）可作语义线索，但同样依赖其自身玩法写盘。

| 模板 | 枚 | 已达成 |
| --- | --- | --- |
| `Rlv2EndingWithModeGrade` | 10 | 6 |
| `Rlv2BpLevel` | 6 | 4 |
| `Rlv2CollectRelic` | 6 | 4 |
| `Rlv2EndingCollect` | 6 | 4 |
| `Rlv2GetTeamReward` | 6 | 4 |
| `Rlv2PassZone` | 6 | 4 |
| `Rlv2Recruit` | 6 | 4 |
| `Rlv2FinishBattleWithSpecChar` | 4 | 4 |
| `Rlv2PassNode` | 4 | 4 |
| `Rlv2UnlockBand` | 3 | 3 |
| `Rlv2PassNodeStrict` | 2 | 0 |
| `Sbv2KillBoss` | 2 | 2 |
| `Sbv3DungeonKillEnemyType` | 2 | 0 |
| `Rlv2CompleteNodeMission` | 1 | 1 |
| `Rlv2CopperDraw` | 1 | 0 |
| `Rlv2GainCapsule` | 1 | 1 |
| `Rlv2KillWeather` | 1 | 0 |
| `Rlv2MoveByScrap` | 1 | 0 |
| `Rlv2SpecialZoneEnter` | 1 | 0 |
| `Rlv2TotemResonance` | 1 | 1 |
| `Sbv2BattleFinishWithChar` | 1 | 0 |
| `Sbv2CatchAnimal` | 1 | 1 |
| `Sbv2FinishQuest` | 1 | 1 |
| `Sbv2PassRiftCount` | 1 | 1 |
| `Sbv2PassRiftLevel` | 1 | 0 |
| `Sbv2PlaceBuilding` | 1 | 1 |
| `Sbv2SurviveDays` | 1 | 0 |
| `Sbv2UnlockCook` | 1 | 1 |
| `Sbv2UnlockTech` | 1 | 1 |
| `Sbv2UpgradeBase` | 1 | 1 |
| `Sbv3BaseUpgrade` | 1 | 0 |
| `Sbv3BattleTaskCount` | 1 | 0 |
| `Sbv3ClearDebris` | 1 | 0 |
| `Sbv3DeployBuilding` | 1 | 0 |
| `Sbv3ElectricScore` | 1 | 0 |
| `Sbv3GainCookbook` | 1 | 0 |
| `Sbv3PassDungeon` | 1 | 0 |
| `Sbv3QuestFinish` | 1 | 0 |
| `Sbv3TechUnlock` | 1 | 0 |

**分族**：`Rlv2*` 18 模板 / 66 枚 / 44 达成；`Sbv2*` 11 / 12 / 9；`Sbv3*` 10 / 11 / 0（`Sbv3` 是「重启锚点」新玩法，真实档完全未达成）。另有 3 个非前缀肉鸽杂项（`CharEvolvePhase` 2/0、`PermUpgrade` 1/1、`UseAlchemy` 1/1）见 §7.2。

**建议**：独立切片，不塞进活动/沙盒勋章切片。顺序应为「先补 rlv2/sbv 路由与 `rlv2` 分区写盘 → 再按 `outer` 静态记录（BP 等级、结局图鉴、分队/藏品图鉴，可回算）与 `current` 局内事件（节点/战斗/招募，需事件）二次分解」。`Sbv3` 当前真实档 0 达成、缺 oracle，最后做。

## 7. 相邻与范围外

### 7.1 相邻 9 个非前缀 `activityMedal`（39 枚 / 11 达成）

| 模板 | 枚/达成 | 判定 | 说明 |
| --- | --- | --- | --- |
| `GainCarAccessories` | 2/2 | **可回算** | `car.accessories` 34 键与清单全命中；官服 val 为 20/30（事件时点），回算 34 会超目标但达成一致；见 §4.3 |
| `CharmUnlock` | 1/1 | **可回算** | `charm.charms` 48/48 与清单精确一致，官服 `[[48,48]]`；见 §4.3 |
| `CrisisUseAssist` | 12/5 | 需事件 | 危机合约「使用助战」标记；本仓危机战斗走 `crisis.rs` 自有内核，结算未接勋章事件 → 阻塞在危机切片 |
| `CrisisV2UseAssist` | 5/0 | 需事件 | 同上（危机 V2 内核） |
| `CrisisTempClearSome` | 12/0 | 无数据源 | 需「每日轮换任务全部领取」事件；本仓不写 `dailyTask` 状态（119 切片已判无源） |
| `PassStageWithReedResidue` | 3/0 | 无数据源 | 参考实现为占位；战报 `stats` 无对应键（119 切片结论） |
| `PassStageWithDeadInLess` | 2/2 | 无数据源 | 同上；真实档两枚已达成，保持冻结即可 |
| `PassStageWithoutBossShield` | 1/1 | 无数据源 | 同上；真实档已达成 |
| `ArkodcVarSeqAtLeast` | 1/0 | 已接入 | 按旅行小记存档的全区域解锁变量结算。见[活动实现](../design.md#9-规则层) |

### 7.2 其它残留 6 模板（18 枚 / 8 达成，超出活动/沙盒范围，不展开）

- 肉鸽杂项 3 模板 / 4 枚 / 2 达成：`CharEvolvePhase`（2/0）、`PermUpgrade`（1/1）、`UseAlchemy`（1/1）。
- `CharSkillCount` 7 枚 / 5 达成：成长族（技能等级/数量），属成长勋章切片候选，数据可从干员技能状态回算。
- `GainSixStarGroupPoint` 6 枚 / 0 达成：第 15 章「沙盘推演」玩法未实现，无源。
- `FullPotentialOverflow` 1 枚 / 1 达成：隐藏勋章，无数据源。

## 8. 优先级与最小落点

| 优先级 | 模板/枚/已达成 | 内容 | 改动面 | 验收 |
| --- | --- | --- | --- | --- |
| **P0** | 4 / 4 / 4 | `ActivityUnlockSiracusaArea`、`ActivityLikeOperaComment`、`ActivityTechTreeActive`、`ActivityTreasureGain` | 仅 `medal_progress.rs:952 evaluate()` 加 4 分支（约 30 行），不碰 WAL/端点/契约 | 真实档 seed 后 refresh：4 枚 val/fts 与官服零差异；二次 refresh 幂等；空分区 minimal 档不 panic、不误点亮 |
| **P0b** | 2 / 3 / 3 | 相邻 `CharmUnlock`（零差异）、`GainCarAccessories`（val 超目标，需裁决冻结策略） | 同 P0，`evaluate()` 再 2 分支 | `CharmUnlock` 零差异；`GainCarAccessories` 记录「val 34 vs 官服 20/30」差异并确认达成状态一致 |
| **P1** | 10 / 18 / 4 | 6 个战报累计/单场模板 + 4 个 `ActVecBreakV2*` 模板 | `BattleMedalStats` 加 `total_heal`；`battle_stats_payload` 透传；`counter_key`/`CUMULATIVE_BATTLE_TEMPLATES`/`cumulative_target`/`cumulative_battle_delta`/`battle_template_done` 加分支；复用 WAL 210 重放 | 自造战报种子每模板正反例（活动窗口内/外、达标/差 1、错敌人/错关卡）；真实档 3 枚可对拍（KilledTotal、PassStageSimpleToken、Act25SimpleEvent）；SIGKILL 重放 |
| **P2** | 4 / 6 / 3 | `ActivityFinishCharCardTask`（口径裁决）、`ActVecBreakV2PassStageBeforeTime`（deadline 近似）、`ActVecBreakV2PassStageWithBuff`（补逐关快照）、`ActivityHoldTaichi`（键语义实测） | 前两者仅 `evaluate()` 特判；Buff 需 `vec_break` 写 `passStage` 快照 + WAL op205 携带；Taichi 先实测再定 | 两枚官服卡片章 val 对拍 + 2 枚构造样本；Buff/Taichi 若放弃则降级为无源并记录 |
| **P3** | 46 / 81 / 25 | §3.3 的 46 个无数据源模板 | 不做，等活动切片补玩法路由/状态写盘 | 仅保留判定与阻塞族记录 |

**总覆盖**：P0+P0b+P1 落地后未支持枚数 255→230，新增可达 25 枚（4+3+18）；若 P2 也落地则 255→224，新增 31 枚。其中真实档可「零差异」对拍的是 P0 4 枚 + `CharmUnlock` 1 枚；`GainCarAccessories` 与卡片任务两枚需先裁决 val 冻结策略。剩余 46 模板 / 81 枚只能等玩法切片。

## 9. 风险与待决

1. **val 超目标口径**：引擎明确「进度不夹到目标」（`medal_progress.rs:1814` 注释），官服也保留 `[[101,100]]`、`[[300,300]]` 这类超目标 val。对 `GainCarAccessories`（34 vs 20/30）与 `ActivityFinishCharCardTask`（10 vs 7），要么接受「达成但 val 不同」，要么对 `fts>0` 的已达成勋章冻结 val。建议统一采用「已达成后不覆盖 val」的小策略，避免真实档刷新出现 val 差异；需 lead 拍板。
2. **战报计数双计**：`enemyStats` 同时含 `ENCOUNTER` 与 `HP_ZERO` 行；累计击杀必须选 `HP_ZERO`（或 `isInvalidKilled` 口径），不能整表求和，否则约 2 倍。`FALLDOWN`、`sktok_trbox_1`、`charStats.SPAWN`、`gravity_change` 等键名目前只有部分样本，实施前需再抓 1-2 场对应活动关战报确认。
3. **无 oracle**：需事件族 20 枚里 15 枚真实档 0 达成，只能自造种子/构造战报；对拍能力弱，验收以「正反例 + 幂等 + 重放」为主。
4. **活动窗口**：用 `activity_table.BasicInfo.StartTime/EndTime`，不要用 `rewardEndTime`（两者不同，奖励期晚于战斗期）；事件判定还应校验关卡所属活动 id，避免复刻活动串期。
5. **不要把空的 `activity.*` 当可回算来源**：真实档 52 个活动 type 只有 5 个非空，多数活动结束后清空；新写回算分支一律读顶层 store（siracusaMap/deepSea/car/charm），不读 `activity`。
6. **line 号漂移**：本文所有 `medal_progress.rs`/`battle.rs` 行号是 2026-11-11 现场读取值，实施时以符号名（`evaluate`/`counter_key` 等）定位。

## 10. 复核方法

- **数据**：`data/pkg/7b477ef3…/` 的 `medal_table.MedalList`、`activity_table.BasicInfo`（也可用 `D:/develop/DoctorateTs/data/excel/medal_table.json`、`activity_table.json`）；真实档 `D:/develop/DoctorateTs/data/user/databases/1.json`。
- **统计口径**：按 `MedalList[].Template` 分组，join 真实档 `medal.medals[].fts>0` 得已达成数；活动类型按 `activity_table.BasicInfo[id].type` 归并；`param` 数组直接取 `MedalList[].Param`。
- **本次中间产物**：`tmp/slice-medal-activity/rows.json`（118 个未支持模板逐条：count/achieved/type/params/ids/getMethod/rewards/samples/activityIds/valShapes）；`activity_rows_compact.json`（73 个 activityMedal 细化）；`tables.json`（§3 三张表数据）。
- **验收脚本要点**：seed 真实档→dev auth 登录/sync→refresh 两次→比对 `medal.medals` 中 A 族条目的 `val/fts`；最小档（删 `siracusaMap`/`deepSea` 分区）refresh 不得新增条目；事件族直接构造 `record_battle_stats` 的 `Value`（含 `enemyStats`/`extraBattleInfo`/`totalHeal`）跑正反例，不需要真实客户端。
- **复核可回算计数的特别注意**：`treasures` 清单项带 `_rep` 后缀，需 `trim_end_matches("_rep")` 后比对；`card` 分别按 task `state==2` 与 `taskRing.state==3` 计数（得 7/10）；`GainCarAccessories` 清单是 34 项全量、官服 val 只是事件时点，不能拿 val 反推目标。

---

本文为只读调研，未改动 `crates/` 与 `docs/audit/`；`tmp/slice-medal-activity/` 为过程证据，可随切片删除。
