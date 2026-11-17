# 剧情回顾（storyreview）5 条路由语义审计

> 2026-11-16 已完成新一轮修复及真实客户端复核，见[联合报告](setting-survey-story-2026-11-16.md)。新增时间／阈值校验、原生类型映射、准备态提交及新旧 WAL 兼容；下文保留历史切片证据和判定，当前行为以联合报告为准。首次回顾 UI 播种可达性仍保留为边界。

> 范围：`docs/audit/roster.md` 的 `## storyreview (5)` 五条 implemented 路由——`/storyreview/markStoryAcceKnown`、`/storyreview/readStory`、`/storyreview/unlockStoryByCoin`、`/storyreview/rewardGroup`、`/storyreview/trailReward`。
> 方法：契约 `contracts/endpoints.json` + 客户端 2.7.71 反编译类（wire 权威）+ 内容包实测（数据权威）+ 真实官服迁移档 `data/user/databases/1.json` + 参考实现 `app/game/modules/storyreview/storyreview-manager.ts` 五源比对；行为证据来自切片128 实现（`crates/dtnext-rules/src/story_review.rs`、`crates/dtnext-shard/src/lib.rs`）与 `tmp/slice-storyreview/probe.mjs` 的 22 条断言。
> 判据优先级：**内容包数据 > prts.wiki（官方公告）> 参考实现（只作线索，可能简化或写错）**。
> 档位：OK=语义与权威依据一致；WEAK=方向对但缺校验/字段/边界；DEV=偏离权威依据；BUG=会造成可见错误结果（多发/少发/永久不可用）；MISSING=整块语义或数据源缺失。
> 说明：本文是只读审计，不改 `crates/`；切片128 的改动已由独立探针验证，详见「切片128 验证边界」。

## 结论先行

| 审计面 | 覆盖路由 | OK | WEAK | DEV | BUG | MISSING |
| --- | --- | --- | --- | --- | --- | --- |
| storyreview（剧情回顾/试玩奖励） | 5 | 2 | 3 | 0 | 0 | 0 |

一句话：**wire 5/5 与 2.7.71 客户端类对齐，无 DEV/BUG/MISSING；3 条 WEAK 全部是「服务端权威性不足」而非协议错误**——`readStory` 的条目播种是事件代理口径（非官服写入时机的已验证复刻），`rewardGroup`/`trailReward` 只做幂等与发奖、把「是否完成/是否够条件」完全交给客户端 UI 门控。

TOP 遗留（按优先级）：

1. **readStory 播种与 UI 锁定的死循环风险（WEAK，最高优先）**
   - 客户端对缺失组的判锁路径：`StoryReviewGroupViewModel._GetStoryReviewUnlocked` 在 `review.groups[chapterId]` 不存在时走未解锁分支（`Torappu.UI.StoryReview/StoryReviewGroupViewModel.cs:246-260`），而条目只能由 `readStory` 自行补建。
   - ⇒ 若玩家只通关、从未对某组发起过 `readStory`，该组可能整组显示锁定、点不进去，事件驱动补齐路径永远触发不了。
   - 修复方向：在活动开放/剧情通关事件上按内容包**播种组但 rc=0、不回算历史进度**（与「禁止登录期全量回算」并不冲突）；需真机验证（风险 R1）。
2. **rewardGroup 无完成度门控（WEAK）**
   - 组存在且 `rts<=0` 即发奖；真实档 `act13mini` 为 `{rts:-1,stories:[]}`（0 条故事），内容包该组却有 `GOLD 4001×5000 + CARD_EXP 2003×5 + MATERIAL 31033×2`。
   - 改包客户端一次 `rewardGroup` 即可提前领走（推断，静态读码，见风险 R2）；参考实现同样无校验，且其 `if (group.rts) return []` 在 `rts=-1` 时恒真（JS 真值）→ 永不发奖；本实现已改为 `rts>0` 判已领。
3. **trailReward 无 targetStoryCount 门控 + 2.7.71 无调用点（WEAK）**
   - 只按 `RewardList` 过滤 `rewardIdList` 并去重发奖，不校验试玩所需故事数；客户端只找到请求/响应类定义、**未找到发送点**（见风险 R3）。
   - `markStoryAcceKnown`、`rewardGroup`、`trailReward` 本次**没有真实请求级探针**（见「切片128 验证边界」）。

