# 09 · GitHub 客户端工具调研（OCR / Frida / IL2CPP）

> 调研日期：2026-11-18。方法：`gh search repos/code`、仓库 README 与源码、本机已保存的 OpenBachelorC 快照，以及 `reference/arknights-2.7.71-csharp` 的反编译类型。
> 本轮结论用于客户端桥，不改变服务端协议。**不引入 OCR、Frida、ADB 截图、APK 改包或 mitmproxy 依赖。**

## 一、结论先行

1. **生态分成四类**：图像识别/ADB 自动化（MAA、AAH、ArkLights）、Frida/IL2CPP 运行时菜单（ASA-ARKNIGHTS、OpenBachelorC）、协议中间人（Arknights-Cheater）、通用逆向基础设施（frida-il2cpp-bridge、Il2CppInspector）。服务端和客户端桥只需要吸收第一类的**功能清单**与第二类的**原生入口选择**。
2. **本桥已经覆盖大部分高频能力**：战斗、MAA 作业、公招计算、肉鸽/卫戍看板、随机序列、数据采集、网络抓包、UI 结构化操作都已存在。缺口集中在 `MAA/ArkLights` 的“日常自动化”和 `ASA/OpenBachelorC` 的“数值/自动技能”菜单。
3. **OCR 功能可以用原生状态替代**：公招界面本来就暴露标签、时长、稀有度规则和 `ParseNormalGachaRequest`，不需要识别像素。本桥的 `ui_*` 也已按 Transform/组件读取文本，不依赖截图。
4. **Frida 菜单可以用 IL2CPP 原生属性替代**：`Entity.attributes` 提供 `GetRawValue/OverwriteRawData`，`Character.TriggerAutoSkill()` 自带可触发判定。无需 `Interceptor.attach` 或外部注入器。
5. **本轮落地的能力**：战斗训练扩展（自动技能、干员无敌、攻击力倍率、攻速倍率）、`recruit_auto`（默认 dry-run 的自动公招）、`story_skip`（原生剧情快速播放）、`mission_claim`（日常/周常/主线奖励自动确认）、`mail_action`（邮件全部领取/删除）、`checkin_claim`（签到），以及只读的 `player_state`/`alert_state`（账户总览）、`blackstream_map`（黑流树海构造识别）和 `run_state`（局内状态记录）；F8 面板按玩家视角重排为首页速办 + 分类导航。基建换班、信用商店、好友访问、肉鸽/生息演算的执行链路仍缺可靠状态入口，未在本轮硬做。

## 二、仓库与可吸收内容

