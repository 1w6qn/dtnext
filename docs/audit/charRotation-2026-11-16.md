# /charRotation 路由检查与验证（2026-11-16）

状态：**已完成，4 / 4 条路由**。覆盖契约检查、缺陷复现与修复、真实客户端创建／编辑／应用／删除、边界拒绝、正常停服后的磁盘恢复及原配置恢复。

| 路由 | 结果 |
| --- | --- |
| `POST /charRotation/createPreset` | 已完成：内容包默认配置、容量上限、创建不切换 current、请求体校验 |
| `POST /charRotation/updatePreset` | 已完成：flag 隔离、当前／非当前编辑、外观拥有权、动态开关、slots、名称和幂等 |
| `POST /charRotation/setCurrent` | 已完成：完整外观预验证、应用同步、未知 ID 空操作、幂等及重启恢复 |
| `POST /charRotation/deletePreset` | 已完成：禁止删除当前预设、非当前删除、未知／重复删除空操作 |

## 环境与证据口径

- 真实 PC 客户端 `2.7.91`，本机服务 `127.0.0.1:8443`，只读管理端口 `8444`；仅隔离 UID `1`。
- 契约：`contracts/endpoints.json`；原生字段、位标志和数据模型来自本地 PC `dump.cs`、Cpp2IL 类型定义及实机绑定模型。
- 使用游戏原生 `LuaSender.SendRequest` 发送成功流程请求，服务端抓包确认路径及 `BestHTTP` UA；以原生 `PlayerData` 模型、响应 delta 和服务端分区交叉读回，没有直接修改客户端玩家模型。
- 拒绝类输入使用本机 HTTP 诊断请求，避免把非法响应送入游戏弹窗流程；凭据只在请求内存中使用，证据不保存认证值。
- 不使用旧审计的“OK”或旧 TS 的简化实现单独作为正确性依据。未新增永久测试，未运行 `cargo test`，未提交 Git。

最终服务器 SHA256：`b31d1c95f53c9d05f981f66627c50b4d5f483eeece2bbfd9ecb8d34324a3e1d7`。

桥 DLL SHA256：`bca297803429fc41a4fd01d01fb77564da9c2ab3526ff6eb64306a73ae0387d4`，本轮没有修改桥 DLL。

## 原生契约与上限

`updatePreset.flag` 为位标志，可组合：

| 位 | 允许修改的字段组 |
| --- | --- |
| 1 | 预设名称 `name` |
| 2 | 背景 `background` |
| 4 | 主题 `homeTheme` |
| 8 | 助理 `profile` / `profileInst` / `profileSp` |
| 16 | 轮换皮肤列表 `slots` |

原生 `GameDataConstsDB.data` 实际读回预设上限 **4**、皮肤列表上限 **20**。生产规则从当前内容包 `gamedata_const` 读取上限与默认配置，不把本轮数值硬编码。

`profileInst` 接受原生请求的字符串编号，并保留旧数字兼容；原生存储预设本身没有该字段，不能依赖此服务端扩展推导干员。皮肤归属改查 `skin_table.CharId`。

`profileSp`、`slots[].skinSp` 为特别动态立绘开关，支持 bool，兼容 0/1 并规范为 bool。原生 `updatePreset` 响应继承 `ExaminResponse`，现显式返回 `result`；名称长度按 C# 的 UTF-16 单位计，上限 14。

## 修复及旧实现复现

| 问题 | 修复前实测 | 修复 |
| --- | --- | --- |
| 忽略 flag | flag=1 夹带 background 仍修改背景，且影响全局 | flag 从 HTTP 透传至分片、规则和 WAL；只读取所选字段组 |
| 非当前编辑污染当前显示 | current=1，编辑临时预设 4 的背景仍改变全局背景 | 非当前预设只改预设；编辑 current 或 setCurrent 才应用全局外观 |
| 可绕过外观解锁 | `bg_sanrio_1`、`tm_sui_1` 未解锁仍被接受；未知皮肤也写入 status | 校验背景／主题内容表及正数解锁记录；干员、皮肤归属和拥有权验证后才写入 |
| 动态开关丢失 | 提交 profileSp=true 后仍为 false | 保存预设开关，并在应用时同步 `status.secretarySkinSp`；轮换项保存 skinSp |
| 可删除当前预设 | 删除临时 current=4 后 current 仍指向已不存在的 4 | 当前预设拒绝删除，未知预设删除仍为空操作 |
| 超量创建／编辑 | 可以存 5 个预设和 21 个轮换皮肤 | 使用内容包上限；预设 ID 加法检查溢出 |
| createPreset 未解析请求体 | 非法 JSON `{` 仍创建预设 | 调用生成的请求解析器，非法 JSON／非对象拒绝 |
| 名称超长仍写入 | 15 个汉字仍被接受 | 超 14 个 UTF-16 单位返回 HTTP 200、result=1、空 delta，整个请求不写入 |

