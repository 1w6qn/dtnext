# 战斗求解器原生评测 v1

只覆盖原生回放已支持的普通 1-7（V079）。不使用自写战斗模拟，不登录账号或提交线上结算。工具评判候选作业，不替候选搜索。

## 测评集

[1-7-v079.json](1-7-v079.json) 固定关卡、引擎/资源指纹、干员练度、种子和预算。分两组：

- **校准，2 例**：[参考满星作业和零行动战败对照](calibration.json)。仅保存编队和动作，不含账号、原录像 metadata 或原始实例 ID，不计入正式成绩。
- **正式回归，8 例**：常规编队满星 3 例、最多四人 2 例、禁用风笛 2 例、最多八步 1 例；后三组只要求通关。种子公开，因此这是固定回归集，不是盲测。受限样例不预设有解，结果不能代表全部关卡。

## 使用

~~~powershell
python tools/battle-eval/evaluate.py --split calibration --submission tools/battle-eval/calibration.json --validate-only --output tmp/eval-validation
python tools/battle-eval/evaluate.py --split calibration --submission tools/battle-eval/calibration.json --worker D:/path/to/isolated-v079-stage --output tmp/eval-calibration
python tools/battle-eval/evaluate.py --submission tmp/my-solver-plans.json --worker D:/path/to/isolated-v079-stage --output tmp/eval-run
~~~

默认跑正式组。输出目录须尚不存在，不能位于游戏或 staged worker 内。参考[原生回放准备说明](../il2cpp-bridge/worker/README.md)；目录存在不代表资源完整。若 worker 以低完整性启动，选它能写入的独立输出路径，例如真实用户目录下 AppData/LocalLow/Temp 的子目录，不降低隔离要求。

~~~json
{
  "schemaVersion": 1,
  "plans": {
    "full-1": {
      "squad": ["char_151_myrtle"],
      "actions": [
        {"at": 12, "type": "deploy", "charId": "char_151_myrtle", "row": 3, "col": 1, "direction": "right"},
        {"at": 25, "type": "skill", "charId": "char_151_myrtle"}
      ]
    }
  }
}
~~~

这是假定的提交示例，不是通关作业。坐标从 0 开始，时间为游戏内秒。支持 deploy、skill、retreat，以及关卡固定的 EMP 装置 device（charId 为 trap_002_emp）。格子、费用、技能和胜负仍由原生裁决。提交者不能伪造战报、换种子或改角色。maxSeconds 限制最后操作时间；maxTicks 是独立的原生战斗帧预算。

## 判分

- **passed / failed**：原生自然结束后按用例要求判定。满星要求三星、满血、41 击杀且零漏怪。
- **missing / invalid**：没有提交，或输入、编队、操作超出限制。
- **unavailable**：资源不符、worker 异常、运行超时或回放队列未消费，未取得可信原生结果；不当成游戏战败或通关。
- **accepted**：仅通过输入校验，未执行战斗。

report.json 记录各状态、覆盖率、已评用例通过率、证据路径和请求指纹。全组都有可信原生结果才给整组通过率，否则为 null。校准按预期正负结果判断退出码；正式组全过为 0，全部评完但未全过为 1，错误或覆盖不全为 2。


## 广覆盖关卡目录

v079-stage-catalog.json 收录 **1,201 个不同关卡**，只提交关卡身份、输入指纹、分组和原生证据状态，不把参考录像、账号标识或原生战报提交进仓库。

- 557 关在原有原生批次中自然结束，并与原录像的结果相符。默认 matched 组选这些，优先用来测求解器。
- 37 关有可信原生结束证据，但与原录像结果不同，不进默认组。
- 589 关此前启动后受阻，17 关未通过批次校验，1 关不在该批次内。可用 all 组排查，不能把收录视为原生验证通过。

