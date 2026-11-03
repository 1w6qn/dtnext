# 03 · Stronghold-Protocol 与 Stronghold-Protocol-Remake 调研（原生活动服 + Web 仿真）

> **调研对象 A（下称 SP）**：`D:\develop\DoctorateTs\reference\Stronghold-Protocol`
> Python 标准库服务端 + Windows 原生 C++ 客户端插件，卫戍协议活动「原生模拟器」。
>
> **调研对象 B（下称 RM）**：`D:\develop\DoctorateTs\reference\Stronghold-Protocol-Remake`
> 作者已停止开发的浏览器复刻：客户端研究 + 生成数据 + Node 房主权威联机。
>
> **调研口径**：只读快照；未运行任何服务、测试或脚本（除行数/体积量测）；未修改两个参考仓库。
>
> **规模实测**（`Get-Content | Measure-Object`）：
> - SP 服务端 70 个 `.py` / 16,011 行；插件 1 个 `.cpp` 1,065 行 + 67 个 `.inc` 11,861 行 + 50 个 `.h` 3,342 行
> - RM `web/` 97 个 `.js` / 40,615 行 + 38 个 JSON / 22.26 MB；`tools/` 275 个 `.js` / 21,181 行 + 240 个 `.py` / 28,986 行
>
> **证据等级**：【读码】= 源码直接可见；【文档】= 仓库 README/docs 自述；【量测】= 本机对该快照的只读统计；【推断】= 由读码与协议常识推出、未复现；【未验证】= 无环境复现。

---

## 一、结论先行

1. **SP 不是高性能服务端，但它是「一致性写得极认真」的服务端。**
   运行时是 `ThreadingHTTPServer` + **单条全局 SQLite 连接** + **一把 `RLock`**（storage.py:13）：网络层多线程、状态层全串行。
   它真正的价值在**命令回执 / 幂等 / 分域账本 / 按收件人投影**，而不是并发吞吐。
   → 我们应抄它的一致性模型，绝不抄它的并发与存储形态。

2. **它把幂等做成了三级，三级各有明确触发条件。**

   | 级别 | 键 | 解决的问题 |
   | --- | --- | --- |
   | ① 传输级 | `requestId` + 整包 body 指纹 | HTTP 重试/丢 ACK 重发（storage.py:31-39） |
   | ② 领域级 | `(actor, scope, requestId)` 回执表 | 同一房间内跨路由的重复提交（multiplayer.py:167-188） |
   | ③ 结算级 | `(matchSequence, seat, phase, round)` + 指纹 | **客户端换新 requestId 重发 `SelfBattleFinishUp`**（multiplayer_completion.py:1-7） |

   第 ③ 级是本仓库最值得抄的一条：作者发现"HTTP 幂等挡不住重复结算"，于是单独立了一个相位账本。

3. **回执即视图本体，因此回执永不淘汰。**
   每个 POST 的 ACK 就是该玩家完整房间视图（含 `selfState` 全量棋盘），原样入库、重放零计算（multiplayer.py:167-188）。
   代价：`receipt_codec.py:5` 明写 "No receipt is expired"；而心跳也是一条命令（5 秒一次）。
   ⇒ 每 5 秒/人 = 写一整份房间 JSON + 一条可能数百 KB 的回执。作者用 zlib + BLOB 存储止血，但没有 TTL。

4. **时钟推进不用后台定时线程，而是"搭便车"。**
   `RoomServer.service_actions()` 调 `rooms.tick()`（http_service.py:222-224），即 socketserver 主循环默认 0.5 s 一次。
   为了不全表扫，另建**派生时钟索引表** `multiplayer_room_clocks(tick_at, view_at)` + 三个触发器：
   保存时顺手写入精确的下一截止点，tick 只 `SELECT ... WHERE tick_at<=now`（multiplayer_clock.py:12-36、91-97）。
   注释明确写了"不要加忙轮询线程"（multiplayer_clock.py:53-56）。

5. **房间状态是单列 JSON 整聚合。**
   `multiplayer_rooms(id, code UNIQUE, state TEXT)`（multiplayer.py:47-48）。
   每条命令 = 解析整个房间 JSON → deepcopy → 引擎改写 → 整份 dump 回写（multiplayer.py:435-475）。
   正确性与故障隔离好，但 **per-command 成本 O(房间大小)**，且是纯 Python CPU。

