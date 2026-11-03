# 07 · OpenBachelorSS（Go 会话服）调研

> 调研对象：`D:\develop\DoctorateNext\tmp\obs\OpenBachelorSS-master`（23 个文件，Go 源码合计 3978 行；`pkg/contract/payloads.go` 1898 行占近一半）。
> 证据分级：【读码】源码直读；【实测】本机 `go run ./cmd/server` + 自写 TCP 探针验证（2026-11-03）；【文档】README / 配置 / 上游主服 S 代码；【推断】读码推理、未运行验证；【未验证】。
> 环境：Go 1.27.0（go.mod 要求 1.24.6，build 通过）；`go build ./...`、`go vet ./...` 通过，`go test ./...` 失败（见 §4.3）。

## 0. 结论先行

1. **它不是主服，是一个"实时会话服"（session server）**：只负责明日方舟「怪猎对决 / EnemyDuel」联机下注玩法的一条 TCP 长连接及其房间状态机；主服（OpenBachelorS，Python/FastAPI）仍负责登录、存档、活动 HTTP 接口与"匹配"。两者不直接 RPC，靠客户端在 HTTP 响应里拿到 `serverAddress + serverToken` 后转去连会话服。【读码】README.md:3-5、【文档】OpenBachelorS-master/src/openbachelors/bp/misc_bp.py:474-487【实测】
2. **协议是逆向出来的自研二进制**，不是 JSON、不是 FBS/protobuf、不是 WebSocket：8 字节头（`u32 BE 长度 + u32 BE 类型`）+ 手写 per-message 编解码；字符串为 `u16 BE 长度前缀`（≤1 KiB），数组为 `u16 BE 计数前缀`（≤128 项），整帧 ≤1 MiB。【读码】protocol.go:9-68、payloads.go:139-282【实测】心跳 type=1 发 12 字节，服务端 type=2 原样回显。
3. **状态机是"单 goroutine 100ms tick 驱动"的经典房间循环**（Waiting→Entry→Bet→Battle→Settle→(下一回合)→Finish），但**玩家输入不进入这个循环**，而是在各自 session 读 goroutine 里直接改房间状态 —— 这是全仓最严重的设计缺陷（无锁数据竞争，见 §3.4）。【读码】game.go:434-471、859-954
4. **背压策略是"静默丢消息"**：每连接收发各一个 1024 缓冲 channel，`SendMessage` 用 `select default` 丢弃；写超时 10 s；没有读超时，靠 hub 每 3 s 扫一遍"10 s 无消息"的连接。超时/断线回收基本可用，但读/写错误不会主动关连接，且实测帧解析失败后连接会带病存活到清扫。【读码】session.go:202-212、hub.go:49-68、game.go:848-857【实测】
5. **集成是"零鉴权"的**：会话服不验签、不校验 uid、不回调主服，token 只是 `modeId|stageId` 明文拼接，任何能连上 8543 端口的客户端都能进任意房间、伪造 PlayerID、改结算上报。【读码】game.go:820-830、873-954【实测】
6. **对 Rust 最值钱的结论**：把"房间"建模成 actor（独占 `&mut Room` + 有界 mpsc 入队）能一次性消除本实现所有跨 goroutine 竞争；把"广播消息"改成"编码一次、Arc<Bytes> 分发"；把 100 ms 轮询改成按状态截止时间 `sleep_until`；把全局 3 s 全表扫描改成 `DelayQueue`/每连接 deadline。这四件事是可直接落到 tokio 设计里的。【推断】见 §6
7. **它是个"结构完整但业务半成品"**：icebreaker（8544）整个是空壳，admin 包只有 `package admin` 一行，无持久化、无 metrics、无 LICENSE、无 CI；测试只有 2 个单测文件且 `go test ./...` 实际跑不起来（config init 用相对路径 + log.Fatalf）。只能当**协议/状态机行为参照**，不能当工程质量标杆。【读码】【实测】

## 1. 它是什么：职责边界与主服 S 的分工

### 1.1 仓库事实

| 项 | 值 | 证据 |
|---|---|---|
| module / Go 版本 | `github.com/OpenBachelor/OpenBachelorSS` / `go 1.24.6` | go.mod:1-3 |
| 外部依赖 | 仅 `davecgh/go-spew`（调试打印）、`gopkg.in/yaml.v3`（配置） | go.mod:5-8 |
| 入口 | `cmd/server`（主程序）、`cmd/parser`（抓包流回放/校验工具） | cmd/ |
| 包 | `internal/{hub,session,game,config,admin}`、`pkg/{contract,protocol}` | 目录 |
| 构建/启动 | `build.cmd`=`go build ./cmd/server`；`start.cmd`=`server`（Windows only） | build.cmd:1-2、start.cmd:1-2 |
| 配置 | `configs/config.yaml`，`127.0.0.1:8543`（EnemyDuel）+ `127.0.0.1:8544`（Icebreaker）；`single_player`、`multi_player_wait_sec: 30`、`debug` | configs/config.yaml:1-7 |
| 代码量 | server 链路约 3.9k 行，其中 1.9k 行是消息编解码 | 实测行数 |

