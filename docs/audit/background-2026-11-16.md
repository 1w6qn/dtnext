# /background 路由检查与验证（2026-11-16）

状态：**已完成，1 / 1 条路由**。完成标准为契约与实现检查、缺陷复现与修复、接口边界、真实客户端请求与 delta 读回、服务器重启恢复，以及原状态恢复。

| 路由 | 请求 | 响应 | 状态 |
| --- | --- | --- | --- |
| `POST /background/setBackground` | 已鉴权；必填字符串 `bgID`，兼容 `bgId` | `playerDataDelta` | 已完成 |

## 检查依据

- `contracts/endpoints.json`：该域只有上述路由，`auth=true`，没有注册 GET / PUT。
- `crates/dtnext-contract/src/generated.rs`：请求解析与响应编码由契约生成。
- `crates/dtnext-net/src/server.rs`：鉴权、解析请求后发送 `ShardRequest::SetBackground`。
- `crates/dtnext-rules/src/account/home.rs`：内容包白名单与玩家解锁校验，唯一业务写入是 `background.selected`。
- `crates/dtnext-shard/src/lib.rs`：实时与 WAL 操作码 `81` 的重放共用同一规则。
- PC 原生 `PlayerHomeUnlockStatus.unlockTime` 对应 JSON `unlock`；`HomeBackgroundItemModel.isUnlocked` 根据玩家背景记录生成。实机绑定模型提供已解锁／未解锁对照。

旧 TS 实现只检查背景是否存在于内容表，不能作为玩家拥有权正确性的依据。

## 已修复：可选择尚未解锁的背景

修复前，UID `1` 的 `bg_sanrio_1` 只有 `conditions`、没有 `unlock`，请求仍返回 200 并把 `background.selected` 改为该背景。另用原生模型明确显示 `isUnlocked=false` 的 `bg_recalrune_1` 复现相同结果。两次诊断均随即恢复原值。

修复在现有内容表白名单之后增加玩家拥有权检查：`background.bgs[bg_id].unlock` 必须是正整数；缺失、非整数及非正值拒绝。仅有条件记录不代表已解锁，不自动发放背景，不修改拥有记录或条件。实时与 WAL 重放共用此校验。

旧审计中的“写 `building.background`”也已纠正为 `background.selected`。

## 接口边界结果

以下均在修复后的实际服务器执行；通过本机登录取得凭据仅在请求内存中使用，未保存认证值。

| 输入 | 实际结果 |
| --- | --- |
| 缺少背景 ID、null、数组、非法 JSON、数字 ID | 400 |
| 空 ID、未知背景 | 400 |
| `bg_sanrio_1`：仅有解锁条件 | 400 |
| `bg_recalrune_1`：无解锁记录，原生模型未解锁 | 400 |
| 已解锁的当前背景，使用 `bgID` | 200，空 delta |
| 已解锁的当前背景，使用兼容别名 `bgId` | 200，空 delta |
| 缺鉴权、错误 secret、错误 UID、缺 UID | 401 |
| GET / PUT 同路径 | 404 |

整组边界请求后，完整 `background` 分区与之前一致。未直接改写存档构造零／负数／错误类型的拥有记录；这些分支属于规则代码检查范围，未冒充实机输入覆盖。

## 真实客户端验证

使用游戏自己的 `LuaSender.SendRequest` 发送该路由，保留游戏既有回调和数据同步链，不直接修改客户端玩家模型。服务端抓包确认 UA 为 `BestHTTP`，实际路径为 `/background/setBackground`。

1. **有效切换**：`bg_rogue_2 → bg_rhodes_night`，请求 `{"bgID":"bg_rhodes_night"}`，响应只修改 `background.selected`；客户端 `playerHomeBackground.selectedId` 与服务端一致。
2. **幂等重复**：再次提交 `bg_rhodes_night`，返回 `{"playerDataDelta":{"modified":{},"deleted":{}}}`。
3. **兼容别名切换**：提交 `{"bgId":"bg_rhodes_day"}`，客户端与服务端均读回 `bg_rhodes_day`。
4. **正常退出及恢复**：客户端主线程 `Application.Quit()` 正常退出；服务器 Ctrl+C 优雅退出，退出码 0；相同修复构建重新启动并完成原生登录。服务端与新客户端均读回 `bg_rhodes_day`。
5. **恢复原值**：再由客户端请求恢复 `bg_rogue_2`，服务端及原生模型均确认。最终完整 `background`、`charRotation`、`homeTheme`、`inventory`、`mission` 与本轮操作前一致；`status` 仅 `lastOnlineTs` 因重新登录更新。

新版 PC 客户端的“更换场景”原生界面实际发送 `/charRotation/updatePreset`。本轮也用原生界面完成一次切换并恢复预设，但**没有将该界面请求当成 `/background` 的路由证据**；上述三种直接路由请求才是本域的客户端链路验证。

## 构建与收尾

- 构建：`cargo build --locked -p dtnext-bin --target-dir target/client-service-build` 通过；定向 `git diff --check` 通过。
- 实际服务器 SHA256：`d9db4e397682db3fc6914a1ed7cda638982dbfe3c3c9061ff28a0ba55e0a7293`。
- 桥 DLL SHA256：`bca297803429fc41a4fd01d01fb77564da9c2ab3526ff6eb64306a73ae0387d4`，本轮未修改桥 DLL。
- 仅使用本机隔离 UID `1`，原始种子不改；没有真实支付或官方账号操作。
- 客户端最终留在大厅，本地服务已同步，浮窗隐藏；最终插件无 runtime error，原生日志采样错误数及丢弃数均为 0。
- 未新增永久测试，未运行 `cargo test`；临时验证及停服 helper 在完成读回后删除。未提交 Git。

本轮覆盖正常停服后的存储恢复，没有单独构造纯 WAL 崩溃恢复。`charRotation` 等其他域的输入边界不在本域完成标记范围内。

## 证据索引

目录：`run/client-service/background-2026-11-16/`。

| 证据 | 内容 |
| --- | --- |
| `12-locked-background-before-fix.json` | 条件记录背景在旧实现被接受 |
| `14-native-background-unlocks.json` | 原生背景列表及解锁状态 |
| `15-native-locked-background-before-fix.json` | 原生未解锁背景的旧实现复现 |
| `17-normal-switch-captures.json` | 新版原生界面实际走 charRotation，单独记录 |
| `23-fixed-route-boundaries.json` | 修复后接口边界和完整背景分区前后读回 |
| `25-before-native-route.json`、`26-after-native-route.json` | 真客户端直接路由操作前后快照 |
| `26-native-route-captures.json`、`26-native-selected-night.json` | 有效切换请求、delta 和原生模型 |
| `27-native-route-effect-observation.json` | 只有 background 分区改变，拥有记录不变 |
| `27-native-idempotent-capture.json` | 重复请求返回空 delta |
| `28-native-alias-capture.json`、`28-native-alias-readback.json` | bgId 别名真实客户端请求与读回 |
| `29-persistence-server-stop.json`、`29-persistence-runtime.json` | 优雅停服及相同构建重启 |
| `30-native-recovered-background.json`、`30-server-recovered-background.json` | 重登后的客户端与服务端恢复结果 |
| `31-original-restoration-capture.json`、`31-native-original-restored.json` | 原背景恢复请求与原生读回 |
| `31-final-server-state.json`、`32-final-restoration-observation.json` | 最终状态和恢复差异 |
| `31-final-client-state.json`、`31-final-native-logs.json` | 大厅、同步状态及原生日志 |
