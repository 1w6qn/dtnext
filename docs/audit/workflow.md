# 按需审计与客户端联调

仅在用户要求审计、联调，或当前问题必须运行才能确定时使用。默认检查方式和自动提交约定见 [AGENTS.md](../../AGENTS.md)，本页不增加固定验收清单。

## 最短执行流程

1. 定位目标契约、实现和最近报告，复用已有事实；只展开仍不确定的部分。
2. 集中处理同批相关修改。需要确认编译时只检查或构建受影响部分一次；契约变更才生成相关产物。
3. 确需运行时，选择能回答当前问题的最少请求或一次操作。实机、bench、WAL 重放各自按需使用，取得结论即停止，不默认串联、逐路由或全域回归。
4. 清理本轮临时代码，保留共用工具。按任务需要更新结论，提交本轮改动并简要回报。

恢复问题才针对对应恢复机制取证；普通玩家写操作不自动触发重放、检查点和多次重启。已有可用产物及证据直接复用。

## PC 隔离回归：先落检查点，再人工操作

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
