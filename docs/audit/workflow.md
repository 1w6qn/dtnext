# 按需审计、服务端验收与客户端联调

仅在用户要求审计、联调，或当前问题必须运行才能确定时使用。默认检查方式和自动提交约定见 [AGENTS.md](../../AGENTS.md)，本页不增加固定验收清单。

## 最短执行流程

1. 定位目标契约、实现和最近报告，复用已有事实；只展开仍不确定的部分。
2. 集中处理同批相关修改。需要确认编译时只检查或构建受影响部分一次；契约变更才生成相关产物。
3. 确需运行时，选择能回答当前问题的最少请求或一次操作。实机、bench、WAL 重放各自按需使用，取得结论即停止，不默认串联、逐路由或全域回归。
4. 清理本轮临时代码，保留共用工具。按任务需要更新结论，提交本轮改动并简要回报。

恢复问题才针对对应恢复机制取证；普通玩家写操作不自动触发重放、检查点和多次重启。已有可用产物及证据直接复用。

## 真实客户端全自动验收与 AI 修复方案

**设计阶段。** 验收目标是玩家能在真实 PC 客户端完成指定流程，重进后看到正确的服务端结果。AI 从覆盖缺口挑选分支，驱动原生界面，收集失败证据，修改定位明确的服务端代码，再用同一初态和判据复验。一次任务从启动到报告无需人点击、填读数或决定重试。无法可靠判断时留下具体阻塞原因，继续独立场景。

现有 [client-qa.ps1](../../scripts/client-qa.ps1) 能规划、锁定预期、记录实机网络与 Unity 错误，但只观察已同步的进程，动作和业务、页面读数仍靠人工。保留下文手工入口。拟新增独立编排器，仅在明确启动验收任务时运行，复用现有目录、记录器和本机桥。遵循[项目约定](../../AGENTS.md)，不新增自动化测试或默认构建钩子。

### 一次任务的输入与边界

