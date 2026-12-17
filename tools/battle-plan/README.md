# DTNext 离线战斗规划器

给定本地资源、关卡和可用干员，输出一份按帧排列的部署与技能表。可用一条命令解静态图、按毫秒预算求当前最优，也可以让进程常驻，逐帧接收新观测。没有服务端、登录、联网或客户端控制依赖，不写入游戏目录、资源或存档。

**先看 `quality` 和 `warnings`。** `perfect` 只代表在当前离散格点模型内全歼、零漏敌。`client_verified` 恒为 `false`。即使没有额外关卡警告，也不等价于真实客户端验收、帧级复刻或全局最优。

## 一分钟上手

**桌面**：按 `Ctrl+K` 搜「战斗规划」。首次用「所选存档」，先打开存档并刷新；快照不全或档位变化时不会偷偷换成满级池。也可选「导入名单」或「满配试算」。后者会在已有匹配快照时列出缺员，不把试算当成自有阵容。

- 选资源、关卡和预算后点「生成部署图」。第一份可行解复演通过就返回。部分解只供诊断：首漏显示精确帧、当时费用、剩余部署位和建议。没有有效事件则不推断。
- 用「上一步 / 下一步」定位，点部署格、方向或「换人」，也可将部署/开技前后移动 1 帧或 30 帧。费用、地形和技能冲突不通过复演就不替换原方案。需要保留开局时用「锁到这一步续算」。
- 同次会话显示一份主解及至多一份改稿，不自动把改稿改成主解。「继续搜索」先复验同关卡、同资源、同阵容的已有结果，再换种子搜索。暂停在候选边界生效，只保留已复验的最好结果；续算不是逐指令恢复搜索进程。硬取消仍可能丢弃本轮结果。
- 对比时优先看模型战果，再选「更易手操」（间隔不足一秒的连按次数、总操作）、「更少干员」（人数、总操作）或「更低练度」（精英阶段和、等级和）。这些是比较指标，不是最低练度或最优性证明。
- 「去演习核对」只接受本机所选档的普通或突袭单人方案。按[客户端演习](../il2cpp-bridge/docs/client-solver.md)准备本机私服、游戏及插件，在对应关卡的演习编队页选择同一队伍。点「复演并核对阵容」后，需手动确认「按原方案等待演习」并自行进入演习。不会自动开战或代改队伍。分歧按步骤回到部署图；只有原生复演回执匹配并达到目标才称原生验证，磁盘版本核对不等于客户端内存资源证明。

**默认关卡**：不带子命令运行等价于 `solve --stage H8-4`。单关命令可省略 `--stage`，但读取方案库时仍要明确指定关卡。H8-4（`hard_08-04`）含保护目标；现有模型会显示基础地形，返回 `unsupported` 和 `protected_or_unharmful_target`，不生成方案或自动改跑其他关卡。下面用显式指定的 1-7 演示生成和复验。

**命令行**：在主仓库根目录用 PowerShell 7，复用主工作区的工具链与构建目录。已有本地依赖时可加 `--offline`。

```powershell
. ./scripts/env.ps1
cargo build --locked -p dtnext-planner --bin dtnext-planner
$p = Join-Path $PWD 'target/debug/dtnext-planner.exe'
$resource = @('--resources','data/resources','--cache','data/resource-cache/bundles')
# 缓存覆盖不足时，可加同版本本机游戏安装目录：
# $resource += @('--game','D:/Games/Arknights')
& $p @resource solve                 # 默认 H8-4
& $p @resource catalog
& $p @resource solve --stage 1-7 --compact --sheet --out tmp/first.json
& $p @resource verify --plan tmp/first.json
& $p @resource margin --plan tmp/first.json --frames 60
```

- 默认取当前发布；`--release` 接完整发布 ID。`catalog --prefix main_` 查看关卡，`catalog --operators` 查看可用干员和排除原因。`--stage` 优先精确 stageId，其次唯一普通难度关卡代码。突袭、复刻或同码冲突请传完整 ID，包含 `#` 的 ID 在 Shell 里加引号。
- `inspect --stage 1-7` 查看地图、敌人、波次、费用和当前局面；`show --plan tmp/first.json` 会重新验算并打印操作表。地图从上到下绘制，坐标 `(row,col)` 原点在**左下**，从 0 开始。方向为 `right/up/left/down`，30 帧/秒。
- `--compact` 尝试删部署，再分组删技能。每次删减必须重新通过完整复验；不承诺动作数最少。`margin` 测试将所有后续动作整体延迟 1…N 帧，又逐个动作边界模拟停顿 N 帧。超过 512 个边界时均匀抽样，检查 `all_boundaries_tested`。输入范围 1–180 帧，只用于模型零漏敌方案。
- `--out` 用同目录临时文件、刷盘和硬链接发布，要求父目录已存在且文件系统支持硬链接；不会覆盖原文件。重跑时换新文件名。省略 `--sheet` 可直接读 JSON；重放以 `plan` 为准，`guide` 仅作显示。