### 1.2 职责边界（SS 与 S）

- SS 只做 TCP：一条连接的生命周期、EnemyDuel 房间、状态机推进、房间内广播。**不做**登录、不做存档、不做活动表、不做匹配。【读码】cmd/server/main.go:82-124
- S（Python）做 HTTP：`/activity/enemyDuel/queryMatch` 返回 `{teamId, serverAddress, serverToken}`，其中 `serverAddress` 取自 S 自己的 `conf/config.json: multiplayer_addr`，`serverToken = "modeId|stageId"`。【读码】OpenBachelorS-master/conf/config.json:13-14、misc_bp.py:449-487
- 于是流程是：**客户端 → S HTTP 拿地址与 token → 客户端连 SS TCP（8543）**。SS 不反查 S、不回写 S。S 的 `multiBattleFinish` 只是返回硬编码假排行榜（`rankList` 写死），说明结算结果并没有从 SS 回传给主服。【读码】misc_bp.py:501-542
- 同一套结构还预留了第二个会话端口 8544（`IceBreakerServer`），消息域 `IceBreakerDomain` 有独立 registry，但 `payloads_icebreaker.go` 的 init 为空、`game_icebreaker.go` 的 handler 为空 —— 即**只有端口与路由，没有任何消息**。【读码】payloads_icebreaker.go:1-7、game_icebreaker.go:8-18【文档】DoctorateTs 的移植注释也确认"obs 里 icebreaker 是空壳"（app/game/modules/activities/enemyDuel/session/server.ts:9、messages.ts:8）
- S 侧对应的是 `/activity/multiplayerV3/*`（活动表键 `MULTIPLAY_V3`，`serverToken` 形如 `modeId,stageId|modeId,stageId`）。SS 的 `getModeIDStageID` 只按 `|` 切分取前两段，与 multiplayerV3 的 token 格式并不兼容 —— 进一步证明 8544 从未实现。【读码】misc_bp.py:650-694、game.go:820-830

### 1.3 玩法是什么（状态机）

EnemyDuel 是"看两个 NPC 对打、玩家下注猜边"的观战下注玩法：玩家 ready → 入场拿 seed → 20 s 下注（side/allIn）→ 150 s 战斗（服务端只推 step 序号，实际战斗在客户端按 seed 确定性播放）→ 10 s 结算（服务端算钱/连胜/护盾）→ 下一回合，直到 `maxRound`（`multiOperationMatch`=10，其余 0xff）或只剩一人有钱。回合奖金表写死在 `roundMoneyMap`（2000/2400/3000/4000/5500/8000/12000/18000/30000/50000）。【读码】game.go:187-376、541-550、681-700、702-773

| 状态 | 时长 | 进入时下发 | 证据 |
|---|---|---|---|
| Waiting | `multi_player_wait_sec`（30 s）或全员 ready | — | game.go:191-210 |
| Entry | 3 s | ClientState(state=1) + SrcEntryData.Seed | game.go:217-246 |
| Bet | 20 s | ClientState(state=2) | game.go:252-274 |
| Battle | 150 s | ClientState(state=3)，每 tick 一条 Step | game.go:280-311 |
| Settle | 10 s | ClientState(state=4) + LeaderBoard（每人一份，自己的 PlayerID 换成内部 ID） | game.go:317-348、factory.go:101-118 |
| Finish | 10 s | ClientState(state=5)；退出时补发 C2S FinalSettle + S2C End | game.go:354-376 |

房间人数上限：`multiOperationMatch`=8，其余=30；`single_player: true` 时等待态人数阈值压成 1（本地调试用）。【读码】game.go:531-539、797-818

## 2. 协议与 payload

### 2.1 帧格式（pkg/protocol）

```
+-------- 8 bytes header --------+
| u32 BE payloadLen | u32 BE type |
+--------------------------------+
| payload (0..1 MiB)             |
```

- 读：先 `io.ReadFull` 8 B 头 → 校验 `payloadLen > maxPayloadSize(1<<20)` → 才分配 payload（先验后分配，防止大包打爆内存）。【读码】protocol.go:43-68
- 写：**没有** 1 MiB 上限（只查 4 GiB 溢出），且头与 payload 分两次 `Write` → 每消息 2 次系统调用。【读码】protocol.go:20-41
- 实测：连 8543 发 `type=1`、payload=12 B（seq u32 + time u64），立刻收到 `type=2` 且 payload 逐字节相同 → 帧格式、编解码、路由全部验证通过。

### 2.2 消息类型号（pkg/contract/messages.go）

