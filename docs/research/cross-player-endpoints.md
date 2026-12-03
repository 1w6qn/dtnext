# 跨玩家与单账号语义不全端点研究

> 任务：task-100（lead，2026-11-12）。只读调研；本文件是唯一交付，未改产品代码、契约或其它文档，未 git。
> 基线：本仓 D:/develop/DoctorateNext HEAD（2026-11-12，含第一百六十五切片后的 building 状态）；官服抓包 tmp/off2/、tmp/off/；客户端反编译 D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/；参考实现 D:/develop/ref/{DoctoratePy,LocalArknights,OpenBachelorS} 与 D:/develop/DoctorateTs。
> 证据分级：**A** = 本机内容包 / 官方客户端 2.7.71 反编译 / 官服存档或抓包直接读取；**B** = 参考实现源码或社区夹具；**C** = 由 A/B 推导、尚未端到端验证。
> 判定沿用审计口径：**MISSING** = 功能整体缺失；**WEAK** = 有实现但官方语义不完整；**DEV** = 实现与客户端类/wire 冲突，或写入永不生效；**OK** = 与官方可观测行为一致。

## 0. 结论速览

| 端点 | 当前判定 | 建议判定 | 单账号可还原度 | 成本 | 一句话结论 |
|---|---|---|---|---|---|
| /invite/sendInvite | MISSING | **MISSING（保持）** | 不可能 | S（保持空操作） | 跨玩家投递不存在；单账号下 200+result0 的空操作是对的，不要伪造 inviteList |
| /invite/processInvite | MISSING | **WEAK** | 部分（本侧删除可还原） | S | 收件方删除逻辑已正确，只是没有"收件"来源；与 sendInvite 一起才成链 |
| /invite/refreshInviteList | WEAK | **WEAK（多账号）/ 单账号无缺陷** | 可完全（空列表即正确） | S | wire 已正确（PlayerEmptyDeltaResponse）；列表靠 playerDataDelta 写入，单账号恒空符合官方可观测 |
| /invite/switchInviteAccept | WEAK | **WEAK（保持）** | 部分 | S | closeAccept 写法正确；入口列表不存在，实际不可达 |
| /building/sendClue | MISSING | **WEAK** | 部分（自环可演示） | S（改身份）/ M（真投递） | 现在把线索 uid 改成 friendId 再塞回**自己**的 receiveStock；官方是写对端存档。单账号可保留自环，但要修身份字段一致性 |
| /building/sendClueAuto | MISSING | **WEAK** | 部分 | S/M | 同上；自动发送沿用的是线索自己的 uid，不是真实好友 uid |
| /building/getAssistReport | WEAK（building.md:78） | **WEAK（保持，修正理由）** | 可完全（数据全在自己账号） | M–L | **不是好友助战聚合，是自己的基建副手日报告**；4 天桶 ts 已与官服一致，缺的是制造/贸易/信赖日聚合 |
| /building/getRecentVisitors | WEAK | **WEAK（保持）** | 单账号：可完全（空列表即真话） | S（空）/ M（多账号） | 现在用好友名片+注册时间伪造访客；官方是真实访客名片+真实访问时间。单账号应返回 [] |
| /building/getInfoShareVisitorsNum | WEAK | **WEAK（保持）** | 单账号：可完全（0 即真话） | S（空）/ M（多账号） | 现在是好友数量；官方是情报分享访客数（抓包 0–5 波动，不是好友数） |
| /building/getInfoShareReward（相邻） | WEAK | **WEAK** | 单账号：可完全（空列表+0 信用） | S/M | 现在把好友列表当"本周访客"发信用；官方入参是访客名片列表 |
| /mailCollection/getList | DEV | **WEAK（DEV→WEAK）** | 不可能完全（无 per-player 解锁源） | S（改真话空）/ M（dnExt 记录） | wire 键 collections/extra 已证实正确；返回全部 92 个是"全解锁"，不是"已收集" |

**五条总判断**

1. 真正跨玩家的只有 invite 与 clue（以及 social 的访客记录）：它们需要**对端账号的存档**，单账号不可能真实还原。单账号的正确行为是"空/无副作用"，而不是拿好友数据顶替。
2. processInvite / switchInviteAccept 的本侧逻辑已经正确，问题只在"没有对端可以投递"。把整条链判 MISSING 应拆开看：行级判 MISSING 偏重，建议 processInvite 降为 WEAK。
3. getAssistReport 的审计理由需要纠正：响应里的制造/贸易/信赖数据来自**自己的基建**（制造站产出、贸易站收益、5 个基建副手的信赖日变化），不是好友助战聚合。因此它是"单账号完全可还原、当前未做"的 WEAK，而不是"无源"。
4. mailCollection 的 wire 已正确，缺的是 per-player 解锁状态：存档没分区、内容包无邮件表（邮件内容由服务端下发）、也没有解锁写入端点。当前"全部 92 个 key"是过度解锁，建议改成真话空列表，再决定是否补 dnExt。
5. 多账号扩展的最小落点是 **net 侧 SocialStore（持久化 JSON）**，不是 shard WAL。WAL 是每玩家存档的日志；跨玩家待投递数据必须在 net 侧持久化（或在目标在线时立即应用），否则重启即丢。

## 1. 判定口径与边界

