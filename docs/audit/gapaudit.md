# 补审：retro 3 条 + /char/changeMarkStar（第一百七十四切片续）

> `/retro` 的 2026-11-16 后续修复与原生验证见[联合报告](reslock-retro-2026-11-16.md)。布尔幂等、开放时间、原生计星及唯一奖励前置已补；原生响应声明确有 result:int，不能把字段省略的历史成功包解释成“多余字段”。骑兵与猎人满星为 39；下文保留历史切片证据，当前行为以新报告为准。2026-11-17 [续补](retro-gap-2026-11-17.md)已完成 fresh／周补充，pass 待领权限与原生关联校验已修，实际补发仍缺权威奖励源。

> 范围：`contracts/endpoints.json` 里 implemented 但目前没有任何审计文档覆盖的 4 条路由：
> `/retro/unlockRetroBlock`、`/retro/getRetroTrailReward`、`/retro/getRetroPassReward`、`/char/changeMarkStar`。
> 起因：第一百七十四切片对账时发现「按路径去重已审 310 / implemented 314」，除 rlv2 4 条外还漏了这 4 条（summary 第五节）。
>
> 方法：读码（契约 + rules + shard WAL）+ 2.7.71 客户端类（`Assembly-CSharp`）+ 内容包（`retro_table` / `item_table`）+ 参考实现（DoctorateTs `retro-manager.ts` / `inventory.ts`）+ 真实档副本 E2E（release `dtnext.exe`，每 case 独立 `config/log_dir/seed_save`，端口 18700+）。

## 结论

| 路由 | 判定 | 一句话 |
| --- | --- | --- |
| `/char/changeMarkStar` | **OK（2026-11-16 复核）** | 原生字段与成功 delta 保持；新增全量 0/1 预检，修复非法值及混合包部分写入，见[本轮报告](char-2026-11-16.md) |
| `/retro/unlockRetroBlock` | **WEAK** | 扣币/幂等/重放正确；成功响应比官服多一个 `result:0`（客户端默认值，无害） |
| `/retro/getRetroTrailReward` | **OK** | 星级门槛/幂等/重放正确；奖励落点缺陷（M1）本切片已修并验证 |
| `/retro/getRetroPassReward` | **WEAK** | 当前内容包没有 `retroData` 数据源，恒空 items 且无副作用 |

**判定计数：OK 2 / WEAK 2 / DEV 0 / BUG 0 / MISSING 0。**
关联缺口（不计入这 4 条）：**retro 初始化 seeding 缺失**——fresh 账号没有 `user.retro`，unlock 恒 `result=1`、trail/pass 恒空，建议另立切片（内容包 `retro_table.InitRetroCoin=2`、`RetroCoinPerWeek=3` 已给出权威初值）。

## 1. `/char/changeMarkStar` — OK

- 契约：`ChangeMarkStarRequest{set}`（wire 别名 `chrIdDict`）→ `ChangeMarkStarResponse`，delta；本切片把 `set` 的 `required` 由 false 改为 true（handler 缺失即 400，与契约一致）。
- 客户端：`Torappu/ChangeStarMarkCharRequest.cs`（`chrIdDict` + `[JsonProperty("set")]`）、`ChangeStarMarkCharResponse : PlayerDeltaResponse`；type-map 原为 null/plain，本切片用 overrides 补齐（类名词序 change**MarkStar** vs Change**StarMark**Char，启发式不命中）。
- 实现：`crates/dtnext-net/src/server.rs:2023` 解析并拒绝非对象 `set`；`crates/dtnext-rules/src/account/char_ops.rs:613` 按 charId 找实例写 `troop.chars.<instId>.starMark`；WAL `OP_CHANGE_MARK_STAR=71`（`shard/lib.rs:5862`，重放 `:15664`）。
- 证据：官方抓包成功响应仅 `playerDataDelta.modified.troop.chars.<instId>.starMark`；真实档 `char_002_amiya` 无 `starMark` 字段，置 1 后 delta/持久化正确。
- 历史探针：23 项全 PASS（置 1/置 0/`chrIdDict` 别名/非对象与坏 JSON 400/未知 charId 空 delta 不动档/字符串值静默忽略/SIGKILL 后保持且可再置 0/无 ERROR）。2026-11-16 已将字符串静默忽略改为整个请求拒绝，并限制整数 0/1；本轮只做正常停服／冷启动与实际 WAL 重放，未重复该历史 SIGKILL 实验，见[报告](char-2026-11-16.md)。