| 方向 | 类型号 | 名字 |
|---|---|---|
| S2C | 2 / 204 / 206 / 210 / 212 / 214 / 220 / 224 | HeartBeat / Quit / End / Step / History / ClientState / Join / Emoji |
| S2C | 602 / 702 / 714 | TeamJoin / TeamStatus / Kick |
| C2S | 1 / 201 / 203 / 211 / 215 / 217 / 219 / 221 / 223 | HeartBeat / Ready / Quit / History / Bet / RoundSettle / Join / FinalSettle / Emoji |
| C2S | 601 | TeamJoin |

【读码】messages.go:10-35。注意类型号是"逆向所得"，DoctorateTs 的 TS 移植注释称"已由抓包 round-trip 验证"（messages.ts:1-6），本仓 `cmd/parser` 就是做这件事的工具（§4.3）。

### 2.3 编解码（pkg/contract/payloads.go）

- 消息接口：`ContentType() uint32 + Marshal() + Unmarshal(payload)`；`MessageDomain`（EnemyDuel / IceBreaker）决定用哪个 `map[uint32]func() Content` 注册表，同一类型号可在两个域里各自定义。【读码】interfaces.go:3-8、payloads.go:67-83
- 未注册类型 → `UnknownMessage`（原样保留 envelope，handler 的类型 switch 会静默忽略）；已注册但字节数不对 → `Unmarshal` 报错 → 读循环退出。【读码】payloads.go:41-65、85-102
- 基础原语（手写，非通用序列化框架）：
  - `string` = `u16 BE len` + UTF-8 bytes，读侧上限 `defaultMaxStrSize = 1<<10`；写侧只查 `>0xffff`。【读码】payloads.go:139-174
  - `[]T` = `u16 BE count` + 依次编码，上限 `defaultMaxSliceSize = 128`。【读码】payloads.go:176-282
  - 固定宽度整数全部大端；部分消息在固定位置写 2 个保留字节 `{0,0}`（Step / Join / TeamStatus），读侧 `io.CopyN(io.Discard, 2)` 跳过。【读码】payloads.go:424-427、966-969、1421-1424
- 代表性 payload（字段即线上字节顺序）：

| 消息 | 结构 | 证据 |
|---|---|---|
| C2S HeartBeat / S2C HeartBeat | `Seq u32, Time u64` | payloads.go:1789-1830 |
| C2S TeamJoin | `PlayerID str, TeamID str, TeamToken str` | payloads.go:1846-1898 |
| S2C TeamStatus | `State u8, Owner str, EndTs u64, StageID str, ModeID str, Players []PlayerStatus, 2B pad, SceneID str, Address str, Token str, AllowNpc u8` | payloads.go:1366-1509 |
| C2S Join | `PlayerID str, SceneID str, Token str` | payloads.go:1570-1622 |
| S2C Join | `RetCode u32, NowTs u64, SceneCreateTs u64, NewToken str, StageID str, StageSeed u32, Players []ServicePlayer, 2B pad` | payloads.go:909-1014 |
| S2C ClientState | `State u8, Round u8, ForceEndTs u64, SrcEntryData[], BetList[], LeaderBoard[]` | payloads.go:706-803 |
| S2C Step | `Index u32, Duration u32, 2B pad, CheckSeq i32, Round u8` | payloads.go:399-472 |
| S2C/C2S Emoji | `PlayerID str, EmojiGroup str, EmojiID str`（单测样本 payload 26 B） | payloads.go:286-339、payloads_test.go:9-25 |

### 2.4 实测握手/房间链路（与读码完全一致）

单连接依次发送（探针 2026-11-03）：

1. `type=601 TeamJoin{PlayerID:"123", TeamID:"some_team_id", TeamToken:"multiOperationMatch|act1enemyduel_01b"}`
   → 收到 `602 TeamJoin`、`702 TeamStatus`（State=3，SceneID="some_team_id"，Address="127.0.0.1:8543"，Token=原 token，Players 为空）、`714 Kick`。
   即：**TeamJoin 里无条件 `defer` 一条 Kick**（game.go:874），TeamStatus 的 Owner/StageID/ModeID/EndTs 都是空值（factory 未填，factory.go:25-28）。Kick 不关连接，同一连接可继续。
2. `type=219 Join{PlayerID:"123", SceneID:"some_team_id", Token:"multiOperationMatch|act1enemyduel_01b"}`
   → 收到 `220 Join`（460 B）：RetCode=0、NowTs、SceneCreateTs=0、NewToken=""、StageID、StageSeed≠0、Players=8 个占位玩家（自己 "Bachelor#0100"，其余 "Undergraduate#0101..0107"，头像固定 avatar_def_01）。