6. **"协议投影"被显式隔离成只读一层。**
   权威 domain state → `Protocol.project(state)` 出声明式原生 DTO（protocol.py:1-5 自述"不是官方二进制编解码器"）
   → `project_room(protocol, room, seat)` 按**收件人**出 TeamStatus/场景 DTO（multiplayer_projection.py:1-4 明写"投影只读，不能授权对旁观席位的写入"）。
   领域状态、DTO、传输三者互不污染，投影可当纯函数测试。

7. **客户端桥接不是 socket，是 WinHTTP 轮询 + 客户端预写日志。**
   C++ 插件起**一个后台 worker 线程**（native_multiplayer_transport.inc:118-186）：`pending` 队列 + `condition_variable`；
   有序命令可聚合成批量（≤16 条、≤900 KB、同 route、仅战斗类 fire-and-forget，:139-140）；
   **发送前把 journal 落盘**（:146），配合服务端回执达成"崩溃重启后不重发也不丢"；
   退避 `min(10000, 500<<retries)`（:117）；轮询节奏按相位自适应 **battle 2000 ms / boss 200 ms / 其它 500 ms**（:172）；
   用 `serverTime` + `GetTickCount64` 做客户端时钟估计（:167）。

8. **RM 是另一条路线，且把它做成了"可验证的工程"。**
   浏览器跑完整模拟（`web/` 22.26 MB JSON + 6.39 MB JS，`mode/rules.js` 启动即 `await` 约 30 个 `fetch`）；
   联机由**房主 Node 单线程**权威计算（tools/room_server.js），浏览器只提交运营命令、渲染主机快照。
   它的**每房间 Promise 串行队列** `serialize(room, fn)`（room_server.js:43）是这套方案里最简洁的 actor 模型。

9. **RM 可复用度最高的其实不是代码，而是"流程"。**
   确定性 bench（固定种子 `0x51a7f00d`、固定负载、30 预热 + 180 采样、p50/p95/max/longtask、结果挂 `window.__PERF_RESULT__`）；
   **负结果照样记录**（分层缓存只降渲染均值 5.5%、p95 不动，performance-baseline.md:63）；
   生成物 `--check` 漂移检测；数百个 `_*_smoke.js` 断言。
   "先定预算 → 改一层 → 同负载复测 → 记录反例"的做法，比它任何一段代码都值钱。

10. **明确不可取（详细论证见 §3.2）**：
    整聚合 JSON per-command；单 SQLite 连接 + 全局锁；回执无界增长且存整份视图；每请求新开 participant 数据库；
    轮询全量快照广播；启动即 eager 加载 28 MB 数据；模拟与渲染耦合在同一个 `engine.js`；联机态只存内存无续局。

---

## 二、事实与证据

### 2.1 可运行性：这个快照跑不起来【未验证】

| 事实 | 证据 |
| --- | --- |
| 根目录只有 `src/`、`deploy/`、README；**`server-data/` 不存在** | 【量测】根目录列表 + `Test-Path` |
| 服务端启动必需 `cn-autochess.json`，默认在仓库根 `server-data/` | 【读码】src/server/__main__.py:12 |
| 还额外要求 `server-data/cn-autochess-blackboard-repair.json` 参与 build id 计算 | 【读码】http_service.py:19-21 |
| 原因是 `.gitignore` 排除了 `server-data/`、`research/`、`docs/`、`tests/` | 【读码】.gitignore:26-30 |
| 结论：**源码可读、证据链不可读、服务不可启动**；README 引用的 `research/recording-reviews/...` 也不在快照内 | 【推断】由上两条推出 |

→ 本报告所有"运行时行为"结论均为读码结论，没有实机观测。

### 2.2 服务端并发模型

| 事实 | 证据 |
| --- | --- |
| HTTP = `ThreadingHTTPServer` 子类 `RoomServer`，一连接一线程 | http_service.py:8、222-230 |
| 全局单连接 `sqlite3.connect(..., check_same_thread=False)` + `threading.RLock()` | storage.py:13 |
| **所有**数据库读写都在 `with self.lock` 内 | storage.py:21、24、33、74；multiplayer.py:43、69、79 |
| 停服语义：`server.daemon_threads=False`，且每请求 `settimeout(10)` | deploy/server/manage.py:348-352 |
| 请求体上限 1 MiB、强制 `application/json`、拒绝带 `Origin` 的浏览器请求 | http_service.py:138-142 |
| 响应压缩：解析 `Accept-Encoding` q 值，≥4096 B 才 gzip(level=1)，带 `Vary` | http_service.py:86-92；multiplayer_transport.py:75-89 |
| 鉴权分层：`/health` 开放 / multiplayer 路由由参与者 Bearer 自证 / 其余 legacy 路由仅回环且需 32+ 字符 operator token / 非回环绑定强制要求 token | http_service.py:30-61 |
| 周期任务走 `service_actions()`（serve_forever 主循环内，0.5 s 级），无独立定时线程 | http_service.py:222-224；multiplayer_clock.py:53-56 |

