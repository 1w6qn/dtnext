# /charBuild 路由检查与验证（2026-11-16）

状态：**已完成，24 / 24 条路由**。当前实现、客户端线协议、隔离状态和恢复路径已验证；不将未实测的官方规则视为已证实。

## 范围与依据

本轮检查 `/charBuild` 全部 24 条路由，并与 [`/char` 星标接口](char-2026-11-16.md)联合验证。旧 [charbuild.md](charbuild.md) 保留历史审计记录；当前结论以本报告、源码和本轮证据为准。

依据为本地 PC `2.7.91` 的 `D:/develop/DoctorateTs/reference/Arknights_timer/game_data/reference/pc_x64/dump.cs`、官方内容包 `7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`、隔离请求和真实客户端原生模型。参考服务端只作线索。验证仅使用本地 UID `1` 的独立副本，没有操作官方账号或支付。

## 逐路由结果

| 路由 | 本轮结果 |
| --- | --- |
| `/charBuild/setDefaultSkill` | 修复当前异格职业的默认技能读写；原生 `GetDefaultSkillIndex` 读回一致。 |
| `/charBuild/upgradeSkill` | 逐级材料、精英化前置及目标等级校验；原生德克萨斯技能等级提升至 7。 |
| `/charBuild/changeCharSkin` | 修复本体与职业归属、内置皮肤映射和当前 patch 写入；原生 `GetSkinId` 确认医疗默认皮生效。 |
| `/charBuild/changeCharTemplate` | 保留既有职业数据，缺失职业按真实表初始化；训练中／待领取时防止目标职业漂移，同职业调用幂等。 |
| `/charBuild/changeSkinSpState` | 原生 bool 字段及状态更新可用；仅查皮肤存在的宽松门槛保留，未补猜测性官方条件。 |
| `/charBuild/boostPotential` | 普通信物仅升一级；职业通用信物读包扣 4 件；私人满潜信件绑定对应干员。 |
| `/charBuild/setCharVoiceLan` | 先完整验证枚举、实例和该角色可用语种，再更新；非法混合请求不部分写入。 |
| `/charBuild/batchSetCharVoiceLan` | 全局语种合法时只修改实际提供该语种的干员／音频 NPC，不支持者保留原值。 |
| `/charBuild/lockChar` | 无状态兼容空操作，原生网络栈请求成功；不宣称启用了旧锁定业务。 |
| `/charBuild/sellChar` | 无状态兼容空操作，原生响应解码成功；不删除现有干员和编队／建筑引用。 |
| `/charBuild/upgradeChar` | 满级、非经验卡、余额和规则乘加溢出校验保留；另修网络解析层重复数量溢出及混合负数被静默跳过的问题。 |
| `/charBuild/evolveChar` | 保持逐阶、满级、材料及金币门控；原生 E0 满级→E1 成功，E0→E2 跳阶拒绝。 |
| `/charBuild/evolveCharUseItem` | 接受原生数字 `instId`，按对应 consumable 实例校验、扣券并升 E2。 |
| `/charBuild/upgradeCharLevelMaxUseItem` | 接受原生 `charInsId/itemInsId`；满级不再消耗，精准扣除选中实例。 |
| `/charBuild/upgradeSpecializedSkillUseItem` | 原生字段贯通，券直升专三；写当前职业技能，目标技能在训时不扣券。 |
| `/charBuild/setEquipment` | 本体／职业／已解锁门控保持，原生装备模组成功。 |
| `/charBuild/unlockEquipment` | 任务、成长、拥有形态与材料门控；原生解锁成功，重复解锁无增量。 |
| `/charBuild/upgradeEquipment` | 修复带小数信赖被误读为 0；原生升级至二级，逐项材料和金币扣除符合表定义。 |
| `/charBuild/getSpCharMissionReward` | 合法异格任务发奖并标记领取；已领取及未知任务拒绝。当前包外的未知条件类型仍有证据缺口。 |
| `/charBuild/addonStory/unlock` | 原生密录解锁和幂等通过；当前实现已保留首次时间，旧审计“重复覆盖 fts”的结论已过时。 |
| `/charBuild/upgradeSpecialization` | 修复当前职业技能读取、重复训练再次扣费，以及覆盖待领取训练；原生训练室进入 TRAINING。 |
| `/charBuild/completeUpgradeSpecialization` | 原生完成导入的已完成训练；非法／未完成请求只在 fork 上推进，拒绝不留下未记录的训练变更。 |
| `/charBuild/addonStage/battleStart` | 严格绑定请求干员及其手册关卡；普通、未知及不匹配关卡不再开战或扣理智。 |
| `/charBuild/addonStage/battleFinish` | 只消费悖论关卡凭证；原生网络栈接受本地合成加密战报，首通奖励仅发一次。 |