校验先操作本地克隆，全部通过后再写入；组合 flag 中后续字段失败不会先改掉名称或其他字段。

规则位置：`crates/dtnext-rules/src/account/char_rotation.rs`。HTTP、分片和 WAL 接线位于 `crates/dtnext-net/src/server.rs`、`crates/dtnext-shard/src/lib.rs`。响应契约已更新并重新生成 `crates/dtnext-contract/src/generated.rs`。

WAL 新记录保存原始 flag；旧记录缺少 flag 时，按旧规则实际消费的非空字段推导位标志，不把旧版曾忽略的 profileSp 单独推断成一次新修改。

## 修复后验证

### 创建和删除

- 创建返回新 instId，使用内容包默认背景、主题、助理与名称，current 不变。
- 第 4 个预设可创建，第 5 个返回 400，数量不增加。
- 当前预设删除返回 400，current 和预设均保留。
- 删除非当前临时预设成功；再次删除返回 200、空 delta。
- setCurrent 指向未知或已删除 ID 返回 200、空 delta，原 current 保持有效。
- updatePreset 指向未知 ID 返回 400。

### 编辑和应用

真实客户端依次完成五类 flag 更新，非当前编辑期间 `background`、`homeTheme`、`status`、`inventory`、`mission` 均保持不变。flag=1 中夹带锁定背景和默认 null／0 字段时，仅名称更新。

预设 4 应用后的原生与服务端结果一致：

| 项目 | 结果 |
| --- | --- |
| current | `4` |
| 背景 | `bg_rhodes_night` |
| 主题 | `tm_rhodes_night` |
| 助理 | `char_1012_skadi2` |
| 皮肤 | `char_1012_skadi2@boc#4` |
| profileSp / 全局 secretarySkinSp | true / true |
| slots | 同一干员的两套不同皮肤；第二项 skinSp=true |

另由客户端保存 20 个已拥有干员的默认皮肤并读回 slotCount=20；21 个被拒绝。没有按 charId 去重误伤同一干员的不同皮肤。

商业皮肤切换至 `char_1012_skadi2@iteration#2` 时不传 profileInst，仍正确得到 `char_1012_skadi2`；没有生成带 `@iteration` 的非法干员 ID。兼容字段 `secretarySkinId`、`secretaryCharInstId`、`secretaryShowSpDynIllust` 也由客户端请求并成功读回。

14 个汉字名称成功；15 个汉字和 8 个 emoji（16 个 UTF-16 单位）返回 result=1，未写入。重复更新相同名称、重复应用当前预设均返回空 delta。

### 拒绝类边界

| 输入 | 结果 |
| --- | --- |
| 未解锁／未知背景、未解锁／未知主题 | 400，无业务变化 |
| 未知皮肤、不匹配或未知干员实例、无效 profileSp | 400，无业务变化 |
| slots 非数组、条目非对象、皮肤与干员不匹配、非法 skinSp、超过 20 项 | 400，无业务变化 |
| 组合更新含合法名称和锁定背景 | 400，名称及其他分区均不改变 |
| flag 为负数或含未知位；所选名称组缺 name | 400，无业务变化 |
| flag=0，夹带其他字段 | 200、result=0，空操作 |
| 四路由的 GET／PUT | 404 |
| 四路由缺鉴权、错误 secret、错误 UID | 401 |
| 四路由非法 JSON／数组体；需要 instId 的路由缺字段或给数字 ID | 400 |
| updatePreset 缺 flag、缺 data、data 非对象 | 400 |

拒绝类矩阵前后完整分区读回未见业务变更。没有直接修改存档构造损坏预设、溢出 ID 或纯 WAL 故障场景；这些保护属于静态检查范围。

## 重启恢复与收尾