## 自有阵容与临场调整

**命令行的两种试算池**：同时省略 `--roster` 和 `--maxed` 时沿用基础池（最高精英阶段、满级基础属性、可识别的一技能 7 级）。显式 `--maxed` 才与桌面「满配试算」相同：按当前内容包生成可获得的干员，精英阶段、等级、潜能、信赖点和一技能取各自上限。常规模组按 `CharEquipOrder` 最小、ID 升序选一个可用分支并升满，不叠加分支或使用特殊模组。此配置不是所有技能或模组组合的搜索。用 `--maxed catalog --operators` 核对入模与排除项；复演或单步编辑必须沿用同一模式。`--maxed` 和 `--roster` 互斥，试算不能封存到演习。

**自有阵容**：指定 `--roster file.json` 可传下列格式，或仅含 `troop.chars` / `user.troop.chars` 的脱敏本地快照。快照读取 `charId/evolvePhase/level/mainSkillLvl/defaultSkillIndex` 和所选技能的 `unlock/specializeLevel`；`defaultSkillIndex` 从零计数，`-1` 为关闭。存档里有 `potentialRank`、`currentEquip`、`equip[id].level` 时按实绑定，支持的固定潜能与当前等级模组属性按所选内容包读取。有 `favorPoint` 时按本版 `favor_table` 匹配战斗档位，再从干员的 `FavorKeyFrames` 取生命、攻击和防御加成；上限取末帧，中间值采用线性插值取整估算，不宣称逐点等同客户端（[信赖值 r430483](../../docs/kb/index.md#progression)）。手写 `operators` 可传 `potential_rank`（0–5）、`favor_points`（整点，不是百分比）和 `module:{id,level}`。不模拟未支持的模组特效和天赋，不推断再部署缩短。不要传含账号凭据的整个存档。

手写 `operators` 中，`skill` 从 1 开始（省略用 S1），`skill_level` 1–7 为通用等级、8–10 对应专精 1–3；不指定技能槽时，`skill_level` 省略或 0 表示关闭。根据资源中的解锁门槛核验所选槽位和培养等级。技能语义不能可靠模拟时，保留普通攻击、标注 `selected_skill_not_simulated`，不会替换成别的技能。不支持的职业分支记入 `catalog --operators` 的 `omitted`。

```json
{"operators":[{"id":"char_347_jaksel","phase":2,"level":70,"skill_level":7},{"id":"char_002_amiya","phase":2,"level":80,"skill_level":7}]}
```

```powershell
& $p @resource solve --stage 3-8 --budget-ms 30 --attempts 512
& $p @resource checkpoint --plan tmp/first.json --tick 6 --out tmp/frame.json
& $p @resource inspect --stage 1-7 --observation tmp/frame.json
& $p @resource solve --stage 1-7 --observation tmp/frame.json --budget-ms 16
```

`checkpoint` 先验证原计划，再把截至该帧的操作并入不可改写的前缀。校正不会随下一帧漂移，会保留原始时间和旧校正。重规划只返回未来动作，不重复执行前缀。生成的快照含 `identity`，绑定关卡、分支、资源发布和阵容；不匹配会拒绝。手写观测可省略它。精确匹配已验证计划的执行前缀时，优先复验其余动作，防止多余的晚部署。

| 观测字段 | 含义 |
| --- | --- |
| `tick` | 已结算的当前帧，默认 0，不能在战斗结束后 |
| `committed` | 已部署数组，元素 `{tick,operator,row,col,facing}`，严格递增 |
| `skills` | 已开技能数组，元素 `{tick,operator}`，严格递增，不能与部署同帧 |
| `dp`、`operator_hp`、`enemy_hp` | 可选的当帧费用与血量校正。键分别为在场干员 ID 或存活敌人的出现序号（按波次、片段、动作、同批序号，在时间排序前编号）；查看 `inspect.observed`。血量必须为正且不超过上限 |
| `history` | 早于当前帧、严格递增的 `{tick,dp?,operator_hp?,enemy_hp?}` 校正，最多 1024 条 |
| `disabled`、`blocked_tiles` | 当前不可再选择的干员 ID 数组、不可再部署的 `[[row,col],...]`。不能重复、占用已部署格或重复禁用已用干员 |

未给字段用默认值，未知观测字段、无效坐标、重复部署、费用不足、超编或错误时序会被拒绝。空的中间观察时刻只推进连续量，不额外触发攻击、治疗或事件戳。

## 单步复演与回看

```powershell
# 第一个可行解；资源参数见上。文件名都须未使用，示例编号以自己的报告为准。
& $p @resource --roster tmp/roster.json solve --stage 1-7 --review --first-clear --out tmp/a.json
& $p @resource --roster tmp/roster.json adjust --plan tmp/a.json --deploy 1 --facing up --out tmp/b.json
& $p @resource --roster tmp/roster.json adjust --plan tmp/a.json --skill 1 --tick 850 --out tmp/c.json
& $p @resource --roster tmp/roster.json solve --stage 1-7 --resume-plan tmp/a.json --seed 2 --review
& $p @resource --roster tmp/roster.json solve --stage 1-7 --lock-plan tmp/a.json --lock-through 60 --review
```

`adjust` 使用从 1 开始的第几次部署或开技（不计已锁定开局）。`--row` 与 `--col` 成对；`--facing` 只接受 `up/down/left/right`；`--operator` 更换这一名干员并重验其后续开技，不搜索其他动作。`--review` 在候选搜索计时之外追加复演，单列 `review.elapsed_us`、换人候选、部署前费用和首漏资源；不靠终局数值倒推。设置 `--pause-file <新路径>` 后，在该处新建空文件即可请求暂停，再启动需使用新路径。命令不会删除标记。

`verify --plan ... --practice` 只生成演习输入，不控制游戏。仅可用所选档的脱敏 `troop.chars` 快照，键为实例号，需包含信赖点、技能 ID 与模组等级。请勿公开快照、演习输入或录像。

**回放页**可读本机 Journal、动作记录、离线报告和内置录制器生成的单路 15 FPS 无声 MJPEG AVI。事件轴仅按已记录的时间跳转，不按当前资源猜地图或补全倒地、漏怪；只有首个事件的来源只显示首个事件。导出的事件 JSON 可重新打开，不含原始存档或原始日志全文。AVI 支持逐帧移动、标记首尾帧（含端点）和估算大小，按原 JPEG 帧无损导出片段或整局。只有事件的 JSON 不能导出实机画面，只有视频的 AVI 不推断战斗事件。副本另存到独立报告目录，原文件只读。

### 2026-12-17 离线验收范围（51–60）

Windows，PC 2.8.01，资源 `26-12-04-09-50-50-85827892`，发布 `1fbafbc19d1d711ddb0552c581fea8982eb326fbe68d7a24915000a1f205e4e6`。用本机关卡缓存、合成阵容和新建输出目录。未读取实际玩家进度，未启动游戏。以下数字用于复核该版本，不是实时性能承诺。

基准：`troop.chars` 实例 101 杰克（`char_347_jaksel`，精二 70，`skchr_jaksel_1`），102 阿米娅（`char_002_amiya`，精二 80，`skcom_magic_rage[3]`）；均潜能升级数 0、信赖点 25570、无模组、默认技能索引 0、主技能等级 7、已解锁且未专精。运行上方 `solve --stage 1-7 --review --first-clear` 加 `--compact --attempts 24 --budget-ms 400`。第 1 次模型复验 41/41、零漏、零倒地。动作以帧为准。

| 项目 | 本次实际核对 | 尚未验证 |
| --- | --- | --- |
| 51 自有阵容与试算 | 基准费用 9/20。改为两人潜能升级数 5、杰克三级模组且信赖 0、阿米娅初始模组，费用降到 7/18，第二步 570→450 帧。显式 `--maxed` 入模 260 人、另列出 181 人排除原因；226 人配常规模组，均按本版信赖上限。与 `--roster` 并用被拒绝。 | 真实档位切换、缺员标记和全部特殊模组效果。 |
| 52 关卡不替换 | 默认 H8-4 返回 15×8 地形、保护目标不支持、0 次尝试；主动指定 1-7 才产生上方结果。 | 真机保护目标存活判定。 |
| 53 点格与费用 | 第 570 帧可用 20 费，提前 1/30 帧均只有 19 费，(3,1) 已占用。`--deploy 2 --tick 569` 拒绝，原稿哈希不变且没有新文件。 | 真窗口点格、方向按钮与错误提示的显示。 |
| 54 首解、暂停、续算 | 有漏稿 `--resume-plan` 搭配 `--first-clear` 第 1 次即返回；改为种子 1 继续搜索，第 2 次零漏。`--lock-through 1` 保留杰克首步。另用 9 人精零 1 级阵容，850 ms 预算内中途写入暂停标记，样本在第 1821 次停下并保留已复验有漏解；启动前已有标记则 0 次、空方案。 | 真窗口暂停、跨进程强制中断恢复。 |
| 55 首漏诊断 | 基准稿 `--deploy 2 --facing down` 变成 37/41，首漏第 3180 帧（106 秒），87 费、6 空位，建议改朝向或提前开技。两人精零 1 级耗尽候选时仅为 `partial`，不计通过。 | 原生漏怪时刻与费用。 |
| 56 主解与比较 | 同版本、同池下保留主解和一份改稿，按战果和所选指标排序的界面逻辑已接入；CLI 生成同一身份的两份稿件。 | 真窗口切换三个比较指标、采纳与撤回。 |
| 57 演习核对 | 基准运行 `verify --practice`，核对 PC/资源版本、关卡、实例、信赖、技能和动作。只封存，`client_verified=false`。 | 编队页原生核对、手动开战、分歧定位和结算页独立复演。 |
| 58 录像时间轴 | 直接调用事件解析：仿 Journal 的部署、开技、倒地、漏怪按时间排序；1 条缺时间单列。合成 AVI 定位 600 ms 对应零基第 9 帧。 | 真实录像、真窗口跳转与播放节奏。 |
| 59 分开导出 | 直接调用项目读写模块：48×32、15 FPS、17 帧无声样本整局 12036 B，与原件 SHA-256 相同；4–10 帧 5090 B，单帧 926 B，体积均符合预估且重开可解码。双流头、损坏帧被拒，原件未变。事件 JSON 399 B，重开保留 4 条及 1 条遗漏计数。 | 真窗口导出与故障弹窗；其他封装、音轨不支持。 |
| 60 单步比较 | `--maxed` 下 `--deploy 1 --operator char_347_jaksel` 把贝洛内换成杰克，搜索 0 次，第二步可用费用 13→15，仍零漏。上方单步改向则漏敌 0→4。 | 真窗口对比和手动改开技帧。 |

## 预算与流式规划

`solve` 的 `--budget-ms` 从关卡准备前计时，含路径、布阵、已提交前缀、搜索与计划复验，不含进程启动、目录载入（另报 `catalog_us`）、读取可选输入文件、输出和操作表的额外复验。默认无墙钟预算，但有 `--attempts 128` 上限、`--seed 0`，首份过验的零漏方案即停。相同发布、输入、程序和尝试上限，不加时限便于复现。深搜可设 `--attempts 4096`：每 512 个候选切换一次局部优化目标，从击杀数量、第一处漏敌的时刻与剩余生命、剩余耐久等角度搜索不同开局。全局榜只采纳真正通过复验的改进。

持续规划应改用 `stream`，等 `ready` 后每行发送一条 UTF-8 JSON。先前观测可作启发，不能直接成为新结果。

```powershell
@(
  '{"revision":1,"budget_ms":16,"observation":{"tick":0}}',
  '{"revision":2,"budget_ms":16,"observation":{"tick":2,"dp":12,"blocked_tiles":[[3,1]]}}'
) | & $p @resource stream --stage 1-7
```

1. `revision` 用严格递增的正整数。新请求 `accepted` 后旧候选立即作废。消费者也应按修订号过滤，仅采纳最新 `result`；中间改进可合并，`stop:null` 不是终态。末条输入未换行也可在 EOF 处理，EOF 等待最后一条完成。
2. `{"cancel":2}` 取消当前修订，`{"quit":true}` 主动中断并退出。陈旧版本、格式错误、超过 1 MiB 的行等返回 `error`，后续可继续。若处理新观测时已耗尽预算，发 `accepted` 再发空的 `deadline`，不得沿用上一版。
3. `quality:perfect` 为模型零漏；`cleared` 为仍有生命但漏敌；`partial` 只供诊断。`plan:null` 表示没有及时通过复验的候选。`stop:deadline` 可保留本轮已通过复验的最佳结果；`exhausted` 是达到搜索上限，不是无解证明；`unsupported` 见 `reason`。
4. 单次流式预算 1–86400000 ms，从解析该行前起算，预留 `min(预算/4,400µs)`。I/O、系统调度和抢占会影响端到端耗时；属于协作式时限，不是硬实时保证。用 `stream/Measure-Stream.ps1` 同时测管道、首次过验和控制器时间，`-TickSpan 1` 可测相同局面热启动。

```powershell
pwsh -NoProfile -File tools/battle-plan/stream/Measure-Stream.ps1 -Planner $p -Stage 3-8 -Resources data/resources -Cache data/resource-cache/bundles -Warmup 1 -WarmupBudgetMs 100 -BudgetMs 5 -Samples 200 -TickSpan 1
```

原生集成：`Catalog::open(Settings { ... })` 读取一次，`prepare` 或 `prepare_variant` 的 `Arc<Prepared>` 可共享。`Prepared::plan(obs, options, &budget, callback)` 每次改进同步回调，回调应非阻塞。`rolling()` 返回常驻流；用同一个 `Budget` 调用 `Job::new` 并 `submit`，按 `wait` / `is_current` 检查修订。连续输入用 `RollingInput::new(prepared)` 的 `job`：缓存最近一个已验证时刻，只在历史校正和已执行操作完整匹配时，从这里推演新前缀；回退、早期改动自动从开局计算，绝不免去未来动作的逐条复验。独立的 `stream/` crate 只用标准库，可单独复用；其 `plan-stream-bench` 是合成负载，不代表关卡表现。

## 显式随机分支

普通求解遇到可见随机组返回 `random_spawn_group`，绝不默认全出、全跳或只取最容易的选项。`--rogue` 额外索引集成战略主题表，只推演资源给出的基础局面，不引入某次探索的藏品、难度、局外加成或随机数。

```powershell
& $p @resource --rogue variants --stage ro1_n_1_1
& $p @resource --rogue solve --stage ro1_n_1_1 --variant 0 --sheet
& $p @resource --rogue robust --stage ro1_n_1_1 --rounds 12 --out tmp/across.json
& $p @resource --rogue verify --plan tmp/across.json --all-variants
```

- `variants` 给出按波次、片段、组名排序的各组选项、权重、时刻、路线和同包动作。每组假定选一项，组内保留资源顺序、空项与零权重项；同一个片段内的关联包联动。选项下标为 `floor(variant/stride) % options.length`，从 0 开始。重复包锚点、无锚包或不支持的随机动作会被拒绝。`inspect`、`solve`、`stream` 都支持固定 `--variant`。
- `robust` 从一个分支求解，再将**完全相同**的部署、朝向和技能时间戳送入其他分支，先探测各组首尾变化与已有反例，再穷举其余组合。若较短的分支在计划末尾执行前已结束，尝试裁去多余动作后从头复验所有分支；不容许跳过未执行的操作。失败分支作为下一轮搜索起点。跨分支、跨轮共享同一 `--budget-ms`。最多枚举 4096 种组合；中途失败、超时或无法完整验证时不会冒充通用解。`--attempts` 为每轮候选上限。
- 普通 `verify` 只检查计划绑定的分支。`verify --all-variants` 从原始数据重新穷举，不信任之前的证书，限无前缀、无校正的新局。失败时同时返回反例和非零退出码。`digest` 覆盖每一个分支的完整终局。此处不推断游戏内的选取概率、刷新规则、随机种子或装置逻辑；即使所有组合都通过，也只证明这个假设模型内的鲁棒性。

## 扫关、断点与结果解释

```powershell
& $p @resource sweep --prefix main_ --jobs 4 --attempts 2048 --detail --out-dir tmp/main-plans
& $p @resource --rogue sweep --prefix= --jobs 4 --budget-ms 250 --robust-rounds 4 --detail --out-dir tmp/all-plans
# 已有方案直接按关卡取用，不必手动寻找带哈希的文件名：
& $p @resource show --library tmp/main-plans --stage 1-7
& $p @resource margin --library tmp/main-plans --stage 1-7 --frames 6
& $p @resource --rogue verify --library tmp/all-plans --stage ro1_n_1_1 --all-variants
```

`verify`、`show`、`margin`、`checkpoint` 接受两种互斥输入：`--plan 文件`，或者 `--library 方案库目录 --stage 关卡`。后者按关卡 ID、模型、资源发布、内容包和阵容精确查找，找不到会报错，不会降级到其他版本；取出后仍要严格复演。用自选阵容扫关时，读取也要带相同的 `--roster`。单份展示、迟按分析和观测前缀只对应计划绑定的那条分支；要复验全部假设组合请用 `verify --all-variants`。

`--robust-rounds` 默认 0。给正数时，扫关遇到随机组会在原关卡截止时间内追加最多这么多轮跨分支搜索；续跑时也重新穷举，只有完整复验证书才会计入 `all_branch_perfect`，`certified_variants` 为这些证书覆盖的组合数之和。`model_perfect` 已含这些关卡，不能再相加。`outcome` 只描述绑定的起始分支，全部分支的上下界见保存文件的 `certificate`。

按 stageId 前缀并行，每关独立预算。`--prefix=` 包含所有非纯剧情记录，包括本机没有关卡文件的条目；默认 `main_`。只保存每关一个过验零漏解。重跑相同目录先复验旧解，`resumed` 不重复搜索，不篡改或覆盖损坏文件；`error` 需检查具体原因。`records` 是候选条目总数，`modeled_records` 扣除无法建模和错误，`states` 区分搜尽、过验、未支持和截止；`perfect_without_stage_warnings` 仅表示没有额外的关卡警告。各分母不能混用。详细输出在 `records_detail`。

## 一键精简方案库

```powershell
& $p @resource --rogue polish --library tmp/all-plans --out-dir tmp/short-plans --jobs 4 --atlas tmp/plans.html
& $p @resource show --library tmp/short-plans --stage 1-7
```

可选的 `--atlas` 导出一份本地 HTML 关卡手册。双击打开，不需要服务器、浏览器扩展或联网。可用关卡代码、关卡名、干员名或 ID 筛选；按 `/` 聚焦搜索，`←` / `→` 逐步查看位置、朝向、技能与帧数。点部署编号可定位对应操作。可在文件地址末尾附加 `#1-7` 直达关卡，`#1-7@2` 定位到第 2 步。部署图标记截至该步的放置位置，不预测当前存活状态。图册不引用游戏图片或本地目录，不包含账号，但会记录用到的干员、操作和阵容指纹，分享前请留意。图册目标必须是未占用的 `.html` 文件；任一方案处理失败时不生成整册。

`polish` 只处理输入库中与当前资源、阵容匹配且从开局规划的零漏敌解，支持 `--prefix`。先重新复演，固定时刻逐步删减部署和开技能；只在仍然零漏且阵亡不增时采用短版。跨分支计划保持动作不变，重新枚举全部分支并生成当前模型的复演摘要。这里不承诺最少部署，也不把操作减少当作实机成功率提升。

输出目录不能与输入目录相同。每份方案单独完整写出，保留来源指纹。中途停止后，重跑会重新验算并比对，已有内容相同则跳过写入，冲突文件不覆盖。`verified` 是成功输出或确认一致的数量，`before` / `after` 是对应的部署和技能总数，`errors` 列出失败项，非空时进程返回失败。

## 实现与边界

- 按发布清单、资源版本、包哈希、关卡原始内容 SHA-256、干员池哈希、模型版本和可选分支绑定解。安装目录以自身清单和文件长度匹配；本地缓存另校验 SHA-256 与清单条目指纹，跨发布仅允许下载顺序字段不同。资源清单匹配不等于游戏安装目录的密码学完整性证明。原始游戏资源不随工具分发。
- 利用实际表结构、波次和地图解析路径、可部署掩码、难度符文与隐藏组。PC 的 `UseExtraRoute` 和 `AdvancedBuildableMask` 不能按内存声明直接当作序列化字段；启动时对全部可读包交叉验证动作布局，歧义或冲突拒绝。读图时翻转地图矩阵一次，处理步行、飞行、等待、消失及重现。
- 用路线压力、护甲与覆盖、费用曲线、治疗和阻挡筛选可行位置；轮换初始策略，按首次漏敌、阵亡和时间窗修正。事件引擎跳过无动作帧。搜索器提出顺序，复验器固定原时间逐条执行，核对身份、指纹与终局。两者共用同一格点战斗内核，这是可重复性校验，不是独立原生裁判。
- 目前不支持撤退重部署、完整天赋与职业特性、精确动画与弹道、所有技能/装置/地形、首领转阶段、条件支线和保护平民。按数据模板识别部分自动回费、单技能攻防/攻速窗口和攻击触发强化。某些无条件阻挡规则来自图鉴完整句式，会明确警告。特殊胜利条件、固定阵容、无地图或不可达路径等会明确拒绝。不要把 `perfect` 当作真实战斗保证。