3. `type=201 Ready` → 下一个 100 ms tick 收到 `214 ClientState(state=1, ForceEndTs=+3 s, SrcEntryData[1].Seed)`，随后每 100 ms 一条 `210 Step{Index 递增, Duration=100}`；约 3.1 s 后收到 `214 state=2`（Bet）。
4. 故意发 `payloadLen=2 MiB` 的头 → 服务端日志 `readErr: envelope too large`，但**连接不关**（读循环退出，写循环仍在），直到 hub 清扫才关闭；服务端日志在发帧后约 12 s 出现 `num of active session: 0`（3 s 扫描周期 + 10 s 空闲阈值）。【实测】

注意一个**实测发现的 seed 不一致**：Join 下发的 `StageSeed`（如 0xd31bac96）与 Entry 下发的 `SrcEntryData.Seed`（如 2612432510）不是同一个值 —— Join 用房间创建时的 `gm.seed`（game.go:416、926），Entry 却在 `OnEnter` 里 `s.Seed = rand.Uint32()` 重新随机（game.go:221、229）。客户端以哪个为准未知，是一个潜在的正确性坑。【读码】【实测】

## 3. 并发模型

### 3.1 goroutine 布局（每连接 5~6 个 + 每房间 2 个）

| goroutine | 归属 | 职责 | 证据 |
|---|---|---|---|
| accept 循环 | 每个监听端口 1 个 | 收连接 → 起 handleConnection | cmd/server/main.go:44-80 |
| handleConnection | 每连接（短命） | 建 Session、Start、加入 hub | cmd/server/main.go:20-42 |
| session.readLoop | 每连接 | 从 conn 读帧 → 写 `recv` channel | session.go:65-120 |
| （内嵌）reader goroutine | 每连接 | 阻塞在 `contract.ReadContent`，结果送 unbuffered channel（为绕开 Windows 上 `CloseRead` 不解除阻塞） | session.go:69-85 |
| session.writeLoop | 每连接 | 从 `send` channel 取消息 → 带 10 s 写 deadline 写 conn | session.go:162-186 |
| hub.readSession | 每连接 | `for c := range s.Recv()` → 调 `game.HandleSessionMessage`（**串行处理该连接的所有消息**） | hub.go:146-152 |
| hub.removeSession | 每连接 | `<-s.Done()` → 从 hub 表删除 | hub.go:133-144 |
| game.Run ticker | 每房间 | 100 ms tick 推进状态机 | game.go:434-471 |
| unregister watcher | 每房间 | `<-ctx.Done()` → 从 games 表删除 | game.go:107-114 |

### 3.2 锁与共享结构

| 锁 | 保护对象 | 粒度 | 证据 |
|---|---|---|---|
| `hub.sessionsMu` | 全局 `map[*Session]SessionGameStatus` | 全局；每 3 s 整表复制一次做清扫 | hub.go:14-23、36-47、49-68 |
| `game.enemyDuelGamesMu` | 全局 `map[gameID]*EnemyDuelGame` | 全局；只在注册/查询/枚举房间时持有 | game.go:66-72、93-160 |
| `gm.sessionsMu` | 房间内 `map[*Session]*SessionGameStatus` | 房间级；**每个 tick 都复制整张表**（`doStep` 10 Hz、`getSessions` 无缓存） | game.go:509-519、541-550 |
| `sync.Once` | Session.Close / Hub.Close / Game.Stop 幂等 | — | session.go:220、hub.go:70、game.go:473 |
| `context` + `WaitGroup` | 生命周期/优雅退出 | — | 各包 |

### 3.3 定时器 / 超时 / 背压

- **无 global 事件循环**：房间用 `time.NewTicker(100ms)` 轮询状态截止时间（`currentTime.After(s.ForceExitTime)`），而不是定时到点唤醒 → 状态切换最多晚 100 ms。【读码】game.go:441-469；hub 用 `time.NewTicker(3s)` 做空闲清扫（hub.go:55）。
- **超时**：写超时 `SetWriteDeadline(now+10s)`（session.go:122、147）；**没有读 deadline**；空闲阈值 10 s 由 hub 每 3 s 扫描（game.go:848-857）：`LastActiveTime.Before(now-10s)` → `s.Close()`。
- **背压 = 丢弃**：`SendMessage` 在 `send` 满时直接 `select default` 返回错误（session.go:202-212），调用方（游戏 tick/handler）全部忽略该错误 → 慢客户端**丢消息但不掉线**，客户端状态可能永久不同步。
- **断线**：读错误只记录到 `readErr` 并退出读循环，**不会**主动 Close（session.go:98-104）；写错误同样只记录（session.go:147-158）。最终靠空闲清扫兜底（≥10 s）。【读码】【实测】
- **关闭流程**：`Close()` = cancel → `conn.CloseRead()` → 等读写循环退出 → `conn.Close()`（session.go:220-232）；急停时 `writeLoop` 会先排空 send 缓冲再退出（最多再耗 10 s），而 `Close` 是在 hub 的 3 s 扫描 goroutine 里**同步**调用的 → 一个卡住的客户端可以拖住整轮清扫（head-of-line blocking）。【读码】