- **单账号私服**：本仓默认部署是一个账号一个世界；但架构上 net 持有 SocialStore、net→shard 按 uid 路由，shard 内存里可以同时放多个玩家（crates/dtnext-shard/src/lib.rs:4427-4428），因此"多账号"不是不能做，而是**没有跨玩家投递/事务语义**。
- **跨玩家写**：net 的 `send_to_shard` 按请求 uid 找 shard（crates/dtnext-net/src/server.rs:5574-5583）；shard 的 `player_mut(uid)` 只能拿本 shard 内存里的玩家（crates/dtnext-shard/src/lib.rs:10983）。默认单 shard 时同进程内可以读写另一个 uid，但多 shard 时分片可能不同，没有跨分片 RPC。
- **WAL 只覆盖"本账号存档在本次请求内被写"**。跨玩家待投递（目标离线）没有 WAL 落点；要么在 net 侧持久化队列，要么等目标下次请求时再由其自己的 WAL 覆盖应用。
- **"伪造" 的边界**：把好友列表当访客、把全部收藏当已解锁、把线索 uid 改成好友——这些都会让客户端显示"看起来有数据"，但官方语义是错的；单账号下更诚实的空/0 反而与官方冷启动一致。

## 2. invite（多人活动邀请）

### 2.1 官方语义与 wire（A）

客户端类（D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/）：

- `Torappu/PlayerInviteData.cs`：`{ bool closeAccept; bool newInvite; List<PlayerInviteInfo> inviteList; }`
- `Torappu/PlayerInviteInfo.cs`：`{ string uid; int idx; long ts; List<string> msg; }`
- `Torappu/PlayerInviteType.cs`：枚举只有 `ACTIVITY` 一项。
- `Torappu.UI.CommonInviteDialog/InviteRequest.cs`：`{ string inviteId; PlayerInviteType inviteType; string toUid; }`；`InviteResponse : PlayerDeltaResponse { int result; }`
- `Torappu.UI.CommonInviteDialog/InvitedRefreshRequest.cs`：`{ inviteId, inviteType }`；响应类是 `PlayerEmptyDeltaResponse`（只有 delta）——见 `CommonInvitedRefreshHandler : SortInfoHandler<InvitedRefreshRequest, PlayerEmptyDeltaResponse>`。
- `Torappu.UI.CommonInviteDialog/ProcessInviteRequest.cs`：`{ inviteId, inviteType, fromUid, fromIdx, operate }`；`ProcessInviteResponse : PlayerDeltaResponse { int result; }`
- `Torappu.UI.CommonInviteDialog/InvitedSettingRequest.cs`：`{ inviteId, inviteType, operate }`；`InvitedSettingResponse : PlayerDeltaResponse { int result; }`

存档结构（A）：`invite[inviteType][inviteId] = PlayerInviteData`，即
```json
{"invite":{"ACTIVITY":{"act3autochess":{"closeAccept":false,"newInvite":false,"inviteList":[]}}}}
```
官服档样本：`tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`（同目录 observe/first-syncData.json、last-syncData.json 也同形），只有 `invite.ACTIVITY.act3autochess`，列表为空；真实档 `D:/develop/DoctorateTs/data/user/databases/1.json` **没有 invite 顶层键**（该账号没参与过多人活动）。本机所有官服同步/抓包中 `inviteList` 都是空数组，没有真实邀请信样本（A）。

官方行为（由客户端类 + 参考实现 B 推断，缺少 sendInvite 抓包）：
- sendInvite：把 `PlayerInviteInfo{uid=发送者, idx=?, ts, msg[]}` 追加到**目标账号**的 `invite[type][id].inviteList`，把目标 `newInvite` 置 true，并把目标存档的变化通过 playerDataDelta 推给目标；发送方只回 `result:0`。
- refreshInviteList：只回 delta；列表来自 PlayerData.invite 的既有状态，服务端不会再单独返回列表。
- processInvite：接收方按 `(fromUid, fromIdx)` 从自己的 inviteList 删掉那条；`operate` 是接受/拒绝。
- switchInviteAccept：写 `closeAccept = (operate == 0)`。

参考实现：`D:/develop/DoctorateTs/app/game/modules/multiplayer/multiplayer-actions.ts:282-348`（getInviteList / switchInviteAccept / processInvite）；`routes.ts:292-343` 的 sendInvite 只回 `result:0`、不投递（源码注释自认没有真实多人）。

### 2.2 本仓现状

- net 桩：`crates/dtnext-net/src/server.rs:3077-3087` refreshInviteList 直接回 `invite_refresh_list_body(EMPTY_DELTA)`；`:3088-3096` sendInvite 回 `invite_send_body(0, EMPTY_DELTA)`（不投递、不写目标）；`:3097-3115` processInvite 解析后转发 shard；`:3116-3134` switchInviteAccept 转发 shard。
- 规则：`crates/dtnext-rules/src/multiplayer/invite.rs:42-60` `switch_invite_accept`（operate==0 → closeAccept），`:62-97` `process_invite`（从自己的 invite[type][id].inviteList 删 `(uid==fromUid && idx==fromIdx)`）；无 sendInvite 规则函数（invite.rs 模块注释 :10-11 明确 refresh/send 无状态可写）。
- shard：`crates/dtnext-shard/src/lib.rs:6510-6543` invite_switch_accept（写后 log OP_INVITE_SWITCH_ACCEPT=125），`:6545-6581` invite_process（写后 log OP_INVITE_PROCESS=126）；WAL 常量 `crates/dtnext-shard/src/persist.rs:1032-1034`；重放 `lib.rs:15940` / `:15967`。
- 契约：`contracts/endpoints.json:7722` refreshInviteList、`:7769` processInvite、`:7842` sendInvite（response result+delta）、`:7902` switchInviteAccept；请求结构 `crates/dtnext-contract/src/generated.rs:4665-4740`。
- 审计：`docs/audit/session.md:82-86`（#47 mailCollection DEV、#48 processInvite MISSING、#49 refreshInviteList WEAK、#50 sendInvite MISSING、#51 switchInviteAccept WEAK）；`session.md:21` 建议 sendInvite 写目标 inviteList 并推双方 delta。
- 附带发现（耐久性）：invite_switch_accept / invite_process 是**先改状态、后写 WAL**（lib.rs:6519-6535 / 6555-6573），与多数 handler "先 log 再 apply" 相反。若进程在状态已改、WAL 未落之间崩溃，重启重放会丢这次变更。若将来扩展 invite，应先改成 log-before-apply。

