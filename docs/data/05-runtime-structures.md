# 05 · 服务端运行时结构（手写部分）

> 本文件定义**我们自己**的运行期结构（不是官方数据，也不是客户端协议）。01-04 是"外部输入"（表、状态语义、协议、资源），本文件是"服务端内部如何承载它们"。
> 与 docs/design.md 的 §3-§9 对应；所有类型名是设计草图，不是最终代码。

## 1. 进程级结构

    Runtime
      config:      Arc<Config>              // 只读，启动时校验
      data:        Arc<DataPackage>         // mmap 内容包（§12）
      shards:      Vec<ShardHandle>         // N 个分片线程的句柄
      reactor:     ReactorHandle            // IO 线程
      compress:    PoolHandle               // 压缩池
      snapshots:   SnapshotHandle           // 快照线程
      admin:       AdminHandle              // 独立监听
      metrics:     Arc<Metrics>

    Config
      shards:            usize (0 = auto = 核数)
      bind:              SocketAddr
      admin_bind:        Option<SocketAddr>
      data_pkg:          PathBuf
      log_dir:           PathBuf
      snapshot_interval: Duration
      log_sync:          LogSyncPolicy { interval_ms, max_records }
      memory_budget:     u64
      join_timeout:      Duration
      auth_mode:         Single | Real
      limits:            Limits { max_body, max_conns, per_uid_qps, login_qps }
      durability:        DurabilityPolicy { economy: Sync, preference: Buffered }

不变量：
- Runtime 构造完成后 config/data 不可变；分片与 reactor 全部 ready 之后才 accept。
- 每个分片一个线程；分片线程内不创建 async 运行时。

## 2. 分片结构

    Shard
      id:        u16
      inbox:     spsc::Receiver<RequestEnvelope>
      outbox:    spsc::Sender<ResponseEnvelope>
      players:   PlayerTable               // §3
      timers:    TimerWheel                // §6
      log:       LogWriter                 // §7
      clock:     ShardClock                // 单调 + 注入的 unix_ms
      rng:       CommandRng                // 每命令 seed 派生
      data:      Arc<DataPackage>
      metrics:   PerShardMetrics
      seq:       u64                       // 已处理请求序号（调试/指标）

不变量：
- 分片线程外不得访问 players/timers/log；所有跨界只能经 inbox/outbox/message。
- inbox 有界；反压由 reactor 处理（503/断开），分片绝不无限堆积。
- 定时器事件与请求在同一队列语义下执行：先取"到点的 TimeAdvance"，再取请求（或反之由版本决定），保证确定性。

## 3. 玩家结构

    PlayerTable
      slots:    Vec<Option<Box<PlayerSlot>>>    // 按 uid 哈希/槽位
      uid_map:  HashMap<Uid, SlotId>           // 只读查询 + 插入
      lru:      LruList<Uid>                   // 常驻淘汰
      resident: usize
      budget:   u64

    PlayerSlot
      uid:            Uid
      state:          Box<PlayerState>          // 生成的类型化状态（§02）
      dirty:          DirtySet                  // PathId 位集
      version:        u64                       // 状态版本（响应缓存键）
      cache:          Vec<Option<Fragment>>     // 每分区片段缓存（§5）
      idem:           IdemRing                  // §9
      last_active:    Instant
      residency:      Resident | Loading | Evicted
      pending_log:    bool                      // 有未提交日志

    DirtySet
      bits: Box<[u64]>                          // PathId / 64
      count: u32

不变量：
- 一个 uid 在全局只属于一个分片；分片内单线程访问，无需锁。
- 任何写入必须同时置 dirty 位；任何 dirty 位必须对应一个可编码路径（否则生成期错误）。
- 饿死保护：Evicted 玩家收到请求时先加载（§8 快照），加载超时返回可重试错误。

## 4. 请求/响应结构

    RequestEnvelope
      conn_id:     ConnId
      request_id:  RequestId            // 客户端/seqnum 派生，用于幂等
      service:     ServiceCode          // 生成的枚举/编号
      uid:         Option<Uid>          // 未鉴权请求为 None
      body:        Bytes                // 请求体（≤上限；multipart 已解开为 json 部件）
      received_at: Instant

    ResponseEnvelope
      conn_id:     ConnId
      request_id:  RequestId
      service:     ServiceCode
      status:      u16
      bytes:       Bytes                // 已编码（identity 或 gzip）
      encoding:    Identity | Gzip
      durability:  DurabilityClass      // Durable/Buffered/None
      keep_alive:  bool

    CommandCtx
      player:  &mut PlayerSlot
      data:    &DataPackage
      clock:   &mut ShardClock
      rng:     &mut CommandRng
      outbox:  &mut Outbox
      budget:  &Budget
      limits:  &Limits

    Outbox (提交后副作用)
      push:    Vec<PushMessage>         // 下发的 pushMessage
      mails:   Vec<MailJob>             // 发邮件/附件
      cross:   Vec<ShardMessage>        // §10
      metrics: Vec<MetricEvent>