**三个串行点**：

1. 全局 `store.lock` 把**所有房间的所有写操作**排成一队；
2. GIL 下 deepcopy/dump 大 JSON 是纯 CPU 时间；
3. `ParticipantSolo.session()` 每个请求新建 `Store`（新 sqlite 连接）再关（participant_solo.py:41-75）——连接建立与 WAL 初始化落在请求热路径。

### 2.3 SQLite 与 WAL 用法

- `PRAGMA journal_mode=WAL` + `PRAGMA synchronous=FULL`（storage.py:14）。
  选 FULL 而非 NORMAL：宁可每次 commit 等 fsync，也不接受掉电丢最后一条命令——与"回执是唯一真相"自洽。【读码 + 推断】
- 表结构极小：`runs(id,state)`、`commands(run,id,fingerprint,reply)`（storage.py:15-16）。
- 多人侧：`multiplayer_participants / rooms / receipts / room_faults`（multiplayer.py:45-54）+ 派生时钟表（multiplayer_clock.py:15-25）。
- **写事务形态统一**：`BEGIN IMMEDIATE` → 读旧回执 → 执行 → `UPDATE ... state` → `INSERT ... receipt` → `commit`，异常 `rollback`（storage.py:34-50；multiplayer.py:171-188）。
  `BEGIN IMMEDIATE` 让"检查-然后-写"在库级先拿写锁，杜绝同 id 并发双执行。
- **业务拒绝也算一条已提交结果**：native 路径用 `SAVEPOINT native_command` / `ROLLBACK TO` 回滚领域改动，仍返回合法视图与 200（multiplayer.py:492-508），避免客户端 RRP 变成"未知错误"。
- **故障隔离**：tick 中单房间抛 `DomainError` 只回滚该房间，写 `multiplayer_room_faults` 并给房间打 `fault`，其余房间继续（multiplayer.py:1216-1227）。
- **无 `VACUUM`、无回执清理 SQL**；只有时钟索引表会被 `DELETE / INSERT OR REPLACE`（multiplayer_clock.py:26、87）。【读码 全仓 grep】

### 2.4 一致性：回执、去重、重连

- **传输级**：`requestId` 1-128 字符；指纹 = `sha256(dump({op,payload}))`；同 id 不同指纹 → `request_id_conflict`（storage.py:31-39）。
- **领域级**：scope 取 `create-room` / `join:<code>` / `profile` / `roomId`；命中回执则解压回放旧 ACK，并可用 `replay_projection` 把旧 ACK 的 DTO 重投影到当前局面（multiplayer.py:167-188、509-545）。
- **结算级**：`terminalReceipts[key] = fingerprint`，另存 `compatibleFingerprints`（实例 ID 迁移后的历史等价指纹）；不一致 → `conflicting_round_report`（multiplayer_completion.py:31-36、73-75）。
- **两道额外防重复**：`stale_multiplayer_generation`（客户端 `generation` 必须等于房间当前代际，multiplayer.py:462-463）；`replayed(terminal)` / `special_replayed(...)`（multiplayer.py:454-457）。
- **证明式 ACK（proof-bound ack）**：`saved_exit_ack` 用一条 SELECT 同时取 `activity_profiles` + `runs` + `native_session_commands` 三行，
  要求该 `requestId` 的回执真实存在、scene/run/catalogHash/policyVersion 全一致，才回一个只读 finish-service ACK（native_session.py:244-272）。
  注释强调"读操作绝不顺手写库/不调 profile getter"。
- **客户端侧配合**：journal 先落盘再发（native_multiplayer_transport.inc:146，注释 "Immutable receipt saved before its first byte can be sent"）；
  journal 自带 1 MiB 上限与字段白名单（native_pending_journal.h:10-13）。
  ⇒ 服务端幂等 + 客户端 WAL = 事实上的 exactly-once。