### 2.3 单账号私服可行方案

- **结论：不可能真实还原。** 单账号没有"另一个账号的存档"可写；官方可观测状态就是 inviteList 空、newInvite=false、closeAccept 可写。当前 refresh/send 的空响应在单账号下与官方冷启动一致，不应为了"看起来有邀请"而伪造 inviteList。
- **建议保持 sendInvite = MISSING**：功能确实不存在，但单账号不会观察到缺陷；不要新增假邀请。
- **processInvite 建议降为 WEAK**：它的本侧删除逻辑正确、有 WAL、可重放；不可达的原因是上游没有投递。把它判 MISSING 会把"正确的半侧"也否掉。
- **多账号（若以后做）最小实现**：
  1. 同 shard（默认单 shard）：在 shard 内 `player_mut(target_uid)` 写目标 inviteList；WAL payload 带上 targetUid，新增重放分支按 target 应用；仍需解决"目标不在本 shard"的情况。
  2. 推荐：在 net 侧 `SocialStore`/`dtnext_rules::social::SocialState` 扩展 pending invite 收件箱（按 toUid 分键，含 type/inviteId/fromUid/fromIdx/ts/msg），`SocialStore::update` 已做 tmp+rename 原子落盘（crates/dtnext-net/src/social.rs:43-67）。目标下次 refreshInviteList/syncData 时由 net 取出、发给目标 shard 应用并清理；应用请求内部按既有 WAL 模式先 log 后 apply，从而"目标的应用"是可重放的。
  3. 全局 social actor：`docs/audit/session.md:197-198` 建议的"跨玩家命令由协调者串行执行"，最干净但改动大。
- **WAL 回答**：内存 registry 重启即丢，不能作为唯一投递队列；跨重启必须持久化（SocialStore JSON）或在目标在线时立即应用。WAL 不是跨玩家日志，但一旦目标自己的请求应用了投递，那次请求的 WAL 会覆盖它。

### 2.4 风险

- 伪造 inviteList 会让客户端显示并不存在的邀请，且 processInvite 删掉后无任何后续结算（官方接受邀请可能触发活动侧逻辑），比空列表更糟。
- 同一邀请重复投递需要按 `(type,id,fromUid,ts)` 去重；当前无去重键。
- invite 分区含数组，状态层会整体写 Raw 叶子；跨玩家合并时不能只 merge 对象，必须整段读改写（规则注释 invite.rs:13 已说明）。

## 3. clue（会客室线索）

### 3.1 官方语义（A）

- 线索对象（官服抓包 `D:/develop/DoctorateTs/reference/tmp/building_getClueBox.json`）：`{id,type,number,uid,name,nickNum,chars,inUse,ts}`；receiveStock 里 uid 是**发送者**，ts 是过期时间（now+expiredDays）。
- 发送请求（`building_sendClue_req_1066.json`）：`{"friendId":"100566259","clueId":"230847132#36#1668311759"}`——目标是好友账号，线索 id 里带原主人 uid/序号/时间。
- 发送方奖励：内容包 `clue_data` 的 `transferBonus=20`（A；与抓包无关，D:/develop/DoctorateTs/data/excel/clue_data.json 可复读）。接收方按当日接收次数发 `receiveTimeBonus`（1→15、2→10、3→5），过期 `expiredDays=10`。
- 好友/线索好友端点：`tmp/off/.../clueFriendList.json` 的 `{"result":[{"uid":"100566259","level":120}],"starFriendList":["100566259"],"playerDataDelta":{...}}`；getClueFriendList 的列表用于选择发送对象。
- clueBox 响应（官服）`{"box":[...], "playerDataDelta":{"modified":{"pushFlags":{"hasClues":...}}}}`；空账号 `tmp/off/.../clueBox.json` 回 `{"box":[],"playerDataDelta":{"modified":{},"deleted":{}}}`。

### 3.2 本仓现状