## 2. `/retro/unlockRetroBlock` — WEAK

- 契约：`RetroUnlockRetroBlockRequest{retroId,blockId}` → `RetroUnlockRetroBlockResponse{result}` + delta；type-map 本就正确。
- 实现：`crates/dtnext-rules/src/progression/retro.rs:34` 读 `RetroUnlockCost`（缺表回 1）；`:43 unlock_retro_block` 对「未知 block / 已 open / coin<cost」回 false，否则扣 coin 并写 `locked=0/open=1`；`shard/lib.rs:11046` 先规则后 WAL `OP_RETRO_UNLOCK_BLOCK=117`（重放 `:16644`）；响应 `result = if unlocked {0} else {1}`。
- 差异：官方抓包成功响应只有 `playerDataDelta`，没有 `result`；CS 类有 `int result` 但省略时为默认 0 ⇒ 多回 `result:0` 属 wire 冗余、客户端默认值一致，记 WEAK。
- 探针：23 项全 PASS（coin 2→1→0、delta 仅 retro、lock 位翻转、SIGKILL 不双扣、coin=0/重复/未知块 result=1 无 delta、缺 retroId 400、空 retroId 200 result=1、无 ERROR）。

## 3. `/retro/getRetroTrailReward` — OK（M1 修后）

- 契约：`RetroTrailRewardRequest{retroId,rewardId}` → `RetroTrailRewardResponse{items,playerDataDelta}`；type-map 原为 null/plain，本切片用 overrides 补齐（路由 `getRetroTrailReward` vs 类 `RetroTrailReward*` 词序不同）。
- 实现：`crates/dtnext-rules/src/progression/retro.rs:132` 按 `retro_table.RetroTrailList[retroId]` 找 `TrailRewardId`/`StarCount`/`StageList`，逐关 `stage.state` clamp 0..3 求和；已领（`retro.trail[retroId][rewardId] != 0`）回空；领取成功才写 flag；WAL `OP_RETRO_TRAIL_REWARD=118`（重放 `:16664`）。
- 真实档：a001 15 关全 3 星=45 星；1_1..1_5 门槛 10/18/24/30/39，奖励类型 CHAR / VOUCHER_FULL_POTENTIAL / UNI_COLLECTION / FURN / PLAYER_AVATAR。
- **M1（本切片修复）**：`grant_reward` 只有 FURN/CHAR/… 分支，`UNI_COLLECTION` / `PLAYER_AVATAR` 落到 `inventory_add` ⇒ 1_3 的 `uni_set_pizza` 未展开（16 件家具没到账、inventory 仍被写脏）、1_5 的头像没写 `avatar.avatar_icon`。修法见「4. 奖励类型分派修复」。
- 探针：修复前 29 项中 5 项确认缺陷；修复后 92 项全绿（见「验证」）。

## 4. 奖励类型分派修复（M1）

`crates/dtnext-rules/src/economy/grant.rs` 新增两条与参考实现 `inventory.ts:646-676` 同口径的分支：

- `PLAYER_AVATAR`：写 `avatar.avatar_icon[id] = { ts: now, src: "other" }`。
- `UNI_COLLECTION`：读 `item_table.UniCollectionInfo[id].UniqueItem`（打包后实测 55 条收藏包；`uni_set_pizza` 16 条、`Type=15(FURN)`、份数 1..5），按 `ItemType` 枚举名逐条递归 `grant_reward`，份数乘收藏包数量（上限 9999）；缺配置 fail-closed + `warn`。`grant_rewards` 在响应 items 里同样按内容物展开（参考实现 `items:get` 收到的是 uniqueItem 列表）；`retro_trail_reward` 改走 `grant_rewards` 以拿到展开后的 items。
- 影响面：所有走 `grant_reward` 的管线（任务/邮件/活动/回溯）都会正确落点；此前只有回溯轨迹 1_3/1_5 能触发。
- 证据：内容包 `item_table.UniCollectionInfo` 55 条、`uni_set_pizza.UniqueItem` 16 条全 `FURN`；真实档 pizza 家具 20 键合计 30。修复后 `pizzaSum 30→56`、`inventory.uni_set_pizza` 不再出现、`avatar.avatar_icon.avatar_activity_GK={ts:1760000000,src:"other"}`。

