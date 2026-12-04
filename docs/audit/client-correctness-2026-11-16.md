# 逐模块客户端正确性核对与修复（2026-11-16）

## 结论与范围

本轮按六个模块核对常用流程：基建、任务、干员养成与编队、仓库、信用商店、普通战斗。已修复下文列出的业务和客户端导航缺陷，并以真实 Windows 客户端复测；生产编译通过。正常退出客户端、优雅停止服务器，再用相同构建启动后，资源、强化、任务、商店和编队结果均恢复。

这是一轮六模块常用流程抽样验证，不代表全部玩法、全部端点或完整客户端稳定性验收。收尾期间另发生一次 Unity 原生弹窗渲染崩溃；冷启动后同一流程成功，连续五次重开弹窗也未复现，根因尚未确认，见“遗留观察”。本报告取代先前“30 项断言、尚未修复”的旧轮报告，不再用断言总数表示覆盖率。

## 环境与方法

- 日期：2026-11-16，Asia/Shanghai；最终验证进程启动于 13:08:25。
- 客户端：真实 PC 客户端 `2.7.91`；游戏目录 `D:/Game/Hypergryph Launcher/games/Arknights`。
- 游戏服务：`http://127.0.0.1:8443`；只读管理接口：`http://127.0.0.1:8444`。
- 仅使用 `run/client-service/state` 的本机隔离 UID `1` 存档。业务写入由原生 UI、已绑定原生回调和客户端网络栈触发；管理分区接口用于读回，不直接改写玩家业务数据。
- 交叉核对原生界面预览、绑定模型、BestHTTP 抓包、服务端分区及重启后的恢复结果。没有用截图或“HTTP 200”单独代替业务正确性证据。
- 正常退出使用主线程 `Application.Quit()`；服务器使用 Ctrl+C 优雅停止，未强杀进程。
- 未进行真实支付、官方账号登录或官方 SDK 协议确认。

最终固定构建：

| 对象 | 路径 / SHA256 |
| --- | --- |
| 服务器 | `target/client-service-build/debug/dtnext.exe` |
| 服务器 SHA256 | `38f19757ed7261e8f9b53d8b789d47e822cef576754c5bb5d0b5b4c17f10b4eb` |
| 桥 DLL | `target/debug/il2cpp_bridge.dll` |
| 桥 DLL SHA256 | `bca297803429fc41a4fd01d01fb77564da9c2ab3526ff6eb64306a73ae0387d4` |
| 最终服务器 / 客户端 PID | `46512` / `5316`，仅用于本轮记录，后续以 `run/client-service/launch.state.json` 为准 |
| 原始种子 SHA256 | `99ac3bda8a0b0dbc3678690607a013d93731b5f7b55e3cba627ac366b69fbb0c`，未改变 |

工作树存在其他未提交修改；以下结论只对应记录的固定构建及已执行流程，不自动适用于全部工作树内容。未提交 Git。

## 模块一：基建

### 已修复

1. **满贸易队列触发同步风暴。** 满队列不再安排立即到期事件；只把严格未来的时间纳入下一事件。制造站未变化的有效倒计时也参与候选，避免漏调度。位置：`crates/dtnext-shard/src/building.rs`。
2. **制造收获清掉部分生产进度。** 同配方仍有剩余计划时只清已收产物，不清 `processPoint`。位置：`crates/dtnext-rules/src/base/manufacture.rs`。
3. **贸易进度语义错误及离线积压免费补单。** 原生 `TradingGainOrderSnapshot.GetRemainTime()` 使用 `processPoint / speed`，这里是剩余工作量；制造站则是累计进度。贸易生产改为递减剩余量，到零生成订单；满仓停止推进并消费时间基线，丢弃填满之后的多余离线产能。兼容修复旧档非法超大进度，保留已有库存；待生产订单与成品沿用正确 ID，下一单另分配不冲突 ID。位置：`crates/dtnext-rules/src/base/trading.rs`。
4. **无人机工作量和贸易加速错误。** 每架按原生界面的 180 点基础工作量推进，不再乘干员效率。贸易加速只推进目标待生产订单，最多扣完成当前单所需架数；成品留库存，不提前扣赤金或发龙门币。实时处理和 WAL 重放移除“加速即交付”的错误副手报告；交付、批量交付、删单及加速后刷新贸易时间线。位置：上述两个规则文件、`crates/dtnext-shard/src/lib.rs`。

