# 按需审计与客户端联调

仅在用户要求审计、联调，或当前问题必须运行才能确定时使用。默认检查方式和自动提交约定见 [AGENTS.md](../../AGENTS.md)，本页不增加固定验收清单。

## 最短执行流程

1. 定位目标契约、实现和最近报告，复用已有事实；只展开仍不确定的部分。
2. 集中处理同批相关修改。需要确认编译时只检查或构建受影响部分一次；契约变更才生成相关产物。
3. 确需运行时，选择能回答当前问题的最少请求或一次操作。实机、bench、WAL 重放各自按需使用，取得结论即停止，不默认串联、逐路由或全域回归。
4. 清理本轮临时代码，保留共用工具。按任务需要更新结论，提交本轮改动并简要回报。

恢复问题才针对对应恢复机制取证；普通玩家写操作不自动触发重放、检查点和多次重启。已有可用产物及证据直接复用。

## 需要操作时复用工具

| 工作 | 共用模块与入口 |
| --- | --- |
| 本地 HTTP、游戏／管理认证 | `scripts/lib/ClientAudit.psm1`：`New-ClientAuditSession`、`Invoke-ClientAuditRequest`、`Close-ClientAuditSession` |
| 桥、登录、原生 UI、Lua、批次网络与错误、所属服务停服 | `scripts/lib/ClientRuntimeAudit.psm1` 的 `Invoke-ClientBridge`、`Enter-ClientAuditHome`、`Invoke-ClientAuditAutomation`、`Invoke-ClientAuditLua`、`Get-ClientAuditBatch`、`Stop-ClientAuditServer` |
| 原生业务回调 | `scripts/lib/ClientNativeAudit.psm1`：`New-ClientNativeAudit`、`Invoke-ClientNativeAuditRequest`、`Close-ClientNativeAudit` |

同一批请求放在同一 PowerShell 进程中，保留连接和登录会话；Game 与 Admin 凭据分离。结果按契约解释，不以 HTTP 200 代替业务结果。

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

这些模块提供手工操作原语，不枚举或判定用例；保持可复用，任务结束后保留。旧完整流程与性能实验见[归档](../archive/common-docs-2026-11-17/audit/workflow.md)。