## 5. `/retro/getRetroPassReward` — WEAK

- 契约：`RetroGetPassRewardRequest{retroId,activityId}` → `RetroGetPassRewardResponse{items,playerDataDelta}`；type-map 本切片补齐。
- 实现：`crates/dtnext-rules/src/progression/retro.rs:173` 恒 `Ok(vec![])`；net `server.rs:5453` 校验请求后直接回空 items + 空 delta。
- 数据源核查：2.7.71 CS 无 `retroData`；内容包 `ActivityTable/ActivityDetailTable` 无 `RetroData` 字段；参考实现 `retro-manager.ts:169-210` 读 `ActivityTable.activity[].retroData.rewards` 但当前内容包没有该数据 ⇒ 无数据源，空实现且无副作用，记 WEAK；未来内容包出现 retroData 需补真实读取。
- 探针：10 项全 PASS（响应键恰 `[items,playerDataDelta]`、items=[]、delta 空、state/WAL 不变、未知 id 200 空、缺字段 400、坏 JSON 400）。

## 6. 契约元数据修复

- `contracts/type-overrides.json` 30 → 34 条：`/char/changeMarkStar` → `ChangeStarMarkCharRequest/Response`、`/retro/getRetroTrailReward` → `RetroTrailReward*`、`/retro/getRetroPassReward` → `RetroGetPassReward*`、`/storyreview/trailReward` → `StoryReviewGetTrialReward*`（修掉 storyreview.md R5「被后缀误配成 retro 类」）。
- `/char/changeMarkStar` 的 `set` 字段 `required` false → true（handler 缺失即 400）。
- 重生成：type-map 348 paths / 195 both / 6 request_only / 144 unmatched / 34 overrides；contract 315 endpoints / 348 codes / 311 covered / 348 mappings。

## 7. 关联缺口：retro 初始化 seeding（建议另立 MISSING 切片）

- 现象：fresh 账号 syncData 无 `user.retro`；unlock 任意 retro 恒 `result=1`；trail/pass 恒空。全仓 grep 只有路由/规则/读取，没有按 `retro_table.InitRetroCoin=2` / `RetroCoinPerWeek=3` 播种 `retro` 分区。
- 真实档/官服档都有完整 retro 状态（coin=2、31 个 block、trail 部分已领）⇒ 新账号目前完全不可用，应单独记 MISSING 并另立切片（涉及周常刷新与 coin 恢复）。

## 8. 验证

- `tmp/gapaudit/probe.mjs`：**92 项检查全部 PASS、0 缺陷**（unlock 23 / trail 主路径 22 + 边界 7 / pass 10 / changeMarkStar 23 / fresh 7）；修复前为 87 PASS + 5 缺陷确认。
- 回归：`tmp/s176/probe.mjs` 51/0（rlv2 开局链）、`tmp/s174/probe.mjs` 54/0、`tmp/s175/probe.mjs` 19/0（syncData 门控）。
- 质量门：`cargo build --workspace --all-targets` 与 `cargo build --release -p dtnext-bin` 0 warning；`type-map.ps1 -Check` / `contract.ps1 -Check` up to date；`git diff --check` 干净（提交前）。

## 9. 未验证 / 风险

- R1 官方 trail/pass 无成功抓包：`UNI_COLLECTION` 在响应 items 里按内容物展开是参考实现口径；官方若回原收藏包条目，则只有 items 形状差异（状态落点已正确）。
- R2 `changeMarkStar` 对字符串值静默忽略、未知 charId 不报错，与参考实现严格校验略有差异，风险低。
- R3 retro seeding 缺失未修（见第 7 节），fresh 路径的 unlock/trail/pass 结论只证明「无副作用、不报错」。
- R4 未做真机验证；WAL 重放用 SIGKILL 覆盖（沿用既有方法）。
