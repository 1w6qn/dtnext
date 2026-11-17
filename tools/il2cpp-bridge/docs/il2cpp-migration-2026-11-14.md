# TypeScript IL2CPP 功能迁移到 PC 插件体系

参考：D:/develop/DoctorateTs/reference/main.ts（2206 行）。目标：官方 PC 2.7.91 / Windows x64。
迁移在现有原生桥和 xLua 插件管理器内实现，继续保留游戏方法的原始调用。

## 功能对应

| 参考功能 | 当前实现 | 默认 |
| --- | --- | --- |
| FPS120 / MiscHook | frame-rate：30–360 FPS，120 为初始选项；可单独关闭 VSync | 关闭 |
| TASHook / ShowBattleTimeInfo | battle-tools：时间与 Tick HUD，单/双渲染帧、按住/松开 X 运行、3×/16× | 关闭；两项额外倍速也关闭 |
| EnemyHUD | enemy-inspector：PC 鼠标选敌、属性、攻击对象、青色标记与路线预览 | 关闭 |
| BattleTruth | battle-truth：事件、种子/编队、可选单位快照、battleFinish 汇总，异步 JSONL | 关闭；快照也关闭 |
| PPHook | postprocess：当前 PostProcessVolume 的 HGMobileBloom 强度/阈值；没有时创建自有设置 | 关闭 |
| LogHook | 沿用 unity-log，可管理日志级别和停用；原生入口先过滤 | 开启，警告/错误 |
| EnemyHpSliderHook | 沿用 enemy-hp，适配当前客户端的原生血条与克隆所有权 | 开启 |
| UIBaseHook / 字体 | 沿用现有管理器的游戏字体选择；战斗 HUD 复用已解析字体 | 按需创建 |
| 对象/字段/方法诊断 | 沿用桥现有 fields / read_field / invoke / capture_this / metadata CLI | 显式调用 |

好友精确时间插件保持原有行为。菜单改为按 catalog 分页，每页 6 项，不随切页重建 UI。
战斗文字使用独立 ScreenSpaceOverlay，raycastTarget=false；管理窗口原有点击阻挡继续保留。

## 键位与恢复

- C：退出当前辅助模式，恢复本插件接管前的速度/暂停状态。
- 1 / 2：进入单/双渲染帧模式，按 X 放行 1 / 2 个渲染帧后暂停。
- F：按住 X 时运行；R：松开 X 时运行；正常模式 X 切换暂停。
- 3 / 4：分别请求 3× / 16×，只在对应配置已允许时有效。
- Z + 鼠标左键：选择最近敌人；松开恢复自有高亮，信息保留 3 秒。
- F8：原有插件管理器显隐。

只读当前进程前台窗口的 Win32 输入，客户区坐标转换到 Unity Screen 坐标，适配 PC 的输入后端与 DPI。
失焦时停止按键控制；单步/按住运行失焦会暂停，不在后台继续运行。
单步以渲染帧计数，与旧脚本的行为一致，不承诺每步严格等于一个逻辑 Tick。

帧率、VSync、战斗速度、暂停、选敌颜色与后处理参数仅在当前值仍等于本插件最后写入值时恢复。
外部已修改的值保留。自有路线光标与 Bloom 设置在停用时回收。

## 原生回调与 ABI

位置：src/windows/lua.rs。

- 兼容原六参数 trace_hook。第七参 true 时把托管对象推成 xLua userdata。
- 通过 ObjectTranslatorPool.get_Instance / Find(L) 和精确 Push(IntPtr,Object) 重载转换；不伪造 userdata。
- 回调前四个参数仍对应 Win64 的四个 GP 参数位，实例 this 占一个。未捕获栈上传参。
- 回调第五参 capturedAtMs 是原生入口时的 UTC 毫秒。
- 字符串现场复制；引用对象用 GCHandle 保活。
- 1/2/4/8 字节按值结构体从寄存器复制，更大结构体从调用方临时区复制。
- 自定义 by-ref 值类型在入口装箱复制，之后不保存调用方的裸结构地址；当前 LogModifier 使用这一分支。
- 标量按实际位宽截断/符号扩展，枚举读取真实底层类型。
- 拒绝浮点 XMM 参数、隐藏大结构体返回缓冲区、值类型实例 this、裸指针与不支持的 by-ref 类型。
- 非 void 方法禁止关闭原方法，避免未定义返回寄存器值。
- 固定槽从 8 扩展到 32；保留旧槽身份、队列代际和所有权检查。

原有 UI/队列仍按约 33ms 调度。仅当至少一个插件确实需要逐帧处理时才调用 DTNEXT_EVERY_FRAME；
用 Unity Time.frameCount 去重，同帧多个 Canvas 回调不会多执行单步。没有活动帧插件时不采集战斗输入。
不替换 GlobalInitializerAndUpdater.Update，不截断游戏 Lua 定时器链。