## 主要修复与复现

### 潜能与培养券

修复前，阿米娅 `potentialRank=0`、仅 1 个普通信物时，请求 `targetRank=5` 会直接满潜；`voucher_full_lava2` 也能给其他干员使用。现在普通／职业信物只能升一级，职业信物数量由 `CommonPotentialLvlUpCount` 读取，私人信件由 `FullPotentialCharacters` 绑定干员。

三种券原先只查询并扣除 `inventory`，但真实持有记录在 `consumable[itemId][instId]`，网络层还丢弃实例。满级券与专精券原生字段为 `charInsId/itemInsId`；精二券是 `charInstId/instId`，实例为整数。已更新 `contracts/endpoints.json`、原生类型覆盖及生成文件，保留旧字段别名，实例支持数字或字符串。

新请求与新 WAL 使用精确 consumable 实例并检查有效期。旧 WAL 缺少 `instId` 时继续走旧 inventory 语义，避免重放时误扣后来发放的实例。专精券按物品用途直升专三，不是只加一级。

### 职业与内置皮肤

真实种子阿米娅顶层 `skills=[]`，实际技能、默认技能和皮肤位于 `tmpl[currentTmpl]`。旧设置接口只操作顶层，合法请求没有效果。现在默认技能、皮肤和专精均使用生效职业，保留已有模板布局及其他职业进度。缺失模板依据 `PatchChars` 初始化，不复制其他职业的技能和专精。

医疗默认皮真实 ID 是 `char_1037_amiya3#2`，`CharId` 仍为基础阿米娅，`TmplId` 才是医疗职业。验证中发现首次修复使用的 `record_list` 无法读取 `BuildinPatchMap/BuildinEvolveMap` 的 `list_dict` 值；已改从 SkinTable 根记录读取，并重新验证。没有修改通用数据 API。

### 训练、模组与悖论入口

- 训练开始前校验现有计划，避免重复扣材料／重置进度或覆盖待领取状态。完成请求在状态副本推进时间，成功后才提交；导入档绝对完成时间兜底也改为读取当前职业。
- 实际能天使信赖为 `25707.541666668614`；旧 `as_i64` 将其当作 0。现在按有限 `f64` 与门槛比较。二级升级实扣 `mod_unlock_token×4`、`mod_update_token_1×60`、`30145×3` 和金币 `100000`，原生模组等级读回为 2。
- 旧悖论入口忽略 `charId`，可通过它进入普通 `main_01-07` 并扣理智，或以阿米娅 ID 开 12F 悖论。新增规则入口只接受正确干员／手册关卡组合，结算也校验凭证属于悖论关卡。

### WAL 重放后的落盘登记

独立恢复实验复现：实际 HTTP 产生的 WAL 重放后内存状态正确，但仅查询再正常停服，重放玩家未进入分片 `dirty` 集合；快照没有保存这些分区，旧 WAL 被回收后再次恢复丢失修改。

修复 `ShardStore::materialize`：重放／迁移后仍有持久化脏分区，或需要首次全量保存时，将 UID 加入分片持久化脏集合。清除客户端 delta 不再导致重放结果漏存。该缺陷由本轮三券重放实验发现，影响的是共用恢复边界。

