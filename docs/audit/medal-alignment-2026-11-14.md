# Medal 已实现路径语义修正（2026-11-14）

范围：既有 `/medal/rewardMedal`、`/medal/setCustomData`、战斗统计勋章与事件完成后的集齐章副作用。没有新增端点或扩展未实现模板。

## 依据与取舍

- 客户端：`D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu/`。
  `GetRewardMedalResponse` 只在 `PlayerDeltaResponse` 上增加 `List<ItemGet> items`；
  `MedalSetCustomDataResponse` 没有额外业务字段；`PlayerPerMedal` 含 `reward`；
  `MedalSetCustomDataRequest.LayoutItem.pos` 与 `PlayerMedalCustomLayoutItem.pos` 都是 `int[]`。
- 真实官服导入档：`D:/develop/DoctorateTs/data/user/databases/1.json`。
  已领奖的 `medal_player_recruitcount_03`、`_05` 都包含 `rts>0` 与 `reward:"default"`。
  集齐章与最后一枚前置章完成时间逐秒相同的统计见 `docs/research/activity-medal-spec.md`。
- 参考实现：DoctoratePy `server/mission.py` 的 `StageWithCondition`、`StageWithEnemyKill`
  对击败数量明确过滤 `counterType==HP_ZERO`；同文件对复合 `extraBattleInfo` 键按参数匹配。
  `docs/research/activity-medal-implementation.md` §5.1/§5.2/§8 也记录了 `ENCOUNTER`
  与 `HP_ZERO` 共存而混加会双计的真实战报结构。
- 原活动/复刻关系取自内容包 `activity_table.BasicInfo.*.MedalGroupId`，不靠 `side/sre` 字符串改写。
  例如 `act40side` 与 `act40sre` 共用套组，复刻时仍使用 `act40side_*` 关卡 id。
  开放窗口取 `StartTime/EndTime`；`MedalPerData.expireTimes` 含展示/常驻状态窗口，不能当作活动开放时间。
- 其它指定参考库的勋章业务较少：OpenBachelorS `misc_bp.py` 保存自定义布局，
  `player_data.py` 是全解锁种子；DoctoratePy `social.py` 只做勋章展示；
  LocalArknights `tower.java` 有事件结算写 `id/val/fts/rts` 的示例；
  opendoctoratepy-ex-public `user.py::medal_rewardMedal` 是占位返回；
  openbachelors-roguelike 没有补充的勋章业务实现。没有把占位/全解锁行为视作官服规则。

## 本次修正

1. 领奖进度要求正目标；`[[0,0]]`、负目标不能凭比较成立发奖。合法领奖同时保存所选 `reward`，重复领取不发奖。
2. 自定义布局的坐标只接受 Int32 整数，避免浮点或超界数字进入客户端 `int[]`。原有二次序列化 JSON 布局兼容保留。
3. 击杀条件的 `PassStageKilled`、`PassStageKilledLess`、`PassStageKilledTotal` 只计 `HP_ZERO`，排除出场等事件。
4. `token_stat_value` 同时支持裸键与复合统计键；一条战报行命中多个参数仍只计一次，布尔 `false` 不计次数。
5. 战斗统计章的活动来源与时间窗口统一校验；`TotalSimpleTokenCount` 不再接受其它活动/主线里的同名计数。
   原活动与共享勋章套组的复刻均可推进，转常驻后的重打不推进；已下架活动的通关章也不会退化成登录历史回算。
   将同一套组视为同一勋章活动、并在活动窗口内授章，是基于表结构和活动期规则的推导；没有宣称已完成官服逐请求抓包对照。
6. 依赖详细统计的条件区分缺失与零值：缺 `enemyStats`/`extraBattleInfo` 不满足零次、至多等条件；真实空数组/空对象可以表达零次。
7. 累计战斗章只更新本场真正命中的计数器；已有半程进度在同一结算返回，并进入原 `vals` WAL 载荷，不必等下一次登录。
8. 公招、战斗完成事件直接运行同一集齐章定点结算内核；返回真正新完成的集齐章 id。
   `refresh_medals` 共用内核作为旧事件/崩溃恢复兜底，延迟消费仍保留 `max(predecessor.fts)`，无新完成事件时不追溯补发。
9. 回放累计记录前先冻结原存档基线，再恢复计数与进度，防止恢复后的 `val` 被二次计入历史基线。
10. `refresh_medals` 在进度相同时也修复缺失/非法目标位，避免目标推导正确却未写回的状态。

