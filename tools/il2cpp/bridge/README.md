# il2cpp-bridge（进程内 IL2CPP 运行时桥）

卫戍协议辅助的入口、估算边界与验证说明见 [卫戍协议辅助](docs/stronghold-helper-2026-11-17.md)。

把 [il2cpp-metadata](../metadata/README.md) 离线算出来的「类型 / 字段偏移 /
方法 RVA」接到**真实游戏进程**里，做到动态读写游戏数据、调用托管方法。

实现方式刻意避开复刻 `Il2CppClass` 内存布局：`GameAssembly.dll` 自己导出了
241 个 `il2cpp_*` C API，注入本 crate 编译出的 DLL 后按名字 `GetProcAddress`
调用它们即可。Windows 使用命名管道，Android 使用本机回环连接。
[Web 控制台](../../../docs/gui-design.md)可在浏览器内读取诊断快照，显示平台、能力与插件摘要。

```text
                     离线（il2cpp-metadata）                 进程内（本 crate）
global-metadata.dat ──► 类型/方法/字段名、字段偏移 ◄──┐
GameAssembly.dll    ──► 注册表、方法 RVA            │
                                                  │
                    il2cpp-bridge.dll（注入游戏进程）──┴──► il2cpp_* C API
                             │
                             └── 命名管道 \\.\pipe\dtnext-il2cpp-bridge ──► il2cpp-bridge CLI
```

## 构建与运行

Android 客户端已有 ARM64 兼容层：共享 IL2CPP/xLua 运行时、原生触屏控件、私有目录配置、
原生 `.so` 插件和带令牌的回环 TCP。NDK 构建、Java/C 加载入口、ADB/MCP 接入及
与 Windows 的能力差异见 [Android 客户端接入](docs/android-client-bridge-2026-11-16.md)。
编译和宿主测试通过不代表 Android 真机已通过；设备验收状态由该说明单独记录。

支持本地 stdio MCP：`il2cpp-bridge.exe mcp`；`mcp --list-tools` 可离线查看工具目录。
通过结构化接口读取状态或预览；写操作只接受目录内的草案，由玩家在日常 → 任务队列核对。
如需改设置或快捷键，请使用本机工具箱。接入配置与调用边界见 [MCP 说明](docs/mcp-2026-11-15.md)。

网络监控已接入 HGSDK 使用的原生 Qt HTTP：配置开关、脱敏详情及 HAR/JSON 导出
复用现有入口，CLI/MCP 可按 hgsdk-qt 筛选。正文与进程覆盖边界见
[HGSDK 抓包说明](docs/hgsdk-capture-2026-11-15.md)。

```powershell
cargo xtask build bridge-cli          # 产出 target\debug\il2cpp_bridge.dll 和 il2cpp-bridge.exe
cargo check -p il2cpp-bridge          # 检查桥代码能否编译

# 方式一：独立宿主（不注入、不启动游戏，直接 il2cpp_init 后开管道）
cargo run -q -p il2cpp-bridge -- host --pipe \\.\pipe\dtnext-il2cpp-bridge

# 方式一·B：独立宿主 + 加载桥 DLL（验证注入载体路径：DllMain 自己 attach+serve）
cargo run -q -p il2cpp-bridge -- host --via-dll target\debug\il2cpp_bridge.dll --pipe \\.\pipe\dtnext-via-dll

# 方式二：DLL 注入游戏进程后（注入方式见下）：
cargo run -q -p il2cpp-bridge -- ping
cargo run -q -p il2cpp-bridge -- info
cargo run -q -p il2cpp-bridge -- find-class --namespace Torappu --name PlayerData
cargo run -q -p il2cpp-bridge -- fields --class 0x...
cargo run -q -p il2cpp-bridge -- read-field --class 0x... --field m_data --object 0x...
cargo run -q -p il2cpp-bridge -- write-field --class 0x... --field m_logToken --object 0x... --hex 00e4b2a1f67f0000
cargo run -q -p il2cpp-bridge -- object-new --class 0x...
cargo run -q -p il2cpp-bridge -- string-new dtnext          # 建托管字符串对象
cargo run -q -p il2cpp-bridge -- hook-method --class 0x... --method get_logToken --argc 0 --text hooked
cargo run -q -p il2cpp-bridge -- hook-method --class 0x... --method get_logToken --argc 0 --text fallback --call-original
cargo run -q -p il2cpp-bridge -- unhook-method --class 0x... --method get_logToken --argc 0
cargo run -q -p il2cpp-bridge -- invoke --class 0x... --method GetCharInstById --argc 1 --args-json '["char-1"]'
cargo run -q -p il2cpp-bridge -- plugins                # 列出插件
cargo run -q -p il2cpp-bridge -- events --limit 20 --plugin unity-log --kind error
```

DLL 加载入口只创建桥线程，随后用统一日志模块写入游戏目录下的
`dtnext-recordings/logs/bridge-<pid>.log`；Android 写应用私有目录。日志会记录 attach 结果（是否找到 `GameAssembly.dll`、
解析到多少个 API）。

## 独立宿主（无需注入的验证环境）

`host` 子命令在**自己进程里**初始化官方客户端的 IL2CPP 运行时：
`LoadLibraryW(GameAssembly.dll)` → `il2cpp_set_data_dir(<游戏目录>\Arknights_Data\il2cpp_data)`
→ `il2cpp_init("v4.0.30319")`。关键点是那句 `set_data_dir`：不设时 GameAssembly 会去
`<cwd>\Data\Metadata\global-metadata.dat` 找元数据，init 失败后调 `domain_get` 直接
`0xC0000005`。有了它，读写/建对象的整条链路可以在没有游戏登录、没有注入器的环境里验证。

2026-11-13 实测（客户端 2.7.91）：domain 就绪、`Assembly-CSharp` 打开、类数 38,907；
`Torappu.PlayerData` 的 30 个字段（`m_logToken@0x10`、`m_data@0x20`）与离线元数据一致；
`string_new("dtnext-runtime")` 后按 `Il2CppString` 读回 UTF-16 文本；`object_new` 出的实例
写 `m_logToken` 再读回，拿到同一个字符串对象；再 `invoke get_logToken()`（0 参数实例方法）
返回同一个对象并解码出 `"dtnext-invoke"`——读写与函数调用都在真实运行时上验证过了。

`hook_method` 也在这套宿主上验证过：把 `get_logToken` 的入口 12 字节换成
`mov rax, 桩地址; jmp rax` 后，`invoke` 立即返回桩里的 `"hooked-by-bridge"`；`unhook_method`
恢复原始字节后又回到字段值 `"original-value"`。

## 插件系统

桥核心只做 IL2CPP 读写，采集/观测类功能都放进插件，插件往一个**有界事件环**
（默认 512 条，`DTNEXT_PLUGIN_EVENTS` 可调，最少 1 条）里发事件。`plugins.eventCapacity` 返回实际容量。
`events` 省略 `since` 时返回最近一页。增量读取从 `since=0` 或上次的 `lastSeq` 开始，保持过滤条件不变，按序号从小到大分页。满页时 `lastSeq` 只推进到最后交付的事件，`emitted` 是全局累计发布数。`dropped` 统计环满后被覆盖的事件，不能通过分页找回。

- **Lua 插件**：`unity-log`、`enemy-hp`、`friend-login-time` 和叠加层脚本编进桥 DLL，
  在宿主选定 LuaEnv 后加载。共享运行时独立启动，叠加层关闭不影响其他插件。
- **Rust 驱动器**：实现 `BuiltinPlugin`，负责叠加层输入与日志投递。
- **动态插件**：把 `.dll` 放进插件目录（`DTNEXT_PLUGIN_DIR`，默认是游戏/exe 目录下的
  `plugins`），桥启动时 `LoadLibrary` 并调用约定的 C ABI。插件可以用任意语言写：

  ```c
  // 可选
  const char *il2cpp_plugin_name(void);
  // 必须；返回 0 成功。api 在整个插件生命周期内有效
  int il2cpp_plugin_init(const struct PluginApi *api);
  // 可选
  void il2cpp_plugin_shutdown(void);
  ```

  `PluginApi` 是版本化的 C 结构体（`version` + `log` / `emit` 两个函数指针），只在末尾
  追加字段，加载器会拒绝不认识的版本。插件加载失败只写日志，不影响桥本身。

### Lua 插件 `unity-log`

**首选做法：hook `UnityEngine.Application.CallLogCallback`。** Unity 内部每产生一条
日志都会调这个静态方法（`string logString, string stackTrace, LogType type,
bool invokedOnMainThread`），插件在它的入口装 12 字节跳转桩（见“trace hook”），
原生回调现场复制日志与堆栈，下一次 Lua Tick 转成桥事件，不依赖 `Player.log`。
`LogType` 映射：`Error`/`Assert`/`Exception` → `error`，`Warning` → `warning`，
`Log` → `log`。

当前 Lua 实现没有旧 Rust 插件的文件跟随退路；安装失败通过插件状态和桥事件报告。
同入口重载替换对应 LuaEnv 的回调，复用原槽；不会继续调用旧插件实例或耗尽槽位。

实测（真实游戏进程，经代理 DLL 注入，官方 2.7.91）：

```
plugins  -> [{"name":"unity-log","kind":"builtin"}]
events   -> [1] status: 已 hook UnityEngine.Application.CallLogCallback（0x7ffef081a380）
            [2] warning: DontDestroyOnLoad only works for root GameObjects ...
invoke UnityEngine.Debug.Log("dtnext-real-trace-…")  # 从管道直接调游戏里的 Debug.Log
events   -> [3] log: dtnext-real-trace-…
            （原方法经跳板照常执行，游戏进程存活；Player.log 里也有这条）
```

无引擎的独立宿主里调 `CallLogCallback` 会走引擎日志路径而崩，所以测试/单测用
`DTNEXT_TRACE_SKIP_ORIGINAL=1` 让桩只记录、不调原方法（游戏里绝不这么用）。

