# 主线、隐藏关与沙盘推演：客户端路由复核（第十批，2026-11-30）

范围：第七批助战、第九批编队与作战之外，剩余 **8 条 `/quest/*`**。均为已实现、需会话鉴权的 POST。至此该前缀 **16/16 有逐路由记录**，其中 **15/16 有 PC 2.7.91 原生实测**；唯一未实测的是第九批的历史连续代理。下表全部 8 条均有 PC 2.7.91 路径引用和旧隔离实机记录，部分靠原生回调触发，并非完整手点。此批对照当前 Rust，仅复核、不改业务、不操作在用账号。

## 建议优先修

1. **P1：沙盘确认在日志写失败时仍可先对客户端成功。** 词条保存和里程碑领取共用[非 checked 提交](../../crates/dtnext-shard/src/lib.rs#L2295)。[提交器](../../crates/dtnext-shard/src/commit.rs#L143)在非 checked 分支只记日志后发布内存；[日志写入](../../crates/dtnext-shard/src/lib.rs#L477)不将错误传回。因此可能出现「已经领了」或「词条已保存」，但故障后重启读回旧状态。相比之下主线缓存、记录奖励、特殊剧情奖励走[强制成功写入才发布](../../crates/dtnext-shard/src/commit.rs#L174)的提交器。建议用 checked 路径并验证故障时不回成功、不发布领取或宝石变动。本次为当前源码确认，旧实机只验证正常路径。
2. **P1：里程碑可能只写已领取，没发对应奖励。** [规则](../../crates/dtnext-rules/src/combat/six_star.rs#L260)在检查奖励数据/实际发放前先置 `state=2`。物品档的 `RewardList` 缺失或空时仍会提交；由于[解码器](../../crates/dtnext-rules/src/economy/grant.rs#L61)跳过非表项，混合有效和坏条目的档位也可能只发一部分。已实测的第十五章首档正常；缺配置时的 UI 后果由代码可推及，未证明当前正常内容包含坏档位。建议按档校验完整目录、实际发货或正确完成解锁，再写已领；纯解锁档没有物品弹窗不等于失败。
3. **P2：主线缓存会清掉未能发放的条目。** [实现](../../crates/dtnext-rules/src/combat/quest.rs#L850)跳过解析不了的条目，随后无条件清空 `mainline.cache`。旧档或内容包不全时，仍可能把其他物品领走，但未发的条目没有保留以便重试，界面也只有实际到账项。正常缓存与空缓存均已有原生记录；异常是读码结论。建议保留无法确认发货的条目或整批拒绝，不伪造到账。
4. **P2：历史曲谱已领标记与原生读法不同。** [规则](../../crates/dtnext-rules/src/combat/quest.rs#L763)用 `mainline.record[recordId]` 防止旧整节点再次领，而原生检查逐 `BindStageId` 键。不做迁移时，旧档可能仍显示可领，点后却空回。正常逐关档位实测能领。只有可靠发货证据时才补等价显示标记，不再发一遍。见[旧版迁移边界](quest-reward-alignment-2026-11-15.md#历史错误节点键)。
5. **P2：剧情资格失败没有独立的业务错误。** [规则](../../crates/dtnext-rules/src/combat/quest.rs#L483)已拦截非剧情关、未开放和前置不足，旧“任意关奖励”判定已过时。内部拒绝码只记日志，[HTTP 响应](../../crates/dtnext-shard/src/player/progression.rs#L841)仍是空奖励和通常为空的增量，与合法重读难区分。客户端声明仅有 `rewards`，不能靠凭空新增 `result` 修复；需对照原生错误回调确认标准失败表现。未实测失败回调，不宣称确实卡 UI。

## 逐条路由

`Δ` = `playerDataDelta`；`*` = 本仓契约必填。方法及 RVA 来自 [PC 2.7.91 原生索引](client-route-index.csv)，只适用于该构建。到账数字、地图表现和原生回调来自[隔离实机存档](pc-client-routes-2026-11-28.md#L64)。

| 路由 | 何时由客户端触发 / 原生入口 | 输入 → 输出 | 客户端表现和边界 | 当前 Rust |
| --- | --- | --- | --- | --- |
| `/quest/finishStoryStage` | 纯剧情关（如 10-1「被追逐者」）开始剧情并走完首次剧情流程；`BattleStartController._SendStoryOnlyRequest @ 0x28a4500` 是原生路径引用，不据此断定相对最后一句的发送帧 | `stageId*` → `rewards, pushMessage?, Δ`；无独立 `result` 或 `unlockStages` | 实机走完后显示至纯源石 ×1，`st_10-01.state 0→3`；合法重读不再发首通，后续关卡通过状态增量更新 | [HTTP](../../crates/dtnext-net/src/server.rs#L2919)，[编码与推送](../../crates/dtnext-shard/src/player/progression.rs#L841)，[剧情资格/首通](../../crates/dtnext-rules/src/combat/quest.rs#L483) |
| `/quest/getCowLevelReward` | 特殊剧情节点条件已满足且界面显示「点击领取」；`StagePage.SendGetSpecialStageReward @ 0x2c707c0`，EG-3 通过原生领取回调验证 | `stageId*` → `rewards, Δ` | 实机 EG-3 至纯源石 ×1，`rts` 从 -1 写为当前时间，`fts/val` 保留；普通前置通关不等同于特殊条件达成；当前只读 `S_extraInfo[0].Rewards`，没有多条表项样例，不把选组问题定为已复现 | [HTTP](../../crates/dtnext-net/src/server.rs#L2936)，[编码](../../crates/dtnext-shard/src/player/progression.rs#L920)，[奖励资格和时间戳](../../crates/dtnext-rules/src/combat/quest.rs#L605) |
| `/quest/getMainlineRecordRewards` | 第十章曲谱出现至少一处已达成未领取档；实机点「一键领取」；`ZoneRecordPage.SendGetZoneRecordReward @ 0x2d17380`，前置筛选 `ZoneRecordViewModel.CheckAvailableReward / _CheckRewardAvailable / _CheckRewardGained` | `stageId*` 为字符串数组 → `items, Δ`，物品为带实际 `charGet` 能力的 `ItemGet` | 10-2 展示档点领后技巧概要·卷 1 +5、装置 +3；`mainline.record.main_10-01=1`。第十二章指定磨难档另检查附加任务，普通失败/演习不算通关；历史旧节点可能看着可领却空回 | [HTTP](../../crates/dtnext-net/src/server.rs#L2952)，[编码](../../crates/dtnext-shard/src/player/progression.rs#L941)，[资格](../../crates/dtnext-rules/src/combat/quest.rs#L712)，[发货](../../crates/dtnext-rules/src/combat/quest.rs#L763) |
| `/quest/getMainlineCache` | 场景有主线缓存可领时走关卡预览的原生回调 `StagePreviewState.OnAddedRecieveReward @ 0x2c85250`；空缓存未证明自然可点 | 空对象，无业务字段 → `items, Δ` | 10-2 原生领取回调出现到账页，中级作战记录 ×3、库存 112→115、缓存清空；空缓存原生请求得到空 `items`、库存未变 | [HTTP](../../crates/dtnext-net/src/server.rs#L2971)，[编码](../../crates/dtnext-shard/src/player/progression.rs#L900)，[主线缓存](../../crates/dtnext-rules/src/combat/quest.rs#L842) |
| `/quest/editStageSixStarTag` | 沙盘推演关卡打开词条层，调整后点确认；`SixStarRuneSelectDialog._EventOnConfirmBtnClicked @ 0x2c58ea0` → `_HandleSelectRuneResponse` | `stageId*, selected*`（词条 ID 数组）→ `Δ`；没有即时奖品字段 | 15-3 实机选择冰镇饮料机生命值词条后同步词条，保留另一档，分数仍为 2；同档最多一个，保存配置本身不计分 | [HTTP](../../crates/dtnext-net/src/server.rs#L2986)，[编码](../../crates/dtnext-shard/src/player/progression.rs#L790)，[词条检查](../../crates/dtnext-rules/src/combat/six_star.rs#L88) |
| `/quest/confirmSixStarReward` | 推演里程碑出现已达分数的待领档，点「一键领取」；`SixStarMilestoneDialog._EventOnClaimAllClicked @ 0x2c570b0` → `_HandleClaimAllResponse` | `groupId*, rewardIds*`（里程碑 ID 数组）→ `items, Δ` | 第十五章首档 `main_15_1.state 1→2`、至纯源石 +1；积分来自隔离夹具，未验证从零实战刷分。解锁关卡类型靠状态增量，不应要求也弹物品 | [HTTP](../../crates/dtnext-net/src/server.rs#L3004)，[编码](../../crates/dtnext-shard/src/player/progression.rs#L811)，[计分/领奖](../../crates/dtnext-rules/src/combat/six_star.rs#L148)、[领奖写入](../../crates/dtnext-rules/src/combat/six_star.rs#L216) |
| `/quest/unlockHideStage` | 绿野幻梦实验基地的隐藏关任务达成，点「事件重构」；`HiddenStageDefaultState.SendUnlockHiddenStage @ 0x1f64740` → `_UnlockResp` | `stageId*` → `Δ` | 实机「未知事件01」两项完成后解锁 `act19side_s01`，写 `hideStages.unlock=1` 并建可进入的 `state=0` 节点，打开 DV-S-1「困心」预览 | [HTTP](../../crates/dtnext-net/src/server.rs#L2903)，[编码](../../crates/dtnext-shard/src/player/progression.rs#L773)，[隐藏任务校验](../../crates/dtnext-rules/src/combat/quest.rs#L278) |
| `/quest/unlockStageFog` | 地图存在迷雾节点且达成前置/道具提示，`StagePage.SendUnlockStageFog @ 0x2c70a20`；常驻多索雷斯通过原生解雾回调验证 | `stageId*` → `Δ` | 持有《鬼虎双星》时 DH-S-1 出现在地图，状态 `0`，道具仍 1。当前还分流其他已接入活动的迷雾规则；非这些分支空增量不等同于已解锁，也不能推广为全部迷雾都纯客户端 | [HTTP 分流](../../crates/dtnext-net/src/server.rs#L2873)，[多索雷斯](../../crates/dtnext-rules/src/activities/side_story/act12side.rs#L546)，[其余分流/写盘](../../crates/dtnext-shard/src/stage_fog.rs#L9) |

下一次验收宜分开看「HTTP 回包」「客户端到账/地图刷新」「重启后档位状态」，尤其是沙盘确认；不需要在现用账号上重复写入。


## 积压修复（backlog-fix-20261130）

- 沙盘词条和里程碑领取使用检查式 WAL，写入出错前不发布玩家状态。里程碑配置须对应完整可发物品列表或真实可落档关卡；没完成发放时不写领取状态，不提交同一请求里已准备的其他奖励。没有把纯关卡解锁误判为缺物品。
- 主线缓存逐项发放，只移除已发放项目；无法解析或未完成发放的条目原样留下。失败的收藏包不会部分发放后再保留整包。
- 旧曲谱记录仍拦重复发放；没有对应历史到账事实，不批量补逐关标记。剧情资格拒绝仍按已有协议回空奖励，不擅自添加业务码；原生错误回调尚缺证据。
- 隔离 HTTP：好缓存只入账一次，坏缓存跨重启保留；用 Windows 字节锁造成真实 WAL 写失败，里程碑回复错误、源石和领取标记均不变；解锁文件并重启后正常领取，二次重启确认源石与已领标记持久化。没有重新跑原生界面，也未部署。