### 3.4 最严重的问题：房间状态跨 goroutine 无锁读写

tick goroutine 在 `Update()` 里读/写 `gm.state / gm.round / gm.step / gm.reportSide`、遍历玩家状态；而每个 session 的读 goroutine 在 handler 里**直接写同一批字段**：

- `g.LastActiveTime = time.Now()`（game.go:861）vs hub 清扫 goroutine 读（game.go:853）→ 竞争
- `g.EnemyDuelGamePlayerStatus.Side/AllIn`（game.go:623-624）、`ReportSide`（game.go:932）、`IsReady`（game.go:950）、`PlayerID/Money/ShieldState`（game.go:663-673）vs `getReportSide`（566-588）、`isAllPlayerReady`（797-818）、`getAllPlayerResult→getPlayerResult`（702-795）→ 竞争
- `gm.state` 在 handler 里被读（game.go:617 `handleBetMessage`）vs tick 里 `SetState` 写（game.go:424-432）→ 竞争
- `gm.round` 在 bet handler 里被读（game.go:637）vs Settle 里 `round++`（game.go:342）→ 竞争

Go 只有 `sessionsMu` 保护"表"，没有任何锁保护"表里的值"。竞态后果：下注/ready 丢失、结算读到半更新状态、排行榜金额错乱；`go test -race` 一旦覆盖到这里必然报警（目前根本没有测试覆盖）。【读码】【推断】
对照：DoctorateTs 的 TS 移植天然单线程（Node 事件循环），同一批逻辑不会出现数据竞争 —— 这正好说明"**房间状态必须单写者**"是这套玩法的硬约束；Rust 用 actor/独占引用可以在类型层面强制它（§6）。【读码】server.ts:1-10、154-182

### 3.5 其他并发细节

- **新连接 3 s 内可能被误杀**：`NewSessionGameStatus` 返回的对象 `LastActiveTime` 是零值（game.go:56-64），而 hub 清扫判 `zero.Before(now-10s) == true` → 最快下一轮 3 s 扫描就会把一个还没发消息的新连接关掉。客户端必须连上立刻发 TeamJoin 才能活；TS 移植已显式修掉（server.ts:147-149 注释）。【读码】
- **goroutine 泄漏**：`readLoop` 退出（取消/错误）后，内嵌 reader goroutine 还阻塞在 `ReadContent`；`Close()` 末尾 `conn.Close()` 把它唤醒后，它去写没人接收的 unbuffered `readResultChan` → 永久阻塞，连带持有 conn/Session 引用。即"服务端主动关闭的每个连接泄漏 1 个 goroutine"，空闲清扫每 10 s 触发一次。【推断】（未用 pprof 证实）
- **WaitGroup 误用风险**：`Hub.AddSession` 在 `addSession` 之后才 `wg.Add(2)`（hub.go:154-166），若与 `Hub.Close` 的 `wg.Wait()` 交错可能 panic（`Add called concurrently with Wait`）。停机瞬间的新连接有概率踩到。【推断】
- **`log.Fatalf` 在 goroutine 里**：两个监听端口任一 bind 失败 → 直接 `os.Exit`，跳过所有 defer 清理（cmd/server/main.go:104、116）。
- **debug 日志在热路径**：`debug: true` 时每条消息都 `log.Printf("%#v")`（session.go:110-118、142-145），实测 10 Hz Step 会把日志刷屏；生产必须关，但没有分级日志/采样。【读码】【实测】
- **未做的网络调优**：全仓没有 `SetNoDelay/SetKeepAlive/SetReadDeadline`（只 grep 到写 deadline）；TCP 选项全默认。【读码】

## 4. 关键工程手法

### 4.1 值得抄的

1. **端口 = 消息域**：不同玩法开不同 TCP 端口 + 不同 `MessageDomain`，共享同一个 hub；类型号在两个域里独立注册、互不冲突。扩展新玩法只加一个 registry + 一个 listener，代价极低。【读码】main.go:97-119、payloads.go:67-75
2. **接口/构造器分层干净**：`session.Conn`（`net.Conn + CloseRead`）、`contract.Content`、`game.SessionGameStatus`、`EnemyDuelGameState`（OnEnter/OnExit/Update/GetForceExitTime）——状态机每个状态一个类型，`SetState` 统一驱动 OnExit/OnEnter，可读性很好。Rust 可 1:1 映射成 enum + trait/状态结构体。【读码】session.go:16-19、interfaces.go:3-8、game.go:38-44、162-185、424-432
3. **构造器集中在 factory.go**：所有 S2C 消息由一个文件生成（含昵称/头像占位、排行榜"自己换内部 ID"的小逻辑），handler 只做状态变更 + 调构造函数。Rust 可做成 `messages::s2c::*` 模块 + builder。【读码】factory.go:1-125
4. **cmd/parser：抓包流回放 + 字节级 round-trip 校验**：读原始 raw stream 文件 → `net.Pipe` 灌给 `ReadEnvelope` → `FromEnvelope` → 再 `ToEnvelope` → `bytes.Equal` 比对并统计 msg 数/类型分布。这是**逆向协议回归测试**的正确形态，Rust 沿用它做 golden test 成本极低。【读码】cmd/parser/main.go:17-63、101-126
5. **配置极简**：yaml → 匿名 struct → 全局 `config.Get()`；错误一律 `log.Fatalf`（对"配置错就不该启动"的服务是合理的）。【读码】config.go:10-47