- 规则：`crates/dtnext-rules/src/base/clue.rs:787-841` `send_clue`/`send_clue_inner`：从**自己** ownStock 移除线索，`clue["uid"]=friend_id`、`ts=now+expiry`，push 进**自己**的 receiveStock，再 `+transfer_bonus` 社交点、推进 SendClue 任务。`:844-870` send_clue_auto 取 ownStock 第一条、friend_id 用线索自身 uid。
- 接收：`:882-927` receive_clue_to_stock 把 receiveStock 的线索移到 ownStock，按当日次数发 receiveTimeBonus；这部分是"收到别人的线索"的本侧逻辑。
- 常量：`clue.rs:54-95` / `:98-130` 从内容包 `clue_data` 读 InventoryLimit/OutputBasicBonus/TransferBonus/RecycleBonus/ExpiredDays/ClueTypes，缺省 transfer 20。
- net：`crates/dtnext-net/src/server.rs:469-506` SendClue/SendClueAuto，请求字段来自 `BuildingMeetingClueAutoSendClueRequest`（clueId/clue_id 兼容 + friendId）。
- shard：`crates/dtnext-shard/src/lib.rs:19001-19120` clue_response（Send/SendAuto 等）；WAL OP_CLUE=27（persist.rs:210），重放 lib.rs:14088。
- 审计：`docs/audit/building.md:56-57` 判 MISSING，`:176-179` 记录"无跨玩家投递，把线索塞自己 receiveStock；修法是保留 self-inject fallback，shard 增加按 uid 的收件箱投递，friend_id 直接当 uid"。

### 3.3 单账号私服可行方案

- **可部分还原**：单账号没有对端，官方"好友收到线索"不可观测。当前 self-inject 保持 UI 可用（线索从 ownStock 消失、社交点增加、任务推进），但存在**身份不一致**：`uid` 被改成 friendId，而 `name`/`nickNum`/`chars` 仍是自己的。客户端 clueBox 会显示 name/nickNum（抓包条目含这两个字段），因此"发给好友后自己箱子里出现一封写着好友 uid、自己名字的信"是可观察的语义错误。
- **最小改法（S，单账号）**：在 net 已能取好友名片（`social_profiles`，server.rs:5588-5599）的前提下，把 friend 的 nickName/nickNumber（以及助战 chars 如需）作为请求字段传给 shard；规则层写线索时用这些字段覆盖 name/nickNum。若不想改请求结构，至少不要伪造 uid，而是把线索留在自己的 receiveStock 并保留原 uid（让 UI 显示"来自自己"），比 uid/name 混搭更一致。
- **多账号（若以后做）最小实现**：同 shard 时直接写目标账号的 MEETING receiveStock（`player_mut(target)`），WAL payload 带 targetUid；跨 shard 时把线索投递放进 SocialStore 的 per-uid 收件箱，目标下次 `getClueBox`/sync 时应用。接收方信用需要目标自己结算（receiveTimeBonus），不能由发送方代发。
- **TransferBonus=20 的来历**：内容包 `clue_data.TransferBonus`（A），不是抓包；本仓已数据化，方向正确。

### 3.4 风险

- self-inject 若不改身份字段，会持续产生"好友 uid + 自己名字"的脏数据；将来接入真投递时需要区分"自环 fallback"与"真实接收"，否则无法回溯。
- 发送方 +20 信用是即时入账；官方接收方另发 15/10/5。单账号自环不会产生接收方信用，属于可接受的功能缺失，但应在审计说明"这是单侧演示"。
- 自动发送用线索自身 uid 作为 friendId，若自己线索的 uid 本就是自己，会把线索发回自己；官方语义是发给好友列表中的某位（或按线索 uid 反查好友）。需要真实好友映射才有意义。

## 4. social（访客 / 情报分享 / 留言板）

### 4.1 官方语义（A）

- `/building/visitBuilding`：请求 `{friendId}`；响应类 `Torappu/VisitBuildingResponse.cs` 包含 `Snapshot snapshot`、`List<VisitorInfo> visitorList`、`ItemBundle[] rewards`、`int notice`。访问者获得访客信用，**被访问方**记录本次访问（访客名片、访问时间）。
- `/building/getRecentVisitors`：响应 `List<Visitor>{uid,nickName,nickNumber,secretary,secretarySkinId,level,ts}`（`Torappu/BuildingGetRecentVisitorsResponse.cs`）。官服抓包 `D:/develop/DoctorateTs/reference/tmp/building_getRecentVisitors_res_1012.json` 等有 1–5 条真实访客，`ts` 是真实访问时刻（如 1730532644），不是注册时间。
- `/building/getInfoShareVisitorsNum`：响应 `{num}`（`BuildingMeetingClueGetInfoShareVisitorsResponse.cs`）。抓包 `building_getInfoShareVisitorsNum.json=5`、res_1014=3、res_1030=4、res_1046=1、res_1061=0；tmp/off2/…/infoShareNum.json 为 `{"num":1}`。数值随访问波动，**不是好友数**；与 `receiveInfoShareReward` 的访客列表配套，语义应为"本周/近期情报分享访客数"（C：由抓包变化+端点配对推断，未在客户端找到计数公式）。
- `/building/getInfoShareReward`（相邻）：响应 `list: List<VisitorInfo> + delta`；访客名片含 `uid/nickName/nickNumber/level/avatar{type,id}/ts/alias`；抓包 `building_getInfoShareReward_res_1074.json` 有 7 条真实访客（ts 2024-12-14 前后）。参考实现（B）按有效访客数发信用（会客室 `socialReward.search += friendCount × FriendSlotInc`，封顶 creditInitiativeLimit）；本仓当前沿用该口径，但把好友列表当访客列表。
- 留言板：`clue_data.messageLeaveBoardConstData`（A）：`visitorBonus=30`、`visitorBonusLimit=300`、`visitorToWeek=10`、`visitorPreWeek=10`；房间 `leave` 里 `sp{lastWeek,lastWeekSum,thisWeek,thisWeekSum}` 记录周访客/信用。抓包 `tmp/off2/.../recentVisitors.json={"visitors":[]}`（该账号无访客）。

### 4.2 本仓现状