1. 保存临时预设 4：14 字名称、夜间背景／主题、商业皮肤、profileSp=true、两个轮换皮肤，第二项 skinSp=true，并设为 current。
2. 客户端 `Application.Quit()` 正常退出，服务器 Ctrl+C 优雅停止，退出码 0。
3. 使用同一修复构建启动并完成原生登录。新客户端与服务器均读回上述 current、名称、皮肤、动态开关与轮换项；`charRotation`、`background`、`homeTheme`、`inventory`、`mission` 与重启前一致。
4. 由客户端切回原预设 `1`，删除临时预设 `4`，复核重复删除及选择已删除 ID 为空操作。

最终与本轮初始快照对比：原有 `charRotation`（预设 1、3）、背景、主题、库存和任务完整恢复。显示为 `bg_rogue_2`、`tm_rogue_4`、`char_1012_skadi2#2`，动态开关 false。

`status` 两项预期差异已单独记录：重新登录更新 `lastOnlineTs`；原档缺少的 `secretarySkinSp` 在本轮实际开关后保存为显式 false，与原生默认 false 等价。没有资源扣除或发放。

客户端留在大厅，浮窗隐藏，本地服务已同步；最终插件没有 runtime error，原生日志采样错误和丢弃均为 0。临时脚本完成后删除，业务快照、请求和恢复证据保留。

## 构建与范围

- `cargo build --locked -p dtnext-bin --target-dir target/client-service-build` 通过。
- `contract-gen --check` 通过，生成契约与源清单一致。
- 使用本机已有 MSVC 工具链的 rustfmt 对规则文件格式化并检查通过；定向 `git diff --check` 通过。
- 只针对本域及所需契约、实时／重放接线修改；保留其他未提交工作。没有增加永久测试或提交 Git。
- 重启验证覆盖正常停服后的存储恢复，未单独验证纯 WAL 崩溃恢复；旧无 flag 记录兼容分支做了代码核对，没有伪称已做独立灾难恢复实验。
- 未新增敏感词服务、外部审核或推测性的动态皮肤能力限制；名称边界验证覆盖本地已确认的长度契约。

## 证据索引

目录：`run/client-service/charRotation-2026-11-16/`。

| 前缀／文件 | 内容 |
| --- | --- |
| `01-baseline.json` | 本轮原始配置与资源快照 |
| `04-*` 至 `06-*` | 忽略 flag、锁定背景、丢失 profileSp 的旧实现复现 |
| `07-native-rotation-limits.json` | 原生上限 4／20 |
| `08-*` 至 `11-*` | 容量、删除当前、slots 超限及非法 JSON 的旧实现复现 |
| `13-*`、`14-*`、`17-*` | 锁定主题、未知秘书和名称超长的旧实现复现 |
| `20-*`、`21-*` | 修复后创建／删除／未知 ID 基础边界 |
| `22-boundary-observations.json` 及同前缀请求 | 编辑拒绝、原子性、长度与 flag=0 空操作 |
| `24-*`、`25-*` | 原生创建及各 flag 更新、非当前编辑无全局副作用 |
| `26-*` | 20 项列表、同干员多套皮肤和原生读回 |
| `27-*`、`28-*` | 应用、动态开关、无实例商业皮肤、兼容字段及名称 |
| `29-*` | 四路由方法、鉴权和解析边界 |
| `30-*`、`31-*`、`32-*` | 幂等、优雅停止、重启及客户端恢复读回 |
| `33-*`、`34-final-restoration-observation.json` | 原配置恢复、删除临时项、最终状态与差异 |

## 2026-12-11 补查：多套预设随机轮换

2026-12-02 [官方更新公告（PRTS 存档）](https://prts.wiki/w/星星不愿入睡/活动公告) 确认多套界面配置可随机展示。旧版 4 条审计不覆盖此功能。

- `POST /charRotation/setPresetRandom` 使用 `enabled: bool`、`instId: string`，返回 `playerDataDelta`。处理链：`dtnext-net/src/server/handlers/profile.rs` → `dtnext-shard/src/player/account.rs` → `dtnext-rules/src/account/char_rotation.rs::set_preset_random`。
- V080、HEAD `77ef780d` 产物、本机隔离 HTTP 验了 8 项：开启时不切换已保存的当前预设、同步读回开关、关闭时固定传入预设、再次同步读回、拒绝未知预设。不包含随机频率、候选分布或原生界面操作。