### 真实复测

| 流程 | 观测结果 |
| --- | --- |
| 空闲同步 | 15.019 秒内 `/building/sync` 为 0 次；此前旧实现约 8.31 次/秒 |
| 连续交付 | 库存 10 → 9 → 8 → 7，没有腾位后立即免费补单 |
| 制造无人机 | 单架贡献精确为 180 点基础工作量；旧实现为 320.4 |
| 制造收获 | 进度 767.58 → 806.74，与 22 秒 × 1.78 一致；产物 1 → 0，剩余计划仍 96，赤金 1841 → 1842 |
| 贸易单架加速 | 无人机 225 → 224，库存仍 9；赤金、龙门币不变；剩余工作量减少自然流逝量加 180 |
| 批量交付 | 27 单交付，赤金 -79、龙门币 +39500，三个贸易站库存归零 |

证据前缀：`82-*`、`89-manufacture-fixed-*`、`90-harvest-*`、`91-idle-current-build.json`、`92-base-final-native-logs.json`、`115-batch-*`。

## 模块二：任务

真实执行日常单项领取、日常档位奖励和周常一键领取，交叉检查任务状态、点数、奖励 delta、资源分区及原生奖励弹窗。

- 日常档位：龙门币 +1000、`3301` +2。
- 周常一键领取：龙门币 +2000、`3401` +50，原生奖励弹窗显示一致。
- 重复点击已领取项目时客户端没有再发 HTTP，只证明客户端重复领取保护；本轮没有真实重放服务器重复领奖请求。
- 普通战斗的击杀任务计数修复及复测见模块六。重启后领取状态和任务进度保留。

证据前缀：`102-*`、`103-*`、`117-daily-tier-*`、`122-weekly-batch-*`、`125-mission-reward-popup.json`。

## 模块三：干员养成与编队

### 强化扣费修复

旧实现仅跨级才收取整级费用，未跨级新增经验可以免费获得。`crates/dtnext-rules/src/account/char_growth.rs` 现按本次新增经验在各等级的单价分段累计，最后统一取整，不重复收取已有经验的费用。补齐经验卡数量聚合溢出检查；空输入、非经验卡、非正数量和已满级请求不消耗材料或推进强化任务。

棘刺实例 `167`（`char_293_thorns`）真实复测：

| 操作 | 原生预览 | 服务端实际变化 |
| --- | --- | --- |
| 1 份基础作战记录 | 200 经验、186 龙门币 | 材料 -1、龙门币 -186；60 级 314 → 514 经验 |
| 43 份基础作战记录 | 8600 经验、8010 龙门币 | 材料 -43、龙门币 -8010；60 级 514 → 61 级 385 经验 |

强化等级和经验已在服务器重启后保留。

### 编队核对

通过原生界面将编队 `0` 从 `1` 改为 `模块核对`，核对 `/quest/changeSquadName` 和服务端状态。收尾通过原生界面恢复为 `1`；服务器重启后仍为 `1`，成员、技能及装备槽保持一致。没有把“可改名”扩大为编队全部编辑能力已覆盖。

证据前缀：`147-fixed-one-record-*`、`148-cross-level-*`、`151-squad-*`、`208-squad-before-restore.json`、`211-fresh-squad-restored.json`、`214-*`。

## 模块四：仓库

读取 30 个原生卡片模型，对其中属于 `inventory` 分区的 16 种材料逐项核对 itemId、绑定数量和服务端数量。浏览没有改变库存。资源分区混用的早期探针结果未作为缺陷。

