# 普通作战、编队与代理：客户端路由复核（第九批，2026-11-30）

范围：普通作战开始、继续、结算，保存和读取代理录像，以及两条编队写入，共 **7 条**。均为已实现、需会话鉴权的 POST。`/quest/getAssistList` 已在[第七批](social-support-client-route-ui-2026-11-30.md)覆盖；任务领奖、地图解锁、剧情关及专用战斗入口不计入本批。既有 UI 证据来自 [Windows 2.7.91 的隔离原生操作](pc-client-routes-2026-11-28.md#L55)，其余明确分为当前读码和历史协议。本批未触发在用账号的开战、理智扣除、结算或代理保存。

## 2026-12-12 无种子档补充

Windows 2.8.01，资源 `26-12-04-09-50-50-85827892`，内容哈希 `bd79885223b4f8a09e2e91c9cd8d022d45fbc7ebdfcfd392b350d36bd68835cf`。隔离单 UID 的本服 HTTP 记录。首同步 1 级、理智 82、未命名，命名和编队成功。开战的 `squad.squadId` 传数字被拒，理智不变。传字符串后 0-1 开战成功，理智 76。业务时间从 1797033600 推进到 1797120210 并重启，角色、编队和理智保留，已提交快照序号 25，0-1 开战 1 次、通关 0 次。无日志目录的内存模式也已走到开战。未覆盖原生注册、教学通关、后续主线、养成和代理复刷。

## 优先修的缺口

1. **P1 · 有代理标记不一定有实际录像，开战校验也没有统一检查。** 旧隔离档已实机复现 `hasBattleReplay=1` 但无录像：`getBattleReplay` 回 200 空串，PC 弹「相关的战斗记录已经失效，无法代理指挥」，没有开战或扣理智；用原生结算页保存后冷启动，原生代理能跑完。当前[读取](../../crates/dtnext-rules/src/combat/battle.rs#L4124)仍按独立存储返回空串；[普通代理开战](../../crates/dtnext-rules/src/combat/battle.rs#L1976)检查关卡允许代理，不要求已存录像；[连续代理/代理指挥+](../../crates/dtnext-rules/src/combat/battle/continuous.rs#L155)额外检查三星和标记，仍未校验实际录像。因此依赖客户端先载入录像才能避免无录像开战。本机实证只到「加载拒绝」，未观察到原生绕过这一门槛。建议修复导入时旗标/录像不一致，并在服务端开战校验真实录像，拒绝须不扣理智、不覆盖旧局。[PC 对照](pc-client-routes-2026-11-28.md#L60)
2. **P1 · 保存录像只核对有该战斗号和非空正文，不确认该局已产生合规的代理录像。** [`apply_start`](../../crates/dtnext-rules/src/combat/battle.rs#L1802)在开战时就记最近战斗号，[保存函数](../../crates/dtnext-rules/src/combat/battle.rs#L4075)按进行中或最近记录找到关卡后直接写入非空数据；对普通主线没有额外核对成功结算、三星、未借助战、非演习，也没有基本可读性校验。一条错误录像可替换该关现存的正常录像并维持可代理标志。部分活动另存配置或有附加条件，不把其例外扩展成全域检查。建议以**已结算的同场资格**和协议允许的最小内容检查保护最后一份有效录像。未对现用账号发保存请求，无原生错误录像上传复现。
3. **P1 · 普通开战不保留未结局的凭证；结算回包丢失后也不重发成功回执。** [开战写入](../../crates/dtnext-rules/src/combat/battle.rs#L1802)直接覆盖单一 pending 凭证并按规则扣本场费用，没有原有主动请求的去重/未完成局处理；新的开战成功后，先前凭证不能再正常结算。[普通结算](../../crates/dtnext-rules/src/combat/battle.rs#L2554)对已结算同场回 `result:1`、无原获奖数据，避免重复入账却不能告知客户端第一次已成功。历史连续代理已有[最近回执](../../crates/dtnext-rules/src/combat/battle/continuous.rs#L249)可作对照，但不是普通关卡自动拥有该能力。旧实机确认普通战中退出后，重新登录回大厅、已扣理智不变、看不到继续按钮；客户端超时自动重发是否造成额外扣费/误报尚未复验。建议区分显式开新局与同请求重试，保证同战斗号可安全返还已有结算结果。[退出实机](pc-client-routes-2026-11-28.md#L62)

另有一个尚不能定为界面故障的边界：`squadFormation` 解析 `changeSkill`（兼容 bool/0/1），[网络层](../../crates/dtnext-net/src/server.rs#L2821)仅转交 `slots`，规则更新的是编队自身的槽位。旧原生证据只确认构造时读取干员默认技能并比较，无法证明 `true` 必须更新其他编队、干员默认技能或任务进度。不要为追求字段覆盖而把副作用写猜。[已核证据](quest-rules-notes-2026-11-17.md#changeskill-证据分级)

## 普通代理、代理指挥+ 和历史连续代理

- **普通代理**：预览先 `getBattleReplay`，回放可读取才进锁定阵容；`battleStart` 以 `isReplay` 区分；结束发 `battleFinish`。已有 PC 2.7.91 的读回、开战、自然完成和通关次数增加。
- **代理指挥+**：`battleType=2` 和 `multiple.battleTimes`，当前实现 2–10 场额度，在一次真实客户端战报中结算倍数；仅三星且未接管用所选倍数，两星或接管按单场，战败/中途放弃不扣理智。先进 `battleStart` 后走 `battleFinish`，不是循环调用 `battleContinue`，该专项 UI 未在本批新验。见[设计与时序证据](../design.md#L127)。
- **历史连续代理**：`battleType=1`，`battleContinue` 结算已完成场并可创建下一场。在旧版抓包确认，不是普通/当前代理+退出后的跨重启恢复，也不能从源码存在认定 2.7.91 的界面仍能调用。

## 逐条路由

`*` 为本仓契约必填；`Δ` 为 `playerDataDelta`。PC RVA 来自[原生路由索引](client-route-index.csv)，仅对应 2.7.91 构建。提交、作战、结算分别是不同阶段，HTTP 200 不当成解锁、通关或奖励到账的充分依据。

| 路由 | 客户端入口与触发条件 | 输入 → 输出 | UI 与证据 | 服务端代码 |
|---|---|---|---|---|
| `/quest/squadFormation` | 大厅/战前编队修改成员、技能或模组后离开或切队时保存；`SquadHomeState._SaveSquadFormationIfNeeded @ 0x18072a0` | `squadId`（业务必需）、`slots*`、`changeSkill` → `Δ`；技能变化标志未传进规则，显式保留空槽、拒绝重复/未知实例 | 历史 PC 实机：快捷编队给第四队加嵯峨、风笛，5→7，其余顺序保留，回大厅后仍在。 | [入口](../../crates/dtnext-net/src/server.rs#L2821) · [规则](../../crates/dtnext-rules/src/combat/quest.rs#L172) |
| `/quest/changeSquadName` | 队名编辑框确认；`SquadRenameState._SaveSquadName @ 0x1807ef0` | `squadId`（业务必需）、`name*` → `result,Δ`；全空白拒绝、正常成功码 0 | 历史 PC 实机：第四组改名「路由编队」，原生模型与组名一致。 | [入口](../../crates/dtnext-net/src/server.rs#L2846) · [规则](../../crates/dtnext-rules/src/combat/quest.rs#L226) |
| `/quest/battleStart` | 编队点开始行动/演习，或已载录像的代理开战；`BattleStartController._SendStartBattleService @ 0x28a42f0` | `stageId,usePracticeTicket,squad,assistFriend,isReplay,startTs,pry,battleType,continuous,multiple,isRetro,extra` → `result,battleId,apFailReturn,isApProtect,inApProtectPeriod,notifyPowerScoreNotEnoughIfFailed,Δ`；分别检查普通作战、演习、代理入口条件 | 历史 PC 实机：1-7 演习扣券不扣理智，卡在引导时下一步仍以同一战斗号入场；普通开战理智 853→847。拿到票不代表 Unity 已加载地图。 | [入口](../../crates/dtnext-net/src/server.rs#L4532) · [分片](../../crates/dtnext-shard/src/lib.rs#L4910) · [校验](../../crates/dtnext-rules/src/combat/battle.rs#L1976) |
| `/quest/battleContinue` | 旧国服连续代理中一场结束且还有下一场；当前 PC 无同版服务码/字面量证据 | `data*,battleData` → `result,battleId,apFailReturn,Δ`，本实现有下一战斗号为 1、结束/拒绝时为 0 且号空；按旧场次回执避免再次结算 | **历史协议**：结算一条、创建下一条、同步增量；当前 2.7.91 未实测，普通退出后重登无继续入口。 | [入口](../../crates/dtnext-net/src/server.rs#L4596) · [接收](../../crates/dtnext-rules/src/combat/battle/continuous.rs#L249) · [续场](../../crates/dtnext-rules/src/combat/battle/continuous.rs#L321) · [回包](../../crates/dtnext-shard/src/lib.rs#L5696) |
| `/quest/battleFinish` | 自然结束、战败或确认撤退后，结算场景上传原生报告；`<_SendBattleService>d__21.MoveNext @ 0x1303bb0` | `data,battleData,completeTime,isCheat`（当前主要消费前两者）→ `result`、理智/物品返还、经验/金币倍率、普通/首通/额外/特殊/家具奖、解锁、提示、可选推送及 `Δ`；解密且匹配开战凭证 | 历史 PC 实机：撤退确认后失败继续返回理智；三星可见常规掉落及额外物资、次数增加。只点撤退框「返回」不结算。成功结算也可能是战败，不可将 `result:0` 当作三星。 | [入口](../../crates/dtnext-net/src/server.rs#L4613) · [分片](../../crates/dtnext-shard/src/lib.rs#L5122) · [规则](../../crates/dtnext-rules/src/combat/battle.rs#L2554) |
| `/quest/saveBattleReplay` | 有录像可保存的结算页确认保存代理阵容；`BattleFinishSceneManager._SendSaveBattleLogService @ 0x27f5af0` | `battleId*,battleReplay*` → `Δ`；已知战斗号反查 `stageId` 并保存，已有关卡条目置代理标志；空录像/未知战斗号拒绝 | 历史 PC 实机：普通 1-7 三星结算后保存成功，随后冷启能读回；服务当前未强制要求与 UI 相同的局资格。 | [入口](../../crates/dtnext-net/src/server.rs#L4692) · [分片](../../crates/dtnext-shard/src/lib.rs#L5983) · [规则](../../crates/dtnext-rules/src/combat/battle.rs#L4075) |
| `/quest/getBattleReplay` | 预览启用代理后进编队时先取录像；`StagePreviewState._GoToSquad @ 0x2c877a0`，活动亦可复用同接口 | `stageId*` → `battleReplay,Δ`；按本玩家及关卡取数据，缺失为空串，不代表发生了实际作战 | 历史 PC 实机：空串触发「战斗记录已经失效」，不进作战；实际存档有录像时原生编队锁定，后续开战 `isAutoBattle=true`，自然完成并更新次数。 | [入口](../../crates/dtnext-net/src/server.rs#L4678) · [分片](../../crates/dtnext-shard/src/lib.rs#L5969) · [规则](../../crates/dtnext-rules/src/combat/battle.rs#L4124) |

## 复核依据

- [原生普通作战与录像前后对照](pc-client-routes-2026-11-28.md#L55)、[原生编队](pc-client-routes-2026-11-28.md#L165)，用于证明具体显示、原生路由和读回，而不是宣称重新执行。
- [早期请求与原生 DTO 核验](quest-training-2026-11-17.md#实际验证)仅作为无效参数、空槽、回放及战报的历史协议和边界证据。代理指挥+ 的正式玩法、实现扣费和历史连续代理的分工见[仓库设计记录](../design.md#L127)；本批没有拿同名现行菜单和 2024 旧路由互相代证。

## 第九批修复

- 普通、连续及代理指挥+在接受代理开战前要求关卡的代理标记和实际非空录像同时存在，拒绝不扣理智；导入继续清除悬空的标记。读取不再返回标记已撤销的旧录像。
- 普通录像只接受与当前凭证一致、已结算且符合关卡能力的三星场次；演习、助战、未接管代理和代理指挥+不可替换录像。剿灭和联锁保持专用录像规则；活动附带的手推车、护符等同场配置仍从原凭证保存。这里只做非空和战斗资格检查，不猜测原生录像容器格式。
- 同一次登录内，普通开战网络重试返回原战斗号，不再次扣费。不同请求不会覆盖当前未结算凭证；重新登录仍可开新局。兼容没提供或传 0 的可选 `startTs`。历史连续代理的续场/终局回执不改。
- 普通最终结算在同一持久化操作记录最近的原战报指纹及获奖回执。重试可取回奖励显示而不再次入账；缓存增量如果与当前存档不一致，改发当前增量，不倒退理智、库存等绝对值。回执仅保留本槽位最近一局，不重发一次性推送；专用狩猎结算仍走原有响应路径。

验证：受影响二进制离线构建通过。隔离 HTTP 用本地临时存档确认悬空标记清零、缺录像拒绝且不扣理智、无 `startTs` 的重发返回相同战斗号且只扣一次、同登录的不同请求被拒，以及由 WAL 恢复后重新登录可以开新关；带正值的 `startTs` 同样可去重。没有伪造战报或改动在用账号；此轮未重跑原生三星录像保存、结算回执以及活动录像界面。

第七批与第九批联动：开战成功后如果对方立即撤下助战，同一登录中完整匹配的原生开战请求仍能读回原战斗号，不重新扣费。只在曾通过校验且未结算的同一场开战回执上放宽失效检查；改换槽位／角色／形态／技能或新的开战仍按当前助战校验，分片故障也不会变成回执成功。旧回执未记录原生助战指纹时仍要求槽位有效。