## 路由判定表

| 路由 | wire（客户端类 / 契约） | 判据（证据等级） | 判定 | 主要不确定性 |
| --- | --- | --- | --- | --- |
| markStoryAcceKnown | req 空；resp `: PlayerDeltaResponse`；契约 envelope=delta、body optional-object 空 | 消费点 `AVGUtils.CheckMarkStoryAcceKnown` 读 `storyreview.tags["knownStoryAcceleration"]`（`Torappu.AVG/AVGUtils.cs:675-685`），`AVGController.cs:2932` 用其决定快速播放；真实档 tags 同形 | **OK** | 2.7.71 只有消费点、未找到发送方；本次无请求探针 |
| readStory | `ReadStoryRequest.storyId`；`ReadStoryResponse.readCount:int` + delta | 客户端点击后只走 `onSucc`，**不读 readCount**（`StoryReviewPage.cs:542-548`）；`isRead=rc>0`（`StoryReviewChapter.cs:137`）→ rc 必须真落档；真实档 rc {0:894,1:10,2:2} | **WEAK** | 官服是否在 readStory 时写条目未验证；未校验活动开放窗口/关卡条件（USE_ITEM 已门控） |
| unlockStoryByCoin | `UnlockReviewByCoinRequest.storyId`；`UnlockReviewByCoinResponse.unlockTs:long` + delta | 132 条 USE_ITEM 全 `STORY_REVIEW_COIN×1`（内容包实测）；客户端按 `costItemCount`+`inventory` 决定发不发（`ActCommonMiniStoryState.cs:308-316`）；真实档 coin=0、act13mini 空组 rts=-1；probe C 通过 | **OK** | 余额不足的官方 wire 形态未验证（我们 HTTP 400）；unlockTs 客户端无读取点 |
| rewardGroup | `StoryReviewRewardRequest.groupId`；`StoryReviewRewardResponse.items:List<RewardItemModel>` + delta | `SendRewardGain` 用 `response.items` 展示（`StoryReviewPage.cs:567-583`）；真实档 rts>0=16 已领 / -1=42 未领；21 个有 rewards 组中 17 在档、16 已领 | **WEAK** | 服务端不校验完成度；官方是否也纯客户端门控未知；无请求探针 |
| trailReward | `StoryReviewGetTrialRewardRequest{groupId,rewardIdList}`；`Response.items` + delta | 内容包 `MiniActTrialDataMap` 17 组、真实档 16 组在档/14 组有领取记录；去重键=存档 trailRewards | **WEAK** | 不校验 targetStoryCount；2.7.71 无客户端调用点；无请求探针 |

## 逐条说明

### 1) /storyreview/markStoryAcceKnown — OK

- **wire【读码】**：请求类无字段（`Torappu/MarkStoryAcceKnownRequest.cs:6`）；响应类 `MarkStoryAcceKnownResponce : PlayerDeltaResponse`（`MarkStoryAcceKnownResponce.cs:6`）。
- **契约【读码】**：`contracts/endpoints.json:6501-6527`：envelope=delta、auth=true、body=optional-object 空、response_layout 仅 playerDataDelta。
- **实现【读码】**：handler `crates/dtnext-net/src/server.rs:2909-2923` → shard 变体 `crates/dtnext-shard/src/lib.rs:1101`、分发 `:3369`、规则 `:6121-6127`（先 `log_record` 再处理）。
- **规则【读码】**：`crates/dtnext-rules/src/story_review.rs:230-251` 写 `storyreview.tags.knownStoryAcceleration=1`；已是 1 时幂等返回不变。
- **判据【读码】**：客户端确实消费该 tag——`AVGUtils.CheckMarkStoryAcceKnown()` 从 `PlayerData.storyreview.tags` 取 `knownStoryAcceleration`（`Torappu.AVG/AVGUtils.cs:681-685`），`AVGController.cs:2932` 以 `!CheckMarkStoryAcceKnown() && !CanQuickPlay` 决定是否跳过/快速播放；真实档 tags 恰为 `{knownStoryAcceleration:1}`，形状一致。
- **不确定性**：2.7.71 C# 只找到消费点，未找到发送 `MarkStoryAcceKnownRequest` 的调用方（可能由 hotfix/外部流程触发）；本次没有发真实请求的探针，只做了静态对齐。

