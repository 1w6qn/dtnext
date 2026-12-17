# 按需审计、服务端验收与客户端联调

仅在用户要求审计、联调，或当前问题必须运行才能确定时使用。默认检查方式和自动提交约定见 [AGENTS.md](../../AGENTS.md)，本页不增加固定验收清单。

## 最短执行流程

1. 定位目标契约、实现和最近报告，复用已有事实；只展开仍不确定的部分。
2. 集中处理同批相关修改。需要确认编译时只检查或构建受影响部分一次；契约变更才生成相关产物。
3. 确需运行时，选择能回答当前问题的最少请求或一次操作。实机、bench、WAL 重放各自按需使用，取得结论即停止，不默认串联、逐路由或全域回归。
4. 清理本轮临时代码。按任务需要更新结论，提交本轮改动并简要回报。

恢复问题才针对对应恢复机制取证；普通玩家写操作不自动触发重放、检查点和多次重启。已有可用产物及证据直接复用。

## PC 隔离回归：先落检查点，再人工操作

1. 用[桌面端](../client-service-2026-11-16.md#从游戏外启动)选择本机私服和独立的测试存档，核对客户端、资源版本、内容包、业务时间和端口。使用合成数据，避开真实身份、支付和外部互动。
2. 从[审计目录](README.md)找到相关记录，按下文写明本次要核对的入口、分支、前值和预期。历史记录只证明当时的结果。
3. 在客户端执行一次目标操作，记录实际请求、页面变化和新增错误。独立读回业务字段，确认结果后再继续依赖该结果的步骤。中断时先查明操作是否已生效。

### 四种小存档（可选，离线生成）

`scripts/client-qa-saves.ps1` 只负责准备和校验初态，不启动服务、不导入、不自动跑用例。需要 PowerShell 7.5、独立 D 盘目录、已有本地资源发布和已构建的 `dtnext-base-plan`。名单由内容包离线生成一次，不能传入玩家存档。命令里的“发布目录”是包含 `release.json` 的哈希子目录，不是 `current.json` 所在目录。

```powershell
$release = (Get-Item -LiteralPath 'D:\qa\resources\releases\<实际发布 SHA256>').FullName
$package = (Get-Content (Join-Path $release 'release.json') -Raw | ConvertFrom-Json).package
if ($package -cnotmatch '^pkg/[0-9a-f]{64}$') { throw '发布内包路径无效' }
$lab = (New-Item -ItemType Directory -Path ('D:\qa\small-' + [guid]::NewGuid().ToString('N'))).FullName
$inputs = @{ReleaseDirectory=$release; Roster=(Join-Path $lab 'roster.json')}
$roster = & ./target/debug/dtnext-base-plan.exe --package (Join-Path $release $package) --sample-all-operators --sample-phase-cap 1
if ($LASTEXITCODE -ne 0) { throw '无法从本地资源生成名单' }
$roster | Set-Content -LiteralPath $inputs.Roster -Encoding utf8NoBOM
$cases = Join-Path $lab 'cases'
& ./scripts/client-qa-saves.ps1 @inputs -Root $cases
& ./scripts/client-qa-saves.ps1 @inputs -Root $cases -Verify
```

| 文件 | 可核对的差异与手工入口 |
| --- | --- |
| `normal.json` | 现行 `PlayerState::default_minimal` 模板，等级 1、无干员、四组空编队。验证普通档导入预览与空列表。 |
| `midgame.json` | 等级 40、12 名本版合成干员、最高精一 40 级、第一队 6 人、非空库存。用于核对备份、列表、编队差异；未生成完整技能和推图进度，不代表可实战账号。 |
| `legacy.json` | 取自提交 `99860a60befb2683f5789f2a6fbc8861af336cbf` 的原版 `MINIMAL_SAVE`，原有 `curSquadCount=1`、`squads={}`。检查现版本导入时的编队修复。是旧项目模板，不是历史玩家档或旧 WAL。 |
| `missing-resource.json` | 合法小档配独立的 `missing-resources/` 资源根：指向真实发布 ID，但不放入该发布。仅在一次性测试环境指定此根，检查缺失提示而非通过导入断言资源可用。绝不移动、改名或删除在用资源。 |

每个导入样本为本地槽补 `status.uid="1"` 和空的 `dungeon.stages`。同一槽不要直接覆盖；另开隔离目录或先做可恢复备份。生成目标必须不存在。清单记录生成器、两份模板、名单、发布、包清单、各文件的 SHA-256；名单按去首尾空白的 UTF-8 JSON 文本计算，模板与脚本按 LF，输出按实际字节。发布校验只核对发布 ID、包清单及内容标识，不替代全部资源文件校验。重跑可保留 `$inputs`，改用新的 `-Root`；`-Verify` 会从原输入重建并逐项比对，不写文件，不接受手改的清单或已补齐的缺包目录。只向验收记录写入必要的初态摘要，不上传整份目录。

## 常用路由 P95：先建基线，再定目标

先在独立普通/中期档中从玩家入口观察三段：冷启后首次进大厅或基建、已同步后重复打开、实际换一班并独立回读。记录客户端/资源/构建、合成种子、路线、次数和窗口长度；写入必须有前后变化，HTTP 200、空 delta、重复 no-op 不是成功。在原生入口中确认真正阻塞页面的路径，再按实际流量改负载配比。优先看 `syncData`（整份状态）、`building/sync`（岗表与进度）与真实 `assignChar`，不把简单轮询刷出的总均值写成玩家体验。

### 只在批准的隔离副本压测

先用[基建独立演示](../../tools/base-plan/usage.md#独立演示小样本换班和临时改人)生成八人合成档，确保 `slot_20` 是空制造站、4 号存在，回读不需要真实账号。实时压力要把合成样本的 `status.lastRefreshTs`、`status.lastApAddTime`、`dnExt.building.elapsedThrough`、`building.status.labor.lastUpdateTime`、房间里的 `lastUpdateTime`、干员的 `lastApAddTime/warmupTs` 一致设置为近期过去的同一秒，例如启动前 120 秒。另存**合成副本**，不要把演示的固定未来时钟直接带进实时采样。使用同一份种子和内容包做前后对照，记录采样日期；永不连接当前客户端的服务或把其存档当种子。

```powershell
# Windows PowerShell 7.5+。$pkg、$seed、$server 和 $bench 指向单独核准的本地资产与构建；
# $rate 来自上一步隔离客户端的请求分布，$port 是独立未占用的回环端口。
$common = @{Exe=$server; BenchExe=$bench; Package=$pkg; SeedSave=$seed; Players=100
    Connections=8; Port=$port; Rate=$rate; Duration=60; RealTime=$true
    LogDir='D:\qa\route-bench'}
& ./scripts/bench-routes.ps1 @common -Warmup 0 -OneRequestPerPlayer -Mix config/bench/route-cold.json
# 保持实测请求速率，用预热时间覆盖全部匿名 UID；不要为凑样本提高速率。
$warmSeconds = [math]::Max(5, [math]::Ceiling($common.Players / [double]$rate) + 2)
& ./scripts/bench-routes.ps1 @common -Warmup $warmSeconds -Mix config/bench/route-read.json
& ./scripts/bench-routes.ps1 @common -Warmup 0 -OneRequestPerPlayer -Mix config/bench/route-write.json -ReadbackMix config/bench/route-readback.json
```

冷读每个 UID 只请求一次；进程启动至就绪的 `serverReadyMs` 是单独的 100ms 轮询粗测，不进入路由 P95，也不是清空磁盘缓存的冷启。热读必须先让每个 UID 至少完成一个已核对的读取，再以持续运行的业务时钟测量；不只取缓存命中。示例权重是复测起点，不是实测比例。一次写入每 UID 只写一次，必须收到 4 号实际入驻的非空 delta；随后读回同一批 UID，回读另记到 `readback.json`，不并入写入 P95，也不声称重启后耐久性。确保 `Rate × Duration ≥ Players` 且每个重点路由有足够样本，否则延长观测或保留「样本不足」，不能提速刷次数冒充真实负载。

每轮新目录中的 `context.json` 存模式、摘要、压力级别和就绪耗时；`bench.json` 记录预热/测量、成功/HTTP/传输/超时/业务失败、漏发、P95/P99。定速时另见 `requestLatency.p95Us`（发送至读完）和 `dispatchDelay.p95Us`（发压器等待）；主 `p95Us` 包括排队，不能用两个分位数相减来推导。JSON 契约检查支持原始和 gzip 响应、限制解码大小；业务校验在收完响应计时之后，仍消耗发压机 CPU。旧的无断言配方和冻钟 p99 闸门只作传输/缓存回归，不算真实负载报告。

### 从隔离原生客户端窗口统计

复用现有 `Get-ClientAuditBatch`，不用把存档或完整抓包交给统计器。开始前读基线，玩家做完目标动作后用同一进程、同一回环 Origin 读后一批；有 pending 则等该批结束。按事先计划的路由截取 `routes`，只导出 method/path、两个网络序号、状态、毫秒、长度与时计类型。不要导出 query、headers、正文、凭据、用户身份、Origin、完整桥 JSON 或导出 HAR。业务验收用同版客户端页面及独立读回判定；只有真实非空读结果标 `verified-read`，确认了变化才标 `verified-write`，事先计划的拒绝且确认没变化才标 `verified-rejection`。没有把握用 `unverified`。

```powershell
# $bridge 和 $origin 必须是该隔离客户端的同一桥二进制和回环 URL。
Import-Module ./scripts/lib/ClientRuntimeAudit.psm1
$before = Get-ClientAuditBatch -BridgeExe $bridge -Origin $origin
# 手动执行本轮方案，并用隔离读回核对业务；这里不要批量重发动作。
$after = Get-ClientAuditBatch -BridgeExe $bridge -Origin $origin -Cursor $before.cursor
$planned = @{'POST /building/sync'=@{success=1;rejection=0}}
$verdict = @{}  # 仅将已核对身份和业务的观察序号设为 verified-read、verified-write 或 verified-rejection
$rows = @(foreach ($r in $after.network.routes) {
    $route = "$($r.method) $($r.path)"
    if (!$planned.ContainsKey($route)) { continue }
    @{route=$route; seq=$r.seq; updatedSeq=$r.updatedSeq; status=$r.status; state=$r.state
      timing=$r.timing; durationMs=$r.durationMs; responseBytes=$r.responseBytes
      expected='success'; business=$verdict["$($r.seq)"] ?? 'unverified'}
})
$window = @{session=1; phase='warm-read'; before=$before.cursor.networkSeq; after=$after.cursor.networkSeq
    enabled=$after.network.enabled; dropped=$after.network.dropped
    possiblyTruncated=$after.network.possiblyTruncated; planned=$planned; rows=$rows}
# 多窗口必须同构建、同内容包、同合成种子；session 是本次报告内匿名编号，每重启一份新号。
$reportInput = @{schema=1; source='native-client'; build=$commit; package=$contentHash; seed=$seedSha; batches=@($window)}
$reportInput | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $anonymousInput -Encoding utf8NoBOM
(& ./scripts/bench-route-report.ps1 -InputFile $anonymousInput).routes | Format-Table
```

`phase` 只能为 `cold-read`、`warm-read` 或 `write`；冷读每会话每路由只计一次。计划拒绝要显式登记 `planned.rejection` 和该行的 `expected='rejection'`。窗口重叠、缺行、重复、旧请求跨窗完成、抓取上限、身份重置或丢包都不能当作通过。有失败的组仍显示成功样本 P95，但标记 `incomplete`；轮询观测（`observed-poll`）只供粗看，不和原生时计混算。脚本用最近秩分别算每条路由每阶段 P95，默认至少 100 个有效原生样本才比较临时 10ms 门槛；按实测超额时间排行只是排查顺序，不是整体页面耗时。若慢的是 UI 而不是路由，回到页面渲染/端到端观测，不做无效服务端改动。

既有八人隔离样本只验证过基建投影和规划，不含这些常用路由的原生性能分布。四类纯合成窗口验证了分组与错误归类，不能作为真实性能数据。现有资料不足以宣称 10ms 已满足或据此改造生产路由。

## 设计路由验收用例

用 `方法 + 实际路径 + 业务分支` 标识用例，记下服务构建、目标客户端及资源版本、内容包和决定结果的存档前值。执行前分别写下两项预期及其依据。

| 要确认的预期 | 执行前如何确定 | 执行时看什么 |
| --- | --- | --- |
| 业务逻辑 | 按该版本的内容表取数，按官方说明、独立的已知行为记录或注明版本的 PRTS 机制说明确定条件。用前值推算应扣、应得、应删除和应保留的字段。例如领取一次的期望库存为原数量加该档奖励 | 比对业务结果及独立读回的玩家状态。购买要同时核对扣费与到账，拒绝时核对受保护的字段 |
| 客户端行为 | 从目标版本的正常玩家操作记录、同版抓包或客户端声明与调用处，确定入口是否发包、发送哪些字段、如何解码，以及回调后哪个模型或界面应改变。记录依据能支持到哪一步 | 在原生入口做一次操作，关联实际请求、响应与回调后的模型或页面。若预期由本地拦截，同时核对控件状态和完整观察窗口内的请求记录 |

契约、生成代码和当前 handler 可用来定位字段。响应、日志和管理读回能验证本次执行是否一致，规则依据仍需独立取得。抓包注明来自官方服务还是本地服务，它能证实线上传输的字段。客户端是否成功消费响应，要看回调及其后的模型或界面。若只有被测实现可作依据，或核对版本和触发条件后仍有分歧，将受影响的预期记为「待确认」。[协议契约与证据来源](../data/03-protocol.md)

| 待判定的行为 | 最少操作 | 通过依据 |
| --- | --- | --- |
| 查询能返回正确对象 | 用已知有数据的对象查询一次。需要区分空结果时，再换成已知为空的对象 | 核对 HTTP 状态、响应形状、对象标识及能区分两个对象的字段值。若顺序属于契约，一并核对 |
| 写入、扣费或发奖 | 从隔离存档读出有关字段，选一个与现值不同的目标，提交一次，再经查询或全量同步读回 | 业务结果、响应中约定的增量和读回值各自符合预期。例如按内容包单价和数量算出余额差额，同时核对物品数量。涉及删除时核对删除键及读回时该键是否消失 |
| 条件拒绝或边界 | 保持请求格式合法，只改变一个业务条件，例如余额恰好足够与差一个单位。若改动的是请求解析，则只改变目标字段的类型、缺省或空值 | 按[错误定义与业务结果码](../data/03-protocol.md#响应与失败)核对具体分支。业务拒绝还要读回受影响的字段，确认这次拒绝没有扣费、发奖或推进进度 |
| 客户端能完成操作 | 尽量用同一次原生操作取得上列业务用例的响应和读回，按批次游标核对相关请求与新增客户端错误 | 核对选中对象、到账提示或下一步是否可继续等预先指定的结果。页面命中缓存只覆盖展示，手工 HTTP 拒绝只覆盖服务端，原生发包函数的结果只覆盖实际观察到的回调和模型 |

按本轮改动选择适用的行。多条路由可共用一次登录、一个隔离存档和一段玩家流程，前一步读回的值可作下一步基线。同一解析器的相同边界可选一个代表验证。每条声称已验收的路由仍须有自己的请求和断言。若几个写请求会改同一字段，在下一笔前读回，以便定位是哪一笔出错。

每个分支留一行 `方法/路径 · 分支和前值 · 逻辑预期及来源 → 实际/证据 · 客户端预期及来源 → 实际/证据 · 两项结论`。两项预期各有依据且实际结果均吻合，才记该玩家分支「通过」。有明确差异时记「失败」并指出字段或界面状态。预期已知但缺少观察时记「未验证」。仅供直调的异常输入单列服务端结论。修复后复测原失败分支和受影响的共用路径。

### 示例：主题切换的解锁条件与客户端表现

国服公告说明博士声望达到 50 级可解锁并使用「夜间」。PC 2.7.91 实测所用内容包 `690cf020…` 的 `display_meta_table.HomeBackgroundData.ThemeList` 中，「夜间」为 `tm_rhodes_night`，「大荒」为通过组合包获得的 `tm_sui_1`。用管理接口 `GET /admin/v1/players/{uid}/partitions/homeTheme` 记录隔离账号的当前主题 A 和解锁记录。若「夜间」已解锁且不同于 A，可用作 B；若账号未获得「大荒」，可用作 C。[官方功能公告](https://ak.hypergryph.com/news/2023095012) · [PRTS 界面主题一览](https://prts.wiki/w/界面主题一览)

| 分支及操作 | 业务逻辑与服务端读回 | 客户端预期与观察 |
| --- | --- | --- |
| 应用 B | 从 A 切到 B，命中 `POST /homeTheme/change` 且 `themeId` 为 B 时，预期 HTTP 200，`playerDataDelta.modified.homeTheme.selected` 和管理读回的 `data.json.selected` 均为 B。保存此时的分区 | 从玩家入口应用 B，记录实际路径。核对回调后的 `playerHomeTheme.selectedId` 和主页样式。若入口走预设更新，按实际路径记录，再从 A 单独验证目标路由的原生请求和模型 |
| 尝试应用 C | C 应无法成为当前主题。对 `/homeTheme/change` 提交 `{"themeId":"tm_sui_1"}`，本项目的拒绝预期为 HTTP 400，管理读回的整个分区应与上一步一致 | 先记录 C 是否出现在列表，再核对当前主题仍为 B。要验证锁定按钮的行为，另取原生列表中可见且未解锁的条目。具体控件、发包和提示分别以同版证据为准 |

PC 2.7.91 已有原生发包、响应解码及模型读回记录。锁定分支的 HTTP 400 来自本机直接请求。该版本的 `_UpdateSelectingTheme` 另有对 `/charRotation/updatePreset` 的引用，主题页的实际路径、渲染结果和锁定交互需以对应玩家操作取证。若该操作已捕获目标路由对 C 的拒绝及分区读回，可直接复用这一笔。准备复用账号时切回 A。[主题验收](homeTheme-2026-11-16.md) · [PC 原生请求记录](pc-client-routes-2026-11-28.md) · [客户端路由索引](client-route-index.csv)

## PC 玩家操作

客户端启动后核对本机服务地址，等「开始唤醒」可交互后点一次。使用桥观察时，等 `game_state` 的场景为 `home` 且 `localService.synced=true`。到达大厅后按当前显示处理签到或活动弹窗。

保持网络监控和 Unity 错误采集开启。同一玩家流程用一组点击与状态断言覆盖。每次页面切换或写操作先等到预期界面或模型状态，再执行依赖步骤。批末读取本机游戏请求与新增 Unity 错误，必要时按时间窗口核对 `Player.log`。游标与客户端进程一起使用，换进程时重取基线。

保存或领奖后，返回会重新读取结果的页面并纳入同一批次。停服前复查本进程的累计 Unity 错误，将晚于保存响应出现的异常和堆栈补到报告。

批量切换商店页签时，用对应请求完成和当前页的商品文本核对加载结果。已读取过的页签可能用缓存，读回选中页签和商品即可。重复名称的商品卡按当前容器内的商品名和价格定位，扣费后等实际到账页出现，关闭并读回商品或库存再操作下一笔。全局确认层也要检查，已出现确认层时直接处理当前弹窗。

基建用 `UI/page_container` 定位当前页。可通过 `FocusRoomInVault(slotId)` 聚焦后用设施名和原生槽位核对对象，一次完成同一设施的收取、数量变化和结算。报价或策略弹层需要等实际确认或关闭后再取网络结果。原生排班链路在同一连接中编排，每一步按预设数和驻员读回决定是否提交下一步。

进驻总览可在同一批执行队列轮换、切到非工作区、干员休整和编辑锁位。锁位要等二次确认后再读回。加工列表的克隆卡片用名称、可用数量和实际卡片实例定位。`UILongPressButton` 的短按走原生 `OnPointerDown`、`OnPointerUp`，选中后读加工台的配方与份数。训练缺料时可从材料详情的「获取方式」直接跳到加工站并带入对应配方。训练结算用训练位和技能等级交叉确认，保留结算前后的错误游标。

建造模式用槽位模型的 `slotId` 识别建造图对象，调用 `BRoomSlot.OnRoomClick` 后确认选中的槽位和打开的面板。施工和完工各自读取等级、施工状态和容量。核对降级和清理时，保留确认页所列的扣费、返还和容量，提交后对照库存及槽位。装扮保存后返回房间读氛围，预设保存后从列表和同步状态确认名字与方案是否入档。

好友往来可在同一本机服务中预置两名好友。领取线索从会客室右上角打开「接收线索」，在虚拟列表中按阵营和发件人定位。回访批同时读当前场景、访问者到账和对方来访记录。

核对好友申请时，在准备阶段建立待处理申请和用于搜索的账号。按「昵称#编号」定位实际列表行，再找行内的活动按钮。昨日信用可在准备时先同步一次，随后跨日启动 PC，让服务自然生成待领奖励。

干员页通过当前页面的返回或主页菜单导航。等新页面、目标干员和转场状态都确认后再操作；晋升后先退出揭晓动画。服装等分页从选中项的绑定读回确认预览已切换，再点击穿戴。快捷编队可一次选多名干员，确认后切换编队页签，读回原组以核对这次提交。

普通作战先从主页打开终端，检查活动画布上的引导及弹窗。按高亮控件完成当前引导后再进入关卡预览，确认按钮无遮挡后才用 `ui_click` 调用原生事件。开战和结算共用一个批次游标，按同一个 `BattleInOut` 战斗 ID 核对转场、帧号、`battleFinish` 和原生结果。已有战斗 ID 时先检查覆盖层，失败页继续按钮可用后点一次，再读回结算与返回终端。

曲谱引导可读 `AVGTutorialPanel` 当前等待和实际高亮的 `AVGFakeButton.target`，把连续步骤放在一批。关卡节点含同名克隆时，根据可见关卡编号定位到具体实例，再点实例内的按钮。剧情快速播放仍会停在对白选项，选择后等到账页出现，再开始下一项。

通关后先检查结算页上的代理指挥保存弹层，点「确认」后再退出结算。同一进程可使用刚保存的录像缓存，冷启动后沿代理指挥入口可观察服务端 `getBattleReplay`。各进程分别取日志和网络游标。

已进入剿灭分区时，从关卡跳转列表按可见名称选图。领取突破后关闭到账和作战进度弹层，再读预览页的阶段数。扫荡可连续核对常规与封顶收益，每次比对确认页的预计合成玉、卡和理智。准备夹具时分别检查无助战最高纪录和旧录像标记。手动作战结算先确认作战简报，再退出结算并取一次返回界面的错误游标。

保全派驻可在同一批核对周期任务、清理奖励和全权委托，每笔写入后对照库存和周期累计。用编队记忆缩短开局准备。确认增调前先读当前候选的选中状态，提交后读剩余轮次再操作。跨多层的界面可载入由实测存档派生的隔离夹具，记录预置层数及实际触发的请求。

重启锚点用 `AVGTutorialPanel` 读对白等待、区域点击和 `AVGFakeButton.target` 指向的按钮。初招可在快捷编队中按当前卡片的干员实例一次选满，确认后读回行动队伍。采集基站可先用原生卡牌检查可部署格。终止行动后对照建设倒计时、客户端结束状态和实际结算请求。

准备消耗品保险库夹具时，同时确认内容包的可保管标志和当前服务的物品详情池。存入、取出和重开保险库可放在同一批，依次读回仓库与保险库数量。

核对随机凭证时，选用同一内容包和独立配置文件，记录抽取池和详情展示数据。逐项用券后先读库存和奖励，再进入下一张券。

每个域列实际触发的路由、界面或模型结果和错误。游标有丢弃、结果可能截断或错误采集未开启时，注明日志证据的范围。入口只读到已有模型、预期拒绝和已验证写入分别记录。用统一批次结果代替截图，确有视觉问题时再采图。

## 续跑与共享环境

- 请求可能已扣费、发奖或生效时，先读回对应状态，不整批重发。
- 仅操作本轮确认归属的进程与端口；共享环境有占用时改用隔离端口。运行前核对路径、配置和所属状态，结束后恢复本轮改过的连接。
- 中断续跑只记录必要的请求标识、当前状态及证据位置；凭据留在内存，输出前脱敏。