## 采集格式与边界

默认输出：游戏 exe 同目录 dtnext-recordings/ark-battle-truth-进程号-时间戳.jsonl。
测试或开发可通过 DTNEXT_RECORDING_DIR 覆盖目录；Lua 无任意路径写入参数。

schemaVersion=2，不与旧脚本的同步 schemaVersion=1 混用：

- capturedAtMs：hook 入口时间；采样和收尾记录可能没有这一字段。
- observedTick / observedTime：队列消费时观察到的值，不能当作事件发生的精确逻辑 Tick。
- seq：当前记录流的顺序。
- meta / meta_update：阶段、种子、编队、版本与是否中途启用；捕获 StartGame 后可更新 partial=false。
- event：damage / heal / spawn / kill / leak / enemy_finish / skill_cast / char_finish / deploy / withdraw / skill_manual。
- tick：可选快照，单位数受 maxUnits 限制，达到上限标记 truncated。按渲染帧观察逻辑 Tick，不补造错过的状态。
- aggregate：仅 battleFinish 的 battleData.stats / completeTime / isCheat 与 hasEncryptedData 布尔值。
- end：关闭原因、Lua 写入失败计数、桥回调丢弃增量。

原生网络过滤先检查精确路径，只复制 /quest/battleStart 与 /quest/battleFinish 的请求体。
不写 URL、header、账户请求体或加密 data 内容。开始请求只保留 stageId / practice / replay / startTs。
OnDestroy 后保留最多 10 秒等待迟到的汇总；关闭、下一场或超时都会收尾。

后台线程写文件：队列 512 条，try_send 不阻塞 Unity；每 64 行、空闲 1 秒和关闭时 flush。
单行最多 256 KiB，单场最多 128 MiB。错误/队列丢弃可由 dtnext.record('status') 和插件状态查看。
满队列关闭在后台等待投递，避免停用时丢失关闭命令。Lua 运行时失效会请求关闭活动文件。
强杀进程仍可能没有 end；消费者应把没有结束记录、存在错误或丢弃的数据视为不完整。

## 未迁移范围

- Java/Android SDK、Bilibili 登录回调、原生签名、反沉迷及令牌持久化：旧 Android 平台逻辑，与当前 PC 登录体系不匹配。
- BestHTTP 代理/替换证书验证：未把修改网络信任行为接入插件；本次采集保持只读。
- RandomHook、CustomMapHook、dumpFlatBufferHook：参考 main 未安装的实验代码；含硬编码 Android 路径或重写随机数/关卡，不计为完成。
- 旧通用 Frida trace/dump 封装不逐字搬运；当前桥已经提供元数据、字段与调用入口，未新增“全场景无界 dump”按钮。

## 验证与部署

运行命令：

    cargo test -p il2cpp-bridge -- --test-threads=1
    cargo build -p il2cpp-bridge
    cargo fmt -p il2cpp-bridge -- --check

迁移完成时：68 项测试通过，0 失败、0 忽略；build 与 fmt --check 通过。
后续战斗功能已整合为一个入口，新增原生 UI 与血量定位修复；最新 72 项验证和部署状态
见 [战斗 UI 修复记录](battle-ui-2026-11-14.md)。以下哈希/部署描述保留为迁移阶段历史。
其中 30 项独立 IL2CPP/xLua 宿主测试完成于 41.40 秒。
构建 DLL SHA256：f49899791b6e31037eb7b4295ef29bb0f4e15536fc2ea4c0a9fad88015c82c96。

新增覆盖：Win64 DateTime/Decimal 按值复制、真实 by-ref Modifier 入口复制后修改原值并 GC、
12 个当前版本采集挂点安装/撤销、网络过滤先于队列、JSON 转义与浮点/数组解码、
帧模式/失焦/恢复、选敌/路线回收、Bloom 恢复、分页不分配新 UI、采集顺序与文件错误。
独立宿主不初始化 Unity 引擎；其测试夹具替换 CS 前需要预注册要转换的游戏类型 wrapper。

本次未终止正在运行的游戏，也未替换其已加载 DLL。当前运行进程仍是上一版。
新 DLL 构建在 target/debug/il2cpp_bridge.dll；退出游戏后按 loader/install.ps1 更新并重启。
原生 ABI 和 Lua 行为已做宿主/夹具验证；新增战斗 HUD 的实际场景视觉、倍速和路线效果仍需重启后真机验收。
既有插件管理器上一轮的性能数据见 plugin-manager-2026-11-14.md，本次不冒用为新插件的实测性能。