历史回放证据只证明对应场景曾跑过，不是新候选的成绩；这台机器之前的批跑 worker 目录也可能不再存在。新评测仍要求具有对应 scene-catalog.json 条目、隔离证据及完整资源的实验级 worker。缺场景、资源和运行中断保持 unavailable；不自动寻找其他引擎。要求传入本地已准备且指纹匹配的 requests 目录。导出的问题只包含阵容、随机种子、关卡和固定附加规则，不包含参考动作或结果。

~~~powershell
python tools/battle-eval/corpus.py run --requests D:/local/native-batch/requests --stage a001_01 --export-problems --output tmp/a001-problem.json
python tools/battle-eval/corpus.py run --requests D:/local/native-batch/requests --stage a001_01 --submission tmp/a001-plans.json --worker D:/path/to/multi-stage-worker --output tmp/a001-evaluated
~~~

广覆盖提交为 schemaVersion: 1，plans 按 stageId 映射到原生操作数组，每项为 timestamp、op、direction、pos（row/col）、signiture（uniqueId/charId）；只允许替换操作，不可换编队、资源、种子或固定规则。兼容的原生位置、角色与装置是否合法由 worker 裁决。默认按通关评分；满星和限操作对照仍用 1-7 专项集。用 --stage 多选或者 --limit 小批运行；不指定时覆盖所选组的全部关卡。

## 原生 worker 的资源诊断与并行

一个 worker 进程在单一隔离舞台里跑且用原生固定步长。无需在客户端上调 timeScale；客户端加速保留给需要 UI 或无离线适配的本地模式，不能替代批量判分。

- 多传几个 --worker 目录即可并行（最多 6 个），每个目录一次最多跑一关。批跑器先按 scene-catalog.json 的关卡及原生 LevelId 选舞台，没有对应场景的用例直接记 unavailable。不同进程不要同时使用同一个 staged worker。
- --batch-ticks 调整每多少原生帧让出 Unity 主线程，合法范围 1–240，默认 120；不改变游戏帧长、随机种子或原生结束条件。报告新增 workerSlots、batchElapsedSeconds。
- 多关卡离线回放按 Journal 长度和最后一条操作分配固定帧与墙钟预算。最长 108,000 原生帧（约 60 分钟战斗时间）和 420 秒实时时间；超过 120 秒须用新版 worker 重新准备隔离台架。超限仍不评分；replayBudget.reason 区分 tick-limit、worker-timeout、parent-timeout 和 log-limit；长局 Unity 日志限 64 MiB，仍检查异常和资源错误。普通 1-7 的默认预算不变。
- 若日志发现某个 AssetBundle 确实缺失，先可用 --inspect 查具体文件。补资源工具只允许同一个游戏资源索引里登记的缺失包，从本机资源按官方索引校验后复制到新舞台，保留复制后的低完整性；不写原舞台，不覆盖已有包。没有对应资源版本或发生不明确的崩溃时，不会把失败伪装成通过。

回放失败时，结果中的 resourceFailure 给出第一条资源错误及其行号；完整 Unity 日志仍保留。补包工具可读取不超过 64 MiB 的保留日志。

~~~powershell
python tools/il2cpp-bridge/worker/repair-assets.py --stage D:/isolated-v079 --unity-log D:/evidence/native/probe/native-report.unity.log --inspect
python tools/il2cpp-bridge/worker/repair-assets.py --stage D:/isolated-v079 --unity-log D:/evidence/native/probe/native-report.unity.log --output D:/isolated-v079-fixed
~~~

可重复提供 --unity-log 汇总同一舞台的缺失包。若原版资源不在安装目录，可用 --resource-root 提供具有完全相同 hot_update_list.json 的本地 AB/Windows 目录。

### 原生 UI 位置初始化

多关卡回放会在原生战斗牌组加载后才启动场景自己的 UILoader；等待真实 UI、语音和结算面板就绪，再补发它们错过的原生初始化事件。开战前直接核验原生 CARD 位置。等待超时或原生对象仍缺失时终止，仍然保留原生异常、回放队列、局时和输出校验，不用占位坐标或屏蔽异常。