### 2) /storyreview/readStory — WEAK

- **wire【读码】**：`ReadStoryRequest.storyId`（`ReadStoryRequest.cs:6`）、`ReadStoryResponse.readCount:int` + `PlayerDeltaResponse`（`ReadStoryResponse.cs:6`）。
- **契约【读码】**：`endpoints.json:6528-6569` body `story_id→storyId(string,required)`、layout `readCount + delta`。
- **客户端行为【读码】**：`StoryReviewPage.SendStoryReviewRead` 的回调 `_003CSendStoryReviewRead_003Eb__0(ReadStoryResponse _)` 只触发 `onSucc`，**不使用 readCount**（`StoryReviewPage.cs:542-548`）。
- **客户端行为【读码】**：界面「已读」由存档 `rc>0` 决定（`StoryReviewChapter.cs:137`），所以真正的契约是 **rc 必须持久化**，readCount 只是回显。
- **调用点【读码】**：`StoryReviewPage.cs:1090`、`ActCommonMiniStoryState.cs:210`、`Act10D5StoryState.cs:181`。
- **实现【读码】**：`story_review.rs:255-308`：组内命中则 `rc+=1` 返回新值；未命中但内容包 `StoryReviews[group].InfoUnlockDatas` 有该 storyId → 补建组/条目 `{id,uts=now,rc:1}`（`:287-301`）。
- **实现【读码】**：USE_ITEM 条目被 `:290-294` 拒绝（只能走碎片解锁，防白嫖）；未知 storyId 返回 `None` → 响应 `readCount=0`（`dtnext-shard/src/lib.rs:18463-18480`）。
- **探针**：B1/B2/B5/B6 全绿（首次 readCount=1、二次=2 不重复追加、已存在 rc+1、CharStoryUnlock 负例不变），重放 D 验证不双写。
- **为什么 WEAK 而不是 OK【推断】**：官服写入时机未验证——真实档 906 条里存在大量 `rc=0` 的未读条目（894 条），且同一剧情 beg/end 的 `uts` 常成对同秒，更像**通关/活动开放时按关播种**，而本实现是「首次阅读时补 1 条 rc=1」。
- **为什么 WEAK 而不是 DEV**：这是为私服可玩性做的自定代理口径，stderr/探针均证明无多发少发、wire 无错；偏差只在「写入时机」而非「结果对错」。
- **风险点**：未校验活动开放窗口与关卡条件——对 STAGE_CLEAR/BY_START_TIME 条目，只要内容包存在 storyId 即可补建 rc=1，改包客户端可对**未开放活动**的剧情上报已读，使回顾 UI 显示已读/可读；客户端正常流程下不可见（无入口），但服务端不设防。

### 3) /storyreview/unlockStoryByCoin — OK

- **wire【读码】**：`UnlockReviewByCoinRequest.storyId`、`UnlockReviewByCoinResponse.unlockTs:long` + delta（`UnlockReviewByCoinRequest.cs:6`、`UnlockReviewByCoinResponse.cs:6`）。
- **契约【读码】**：`endpoints.json:6570-6611` body `story_id`、layout `unlockTs + delta`。
- **实现【读码】**：`story_review.rs:362-404`：`group_key_of` 先按存档组做最长前缀推断（`:128-148`）；`coin_story`（`:326-353`）只认内容包 `UnLockType=USE_ITEM` 并取 `CostItemId/CostItemCount`。
- **实现【读码】**：组缺失 `ensure_group` 补 `{rts:-1,stories:[]}`；已存在条目直接返回 `None`（响应 unlockTs=0，不重复扣）；余额不足 `RuleError::bad_request("事相碎片不足")` → HTTP 400。
- **实现【读码】**：否则扣 `STORY_REVIEW_COIN`、push `{id,uts=now,rc:0}`、返回 now（`:396-403`）。
- **判据【数据+读码】**：内容包 491 组/2061 条中 132 条 USE_ITEM（全部 `STORY_REVIEW_COIN×1`），且 132/132 的 storyId 以组 key 开头（组未播种时前缀推断仍得到正确组，解锁可达）。
- **判据【数据+读码】**：真实档 `inventory.STORY_REVIEW_COIN=0`、act13mini 空组 rts=-1，与「未解锁」一致；客户端解锁按钮由 `costItemCount`+背包数决定（`ActCommonMiniStoryState.cs:308-316`）。
- **探针**：C1/C2/C4 全绿（碎片 2→1、重复调用 unlockTs=0 不重复扣、STAGE_CLEAR 反例拒绝）。
- **不确定性**：官方「余额不足」的 wire 形态未验证（契约响应无 result 字段，我们用 HTTP 400）；`unlockTs` 在 2.7.71 C# 只有类定义、无读取点（推断不影响 UI）。