- **重连不伪造状态**：断线不假装 Unity 还活着，改按"两轮宽限"有序退出，个人结算留给回来的人（multiplayer_reconstruction.py:1-10、79-93）；
  在线租约 12 s = 两个 5 s 心跳 + 抖动（:10）。

### 2.5 阶段时钟与房间推进

- 状态机：`building → confirm → strategy → protocol_start → loading → preparation / special → battle_countdown → battle → help / boss → result`。
  每次换相位 `generation += 1` 并追加 `phase` 事件（multiplayer.py:201-209、333-383）。
- 四个时间字段：`deadlineTs`（当前相位截止）、`settleAfterTs = deadline+5`（battle/help 宽限）、`idleDeadlineTs`（大厅闲置 900 s）、`lastSeenTs`（在线租约）。
- `deadlines()` 把"下一件该做的事"算成**房间内所有候选时间的最小值**：在线租约超时、大厅闲置、相位截止、
  Boss 时间轴第 `lastSeq+1` 步（100 ms RevStep 追帧）、准备视图返回屏障（multiplayer_clock.py:39-82）。
- `tick()`：只取 `due()` 的房间 id，逐个 `BEGIN IMMEDIATE` 微事务；无变化只 `schedule()` 重写索引，有变化才 `_save()`（multiplayer.py:1174-1215）。
- 这套"派生索引 + 触发器失效 + due 查询"本质是**给单进程倒退版调度器做索引**：思想可借，实现要换（见 §3.1）。

### 2.6 多人房间：并发与隔离

- **参与者认证**：注册返回 `participantId`(uuid4 hex) + `secrets.token_urlsafe(32)`；
  库里只存 `sha256(token)`，查到后 `hmac.compare_digest` 二次校验（multiplayer.py:61-84）；Bearer 长度 32-128 才进入哈希查询。
- **房间**：4 席上限；6 位数字房码（`secrets.randbelow`）+ `code UNIQUE`；`roomId` 为 uuid4 hex。
  一个参与者同时只能在一个房间——创建/加入时**全表扫描所有房间 JSON** 检查（multiplayer.py:215、264）。
- **按收件人投影**：`_view()` 对每个请求者独立组装：
  - 只回自己的 `selfState`；只回 `recipients is None or 自己 seat 在内` 的事件（multiplayer.py:365-366）；
  - 观战席看 `watchSeat` 的公开棋盘（`observedBoard` 只含 charChess/equipChess/trapChess/positions/bonds + stageId，丢私有商店/RNG）；
  - "原生视图"模式下 `history`、`bossTimeline.reports` **先剔除再复制/压缩**（multiplayer.py:369-374）。
- **单参与者数据库**：`participant-solo/<actor>/stronghold.sqlite3`，目录 0700、文件 0600；
  落盘前检查 symlink / Windows reparse point 防重定向（participant_solo.py:33-60）；
  但**每个请求新建 `Store` 连接、`finally` 关闭**（:56、75）。
- **广播不是真广播**：只生成事件与 `bossTimeline` 游标，靠客户端下一次 GET/命令 ACK 拉走（multiplayer.py:548-566）。没有 push 通道。

### 2.7 插件 ⇄ 服务端协议与"协议投影"

- **传输**：WinHTTP，`WinHttpSetTimeouts(500,500,1000,1000)`、禁重定向/Cookie/认证、开 gzip 解压、响应体 8 MB 上限、单次读 10 s 预算（native_multiplayer_transport.inc:81-95）。
  **不是自定义二进制协议**，而是 `http://host:16680/bridge/<activity>/...` 上的 JSON。
- **线程模型**：单 worker 线程 + `mutex` + `condition_variable`；休眠 `min(250ms, 到下次允许 IO 的时间)`，有待发有序命令时立刻醒（:126-134）。
- **批量聚合**：仅"连续前缀 + 同 route + 可批量（战斗类 fire-and-forget）+ 无 cookie 等待"，上限 16 条 / 900 KB（:139-140）。
  服务端按序执行、第一条失败即停，**未执行的后缀留在客户端**（multiplayer_transport.py:55-72 注释：别在外面再包一层事务，回执本身已是每命令事务）。
- **游标**：`X-Stronghold-After-Event / After-Step / Step-Epoch`；服务端对"超前游标"回退为全量重放而不是跳过（multiplayer_transport.py:26-33）；
  `X-Stronghold-Native-View: 1` 触发服务端裁历史以缩 ACK。
