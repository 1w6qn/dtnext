# /businessCard 路由检查与验证（2026-11-16）

状态：**已完成，2 / 2 条路由**。

| 路由 | 完成内容 |
| --- | --- |
| `POST /businessCard/editNameCard` | 原生位标志、拥有权、组件／模板边界、原子拒绝、幂等、客户端模型及重启恢复 |
| `POST /businessCard/getOtherPlayerNameCard` | UID／id 别名、未知目标拒绝、冷存档恢复、模板投影、原生完整响应解码及只读对照 |

## 修复及复现

### 编辑

原生 PC `dump.cs` 的 `EditNameCardFlag` 为 `[Flags]`（128112 附近），包含 1／2／4／8；请求内容还包含 `skinTmpl:int`（128493 附近）。旧实现只匹配 flag 等于 1／2／4，实测组合 flag=3、模板 flag=8 均无效果。

另实测 `nc_undertides_1` 的 `skin.state[id].unlock=false`，仍可通过 flag=2 装备。复现后立即恢复原皮肤。

规则现于 `crates/dtnext-rules/src/account/business_card.rs` 实现：

| 位 | 字段与规则 |
| --- | --- |
| 1 | `component` → `componentOrder`；只接受可移除模块，不允许重复，数量不超过内容包 `Consts.RemovableModuleMaxCount` |
| 2 | `skinId` → `skin.selected`；存在于 SkinData 且玩家已解锁 |
| 4 | `misc` 的原生 `showDetail/showBirthday`；接受 bool／0／1，保留未指定字段，等价值不重复写入 |
| 8 | `skinTmpl` → `skin.tmpl[skinId]`；`0 <= skinTmpl < SkinTmplCnt`；未带位 2 时不切换当前皮肤 |

全部所选字段先在克隆值中校验，通过后才写入；后续字段失败不会保留前面半份修改。未选中的 null／越界字段不参与处理。未知 mask 和选中字段形状不符保留兼容空操作。实际改变时触发一次既有名片编辑任务事件，幂等请求不推进任务。

组件与模板边界来自当前内容包和原生类型，而非旧 TS 简化实现：固定模块由皮肤配置加载，不应混入可移除组件顺序；当前 `RemovableModuleMaxCount=7`，当前已拥有皮肤的 `SkinTmplCnt=1`，合法模板值为 0。未解锁的多模板皮肤没有因验证而放开。

### 查询

旧实现对未驻留账号使用种子资料，仅替换 UID。因此会丢失冷存档／WAL 中的名片修改；对随机未知 UID 实测也返回 HTTP 200、种子名片。

现在仅这条详情路由使用 `SocialProfile.require_existing=true`：未知目标返回 HTTP 400；已存在但未驻留的目标走正常状态库／WAL 恢复。不会记登录／同步操作或新的业务 WAL；可物化到分片缓存，不把“业务只读”误写成“绝不访问缓存或磁盘”。其他社交列表／搜索的种子回退没有在本轮全局重写，仍是其自身后续审计范围。

名片投影还修复：

- 顶层 `skin.tmpl` 与 `nameCardStyle.skin.tmpl` 使用同一映射，支持原生缩略名片和完整名片两类读取；透传 `secretarySkinSp`。
- 原生 `SharedCharData.favorPoint` 为 int，旧投影直接传出基建累计的小数。使用游戏真实 `PlayerDataRequestHandler.SERIALIZE_SETTINGS` 解码时，实测在 `assistCharList[2].favorPoint=25707.541666668614` 抛解析异常。现在仅在响应投影向下取整并限制到非负 int 范围，保留存档中的累计精度。

实现涉及 `crates/dtnext-net/src/server.rs`、`crates/dtnext-shard/src/lib.rs` 和 `crates/dtnext-rules/src/account/social_profile.rs`。

## 验证