### 4) /storyreview/rewardGroup — WEAK

- **wire【读码】**：`StoryReviewRewardRequest.groupId`、`StoryReviewRewardResponse.items:List<RewardItemModel>` + delta（`StoryReviewRewardRequest.cs:6`、`StoryReviewRewardResponse.cs:7`）。
- **契约【读码】**：`endpoints.json:6612-6653` body `group_id`、layout `items(json,compat) + delta`。
- **wire【读码】**：`RewardItemModel` 字段 `{type:ItemType,id:string,charGet:GachaResult,count:int}`（`Torappu/RewardItemModel.cs:8-25`），服务端 `GrantedItem::to_json` 给出 type/id/count，charGet 缺省 null。
- **客户端行为【读码】**：`SendRewardGain` 直接用 `response.items` 进入发奖展示协程（`StoryReviewPage.cs:567-583`），所以 items 形状正确是硬要求。
- **实现【读码】**：`story_review.rs:407-434`：组不存在 → 空 items；`rts>0` 视为已领 → 空；否则发 `StoryReviewTable[group].Rewards`（`group_rewards`:176-184），写 `rts=now`，返回 items。
- **实现【读码】**：即使组没有 rewards 也会写 `rts=now`（空发+置已领）。
- **判据【数据+推断】**：真实档 16 组 rts>0（已领）、42 组 -1（未领）；21 个有 rewards 的组中 17 个在档、16 个已领，唯一在档未领的是当前活动 `act13mini` → 「rts>0=已领 / -1=未领」语义正确。
- **判据【数据+推断】**：**但** `act13mini` 存档里 `stories:[]`，内容包有 `GOLD 4001×5000 + CARD_EXP 2003×5 + MATERIAL 31033×2` → 服务端仅凭「组存在 + 未领」就发奖，等于放弃完成度校验（参考实现亦无校验）。
- **不确定性**：官方是否也只在客户端 UI 门控完成度、服务端不校验——无法证伪；若官服有服务端校验，本实现即 DEV；当前按「无证据表明官方拒绝」判 WEAK。

### 5) /storyreview/trailReward — WEAK

- **wire【读码】**：`StoryReviewGetTrialRewardRequest{groupId,rewardIdList}`（`StoryReviewGetTrialRewardRequest.cs:6-11`）、`StoryReviewGetTrialRewardResponse.items` + delta（`StoryReviewGetTrialRewardResponse.cs:7`）。
- **契约【读码】**：`endpoints.json:6654-6703` body `group_id + reward_id_list(string-list,required)`、layout `items + delta`。
- **实现【读码】**：`story_review.rs:437-501`：从 `story_review_meta_table.miniActTrialData.miniActTrialDataMap` 按 `groupId` 取 `RewardList`（`trial_rewards`:187-227）。
- **实现【读码】**：只发请求里出现且未登记在 `groups[group].trailRewards` 的 id，grant 后登记；组不在档/无匹配 → 空 items（不补建）；幂等由 trailRewards 集合保证。
- **判据【数据】**：内容包 17 个试玩组（每条 `RewardList` 带 `targetStoryCount`，如 act4d0=2）。
- **判据【数据】**：真实档 16 组在档、14 组有 trailRewards 记录（act10d5 4 条、act6d5 4 条、act4d0 4 条…），证明「领取后登记 id」的形状与真实档一致。
- **为什么 WEAK（a）**：不校验 `targetStoryCount`（试玩所需故事数）→ 改包客户端可提前领。
- **为什么 WEAK（b）**：2.7.71 C# 只有类定义、无发送/接收调用点（大概率 hotfix/新 UI 或已废弃），wire 依据只有类 + 内容包。
- **为什么 WEAK（c）**：本次无真实请求探针。