- **重试策略**：5xx/408/429 → 指数退避 `min(10000, 500<<min(retries,4))`；4xx 当业务失败，弹队列但保留 identity；
  401/403 直接置 fault 并保留身份（不重注册）（native_multiplayer_transport.inc:175-180）。
- **时钟**：服务端每次回 `serverTime`，客户端用 `GetTickCount64` 增量推进并取 `max`，避免回拨（:167、:220）。
- **投影链**：`engine.apply(state, op, args)` 写权威 state（engine.py:359）→ `Protocol.project(state)` 出 DTO，每条 message 附 `protocolId` 与 `compatibility` 说明（protocol.py:107-110）→ `project_room(...)` 出多人视图。
  **投影是纯读；服务端从不因为"投影看起来合法"而接受一个写。**

### 2.8 Remake：Web 仿真、房主权威、数据流水线

- **架构**：浏览器内 `engine.js`(211 KB) + `mode.js`(326 KB，**由 13 个源文件拼接生成**) 跑 Canvas2D 战场与规则；
  联机时**房主 Node 单线程**给每名玩家起独立 VM（`tools/lib/room-game-runtime.js`），浏览器只发运营命令、收快照渲染。【文档】docs/spec/architecture.md:5-13、59-62
- **并发**：`serialize(room, fn) = (room.gameQueue||Promise.resolve()).then(fn)`——每房间一条 Promise 链，
  单线程下天然免锁且保证房间内顺序（room_server.js:43）；战斗用 `setInterval(50ms)` + `tickQueued` 把 tick 也塞进同一条队列（:313）。
- **幂等**：每人 `lastSequence/lastCommand`；`(sequence, JSON key)` 重复 → 回当前快照 `applied:false`；
  否则必须 `sequence === last+1`，不然 `409 SEQUENCE_MISMATCH`；写操作还要求 `expectedRevision === gameRevision`，否则 `409 STALE_GAME_STATE`（room_server.js:225-227、257-258）。
- **传输细节**：请求体 ≤4 KiB（:138）；协议/客户端版本不匹配直接 409（:141）；JSON 响应 ≥1024 B 且协商 gzip 才压（level 1，:129-133）；
  静态资源弱 ETag + `must-revalidate` + 304 + 流式 gzip（:297-308）；`requestTimeout/headersTimeout = 10s`（:311）；`maxRooms=64 / maxGamePlayers=8`（:21-23）。
- **轮询节奏**：客户端页面隐藏 2000 ms / battle 100 ms / 其它 500 ms（web/room-game.js:399）；大厅 2 s。【文档】docs/development/multiplayer.md:138
- **带宽自述**："普通开场轻负载样本单次快照 gzip 约 6,157 字节，10 次/秒 ≈ 61.6 KB/s/远端观看者；这是样本不是上界"。【文档】multiplayer.md:82
- **分发形态**：加入者的**静态资源全部来自自己本机**，只有白名单 API 经 EasyTier 无 TUN 端口转发到房主（multiplayer.md:30、60）。
  "资源本地、状态走通道"这个切分对私服很实用。
- **数据流水线**：`tools/` 240 个 Python + 275 个 JS 生成器/审计器：`data/ArknightsGameData` + APK/OBB + prefab 提取 → 按规则编译 → `web/*.json` + 图片；
  关键产物支持 `--check` 漂移检测（build_mode_rounds / build_source_battles / build_enemy_encounters 等）。【文档】docs/development/toolchain.md:29-78
- **性能工程**：固定种子 `0x51a7f00d`、负载 64 干员 / 320 敌人 / 1500 弹道 / 4000 粒子 / 200 次·秒 范围事件、30 预热 + 180 采样、
  每样本独立 rAF、p50/p95/max + Long Tasks API；预算 p95 ≤6 ms 模拟 / ≤16.7 ms 帧 / ≤512 MB。【文档】performance-baseline.md:14-66；architecture.md:123
- **弱点**：房间与战斗**只存内存**，重启全丢、无主机迁移、无磁盘续局；4 席；无真实四人带宽/弱网验收。【文档】architecture.md:76、89；multiplayer.md:152

---

## 三、对「高性能明日方舟私服」的启示

### 3.1 建议直接采纳（要模式，不要实现）