- `/building/visitBuilding`：net 只在"对方是真实好友"时转发 shard（`crates/dtnext-net/src/server.rs:1173-1203`），shard `crates/dtnext-shard/src/lib.rs:5441-5450` 记 WAL OP_VISIT_BUILDING=45 后调 `dtnext_rules::visit_building`（`crates/dtnext-rules/src/base/meeting_board.rs:436-511`）。规则只给**访问方**加 visitorBonus 信用、限制每日 10 次/同一好友每日 1 次（dnExt.meetingBoard.visitCredit*），**完全没有写被访问方的访客记录**。契约 `contracts/endpoints.json` 的 visitBuilding 响应 `response_layout` 只有 `playerDataDelta`（`crates/dtnext-contract/src/generated.rs:7831-7835` 也只有 delta），客户端类里的 snapshot/visitorList/rewards/notice 都没有返回。
- `getRecentVisitors`：net `server.rs:1157-1172` 取 `social_friend_profiles`，用 `recent_visitor_entry`（`server.rs:5719-5729`）把好友名片转成访客，`ts = profile.registerTs`（注册时间），与官方"真实访问时间"不符。
- `getInfoShareVisitorsNum`：`server.rs:1143-1155` 直接返回 `social_friend_ids(uid).len()`——好友数冒充访客数。
- `getInfoShareReward`：`server.rs:1102-1141` 用好友名片列表当 `validList`，shard/rules 的 `get_info_share_reward`（meeting_board.rs:346-420）按 `friend_count × per_visit` 加 `socialReward.search`；好友越多，白拿信用越多，且列表里的 ts 是注册时间。
- 留言板：`meeting_board.rs:5-14` 自述"留言板访客明细未建模——私服无真实访问"，`sp.thisWeek` 只读不写；`visit_building` 不更新它。
- 审计：`docs/audit/building.md:63-64` 判 WEAK（num=好友数量；用好友 profiles 伪造 visitors）；`:78` getAssistReport WEAK；`:184-185` 汇总"无社交图，全部用好友 profiles/好友数伪造"。

### 4.3 单账号私服可行方案

- **单账号**：没有其他玩家访问，官方可观测就是 `visitors: []` 和 `num: 0`（官服 off2 抓包正好是空列表/1，但那是该账号有 1 个访客；冷启动账号应为空）。当前用好友列表伪造，不但语义错，还会随好友数变化；建议改成真话空列表/0。成本 S。
- **多账号（若以后做）最小实现**：在 `SocialStore`/`SocialState` 增加 `visits: BTreeMap<hostUid, Vec<VisitRecord{from,ts,...profile snapshot}>>`，`/building/visitBuilding` 在 shard 成功给访问者计信用后，由 net 写一条 visit（host=friendId, from=uid, ts=now, profile 快照）；`getRecentVisitors` 读自己 host 的记录（截断最近 N 条）；`getInfoShareVisitorsNum` 统计本周/近期访客数；留言板 `sp.thisWeek` 同步累加。SocialStore 已有原子 JSON 落盘，跨重启可恢复；记录按 `(host,from,day)` 去重即可幂等。
- **官方 visitBuilding 响应**：若要完全对齐，还需要返回被访问方的 `snapshot`（好友基建快照）与 `visitorList/rewards/notice`。这需要跨玩家读目标存档并序列化快照，成本 M–L；当前契约只声明 delta，改它要动契约与 shard，不建议在本轮做。
- **口径建议**：`getRecentVisitors` 与 `getInfoShareVisitorsNum` 在单账号下应判"OK（返回真话空）"或至少"WEAK 但可接受"；当前伪造数据的状态不宜长期保留。

### 4.4 风险

- 把好友当访客会让客户端"最近访客"和"情报分享奖励"随好友数虚增；好友越多越偏离官方。
- 若以后实现访客记录，必须把"访问者奖励"与"被访问者记录"分开：前者在当前请求内改访问者存档（WAL 已覆盖），后者要么走 SocialStore，要么等被访问者下次请求再应用。
- 官方的 `num` 计数窗口（本周/近 7 天/未领取）尚未由抓包严格确定；实现前应先确定窗口，避免频繁归零。

## 5. getAssistReport（基建副手报告）

### 5.1 官方语义（A）

**这是本报告最重要的一处纠正**：`/building/getAssistReport` 不是"好友助战产出聚合"，而是**玩家自己基建最近 4 个游戏日的副手报告**。

客户端证据：
- `Torappu/BuildingAssistReportResponse.cs`：`{ List<BuildingDailyReport> reports }`
- `Torappu/BuildingDailyReport.cs`：`{ long ts; Dictionary<string,BuildingManuFactureItemReport> manufacture; Dictionary<string,BuildingTradingReport> trading; List<BuildingFavorReport> favor }`
- `Torappu/BuildingManuFactureItemReport.cs`：`{ int count; int time }`；`BuildingTradingReport.cs`：`{ int count; int order }`；`BuildingFavorReport.cs`：`{ int charInstId; List<int> favorChange }`
- `Torappu.Building.UI.Assist/AssistReportState.cs:154-156` 用 `PlayerData.data.building.assist`（副手 charInstId 列表）；`:488-497` `GetAssistantUnlock` 用 `BuildingData.assistantUnlock`；`Torappu/PlayerBuilding.cs:37` 存档字段 `public List<int> assist`。
- 内容包 `building_data`（A）：`assistantUnlock=[1,1,3,4,5]`（5 个副手槽）、`assistFavorReport=1647288000`（常量时间，不是玩家数据）。
- `Torappu/BuildingData.cs:2516` 有 `assistFavorReport` 时间常量；UI 是 `AssistReportDailyView` → `AssistReportManuView/ShopView/FavorView`，按 `report.ts` 显示日期。

