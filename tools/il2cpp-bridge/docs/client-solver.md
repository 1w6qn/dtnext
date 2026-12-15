# 原生客户端 Lua 演习求解

指定方案使用[账号求解与演习复验流程](../../battle-solver/README.md#从账号求解到演习复验)，由 `battle-solver practice` 管理队伍、方案摘要、场次和证据。下文的 `start` 运行现场策略。两者的证据要求见[战斗求解器最终能力验收标准](../../battle-solver/acceptance.md#5-实机怎样证明交付方案有效)。

重新构建并在**隔离的本机测试客户端**使用新桥。在已同步的本机私服启用「战斗」插件，关闭 MAA、帧存档、战斗训练及随机序列修改。进入关卡前，使用 `il2cpp-bridge client-solver start --stage main_01-07 --difficulty 1`。可用 `--speed 2|4|8|16|32` 选择倍速，默认 `4`；加 `--skip-story` 允许原生跳过可跳过的剧情。进度和停止分别使用 `client-solver status`、`client-solver stop`。

批处理也可直接向桥的本地结构化自动化接口提交：

~~~json
{"op":"automation","name":"submit","args":[{"command":"client_solver_probe","params":{"action":"start","stage":"main_01-07","difficulty":1,"ticks":9000,"speed":4}}]}
~~~

`stage` 使用实际服务器 stageId，不是显示关卡号。任务转为 `armed` 后，由用户手动进入该关的普通单人演习。探针不会自动开战、设置三星、启用无敌或修改存档。用同一 command 的 `status` 获取状态及已记入原生日志的动作，`stop` 停止继续发动作（不会撤销游戏已经接收的指令）。外层 `automation/status` 只查询单次命令的回执，不代表战斗已结束。

求解与独立复验在推进时使用本局同一倍率，不降回 1 倍速。2× 使用游戏内原生档位；4× 至 32× 只调整已绑定的本机单人演习战斗时钟，不调整 Unity 全局时钟。暂停、剧情、停止和结束时交还仍由本任务占用的倍速设置，不覆盖别处改动。探针按主线程画面回调采样，报告未采样的 tick；高倍速的实际吞吐取决于客户端，也可能错过操作时机。可选的 `skipStory: true` 只在绑定本机演习后，遇到原生标记为可跳过的普通剧情时请求原生跳过；分支、教学、视频和不可跳过的剧情留给玩家，45 秒仍不结束会标记阻塞。`observed_finish` 只代表首次结算。首次获胜并出现 `canVerify=true` 时，立即使用 `il2cpp-bridge client-solver verify`（或 GUI「复验」）。等结算页显示再操作可能已错过原生实例，参见[现场策略轮询示例](../../battle-solver/README.md#在真实客户端运行现场策略)。同一场演习以新原生战斗实例重放，要求完整操作队列、原种子、所选倍速、无失步、队列清空，并核对胜负、评级、生命、击杀和漏怪。拒绝、未能观察到初始队列或结果偏离时不标记 `verified`。尚未验证所有资源版本或真实关卡；脚本也不自动认定“完美通关”。