调试环境变量 `DTNEXT_TRACE_DEBUG=1` 将原生 hook 安装/退役诊断写到
`%TEMP%\dtnext-trace-debug.log`。Lua 插件的目标在对应脚本中声明。

### 多个 trace hook 并存

trace hook 原来是一个全局「单槽」（`unity-log`、`enemy-hp`、Lua 注入、`hook-capture` 会
互相摘除）。现在按被 hook 的方法入口地址登记到一张表里：每个 hook 有独立的桩、跳板、
原始入口字节，安装/卸载只影响自己那个入口，因此同一进程里可以同时有多个：

```powershell
il2cpp-bridge trace-hooks                 # 列出全部：code / label / trampoline / originalBytes
il2cpp-bridge trace-unhook-all            # 一次摘掉（恢复所有入口字节）
```

实测（官方 2.7.91，代理 DLL 注入）：`trace-hooks` 同时列出 `unity-log @ 0x7fff54faa380`
与 `lua @ 0x7fff522112c0`；先装 `unity-log` 再 `lua-eval` 后两者都工作——Lua 的
`CS.UnityEngine.Debug.Log(marker)` 既执行成功又被 `CallLogCallback` hook 捕成
`unity-log` 事件（`seq 7 log`）。这是早期实现的记录；当前版本在 `trace-unhook-all`
后立即反映为未安装，后续 `lua-eval` 会重新安装 Tick 并恢复消费，已加入独立宿主回归。

已发布的原生桩/跳板在卸载后保留为只读可执行页直到进程退出，避免在途调用返回释放页；
相同目标、回调、模式与原始字节复用退役页。恢复入口失败时保留活动登记，允许重试。
每个新组合占用一份页粒度分配；不会通过固定延时冒充线程安全回收。

注意：`hook_method`（替换返回值的常规 hook）仍走自己的单槽实现（全局固定返回文本），
这是另一套机制；两者挂在同一入口时后装的会覆盖前者的补丁，不要对同一方法同时使用。

### Lua 插件 `enemy-hp`（战斗内敌方血量）

参考 `D:\develop\DoctorateTs\reference\main.ts` 的 `EnemyHpSliderHook`，但官方 2.7.91 的
HUD 已经重构成插件式：`Torappu.Battle.UI.UIHudEnemyHpSlider → UIFollowHpSlider →
UIFollowSlider → Torappu.UI.UITextSlider`，所以 `UIUnitHUD` 上已经没有 `_hpSlider` 字段。
本插件默认每两秒扫描 `UIHudEnemyHpSlider`，保留游戏自己的血量更新逻辑：

1. 检查继承自 `UITextSlider` 的 `_text`；仍存活则跳过，缺失或销毁则重试。
2. 只借用游戏原生字体，新建干净的 Text，避免继承模板的布局组件、子节点和自动缩放。
   优先挂在原生 _slider 下，顶部居中锚点，偏移 (0,3)，宽度 120–220，高度为字号 + 6。
3. 写回 `UITextSlider._text`、`_textMode = TextMode.A_SLASH_B`（枚举字面量，
   本客户端实测值 0）——此后游戏自己的 `SetValue(current, maximum)` 就会把
   「当前/上限」画出来。

**默认开启**，`DTNEXT_ENEMY_HP=0` 在启动时关闭；`enemy-hp` / `enemy-hp-uninstall`
通过管理器保存开关并启停扫描。启用前须先开启战斗辅助总开关。模板销毁后重新枚举，临时失败后继续重试，失败的克隆会隐藏并销毁；
停用时仅回收自身创建的文本并恢复原来的模式。它不占原生 trace hook 槽位。
管理界面已合并到「战斗辅助」；原配置分组仍保留，以兼容既有设置。

### 战斗自由相机（battle-camera，Windows）

主页「工具箱」→「战斗辅助」开启「自由相机」（默认关闭），进关后按 **F10** 接管或退出。打开 Num Lock：

- 小键盘 **8 / 2、4 / 6、9 / 3**：前后、左右、升降；方向键：俯仰与转向。
- 小键盘 **7 / 1**：横滚；小键盘 **+ / −**：缩放；按住 **Ctrl** 加速（Windows 会把 Shift＋小键盘数字识别为导航键）。
- **Home**：复位但保留自由相机模式。F10 退出、停用插件、战斗结束、切换战场层或
  原生相机被替换时交还控制；切回游戏前台不会因为长按 F10 意外接管。

灵敏度在「战斗辅助」设置页调整。只改变本地战斗渲染相机的位置、朝向和镜头，
不改战斗时钟、单位、服务器或存档；不会禁用游戏原有输入。建议暂停后取景。
镜头超出关卡场景范围时可能看见布景边缘，部分界面也可能随原生相机投影变化。

### 战斗入场增益（battle-buffs）

在插件菜单「战斗 → 入场增益」启用（需同时开启战斗辅助）。开局短暂显示摘要，可在面板按全局／词条、编队卡牌、在场干员筛选，并复制完整快照 JSON。未部署的干员只显示卡牌上的效果；尚未触发的天赋不当作已生效增益。无名称映射的效果显示原生 ID。剩余时间为采样时数值，不持续倒计时；迟采样或字段读不到会单独标记，不推断没有效果。

卫戍协议的现有战斗 HUD 会在本机服务、自身交战且查看自身席位时提供「本场增益」入口。启用后分回合刷新客户端实际已生效的效果；准备、观战、协战或结束时不沿用上一回合的数据。暂停保留最后一次采样。不改变任何战斗数值或结算。

### 战斗输出统计（battle-stats，Windows）

在 主页「工具箱」→ 战斗 → 输出统计中开启，也可在战斗辅助设置中单独开启。默认关闭，和 JSONL 战斗采集可以同时使用；统计不写文件、不上传。即时按伤害或治疗排名，可分页，也可复制整场 JSON。MCP `battle_stats` 支持 `order`、`offset`、`limit`。

- 仅计可归因到我方干员或召唤物的原生 HP 修正：对敌伤害和对我方治疗。取原生 `finalDelta` 的绝对值，不用技能面板数值。不计技能点、元素损伤、取消事件或没有可识别来源的生命变化；召唤物单列，不猜测归属。
- 平均 DPS/HPS = 总量 ÷ 已观测的战斗计时，不是上场期间或技能期间的平均；峰值为按原生事件时间计算的任意滑动 1 个战斗秒的最大总量。暂停不推进战斗计时。占比分母是被统计来源的总伤害／总治疗。
- 同一干员在同一玩家侧的多次部署合并；保留当前或最近一局。中途开启、回调丢失或缺少时间戳会标记不完整；若时间戳不完整不展示峰值。依赖 Windows 的原生值类型事件，Android 暂不支持。

「输出统计 → 整场／技能」按最近施放顺序列出每次技能的总伤害、总治疗、原生归属击杀、时长及平均／峰值 DPS/HPS。统计技能实际窗口内该干员直接产生的生命值事件，不把窗口外弹道、元素值或独立召唤物并入。瞬发的零时长记录不计算平均值；回调缺失时标记不完整，不用伤害估算击杀。MCP `battle_skill_stats` 提供 `offset` 和 `limit` 用于分页。

### 战斗训练（battle-training）

「战斗辅助」设置页提供零费用、零部署数占用、随处部署、零再部署冷却、
无限费用、无需 SP、无限弹药、持续清场、全局射程、对空、真群体、无禁用卡、
克隆辅助与重复干员；全部撤退、全体治疗是一次性按钮。训练选项默认关闭。
另有自动释放技能、干员无敌、攻击力倍率与攻击速度倍率，走原生属性账本并可逐项还原；
实现与边界见[训练扩展](docs/battle-training-expansion-2026-11-18.md)。

**本地战斗调试**：启用战斗训练后，可以按场上干员 ID 或 `#实例编号` 附加原生 Buff，按当前关卡已加载的敌人 ID 与两端格子召唤敌人，或按 `#实例编号` 策反敌人。策反输入 `#0` 可查看实例；重复干员 ID 应改用实例编号。召唤坐标为原生行列（从 0 开始），默认步行，可改为 `fly`。Buff 持续时间、叠层和策反后的能力仍由引擎决定。

三个操作只在已同步的本机私服普通单人战斗开放，不适用于官服、联机或代理。每次手动执行只操作一个单位，关闭窗口不会回滚已经执行的操作。调试战斗不用于生成可复现的代理录像。

重复干员覆盖普通编队：启用后选择「编队复制来源槽」，点击「复制指定槽干员到空位」，
复用原生编队模型、槽位校验和正常提交流程。重复槽共享该自有干员的技能／装备信息。
全局射程保留原生单次 128 目标上限；随处部署保留无效／占用地块等限制。
实现、操作方式和实机验收范围见
[战斗训练与重复编队](docs/battle-training-2026-11-14.md)。

### 战斗随机序列（battle-rng）

在 主页「工具箱」→ 战斗 → 战斗辅助 → 随机序列设置中打开「启用随机序列查看」，点右上角的「随机序列」查看结果。
分别查看重要流／次要流的当前状态、游标和最多 12 次条件预测，
支持原始 NextDouble、原生 Value、Dice 和整数 Range。
预览使用完整原生副本，不推进战斗源序列；仅在子页可见时每秒刷新。

暂停战斗并开启「允许修改随机状态」后，可恢复检查点、推进原始抽样、
按剪贴板 Int32 种子重置或导入本场同流的完整状态 JSON。
查看功能与修改开关默认关闭，保存检查点与复制状态是只读操作。
恢复只改变 RNG，不回退单位、时间、技能或 PRD；当前不预测 PRD／具名技能／整场战斗。
支持范围、状态格式、验证边界见
[战斗随机序列说明](docs/battle-rng-2026-11-15.md)。