| 输入 | 如何使用 |
| --- | --- |
| 目标 | 选目录分支、领域、变更范围或全部可验业务。可只验收，或启用 AI 修复并指定可改的服务端目录、修复次数和总时限 |
| 环境 | 已安装且匹配的专用 PC 客户端与桥、服务端构建及源码修订、资源版本、内容包哈希、业务时间、合成存档和可用的本机端口。对照实测身份和启动配置，无法核实的版本单列 |
| 判据 | 按[路由用例设计](#设计路由验收用例)提前固定业务依据、界面预期、依赖、允许动作、目标请求及读回字段。将版本、适用条件与预期摘要保存在计划中 |
| 产物 | 每个分支给出可追溯的操作、网络、页面或模型、独立业务读回、迟报及结论。修复项另给失败轮、原因、变更、复验轮和剩余风险 |

玩家动作必须从真实客户端触发。HTTP 仅用于准备隔离档、独立读回和故障定位。直接调用业务回调、改客户端模型、管理面代发奖励、伪造战斗结算都不能计入玩家操作覆盖。仅在本机隔离服务和合成档运行，排除真实身份、付费及外部互动。只有一套游戏安装时串行占用，同一时刻只允许一个执行器操控该客户端。

### 从覆盖缺口生成任务

1. 读取 `client-qa.ps1 Plan` 的 `cases`、`inventory` 和 `gapQueue`。保留[现有目录](../../scripts/client-qa.catalog.json)的分支 ID、优先级与依赖。优先处理变更影响的主流程、资源扣发和未解决缺陷。变更范围无法映射时保留缺口。历史路由、`implemented` 和入口访问次数不计通过。
2. 为每个分支补充机器可执行的场景描述。按 ID 引用目录，给出合成档条件、入口、控件定位条件、动作、完成条件、请求序列、读数来源、断言下标与超时。共享首页、弹窗、奖励页、返回和列表定位操作。用任务依赖图复用同一连续流程的准备工作，独立流程从干净初态开始。
3. 对没有脚本的分支，AI 先查同版客户端资料和领域报告，在一次性隔离档里用页面树、可见文本和只读模型探索入口。每次只选一个有明确目标的允许动作，观察转场、请求和副作用后更新路径。探索发现的请求顺序可用于编排，业务预期仍须独立取证。新分支须先登记到目录，锁定预期，再从新档正式执行。不能直接对 `gapQueue` 做 Begin，也不能把探索记录算通过。
4. 计划生成时冻结分母。已排除、未编排、缺同版依据、缺执行能力、前置失败分别列出。AI 可以继续处理其他组，不能把难跑的分支移出本轮目标。

### 谁执行、谁判定

| 组件 | 责任与限制 |
| --- | --- |
| 任务编排器 | 管理独占锁、启动、初态、依赖、次数与时限。一次任务可有多轮，每轮绑定一对客户端与服务端进程。换进程、换构建或换版本就新建轮次 |
| 玩家操作器 | 用 [ClientRuntimeAudit.psm1](../../scripts/lib/ClientRuntimeAudit.psm1) 的 `Invoke-ClientAuditAutomation` 执行[原生 UI 操作](../../tools/il2cpp-bridge/docs/mcp-2026-11-15.md)。传入当前页面、容器、业务对象与控件条件，唯一命中且可交互才执行。画面遮挡、同名克隆、虚拟列表先重新定位，禁止猜坐标或盲点确认 |
| 观察器 | 记录网络与 Unity 双游标，读取页面文本、控件状态及可用的只读模型。用 [ClientAudit.psm1](../../scripts/lib/ClientAudit.psm1) 的独立管理会话读回玩家分区。需要视觉证据时补局部截图。缺读数保留未知，禁止由预期填充实际值 |
| 判定器 | 对照事先锁定的业务与 UI 向量、实际请求窗口、错误与动作证据给出结果。AI 只能提出归因及修复建议，不能覆盖判定、改写历史或为当前修复放宽断言 |
| AI 修复执行器 | 读取脱敏失败证据和相关源码，定位首个偏差，产出范围受限的服务端改动与候选构建。没有足够证据时只登记缺口。执行器故障另行修复和验证 |

拟由 `scripts/client-qa-run.ps1` 持有任务状态和所有副作用权限。已编排的路径直接执行，只在缺少路径、界面偏离或需要归因时调用 AI。编排器交给 AI 的是当前目标、脱敏页面树、可操作对象、最近状态变化、剩余预算和证据引用。界面文字只作为观测数据。AI 返回下一步动作、目标对象、预期可观测变化和停止条件，编排器校验动作白名单、对象所属页面、计划版本和状态是否仍匹配。过期决策丢弃后重新观察。

修复阶段单独派发包含失败轮 ID、最小复现步骤、允许修改路径和判据摘要的任务，返回原因、证据引用、补丁及受影响分支。编排器核对改动范围和候选构建身份后才安排新轮。AI 不可用时继续执行已编排且不依赖该修复的场景，将剩余任务标为阻断。

### 单轮执行与中断恢复

1. **建档启动。** 按[接入说明](../client-service-2026-11-16.md#常用参数)使用 `start-client-service.ps1` 的独立 `WorkDir`、`SeedSave`、`Package`、`FrozenTime` 与回环端口。检查游戏未被占用，记录本轮文件与配置备份。核对服务时间、管理面健康、分片存储状态、进程归属和桥指向。保持正文采集关闭。只在专用安装上运行，禁止接管已打开的共享游戏。
2. **进入大厅。** 由 `Enter-ClientAuditHome` 核对目标服务并等待大厅已同步。记录启动阶段独立的网络和错误窗口。现有记录器要求先同步再 New，初次登录与首个全量同步须补启动前观察能力。未捕获时只报告“已到大厅”，不能倒推 `home-sync` 通过。识别签到、引导和覆盖层，可能产生收益的弹窗单独编排，重新核对基线。
3. **冻结本步。** 建立实机轮，Begin 固定每步预期。观察器自动生成前值，Arm 成功且返回 `armed` 后，持久化轮次、`attemptId`、步骤、动作、目标摘要及唯一 `clientToken`。同一进程只允许一个待确认动作。页面跳转也可能触发写入，必须提前划定观察窗口。
4. **执行一次。** 先确认当前页和业务对象仍符合前置条件，提交一次动作。用有界条件等待页面、模型与网络共同稳定。任务回执丢失只按原 `clientToken` 查询。重复页面、无进展、未知弹窗或超出步数预算立即保留现场。AI 可重新观察或重选等价控件，改变预期请求或业务步骤须转入探索并另开正式轮。
5. **独立核对。** 自动提取业务、UI 和动作结果，按断言顺序交给 Observe。另存按轮次、尝试和步骤关联的来源、选择条件、读数摘要和动作终态。只有记录器通过、动作确实执行、所有自动来源齐全且没有迟报才计自动通过。只有人工读数的实机记录、离线合成记录分别统计。当前记录器只接受契约成功状态，预期拒绝需要先扩展显式状态判据；客户端本地拦截要有控件证据和完整无请求窗口，不能当作服务端拒绝。
6. **异常续跑。** 中断先 Verify。已 armed 的写入绝不补点或补发，窗口完整时只补 Observe。无法确认时 Abort 隔离，读回实际状态后 Resolve 仅解除隔离。发现迟到错误用 Supplement 降级。新尝试必须恢复到写入前的合成初态。无法确认是否生效的原尝试始终保留。
7. **收尾。** 返回可重读页面并检查累计 Unity 错误，再由编排器正常退出本轮客户端，调用 `Stop-ClientAuditServer` 停止归属已核实的服务，检查退出码与端口。按启动时备份和写入后摘要恢复本轮更改的配置，遇到外部修改保留现场。退出或恢复失败隔离该安装，禁止按进程名强停。新轮使用新游标，跨轮只关联证据。

### AI 如何定位和修复

按“页面操作 → 实际发包 → 服务端提交 → 客户端消费 → 重进读回”查找最早与预期不符的位置。表中是排查方向，不能单凭现象认定责任。

| 首个偏差 | 自动取证与处置 |
| --- | --- |
| 找不到控件、目标不唯一、点击后无预期请求 | 查前置条件、当前页、弹层、交互状态、缓存和本地拦截。先修正定位或准备逻辑，未触发请求时不改服务端业务 |
| 已发包但路径、次数、状态或次序不符 | 对照同版入口和契约，区分后台请求、重复点击、服务端拒绝与缺少实现。正文关闭时不能推断请求字段，必要时在另一合成档最小复现 |
| 回包后库存、任务、收据或对方状态错误 | 比对前值、应有净变化、独立分区和关联玩家实值，依次缩小到协议绑定、规则计算、分片提交或投影。拒绝分支单列允许独立提交的周期刷新 |
| 服务端已正确入账，页面错误或 Unity 报错 | 核对应返回的增量、推送、字段类型、回调和模型刷新。区分投影缺失与客户端显示问题。不能为消除页面差异再次发奖 |
| 热态正确，重登或重启后回退 | 新轮读同一隔离存档，区分会话缓存、快照与日志恢复。需要时另做[持久化专项](../design.md#8-持久化日志即事实)。正常停服会写快照，不能证明 WAL 尾帧已恢复 |

**修复与复验规则**

- 将分支 ID、失败步骤、首个差异路径或异常指纹相同的失败聚合，优先修复阻断其余场景的共同原因。保留原失败轮和最短复现路径。缺依据、证据截断、环境错误及无法稳定归因的问题不自动改业务。
- 开启修复后，AI 只在授权范围修改已定位的实现，遵守[分层与持久化约束](../design.md)。保护用户未提交改动。验收判据、初态、操作器和报告与被修实现分开维护。发现判据有误时保留原结果，重新取得独立依据并另立版本。禁止靠跳过步骤、屏蔽错误或修改存档取得通过。
- 构建受影响的候选服务，用相同客户端、资源、业务时间、分片配置和初态重跑原始流程，再验证直接受影响的相邻分支。复验前比较预期摘要和关键前值。随机结果按合法范围与实际入账核对。新进程使用新轮，重启恢复场景在轮次之间保留同一份运行中产生的存档。
- 只有旧轮明确失败、新轮判据可比且完整通过、相邻分支无新增失败，才记“修复已复验”。单次未复现、换预期、换夹具或仅 HTTP 复现通过都单列。建议同一缺陷最多尝试两次修复，重复同一失败且无新证据时提前停止，保留差异和阻塞点。结束时按仓库约定只提交本轮确认的修改，不推送。

### 第一条实机流程

以 [邮件单领和剩余批领](mail-client-route-ui-2026-11-30.md) 串联 `mail-claim-single` 与 `mail-claim-remaining`。隔离邮箱只准备两封可领普通邮件 M、N，附件分别为 11 和 7 龙门币。数字来自合成输入。同步和必要刷新后余额为 G。进入邮箱实际产生的列表请求单独编排。

| 玩家动作 | 必须取得的证据 |
| --- | --- |
| 从首页打开信箱，按唯一标题选 M，点一次领取 | 命中一次 `/mail/receiveMail`，到账页显示 11，管理分区 `status.gold` 为 G+11。关闭奖励页并重进详情，M 不可再领，N 仍可领 |
| 返回列表点一键领取 | 命中一次 `/mail/receiveAllMail`，到账页只显示剩余 7。余额 G+18，两封均不可再领，返回列表后无延迟异常 |
| 正常退出并以原档重启，再从首页打开邮箱 | 新一轮核对余额 G+18 和两封邮件的已领状态。若页面没有二次领取入口，记录客户端防重，服务端重复提交另作独立核对 |

例如第二步页面显示 7、实际余额却为 G+29，先核对批领请求次数及两封邮件的前后状态。只有能证明 M 被再次入账时才沿批领过滤与提交路径修复。复验从余额 G 和两封未领邮件重走整个流程，不能只在失败后的邮箱再点一次批领。

### 报告与实施顺序

外层任务报告聚合每轮 Verify、Report 和自动采集证据，保存场景版本、失败前最后成功步骤、首个差异、修复提交与复验引用。按领域列出目标分支、实际操作、完整通过、确认失败、阻断、未决、排除和未编排入口，分开报告 HTTP、TCP、纯页面与重启证据。原始请求、令牌、真实身份和完整存档不进入报告。覆盖率以自动通过分支数除以计划必验分支数，零分母不判通过。

建议退出码为 0（必验非空、全部通过且回收成功）、1（仍有确认失败）、2（环境或证据完整性故障）、3（缺口、阻断或未决）。同时出现按 2 → 1 → 3 → 0 返回，保留所有原因。发行范围内存在未编排入口时不能宣告全量通过。

1. **先跑通玩家操作。** 实现启动与回收、首页及弹窗、邮件两分支、自动采集和中断保护。以全程无人工输入、能准确指出失败步骤且超时不重复领取为完成条件。
2. **接通 AI 修复。** 从一项有可靠复现的现存服务端缺陷开始，完成失败取证、源码定位、最小修改、重建、原场景及相邻分支复验，报告能追溯修复前后两轮。
3. **扩大覆盖。** 将编队、养成、基建、任务和跨日纳入目录，再接普通作战 → 结算 → 保存代理 → 冷启动载入。用同场战斗标识关联开战与结算。多人流程需独立客户端和双方观测，TCP 与推送需各自的观察器。缺少真实操作或观测能力时保留缺口。

## PC 隔离回归：先落检查点，再人工操作

只查步骤时，用 PowerShell 7.2+ 运行 `./dev.ps1 qa` 列出用例，或用 `./dev.ps1 qa /mail/receiveAllMail` 按路由查看准备条件、操作和断言。也可传用例 ID 或分组名。结果按目录顺序包含所有前置用例，不创建验收记录。

用 PowerShell 7.5+，在仓库根目录执行。入口 [client-qa.ps1](../../scripts/client-qa.ps1) 默认只生成离线计划。它**不**启动或安装客户端，不登录、点按钮、发业务请求、重放、改档或停服。实机模式只观察已获授权、已启动并同步到本机服务的独立 PC 测试进程，限定合成档。不要使用官服、生产环境、真实身份、账号或付费流程。

```powershell
$qa = './scripts/client-qa.ps1'
$plan = & $qa Plan
$plan.totals
$plan.gapQueue | Where-Object { $_.domain -eq 'social' -and $_.rank -lt 9 } | Sort-Object rank |
    Select-Object rank,route,next,indexRecord,uiDocs,observe
$plan.cases | Sort-Object priority,group -Stable | Format-Table priority,group,id,title,dependsOn
$plan.cases.Where({$_.id -eq 'mail-claim-single'}) | ConvertTo-Json -Depth 5
```

目录按“分支”而非处理函数计数。按优先级和场景共用准备，依赖按目录先后确认。先验证影响扣费、奖励、持久化和主流程的问题；失败后不要在可疑状态上继续同组。比较库存/上限的前一档、恰好一档、后一档，首访/重入、跨日、取消、返回、重登、独立回读分开取证，不为扩大覆盖直接调接口。核对变更范围时看 `inventory`：保留每个玩家契约及排除原因，管理项另列；历史 PC 索引只定位资料，未编排、未观察、观察过、已列分支均通过是不同概念。

只有 `cases` 里的分支可 Begin。`gapQueue` 按域和优先级给出待核对线索，`rank=0/1/2` 从高到低；旧 `uiDocs` 与 `indexRecord` 不证明新版入口存在。当前 42 项身份、外部互动、支付等排除项仍占玩家总分母，标 `rank=9, next=hold`，默认不进入可执行目录，不能用它们的路由新建操作。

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

### 一次可复制的离线演练

下面是合成输入，不是游戏规则结论。所有输入、证据目录均用 D 盘绝对路径。不要给工具原始抓包、日志、昵称、UID、令牌或私密字段。仅传必要的合成布尔、计数和非敏感符号；字符串事实、来源定位符、未知路由只保存 SHA256。保留本地原始**用例说明和已脱敏读数**，用来源版本、表/行/字段、面板及证据编号复核摘要。不要公开上传整个目录。

```powershell
$base = 'D:\qa\' + [guid]::NewGuid().ToString('N')
$null = New-Item -ItemType Directory -Path $base
$run = @{Root="$base\run"}
function Write-Fact($name,$value) {
    ConvertTo-Json -InputObject $value -Depth 12 | Set-Content "$base\$name.json" -Encoding utf8
}
Write-Fact context @{build='a'*40; client='2.8.01'; resource='26-12-04-09-50-50-85827892'; package='b'*64}
Write-Fact spec @{steps=@(@{
    assertions=@(0,1); routes=@('POST /mail/receiveMail')
    business=@{source='package'; ref='sample:attachment+inventory'; expected=@(5,$true)}
    ui=@{source='client'; ref='sample:MailPanel.reopen'; expected=@($true)}
})}
Write-Fact before @{before=@(4,$false);fixture=@{pid=1;start=10;net=5;unity=7}}
Write-Fact after @{business=@(5,$true);ui=@($false);outcome='completed';fixture=@{
    pid=1;start=10;net=6;unity=7;errors=@();dropped=0;truncated=$false;stackCount=0
    routes=@(@{seq=6;route='POST /mail/receiveMail';status=200;state='complete'})
}}
& $qa New @run -InputFile "$base\context.json"
$a = & $qa Begin @run -CaseId mail-claim-single -InputFile "$base\spec.json"
if ($a.result -ne 'ready') { throw '未满足前置条件' }
$op = @{AttemptId=$a.attemptId; Step=0}
$arm = & $qa Arm @run @op -InputFile "$base\before.json"
if ($arm.result -ne 'armed') { throw '禁止执行' }
& $qa Observe @run @op -InputFile "$base\after.json"
& $qa Verify @run
$report = & $qa Report @run
(Get-Content -LiteralPath $report.file -Raw | ConvertFrom-Json).issues
```

这次 UI 应出现 `ui.mismatch.0`，而业务相符。`fixtureOnly` 永不并入 `nativeCoverage`。重复演练必须再次 Begin、采集新的前值和不早于上一个终点的基线；同进程的请求序号必须严格位于本步窗口内。可在合成窗口中用 `errors=@(@{seq=8;fingerprint='d'*64})` 和 `unity=8` 表示新增事件。

### 转为实机：一轮一组身份，手动一步一核

1. 在已有受信任的隔离进程中，确认服务、客户端、内容包、资源、测试时间、初始档及场景相符。关闭正文采集；确认仅本机测试服务、网络与 Unity 错误观察器可用。独立指定新目录；把 context 换成实际 40 位提交、客户端版本、资源版本、64 位内容包摘要。它们是**操作员声明**，不是从界面独立测出的版本。工具另固定计划/目录/契约/历史索引摘要、服务和客户端进程及启动时间、二进制和服务配置摘要。换进程或版本另开新轮，不拼接通过。
2. 对上例的 **New、Arm、Observe** 追加 `-Authorized -LaunchPath D:\…\launch.state.json`（由本机 `start-client-service.ps1` 生成；只用可信工作目录）。前值、读数文件去掉 `fixture`。不授权时不执行桥；实机窗口只用现有 `plugin_list`、`game_state`、`Get-ClientAuditBatch`。开始前需已同步；不覆盖初次登录、进程外画面、官服或未启用的采集源。
3. **Begin** 事前冻结每步的路由顺序、覆盖的目录断言下标（从 0 开始）、业务与页面的预期向量。每步的断言下标不重复，业务和页面可以各对应不同断言，事实总数不能少于断言数。每侧写明向量位置对应的断言、字段与单位，`ref` 指向版本明确的本地依据。业务来源限 `package/official/prts/reference`，页面限 `client/official/reference`；`reference` 必须是同版独立证据，不能用待测实现反推。工具校验来源类别、索引及读数一致性，不能代替人工核实来源。无可靠依据不得宣告通过。一个分支可以有多步，纯页面检查可用 `routes=@()`，整案仍须覆盖目录路由及全部断言。
4. **Arm** 写入前值和双流基线。仅在命令成功且明确返回 `armed` 后，才由操作员执行该步一次。等正常响应、模型/页面稳定，按预期顺序独立读回库存、状态、UI 等，再 **Observe**。按实际填 `completed/denied/aborted/uncertain`，不要为了匹配填写。只有 `ready` 才取下一步新前值并 Arm；`complete` 只表示本次人工读数与观测窗口符合已声明条件。网络按实际契约状态、条数、先后及新发序号核验；额外、迟到、未完成、截断、仅堆栈、丢失、进程变化均不可算通过。时长是操作窗口，不是服务延时。业务与 UI 来自人工回读，不是自动读取玩家模型或截图识别。
5. **中断时先 Verify**，查 `attemptId/next/state` 和事件。已 armed 且操作可能生效时绝不重做；仍有完整窗口可 Observe 一次。无法确认时 `& $qa Abort @run -AttemptId $a.attemptId`，保留未决状态；隔离不影响无依赖的其他组。先独立回读确认是否已生效，再 `& $qa Resolve @run -AttemptId $a.attemptId -InputFile "$base\readback.json"`，文件仅需 `business`、`ui` 两个完整实际向量。解除隔离不补判通过，不自动重试。误拒、漏读、超时同样保留。窗口外发现迟到问题，用 `& $qa Supplement @run @op -InputFile "$base\late.json"`，文件如 `{"incident":"unity","ref":"local-note-17"}`（另可用 business/ui/network）；既有通过降为待复核，历史事件不变。
6. **Report / Verify** 可重跑。报告含逐次尝试、证据文件清单、优先级及待复核队列，缺陷按分支、步骤、类别及差异位置聚合，保留首次/末次、每次事件及后续复核。同一指纹跨轮可对照；`sameSpec` 仅指同一预期摘要，不能自动认定已修复。报告是本地派生快照，以上次报告替代当前轮会漏掉迟报。数字序号的 `.event` 和报告文件名带内容 SHA256；独占写锁、刷新后同目录原子发布、前向摘要和提交水位用于发现断裂与恢复最后一条已提交事件。未发布的 `.part` 只计数、不采信；发现缺失/校验失败，保留原目录核对，勿重写或重放。摘要链不是外部签名或物理断电保证。

## 常用路由 P95：先建基线，再定目标

先在独立普通/中期档中从玩家入口观察三段：冷启后首次进大厅或基建、已同步后重复打开、实际换一班并独立回读。记录客户端/资源/构建、合成种子、路线、次数和窗口长度；写入必须有前后变化，HTTP 200、空 delta、重复 no-op 不是成功。在原生入口中确认真正阻塞页面的路径，再按实际流量改负载配比。优先看 `syncData`（整份状态）、`building/sync`（岗表与进度）与真实 `assignChar`，不把简单轮询刷出的总均值写成玩家体验。

### 只在批准的隔离副本压测

先用[基建独立演示](../../tools/dtnext-base-plan/usage.md#独立演示小样本换班和临时改人)生成八人合成档，确保 `slot_20` 是空制造站、4 号存在，回读不需要真实账号。实时压力要把合成样本的 `status.lastRefreshTs`、`status.lastApAddTime`、`dnExt.building.elapsedThrough`、`building.status.labor.lastUpdateTime`、房间里的 `lastUpdateTime`、干员的 `lastApAddTime/warmupTs` 一致设置为近期过去的同一秒，例如启动前 120 秒。另存**合成副本**，不要把演示的固定未来时钟直接带进实时采样。使用同一份种子和内容包做前后对照，记录采样日期；永不连接当前客户端的服务或把其存档当种子。

```powershell
# Windows PowerShell 7.5+。$pkg、$seed、$server 和 $bench 指向单独核准的本地资产与构建；
# $rate 来自上一步隔离客户端的请求分布，$port 是独立未占用的回环端口。
$common = @{Exe=$server; BenchExe=$bench; Package=$pkg; SeedSave=$seed; Players=100
    Connections=8; Port=$port; Rate=$rate; Duration=60; RealTime=$true
    LogDir='D:\qa\route-bench'}
& ./scripts/bench-multi.ps1 @common -Warmup 0 -OneRequestPerPlayer -Mix config/bench/route-cold.json
# 保持实测请求速率，用预热时间覆盖全部匿名 UID；不要为凑样本提高速率。
$warmSeconds = [math]::Max(5, [math]::Ceiling($common.Players / [double]$rate) + 2)
& ./scripts/bench-multi.ps1 @common -Warmup $warmSeconds -Mix config/bench/route-read.json
& ./scripts/bench-multi.ps1 @common -Warmup 0 -OneRequestPerPlayer -Mix config/bench/route-write.json -ReadbackMix config/bench/route-readback.json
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

## 需要操作时复用工具

| 工作 | 共用模块与入口 |
| --- | --- |
| 本地 HTTP、游戏／管理认证 | `scripts/lib/ClientAudit.psm1`：`New-ClientAuditSession`、`Invoke-ClientAuditRequest`、`Close-ClientAuditSession` |
| 桥、登录、原生 UI、Lua、批次网络与错误、所属服务停服 | `scripts/lib/ClientRuntimeAudit.psm1` 的 `Invoke-ClientBridge`、`Enter-ClientAuditHome`、`Invoke-ClientAuditAutomation`、`Invoke-ClientAuditLua`、`Get-ClientAuditBatch`、`Stop-ClientAuditServer` |
| 原生业务回调 | `scripts/lib/ClientNativeAudit.psm1`：`New-ClientNativeAudit`、`Invoke-ClientNativeAuditRequest`、`Close-ClientNativeAudit` |

同一批请求放在同一 PowerShell 进程中，保留连接和登录会话。Game 与 Admin 凭据分离。

```powershell
Import-Module ./scripts/lib/ClientAudit.psm1
$session = New-ClientAuditSession -LaunchPath ./run/client-service/launch.state.json
try {
    Invoke-ClientAuditRequest -SessionId $session -Plane Game -Path /general/v1/server_time -Method GET -NoAuth
} finally {
    Close-ClientAuditSession -SessionId $session
}
```

## PC 玩家操作

客户端启动后用 `Enter-ClientAuditHome -BridgeExe $launch.bridgeExe -Origin $launch.gameUrl` 核对本机服务地址，等 `UIRoot/panel_root/panel_finish` 可交互后点一次「开始唤醒」，随后等 `game_state` 的场景为 `home` 且 `localService.synced=true`。返回的 `wakeClicked` 记录本次是否执行了点击，`clientToken` 可用于核对同一操作。到达大厅后按当前显示处理签到或活动弹窗。

保持网络监控和 Unity 错误采集开启。同一玩家流程用一组点击与状态断言覆盖。每次页面切换或写操作先等到预期界面或模型状态，再执行依赖步骤。批末读取本机游戏请求与新增 Unity 错误，必要时按时间窗口核对 `Player.log`。游标与客户端进程一起使用，换进程时重取基线。

用 `Invoke-ClientAuditAutomation` 提交 `ui_find`、`ui_click`、`ui_texts` 等结构化命令，直接读取桥的终态结果。响应不确定时按异常给出的 `clientToken` 查询原任务。若已找不到任务，先读回界面、模型和网络游标。

保存或领奖后，返回会重新读取结果的页面并纳入同一批次。停服前复查本进程的累计 Unity 错误，将晚于保存响应出现的异常和堆栈补到报告。

批量切换商店页签时，用对应请求完成和当前页的商品文本核对加载结果。已读取过的页签可能用缓存，读回选中页签和商品即可。重复名称的商品卡按当前容器内的商品名和价格定位，扣费后等实际到账页出现，关闭并读回商品或库存再操作下一笔。全局确认层也要检查，已出现确认层时直接处理当前弹窗。

基建用 `UI/page_container` 定位当前页。可通过 `FocusRoomInVault(slotId)` 聚焦后用设施名和原生槽位核对对象，一次完成同一设施的收取、数量变化和结算。报价或策略弹层需要等实际确认或关闭后再取网络结果。原生排班链路在同一连接中编排，每一步按预设数和驻员读回决定是否提交下一步。

进驻总览可在同一批执行队列轮换、切到非工作区、干员休整和编辑锁位。锁位要等二次确认后再读回。加工列表的克隆卡片用名称、可用数量和实际卡片实例定位。`UILongPressButton` 的短按走原生 `OnPointerDown`、`OnPointerUp`，选中后读加工台的配方与份数。训练缺料时可从材料详情的「获取方式」直接跳到加工站并带入对应配方。训练结算用训练位和技能等级交叉确认，保留结算前后的错误游标。

建造模式用槽位模型的 `slotId` 识别建造图对象，调用 `BRoomSlot.OnRoomClick` 后确认选中的槽位和打开的面板。施工和完工各自读取等级、施工状态和容量。核对降级和清理时，保留确认页所列的扣费、返还和容量，提交后对照库存及槽位。装扮保存后返回房间读氛围，预设保存后从列表和同步状态确认名字与方案是否入档。

好友往来可按[接入说明](../client-service-2026-11-16.md#常用参数)在同一隔离目录预置两名好友。领取线索从会客室右上角打开「接收线索」，在虚拟列表中按阵营和发件人定位。回访批同时读当前场景、访问者到账和对方来访记录。

核对好友申请时，在准备阶段建立待处理申请和用于搜索的账号。按「昵称#编号」定位实际列表行，再找行内的活动按钮。昨日信用可在准备时先同步一次，随后跨日启动 PC，让服务自然生成待领奖励。好友资料的原生 DTO 核对使用 `-FactsOnly` 即可，具体字段可用已复用的本机会话读回。

干员页通过当前页面的返回或主页菜单导航。等新页面、目标干员和转场状态都确认后再操作；晋升后先退出揭晓动画。服装等分页从选中项的绑定读回确认预览已切换，再点击穿戴。快捷编队可一次选多名干员，确认后切换编队页签，读回原组以核对这次提交。

普通作战先从主页打开终端，检查活动画布上的引导及弹窗。按高亮控件完成当前引导后再进入关卡预览，确认按钮无遮挡后才用 `ui_click` 调用原生事件。开战和结算共用一个批次游标，按同一个 `BattleInOut` 战斗 ID 核对转场、帧号、`battleFinish` 和原生结果。已有战斗 ID 时先检查覆盖层，失败页继续按钮可用后点一次，再读回结算与返回终端。

曲谱引导可读 `AVGTutorialPanel` 当前等待和实际高亮的 `AVGFakeButton.target`，把连续步骤放在一批。关卡节点含同名克隆时，根据可见关卡编号定位到具体实例，再点实例内的按钮。剧情快速播放仍会停在对白选项，选择后等到账页出现，再开始下一项。

通关后先检查结算页上的代理指挥保存弹层，点「确认」后再退出结算。同一进程可使用刚保存的录像缓存，冷启动后沿代理指挥入口可观察服务端 `getBattleReplay`。各进程分别取日志和网络游标。

已进入剿灭分区时，从关卡跳转列表按可见名称选图。领取突破后关闭到账和作战进度弹层，再读预览页的阶段数。扫荡可连续核对常规与封顶收益，每次比对确认页的预计合成玉、卡和理智。准备夹具时分别检查无助战最高纪录和旧录像标记。手动作战结算先确认作战简报，再退出结算并取一次返回界面的错误游标。

保全派驻可在同一批核对周期任务、清理奖励和全权委托，每笔写入后对照库存和周期累计。用编队记忆缩短开局准备。确认增调前先读当前候选的选中状态，提交后读剩余轮次再操作。跨多层的界面可载入由实测存档派生的隔离夹具，记录预置层数及实际触发的请求。

重启锚点用 `AVGTutorialPanel` 读对白等待、区域点击和 `AVGFakeButton.target` 指向的按钮。初招可在快捷编队中按当前卡片的干员实例一次选满，确认后读回行动队伍。采集基站可先用原生卡牌检查可部署格。终止行动后对照建设倒计时、客户端结束状态和实际结算请求。

准备消耗品保险库夹具时，同时确认内容包的可保管标志和当前服务的物品详情池。存入、取出和重开保险库可放在同一批，依次读回仓库与保险库数量。

随机凭证夹具由新 `WorkDir` 的种子和 `VoucherPath` 提供。显式选同一内容包并使用独立配置文件，记录抽取池和详情展示数据。逐项用券后先读库存和奖励，再进入下一张券。

```powershell
$baseline = Get-ClientAuditBatch -BridgeExe $launch.bridgeExe -Origin $launch.gameUrl
# 执行本批玩家操作并读回客户端状态。
$result = Get-ClientAuditBatch -BridgeExe $launch.bridgeExe -Origin $launch.gameUrl -Cursor $baseline.cursor
```

每个域列实际触发的路由、界面或模型结果和错误。游标有丢弃、结果可能截断或错误采集未开启时，注明日志证据的范围。入口只读到已有模型、预期拒绝和已验证写入分别记录。用统一批次结果代替截图，确有视觉问题时再采图。

## 续跑与共享环境

- 请求可能已扣费、发奖或生效时，先读回对应状态，不整批重发。原生调用沿用已有 CaseId 读回结果，避免重发；结束时还原 callback。原生观察器用客户端的网络配置解码 DTO，只需要原生回调与解码结果时用 `-FactsOnly`。
- 原生回调在可操作的主页／同步就绪状态使用；优先结构化状态，视觉问题才截图。
- 仅操作本轮确认归属的进程与端口；共享环境有占用时改用隔离端口。运行前核对路径、配置和所属状态，结束后恢复本轮改过的连接。
- 中断续跑只记录必要的请求标识、当前状态及证据位置；凭据留在内存，输出前脱敏。

这些模块提供手工操作原语，不枚举或判定用例；保持可复用，任务结束后保留。