官服抓包（A）：
- `tmp/off2/8c3d577f-774f-4116-9d21-75e2281b122c/assistReport.json`：4 个 report，`ts = 1794427200 / 1794340800 / 1794254400 / 1794168000`（依次 -86400；1794427200 = 2026-11-12 04:00 +08，正好是抓包时间 2026-11-12T03:33Z 当天的 04:00 日界）；`manufacture`：`{"2002":{"count":20,"time":95999},"3003":{"count":18,"time":77760}}`；`trading`：`{"4001":{"count":6000,"order":6}}`；`favor`：3 条 `{charInstId:1/35/14, favorChange:[25570,25570]}`。
- `D:/develop/DoctorateTs/reference/tmp/building_getAssistReport.json` 与 res_1066/1070/1165/1319/1549：`ts` 起 1725739200 连续 4 天；`manufacture` 有 3003×100（time 250754）、2003/3223 等；`trading` 4001 count58000 order37；`favor` 恰 5 条，charInstId 288/290/251/267/280，favorChange 如 [5750,6000]，上限 25570。
- 键的含义：`manufacture` 的键是**产出物品 id**，不是槽位 id——2002=初级作战记录、3003=赤金（item_table 实测）；`trading` 的键 4001=龙门币。`favor` 的 charInstId 是**本账号**的干员实例 id（1/35/14/288…，不是其他玩家 uid），favorChange=[before,after] 是副手信赖值的日变化，25570 是上限。
- 因此数据来源 = 自己基建的制造站产出（按物品累计数量 + 生产时长）、贸易站收益（龙门币数量 + 完成订单数）、5 个副手的信赖日增量；与好友无关。任务卡里"manufacture 是 slotId→{count,time}"应修正为"itemId→{count,time}"。

### 5.2 本仓现状

- `crates/dtnext-shard/src/lib.rs:19486-19493` `local_day_boundary`（UTC+8 04:00 日界）；`:19495-19516` `get_assist_report_response` 返回 4 个 `{ts:boundary+[0,-86400,-172800,-259200], manufacture:{}, trading:{}, favor:[]}`。时间桶已与官服一致（第一百六十五切片修的就是旧 `now+[0,-1,-2,-4]`）。
- 入口：net `crates/dtnext-net/src/server.rs:726-741` → shard `lib.rs:5127-5132`；契约 `contracts/endpoints.json:1802-1830`（request 空、response reports json + delta）。
- `docs/audit/building.md:78` 判 WEAK，但描述"真实统计来自好友助战聚合，单账号无来源"**与客户端/抓包不符**：数据全在自己账号，单账号完全可还原；应改为"自身基建日聚合未实现"。
- 同节 `building.md:12` 说"真实助战统计仍无源"也应同步修正。

### 5.3 单账号私服可行方案

- **可完全还原**（原则上）：官方响应不需要其他玩家数据；只要本仓按日记录自己的制造/贸易/副手信赖变化即可。
- **成本 M–L**，原因不是"缺数据源"，而是"缺日聚合点"：
  1. 用 dnExt 建 4 天环形桶（如 `[building,assistReport,{dayTs}]`）：`manufacture: {itemId:{count,time}}`、`trading: {goldItemId:{count,order}}`、`favor: [charInstId, before, after]`。
  2. 在制造/贸易/信赖变化发生时累加：制造产出（grants/processPoint 结算点）按 item 增 `count`，按实际生产秒数增 `time`；贸易结算按 gold item 增 `count`，每完成一单 `order+1`；副手信赖变化在信赖增加点记录 before/after（5 个副手）。
  3. 跨日时（04:00 边界）把当前累计值归档到新日桶，保留最近 4 天；读取端直接读桶，空桶返回空对象。
  4. 顺序要求：所有累加必须在 WAL apply 之后（或与主状态同一事务）执行，重放时确定性一致；离线挂机跨日时，按官方语义把生产量归到实际生产跨越的日期（无法精确时取结算日，记为已知偏差）。
- **不确定项**：`count`/`time` 的精确口径（是否只统计制造站、是否包含副产物、time 是生产秒还是墙钟秒）没有官方文档；抓包里 `time=95999`（≈26.7h）超过单日 24h，说明它是**多条生产线累计秒数**而非墙钟；实现前建议先用一个可控账号对照抓包验证。`trading` 的 `order` 是完成订单数还是接单数亦需验证。
- **替代方案（更小成本）**：只实现 `favor`（副手信赖变化本来有 intimacy 模块）和 `manufacture/trading` 为空；这至少让客户端显示"有报告"。但仍是 WEAK，不建议在审计中升级为 OK。

### 5.4 风险

- 若把"日聚合"做成"当前房间累计值"，会与官方"过去 4 天"语义不符；必须按日分桶。
- 离线/跨日边界（04:00）与服务器冻结时间（frozen_time）组合时，桶的归属要固定测试。
- 25570 是信赖上限；favorChange 的 before/after 应该是百分比/数值？抓包显示 25570（≥200% 的表现值），实现前需确认本仓 intimacy 的数值口径，否则 UI 显示会不符。

## 6. mailCollection

### 6.1 官方语义与 wire（A）