## 关键证据汇总

### 内容包实测【读码/数据】

- `data/excel/story_review_table.json`：491 组 / 2061 条 `infoUnlockDatas`；`unLockType` 分布 `{0(STAGE_CLEAR):947, BY_START_TIME:982, USE_ITEM:132}`。
- 组元数据：21 组有 `rewards`、21 组有 `storyCompleteMedalId`；组类型 `{ACTIVITY/ACTIVITY_STORY:56, MINI_ACTIVITY/MINI_STORY:21, MAINLINE/MAIN_STORY:18, 0/0:396}`；文件 1,276,240 B。
- USE_ITEM 132 条：成本全部 `STORY_REVIEW_COIN × 1`；**132/132 的 storyId 以所属组 key 开头**（支撑 `group_key_of` 前缀推断在组未播种时仍正确）。
- 21 个组奖励组，例 act13mini：`GOLD 4001×5000`、`CARD_EXP 2003×5`、`MATERIAL 31033×2`。
- `story_review_meta_table.json`：`MiniActTrialDataMap` 17 组（键=actId，每条含 `targetStoryCount`、`trialRewardId`、`orderId`、`item`）；trainingCampData.stageData 7 条；文件 359,215 B。
- `main_7` 组存在（首条 `main_7_level_st_07-01`，STAGE_CLEAR，requiredStages `st_07-01`），但真实档无此组。

### 真实档实测【读码/数据】

- `data/user/databases/1.json`：`storyreview.groups` 58 组 / 906 条；`rc` 分布 `{0:894, 1:10, 2:2}`；`rts>0` 16 组、`rts=-1` 42 组；`trailRewards` 14 组。
- 组类型：ACTIVITY/ACTIVITY_STORY 41 + MINI_ACTIVITY/MINI_STORY 17；无 MAINLINE/干员密录组；`tags.knownStoryAcceleration=1`；`inventory.STORY_REVIEW_COIN=0`；`act13mini={rts:-1,stories:[]}`。
- storyreview 分区 JSON 61,433 B（58 组/906 条）→ 全分区写的成本基准（见「启示」）。
- 勋章联动：`medal_hidden_13mini_01` 初始 `val=[[0,6]], fts=-1`（UnlockStoryGroup 模板, group=act13mini），probe C 在解锁 1 条 USE_ITEM 剧情后观察到 `1/6`——该联动路径未在本次审计定位（可能经 medal 同步/规则层），**仅作端到端观测，不据此判分**。
- `medal_story_rope_1`（CharStoryUnlock）在 readStory 后仍 `fts=-1/val=[]`，负例通过。
- 迁移档来源：该档由参考实现环境持有，`groups` 中大量 rc=0 条目不能单独证明官服登录播种策略（见风险 R1/R7）。

### 客户端 wire 事实【读码】

- 服务码：`Torappu.Network/ServiceCode.cs:836/830/827/833/839` = `MARK_STORY_ACCE_KNOWN / STORY_REVIEW_READ / STORY_REVIEW_UNLOCK / STORY_REVIEW_GET_REWARDS / STORY_REVIEW_GET_TRIAL_REWARD`。
- 响应基类：mark/read/unlock/trail 为 `PlayerDeltaResponse`；reward 亦带 delta；items 为 `List<RewardItemModel>`（`RewardItemModel`：`type/id/charGet/count`）。
- 调用点【读码】：reward=`StoryReviewPage.cs:567`；read=`StoryReviewPage.cs:542/1090`、`ActCommonMiniStoryState.cs:210`、`Act10D5StoryState.cs:181`；unlock=`ActCommonMiniStoryState.cs:311-315`。
- **未找到 mark/trail 的发送点**（只有类定义）→ 见风险 R3。
- 回顾 UI 数据源【读码】：章节/条目来自内容表 `StoryReviewDB.GetGroupedStoryReviewDict()`（`StoryReviewGroupViewModel.cs:114`），存档只决定 `isLocked/isRead`（`StoryReviewChapter.cs:112-141`）；组不存在时 `_GetStoryReviewUnlocked` 走未解锁分支（`StoryReviewGroupViewModel.cs:246-260`）。