## 已完成验证

- 两域 **112 项边界检查**，检查的 13 个分区在拒绝请求后不变；另有 **12 项操作后幂等／训练拒绝检查**，状态不变。
- 两域 **30 个原生网络栈流程，覆盖 25 条路由**：`LuaSender.SendRequest`、服务端 `BestHTTP` 抓取、对应响应类型解码及关键原生 getter 读回。旧 lock 接口缺少可确认的现行响应类，使用具体的 delta-only 响应类检查结构，未伪称其旧业务已恢复。
- 正常停服部署后，13 个检查分区与停服前一致。最终版本冷启动后，12 个非 status 分区完全一致，status 仅随客户端登录更新 `lastOnlineTs`；三券余额、职业、潜能、专精、模组及任务保持，原生模型再读回成功。
- **11 项内容包规则探针**：缺失模板、阶段默认皮、训练换职业保护、混合非法输入及受限语音。ITA 实际更新 7 个提供者，310 个不支持的干员和 5 个不提供 ITA 的 NPC 保留 JP；不把该 NPC 负例冒充正例。
- WAL 专项：从 `base_seq=0` 初始 redb 加 13 条实际 HTTP WAL 重建独立副本，11 分区对拍一致；只读后正常停服，离线 `base_seq=13`，再次冷启动不丢培养结果／不重复扣券。另以真实 WalWriter 构造 6 条缺实例的旧 74／75／76 记录，确认只扣旧 inventory，不回退误扣 consumable，重启后不重复消费。正常快照恢复与实际 WAL 重放分开记录，见 `wal-verification.json`。

## 证据与限制

证据目录：`run/client-service/charBuild-char-2026-11-16/`。关键文件包括 `before-potential-jump.json`、`before-full-potential-wrong-char.json`、`before-native-voucher.json`、`before-voucher-inventory.json`、`before-invalid-voice.json`、`before-invalid-star.json`、`before-template-valid-default-skin.json`、`before-addon-normal-stage.json`、`before-addon-character-mismatch.json`、`skin-map-diagnosis.json`、`module-upgrade-float-favor-before-fix.json`、`module-after-float-fix.json`、`boundaries.json`、`post-native-boundaries.json`、`native-successes.json`、`profile-rule-verification.json`、`wal-verification.json` 和最终 `verification.json`。

验证数据由本地存档副本补足材料／设置前置，不代表官方账户资产。悖论成功结算使用合成本地加密战报，经真实客户端网络栈发送；未宣称实际操作战斗画面通关。未进行强制崩溃、断电、磁盘故障实验。`changeSkinSpState` 的额外拥有权／特效门槛、未来未知异格任务条件、旧锁定／出售业务仍没有充分官方证据。

最终服务 SHA256：`edb8aa0d908952b26f6b57820a5edf09948b6558ad8d8c1e2bd9be68aa37def7`。原生流程按修复阶段执行：主要流程构建为 `302d895859cb…`，浮点信赖修复后的模组流程为 `d3de4ee91d8e…`，最终构建补齐物化脏集合登记并完成冷启动原生读回；证据分别记录，不混称同一构建。桥 DLL 未修改。

原始服务在副本验证期间保持离线，恢复前检查的状态文件哈希全部一致；恢复后、客户端登录前的 13 分区与原快照完全一致。最终原始客户端停在主页，`localService.synced=true`、Overlay 隐藏；登录后 12 个非 status 分区不变，status 仅更新 `lastOnlineTs`，资产未变化。独立 18543／18544 服务已正常停止。

生产构建、契约生成检查、类型映射生成器 `scripts/type-map.ps1 -Reference D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp -Check` 和 `git diff --check` 通过。类型映射经生成器规范化，规范化前后 JSON 语义相同。按仓库约定不新增永久自动化测试、不运行 `cargo test`；临时探针与验证脚本在结束时清理，证据保留。未提交代码。