本轮覆盖读取、数量显示和浏览无写入，不覆盖全部道具的消耗、合成或兑换。

证据：`162-inventory-before-browse.json`、`162-inventory-native-cards.json` 及相邻浏览后快照。

## 模块五：信用商店

通过原生商品界面和确认弹窗触发 `/shop/buySocialGood`：

- 信用 138 → 113，扣除 25。
- 基础作战记录 `2001` 1985 → 1994，增加 9。
- 龙门币不变，商品购买状态与响应一致。

最终重新登录和服务器重启后，信用、库存和商店状态均保留。未覆盖刷新、所有折扣商品、商品耗尽或真实支付。

证据前缀：`175-credit-buy-*`。

## 模块六：普通战斗

### 客户端自动导航修复

`tools/il2cpp-bridge/lua/builtin/maa/lua/maa_navigation.lua` 修复两处原生模型兼容：

- `CharacterDB` 为实例 `SimpleKVTable`，数据在受保护字典中；增加 private access，读取 `CharacterDB.instance.data`，不再按不存在的静态 `data.characters` 读取。
- 常驻激活的 `StageBuyApView` GameObject 不等于理智恢复弹窗已打开；增加 private access，以 `m_isOpen` 判定，无法判断时仍保守阻止。

上述修复已编入新 DLL，并在新游戏进程中完成自动选关、编队核对、开战、结算，未只依靠临时 Lua 重载验收。

### 击杀计数修复

真实解密战报同时包含：

```json
{"killCnt":41,"battleData":{"stats":{"killedEnemiesCnt":41,"checkKilledCnt":1}}}
```

旧 `report_fields` 把 `checkKilledCnt` 校验标志当作数量，导致任务只增加 1。`crates/dtnext-rules/src/combat/battle.rs` 现优先读取 `killCnt`，兼容回退 `battleData.stats.killedEnemiesCnt`，不再以校验标志计数。

第二场普通 `1-7` 真实复测：

| 项目 | 结果 |
| --- | --- |
| 日常击杀进度 | 1 → 42 |
| 周常击杀进度 | 1 → 42 |
| 理智 | 847 → 841 |
| 龙门币 / 玩家经验 | 各 +72 |
| 掉落 | `30012` +1、`2001` +1 |
| 请求次数 | `battleStart`、`battleFinish` 各 1 次 |
| 编队 | 成员与技能未改变 |

未对第一场少计的 40 做历史补偿；修复影响后续结算。战斗临时启用 `battle-training.devourEnemies` 持续清场，开战和结算仍由正常客户端发出。本轮证明所列导航及结算结果，不代表原版战斗平衡、随机分布或全部玩法正确。

证据前缀：`196-battle-*`、`197-native-battle-report.json`（access 已脱敏）、`203-*`、`204-counter-*`、`205-native-report-counts.json`。

## 活动入口兼容修复

`crates/dtnext-rules/src/sync_refresh.rs` 按内容包中的精确 APRIL_FOOL 类型和时间窗，校正存档已有活动的 `isOpen`。过期 `act5fun` 不再被当成开放活动加载缺失资源；修复后的新进程日志未再出现对应入口资源错误。本轮没有将其推广为所有活动都可用。

## 重启恢复与最终状态

服务端曾在修复后进行恢复核对；收尾又执行了一次完整流程：客户端 `Application.Quit()` 正常退出 → 服务 Ctrl+C 退出码 0 → 相同服务器、桥 DLL 启动 → 原生登录和同步 → 服务端分区与客户端模型读回。

最终业务状态：

| 字段 | 值 |
| --- | --- |
| 龙门币 / 理智 / 玩家经验 | 6066954 / 841 / 15008 |
| 信用 | 113 |
| `inventory.2001` / `30012` / `3003` | 1996 / 83 / 1763 |
| `inventory.3301` / `3401` | 817 / 76 |
| 棘刺 `167` 等级 / 当前经验 | 61 / 385 |
| 编队 `0` 名称 | `1`，成员槽保持一致 |
| 日常 / 周常击杀任务进度 | 42 / 42 |