### 服务端实现与 WAL【读码】

- handler：`crates/dtnext-net/src/server.rs:2909/2925/2940/2956/2974`（解析失败 400，成功交 shard，`shard_reply(out, endpoint.status)`）。
- shard 变体/分发：`crates/dtnext-shard/src/lib.rs:1101/1107/1114/1121/1128`、`:3369/3373/3382/3391/3400`；规则处理 `:6121/6130/6141/6152/6163`（**先 `log_record` 后处理**）。
- 响应构造：`lib.rs:18451/18463/18483/18503/18521`；body builder：`crates/dtnext-contract/src/generated.rs:9181/9188/9196/9204/9212`。
- WAL op：`crates/dtnext-shard/src/persist.rs:969/972/975/978/981` = 102 mark / 103 read / 104 unlock / 105 rewardGroup / 106 trailReward；重放 `lib.rs:15167/15177/15199/15218/15237`（read 用 `record.ts` 作 uts；失败只 warn 跳过，因为原请求未生效）。
- 契约：5 条均 `envelope=delta, priority=1, status=200, state=implemented, source=client-observed, type_source=internal, auth=true`（`contracts/endpoints.json:6501-6703`）。

### 参考实现对比【读码】

- `app/game/modules/storyreview/storyreview-manager.ts`（118 行）：`_groupKeyOf`:22-39；`unlockStoryByCoin`:41-53（组缺失直接 return、先 push 后扣碎片、**无余额预检**）；`readStory`:55-63（**只 `rc+=1`，不创建**）。
- 同文件：`rewardGroup`:65-80（**`if (group.rts) return []` 在 rts=-1 时恒真 → 永不发组奖励，历史 bug**）；`markStoryAcceKnown`:82-86；`trailReward`:88-117（组必须存在、按 trailRewards 去重）。
- 历史播种反例：OpenBachelorS `src/openbachelors/util/player_data.py:378-391` 初始档全组全条目 `uts=1700000000, rc=1`；opendoctoratepy `server/account.py:836` 全组 `uts=1695000000, rc=1`；LocalArknights 60 组/937 条 rc0。切片128 因此明确选择「事件驱动、禁止登录期回算」。
- 剧情 ID 空间：`story_table.json` 的 storyId 与 StoryReviews 的 storyId 零重叠 ⇒ `/story/finishStory` 不能当回顾播种入口（见 `story_review.rs:1-22` 模块注释）。

### 切片128 验证边界

- 实现：storyreview 5 端点接入 shard + WAL 102-106；规则集中在 `crates/dtnext-rules/src/story_review.rs`。
- `tmp/slice-storyreview/probe.mjs` **22/22 PASS**：A 真实档首同步 storyreview 逐字节不变、二次同步稳定；B readStory 播种/幂等/未知 storyId/USE_ITEM 门控/已有条目/CharStoryUnlock 负例。
- 探针 C：unlockStoryByCoin 补组/重复 unlockTs=0/不重复扣/勋章 0/6→1/6/STAGE_CLEAR 反例拒绝；探针 D：readStory×2 + SIGKILL 后 WAL 重放（rc=2、不双写、uts 不变）。
- **边界**：探针未覆盖 markStoryAcceKnown、rewardGroup、trailReward 的真实请求（wire 对齐来自静态读码）；未做真机 UI 验证。

## 判定口径