### 4.2 明显未完成 / 工程债

| 项 | 事实 | 证据 |
|---|---|---|
| icebreaker | 空 registry + 空 handler + 空 payload 文件 | payloads_icebreaker.go:1-7、game_icebreaker.go:8-18 |
| admin | 整个文件只有 `package admin`（1 行） | internal/admin/server.go:1 |
| 鉴权 | 无 token 验签/过期/uid 校验；PlayerID 由客户端自报 | game.go:873-954 |
| 持久化 | 全内存，无存档/无 snapshot/无恢复；重启即丢所有房间 | 全仓无 db/file 写入 |
| 计数/观测 | 只有 `log.Printf("num of active ...")` | hub.go:143、game.go:125 |
| 错误方向 | Finish 态把 **C2S** 消息 `FinalSettle` 发给客户端（方向反了） | game.go:365-372 |
| 字段未填 | TeamStatus 的 Owner/StageID/ModeID/EndTs、Join 的 SceneCreateTs/NewToken 实测全是 0/空 | factory.go:25-28、45-64【实测】 |
| seed 双来源 | Join 的 StageSeed 与 Entry 的 SrcEntryData.Seed 不一致 | game.go:221、229、416、926【实测】 |
| Kick 无条件 | 每次 TeamJoin 都回一条 Kick；客户端如何据此流转未验证 | game.go:874 |
| 部署 | 仅 Windows 脚本；config 用相对路径 `configs/config.yaml`，必须以仓库根为 cwd 启动 | config.go:22、build.cmd、start.cmd |
| 许可证 | 仓库无 LICENSE/COPYING 文件（只有 .gitignore、README、Discord 链接）→ 默认版权保留，不能直接抄代码 | 文件清单 |

README 写着 "For PvZ Online"（README.md:3），但代码/协议/上游 S 的活动表全部是明日方舟 EnemyDuel（`act*enemyduel`、`multiOperationMatch`、S 的 `/activity/enemyDuel/*`）→ 该行是复制粘贴的玩笑，不是事实。【读码】

### 4.3 测试与构建实测

- `go build ./...`：通过（Go 1.27.0 编译 go1.24.6 模块，自动下载 spew/yaml）。
- `go vet ./...`：通过。
- `go test ./...`：**失败**。`pkg/protocol` 通过（2 个用例：正常帧、硬编码抓包帧）；`pkg/contract` 直接 FAIL —— 因为 `internal/config` 的 `init()` 在测试工作目录（包目录）里找 `configs/config.yaml`，找不到就 `log.Fatalf`，导致 `payloads_test.go` 里的 3 个 payload 单测**从未真正跑起来**。【实测】
- 3 个内部包（hub/session/game）**零测试**，也没有 benchmark；`-race` 从未跑过（否则 §3.4 必爆）。【读码】

## 5. 与主服 S 的集成方式（"主服 Python + 会话服 Go"）

### 5.1 集成是"客户端中转 + 明文 token"，不是服务间 RPC

| 环节 | 事实 | 证据 |
|---|---|---|
| 取地址 | S 的 `queryMatch` 直接返回 `serverAddress = S 自己 config 的 multiplayer_addr` | misc_bp.py:474-487 |
| token | `serverToken = f"{modeId}|{stageId}"`，**明文无签名** | misc_bp.py:449-459 |
| teamId | S 硬编码 `"some_team_id"` | misc_bp.py:481 |
| 鉴权 | SS 不验 token 真伪，仅按 `|` 切出 mode/stage 作为房间键 | game.go:820-830、876-884 |
| 状态同步 | SS 不回写 S；S 的 multiBattleFinish 是假数据 | misc_bp.py:501-542 |
| 地址一致性 | S 的 `multiplayer_addr` 与 SS 自己 `config.yaml: server.addr`（TeamStatus.Address 用的）是两份配置，需人工保持一致 | conf/config.json:13、config.yaml:2、factory.go:25-28 |