- 编辑 16 项边界／空操作，查询 6 项目标、鉴权与只读检查通过；共享最终检查共 40 项全通过。
- 真实 PC 客户端通过原生网络链发送位 1／2／4／8、组合 7／15、幂等与查询请求，服务端抓包确认 `BestHTTP`，原生 `playerNameCardStyle` 逐步读回相同结果。
- 组合请求携带锁定皮肤或缺少后续字段时，前面的有效组件也不写入；重复组件、未知 ID、模板负数／越界、组件超量均不改变名片。
- 独立模板修改不切换当前皮肤；顶层与完整名片的模板映射一致；原生 bool 与兼容 0／1 都能正确应用。
- 最终修复构建的真实客户端查询响应，使用游戏配置的序列化器解码为 `GetOtherPlayerNameCardResponse`，UID、皮肤、模板、显示开关和助战好感度全部成功读回。初次使用默认 JsonConvert、没有游戏日期转换器的失败探针只属探针错误，未当作产品缺陷；随后使用正确转换器定位并修复了上述小数好感度问题。
- 保留 `nc_rhodes_light` 等修改后，正常退出游戏、Ctrl+C 优雅停止服务。重启后驻留玩家列表为 0、客户端尚未登录，查询 UID 1 读到的是已保存的 `nc_rhodes_light`，不是种子 `nc_sandbox_1`；名片完整内容与停服前一致。7 个对照分区也完整恢复，重新登录后的原生模型一致。
- 最后恢复原组件顺序、`nc_sandbox_1` 和原显示开关；背包、任务及四域客户端验证期间的轮换预设不变。模板验证留下 `nc_sandbox_1`、`nc_rhodes_light` 的显式模板 0，与原默认值相同；misc 使用等效 bool 表示。

首次基线与首次客户端接入后的 `pre-deploy` 之间，另观察到预设 1 背景变为 `bg_laterano_1` 及显式默认开关补齐。该变化发生在本轮修复部署前；后续 `client-before`、停服前、恢复后均一致。本轮没有回滚这份非本域预设更新，也不将其归因于本域接口。

## 构建与证据

最终实测服务 SHA256：`9c440426c4d71caa2df5700c50c53487303d42d7e540f895bccaa90305575a56`；桥 DLL SHA256：`bca297803429fc41a4fd01d01fb77564da9c2ab3526ff6eb64306a73ae0387d4`。

证据目录：`run/client-service/four-domains-2026-11-16/`。

- `name-card-locked-before-fix.json`、`name-card-combined-before-fix.json`、`name-card-template-before-fix.json`、`name-card-unknown-before-fix.json`：旧行为复现。
- `name-card-favor-before-fix.json`、`name-card-favor-isolated-probe.json`：使用正确游戏转换器的失败及隔离定位。
- `boundaries.json`：最终构建 40 项检查。
- `client-successes.json`：共 19 项原生客户端成功流程，包含本域编辑和最终查询；前 18 项在好感度投影修复前通过，最后查询在最终部署构建上重新抓包、解码通过。
- `name-card-client-final.json`、`name-card-native-decoded.json`：最终完整原生响应解码。
- `cold-resident-before.json`、`cold-name-card.json`、`persistence-result.json`、`native-recovered.json`：冷启动读取及恢复。
- `restoration.json`、`restored-state.json`、`restoration-diff.json`、`final-runtime.json`：恢复与最终运行状态。

`cargo build --locked -p dtnext-bin --target-dir target/client-service-build`、`cargo run --locked -p contract-gen -- --check` 通过，改动文件的 `git diff --check` 无空白错误。未新增永久测试、未运行 `cargo test`、未提交 Git；临时诊断脚本清理，保留请求证据。原始种子存档 SHA256 仍为 `99ac3bda8a0b0dbc3678690607a013d93731b5f7b55e3cba627ac366b69fbb0c`。

完成标记仅针对上述两条本机路由和已验证场景，不扩展为所有社交列表、整个客户端或官方服务行为的完整验收。