| 模式 | 证据 | 在 DoctorateNext 落地时怎么改 |
| --- | --- | --- |
| 三级幂等（传输 id → 领域回执 → 结算相位账本） | storage.py:31-39；multiplayer.py:167-188；multiplayer_completion.py:31-75 | 保留三级语义；**回执值存"结果摘要 + 视图游标"**，不存整份视图；结算键沿用 `(match, seat, phase, round)`，指纹只取关键字段 |
| 业务拒绝也是已提交结果 | multiplayer.py:492-508 | 用保存点/子事务实现"拒绝留痕且可回放"，避免客户端重试风暴 |
| 客户端预写日志 + 服务端幂等 = exactly-once | native_multiplayer_transport.inc:146；native_pending_journal.h:10-12 | 客户端 SDK 先落盘 `requestId+payload` 再发；服务端回执须能**按 entity+seq 范围查**，不要只靠全局唯一 id |
| 按收件人投影、只读、不授权写 | multiplayer_projection.py:1-4；multiplayer.py:333-374 | 领域模型 ↔ 客户端 DTO 用显式 mapper；投影入参带 `viewer`；权限只在命令入口校验一次 |
| 事件带 recipients + 事件游标 | multiplayer.py:195-199、365-366；multiplayer_transport.py:12-33 | 广播改"事件日志 + 游标拉取"，天然支持重连补发；游标超前回退全量，绝不跳帧 |
| 派生时钟索引 + 触发器失效 + due 查询 | multiplayer_clock.py:12-36、91-97 | 思想照抄（把"下次该做什么"物化成可索引小列）；实现换成**事件驱动时间轮/最小堆 + 单写者**，避免 0.5 s 扫表 |
| 单房间微事务 + 故障表隔离 | multiplayer.py:1216-1227 | 每对局是独立一致性单元；坏存档进隔离表并出指标，不能拖垮进程 |
| 证明式 ACK（不信任客户端声明） | native_session.py:244-272 | 任何"结算/退出/领奖"确认必须反查到**某条已提交回执**，否则拒绝；读路径不写库 |
| 压缩协商与静态缓存 | multiplayer_transport.py:75-89；room_server.js:129-133、297-308 | 状态小包 ≥4 KiB 才压（level 1、尊重 q 值、带 Vary）；资源走 ETag/304 + 流式 gzip |
| 基准与证据纪律 | performance-baseline.md:14-66 | 先写死负载与预算（同机/同 DPR/同视口），改一层测一层；**负结果也记录**；生成物加 `--check` 门禁 |

### 3.2 必须绕开的反模式

1. **整聚合 JSON per-command**（storage.py:21-22；multiplayer.py:163、435）
   房间/存档是一个 TEXT 列，每条命令全量 parse+dump。→ 改行级表或 append-only 事件 + 周期快照；热路径禁止全量序列化。
2. **单 SQLite 连接 + 全局 RLock**（storage.py:13）
   网络线程再多，状态层也只有一条队。→ 单写者线程/actor 队列 + 分片独立连接；读走 WAL 只读连接；`RLock` 不是并发方案。
3. **回执存整份视图且永不淘汰**（receipt_codec.py:1-10）
   心跳也是命令 ⇒ 写放大 + 表无界。→ 回执存 `{结果码, 变更摘要, 视图版本}` + TTL/水位淘汰；心跳/纯读快照**不应产生回执行**。
4. **每请求新建数据库连接**（participant_solo.py:56、75）
   → 连接池或按 actor 长连接，配合租约回收。
5. **轮询全量快照广播**（RM 100 ms×快照；SP GET 全视图）
   O(玩家 × 快照) 每 tick，且 ACK 本身是全视图。→ 服务端字段级 diff / 兴趣管理，客户端插值预测；把"状态通道"与"资源通道"彻底分开。
6. **时钟靠主循环 0.5 s 搭便车**（http_service.py:222-224；multiplayer_clock.py:53-56）
   → 独立调度器（最小堆/时间轮）+ 单调时钟，tick 与 HTTP 服务解耦。
7. **启动即 eager 加载 28 MB 数据**（web 22.26 MB JSON + 6.39 MB JS；rules.js 启动约 30 个 fetch）
   → 按赛季/模式分片 + 索引 + 懒加载 + 列式/二进制格式（RM 自己把"统一目录 schema、资源 manifest、缺失诊断"列为未完成，architecture.md:77）。
