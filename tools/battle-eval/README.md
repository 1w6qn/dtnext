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