## 验证记录

遵循 `docs/design.md` 的不保留自动化测试策略。使用临时、纯内存状态回放探针，运行后删除源文件；不修改参考存档或运行中的玩家数据。

- 修前观察：`[[0,0]]` 能领奖；浮点和超 Int32 坐标被透传；仅 `ENCOUNTER` 即授击杀章；
  主线 `main_01-07` 的 `summon_dragon` 增加 `act40sre` 累计；延迟同步将集齐章 fts 写成同步时刻。
- 修后观察：上述异常消失；合法领奖写 `reward:"default"` 且第二次不发奖；合法负整数坐标仍保留。
- 原活动与复刻两个窗口内，裸统计 3 加复合统计 2 正确累计为 5；同名主线统计和活动结束后的统计均不累计。
- 缺统计 `null` 不授零次条件章，真实空对象 `{}` 可以完成零次条件章。
- 已有累计进度 `4/10` 经本场统计 `+2` 即返回 `6/10`；回放原计数/vals 后连续刷新两次仍为 `6/10`，不双计。
- 最后一枚前置章 fts 为 `1700000004`，较晚 `1800000000` 同步后集齐章仍为 `1700000004`；
  同事件直接结算可立即得到集齐章，第二次返回空，无完成事件时不补建。
- 真实官服导入档固定时刻连续刷新，首次仅 `medal_player_joingame_06` 按加入天数前移并完成，
  第二次 `updated=0`、`finished=0`，没有额外活动章/集齐章回溯补发。
- `cargo check -p dtnext-rules --offline` 通过；跨模块接入与 workspace 验证由主线程统一完成。

## 尚未扩大范围的事项

没有新增肉鸽/沙盒/活动专用勋章模板，没有把 `expireTimes` 的 `PERM` 展示状态当作永久可发章条件。
没有凭 C# 能接收推送就扩大所有完成事件的 `medalFinish` 范围；无奖励组集齐章沿用既有推送策略。
本次未使用真实客户端或官服在线抓包验证，不能据此宣称全部 175 个模板已与官服完全一致。

## 2026-11-15：剧情组勋章缺失目标位

复现对象是已实现的 `UnlockStoryGroup`，没有增加模板。此前该分支始终给出派生目标 0，
只有导入档里已有 `val[0][1]` 的章能够推进；新档用 `/storyreview/unlockStoryByCoin`
解锁整组故事后仍无法获得勋章，重复同步也无效。

目标应取 `story_review_table.StoryReviews[group].InfoUnlockDatas` 内非空且去重的 `StoryId`
指定列表总数，而非当前存档数组长度或当前时刻已开放的故事数。依据：勋章模板参数仅含组 id，
获取文案是「解锁……的全部故事」；真实官服导入档中 17 枚具有目标位的本族章，与内容表指定故事
数量逐一相等，0 例差异（3/6/7）；例如 `act9mini` 配置 7 条，官服目标为 7。

本轮改动仅在缺少合法历史目标时给出上述派生目标，并按存档已解锁 id 与指定列表的去重交集计算
当前进度。已有正目标仍优先沿用，历史最高进度不回退，已授章的 `val/fts/rts/reward` 保持原值。
内容表缺失或指定列表为空时保留存档，不猜测目标。新档半程仍沿用既有引擎的「不凭空补建未知半程
条目」策略；达成时建章，已有进度条则正常前移。

临时纯内存探针先复现、后核验，源码运行后删除，未保留自动化测试：

- `act9mini` 已解锁全部 7 条、原先没有对应章：修前连续刷新仍无章，修后得到 `val=[[7,7]]`、
  `fts=now`；二次刷新 `updated=0/finished=0`。
- 空档、仅解锁 3 条均不误授；已有 `2/7` 进度推进到 `3/7`；非法 `0/0` 目标在全解锁时修复为 `7/7`。
- 有效历史目标 `9` 不被现表 `7` 覆盖，结果保持 `7/9` 未完成；已授章的全部字段保持原值。
- 同一故事重复 7 遍并混入外组故事，进度只计 `1/7`，不再按数组长度误授。
- 真实官服导入档在冻结时间 `1794729600` 连续刷新，只有加入游戏天数章 `_06/_07` 正常前移，
  没有剧情组章额外变化；第二次无变更。