8. **模拟与渲染/传输耦合**（RM `engine.js` 211 KB 同管战斗、索敌、相机、输入；architecture.md:54 自述"模拟与表现未形成独立可替换模块"）
   → 权威模拟必须能 headless 纯逻辑运行，渲染/传输只是消费者。
9. **联机态只存内存、无续局**（room_server.js 无 DB；architecture.md:76、89）
   → 私服必须能重启续局：快照 + 事件日志还原，提交语义参考 SP 的 `BEGIN IMMEDIATE` 单事务。

### 3.3 两份参考的定位

- **SP = 一致性与协议投影的教材。**
  三级幂等、证明式 ACK、收件人投影、故障隔离、版本/指纹钉死（`catalogHash` + `policyVersion`，storage.py:28）值得逐条对齐；
  **并发与存储形态不要照抄。**
- **RM = 数据流水线与验证方法的教材。**
  "提取 → 生成 → `--check` → smoke → 确定性 bench"闭环，以及"房主权威 + 客户端只读渲染"的多人拓扑可借；
  数据加载、单体 engine、无磁盘续局不适合直接沿用。

### 3.4 关键文件速查（后续深读入口）

| 想了解 | 先读 |
| --- | --- |
| HTTP 路由与鉴权分层 | `src/server/http_service.py`（230 行，全读） |
| 事务/回执/幂等基座 | `src/server/storage.py`（50 行）+ `src/server/multiplayer.py` 的 `_receipt/execute/tick` |
| 房间状态机与视图投影 | `src/server/multiplayer.py`（约 2,400 行）+ `multiplayer_projection.py` |
| 结算去重 | `src/server/multiplayer_completion.py`（101 行，全读） |
| 时钟索引 | `src/server/multiplayer_clock.py`（97 行，全读） |
| 重连/断线策略 | `multiplayer_reconstruction.py`、`multiplayer_reconnect.py`、`session_presence.py` |
| 回执压缩与迁移 | `src/server/receipt_codec.py`（137 行，全读） |
| 客户端桥接实现 | `src/plugin/native_multiplayer_transport.inc`（约 340 行） |
| 多人 DTO 投影 | `src/server/multiplayer_projection.py`、`src/server/protocol.py` |
| RM 房间服务 | `tools/room_server.js`（317 行，全读） |
| RM 性能方法 | `docs/development/performance-baseline.md` + `web/bench/perf.js` |
| RM 数据管线 | `docs/development/toolchain.md` + `docs/spec/architecture.md` |

---

## 四、未验证与风险

1. **SP 服务端无法启动验证**【未验证】
   `server-data/cn-autochess.json` 与黑板修复 JSON 不在快照内（.gitignore:26-30），`__main__.py` 会在 `Catalog(...)` 处失败。
   本报告关于运行时行为的结论全部来自读码，无实机观测。
2. **没有任何性能数字**
   SP README:61 明写"本仓库未提供额外性能基准"；快照内也没有 `tests/`。
   "回执数百 KB"、"每命令 O(房间)" 属**推断**，未量测。
3. **回执体积/增长速度未量测**
   receipt_codec 的自述（"hundreds of kilobytes … for every heartbeat"）是作者说法；zlib+BLOB 的实际压缩收益同样无数据。
4. **规模上限只有 4 人**
   SP 多人上限 4 席（multiplayer.py:242）；RM 4 席 + `maxRooms=64 / maxGamePlayers=8`。
   两者都没有面向高并发的验证记录，**不能当作容量依据**。
5. **强版本耦合带来迁移成本**
   SP 把 `catalogHash`、`policyVersion=1`、`nativeSessionVersion=1` 写进存档并在读取时强校验（storage.py:28；multiplayer.py:141；native_session.py:267-272）。
   我们要改 schema，就必须做**显式迁移层**，不能沿用"哈希不符即拒读"。
6. **Windows/客户端版本绑定**
   插件依赖 IL2CPP 符号、MinHook、d3dcompiler 代理；官方客户端更新即可能全废。适配结论不在本报告范围内。
7. **RM 已停止维护**
   README 自述"已停止开发"，其协议/目录版本与生成数据只是当时快照，只可作方法参考，不能当最新客户端事实来源。
8. **本轮未覆盖**
   `engine.py` 550+ 行 `apply` 分支全貌、`native_session.py` 全部命令处理、RM `room-battle-session.js` 共享战场细节、`web/engine.js` 模拟内核。
   若要做"战斗权威下沉还是留在客户端"的决策，需要单独一轮调研。