- **OK 的标准**：wire 形状与客户端类一致 + 关键语义有客户端消费点或真实档/内容包独立证据。mark（tag 被 AVG 读）、unlock（内容包成本链 + 真实档 + 探针）满足。
- **WEAK 的标准**：wire/字段/幂等都对，但服务端缺少权威依据侧的一道校验，或写入时机无法与官服对齐。readStory 属「写入时机自定」；rewardGroup/trailReward 属「资格校验交给客户端」。
- **为什么不是 DEV**：三条 WEAK 都没有让正常客户端看到错误结果（探针/真实档形状一致）：rc 增量正确、items 形状可反序列化、已领/未领幂等正确；偏差只在「改包客户端/异常入口」上暴露。
- **为什么不是 MISSING**：5 条均有 handler、规则与响应构造，且客户端类存在；没有整块缺失。
- **与 session 族口径一致**：缺校验/边界 → WEAK；只有能证明与官方可见行为相反时才判 DEV/BUG；参考实现自身的 bug（rewardGroup rts 真值判断、unlock 无余额预检）**不作为判据**，只用于解释我们为何偏离。

## 对 Rust 高性能设计的启示

1. **低频端点与整分区写的取舍（实测数据）**：真实档 storyreview 906 条 / 61,433 B。当前 `write_review` 用 `state.set_value(&["storyreview"], whole)` 整分区替换（`dtnext-state/src/lib.rs:706-729` 的 `rest.is_empty()` 分支 → `part.tree=None, raw=Owned`；`mark_dirty`:794-795 置 `part.whole=true`），`take_delta_json`:259-261 会把**整个 61KB 分区**下发，`take_persist_partitions` 也整分区编码。
   - 对「点一次回顾」的管理型端点可接受；若 Rust 服要承受高并发，**优先路径级写**（如写 `storyreview.groups[g].stories` 子树）让 delta 只带脏子树，或维护 `rc` 等叶子的窄事件。
   - 设计时应按请求频率分层：战斗/同步走窄增量，回顾类可整分区但需限流并监控每请求字节数。
2. **actor 模型不必按房间/按组切**：本族 5 端点没有任何 tick/定时器，同一个玩家的 5 类写都落在 `storyreview` 一个分区 → **按 player 分片 + 每玩家单写者（actor/mailbox）** 是最自然的并发模型。
   - 按 group 切任务只会把同 player 的写重新锁在一起，反而多一层调度；当前 shard 全局单写者已天然串行，迁移 tokio 时保持「每玩家消息队列 + 单任务顺序处理」即可。
   - 这与 battle 的「房间 actor」不同：回顾没有实时 tick，不需要每房间任务。
3. **内容包索引是登录期播种的前置条件**：当前 `package_story_group` 每次未命中要遍历 491 组/2061 条（`story_review.rs:72-93`，实测 <1ms），`coin_story` 线性扫单组、`trial_rewards` 扫 17 条 map。
   - 一旦改成「活动开放时给所有玩家播种」，就会变成 `O(玩家数 × 491×条目)` 的乘数；Rust 侧应在 Package 加载期建 `HashMap<storyId, (groupId, &Entry)>`、`HashMap<group, Vec<storyId>>`、`HashMap<group, Vec<TrialReward>>`，之后 O(1)。
   - 这与战斗/基建的静态表索引是同一模式：冷启动一次 O(2061)，运行期零扫描。
4. **WAL 记录「意图」而非「结果」**：rc 是 `+1` 非幂等操作，重放若应用「再 +1」的补丁会双写。当前设计 `log_record` 记录请求参数（storyId/groupId/rewardIdList）并带 `now=record.ts`，重启后从**快照前状态**重放规则函数（`lib.rs:15167-15237`），探针 D 验证 rc=2/uts 不变。
   - Rust 重构时应保持：mutation handler 写成 `(state, req, now) -> Result<Delta>` 纯形态，WAL 只存 req+ts，快照+重放保证 exactly-once；不要存 before/after 全量 diff。
5. **门控对称性用类型系统固化**：USE_ITEM 门控同时出现在 readStory（`:290-294`）和 unlock（`:326-353`）两个入口，一旦新增第三个写回顾条目的入口就可能绕开。
   - Rust 可把 `UnlockType` 建模为 enum，把「哪些入口允许写某类型条目」集中到一个 `fn may_seed(unlock_type, entrypoint) -> bool`，让绕过在编译期/单测层暴露（参考实现没有门控，改包可直接白嫖付费剧情）。