- 客户端请求 `Torappu/MailCollectionGetListRequest.cs` 无字段；响应 `Torappu/MailCollectionGetListResponse.cs`：
  `[JsonProperty(PropertyName="collections")] public List<string> unlockIdList;`
  `[JsonProperty(PropertyName="extra")] public List<MailArchiveItemData> extraData;`
  即当前 wire 键 `collections`/`extra` 是**正确**的。
- 内容包 `display_meta_table` 的 `MailArchiveData.MailArchiveInfoDict` 恰 **92 条**（如 mail_ap_2019_amiya，字段 id/type/sortId/displayReceiveTs/year/dateDelta/senderId/title/content/rewardList）；`consts.funcOpenTs=1737518400`。这是**目录**，不是玩家解锁状态。
- 存档：真实档 `D:/develop/DoctorateTs/data/user/databases/1.json` 与官服 `tmp/off/.../syncData.json` 都没有 mailCollection/mailArchive 分区；客户端有 `Torappu.UI/MailArchiveUnlockPushMsg.cs` 推送类，说明解锁状态是服务端推送（或随 delta 下发），不是客户端持久化的玩家数据。
- 内容包没有 mail 表（63 表清单无 mail_table；邮件内容由服务端 live-ops 下发），因此**无法从内容包推导邮件 id → 收藏 id 的解锁关系**。

### 6.2 本仓现状

- shard `crates/dtnext-shard/src/lib.rs:10404-10440` `mail_collection_snapshot`：读 package 的 `MailArchiveInfoDict` 全部 `Key`，返回 `{"collections":[92 个 key],"extra":[]}`——把**目录全部**当成已解锁。
- net `crates/dtnext-net/src/server.rs:3009-3020` 转发；契约 `contracts/endpoints.json:7586-7604`（空 request、response MailCollectionGetListResponse）。
- 审计 `docs/audit/session.md:82`: #47 判 DEV，并已纠正"字段名错"是假阳性；真实缺陷是 per-player 解锁无存档落点。`session.md:23`、`docs/audit/README` 记录 0 代码改动、DEV 保留。
- 无 dnExt 记录、无解锁写入端点。

### 6.3 单账号私服可行方案

- **可完全还原：不可能**（没有 per-player 解锁来源时）。但"正确的冷启动行为"可还原：没有任何已收邮件 → `collections: []`、`extra: []`。当前返回 92 个全部解锁，属于过度解锁；改成空列表成本 S，且与官方新账号/未收邮件账号一致。
- **若要保留可观测的收藏内容**：
  1. S：先改成空列表（诚实）；若产品希望"收藏室可浏览"，那是产品选择，不是官方语义，应在 UI/文档说明。
  2. M：dnExt 记录 `["mail","archiveUnlocked"]` 数组；在服务端创建/投递邮件时，如果邮件 id 命中 `MailArchiveInfoDict` 的 key（或邮件条目带 archiveId），append 并推送 `MailArchiveUnlockPushMsg` 等价的 delta。风险：内容包无 mail 表，邮件 id ↔ 收藏 id 的映射关系未验证；需要先抓一封官服邮件确认字段。
  3. M：若本仓已有邮件历史/收件箱存档（需另查 mail 端点实现），从"收到过的邮件 id"推导 unlock；同样依赖 id 映射。
- 建议判定：**DEV → WEAK**。理由：wire 正确（因此不是 DEV 的"字段名错"），但把目录当解锁是语义过宽；DEV 通常用于"写入永不生效"，这里写入是生效的（只是全解锁），判 WEAK 更准确。

### 6.4 风险

- 改成空列表后，客户端收藏室会变空；这是官方冷启动的真实状态，但可能被误认为"功能坏了"，需要在切片说明中写清楚。
- 若以后补 dnExt，必须同时补"解锁推送"才有动态效果；否则只能下次登录看到。
- 92 个 key 的列表顺序是否重要未验证；当前按内容包 dict 遍历顺序返回，客户端可能自行排序。

## 7. 横向架构与取舍

### 7.1 数据归属

| 数据 | 归属 | 当前落点 | 跨玩家写是否可行 |
|---|---|---|---|
| inviteList / closeAccept | 目标玩家存档 | 目标玩家 save 的 invite 分区 | 需写目标存档（同 shard 或待投递队列） |
| clue ownStock/receiveStock | 玩家自己存档 | building.rooms.MEETING | 同上 |
| 访客记录 / 情报分享访客数 | 被访问玩家（逻辑上） | 无落点（现在用好友伪造） | 可放 net SocialStore，不必写目标 save |
| 留言板 sp.thisWeek/lastWeek | 玩家自己存档 | building.rooms.MEETING.leave | 被访问方更新，需跨玩家或下次请求 |
| getAssistReport | 玩家自己存档 | 无日聚合（现在空壳） | 不需要跨玩家 |
| mailCollection 解锁 | 玩家自己（服务端判定） | 无（现在目录全量） | 不需要跨玩家 |

### 7.2 推荐分层

1. **单账号真话层（S，建议先做）**：recentVisitors→[]、infoShareNum→0、mailCollection→[]（或保留目录但标注产品选择）、getAssistReport 保持空壳但修正审计理由、clue 自环身份一致性。
2. **net 侧社交账本（M）**：SocialStore 增加 visits / infoShareVisitors / pendingInvites / pendingClues；所有跨玩家"通知类"数据先写这里（持久化 JSON），目标下次请求时读取或应用。它是唯一不依赖 shard 拓扑的落点。
3. **目标存档应用（M）**：若要让目标客户端立刻看到 invite/clue，需要把 pending 数据在目标请求内应用到目标 save，并走目标自己的 WAL（log-before-apply）。这要求同 shard 或新增跨分片 RPC；默认单 shard 下可做。
4. **日聚合层（M–L）**：assistReport 的 4 天桶；独立于社交，纯本账号数据。