不变量：
- ResponseEnvelope 的 bytes 一旦构造不可变；reactor 只写不解析。
- Outbox 在日志提交后按顺序派发；派发失败可重试，不影响响应。

## 5. 缓存结构

    Fragment
      bytes:    Bytes                  // 某分区最近一次编码的 JSON 字节
      version:  u64                    // 编码时的状态版本

    ResponseCacheEntry
      identity: Vec<u64>               // 响应身份（如 service, ts, state_version, args_hash）
      identity_bytes: Bytes            // 命中判等用（可避免分配）
      identity_gzip:  Option<Bytes>    // gzip 结果（按需）
      bytes:    usize                  // 预算口径
      lru:      LruNode

    CacheBudget
      limit:    u64
      used:     u64
      lru:      LruList<CacheKey>

不变量：
- 片段版本 == 玩家版本 时才可复用；dirty 分区必须重建。
- 缓存条目计入全局预算；玩家卸载时释放其条目；身份字符串大于阈值不常驻（防止大正文放大）。
- gzip 缓存只对 >阈值 的响应启用；小响应直接编码发送。

## 6. 定时器

    TimerEntry
      at_ms:    u64                    // 绝对时间（来自 ShardClock）
      uid:      Uid
      kind:     TimerKind              // Regen / Building / DailyReset / Activity / Lease
      seq:      u64                    // 同 deadline 的稳定顺序

    TimerWheel
      buckets:  Vec<Vec<TimerEntry>>   // 或 最小堆
      next_at:  u64

不变量：
- 定时器只在分片线程内读写；到点生成确定的 TimeAdvance 命令。
- 同一 uid 同一 kind 最多一个待触发项；插入时替换。
- 时钟来源唯一（ShardClock），测试可注入。

## 7. 日志结构

    LogRecordHeader (36B)
      len:      u32     // 后续 payload 长度
      crc:      u32     // 整个 record 的 crc32
      seq:      u64     // 分片内单调
      unix_ms:  u64
      uid:      u32
      op:       u16
      flags:    u16     // durability class / compress / encrypted 预留
      payload:  Bytes   // 规范化命令参数（生成的操作编码）

    LogWriter
      file:       File
      buf:        BytesMut             // 未写出的记录
      seq:        u64
      pending:    Vec<SyncWaiter>      // 等 fsync 的响应
      last_sync:  Instant

不变量：
- 追加先写文件、后更新 seq；fsync 按策略批量化。
- Durable 命令的响应必须等对应 fsync 完成；Buffered 不等。
- 日志损坏（crc 错）拒绝启动该分片，不静默跳过。

## 8. 快照结构

    SnapshotHeader (64B)
      magic:          u32
      schema_version: u16
      shard:          u16
      seq:            u64
      unix_ms:        u64
      player_count:   u32
      index_offset:   u64
      data_hash:      [u8;32]

    PlayerIndexEntry (24B)
      uid:        u32
      blob_off:   u64
      blob_len:   u32
      state_hash: u32

    ArchivedPlayer
      // rkyv 归档的 PlayerState（可 mmap 零拷贝读，按需反序列化）

不变量：
- 快照覆盖 seq 之后，日志可截断到该 seq。
- 加载顺序：header 校验 → 索引 → 玩家按需反序列化。
- 快照期间分片不停止服务（增量捕获或短暂阻塞）。

## 9. 幂等结构

    IdemRing
      entries: [Option<IdemEntry>; N]  // 环形，按 request_id 哈希/顺序

    IdemEntry
      request_id:   u64
      service:      u16
      state_version: u64
      response:     Bytes             // 上限（如 ≤4KB 才存；大响应只存摘要）

不变量：
- 命中且版本一致时直接回放 bytes；版本不一致时按"已处理"返回错误/重同步，不重复执行。
- 环形容量与玩家活跃度匹配；淘汰不破坏正确性（只是回到"重复执行"风险，需客户端重试语义兜底）。

## 10. 跨分片消息

    ShardMessage
      from:       u16
      to:         u16
      kind:       ShardMsgKind          // SocialWrite / ShardCommand / Reply
      request_id: u64
      uid:        Uid                   // 目标玩家
      payload:    Bytes
      deadline:   Instant

    Reply
      request_id: u64
      result:     i32
      payload:    Bytes

不变量：
- 消息有界队列；发送方不阻塞等待（除非 handler 声明可等待且有超时）。
- 目标分片以自身串行上下文执行并回执；重复消息按 request_id 幂等。
- 跨分片读走副本索引，不产生消息。