**后果**：任何端口可达者都能连上 SS；把 `TeamToken` 换成任意 `mode|stage` 就能进对应房间；把 PlayerID 换成别人的就能冒名；SS 无加密（裸 TCP），无速率限制、无连接上限。对一个"私服"来说这是可接受的实验状态，但**不能带到生产设计**。【读码】

### 5.2 "主服 Python + 会话服 Go"这种拆分的启示

- **方向是对的**：HTTP 业务（登录/存档/活动/资源）与"有状态、低延迟、长连接、房间广播"的实时服，其负载模型、生命周期、扩缩容方式完全不同；分开后主服可以继续用高层框架和热更新，实时服用紧凑内存结构和专用协议。SS 的代码量（~4k 行）也说明这个边界切得很干净。
- **缺的是"服务间契约"**：这套拆分把"谁有资格连会话服"完全交给客户端自觉。Rust 设计必须补：
  1. S 签发**短期票据**（HMAC/Ed25519 或 JWT，含 uid、roomId、mode/stage、exp、nonce），SS 首帧验签并绑定 uid；
  2. SS 在房间结束/玩家脱离时**回调 S**（gRPC/HTTP 内网）写结算，S 端幂等（`settlementId` 去重）；
  3. 地址单一来源：SS 启动后向 S 注册自己的地址（或由服务发现/K8s Service 给出），而不是两份 yaml 手工对齐。
- **房间键设计**：本实现 `gameID = teamID|modeID|stageID` 且 S 硬编码 teamID → **每个 (mode,stage) 实际上只有一个全局房间**（所有 8 个玩家共享）。想做真正的"每队一房"，必须让 S 生成唯一 teamId 并在票据里带房间身份 —— 这天然对应 Rust 里 `RoomId` 的生成与路由。【读码】

## 6. 对 Rust（tokio）高性能设计的具体启示

### 6.1 建议采纳（按收益排序）

1. **每房间一个 actor task**，入参 `mpsc::Receiver<RoomCmd>`，房间状态 `Room` 独占 `&mut`（无锁、无 `Arc<Mutex>`）。`RoomCmd` = 玩家消息（Join/Ready/Bet/RoundSettle/Quit/Heartbeat/Disconnect）+ `Tick`。这样 §3.4 的所有竞争从构造上消失；每个房间串行处理，语义与客户端预期一致。房间任务数 ≈ 活跃 (mode,stage) 数，远小于连接数，成本可忽略。
2. **连接 = 读 task + 写 task + 有界 outbound 队列**。读侧 `tokio::io::AsyncReadExt` 切帧（`BytesMut` 增量解析），解码后 `room_tx.send(RoomCmd)`（有界，满则 `try_send` 失败 → 记录并断开/计数）；写侧从 `mpsc::Receiver<Arc<[u8]>>` 取已编码帧 `write_all`。**背压策略要显式**：本实现"丢消息但不掉线"会造成状态永久不同步，建议"队列超水位 N 次 → 主动断开并释放房间席位"。
3. **广播编码一次**：Step/ClientState 这类"同一字节给全房"的消息在房间 actor 内 `encode() -> Arc<[u8]>` 后克隆 Arc 分发；LeaderBoard 这种"每人一行不同"的才逐人编码。Go 版在 10 Hz tick 里给每个玩家重新 new+序列化（game.go:541-550），Rust 可省掉这部分分配与拷贝。
4. **计时用 `Instant + sleep_until(state_deadline)`**，而不是 100 ms 轮询：状态切换零额外延迟、空房间不空转；tick（Step 10 Hz）只在 Entry/Battle 阶段开启 `interval`，其它状态休眠。空闲连接回收用 `tokio_util::time::DelayQueue`（每连接一个 deadline 句柄，收到消息就重置），替掉 Go 的"全局 3 s 扫全表 + 整表复制"。
5. **协议层保持"手写、零依赖"**：客户端只认这套裸二进制，不要换 FBS/protobuf/JSON。用 `bytes::{Buf, BufMut}` 写编解码，逐字节对齐（`u16 BE` 字符串上限 1024、数组上限 128、帧上限 1 MiB、保留 2 B 占位）；golden test 直接复用 `cmd/parser` 的"抓包流 → parse → re-encode → 字节相等"策略，以及 Go/TS 两份单测里的硬编码字节样本（protocol_test.go:46-79、payloads_test.go:9-63）。
6. **广播/发送路径用 vectored write**：帧头+payload 一次 `write_vectored`（或用单 buffer），避免 Go 版每消息 2 次 `Write`；单连接一个写缓冲、批量 flush。
7. **房间注册表分片/无锁**：`DashMap<RoomId, mpsc::Sender<RoomCmd>>` 或每 worker 一组 `HashMap`；查房只在 Join/TeamJoin 发生，不在热路径。若未来房间数上到 10⁵ 且需要严格顺序，再考虑"按 RoomId hash 分片到 N 个调度线程/actor 组"，本玩法（房间 ≤ 活跃 stage 数、每房 ≤8 人）**不需要**复杂分片。
8. **优雅停机**：`CancellationToken` 广播 → 停止接新连接 → 房间 Stop（含 1 s 空房判定）→ 连接 drain 带总超时（对应 Go 的 Close 可能被 10 s 写超时拖住，Rust 必须设硬边界）。【推断】