### 7.3 明确不做

- 不伪造 inviteList / 访客 / 收藏解锁来"让 UI 有内容"；单账号空态是官方的真实冷启动。
- 不在 net 层直接改目标存档（当前 sendInvite 就是不敢写而 stub；直接写会绕开 shard 单写者与 WAL）。
- 不把 WAL 当跨玩家队列：WAL 是每玩家日志，离线目标的待投递必须另存。

## 8. 建议判定汇总（给审计）

| 路由 | 审计现判定 | 建议 | 主要理由 |
|---|---|---|---|
| /invite/sendInvite | MISSING | 保持 MISSING | 单账号无对端；空操作是正确可观测行为 |
| /invite/processInvite | MISSING | **WEAK** | 本侧删除逻辑正确且有 WAL，只缺投递 |
| /invite/refreshInviteList | WEAK | 保持 WEAK（单账号可视为 OK） | wire 正确；列表靠 delta，单账号恒空 |
| /invite/switchInviteAccept | WEAK | 保持 WEAK | closeAccept 正确但入口不可达 |
| /building/sendClue | MISSING | **WEAK** | 单账号自环可用；身份字段不一致；真投递缺失 |
| /building/sendClueAuto | MISSING | **WEAK** | 同上 |
| /building/getAssistReport | WEAK | 保持 WEAK（修正理由） | 时间桶已对齐；自身基建日聚合未实现；非好友数据 |
| /building/getRecentVisitors | WEAK | 保持 WEAK | 伪造好友为访客；单账号应空 |
| /building/getInfoShareVisitorsNum | WEAK | 保持 WEAK | 好友数冒充访客数；单账号应 0 |
| /building/getInfoShareReward | WEAK | 保持 WEAK | 同上；信用会随好友数虚增 |
| /mailCollection/getList | DEV | **WEAK** | wire 正确；全量目录≠已解锁；无 per-player 源 |

## 9. 证据复现

- 客户端类：`D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/` 下 `Torappu/PlayerInviteData.cs`、`PlayerInviteInfo.cs`、`PlayerInviteType.cs`、`Torappu.UI.CommonInviteDialog/*.cs`、`Torappu/BuildingAssistReportResponse.cs`、`BuildingDailyReport.cs`、`Torappu.Building.UI.Assist/AssistReportState.cs`、`Torappu/MailCollectionGetListResponse.cs`、`Torappu/BuildingGetRecentVisitorsResponse.cs`、`Torappu/BuildingMeetingClue*.cs`、`Torappu/VisitBuildingResponse.cs`。
- 官服抓包：`tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`（invite 空列表）、`tmp/off2/8c3d577f-774f-4116-9d21-75e2281b122c/assistReport.json`（4 桶）、`recentVisitors.json`（`{"visitors":[]}`）、`infoShareNum.json`（`{"num":1}`）、`D:/develop/DoctorateTs/reference/tmp/building_getAssistReport.json` 及 res_1066/…、`building_getRecentVisitors_res_1012.json`、`building_getInfoShareReward_res_1074.json`、`building_getInfoShareVisitorsNum*.json`、`building_getClueBox.json`、`building_sendClue_req_1066.json`、`clueFriendList.json`。
- 内容包：`data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`（63 表；display_meta_table 的 92 条收藏；building_data 的 assistantUnlock/assistFavorReport）；excel dump `D:/develop/DoctorateTs/data/excel/{display_meta_table,clue_data,building_data,item_table}.json`。
- 本仓代码：`crates/dtnext-net/src/server.rs:1143-1203/3009-3020/3077-3134/5574-5583/5719-5729`；`crates/dtnext-rules/src/{invite.rs:42-97,clue.rs:54-130/787-841/882-927,meeting_board.rs:346-511}`；`crates/dtnext-shard/src/lib.rs:{19486-19516,10404-10440,6510-6581,4427-4428,10983}`；`crates/dtnext-contract/src/generated.rs:4665-4740/7831-7835`；`contracts/endpoints.json:{7722,7769,7842,7902,1802-1830,7586-7604,3196-3258}`。
- 审计：`docs/audit/session.md:82-86`、`docs/audit/building.md:56-57,63-64,78,176-185`、`docs/audit/session.md:197-198`。

## 10. 未验证 / 未做

1. invite 没有 sendInvite/processInvite 的官服抓包；官方投递行为由客户端类 + 参考实现推断（B/C），"index 从哪来、msg 内容格式"未验证。
2. getInfoShareVisitorsNum 的计数窗口（本周/近 7 天/未领取）未确定，只知数值随访问波动且与 getInfoShareReward 列表配套。
3. getAssistReport 的 count/time/order 精确口径未验证；特别是 time 是否含副产物、是否跨日归属，需可控账号对照。
4. mailCollection 的邮件 id ↔ 收藏 id 解锁关系未验证（内容包无 mail 表）；当前建议先改真话空列表。
5. 多账号投递只做了架构论证，未实现；跨 shard 的 RPC 不存在，默认单 shard 才能同进程读写目标玩家。
6. 本报告未改任何代码/契约/其它 docs，也未 commit；临时 case 未新增。