## 11. 鉴权与索引

    AuthIndex
      secret_to_uid: HashMap<Secret, Uid>   // 只读副本（变更经消息）
      uid_to_secret: HashMap<Uid, Secret>
      version: u64

    SocialIndex
      briefs: HashMap<Uid, PlayerBrief>     // uid/昵称/等级/头像/签名
      version: u64

不变量：
- 索引只读、最终一致；登录/改密等变更通过命令 + 广播更新。
- 鉴权过期/失效有 TTL；错误 secret 的失败计数按 IP 限流。

## 12. 数据包视图

    DataPackage
      mmap:      Mmap
      manifest:  Manifest { client_version, data_version, content_hash, tables[] }
      tables:    TableSet                    // 生成的访问器集合
      indexes:   IndexSet                    // 构建期 sidecar 的 mmap 视图

    TableHandle<T>
      bytes:     &'static [u8]               // 绑定 DataPackage 生命周期
      index:     &'static SortedIndex

不变量：
- 进程内单份；所有分片共享；不可变；生命周期与 DataPackage 绑定。
- 表访问不分配；字符串返回 &str/区间，不复制。
- 版本切换用 Arc 原子替换；旧版本随最后引用回收。

## 13. 指标与管理

    Metrics
      per_service:  histogram qps/latency/bytes/errors
      per_shard:    queue_depth, process_time, cache_hit, players, evictions
      log:          append_rate, fsync_latency, pending, snapshot_time, replay_time
      process:      rss, alloc_bytes, threads
      admin:        /metrics /health /pprof（回环）

不变量：
- 指标写入无锁（分片本地计数 + 定期合并），不进入请求关键路径的原子竞争。
- 管理端点与游戏端点分开监听。

## 14. 所有权与生命周期

| 结构 | 拥有者 | 生命周期 | 可变性 |
| --- | --- | --- | --- |
| Config | Runtime | 进程 | 不可变 |
| DataPackage | Runtime（Arc） | 进程（可换版本） | 不可变 |
| Shard | Runtime | 进程 | 独占线程可变 |
| PlayerSlot | Shard | 常驻/驱逐/加载 | 分片线程可变 |
| Fragment/ResponseCache | Shard | LRU | 分片线程可变 |
| LogWriter | Shard | 进程 | 分片线程可变 |
| Snapshot 文件 | Snapshot 线程 | 磁盘 | 只追加/轮转 |
| AuthIndex/SocialIndex | 各分片副本 | 进程 | 只读（消息驱动） |
| RequestEnvelope/ResponseEnvelope | reactor↔分片 | 单请求 | 所有权移交 |

## 15. 预算

| 项 | 目标 |
| --- | --- |
| 每玩家常驻 | ≤600KB（见 02） |
| 每分片玩家表 | ≤1GB（可配），LRU 卸载 |
| 片段缓存 | 每玩家 ≤ 2 × 全量 JSON 片段（按分区） |
| 响应缓存 | 全局 ≤ 64MB（可配），大正文不常驻 |
| 日志缓冲 | ≤4MB/分片；fsync 间隔 ≤5ms |
| 快照 | 每 shard ≤ 2 份保留 |
| 请求体 | ≤16MB（multipart 上限单独配置） |

## 16. 核心不变量（实现评审清单）

1. 分片内单线程：任何共享可变状态都不得跨分片。
2. 每 uid 单写者：同一玩家的命令严格按到达/日志顺序执行。
3. dirty 位与写入同步：写字段必须标 dirty，标 dirty 必须有编码路径。
4. 响应字节缓存必须版本化；身份不等不得复用。
5. 日志先于对外响应（Durable）；日志损坏 fail-closed。
6. 重放确定性：同一日志 + 同一内容包 + 同一二进制 → 同一状态 hash。
7. 定时器/时间推进必须写入日志，重放可重建。
8. 跨分片消息有界、幂等、可超时；handler 内不得无限等待。
9. 资源请求不进入分片；数据包不可变、进程内单份。
10. 管理面与游戏面隔离；指标不引入跨线程竞争。

## 17. 与 01-04 的接口

| 本文件结构 | 依赖的外部结构 | 文档 |
| --- | --- | --- |
| DataPackage / TableHandle | 官方表 + FBS + 索引 sidecar | 01 |
| PlayerState / DirtySet / 编码器 | 玩家状态树 | 02 |
| ServiceCode / 解码器 / 校验器 | 协议契约 | 03 |
| 资源覆盖索引 / 热更清单 | 资源与热更 | 04 |

## 18. 风险与未验证

- 分片数、队列深度、预算等默认值均为设计初值，需 M0/M1 实测调整。
- rkyv 归档的版本兼容策略（schema_version）未定：可能需要"旧版本读时迁移"或"拒绝加载并要求快照重建"。
- 幂等环只保存小响应，大响应重复请求的语义需在 M1 用重试用例定论。
- 快照"不停止服务"的实现方式（双缓冲/写时复制）未定，M1 需要基准。
