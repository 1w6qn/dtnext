# 集成战略随机池配置

在 `config/dtnext.toml` 的根级配置 `rlv2_pool_path = "config/rlv2-pools.example.json"`，然后重启服务。路径相对于服务端工作目录；不配置时沿用内置抽样。显式指定的文件无法读取或校验失败会阻止启动。

JSON 按 **主题 ID → 池名 → 候选 ID → 权重** 组织。权重为 `0..=100` 的整数：

- 未列出的候选权重为 `1`；
- 列为 `0` 的候选从池中禁用；
- 配置只能调整当前内容包中已经存在、且当前规则会筛出的候选，不能凭空添加内容；
- 多选池按不放回加权抽样，单选池按加权抽样；没有该池配置时仍使用原来的等权逻辑。

支持的池名：

| 池名 | 内容来源和用途 |
| --- | --- |
| `scene` | `ChoiceScenes` 的场景入口，按节点类型筛选后抽取。 |
| `scene_choice` | 当前场景家族的 `Choices`，控制展示的场景选项。 |
| `stage_normal` / `stage_elite` / `stage_boss` | `Stages` 中对应主题、层号和战斗类型的关卡池。 |
| `stage_duel` | 预留给特殊决斗战斗池；当前没有通用决斗抽取入口时不生效。 |
| `item_relic` / `item_boss_relic` | 藏品和首领藏品。 |
| `item_totem` / `item_ticket` / `item_tool` / `item_vision` / `item_fragment` | 图腾、招募券、战术道具、抗干扰指数和碎片。 |
| `recruit_ticket` | 初始招募组按职业券池随机发放的候选。 |
| `recruit_free_candidate` | 预留给招募候选的额外免费位抽样。 |
| `dice_mutation` / `dice_virtue` | 骰子排异和启示候选池。 |
| `start_buff` | 开局支援场景的候选选项。 |
| `band_variant` | 有数字变体的分队藏品。 |

配置在建局时校验并快照到 `dnExt.rlv2.run.poolConfigV1`，同时写入建局 WAL。后续场景、商店、战斗关卡和骰子相关随机均应从这份快照读取，不读取当前配置文件；已有对局不会因重启或修改配置改变。

战斗结算奖励组目前仍缺少可靠的官方候选分组依据，因此没有把不存在的奖励池规则伪装成可配置项；现有 `battleFinish` 空奖励组缺口仍按 `docs/audit/rlv2.md` 记录处理。