6. **协议宽容与幂等返回**：客户端对 readStory 的 readCount 不消费、对 unlockTs 只有类字段；未知 storyId 返回 200+`readCount=0`、已解锁返回 0+空 delta，靠「零值 + 空增量」维持客户端流程。
   - Rust handler 应保留这种宽容语义（不要因资源不存在返回 404），并把幂等键写进规则函数，而不是靠调用方去重。
   - 若要做服务端严格化（完成度校验），拒绝形态应走契约已定义的 200 零值路径，避免破坏客户端 UI 流程。
7. **持久化/序列化成本**：每次回顾写都会整分区编码 61KB（delta + snapshot 各一次）；若 storyreview 条目增长到数千，建议按组序列化（Raw per group）或 delta 事件化。
   - 当前 58 组/906 条下规则 <1ms + JSON 编码可忽略，但应在 Rust 侧留出「分区写放大」的度量（每请求字节数、编码耗时）指标，防止未来内容包增长后悄悄退化。
   - 对比 session/mail 等其它整分区路径：同一套度量可复用，用于识别「写放大」热点。

## 未验证 / 风险

- **R1（最高）官服播种时机与回顾 UI 可达性未验证【未验证】**：真实档存在大量 rc=0 的回顾条目（894 条），推断官服在活动开放/通关时播种；本实现只在 readStory/unlock 时补建。若某组从未被读过，客户端 `_GetStoryReviewUnlocked` 对缺失组返回未解锁（`StoryReviewGroupViewModel.cs:246-260`）→ 回顾页可能整组锁定、无法触发补建。需真机验证；修复方向：活动开放/剧情通关事件按内容包播种 `{rts:-1, stories:[{id,uts=now,rc:0}]}`（不回算历史 readCount）。
- **R2 组奖励完成度无服务端校验【推断】**：`act13mini` 0 条故事仍可领 5000 龙门币等；官方是否纯客户端门控未知。若官服有校验，本实现应判 DEV。修复方向：按 `InfoUnlockDatas` 的 `storyCanShow/storyDependence` 与存档条目比对，全部解锁才允许 `rts=now`。
- **R3 mark/trail 的客户端调用点缺失【未验证】**：2.7.71 C# 只有类定义/消费点，无发送方；可能 hotfix、UI 已移除或 IL2CPP 元数据外调用。若实际无调用，服务端实现仍无害，但无法用真机验收。
- **R4 拒绝形态未验证【未验证】**：余额不足我们返回 HTTP 400（无 result 字段的端点）；官服对「已解锁重试 / 余额不足 / 未知 storyId」的具体响应（200 零值 vs 4xx）未真机校验。
- **R5 type-map 缺口【读码】**：`crates/dtnext-contract/src/generated.rs:1734` mark 映射为 `EnvelopeKind::Plain, response=None`（与契约 delta + 客户端 `PlayerDeltaResponse` 不一致）；`:1736` rewardGroup `None`；`:1737` trailReward 被后缀匹配成 `RetroTrailRewardRequest/Response`（retro 的类，请求字段 retroId/rewardId 与本端点 groupId/rewardIdList 不同）；`:1738` unlock `None`。契约已人工补 wire，运行时用契约布局不受影响，但 `-Check` 的服务码/类型映射统计会把这些算作缺口，建议后续重生成 type-map 时修。
- **R6 种子数据的未来形状【推断】**：组 key 前缀推断依赖「storyId 以组 key 开头」，当前 132 条 USE_ITEM 全满足；若未来内容包出现不满足的 USE_ITEM 条目，`unlockStoryByCoin` 会因 `coin_story(group_key)` 找不到而静默返回 unlockTs=0（不可用）。修复方向：unlock 也走 `package_story_group` 反查组（O(2061) 可接受，或索引化）。
- **R7 真实档作为权威的局限【推断】**：真实档可能由参考实现/迁移工具生成，其大量 rc=0 条目（894 条）不能单独证明官服登录播种策略；本文件所有「官服行为」推断均需真机或第二份官服档复核。
- **R8 探针覆盖不足【未验证】**：`markStoryAcceKnown`、`rewardGroup`、`trailReward` 本次无真实请求断言（只有静态读码 + 内容包/真实档形状）；后续应补三个 case：标记幂等、act13mini 组奖励、targetStoryCount 提前领取的负例。