### 6.2 不要做的

- **不要把 HTTP 主服与这套 TCP 实时服合并**：客户端本来就是两种协议、两个连接目标（HTTP 8443 vs TCP 8543），合并只会把 HTTP 的中间件/序列化成本带进房间热路径。
- **不要引入全局锁保护所有房间**（Go 的 `hub.sessionsMu`/`enemyDuelGamesMu` 只保护注册表，已是合理边界；再扩大就是灾难）。
- **不要每连接起 OS 线程、不要阻塞 IO**：Go 版每连接 5~6 goroutine 已经偏多（内嵌 reader goroutine 还为 Windows 打了补丁）；Rust 一个连接 = 2 个 async task 足够，不需要为读帧再拆任务。
- **不要照抄它的"静默丢消息"与"读错误不关闭"**，也不要照抄"新连接零值 LastActiveTime"这种依赖客户端首包速度的隐式假设。
- **不要照抄 icebreaker/admin 的占位结构**（空 registry + 空 handler 只会让后来者误以为已实现）。
- **不要为 Step 10 Hz 广播做"每玩家独立序列化"**（见 6.1-3）。

### 6.3 与 DoctorateTs 现状的衔接

DoctorateTs 里已有一份 TS 移植：`app/game/modules/activities/enemyDuel/session/{server,codec,payloads,game,messages}.ts`（server.ts 注释明确对照 OpenBachelorSS 的 hub/session/main；messages.ts 称类型号已抓包验证；server.ts:9 明确"icebreaker 空壳不移植"）。Rust 会话服应把它当作**行为参照 + 修正清单**（它已修掉"零值 LastActiveTime"和"帧解析失败不断连"两个坑），而不是重新逆向一遍。可直接复用的验证资产：Go 的 `cmd/parser` 回放工具、两份 Go 单测的字节样本、TS 移植的端到端用例。【读码】

## 7. 未验证 / 风险

### 7.1 未验证（本次没做到的）

- **真实客户端全链路**：没跑明日方舟客户端连 SS；TeamJoin→Kick→Join 的真实客户端行为（是否重连、Kick 后如何流转）未知。
- **完整对局**：只实测到 Entry（3 s）→ Bet；Battle(150 s)/Settle/Finish/多回合/空房 1 s 退出未实际跑完（代码已读，时长可直接从常量确认）。
- **多人并发**：8 人同房、多人下注/结算、断线重连未实测；`single_player: true` 时 ready 阈值=1 的行为已按代码理解，未逐项验证。
- **goroutine 泄漏**：§3.5 的泄漏是读码推断，没有 pprof/heap profile 佐证；`Hub.AddSession` 与 `Close` 的 WaitGroup 竞态同样未复现。
- **客户端关闭观测**：最后一次探针用 Node 只监听了 `close`（半开状态下不触发），服务端日志证明清扫在 ~12 s 完成，但 FIN 的精确时点未在客户端侧观测。
- **S 与 SS 的真实联调**：只读 S 代码，未把 S+SS+客户端一起跑起来；`serverToken` 与房间键的真实匹配（尤其 multiplayerV3）未验证。

### 7.2 风险清单

| 风险 | 说明 | 对 Rust 设计的动作 |
|---|---|---|
| 无鉴权/无加密 | 任何人可进任意房、伪造 uid、伪造结算 | 短期签名票据 + uid 绑定 + 首帧校验 + 限流 |
| 无持久化/无重连 | 服务重启=所有对局丢失；断线=直接掉出房间，无 snapshot | 明确"会话态可丢"的 SLA；房间内做 disconnect 宽容（保留席位 N 秒） |
| 数据竞争 | §3.4，且未跑过 -race | actor/独占状态从根上消除 |
| 测试不可运行 | `go test ./...` FAIL（config init） | Rust 侧把配置读取与编解码解耦，单测不依赖全局初始化 |
| 协议无 schema | 逆向所得，字段靠人工对齐；错 1 字节客户端静默错误 | 用抓包回放 golden test 锁死；编解码与状态机分离，逐消息单测 |
| 无部署/运维 | Windows 脚本、相对路径配置、无 metrics/健康检查 | 结构化日志 + 指标 + 优雅停机 + 单二进制 + 配置校验 |
| 许可证 | 无 LICENSE，代码默认保留所有权利 | 只参考行为/协议事实，不拷贝源码实现 |

（完）
