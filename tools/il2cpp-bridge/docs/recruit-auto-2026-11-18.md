# 自动公招（recruit_auto）

日期：2026-11-18。对应客户端反编译快照 2.7.71；公招数据读取沿用
[公招辅助计算](recruit-helper-2026-11-15.md) 的实现。

## 入口

MCP 工具：`recruit_auto` 仅预览，不允许 `dryRun=false`。消耗许可需在本机操作；可通过 `task_propose` 创建 `recruit` 草案，在原生费用旁核对后确认。当前选签或时长不一致时不自动修改；回工具箱 → 日常 → 任务队列查看回执。下文涉及真实提交的说明仅适用于本地入口。
Lua automation 命令：`recruit_auto`
前置条件：普通公开招募的「开始招募」配置窗已打开（`RecruitBuildConfigState` 可见）。

参数：

| 参数 | 默认 | 范围 | 说明 |
| --- | --- | --- | --- |
| `dryRun` | `true` | bool | 只计算计划和预览，不修改界面、不提交 |
| `durationSeconds` | `32400`（9 小时） | 3600～32400 | 目标招募时长 |
| `minRarity` | `4` | 3～6 | 只在达到该最低星级的组合中选择；没有则不带标签开始 |

示例（只读预演）：

```json
{"name":"recruit_auto","arguments":{"dryRun":true,"durationSeconds":32400,"minRarity":4}}
```

示例（实际执行，会消耗招聘许可/龙门币）：

```json
{"name":"recruit_auto","arguments":{"dryRun":false,"durationSeconds":32400,"minRarity":4}}
```

## 流程

1. 读取当前公招上下文：`tagIds`、`selectedTagIds`、`durationSeconds`、`slotId` 和原生视图模型。
2. 用客户端 `GachaDB` 与角色表重新计算目标时长下的组合；选择 `minRarity` 达标且不含特殊标签的第一组。
3. `dryRun=true` 时返回计划：目标标签、候选干员样本、当前/目标时长、特殊标签提示。
4. `dryRun=false` 时：
   - `BuildConfigTimeViewModel` 经 `RecruitBuildConfigStateBean.ModifyTime(deltaMs)` 调整时长，并回读确认；
   - 先取消不在目标中的已选标签，再选中目标标签，每一步后重新读取上下文；
   - 校验已选集合与目标集合完全一致；不一致立即停止，不提交；
   - 调用 `CheckResourceToBuild()`，资源不足时停止；
   - 调用 `ParseNormalGachaRequest()` 生成请求预览（槽位、时长、标签、特殊标签）；
   - 最后调用 `RecruitBuildConfigState.EventOnConfirmClick()` 走原生开始流程。
5. 返回 `started=true`；`confirmed` 只在原生 `isConfirmed` 已置位时为真，否则需要再次读取
   `recruit_state` 或槽位状态核实网络结果。

## 约束

- **不自动选择特殊标签**（高级资深、资深等）。若标签池出现特殊标签，结果中的
  `offeredSpecialTagIds` 会列出，由用户手动决定；自动流程不会选中它们，也不会处理
  原生特殊标签确认弹窗。
- **不自动刷新标签、不自动使用加急许可、不轮转多个槽位**。每次调用只处理当前打开的一个槽位。
- 默认 `dryRun=true`；只有显式传 `false` 才会消耗资源。
- 资源检查、标签集合校验、时长回读任一失败都不会提交。
- 客户端开始入口内部有 `FastActionDetector` 快速点击保护；界面刚打开时可能忽略确认。
  此时 `confirmed` 为 false，应先等待片刻，再重新读取 `recruit_state` 或用 `dryRun=true` 检查，不要连续重复提交。
- 不点击 UI 坐标、不识别像素；全部通过原生视图模型和公开方法完成。

## 失败模式

| 情况 | 结果 |
| --- | --- |
| 公招配置窗未打开 | 明确返回“recruitment screen is closed or unreadable” |
| 当前池/角色表未就绪 | 返回 `recruitment pool is not ready` |
| 目标时长没有可用稀有度规则 | 计算器返回原因，流程停止 |
| 时长未被原生模型接受 | 返回当前实际秒数，不提交 |
| 标签切换入口缺失 | 返回 `no native recruitment tag toggle entry` |
| 标签选择数量或集合不符 | `nothing was submitted` |
| 资源不足 | 返回 `CheckResourceToBuild()` 的原始原因 |
| 开始入口缺失 | 返回 `no native recruitment start entry` |

## 证据与未验证

- 2.7.71 反编译确认：`RecruitBuildConfigState.EventOnTagClick/EventOnConfirmClick`、
  `RecruitBuildConfigStateBean.TryToggleTag/ModifyTime/CheckResourceToBuild/ParseNormalGachaRequest/isConfirmed`。
- 既有公招读取与计算已在 2.7.91 真机路径使用；`recruit_auto` 的写入、提交和特殊标签分支
  本轮未启动客户端验证。首次使用应先 `dryRun=true`，再在空闲招募位执行一次，最后用
  `recruit_state` 核实槽位。
- 客户端版本变化导致字段/方法改名时，插件会在对应步骤明确报错，不会降级为盲目点击。