### 2026-11-15：公招已有半程进度随事件返回

修前在 `RecruitCount` 保存 `298/300` 时，执行真实的 `record_recruit` 与
`settle_event_counter_medals` 后仍为 `298/300`，下一次 `refresh_medals` 才变 `299/300`。
原因是事件结算在 `progress<target` 时直接跳过写进度。

现更新已有未完成章的 `val`，但仍只在真正达成时写 `fts` 并返回完成推送；无条目的半程章不凭空补建。
同一事件重复结算不改状态，也不重复推送。计数仍使用现有 `dnExt.medal.baseline + counters`，
不增加 WAL 字段；公招实时和 WAL 重放继续共用同一规则函数。

临时纯内存探针核验：

- 第一次完成公招即得到 `299/300`，`fts/rts=-1`，响应 delta 包含该 `val`，不推完成消息。
- 不新增计数的重复结算保持 `299/300`，delta 为空；下一次公招到 `300/300`，首次写 `fts`，只推一次。
- 达成后重复结算不改 `fts/rts`，delta 为空，无完成推送。
- 保存半程 `299/300` 快照，恢复后重放下一次公招，得到与实时完全相同的 `300/300`；
  `baseline.RecruitCount=298`、`counters.RecruitCount=2`，不把新进度再次作为历史基线。
- 再从达成快照恢复并重复结算，仍为 `300/300`、相同 fts、空 delta、无完成推送。临时探针源码已删除。

### 2026-11-15：加工站勋章按不同配方去重

内容表 `BuildingWorkshopSynthesisGroupByID` 的 4 枚章明确要求加工 1/5/10/20 种不同的精英材料配方，
并非加工次数或请求次数。旧实现只把配方族传入 `record_workshop_group`、每次成功请求加 1，导致
同一个配方一次批量加工 5 次不授 5 种章，拆成 5 个请求却授章；这是内容数据可直接判定的偏差。

已检查现存规则与五个指定参考库：没有找到已加工配方 id 历史。真实存档的
`building.status.workshop` 只有蓄力 `bonus/bonusActive`，房间只有 buff 与
`statistic.noAddition` 等统计，不能反推出不同配方。

现由 `apply_workshop_synthesis` 在 `plan.applied>0` 时传入实际 `plan.formula_id`，记录到
`dnExt.medal.workshopRecipes[formulaType][formulaId]=1`。同一配方批量或拆单均只登记一次。
该模板的同步求值与事件求值均改读已知去重集合，停止读旧请求次数 counter；不删除旧持久化字段，
也不把旧 baseline/次数与新观察配方集合直接相加。已有有效进度按既有最大值策略保留，已授章不重写。
未知历史时，新集合只是保守下界，不能宣称能精确恢复全部历史配方。

同响应结算接口仍为 `settle_event_counter_medals(state, package, now,
"BuildingWorkshopSynthesisGroupByID")`：在成功 apply 且 `plan.applied>0` 后调用。
实时与 WAL 重放使用同一 helper，重放丢弃返回的推送；本族 4 枚章都无奖励组，当前返回推送列表为空。

临时纯内存探针使用实际 `apply_workshop_synthesis` 与事件结算函数，修前复现、修后核验，源码已删除：

- 同配方 `12` 批量 5 次与拆单 5 次，均仅记录 1 个不同配方，不授 5 种章。
- 配方 `12..16` 五种才授 5 种章；随后重复配方 `12` 二十次仍为 5 种，不误授 20 种章。
- 已有 `4/5`、旧 counter=100、baseline=4，新观察 1 种仍为 `4/5`，不会算成 5 或 105；
  已知集合真正到 5 种才推进并达成。原已授 `25/20` 的 val/fts/rts 原样保留。
- 已有进度条首次观察配方时即在 delta 返回 `1/5`，重复结算为空 delta、无推送；applied=0 不建集合。
- 已知 2 种时保存完整存储快照，恢复后按相同配方继续重放到 5 种，与实时的集合、进度和 fts 一致。
- 另用纯 JSON 输入 `tmp/event-alignment-20261115/seed-workshop.json` 经过真实配方加载、房间/成本
  校验与规划路径核验，配方 `12..16` 均实际合成 1 次，同事件进度依次为 `1/5..5/5`；对应临时程序已删除，
  JSON 作为诊断输入保留供主线程 HTTP 验证。

