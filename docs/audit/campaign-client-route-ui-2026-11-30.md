# 剿灭作战与全权委托：客户端路由复核（第十一批，2026-11-30）

范围：全部 **5 条 `/campaignV2/*`**，均是已实现、需会话鉴权的 POST；5 条有 PC 2.7.91 原生路径引用，也有[同版隔离账号的操作记录](pc-client-routes-2026-11-28.md#L286)。这次对照当前分支与既有实机证据，未新发开战、扣卡或领奖请求。较早[剿灭专项](campaignV2-2026-11-16.md)有协议/WAL 取证，其部分结算使用合成报告，不作为真实通关证据。

## 当前缺口

1. **P1 · 全权委托、突破与当期委托都可能回成功却没写盘。** [扫荡](../../crates/dtnext-shard/src/lib.rs#L6722)、[突破](../../crates/dtnext-shard/src/lib.rs#L6642)和[委托领奖](../../crates/dtnext-shard/src/lib.rs#L6690)直接写在用的分片状态，再走不返回错误的 [`log_record`](../../crates/dtnext-shard/src/lib.rs#L477)。写入失败时，客户端仍可能看到已扣卡、已到账或上限增加，重启后却还原。规则在途出错也没有以分片候选状态统一回滚。正常领取和扣费已有原生正例；故障结论来自当前源码，未在运行服务器制造故障。建议先准备响应与状态，再以检查式日志提交，失败不更新客户端或玩家状态，旧日志读法保留。
2. **P1 · 第九批的开战与结算重试保护没有覆盖剿灭。** [入口](../../crates/dtnext-net/src/server.rs#L4869)解析了 `startTs` 却未下发；[剿灭开战](../../crates/dtnext-shard/src/lib.rs#L4605)每次分配新战斗号，仍使用[单槽战斗凭证](../../crates/dtnext-rules/src/combat/battle.rs#L1802)。原开战回包丢失、客户端重试时可能再扣理智并使原战斗不可结算。[剿灭结算](../../crates/dtnext-shard/src/lib.rs#L4703)没有普通关卡的新回执；[内核](../../crates/dtnext-rules/src/combat/battle.rs#L2590)对已结局拒绝再次入账，但也不返还首次成功结果。这两项未抓到原生重试异常。剿灭的周进度、助战信用和按击杀返还不能沿用普通关卡的字段假设。
3. **P1 · 普通代理与全权委托独立，前者缺录像时还有残留分支。** [剿灭开战规则](../../crates/dtnext-rules/src/combat/battle.rs#L2048)不经过第九批普通关卡的录像存在校验；其[录像保存例外](../../crates/dtnext-rules/src/combat/battle.rs#L4091)也未复核剿灭原生是否允许本局替换录像。历史原生在 `camp_02` 手动撤退后的保存面板报旧战斗记录无法加载，仍能看简报、收到返还并返回。当前导入修复已清理悬空录像标记，**没有**在新版本复现面板错误或证明原生会绕过读取直接开战。全权委托看的是独立的 `sweepMaxKills` 和卡，不依赖旧录像，修复不能令有委托资格的玩家额外要求录像。[历史面板代码栈](pc-client-routes-2026-11-28.md#L334)
4. **P2 · 终端自动聚焦能在发请求之前失败。** 历史 PC 对 `camp_r_33`、`camp_r_34` 都有 `CampaignPage._EventOnWorldViewInited → CameraFocusStage → CampaignWorldView.GetStageView` 缺视图记录，手动跳转仍可打开预览。服务端按[`activeGroupId/open` 与关卡可用性](../../crates/dtnext-rules/src/combat/campaign.rs#L446)刷新，当前包/时钟输出 `camp_r_34`，不能据此断定层级视图已生成。先核对客户端选中的组与实际构建的视图、焦点恢复和资源；不要把它标成接口 404、结算失败或随机切换开放地图。

## 逐条路由

`Δ` = `playerDataDelta`，`*` = 本仓契约必填。显示的「已获/上限」前者是本周已赚到的玉，后者是可赚额度；只升上限不等于发玉。RVA 只对应 PC 2.7.91，列原生调用线索和已观察 UI，不推断未观察的自动流程。

| 路由 | 客户端触发 / 代码 | 输入 → 输出 | 原生表现和边界 | Rust 入口与规则 |
| --- | --- | --- | --- | --- |
| `/campaignV2/battleStart` | 进入可用剿灭关卡预览，确认编队并开始；`BattleStartController._SendStartBattleService @ 0x28a42f0` | `stageId,usePracticeTicket?,squad?,assistFriend?,isReplay?,startTs?` → `result,battleId,apFailReturn,理智保护/战力提示,Δ` | 手动关闭代理、确认后进入龙门外环战斗，理智 813→788；阶段模式固定在开战凭证，不能从该成功推断跨轮换仍按新表结算 | [HTTP](../../crates/dtnext-net/src/server.rs#L4869)，[开战/WAL](../../crates/dtnext-shard/src/lib.rs#L4605)，[开放与判型](../../crates/dtnext-rules/src/combat/battle.rs#L2048) |
| `/campaignV2/battleFinish` | 原生战斗结束或确认放弃后进入作战简报；`<_SendBattleService>d__21.MoveNext @ 0x1303bb0` | `data?,battleData?,completeTime?,isCheat?` → `result,apFailReturn,rewards,diamondMaterialRewards,currentFeeBefore,currentFeeAfter,Δ` 等；当前结算以对应凭证和报告 `data` 为准 | 实战撤退击溃 8，简报显示 8，返还 25 理智，周报酬维持 1800，回到龙门外环预览；次数 0→1，不把它当 400 歼灭或扫荡资格 | [HTTP](../../crates/dtnext-net/src/server.rs#L4907)，[结算/WAL](../../crates/dtnext-shard/src/lib.rs#L4703)，[报告处理](../../crates/dtnext-rules/src/combat/battle.rs#L2545) |
| `/campaignV2/battleSweep` | 关卡已有全权委托纪录、持卡且周报酬未封顶，在预览确认用卡；`CampaignFastBattleState._DoStartFastCamp @ 0x27a35d0` | `stageId*,itemId?,instId?` → 与结算同族：`result,apFailReturn,rewards,diamondMaterialRewards,currentFeeBefore,currentFeeAfter,Δ` 等 | 正常扣 1 卡及 25 理智、实发 330 玉；末次低档仍扣 1 卡，净耗 15 理智、实发剩余 100，显示 1800/1800；检查独立 `sweepMaxKills`，训练不可扫荡 | [HTTP](../../crates/dtnext-net/src/server.rs#L5556)，[封包](../../crates/dtnext-shard/src/lib.rs#L6722)，[判档/消耗/发货](../../crates/dtnext-rules/src/combat/campaign.rs#L899) |
| `/campaignV2/getBreakReward` | 关卡「作战进度」达到至少一档后点单领／一键领取；`CampaignBreakDetailDialog._SendConfirmRewardRequest @ 0x27a08c0` | `stageId*,indexList?` → `feeAdd,items,Δ`；空列表由服务端按可领档处理 | 龙门外环领 100 杀档，金币 +5000、初级作战记录 +5、周上限 1375→1425；领剩余 7 档后 PC 显示 8/8 和 1370/1775，没有增加本周已获玉 | [HTTP](../../crates/dtnext-net/src/server.rs#L5574)，[封包](../../crates/dtnext-shard/src/lib.rs#L6642)，[资格/条目去重](../../crates/dtnext-rules/src/combat/campaign.rs#L735) |
| `/campaignV2/getExMissionReward` | 当期轮换委托条件达到，从「每周报酬」打开委托列表领取；`CampaignMissionState._EventOnCommonObjClicked @ 0x2775c00` | `id*` → `Δ`；服务端附兼容 `feeAdd`，非原生 DTO 必需字段 | 200 歼灭委托从 1 待领变 2 已领，上限 1775→1800，显示 1370/1800；合成玉余额保持 1570，没有独立物品发放 | [HTTP](../../crates/dtnext-net/src/server.rs#L5592)，[封包](../../crates/dtnext-shard/src/lib.rs#L6690)，[资格/周上限](../../crates/dtnext-rules/src/combat/campaign.rs#L801) |

回归顺序：先用隔离存档确认写盘失败不扣卡、不发奖；再用原生正常开战、自然结算和撤退留取回执对照；最后独立验证地图自动聚焦和手动跳转。不要用自写战斗模拟替代原生验收，也不要拿正常响应 200 当故障边界已通过。