A001 回归使用同一 V079 资源舞台与原录像输入。a001_03 在未初始化 UI 的旧版中稳定复现 GetPredefinedLocationPosition 空引用；启用修复后自然结束、零漏怪。普通 1-7 也在同一份待提交版上复验。修复不替代关卡资源准备。

### 原生代理指挥（不计分）

已有原始 Journal 时，可通过隔离 worker 查看自然代理结算：

~~~powershell
python tools/il2cpp-bridge/worker/simulate-replay.py --stage D:/isolated-v079 --request D:/replay-request.json --output D:/evidence/native-auto-deploy --experimental --presentation-profile minimal --native-auto-deploy
~~~

使用客户端的 LoadAutoReplayGame 和原生重试，不改指令、时间戳或种子。真正结束时返回 auto-deploy-finished，保留原生胜负和统计、结算时队列、首次操作不同步和首次低于存档生命值的原生帧。该模式的 scoreEligible 始终为 false；严格评测仍要求队列清空。离线不渲染代理提示、不提交服务器结算，超预算或引擎异常不会写出战报。

### 指定 tick 后不再操作的原生预测

对同一份已准备好的原生 Journal，可先观察再预测（命令在独立 worker 上运行）：

~~~powershell
python tools/il2cpp-bridge/worker/simulate-replay.py --stage D:/isolated-v079 --request D:/replay-request.json --output D:/evidence/observe --experimental --presentation-profile minimal --observe-at-tick 2000
python tools/il2cpp-bridge/worker/simulate-replay.py --stage D:/isolated-v079 --request D:/replay-request.json --output D:/evidence/predict --experimental --presentation-profile minimal --predict-from-tick 2000 --checkpoint-proof D:/evidence/observe/result.json
~~~

观察在目标原生帧停下，不结算。预测只保留已执行的操作前缀，同一阶段与引擎下从开局在隔离进程重建；到目标帧后没有后续玩家输入，直到原生胜负。凭证核对已执行操作数、血量、费用、击杀、漏怪和完整有效随机流；不一致或前缀操作未消费时拒绝给出预测。没有凭证时可直接指定 tick，以原始操作时间戳选前缀，结果明确标记未与独立观察核对。这个功能不复制正在运行中的客户端内存，不修改原局，不作为正式评测或服务器结算。

回溯检查点：--rewind-to-tick 是 --observe-at-tick 的别名。--rewind-to-operation N 按原始录像的 1 起始操作序号定位，返回原生操作队列实际消费该操作的 tick 和该 tick 同批操作序号范围。状态取整帧完成时，不能停在同帧两条操作之间。把生成的 result.json 交给 --checkpoint-proof，即可用解析出的 tick 做后续预测。回溯只在隔离进程重建，不倒退正在进行的游戏。

### 集成战略（普通原生战斗，实验支持）

使用同一局的 --request 和 --roguelike-context 文件执行 --observe-at-tick（或按操作回溯），再把检查点交给 --predict-from-tick / --checkpoint-proof。需要按原生主题表的 stageId / levelId 准备同版本场景与主题 AssetBundle；普通关卡的场景清单不能自动包括集成战略。

开局文件为 UTF-8 JSON：schemaVersion=1、requestSha256（准备后请求文件的 SHA256）、resolvedLevelId、gameMode="ROGUELIKE"、nativeInput。nativeInput 是客户端生效的 Torappu.Battle.Roguelike.RoguelikeInput，包含 hp / maxHp / shield、按原序的 outerBuffs / relicBuffs / extraBuffs 与 meta；不是服务端结算里的 rlv2Data 或录像 Journal。使用同局开局时的原生输入，不为缺失的藏品、天气、临时招募、骰子或宝箱填默认值。检查点绑定该输入的 SHA256，改变效果内容、顺序或血量都拒绝预测。暂不支持特殊对决、续战快照或替换关卡；输出仅为这场战斗的原生预测，不结算整轮探索的生命、护盾或奖励。