### 2026-11-15：计数章统一定向事件结算

原 `settle_event_counter_medals` 独立实现了首参数取目标及基线加同键计数，只适用于部分模板。
现在统一复用 `evaluate`：Crisis 助战目标按参数 1、活动消费按参数 2、签到导入档兜底及加工站去重
都与同步求值一致。现有 Recruit/Workshop 接口保持不变，制造/签到由主线程在成功计数后接入相同接口。

新增 `settle_crisis_assist_medals(state,pkg,now,template,season_id)`，只结算指定模板、指定赛季；
`settle_activity_coin_medals(state,pkg,now,shop_id)` 只结算明确属于当前商店的活动消费章。
统一的私有 scope 同时保留 StoryGroup 限定行为：全量同步才将 pending 并入种子并消费，所有定向事件
只处理本次新完成种子及其集齐章，保留无关 pending，不顺带补发其它模板/赛季/活动。

活动映射使用 `activity_table.BasicInfo[activityId].TemplateShopId` 的精确关系。
已核当前真实内容包 45 枚 `ActivityCoinCost`，全部有映射，且商店无重复；不再用商店名称包含活动名猜测。
活动仍以活动键保存历史基线，消费量从其明确映射的商店键读取；找不到映射则保留已有状态，不猜测授章。
`template_shop.rs` 已在成功且 `price>0` 的购买实时/重放路径中接入同一 helper；无消费、拒绝购买不会触发。
购买重放继续使用 WAL 中的价格、档位与物品，不重算购买条件和价格。

临时纯内存探针使用真实规则函数与真实 `TemplateShopTables` 购买/重放，运行后删除源文件：

- 制造 `23/25→24/25→25/25`、签到 `358/360→359/360→360/360`、公招 `298/300→299/300→300/300`
  同事件前移；不新增计数的重复调用为空 delta，不改完成时间，不重复推送。
- 两代危机助战均 `3/5→4/5→5/5`，另一个具备达成计数的赛季仍保持原 `4/5`；无历史目标的新章
  也能从模板第二参数推导目标 5。半程快照重放后的 val/fts 与实时相同。
- `shop_act53side` 实购 `act53side_7` 两次、每次 35：`3930/4000→3965/4000→4000/4000`，
  达成时间取第二次购买时刻。另一个已具备达成计数的活动章不被误结算；重放第二次购买与实时一致。
- 半程制造/签到/公招/活动消费快照恢复后再全量刷新，仍分别为 `24/25`、`359/360`、`299/300`、
  `3965/4000`，不将新 val 再次计为历史基线。非法 count 购买被拒绝且空 delta。
- 所有定向事件均保留预设的无关 `medal_stage_normal_10` pending，未授其历史前置已齐的集齐章；
  StoryGroup 回归仍只更新 `act9mini` 的 `7/7`，不消费无关 pending。
- 未映射但名称含活动名的 `untrusted_shop_act53side_copy` 即使计数 5000，也不会授该活动章；
  后续全量刷新仍不授章。只有既有带奖励组的公招章返回完成推送，其它本轮计数族不扩大推送范围。

诊断输入元数据保留为 `tmp/event-alignment-20261115/counter-medal-metadata.json`，不修改此前案例 seed。
跨模块 HTTP 与强制重启对拍由主线程统一记录。

### 同次危机总分复审（修前证据）

1. 修前 `CrisisV2DimScoreTotal` 相加 `permanent.scoreSingle` 的逐维历史最高值，会拼出未曾单场获得
   的总分。临时状态给 `scoreSingle=[110,110,110,0,0,0]`、
   `scoreTotal=[110,0,0,0,0,0]`，运行真实 `refresh_medals` 即错误授予
   `medal_activity_1crisisv2_02`（300 分章）。`crisis.rs::v2_settle` 确实逐维更新 `scoreSingle`，
   但未维护主测试地的最佳单场 `scoreTotal`；C# `PlayerCrisisV2Season.PermanentMapInfo` 同时具有这两
   个不同字段，真实官服档第二赛季两者之和分别为 770 与 630，不能互换。
   最小建议是分别维护最佳单场总分对应向量与各维历史最高，Total 分支只用前者；由主线程与危机模块
   负责人协调实现。本子任务没有修改危机分支；后续集成修正见
   [2026-11-15 续修记录](existing-routes-alignment-2026-11-15.md)。