### 作战视频

本机私服的单人战斗或原生回放中，打开插件面板 → 战斗 → 作战视频。选择「开始录制」后会收起面板，回到该页点「停止并保存」后可复制视频路径；退出本场自动收尾。只采集游戏画面，不录桌面、麦克风或游戏声音，也不会补录开始录制前的片段。录制期间打开插件面板时会暂缓捕获，切换画面分辨率会结束本段。

输出为 MJPEG AVI，最高 960×540、15 fps；高负载会降低采样。Windows 默认写到游戏目录下的 `dtnext-recordings/battle-videos`，可用现有的 `DTNEXT_RECORDING_DIR` 指定非 C 盘的本机目录；Android 写应用数据目录，不自动进入系统相册。每段最多 30 分钟或 1 GiB，以先到者为准。导出成功时才显示最终路径。

### 战斗帧存档

连接本机私服并进入普通单人演习，打开插件面板 → 战斗 → 帧存档。Windows 也可点击战斗计时器，在「战术辅助」内直达。
先暂停，再点「保存当前帧」。选中存档可预览画面、「读取选中帧」或「读档并开分支」。读档完成仍保持暂停，解除暂停后继续操作。

读档按保存的随机种子和操作日志用原生场景从开局重演，核对目标帧、战场状态、费用、生命值与两条 RNG 流。不一致不会宣告成功。每场最多保存 24 个存档，可重演至第 18,000 帧。缩略图在 Unity [完成当帧渲染后](https://docs.unity3d.com/ScriptReference/ScreenCapture.CaptureScreenshotIntoRenderTexture.html)获取，并检查战斗仍暂停在同一个存档帧；截图不可用时不影响存档。存档和预览仅保存在本场客户端内存，离开演习或停用后清空，不写游戏存档。存读期间请停用 MAA、战斗训练、随机序列修改和正在运行的战斗求解。

### MAA 原生集成（maa）

主页「工具箱」→「日常」→「MAA 集成」→「MAA 作业」，启用作业模块后，可从剪贴板导入数字分享码、
`maa://` 分享码、官方单份作业链接或 JSON；本地 JSON 则复制完整路径后点击路径导入。
也可点击「粘贴 / 编辑作业代码」，在原生多行输入框粘贴、修改后显式导入；
支持明确标记的分享文案和完整 JSON 代码块，文本上限 512 KiB。导入内容只按数据解析，不执行脚本。
手动进战斗后点「执行当前战斗」，或配置队伍编号和次数后点「自动选关开刷」，
自动选关、匹配自有干员／候选组及技能、保存编队、开战、执行作业、确认胜利并结算进入下一轮。
自动编队默认使用并保存第 4 队，默认 1 次，可设置 1～999 次；理智不足停止，不自动恢复。
支持部署、技能、撤退、二倍速、原生子弹时间、镜头转场同步、显式单位位置绑定，以及条件／延时、自动技能次数、暂停／继续／停止。
导入和启用不会自行开战。

当前适配普通单人战斗及已开放的常规关卡自动流程，不支持独立玩法或任意屏幕点击／滑动脚本。
普通作业会检查关卡、难度、编队、技能等级、潜能和实际携带的模组。详见 [MAA 作业条件](docs/maa-copilot-2026-11-15.md#练度与模组)。
沿用现有管理器与战斗帧驱动，离开工具箱后继续执行，不新增常驻窗口。
原生代理、公招、信用商店、奖励与导出的用法，以及上游功能覆盖见 [MAA 集成说明](docs/maa-copilot-2026-11-15.md)，


### Lua 插件 `friend-login-time`（好友精确登录时间）

默认开启。把好友卡片原“最近登录／今日（昨天）”一行改为
`yyyy-MM-dd HH:mm:ss`：左侧灰色标签显示日期，原时间胶囊显示时分秒。
保留原字体、颜色、区域和 best-fit，完整日期由游戏原生 best-fit 自动适配，
不会把 19 个字符挤进原本只有 77 单位宽的时间区域。

- 数据来自当前卡片 `FriendListItemBase.m_friendData.lastOnlineTime`，客户端已将
  Unix 秒反序列化成本地 `DateTime`，直接格式化，不再次转换时区。
- 原“今日”隐藏了 `_awayTime`，插件切到 `TwoStateToggle.State.UNSELECT` 后显示
  时分秒；隐私好友（`friendPrivate`）及默认日期保留原生显示。
- 管理器按各插件配置的间隔（默认两秒）调用 `update()`，滚动复用和场景重建后重新读取
  当前好友；该轮询不依赖叠加层面板是否可见。`enemy-hp` 也由此驱动，避免重复轮询。
- `DTNEXT_FRIEND_LOGIN_TIME=0` 在启动时关闭。运行中通过工具箱或 `plugin_set_enabled`
  切换 `friend-login-time`，停用会恢复原生文本和状态。

2026-11-14 在官方 PC 客户端 2.7.91 的真实好友列表验证日期、时分秒及“今日”卡片
切换。同期在 xLua LuaEnv 中用模拟卡片
覆盖今日/昨天、复用、隐私/无效时间、停用恢复、脚本重载和场景对象销毁。
这里展示的是游戏返回的最近登录时刻，不代表持续在线或精确离线时刻。

### 游戏内原位信息与插件工具箱

「战斗辅助 → 输出统计 · 原位预览」用原位布局算法演示字号、行距、对齐及相对击杀区的停靠；可直接点选。桌面插件页另提供按安装配置绘制的示意。统计依附击杀区，调速依附原按钮，选敌信息跟随血条；不可见时只允许退到原生敌人计数区。部署区底部 20% 预留，找不到安全位置则不显示，不移动原生按钮。单帧、双帧、按住、松开与推进只在确认的普通单人演习中开放；在线、代理、状态不明时原位控制只读，帧存档另需本机演习检查。

**F8** 只显示或隐藏当前场景的插件信息。需要管理插件时，在游戏主页的设置入口旁点「工具箱」。
工具箱使用原生设置里的内容区（电脑端「按键」、触屏端「其他」）；返回或切换分类即交还原有控件。
不新增单独画布，也不再提供指令环、可拖动入口或计时器抽屉。

Windows 默认按键只在对应场景展开或收起详情，不会直接启用插件、执行作业、录像或读档：

| 场景 | 按键 | 显示位置 |
| --- | --- | --- |
| 战斗 | Alt+1 / Alt+5 | 倍速键旁的战斗辅助 / 作战视频 |
| 战斗 | Alt+2 / Alt+3 | 击杀与生命栏下的输出统计 / 入场增益 |
| 战斗 | Alt+4 | 暂停键旁的帧存档及预览 |
| 主页 | Alt+6 / Alt+9 | 基建入口的作业进度 / 任务入口的今日速览 |
| 卫戍协议 | Alt+7 | 回合倒计时及玩家信息旁的敌波、队友状态 |
| 集成战略 | Alt+8 | 当前局状态栏的局内记录 |
| 主页或游戏设置 | Alt+0 | 工具箱的快捷键设置 |

触屏端用对应控件旁的按钮。没有合适的原生控件或可用空间时不抢占画面。选敌详情优先跟随本次选中敌人的血条；
没有唯一可用血条时只尝试击杀栏。计时优先采用战斗栏已有的三段式样式，缺少模板时只尝试同一栏旁的简短文字。

「今日速办」列出签到、理智和公招提醒，再分栏展示游戏状态与服务、插件信息。
「日常操作」可领取任务奖励、邮件、签到、处理公招或开关剧情快进；旁边的「常用页面」可直达账户、局内记录、战斗辅助和网络记录。底部显示操作提示或最近一次操作的结果。
顶栏分为「总览、日常、战斗、工具、连接与诊断、设置」。切服、网络和日志集中在「连接与诊断」，帧率、泛光和窗口大小在「设置」。侧栏用文字显示插件的启停与异常状态。
切回非总览分类时优先回到本次已打开的该分类页面。
「账户总览」以只读仪表盘展示博士状态、
仓库摘要、干员/编队、公招槽位与签到状态，并可复制摘要；「工具」分类下的「黑流树海」
识别当前 `rogue_6` 层构造模板，用网格标记节点类型、当前坐标与距起点步数；「局内记录」
每 10 秒采样当前局资源/地图/模块状态，在集成战略状态栏展开摘要，完整历史在工具箱查看；
右侧可直接启停插件、调整参数或恢复默认值。「战斗辅助」先按用途选组，再查看对应设置。界面设置提供缩放、刷新间隔、
保留条数与「打开工具箱时显示首页」。Windows 侧栏的「快捷键设置」统一管理 20 项按键，
可录制 Ctrl / Alt / Shift 组合，单项禁用或恢复默认；菜单入口键不能禁用。Esc 或失去焦点取消录制，
冲突不保存。配置即时生效，自动保存到游戏 exe 同目录的 dtnext-plugins.json，
DTNEXT_PLUGIN_CONFIG 可覆盖路径；加载失败保留原文件并提示，保存失败不提交内存值。
公招执行采用两步确认：首次点击只预演，6 秒内再次点击才提交；「今日速办」的操作结果在状态条显示 8 秒。
布局与交互边界见 [原生控件位置与交互](docs/overlay-ux-2026-11-18.md)；账户字段见
[账户总览](docs/player-overview-2026-11-18.md)，构造识别与模板来源见
[黑流树海地图识别与标记](docs/blackstream-map-2026-11-18.md)，采样字段与历史边界见
[局内状态记录](docs/run-state-2026-11-18.md)。

状态文字不接收点击；只有可用的操作按钮接收按下/松开。按压中目标变化、拖动、多指冲突或丢焦都会取消。
工具箱沿用 1000×620 逻辑尺寸，在原生内容区内按比例适配。
交互由保留原方法的 Canvas.SendWillRenderCanvases 主线程 hook 以约 30Hz 驱动，
不再等约 1Hz 的 LuaEnv.Tick。LuaEnv 用 GCHandle 保活，并检查线程与 rawL。

同一场景内复用状态控件，约 180ms 更新一次；工具箱仅在打开时构建，默认 250ms 按需刷新文本。
插件默认每 2s 发现活动场景对象。unity-log 默认只收警告与错误，在原生回调复制
字符串前过滤；停用时只摘除自己的 hook。enemy-hp 停用时回收自己的文本。

保留 CLI：overlay 查看状态，overlay-toggle 等价 F8，overlay-clear 清空日志。

Windows 可在 主页「工具箱」→「设置」→「游戏窗口」即时缩放窗口、适应屏幕、应用剪贴板里的宽高（例如 1280x720），或恢复本次启动调整前的大小。缩放和适应保留当前比例；自定义允许独立宽高。仅限窗口模式，不写入游戏的永久显示设置。界面会按新尺寸限制面板大小，避免被裁掉。
DTNEXT_OVERLAY=0 可关闭插件界面；独立宿主没有 Unity 引擎时跳过画布与帧 hook。

从旧 TypeScript IL2CPP 脚本迁入的 **帧率设置、战斗控制、敌人信息、战斗数据采集、Bloom 后处理**
也在管理器内配置。血量、战斗控制、选敌、训练、随机序列和采集合并为「战斗辅助」，设置按组分页，
总开关停用时保留各子功能的选择。帧率与 Bloom 仍是全局设置；除血量外的功能默认关闭。
战斗控制启用后默认可用 C / 1 / 2 / F / R / X，C 为恢复常规战斗模式；
推进／暂停操作默认是 X。3×、16×需要分别允许。敌人信息默认用 Z + 鼠标左键选择，松开 Z 即隐藏。
上述插件按键均可在「快捷键设置」修改，界面提示随配置更新。时间与信息使用原生战斗 UI 容器、字体，
不另起高层 Canvas 或不透明窗口。采集文件异步写入
游戏目录 dtnext-recordings；schemaVersion=2 区分原生入口时间和延迟观察 Tick。
原生回调 ABI 和采集格式见 [IL2CPP 迁移记录](docs/il2cpp-migration-2026-11-14.md)。

### 网络监控与抓包

管理面「请求抓包」使用的 [PC 客户端上报组件](capture/) 的旧安装记录和备份与 [桥加载器](loader/) 分开保存。两者占用同一个客户端 DLL 路径，不能同时安装。

主页「工具箱」→「网络监控与抓包」启用，查看 HTTP 请求以及卫戍协议等 SocketNetwork 栈的 TCP 消息。
TCP 显示收发方向、连接／配置目标、消息 ID、长度和 HEX 详情。
JSON 导出两类记录，HAR 仅导出 HTTP，后台写到游戏目录 dtnext-captures。
插件默认关闭，启用后默认仅记录元数据；HTTP 正文脱敏，TCP 原始正文须单独打开且不自动脱敏。
BestHTTP 支持请求/完成回调关联；UnityWebRequest 采用轮询观察，响应释放后明确标记不可用。
CLI 提供 network start/status/list/detail/export/stop/clear。
TCP 在原生序列化／完整收包帧入口立即复制有效数据，避免池化缓冲区被复用；
这是应用层消息观测，发送记录不代表送达确认，也不包含网卡级握手／重传。
HTTP 正文限额、导出选项和响应时间的含义见 [HTTP 抓包说明](docs/http-capture.md)。
SocketNetwork 的覆盖范围与协议头见 [TCP 抓包说明](docs/tcp-capture-2026-11-14.md)。

### 公招辅助计算

公开招募的选标签／时长窗口打开后，在原生招募预算区域右侧显示组合建议。
自动读取当前标签、已选标签和时长，按客户端当前招募池计算最多三标签的交集；
显示条件最低星级与候选干员，标签或时长改变后重算。

默认启用，在 主页「工具箱」→「日常」→「MAA 集成」可关闭公招提示或调整字号、组合数量和候选名字显示。
只新增不接收鼠标的文字，不自动选词、刷新、开始招募或消耗资源。
计算结果按标签全部保留的前提成立，稀有词短时招募会提示建议使用最大时长。
数据来源、时间边界与验证范围见
[公招辅助实现记录](docs/recruit-helper-2026-11-15.md)。

`recruit_auto` 在 MCP 只能预览；本地 automation 默认 `dryRun=true`；
只处理当前打开的一个普通公招槽位，不选特殊标签、不刷新、不使用加急许可。
流程、失败模式与证据见[自动公招说明](docs/recruit-auto-2026-11-18.md)。

`story_skip` 本地 automation 命令把运行中的原生剧情控制器切到 `QUICK_PLAY`，
关闭时恢复调用前模式；它只加速对白，不替玩家选择分支。
`mission_claim` 与 `mail_action` 分别调用原生任务自动确认请求和邮件全部领取/删除入口；
`checkin_claim` 在签到界面打开时提交原生签到请求。后者使用私有入口，版本变化时可能失效；
边界见[日常原生命令](docs/daily-native-actions-2026-11-18.md)。

## 动态注入 Lua（`lua-eval`）

把 Lua 源码送进**游戏自己的 xLua 状态**执行。客户端用 xLua（`Arknights_Data/Plugins/x86_64/xlua.dll`，
Lua 5.3），所以 chunk 跑在真实的 Lua 全局环境里：`CS`、`print`、`require` 和游戏自己的
Lua 模块都是现成的，效果等价于正常加载的 Lua 插件。

```powershell
# 排队执行（下一帧在游戏主线程跑），结果看 lua-status / events --plugin lua
cargo run -q -p il2cpp-bridge -- lua-eval --code 'CS.UnityEngine.Debug.Log("hello from lua")'
cargo run -q -p il2cpp-bridge -- lua-eval --file tmp\my-plugin.lua --chunk my-plugin
cargo run -q -p il2cpp-bridge -- lua-status
cargo run -q -p il2cpp-bridge -- events --plugin lua --limit 20
cargo run -q -p il2cpp-bridge -- lua-uninstall
```

Windows 与 Android 共用 [Lua 桥入口](src/windows/lua.rs)及 [运行时模块](src/lua/)。

1. `XLua.LuaEnv` 的私有字段 `rawL`（`IntPtr`，offset 0x10）就是 `lua_State*`；
2. 在 `XLua.LuaEnv.Tick()`（由 `Torappu.Lua.LuaManager.Update` 调用）上装 trace hook，
   回调里 `rcx` 就是 `LuaEnv`，读出 `lua_State*`；
3. 队列里的源码在主线程用 `luaL_loadbufferx` + `lua_pcallk` 执行（`xlua.dll` 导出）——
   `lua_State` 同时只允许一个线程碰，所以绝不从管道线程直接调；
4. Lua 结果与错误进入插件事件环。`lua-uninstall` 先在游戏主线程停用插件、关闭叠加层，再停止投递并撤销该运行时拥有的原生回调。本地登录开始后会在停用前拒绝卸载，保留原有轮询和切服入口。清理失败时保留调度，可重试卸载。
   等待超过 3 秒时，尚未开始的请求取消。已开始的清理继续执行，期间 `lua_status.uninstalling` 为真，暂停接受新任务和安装请求。通过 `events --plugin lua` 查看最终结果。卸载成功或 LuaEnv 释放后，`plugins` 移除该环境的 Lua 入口，保留原生插件。

PC 2.8.01 曾在一次冷启动中重复初始化插件。Windows 游戏进程在同一 LuaEnv 和 Lua 状态再次收到 Tick 时启动宿主，等待期间保留排队命令。候选记录最多 16 项，交替 Tick 互不重置。宿主持有的 LuaEnv 仍有效时，其他环境不接管。环境失效会撤销原状态的回调绑定，取消该代命令并报告原因。独立宿主和 Android 无需等待第二次 Tick。

初始化标记保存在各 LuaEnv 内。新状态或显式重装会重新注册 API 和插件，协程注册归一到
同一 Lua 主状态。共享运行时不依赖叠加层，`DTNEXT_OVERLAY=0` 不会加载画布脚本。
字符串参数在原生回调现场复制，其余托管对象通过 GCHandle 保活到消费/丢弃为止；
自定义值类型（含 by-ref）在入口装箱复制，GCHandle 保活到消费；裸指针、引用类型的 by-ref、
XMM 浮点参数、大结构体返回值和值类型实例的 this 会拒绝安装。非 void 方法必须保留原方法。
固定 dispatcher 支持每进程 32 个不同方法入口，同入口热重载复用槽位；历史槽位不能接管或卸载其他来源的 hook。
trace_hook 的可选第七参 true 把对象转成真实 xLua userdata，默认仍为兼容的整数地址；
回调第五参为原生入口捕获的 UTC 毫秒。托管转换要求原始 CS 命名空间与对应 wrapper 可用。
任务队列上限 4096，日志风暴丢弃超量回调并计入 `lua_status.dropped`，用户命令优先腾出
回调空间；全为命令且已满时返回错误。显式卸载后暂停面板驱动，不会继续制造任务积压。

这样绕开了 `XLua.LuaEnv.DoString` 的 `string`/`byte[]` 双重重载（按名字取 MethodInfo 分不清）
与 `object[]` 返回值解码。兼容的整数/字符串回调不需要托管转换；托管回调会通过
ObjectTranslatorPool.Find 获取当前 Lua 状态的 translator，并使用精确的 Push(IntPtr, Object) 重载。

真实客户端实测（代理 DLL 注入，官方 2.7.91）：`lua-status` → `installed=true`、
`luaState=0x12570ed38`；`lua-eval` 发送
`return tostring(CS.UnityEngine.Application.version), tostring(_VERSION)` → `2.7.91 | Lua 5.3`；
`CS.UnityEngine.Debug.Log("dtnext-lua-…")` 在 `Player.log` 里可见；故意 `error("…")` 只让
`failed` 加一、`lastError` 记下 Lua 报错，游戏进程存活。

边界：

* trace hook 可以多个并存：Lua 注入与 `unity-log` / `enemy-hp` 的 hook 互不干扰（`trace-hooks` 查看当前全部 hook，`trace-unhook-all` 一次性摘掉）。
* chunk 拥有游戏进程内 Lua 的全部权限（能改 UI、发请求、动存档数据），只在自己机器上用。
* `lua-eval --now --object <LuaEnv>` 在**调用线程**直接执行，只给独立宿主调试；
  游戏里跨线程碰 Lua 状态会崩，不要用。
* 队列每帧最多执行 8 条（`DRAIN_PER_TICK`），避免一次塞太多卡住画面。

## 协议

一行一个 JSON（UTF-8，`\n` 结尾）：

```json
{"id":1,"op":"read_field","class":"0x7ff6a1b2c3d0","field":"m_data","object":"0x7ff6a1b2e400"}
```

```json
{"id":1,"ok":true,"data":{"field":"m_data","type":"Torappu.PlayerDataModel","offset":"0x20","static":false,"bytes":"00e4b2a1f67f0000","object":"0x7ff6a1b2e4c0"}}
```

`ok=false` 时 `error` 里是给人看的中文原因（找不到类 / 字段、参数错误、托管异常等）。
指针一律用 `0x...` 字符串，避免 JSON 数字精度问题；`write_field` 的 `hex` 接受
`0x`/空格/下划线。

| op | 参数 | 返回 |
| --- | --- | --- |
| `ping` | — | `{pong:true}` |
| `info` | — | DLL 基址、API 数、`attached` 状态、请求数、uptime |
| `find_class` | `namespace`,`name`,`image?` | 类指针（`Il2CppClass*`） |
| `fields` | `class` | 字段列表（名字、偏移、是否静态、类型名） |
| `find_field` | `class`,`field` | 单个字段 |
| `read_field` | `class`,`field`,`object?` | 字节 + 解码后的标量/对象指针/字符串 |
| `write_field` | `class`,`field`,`hex`,`object?` | 写入字节数（静态字段省略 `object`） |
| `find_method` | `class`,`method`,`argc` | 方法指针、参数个数 |
| `invoke` | `class`,`method`,`argc`,`object?`,`args[]` | 返回值（引用=对象指针、String=文本、值类型=解码后的标量文本或 hex 字节）或托管异常摘要 |
| `read_string` | `object` | `System.String` 文本 |
| `string_new` | `name` | 新建字符串对象 |
| `object_new` | `class` | 新建类实例（不走构造函数） |
| `hook_method` | `class`,`method`,`argc`,`name`,`call_original?` | 把 0 参数、返回引用类型的方法入口换成「返回 `name`」的桩，返回代码地址；`call_original=true` 时桩先经跳板调原方法，原方法返回非空就原样返回 |
| `unhook_method` | `class`,`method`,`argc` | 恢复入口原始字节 |
| `hook_capture` | `class`,`method`,`argc`,`call_original?` | 在实例方法上装捕获桩：只把 `this`（rcx）记下来、不读参数；`call_original` 默认 `true`。返回代码地址 |
| `captured` | — | 最近一次捕获到的实例指针与命中次数 `{address,hits}` |
| `read_object` | `class`,`object?` | 一次读出对象的全部字段：`{class,object,count,fields[]}`，每项含 `name/offset/static/kind/type/bytes/value/object` |
| `plugins` | — | 列出已加载插件（`name` / `kind`: builtin/dynamic） |
| `events` | `limit?`,`since?`,`name?`(插件),`kind?` | 读插件事件环：`{events, count, lastSeq, dropped, emitted}` |
| `enemy_hp` | — | 安装敌方血量 hook（hook `UIHudEnemyHpSlider.OnAttach`），返回 `{code,patched,failed}`；失败时 `error` 说明原因 |
| `enemy_hp_uninstall` | — | 卸载敌方血量 hook、恢复入口字节，返回 `{restored,patched,failed}` |
| `lua_eval` | `code`,`chunk?`,`now?`,`object?` | 队列执行 Lua（`now=true` 时在调用线程立即执行，仅独立宿主调试）；返回 `{mode,pending}` 或 `{mode,results}` |
| `lua_status` | — | `{installed,uninstalling,hookCode,luaEnv,luaState,executed,ticks,failed,pending,dropped,lastError}`；installed 核对实际原生回调 |
| `lua_uninstall` | — | 主线程停用插件并关闭叠加层，随后清空队列并撤销 Lua 所属的原生 hook，返回 `{restored}` |
| `trace_hooks` | — | 列出当前所有 trace hook：`{count, hooks:[{code,label,trampoline,originalBytes,callOriginal}]}`（unity-log / enemy-hp / lua / capture-this 可同时存在） |
| `trace_unhook_all` | — | 摘掉全部 trace hook、恢复所有入口字节，返回 `{restored}` |
| `overlay` | — | 叠加层状态：`{enabled,fed,pulses,script,error}`（独立宿主/`DTNEXT_OVERLAY=0` 时 `enabled=false`） |
| `overlay_toggle` | — | 切换场景信息显隐或退出工具箱（等价 F8），返回 `{queued:true}` |
| `overlay_clear` | — | 清空叠加层里已显示的日志，返回 `{queued:true}` |

`args[]` 支持 `null`/布尔/字符串/整数/小数，以及显式 `{"i4":..}`、`{"i8":..}`、
`{"u8":..}`、`{"r4":..}`、`{"r8":..}`、`{"str":..}`、`{"ptr":..}`。

## 运行时实现要点

- `WinHost::attach`：`GetModuleHandleW("GameAssembly.dll")` + 31 个必选
  `GetProcAddress`（`il2cpp_free`/`method_get_flags` 两个可选，缺失也能工作）。
  不在游戏进程里时返回明确错误，不会崩。
- 实例字段读写：**直接内存访问** `object + field_get_offset`，不用
  `il2cpp_field_get_value`/`il2cpp_field_set_value`——这两个 API 在「独立宿主」
  （只 `LoadLibrary` + `il2cpp_init`，没有游戏主循环/Unity 线程上下文）里实测都会
  `ACCESS_VIOLATION`。IL2CPP 用的 Boehm GC 不移动对象，按偏移读写是安全的，也是
  同类工具常用做法；静态字段仍走 `field_static_get_value/set_value`。
  类型解释用 `Il2CppType` 第 10 字节的 kind（`0x02` bool、`0x08` i4、`0x0e`
  string、`0x0f/0x10/0x18/0x19` 指针、`0x11` 值类型、`0x12/0x1b` 对象、
  `0x14/0x1c` 数组……），字符串按 `Il2CppString`（length@16、chars@20）读。
- 值类型大小：`kind.size()` 为 `None` 时用 `il2cpp_class_from_type` 取类，再看
  `il2cpp_class_is_valuetype`——值类型问 `il2cpp_class_value_size`（结构体按整块
  字节读写，不认识内部字段布局），泛型实例若是引用类型则按对象指针（8 字节）处理。
- 字段偏移/类型名直接来自 `il2cpp_field_get_offset`/`il2cpp_type_get_name`，
  注入后不需要再读注册表；离线工具只用于提前看偏移、给 `read_field` 做交叉核对。
- 方法调用：`il2cpp_runtime_invoke(method, obj, params, &exception)`。`params` 的约定
  按参数类别分两种：**标量/值类型**是「指向值槽的指针」，**引用类型**（对象/字符串）则
  直接放对象指针本身（不再一层间接）——传错会让被调方法拿到槽地址而不是对象；
  返回值先用 `il2cpp_method_get_return_type`
  看类型——引用类型返回值是对象指针（若是 `System.String` 自动解码文本）；值类型
  返回值是**装箱对象**（实测 `System.Int32`：klass@0、值@16），用
  `il2cpp_object_unbox` 拿数据指针后按类型解码：标量转文本（`Math.Abs(-42)` →
  `"42"`），结构体回 hex 字节。有托管异常时返回异常对象的类名。
- 方法 hook：`Il2CppMethodInfo` 的第一个字段就是 `methodPointer`，直接取代码地址；
  `VirtualProtect` 改成 RWX 后写入 `mov rax, imm64; jmp rax`（12 字节）并
  `FlushInstructionCache`。桩按 IL2CPP 调用约定（实例方法 `(this, method)`、静态方法
  `(method)`）返回 `il2cpp_string_new(文本)`。`unhook_method` 用保存的原始字节恢复。
- **`--call-original`（跳板）**：要「先调原方法再决定返回值」时，先把入口被覆盖的指令
  搬进一块**靠近原方法（<2 GiB）**的可执行内存（`hook.rs` 的迷你 x86-64 解码器负责长度
  解码 + RIP 相对/相对跳转重定位），补一句 `jmp` 回原方法体；桩里经这块跳板调用原方法，
  返回非空对象就原样返回，否则返回固定文本。遇到不认识的指令（VEX 等）会直接报错而不是
  硬搬。补丁长度按指令边界取整（`get_logToken` 实测搬 13 字节）。
- **trace hook（观察型）**：给静态方法装一个 12 字节入口跳转，桩把 4 个参数寄存器
  （`rcx/rdx/r8/r9`）原样传给 Rust 回调、恢复后再经跳板执行原方法，所以既能旁路观测
  又不改变原语义。`unity-log` 用它拦 `UnityEngine.Application.CallLogCallback`
  （`(string logString, string stackTrace, LogType type, bool invokedOnMainThread)`，
  取第 1 个参数与 `type`）。同一时刻只允许一个 trace hook；入口指令搬不动时 hook 失败并
  回退（`unity-log` 回退到 tail 文件），不影响原方法。
- 限制：只替换返回值的模式可以 hook **任意参数个数**的方法（参数被桩忽略，由调用方按
  ABI 清理）；`--call-original` 跳板目前只支持 0 参数方法。同一时刻只有一个全局 hook
  文本；跳板只搬入口处第一条边界 ≥12 字节的指令序列，若其中有无法重定位的指令则 hook
  失败（原方法不受影响）。个别 mscorlib 方法（实测 `System.String.Concat`）调用会让
  宿主进程崩溃、原因未查明，验证 hook 时避开这类方法。
- `info` **不调** `il2cpp_domain_get`：进程还没走 `il2cpp_init` 时调它会直接崩，
  所以 `domainReady` 只表示本桥 attach 过、`il2cpp_init` 已由宿主完成。

## 验证边界

编译通过不代表真实客户端或 Android 设备已经验证；部署前按对应接入文档做定向核对。

## 安装、更新与恢复

源码目录可在游戏和启动器正常退出后运行：

```sh
cargo xtask client-bridge build
cargo xtask client-bridge install --game-dir "<游戏目录>"
cargo xtask client-bridge update --game-dir "<游戏目录>"
```

`build` 构建 `target/debug/il2cpp_bridge.dll`、`il2cpp-bridge.exe` 和代理加载器
`tools/il2cpp/bridge/loader/dist/d3dcompiler_47.dll`。`install` 首次安装会把游戏目录的
`d3dcompiler_47.dll` 备份到 `loader/backup/`，保留为 `d3dcompiler_47_orig.dll`，再原子替换
代理和 `il2cpp_bridge.dll`，并在 `loader/install.state.json` 记录完整 SHA-256；已有记录时也会
核对原文件与桥摘要，可重复执行。`update` 只替换桥 DLL，保留旧桥备份并更新记录，不会结束
游戏或启动器进程。两个命令都只接受非 C 盘的本机普通目录，并在文件变化或摘要不符时停止。
完整 Windows 桌面版也提供同样的安装和更新入口（「设置 → 游戏安装」「开始游戏」及「客户端 →
连接配置」）；工具和代理加载器由「项目维护」构建，独立管理包不包含客户端桥。

已有安装需要还原时，在仓库根目录运行下列命令之一，替换为记录中的游戏目录。

```sh
cargo xtask client-restore loader --game-dir "<游戏目录>"
cargo xtask client-restore capture --game-dir "<游戏目录>"
```

默认只核对路径和文件摘要，列出将恢复或移除的文件。核对无误并正常退出游戏和启动器后，
在同一条命令末尾加 `--apply` 执行。恢复命令只接受非 C 盘的本机绝对路径。若现有文件与记录不匹配，
请先确认游戏是否已更新，避免覆盖新版本。恢复成功后才清理已核对的副本和安装记录；保留独立备份
目录及配置文件。恢复原文件后，需要客户端桥的功能将不可用。两套代理的旧 PowerShell 脚本已移除，
抓包代理的安装入口不再提供，现有安装仍可用上述命令恢复。

## 真实游戏进程验证记录

实测（2026-11-13，官方 2.7.91，真实 `Arknights.exe` 进程 pid 41128）：

```
info       : apiCount=30, gameAssemblyBase=0x7fff4e220000
find-class : Torappu.PlayerData -> 0x7d97ed70（30 字段）
object-new : 0x13bfc92a0
write-field: m_logToken = il2cpp_string_new("live-real-process") -> written=8
read-field : "live-real-process"
invoke     : get_logToken() -> "live-real-process"
hook       : get_logToken -> "hooked-in-game" -> unhook -> 恢复
```

游戏进程全程存活，验证完已还原原始文件：游戏目录里只剩官方
`d3dcompiler_47.dll`（sha256 `21df5696…`），桥 DLL 与 `_orig` 均已删除。

边界：这只证明「注入 + 读写 + 调用 + hook」在真实进程里可用；对**游戏自身**的
`PlayerData` 实例写字段会影响客户端状态，验证时应像上面一样 `object-new` 自己建对象。
ACE 是否容忍代理取决于版本，不是长期保证。

## 读游戏运行时的 PlayerData（实测）

`Torappu.PlayerData` 在元数据里**没有被任何静态字段直接持有**：用
`il2cpp-metadata find-fields --contains Torappu.PlayerData` 只能找到 `PlayerData` 自己的
`m_data`（`PlayerDataModel`）等实例字段，`find-returns` 也没有方法返回它。所以要靠
「让游戏自己把 `this` 交出来」：

```powershell
# 1) 在 0 参实例方法 get_data 上装捕获桩（只记录 this，继续执行原方法）
target\debug\il2cpp-bridge.exe find-class --namespace Torappu --name PlayerData
#    -> class=0x7d972d80
target\debug\il2cpp-bridge.exe hook-capture --class 0x7d972d80 --method get_data --argc 0

# 2) 等 UI/数据层调用它，然后取实例指针（hits 会持续增长）
target\debug\il2cpp-bridge.exe captured
#    -> {"address":"0x12452d600","hits":5}

# 3) 一次读出 PlayerData 的 30 个字段（标量/字符串直接给值，引用给指针）
target\debug\il2cpp-bridge.exe read-object --class 0x7d972d80 --object 0x12452d600

# 4) m_data 是 Torappu.PlayerDataModel 指针：按同一套路读 65 个字段
target\debug\il2cpp-bridge.exe find-class --namespace Torappu --name PlayerDataModel
target\debug\il2cpp-bridge.exe read-object --class <model_class> --object <m_data 指针>

# 5) 再往里：status（昵称/等级/理智/龙门币）、troop（干员）、inventory、rlv2 …
target\debug\il2cpp-bridge.exe find-class --namespace Torappu --name PlayerStatus
target\debug\il2cpp-bridge.exe read-object --class <status_class> --object <status 指针>
```

实测（2026-11-13，官方 2.7.91，直接启动 `Arknights.exe`、**没有登录**）：

```
PlayerData : 30 字段；m_logToken=614140D1…（32 位 hex）、m_accessToken=8AA01706…（40 位 hex）
             m_data -> 0x341750d80，m_charIdInstMap/m_rawData/m_luaPlayerData 都有指针
PlayerDataModel : 65 字段；status/troop/inventory/gacha/building/rlv2/tower/…
PlayerStatus    : nickName="1w6qn0"、nickNumber="55610"、serverName="泰拉"、level=120、
                  ap=106/210、gold=5227049、diamondShard=4150、recruitLicense=373、
                  secretary="char_1012_skadi2"、registerTs=1588414598 …
```

结论：PlayerData 在标题界面就已经从本地账号数据构造出来（不是登录后才存在），所以
不登录也能读到；登录并同步后字段会更新。**只读**没问题；对游戏自己的对象 `write_field`
会改变客户端状态，做验证时请像上一节那样 `object-new` 自建对象。

`hook_capture` 只替换上一次 `hook-capture` 自己装的捕获桩；`unity-log` / `enemy-hp` /
Lua 的 hook 各自独立登记、互不影响，可以同时存在于同一个进程里。

## 能力与验证范围

- [静态绑定与覆盖率](../metadata/README.md#读懂覆盖率)按文件版本评估。Windows 的早期实测只覆盖当时列出的操作。
- 2026-12-16 按 [37 项公开成员清单](model-members.json)离线核对，当前 PC v29 样本全部匹配。历史 C# 声明中 2.4.21 和 2.7.71 均匹配 37 项，2.0.11 匹配 36 项，缺少 `Torappu.PlayerRoguelikeNode.visibility`。历史资料只用于核对名称，旧版二进制布局及设备行为仍待验证。
- [游戏内界面](docs/overlay-ux-2026-11-18.md)使用原生设置内容区。F8 切换场景信息。热重载需要先结束编辑、指针操作并退出工具箱。
- [Android 接入](docs/android-client-bridge-2026-11-16.md#验证与未完成验收)单独记录 ARM64 的能力差异和设备验收范围。
- [自动公招](docs/recruit-auto-2026-11-18.md)、[战斗训练](docs/battle-training-expansion-2026-11-18.md)、[黑流树海](docs/blackstream-map-2026-11-18.md)及[局内记录](docs/run-state-2026-11-18.md)的客户端验证状态见各专题。
- [Web 控制台](../../../docs/gui-design.md)「服务诊断」只展示本地文件快照。采样时间来自快照，桥的包版本不能唯一标识构建。运行时读写和方法调用不通过管理 API 暴露。

## 插件生命周期与服务端下发

用 `plugin-config` 查看编译期模块归属 `moduleOwners` 和内置重载策略 `reloadPolicies`。运行中可查 `plugin_list` 的 `reloadPolicy`。CLI 与宿主共用 [源码清单](src/lua/sources.rs) 的分类。

| 策略 | 适用范围 | 可执行操作 |
| --- | --- | --- |
| `entry` | 普通内置入口 | 重启实例、替换入口 |
| `group` | 战斗子模块 | 重启整个战斗辅助组 |
| `session` | 本地服务 | 随客户端会话切换，禁止独立重启或替换 |
| 无 | 共享模块、各插件辅助模块及界面组件 | 随桥构建，不能作为独立插件入口替换 |

- **内置 Lua**。运行 `il2cpp-bridge plugin-reload frame-rate` 可按已保存设置重启当前实例。
- **本机开发时替换入口**。在桥目录运行 `il2cpp-bridge plugin-reload frame-rate --entry .\lua\builtin\frame-rate\main.lua`。CLI 通过现有 Lua 调试通道提交显式选择的可信 UTF-8 文件（上限 64 KiB）。入口顶层只构造并返回同名未启动实例。宿主先编译和检查，再停用旧实例。应用失败时先清理新版，再尝试恢复旧实例。清理也失败时，宿主保留两个实例，状态中 `cleanupPending` 和 `rollbackPending` 同时为真。直接运行 `plugin-reload frame-rate` 可重试清理并恢复旧实例。仅替换当前 LuaEnv 中的主入口，重建环境后恢复随桥发布的版本。候选入口的全局写入留在该实例的环境中。
- **本地 Lua 包**：使用下文 v1 目录包。只接收显式指定的本机目录，不扫描、不自动激活、不通过服务端公告加载。
- **原生 DLL/SO**：仍由本地插件目录启动加载。ABI v1 允许原生插件自行持有回调/线程，不能安全保证热卸载；替换必须退出客户端。
- **服务端公告（`plugin-sync`）**：可下发签名的声明式公告。客户端用桥内置渲染器，无远程 Lua、DLL/SO、命令、链接、文件路径或游戏调用。默认关闭，不主动联网或启用。已验证公告的第一条显示在插件面板首页，完整内容在结构化 `plugin_list` 快照的 `serverNotices`。更新无需重启服务或客户端；客户端需显式再次同步。

本机插件命令返回「已排队」仅表示已交给主线程。队列无法接收时直接返回错误。运行结果见 `lua-status` 或 `events --plugin lua`。本地脚本和远程公告都跟随当前 Lua 状态，不写进本地插件目录。

在 `plugin_list` 的 `plugins` 中，`enabled` 是配置开关，`running` 是实例启用状态，`applied` 表示配置应用成功，`cleanupPending` 表示仍需清理。应用失败会向调用方报告原因，已写盘的设置保留，重复提交同值可重试。战斗子模块各自隔离故障，`runtime` 逐项显示错误。重试停用不会重新启动失败的子模块。

`plugins`、`runtime` 和 `localPlugins` 的 `phase` 标识运行阶段，取值为 `unloaded`、`stopped`、`transition`、`running`、`error` 或 `cleanup`。宿主和实例中任一方仍需清理时，该实例暂停调度并显示 `cleanup`。战斗子模块单独报告，其他可用子模块继续运行。

### 插件配置规范

内置配置文件继续使用 `dtnext-plugins.json` v1：`version`、`plugins`、`ui`、`hotkeys`。
Rust 配置规范统一生成默认值，校验类型、范围和步进，并提供工具箱控件规则。`plugin-config` 返回的 `battleChildren` 按运行顺序列出各战斗子模块及其开关键。桌面据此分组，在游戏内对「战斗辅助」恢复默认时也会一并重置这些子模块。
Lua 定义提示文字、显示顺序、单位和一次性动作。动作不写进配置。
快捷键仍由同一个校验器规范化，并检查冲突及不可禁用的总入口。

```powershell
il2cpp-bridge plugin-config
il2cpp-bridge plugin-config --defaults
il2cpp-bridge plugin-config --check .\dtnext-plugins.json
```

校验命令与桥加载配置使用同一套规则，只输出规范化的 JSON，不连接游戏或覆盖文件。
构建 Windows 桌面程序后，可在仓库根目录运行 `cargo xtask client-plugins`，它调用桌面端的只读校验任务，先检查本机校验工具是否认识当前规范，避免旧构建误报配置损坏；默认不输出配置内容。
已有 v1 字段无需改名；只在明确修改设置时保存。未纳入规范的本地 Lua 包仍自行管理其配置与状态。

### 游戏内界面规范

原位 HUD 使用原生控件作为父节点。工具箱管理触屏和鼠标输入、导航、设置及刷新。页面通过 `lua/ui/pages.lua`
登记导航信息、控件归属、构建和绘制；基础控件和配色集中在 `lua/ui/widgets.lua`。
首页、账户、黑流树海、局内记录和日志使用公共页面组件，战斗随机序列、MAA、
网络记录和卫戍协议的专用面板放在各自插件目录，不在宿主内创建各自的画布。

已显式启用的本地 Lua 包可选实现 `panel(self)`，返回
`{title="运行状态", lines={"已就绪"}}`。主页「工具箱」→ 工具 → 本地插件只在页面打开时
读取，按插件 ID 排序；标题最多 96 字节，最多 10 行，每行最多 240 字节，
均为不含控制字符的 UTF-8 纯文本。宿主处理渲染与布局，不接收自定义 Unity 控件或按钮。
加载、更新和卸载继续走插件生命周期；安装文件或收到服务端公告不会调用此接口。

### 运行时边界与扩展

每代 LuaEnv 建立独立的 `DTNEXT_RUNTIME`。内置源码在本代环境里共享模块，读取游戏提供的 `CS`、`xlua` 等接口。核心模块就绪并完成加载后，才发布管理、调度、自动化和界面入口。关闭成功时只撤回本代仍持有的入口。Rust 的 `plugins` 显示本代已加载的内置入口与原生插件，实例是否正在运行以 Lua 的 `plugin_list` 为准。

| 位置 | 职责 |
| --- | --- |
| [environment.rs](src/lua/environment.rs) | 选定 LuaEnv、主线程与代次，释放失效环境 |
| [bootstrap.rs](src/lua/bootstrap.rs) 和 [bootstrap.lua](lua/runtime/plugins/bootstrap.lua) | 创建本代环境，加载清单并发布入口 |
| [queue.rs](src/lua/queue.rs) 和 [scheduler.rs](src/lua/scheduler.rs) | 队列容量、失效任务、帧调度与时间预算 |
| [diagnostics.rs](src/lua/diagnostics.rs) 和 [shutdown.rs](src/lua/shutdown.rs) | 统计与状态快照、主线程清理及卸载收尾 |
| [host.lua](lua/runtime/plugins/host.lua) | 每个实例一条记录，集中管理阶段、故障、资源清理与轮询时间 |
| [catalog.lua](lua/runtime/plugins/catalog.lua) 和 [manager.lua](lua/runtime/plugins/manager.lua) | 绑定配置规范、工具箱目录与动作，保存设置并生成快照 |
| [lifecycle.lua](lua/runtime/plugins/lifecycle.lua) | 入口替换、目录包依赖、回滚和关闭顺序 |
| [tasks.lua](lua/runtime/plugins/tasks.lua) | 任务预演、执行互斥、玩家接管与回执 |

新增内置插件时，在 `lua/builtin/<id>/main.lua` 返回实现 `enable/disable` 的实例。在源码清单登记入口及其辅助模块，在 [配置规范](src/plugin/config_schema.rs) 和工具箱目录登记设置。战斗子模块也只返回实例，加载器统一核对 ID 并注册，启停顺序由 `battleChildren` 决定。本地包实现 `start/stop`。回调抛错或显式返回 `false, reason` 均表示失败。停用失败时保留实例与依赖，清理成功后才允许下一代接管。

跨插件读取通过 [DTNEXT_CONTEXT](lua/runtime/plugins/context.lua)。`plugin(id)` 每次查找当前实例，切换或清理期间可能返回空，不能跨重载缓存返回对象。`enabled(id)` 可用于判断互斥任务是否仍在运行。旧脚本中直接访问 `DTNEXT_PLUGINS` 的代码需要迁移。调试时通过 `DTNEXT_RUNTIME.DTNEXT_CONTEXT` 读取上下文。本地包的私有环境继承本代模块，仍只应加载可信源码。

队列和周期轮询每轮共享 4 毫秒协作预算。宿主约每 100 毫秒轮询一次，按游标续跑，交替优先处理内置和本地插件。本轮轮询用完预算且有任务等待时，下一轮优先处理队列。已开始的回调无法抢占，`plugin_list.metrics.updateBudgetMs` 给出预算，`budgetOverruns` 记录达到预算的轮数。

插件的 `costMs`、`overruns`、`backoffMs` 分别记录最近一次轮询耗时、达到预算的次数和附加等待时间。连续三次达到预算后，每次增加 100 毫秒等待时间，最多 400 毫秒。一次低于预算即恢复。战斗辅助只对各子模块单独降频，本地服务与 MAA 保持原定周期。逐帧和 UI 回调单独调度，Canvas 不可用或 100 毫秒内未收到有效帧时由 Tick 接管，`framePump` 表示 Canvas 当前是否活跃。一个 LuaEnv 在同一代运行时只初始化一次。核心模块失败后停止调度，修复后需重新安装运行时或重建 LuaEnv。

`lua/builtin/<id>/main.lua` 是一个内置插件的入口；同一插件的辅助模块放在
`lua/builtin/<id>/lua/`。“战斗辅助”的功能子模块和训练适配器由 `battle`
统一启停，MAA 的任务适配器也不单独注册。宿主共享实现放在 `lua/runtime/`，
界面外壳放在 `lua/ui/overlay.lua`；通用战斗求解和复验走[原生客户端 Lua](docs/client-solver.md)。
`lua/` 根目录不直接执行 Lua；内置插件从各自的 `main.lua` 启动。

战斗入口由 `lua/runtime/battle/session.lua` 统一持有子模块调度与停止顺序。
`builtin/battle/replay/` 是操作重放，`checkpoints/` 是会话内帧检查点与预览，
`telemetry/` 是观测事件和统计，`capture/` 是导出视频，`presentation/` 只管相应界面。

### 玩家入口

- 桌面「插件」可预览布局、逐项撤销，或直接打开[离线技能工坊](lua/plugins/local-skill-graph/README.md)。若游戏无法进入设置，先看[桌面安全模式与恢复范围](docs/overlay-ux-2026-11-18.md#启动异常时的桌面恢复)。
- 游戏「工具箱 → 日常 → 任务队列」支持手动生成预览、确认、取消与接管。参见[任务回执与核对位置](docs/overlay-ux-2026-11-18.md#日常--任务队列)及 [MCP 权限边界](docs/mcp-2026-11-15.md)。

### 本地 Lua 包 v1

```text
local-clock/
  plugin.json
  main.lua
  lua/
    clock.lua
```

`plugin.json`（UTF-8 JSON）：

```json
{"format":1,"id":"local-clock","version":"1.0.0","modules":["clock"],"access":{"compatibility":"V080","reads":"本地时间","writes":"仅面板文字"}}
```

- `id` 必须以 `local-` 开头，最多 48 字节，只用小写字母、数字、短横线。内置 ID `local-service` 为保留名。重载命令中的 ID 必须一致。`version` 为无前导零的三段整数。
- `main.lua` 是唯一入口。返回包含 `start(self)`、`stop(self)` 的表，可选 `update(self)` 和 `intervalMs`。顶层只构造对象，运行效果由 `start` 创建、`stop` 完整清理。
- 私有模块在 `modules` 显式声明（无模块填 `[]`，不需要 `lua/`）。每个模块是 `lua/<name>.lua`，名称最多 32 字节、以小写字母开头，余下可用小写字母、数字、下划线；保留名不可用。入口及模块可用 `require("clock")`，只解析已声明模块、按本次加载缓存，不跟随全局搜索路径；模块须返回非 nil。最多 16 个模块，全部源码加起来不超过 64 KiB。只接受普通文件、UTF-8 文本，不跟随包内链接，不支持压缩包。
- 可选 `dependencies` 是本地插件 ID → 精确版本的对象，例如 `"dependencies":{"local-clock":"1.0.0"}`。最多 8 项，不能依赖自身。仓库安装会自动拉取依赖；运行时仍需先显式加载所需版本，再加载依赖它的插件。未声明该字段的包照常使用。
- 插件可在返回表中提供 `exports` 表；依赖方使用 `dependency("local-clock")` 读取它。`DTNEXT_CONTEXT.plugin()` 和管理器的 `Instance()` 只返回内置插件或战斗子模块，本地包之间必须声明依赖。`require()` 仍只解析本包模块。已加载插件依赖某包时，宿主拒绝重载或卸载该包；整体结束时先停依赖方。提供方 `update` 报错后，仅依赖方的 `stop` 可继续使用该代仍在注册且无需清理的导出表，以便解除订阅。
- 可选 `access` 的三个字段分别说明兼容范围、读取数据和写入影响，每项 1–50 个可打印字符；缺失按未知权限显示。声明不是沙箱。初次加载或**任何摘要变化**（包括版本、权限或代码变化）时只收取申请，不运行入口。先用 `plugin-check` 核对摘要，再到游戏设置 → 工具 → 本地插件确认。允许后 5 分钟内重新提交同一包，确认只消费一次，拒绝不影响当前版本。旧版桥不支持这一确认流程，需要同步更新本地运行时和 UI。
- 本地插件页支持逐个停用、查看权限与错误、回滚到当前会话保留的上一版。依赖方未停用或旧版依赖已换代时不会强行回滚。安全模式停止本地包并清空待确认与回滚记录，退出不自动启用；不卸载原生 DLL、不切换服务。内置刷新异常暂停该项，不在后台反复执行。
- 获得确认后，初次安装和热更新都先编译全部源文件、检查入口，然后才停止旧版。新版启动失败时先清理新版，清理成功后尝试恢复旧版并刷新导出表。清理失败会暂停更新并保留待清理实例，`plugin_list.localPlugins` 中的 `cleanupPending` 为真。有旧版时，`rollback` 列出其版本、摘要与依赖，两版依赖都保留。运行 `plugin-reload <id>` 可重试清理并恢复旧版。运行 `plugin-unload <id>` 只清理并卸载。列表也提供版本和内容 SHA-256。只运行信任的源码，包独立环境不能隔离权限。

```powershell
il2cpp-bridge plugin-check .\local-clock
il2cpp-bridge plugin-reload local-clock --package .\local-clock
il2cpp-bridge plugin-unload local-clock
```

`plugin-check` 离线验证清单、文件和大小，输出元数据与内容摘要，不编译或执行 Lua。旧单文件插件迁移时把原文件作为 `main.lua` 放入目录，添加上述清单并设置 `"modules":[]`；不再使用 `--file`。

### Lua 插件仓库协议 v1

仓库和 `plugin-sync` 的公告通道相互独立。仓库是只读 HTTP 发布面，
文件由操作者离线生成和部署；游戏不轮询仓库，也不会自动执行安装或更新过的 Lua。

- `GET /dtnext/plugins/repo/v1/index` 返回 Ed25519 签名信封，载荷为
  `{"format":1,"generation":1,"expires_at":<Unix 秒>,"releases":[...]}`。
  索引每次更新必须增加 `generation`，有效期不超过七天。空列表可撤下全部发布。
  信封字段 `payload` 与 `signature` 均为标准 Base64；签名覆盖 ASCII
  `DoctorateNext/lua-plugin-repository/v1`、一个 NUL 字节和载荷原始 UTF-8 字节，
  与公告签名域不同。客户端只信任本地指定的 32 字节 Ed25519 公钥。
- `GET /dtnext/plugins/repo/v1/objects/<sha256>` 仅下载当前有效索引列出的制品。
  版本记录包含 `id`、`version`、`sha256`、`bytes` 和可选 `dependencies`；依赖必须与包清单一致。
  制品是 Lua v1 包的固定 JSON 表示，不包含归档路径。服务端与客户端均校验长度和 SHA-256。
  两个端点支持 HEAD，不接受上传（405）；未列出的摘要返回 404，签名失效或文件不可用返回 503。
  客户端只用 HTTPS 或数字回环 HTTP，不跟随重定向。
- 发布：先用 `plugin-repo pack <目录> --output <临时文件>` 生成制品和版本记录，
  把记录放进索引的 `releases`，制品部署为 `objects/<sha256>.json`。
  使用 `plugin-repo sign <索引草稿> --private-key <私钥> --output <新签名文件>`，
  最后把签名文件原子替换到仓库根的 `index.json`。私钥不放到服务器；
  用已有 `plugin-keygen` 离线生成，可信渠道分发公钥。

```toml
[plugin_delivery]
public_key = "config/plugin-repo.pub"
repository = "data/plugin-repo"
# catalog = "data/plugin-notices.json"  # 只有同时使用声明式公告才需要
```

```powershell
il2cpp-bridge plugin-repo list --server https://dtnext.example --public-key .\repo.pub
il2cpp-bridge plugin-repo install local-clock --server https://dtnext.example --public-key .\repo.pub --store .\plugin-store
il2cpp-bridge plugin-repo update local-clock --server https://dtnext.example --public-key .\repo.pub --store .\plugin-store
il2cpp-bridge plugin-repo installed local-clock --store .\plugin-store
il2cpp-bridge plugin-reload local-clock --installed .\plugin-store
il2cpp-bridge plugin-unload local-clock
il2cpp-bridge plugin-repo uninstall local-clock --store .\plugin-store
```

安装和更新会从同一签名仓库递归解析并下载精确版本的依赖。已安装且匹配的依赖直接复用；更新会一起升级所需依赖，但不会降级、更换发布者或隐式更新其他依赖方。出现缺包、版本冲突或循环时不写入安装状态。

自动拉取的包标记为依赖（`explicit: false`）。更新或卸载后，不再被任何主动安装的插件使用的自动依赖会一并清理；共享依赖和主动安装的包会保留。对自动依赖执行 `install` 可将其标记为主动安装而不改变版本。卸载仍被使用的包默认拒绝；确认要移除直接和间接依赖方时，显式加 `--cascade`。

整批制品验证完成后才一次性提交本地状态。旧版逐包记录在首次成功写入时自动导入，作为主动安装的包保留；原文件留作备份，新版以 `.dtnext-plugin-state.json` 为准。迁移后不要用旧版 CLI 操作同一个目录。磁盘操作不变更游戏里已运行的实例。

新安装和更新默认选索引中数值最高的版本；可传 `--version` 精确指定。
安装和更新按发布者核对本机已安装包记录的索引代数，拒绝更早的索引或同代不同内容。
代数只保留在当前已安装的包中；索引下架不会自动删除本机文件。
已安装记录是可检查的本机 JSON；签名验证发布者和完整性，不保证代码可信，审阅后再显式加载。

### 发布服务端声明式插件

1. 在操作者私有目录生成 Ed25519 密钥；只给服务器和客户端分发 **32 字节公钥**，从可信渠道另行交付并核对。绝不能提交或下发私钥。

   ```powershell
   il2cpp-bridge plugin-keygen --private-key private/catalog.pk8 --public-key config/catalog.pub
   ```

2. 写公告 JSON，`generation` 每次递增，`expires_at` 为未来七天内的 Unix 秒。空的 `plugins` 数组表示下架全部公告。

   ```json
   {
     "format": 1, "generation": 1, "expires_at": 0,
     "plugins": [
       {"kind": "notice", "id": "maintenance", "title": "维护通知", "lines": ["今晚 22:00 例行维护。"]}
     ]
   }
   ```

   将示例的 `0` 换成实际过期时间，离线签名到新文件。启用服务器时用 `[plugin_delivery]` 配置公钥和签名文件：

   ```powershell
   il2cpp-bridge plugin-sign --input notice.json --private-key private/catalog.pk8 --output data/resource-cache/plugins.signed.next.json
   ```

   ```toml
   [plugin_delivery]
   catalog = "data/resource-cache/plugins.signed.json"
   public_key = "config/catalog.pub"
   ```

   首次启动前将已签名文件放到 `catalog`，更新时先生成新文件，再在同一目录用原子替换发布。签名无效、过期或文件缺失的更新不下发；端点为 `GET /dtnext/plugins/v1/catalog`。

3. 在客户端显式同步，生产地址用 HTTPS，只允许数字回环地址用明文 HTTP：

   ```powershell
   il2cpp-bridge plugin-sync --server http://127.0.0.1:8443 --public-key config/catalog.pub
   ```

   已安装的公告会在过期后隐藏。客户端拒绝旧代次、同代次不同内容及同会话的发布者替换；变更信任公钥须重启客户端并显式用新公钥同步。客户端不跟随重定向，不向资源服发送任何游戏登录凭据。

