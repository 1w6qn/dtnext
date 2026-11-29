# 自研规程 AI：休整期训练

本目录是 DoctorateNext 自己的训练实验，不调用 `tools/stronghold-rl` 的环境、训练器或模型。Rust 环境加载规程 V3_1 内容包，在内存中用 `dtnext-rules` 推进经济和装备规则；Python 标准库实现线性 Q 学习、模型落盘与独立评估。不启动服务器、客户端或原生桥，不读写玩家档案。独立训练二进制需显式启用 Cargo 的 `stronghold-lab` 特性，正式服务的默认构建不包含它。

## 构建与运行

从仓库根目录运行，`$package` 指向含规程 V3_1 活动表的本地内容包目录：

```powershell
. ./scripts/env.ps1
cargo build --locked --offline --target-dir target/client-service-build -p dtnext-bin --features stronghold-lab --bin dtnext-stronghold-env
$envExe = './target/client-service-build/debug/dtnext-stronghold-env.exe'
$package = './tmp/autochess-implementation/socket-smoke/package' # 示例：本机规程验证包
python -B tools/stronghold-lab/train.py --env $envExe --package $package train --episodes 256 --eval-episodes 64 --seed 4139 --output tools/stronghold-lab/.work/prep-v1
python -B tools/stronghold-lab/train.py --env $envExe --package $package evaluate --model tools/stronghold-lab/.work/prep-v1/model.json --eval-episodes 64 --seed 4139 --output tools/stronghold-lab/.work/prep-v1-eval.json
```

训练输出 `model.json` 和 `evaluation.json`。模型保存内容包哈希、环境与训练器文件摘要、配置和权重。复评要求相同的环境和训练器；训练不会覆盖已有实验目录。每个种子下分别评估训练策略、买人优先规则策略和合法动作均匀随机策略，逐局结果均保存。训练和评估的环境种子使用互不相交的范围。

本机固定种子 4139 验证：训练 256 局，三个策略各在同一组 64 个留出种子上评估，平均分分别为训练策略 23.42、随机 19.45、买人优先 35.31。独立加载模型复评的 JSON 完全一致。这个结果只验证闭环与复现性，不代表学出的策略优于人工规则。

## 环境合约

子进程每行读写一个 JSON 对象。请求为 `{"op":"describe"}`、`{"op":"reset","seed":1}`、`{"op":"step","action":0}`。动作索引对应上次响应的 `actions`；非法索引和终局后的动作不会推进状态。成功响应为 `{"ok":true,"value":...}`。相同内容包、种子和操作顺序产生相同轨迹；`step` 给出 `reward`，终止后动作列表为空。Rust 环境在隔离状态上调用实际规则，只有通过校验的动作才会进入列表。

首个任务是 3 个连续休整期，固定 `mode_single_funny`、`band_amiya` 和合成招募阵容（常规可见的棋子，不使用账号持有情况）。开放招募、购装、刷新、升级、空槽装备和结束回合，每回合最多 16 个经营动作。尚不开放站位、售卖、冻结、替换装备及主动指令；不生成敌人或模拟战斗。

评估分数是实验目标：普通干员为 `3 + 等阶`，精锐乘 4，每件已装备道具加 2，每级调度中心（初始等级除外）加 3，单步奖励为分数变化。它**不是胜率或原生强度**。接下来应当先接入带真实敌人与波次的单局结算，再用实际战斗指标替代代理分数，而非先增大模型。