最终 `inventory`、`mission`、`shop` 与重启前一致；`status` 唯一差异是本次登录正常更新的 `lastOnlineTs`。客户端原生状态模型的龙门币、理智、玩家经验和信用与服务端一致。没有要求时间驱动的基建进度、信赖或整个 `troop` 分区逐字不变。

收尾已恢复：

- `battle-training.enabled=false`。
- MAA 作业已清空，`busy=false`、`loaded=false`；自动编队配置恢复 `maaAutoSquad=true`、`maaSquadIndex=4`，次数仍为 1。
- `network-monitor.captureBodies=false`、`bodyLimitKb=16`。
- 客户端停留大厅、本地服务已同步，插件浮窗隐藏。
- 最终插件快照没有 runtime error；本次新进程原生日志采样没有警告/错误，日志丢弃计数为 0。此结论仅限该新进程采样，不能覆盖先前崩溃。

关键收尾证据：`210-recovered-after-client-crash.json`、`212-final-before-clean-restart.json`、`213-client-normal-exit.json`、`213-server-graceful-stop.json`、`214-final-recovered.json`、`214-recovery-observation.json`、`214-native-status.json`、`214-final-client-state.json`、`214-final-plugins.json`、`214-final-native-logs.json`。

## 遗留观察：原生弹窗渲染崩溃

恢复编队名称时，客户端曾在打开改名弹窗的背景模糊路径崩溃：

```text
RenderNodeQueue Page Allocator out of memory. Maximum allowed memory: 256.0 MB
Torappu.GraphicUtil:ShotBlurredCamera
Torappu.UI.PopupFloatState:_GrabCameraBlurBackground
```

服务未退出，失败时编队名没有改变。保留日志 `208-native-client-crash.log`；使用相同二进制重启后，原生改名成功，再连续五次打开和关闭同一弹窗均成功（`212-popup-fresh-process-recheck.json`）。不能据此声称崩溃已经修复。

静态检查发现一条需后续隔离验证的调度风险：`tools/il2cpp-bridge/src/windows/lua.rs` 的 Canvas `SendWillRenderCanvases` 回调执行自动化队列，而队列可以调用原生 `Button.onClick` 打开需要相机模糊的弹窗。它可能形成渲染阶段重入；当前证据尚不足以排除长期资源累积或原生图形问题。未据此盲改 hook，也未宣称已定位内存泄漏。现有 `UnitySynchronizationContext.ExecuteTasks` hook 可作为后续对照执行点。

## 编译、清理与证据边界

- 本轮相关生产包 `cargo check --locked` 通过，服务器和桥 DLL 已实际构建并启动；定向 `git diff --check` 通过。未运行 `cargo test`，未新增永久测试。
- 已清理测试目录、测试专用脚本、测试专用 Rust 模块及无效断言产物；保留生产安全边界校验和有效的运行时断言。Android 生产模块所需的两处 `cfg(any(test, target_os = "android"))` 不作为测试残留删除。
- 收尾删除临时自动化/停止 helper、旧贸易累计进度假设产生的验证输出、错误探针和临时 Lua 上传分块记录。原始业务抓包、玩家快照、备份及崩溃日志保留；未新增断言汇总。
- `dungeon` 分区超过管理读回 256 KiB 限制时，改用实际战斗响应中的相关节点，没有放宽生产上限。
- 自动化定位失败、加载过渡期、C# 字典读取方式和参数类型错误均不作为产品缺陷。抓包环会覆盖历史，复查优先使用已保存证据。
- 本轮没有验收公招/寻访概率、社交及 TCP 业务、随机序列预测、真实支付、全部活动、全部道具或所有战斗模式。

主要证据目录：`run/client-service/correctness-fix-2026-11-16/`。较早的旧版复现材料位于 `run/client-service/correctness-2026-11-16/`。认证值不写入报告，原始种子及备份保留。