| 仓库 | 实现方法 | 主要功能 | 本轮采用 |
| --- | --- | --- | --- |
| [MaaAssistantArknights](https://github.com/MaaAssistantArknights/MaaAssistantArknights) | 图像识别 + 点击 | 理智作战、基建换班、自动公招、访问好友、信用购物、日常奖励、肉鸽、生息演算、抄作业 | 功能清单与任务边界；公开招募的“识别→选标签→开始”流程 |
| [ArknightsAutoHelper](https://github.com/ArknightsAutoHelper/ArknightsAutoHelper) | ADB + OCR | 重复刷图、自动选关、领取任务奖励、公招识别、基建（开发中） | 公招与日常任务的流程参照 |
| [AegirTech/ArkLights](https://github.com/AegirTech/ArkLights) | 识图/点击 Lua | 日常、基建轮换、公招、信用商店、线索、肉鸽、生息演算、促融共竞、培养 | 日常功能范围；未移植其像素点位 |
| [490hz/ASA-ARKNIGHTS](https://github.com/490hz/ASA-ARKNIGHTS) | Frida 菜单 | God Mode、攻击倍率、无限 SP/费用/部署/射程、自动技能、秒杀、随处部署、无再部署、跳过剧情、即时胜利、无限卡、皮肤/UID | 战斗数值菜单的功能映射 |
| OpenBachelorC（本机快照） | Frida + il2cpp bridge | 17 项战斗训练命令，含 `auto_skill`；另有三倍速、暂停部署、视野 | `auto_skill` 与数值训练；已有选项不重复实现 |
| [OpenBachelorInsight](https://github.com/pfyy/OpenBachelorInsight) | Frida 采集 + 离线模型 | Hook 战斗事件，导出 JSONL/CSV，训练胜率模型 | 采集分层思路；本桥已有 `battle-truth`/网络采集 |
| [WERT760873A/Arknights-Cheater](https://github.com/WERT760873A/Arknights-Cheater) | mitmproxy 改响应 | 满级/满潜/满信赖、自定义干员、防沉迷 | 不采用：属服务端/协议篡改，且与本地私服目标冲突 |
| [frida-il2cpp-bridge](https://github.com/vfsfitvnm/frida-il2cpp-bridge) | Frida 模块 | dump、trace、替换方法、运行时结构访问 | 仅作能力对照；不引入 Frida，本桥已有 C API + 命名管道 |
| [Il2CppInspector](https://github.com/bfloat16/Il2CppInspector) 的 Arknights 插件 | 离线元数据 | 2.7.91 客户端类型/方法导出 | 已由 `tools/il2cpp-metadata` 覆盖 |
| [ArkBattle](https://github.com/wfrfred/ArkBattle)、[Stronghold-RL](https://github.com/Stardust-minus/Stronghold-RL) | 确定性战斗模拟/RL | 战斗重算、训练环境 | 已有专题调研，见 `02-arkbattle.md`、`stronghold-rl-act3-training-2026-11-15.md` |

## 三、功能对照

| 功能 | 主要来源 | 本轮之前 | 本轮处理 |
| --- | --- | --- | --- |
| 作战/抄作业 | MAA、AAH、ArkLights | `maa` 已有 | 不重复 |
| 战斗数值训练 | ASA、OpenBachelorC | 费用/部署/冷却/SP/弹药/射程/对空/群体/清场已有 | 新增自动技能、无敌、攻击力倍率、攻速倍率 |
| 公开招募计算 | MAA、AAH | `recruit_calculate` 已有 | 不重复 |
| 公开招募执行 | MAA、AAH、ArkLights | 仅显示建议 | 新增 `recruit_auto`，默认 dry-run |
| 领取邮件/任务 | MAA、AAH、ArkLights | 未实现 | 新增 `mail_action`（须邮件界面打开）与 `mission_claim`（原生自动确认请求） |
| 每日签到 | MAA、AAH | 未实现 | 新增 `checkin_claim`（须签到界面打开；调用私有入口，版本敏感） |
| 账户/仓库摘要 | 本项目（PlayerData） | 未实现 | 新增 `player_state` 与 F8「账户总览」；只读 |
| 信用商店/访问好友 | MAA、ArkLights | 未实现 | 未做：需要跨界面导航与商店/好友状态模型 |
| 基建换班 | MAA、ArkLights、AAH | 未实现 | 未做：房间/技能/排班组合复杂，且缺少客户端状态证据 |
| 肉鸽/生息演算 | MAA、ArkLights | 未实现（现有卫戍协议辅助） | 未做：属于大型状态机，不能以 UI 文本猜测；本轮先做黑流树海当前层构造识别与标记 |
| 黑流树海地图 | 本项目 + 官方构造模板快照 | 未实现 | 新增 `blackstream_map` 与 F8「黑流树海」只读页 |
| 局内状态记录 | 本项目（`rlv2.current`） | 未实现 | 新增 `run_state` 与 F8「局内记录」，战斗内可查看 |
| 跳过剧情 | ASA | 未实现 | 新增 `story_skip`：把运行中的原生 `AVGController` 切到 `QUICK_PLAY`，可恢复调用前模式 |
| 即时胜利/无限卡 | ASA | 未实现 | 未做：会改变战斗结算/牌堆流程，缺少可回滚边界 |
| 数据采集与分析 | Insight、MAA | `battle-truth`、网络抓包已有 | 不重复 |

## 四、实现依据

### 4.1 战斗训练

反编译客户端 2.7.71：

- `Torappu.AttributeType` 定义 `MAX_HP`、`ATK`、`BASE_ATTACK_TIME` 等属性。
- `Torappu.Battle.Attributes` 暴露 `GetRawValue(AttributeType)` 与 `OverwriteRawData(AttributeType, FP, bool)`；`Entity.attributes` 是公开属性。
- `Torappu.Battle.Entity` 提供 `hp`、`maxHp`、`SetHpDirectly(FP)`。
- `Torappu.Battle.Character` 提供 `TriggerAutoSkill()`；内部先检查 `BasicSkill.IsAutoSkillTriggerable`，不会绕过技能自身条件。

因此训练实现走“原生属性账本”，不安装全类 getter 替换，也不 hook 伤害公式。关闭、换场景或重载时按记录还原；只有当前值仍等于本插件写入值才还原，保留其他来源的后续修改。

### 4.2 自动公招

反编译客户端 2.7.71：

- `Torappu.UI.Recruit.RecruitBuildConfigState` 暴露 `EventOnTagClick(int)`、`EventOnConfirmClick()`、`EventOnRefreshClick()`。
- `RecruitBuildConfigStateBean` 暴露 `TryToggleTag(int)`、`ModifyTime(long)`、`CheckResourceToBuild()`、`ParseNormalGachaRequest()`、`HasSpecialTag()`、`isConfirmed`。
- `BuildConfigTimeViewModel.buildTimeMillsec` 与 `BuildConfigTagViewModel` 的 `tagId/isSelected/index` 提供当前选择。

`recruit_auto` 只调用这些公开入口：先按目标时长重新计算、选择满足最低星级且不含特殊标签的组合、通过 `ModifyTime` 设置时长、逐个切换标签并回读校验、检查资源、预览 `ParseNormalGachaRequest`，最后才调用 `EventOnConfirmClick`。默认 `dryRun=true`，不会消耗资源。

### 4.3 剧情快速播放

`Torappu.AVG.AVGController` 的 `autoPlayMode` 是公开属性，`AVGStoryCache.AVGAutoMode` 提供
`DEFAULT`、`BUTTON_AUTO`、`QUICK_PLAY`。`story_skip` 只在 `isRunning` 为真时把模式切到
`QUICK_PLAY`，并记录调用前模式；关闭时恢复该模式。它不模拟点击“跳过”按钮，也不跳过
选项分支；分支选择仍按原生流程进行。

### 4.4 任务与邮件

- `Torappu.UI.Mission.MissionState.SendAutoConfirmMissionsRequest(MissionType)` 是公开静态入口；
  `DailyMissionConfirmAllTask.ApplyAllReward()` 与 `MainMissionConfirmAllTask.ApplyAllReward()`
  最终都调用它。`mission_claim` 直接按 `daily/weekly/main` 调用该请求，不依赖任务界面是否打开。
- `Torappu.UI.Home.HomeMailState` 暴露 `EventOnReceiveAllClick()` 与 `EventOnRemoveAllClick()`；
  `mail_action` 在活动中的 `HomeMailState` 上调用对应方法。邮件界面未打开时明确失败，
  不做跨界面导航。

两者都只提交客户端原生请求，奖励结算/邮件删除仍以服务端响应和客户端刷新为准。

### 4.5 账户与签到

`Torappu.PlayerData : Singleton<PlayerData>` 的 `instance.data` 公开暴露 `PlayerDataModel`；
`player_state` 只读 `status / inventory / troop / recruit / building / skin / dungeon / checkIn`，
供首页仪表盘和「账户总览」使用，不发送请求。

签到入口 `HomeCheckInState._SendCheckInRequest()` 是私有方法；`checkin_claim` 只在签到界面
已打开时通过 `privateAccess` 调用它，不反射构造请求体。这是本轮唯一依赖私有方法的入口，
因此单独标注版本敏感和实机验收要求。

### 4.6 黑流树海与局内记录

- `PlayerDataModel.rlv2.current` 是 `PlayerRoguelikeV2.CurrentData`，公开暴露 `game`、
  `player`、`map.zones`、`inventory`、`troop`、`module`；`run_state` 只读这些字段。
- `PlayerRoguelikeNode` 提供 `pos{x,y}`、`type`、`sts`、`visibility`、`stage`、`next[]`。
  `type` 是位标志（普通/精英/首领战斗、商店、休整、事件、许愿、终点、起点等），
  “识别”因此是读结构字段而非识别像素。
- 黑流树海（`rogue_6`）的 53 个官方构造模板来自 `DoctorateTs` 的内容包快照
  （`BLACKSTREAM_CONSTRUCTIONS`），离线转换为 `lua/runtime/automation/blackstream_data.lua` 的节点/边签名索引；
  `blackstream_map` 用“排序占用格 + 排序无向边”精确匹配，未命中时按同节点集做边集合
  Jaccard 近似（阈值 0.75）。
- `run_state` 与 F8 采样只读客户端快照，不发送请求、不推进状态；历史保存在桥进程内存，
  不与 `battle-truth` 的单场记录会话混写。

## 五、边界与未验证

1. 本轮没有启动真实客户端或进入真实战斗。反编译证据来自 2.7.71；桥的既有真机证据来自 2.7.91 README 与专题文档。新增路径需要在实际客户端上做一次 dry-run、普通战斗和各子功能开关/还原验收。
2. `recruit_auto` 不处理高级资深/资深等特殊标签；遇到时在结果里返回 `offeredSpecialTagIds`，由用户手动决定。也不自动刷新标签、不自动使用加急许可、不轮询多个槽位。
3. 战斗无敌通过提高 `MAX_HP` 原始值实现，不是伤害免疫；极端固定伤害/百分比机制仍需实机确认。攻击/攻速倍率按基础原始值缩放，可能与技能期临时改写的原始值叠加。
4. `story_skip`、`mission_claim`、`mail_action` 也只在 2.7.71 反编译层核对过公开入口；本轮没有启动客户端。`mission_claim` 与服务端 `/mission/autoConfirmMissions`、`mail_action` 与服务端 `/mail/receiveAllMail`、`/mail/removeAllReceivedMail` 的联调仍需实测。
5. 没有引入 OCR、Frida、ADB、APK 改包、mitmproxy 或外部注入器。图像识别类仓库只作为功能清单和流程参照。
6. 基建、信用商店、好友访问、肉鸽/生息演算未实现，原因不是“做不到”，而是缺少可回滚的原生状态入口；后续应先补状态读取和失败回滚，再接入执行。

## 六、源码位置

- 战斗训练账本：`tools/il2cpp-bridge/lua/builtin/battle/lua/trainer_combat.lua`
- 训练调度：`tools/il2cpp-bridge/lua/builtin/battle/lua/battle_training.lua`
- 公招读取：`tools/il2cpp-bridge/lua/runtime/recruit/source.lua`
- 公招执行与日常/账户/局内命令：`tools/il2cpp-bridge/lua/runtime/automation/main.lua`
- 黑流树海构造模板：`tools/il2cpp-bridge/lua/runtime/automation/blackstream_data.lua`
- F8 面板与局内采样：`tools/il2cpp-bridge/lua/ui/overlay.lua`
- 配置校验：`tools/il2cpp-bridge/src/plugin/config.rs`
- MCP 工具：`tools/il2cpp-bridge/src/mcp/catalog.rs`

相关专题：[战斗训练扩展](../../tools/il2cpp-bridge/docs/battle-training-expansion-2026-11-18.md)、[自动公招](../../tools/il2cpp-bridge/docs/recruit-auto-2026-11-18.md)、[日常原生命令](../../tools/il2cpp-bridge/docs/daily-native-actions-2026-11-18.md)、[账户总览](../../tools/il2cpp-bridge/docs/player-overview-2026-11-18.md)、[黑流树海地图](../../tools/il2cpp-bridge/docs/blackstream-map-2026-11-18.md)、[局内状态记录](../../tools/il2cpp-bridge/docs/run-state-2026-11-18.md)、[F8 面板 UX](../../tools/il2cpp-bridge/docs/overlay-ux-2026-11-18.md)。
