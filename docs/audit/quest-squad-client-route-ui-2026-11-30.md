# 普通作战、编队与代理：客户端路由复核（第九批，2026-11-30）

范围：普通作战开始、继续、结算，保存和读取代理录像，以及两条编队写入，共 **7 条**。均为已实现、需会话鉴权的 POST。`/quest/getAssistList` 已在[第七批](social-support-client-route-ui-2026-11-30.md)覆盖；任务领奖、地图解锁、剧情关及专用战斗入口不计入本批。既有 UI 证据来自 [Windows 2.7.91 的隔离原生操作](pc-client-routes-2026-11-28.md#L55)，其余明确分为当前读码和历史协议。本批未触发在用账号的开战、理智扣除、结算或代理保存。

## 2026-12-12 无种子档补充

Windows 2.8.01，资源 `26-12-04-09-50-50-85827892`，内容哈希 `bd79885223b4f8a09e2e91c9cd8d022d45fbc7ebdfcfd392b350d36bd68835cf`。隔离单 UID 的本服 HTTP 记录。首同步 1 级、理智 82、未命名，命名和编队成功。开战的 `squad.squadId` 传数字被拒，理智不变。传字符串后 0-1 开战成功，理智 76。业务时间从 1797033600 推进到 1797120210 并重启，角色、编队和理智保留，已提交快照序号 25，0-1 开战 1 次、通关 0 次。无日志目录的内存模式也已走到开战。未覆盖原生注册、教学通关、后续主线、养成和代理复刷。

## 当前实现与待复核项

- **代理录像。** [开战](../../crates/dtnext-rules/src/combat/battle.rs#L1463)和[取录像](../../crates/dtnext-rules/src/combat/battle.rs#L3285)都要求关卡标记和非空正文。[导入修复](../../crates/dtnext-rules/src/save_repair.rs#L200)会清除悬空标记。普通场次在[结算时记录资格](../../crates/dtnext-rules/src/combat/battle.rs#L2208)，[保存时核对同场凭证](../../crates/dtnext-rules/src/combat/battle.rs#L3237)。可存录像的三星场次还要排除演习、助战、未接管代理和代理指挥+。剿灭与联锁有独立规则。非空只能证明有数据，无法保证原生客户端能读出。旧版空录像的弹窗和冷启复刷见 [PC 2.7.91 对照](pc-client-routes-2026-11-28.md#L60)。
- **开战重试。** [分片](../../crates/dtnext-shard/src/quest_battle/start.rs#L27)在同次登录内匹配当前未结算场次。相同请求返回原战斗号且不再扣费，不同请求不能覆盖该场次。重新登录后可以开新局。旧版实机退到大厅后未见继续按钮，见[退出记录](pc-client-routes-2026-11-28.md#L62)。
- **结算重试。** 普通场次[提交时保存最近一次结算回执](../../crates/dtnext-shard/src/quest_battle.rs#L99)。[匹配原战报指纹和对应入口后](../../crates/dtnext-shard/src/quest_battle/receipt.rs#L83)返回原奖励展示，过期增量换成当前增量，不重复入账或重发一次性推送。仅战斗号相同不足以命中缓存。连续代理和专用狩猎有各自的处理路径。
- **编队技能。** [编队入口](../../crates/dtnext-net/src/server/handlers/progression.rs#L18)转交 `squadId` 和 `slots`。`changeSkill` 是否还应影响其他编队、默认技能或任务进度，仍缺同版实机证据。见[已有证据](quest-rules-notes-2026-11-17.md#changeskill-证据分级)。

同版实机还需验证普通关三星保存、冷启复刷、结算响应丢失后的原请求重发和活动录像。分别核对录像能否加载、关卡通关次数、奖励到账次数和客户端最后显示的余额。

## 普通代理、代理指挥+ 和历史连续代理

- **普通代理**：预览先 `getBattleReplay`，回放可读取才进锁定阵容；`battleStart` 以 `isReplay` 区分；结束发 `battleFinish`。已有 PC 2.7.91 的读回、开战、自然完成和通关次数增加。
- **代理指挥+**：`battleType=2` 和 `multiple.battleTimes`，当前实现 2–10 场额度，在一次真实客户端战报中结算倍数；仅三星且未接管用所选倍数，两星或接管按单场，战败/中途放弃不扣理智。先进 `battleStart` 后走 `battleFinish`，不循环调用 `battleContinue`，该专项 UI 未在本批新验。见[设计与时序证据](../design.md#代理指挥与续战)。
- **历史连续代理**：`battleType=1`，`battleContinue` 结算已完成场并可创建下一场。旧版抓包仅证明该续场流程，普通代理和代理指挥+退出后的重启恢复、2.7.91 界面可达性均须另验。

## 逐条路由

`*` 为本仓契约必填；`Δ` 为 `playerDataDelta`。PC RVA 来自[原生路由索引](client-route-index.csv)，仅对应 2.7.91 构建。提交、作战、结算分别是不同阶段，HTTP 200 不当成解锁、通关或奖励到账的充分依据。

| 路由 | 客户端入口与触发条件 | 输入 → 输出 | UI 与证据 | 服务端代码 |
|---|---|---|---|---|
| `/quest/squadFormation` | 大厅/战前编队修改成员、技能或模组后离开或切队时保存；`SquadHomeState._SaveSquadFormationIfNeeded @ 0x18072a0` | `squadId`（业务必需）、`slots*`、`changeSkill` → `Δ`；技能变化标志未传进规则，显式保留空槽、拒绝重复/未知实例 | 历史 PC 实机：快捷编队给第四队加嵯峨、风笛，5→7，其余顺序保留，回大厅后仍在。 | [入口](../../crates/dtnext-net/src/server/handlers/progression.rs#L18) · [规则](../../crates/dtnext-rules/src/combat/quest.rs#L175) |
| `/quest/changeSquadName` | 队名编辑框确认；`SquadRenameState._SaveSquadName @ 0x1807ef0` | `squadId`（业务必需）、`name*` → `result,Δ`；全空白拒绝、正常成功码 0 | 历史 PC 实机：第四组改名「路由编队」，原生模型与组名一致。 | [入口](../../crates/dtnext-net/src/server/handlers/progression.rs#L36) · [规则](../../crates/dtnext-rules/src/combat/quest.rs#L229) |
| `/quest/battleStart` | 编队点开始行动/演习，或已载录像的代理开战；`BattleStartController._SendStartBattleService @ 0x28a42f0` | `stageId,usePracticeTicket,squad,assistFriend,isReplay,startTs,pry,battleType,continuous,multiple,isRetro,extra` → `result,battleId,apFailReturn,isApProtect,inApProtectPeriod,notifyPowerScoreNotEnoughIfFailed,Δ`；代理需有效标记及非空录像，同次登录内相同未结算请求可取原号 | 历史 PC 实机：1-7 演习扣券不扣理智，卡在引导时下一步仍以同一战斗号入场；普通开战理智 853→847。拿到票不代表 Unity 已加载地图。 | [入口](../../crates/dtnext-net/src/server/handlers/combat.rs#L7) · [分片](../../crates/dtnext-shard/src/quest_battle/start.rs#L6) · [校验](../../crates/dtnext-rules/src/combat/battle.rs#L1449) |
| `/quest/battleContinue` | 旧国服连续代理中一场结束且还有下一场；当前 PC 无同版服务码/字面量证据 | `data*,battleData` → `result,battleId,apFailReturn,Δ`，本实现有下一战斗号为 1、结束/拒绝时为 0 且号空；按旧场次回执避免再次结算 | **历史协议**：结算一条、创建下一条、同步增量；当前 2.7.91 未实测，普通退出后重登无继续入口。 | [入口](../../crates/dtnext-net/src/server/handlers/combat.rs#L77) · [接收](../../crates/dtnext-rules/src/combat/battle/continuous.rs#L250) · [续场](../../crates/dtnext-rules/src/combat/battle/continuous.rs#L322) · [回包](../../crates/dtnext-shard/src/quest_battle/reply.rs#L128) |
| `/quest/battleFinish` | 自然结束、战败或确认撤退后，结算场景上传原生报告；`<_SendBattleService>d__21.MoveNext @ 0x1303bb0` | `data,battleData,completeTime,isCheat`（当前主要消费前两者）→ `result`、理智/物品返还、经验/金币倍率、普通/首通/额外/特殊/家具奖、解锁、提示、可选推送及 `Δ`；原请求重试优先核对最近一次回执 | 历史 PC 实机：撤退确认后失败继续返回理智；三星可见常规掉落及额外物资、次数增加。只点撤退框「返回」不结算。成功结算也可能是战败，不可将 `result:0` 当作三星。 | [入口](../../crates/dtnext-net/src/server/handlers/combat.rs#L89) · [分片](../../crates/dtnext-shard/src/quest_battle.rs#L25) · [回执](../../crates/dtnext-shard/src/quest_battle/receipt.rs#L83) |
| `/quest/saveBattleReplay` | 有录像可保存的结算页确认保存代理阵容；`BattleFinishSceneManager._SendSaveBattleLogService @ 0x27f5af0` | `battleId*,battleReplay*` → `Δ`；普通场次要求当前战斗号、结算资格和非空正文 | 历史 PC 实机：普通 1-7 三星结算后保存成功，随后冷启能读回。 | [入口](../../crates/dtnext-net/src/server/handlers/combat.rs#L150) · [分片](../../crates/dtnext-shard/src/combat.rs#L281) · [规则](../../crates/dtnext-rules/src/combat/battle.rs#L3237) |
| `/quest/getBattleReplay` | 预览启用代理后进编队时先取录像；`StagePreviewState._GoToSquad @ 0x2c877a0`，活动亦可复用同接口 | `stageId*` → `battleReplay,Δ`；未置代理标记或正文缺失时返回空串 | 历史 PC 实机：空串触发「战斗记录已经失效」，不进作战；实际存档有录像时原生编队锁定，后续开战 `isAutoBattle=true`，自然完成并更新次数。 | [入口](../../crates/dtnext-net/src/server/handlers/combat.rs#L143) · [分片](../../crates/dtnext-shard/src/combat.rs#L267) · [规则](../../crates/dtnext-rules/src/combat/battle.rs#L3285) |

## 复核依据

- [PC 2.7.91 普通作战与录像](pc-client-routes-2026-11-28.md#L55)及[原生编队](pc-client-routes-2026-11-28.md#L165)记录了旧版界面和读回结果。[历史协议](quest-training-2026-11-17.md#实际验证)和[代理时序](../design.md#代理指挥与续战)分别限定了请求及续场证据的范围。
- 第九批隔离 HTTP 记录确认悬空标记清零、缺录像拒绝且不扣理智、带或不带正值 `startTs` 的开战重试只扣一次、同次登录的不同请求被拒。WAL 恢复并重新登录后可以开新关。该批未重跑原生三星保存、结算回执或活动录像界面。
- 开战后助战被撤下时，同次登录且完整匹配原请求的未结算开战仍可取回原号。改换槽位、角色、形态、技能或开新局时仍需核对当前助战。没有保存原助战指纹的回执仍要求槽位有效。
