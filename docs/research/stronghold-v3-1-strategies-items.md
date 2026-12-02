# 规程序列 I：策略与道具实现清单

审查对象：DoctorateNext `d270ae0d9450d4290ca8c08ae5d4e017b49e94f6`，`AUTOCHESS/act3autochess/V3_1`。只做静态审计并核对已有隔离协议记录，不修改玩法，不将旧「盟约」或训练工具的 JS 执行器计入 Rust 服务端实现。

目录以[固定活动表](https://github.com/Kengxxiao/ArknightsGameData/blob/6f63c14e27b847ef74b53b00fe51fc322b3cd7ff/zh_CN/gamedata/excel/activity_table.json)的赛季子表为准；SHA-256 `8a4327bb9651f875c67990e3a2faab2ba8fe81559d322cdbd27bf34bf0f7169d`。61 条策略、74 条指令/被动状态记录（36 条 ACTIVE、32 条 PASSIVE、6 条 NONE；主动状态分属 31 条策略），70 条商店道具目录、116 条实例定义（70 个基础家族）。这些是目录计数，不是可用率或实机通过率。该表有 26 个模式；具体限制随策略、模式和难度，可从下表的禁用列索引。局外兑换、干员、盟约和驻守效果不是本次道具对象。

**口径**：「服务端有逻辑」代表查到触发、处理和结果，不等于同版官服数值与时序已验证；「客户端战斗」代表 Next 投影对应策略 ID／棋子标识及装备关系，表里的原生战斗能力不由 Rust 模拟，未逐件实机确认；「部分」表示有上述路径但某个机制缺失或只做了近似；「未接」表示核心效果没有找到生效路径，不表示目录不可见或无法购买。

服务端入口：[轮次和经济](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) · [指令入口](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) · [商品与消耗品](../../crates/dtnext-rules/src/multiplayer/autochess/effect_shop.rs) · [开局、宝藏与敌波](../../crates/dtnext-rules/src/multiplayer/autochess/simulation.rs) · [联合](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs) · [棋盘与商店](../../crates/dtnext-rules/src/multiplayer/autochess/economy.rs) · [驻守和盟约](../../crates/dtnext-rules/src/multiplayer/autochess/garrison.rs) · [机变](../../crates/dtnext-rules/src/multiplayer/autochess/special_preparation.rs) · [原生下行](../../crates/dtnext-net/src/autochess/projection.rs)。

## 修复进展

本节更新的是实现现状，后面的 177 项表保留 `d270ae0d` 审计基线。已接入 5 类、8 个常规／进阶实例：紧急调度券（免费获取并移走普通商店棋子）、简易通讯机（第一盟约招募）、见钱眼开玩偶（只在下次休整增加资金）、拟态物质（第三份同名或随机同阶）、进阶博士投影（即时晋升）。招募候选不足、整备区无空间或晋升不合法时，整个操作撤回，道具、资金、商店与随机状态不变。

仍待接入的特殊效果（如信标、推荐信及投机骰子）不再落进普通装备挂接；专用路径未就绪时拒绝，保留原道具。变形同构体是持有型装备，不在本次拦截范围内，额外盟约仍缺服务端处理。旧「盟约」不使用本次新增分派。这里的招募抽样用现有合法棋池，不声明已匹配官服掉率。


基础博士投影（`chess_item_5_04_e_a`）现已接入：装备时占用普通装备槽，不能装备给无法晋升的干员；到下个回合开始，仍装备的投影销毁并晋升当前携带者。晋升保留位置、朝向和其他装备。若结算前售出干员或换掉投影，不触发晋升；携带者已晋升时投影仍销毁，但不重复发放奖励。同回合的晋升招募按队列依次显示，不覆盖当前选择。触发时机以固定数据包和[规程道具记录](https://prts.wiki/w/卫戍协议·规程/PRTS盟约记录)为准；旧「盟约」不受影响。

寻呼模块（`chess_item_4_01_e_a`）现已接入。规程内容表 `option_count=3`、`select_count=1`：按目标干员第一盟约，从本局可招募且不高于调度中心等级的其他干员中抽取至多三名，不重复，免费选一。成功时消耗道具，不占装备槽；已打开的特殊招募保留，新选择排队。没有候选时拒绝并保留道具。旧「盟约」的同名道具不受影响。见[规程策略报告](https://prts.wiki/w/卫戍协议·规程/PRTS盟约记录/策略报告)。

全力熔铸与得闲饮茶的回合奖励会先确定具体棋子或装备。整备区已满且不能合并时，原奖励保存在本局，休整照常开始；之后腾位或跨回合时尝试补发，不重抽也不在回合结束时清空。此为 DTNext 的满位处理规则，不是官服满位时序实测。

## 结论

按上述审计口径，**策略**：5 客户端战斗、24 服务端有逻辑、9 服务端＋客户端、10 部分、13 未接；**道具实例**：73 客户端战斗、8 服务端有逻辑、20 未接、15 部分。一个家族的普通与进阶可能不同（如博士投影），因此不能用家族替代实例计算。

1. **先修用错路径的道具。** 消耗品分派只有 3 类效果键；其他经营型道具会落入普通装备挂接，而不是免费招募、晋升或销毁后奖励。优先阻止错误消费，再在同一个操作事务补发放、溢出、重试。
2. **补指定轮次的固定奖励与商店事件。** 固定发放不是当前随机池 helper 的别名；晋升奖励需区分普通奖励、策略额外奖励及多次排队。
3. **单独处理跨席和身份。** 神秘顾客需服务器形成可信的替换敌波和跨席击杀账；信标需房间送棋；变形同构体会影响服务端盟约人数和层数，不能只挂在客户端属性。盟约下半的悬赏修补不适用于规程。
4. **不要把战斗 Buff 漏记成全未实现。** 战斗属性经客户端执行。主动标记的参数下行、战中增层回报和联防/Boss 的结果分别测试。

共性限制：普通道具可由商店买入、同名进阶、装备/替换、销毁并投影。不同道具之间的 5 组配方未查到 Rust 路径；商店列名不保证特定回合会刷出。服务端候选抽样、临时格、商店权重及溢出没有逐项官服对照。旧报告中有关满手晋升、落点和同轮多个奖励的观察仍是待测项。

## 策略逐项（61）

| 策略 | 实现分类 | 关联效果 ID（含升级）／效果键 | 覆盖与缺口 | 内容表禁用模式 |
| --- | --- | --- | --- | --- |
| 众志合一 `band_amiya` | 客户端战斗 | `aceffect_band_22`；`env_gbuff_new_with_verify` | 原生战斗 buff；核对下行与实机表现  | — |
| 坚不可摧 `band_sarkazb` | 服务端有逻辑 | `aceffect_band_7`；— | 选策略按内容表设置初始生命 40，无独立 buff [simulation](../../crates/dtnext-rules/src/multiplayer/autochess/simulation.rs) | — |
| 加急调派 `band_emperor` | 客户端战斗 | `aceffect_band_10`；`env_gbuff_new_with_verify` | 原生战斗 buff；核对下行与实机表现  | — |
| 食腐之蝶 `band_qalaisa` | 客户端战斗 | `aceffect_band_11`；`env_gbuff_new_with_verify` | 原生战斗 buff；核对下行与实机表现  | — |
| 统御号令 `band_ioleta` | 客户端战斗 | `aceffect_band_17`；`env_gbuff_new_with_verify` | 原生战斗 buff；核对下行与实机表现  | — |
| 意志鼓舞 `band_survive` | 服务端＋客户端 | `aceffect_band_101`；`skill_mark_char_inst_tag` | 主动分支：`skill_mark_char_inst_tag` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 内部货源 `band_price` | 服务端有逻辑 | `aceffect_band_73`；`skill_next_equip_buy_discount` | 主动分支：`skill_next_equip_buy_discount` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 纸片替身 `band_transfer` | 服务端有逻辑 | `aceffect_band_92`；`skill_transform_char_same_tier` | 主动分支：`skill_transform_char_same_tier` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 溃心领域 `band_dance` | 部分 | `aceffect_band_107`、`aceffect_band_108`、`aceffect_band_109`、`aceffect_band_110`；`skill_mark_pos_grow_use_cnt` | 主动分支：`skill_mark_pos_grow_use_cnt`；只检查战场格范围；精确通行/建造条件未验证 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 幻画为真 `band_copy` | 服务端有逻辑 | `aceffect_band_96`；`skill_copy_char_with_equip` | 主动分支：`skill_copy_char_with_equip` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 条文修正 `band_jenga` | 服务端有逻辑 | `aceffect_band_88`、`aceffect_band_89`；`skill_act_bond_grow_garr_cnt` | 主动分支：`skill_act_bond_grow_garr_cnt` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 全场聚焦 `band_evolve` | 服务端＋客户端 | `aceffect_band_102`；`skill_mark_char_inst_tag` | 主动分支：`skill_mark_char_inst_tag`；既有隔离 TCP 验证费用与目标效果下行；未验证战斗效果 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 集结指示 `band_jesica` | 未接 | `aceffect_band_18`；`preparation_start_gain_chess_from_round` | 指定轮次固定棋子/道具发放未接（不同于已有随机池发放）  | `mode_single_funny` |
| 重点监护 `band_takecare` | 服务端有逻辑 | `aceffect_band_31`、`aceffect_band_32`、`aceffect_band_33`；`prep_finish_char_bond_add_layer` | 休整结束叠层 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | — |
| 药枚实验 `band_shield` | 服务端＋客户端 | `aceffect_band_37`、`aceffect_band_38`；`skill_mark_char_inst_tag` | 主动分支：`skill_mark_char_inst_tag` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 全力熔铸 `band_smith` | 部分 | `aceffect_band_77`；`prep_start_random_equip_in_round` | 指定轮次发随机装备；现以商店等级的可购装备池取样；不是对官方权重或满格顺序的验证 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 以己之长 `band_weakness` | 客户端战斗 | `aceffect_band_12`；`env_gbuff_new_with_verify` | 原生战斗 buff；核对下行与实机表现  | — |
| 得闲饮茶 `band_lmlee` | 部分 | `aceffect_band_8`；`give_coin_in_round`、`prep_start_gain_chess_from_pool_in_round` | 休整收入；指定轮次发招募池棋子；指定轮次和等阶有代码；候选权重及溢出边界未对齐 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | — |
| 协力共进 `band_fang` | 未接 | `aceffect_band_19`；`preparation_start_gain_chess_from_round` | 指定轮次固定棋子/道具发放未接（不同于已有随机池发放）  | `mode_single_funny` |
| 外勤医疗 `band_amedic` | 未接 | `aceffect_band_61`；`auto_chess_change_map` | 场地援军与精锐条件替换未接  | — |
| 暴躁铁皮 `band_mech` | 未接 | `aceffect_band_103`；`preparation_start_gain_chess_from_round` | 指定轮次固定棋子/道具发放未接（不同于已有随机池发放）  | `mode_single_funny` |
| 宝藏探机 `band_treasure` | 部分 | `aceffect_band_100`；`skill_add_pos_effect_enemy` | 主动分支：`skill_add_pos_effect_enemy`；位置、存续、返资有代码；合法地形、原生触发待测 [simulation](../../crates/dtnext-rules/src/multiplayer/autochess/simulation.rs) | `mode_single_funny` |
| 至纯凝结 `band_upgrade` | 服务端有逻辑 | `aceffect_band_99`；`skill_upgrade_char` | 主动分支：`skill_upgrade_char` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 消解空间 `band_breakaway` | 服务端＋客户端 | `aceffect_band_91`；`skill_mark_char_inst_tag` | 主动分支：`skill_mark_char_inst_tag` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 变形同构 `band_damaztic` | 未接 | `aceffect_band_13`；`preparation_start_gain_chess_from_round` | 指定轮次固定棋子/道具发放未接（不同于已有随机池发放）  | `mode_single_funny` |
| 私募基金 `band_fund` | 服务端有逻辑 | `aceffect_band_80`；`skill_gain_gold_cd_by_gold` | 主动分支：`skill_gain_gold_cd_by_gold`；既有 V3_1 隔离 TCP 验证发资、冷却和重复拒绝 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 御守之力 `band_gain` | 服务端有逻辑 | `aceffect_band_97`；`skill_trigger_garr_event` | 主动分支：`skill_trigger_garr_event` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 强制休整 `band_prepfin` | 服务端有逻辑 | `aceffect_band_90`；`skill_garr_event_extra_exec` | 主动分支：`skill_garr_event_extra_exec` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 不稳定要素 `band_mess` | 服务端有逻辑 | `aceffect_band_111`、`aceffect_band_112`；`skill_transform_char_up_tier` | 主动分支：`skill_transform_char_up_tier` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 献身护卫 `band_protect` | 服务端有逻辑 | `aceffect_band_93`、`aceffect_band_94`；`skill_drop_hp_to_low_gain_coin` | 主动分支：`skill_drop_hp_to_low_gain_coin` [cooperative](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs) | `mode_single_1`、`mode_single_10`、`mode_single_11`、`mode_single_12`、`mode_single_13`、`mode_single_14`、`mode_single_15`、`mode_single_16`、`mode_single_17`、`mode_single_18`、`mode_single_19`、`mode_single_2`、`mode_single_20`、`mode_single_3`、`mode_single_4`、`mode_single_5`、`mode_single_6`、`mode_single_7`、`mode_single_8`、`mode_single_9`、`mode_single_funny` |
| 好多委托！ `band_random` | 已接 | `aceffect_band_72`；`gain_band_skill_from_pool_in_prep` | 每次休整发个人 `skill_change_2` 二选一；选中替换主动指令，不替换原策略被动。候选从当前模式可用且已解锁的主动指令生成；原服候选权重未确认。 | `mode_single_funny` |
| 利滚利 `band_cannot` | 服务端有逻辑 | `aceffect_band_15`；`coin_carry_over` | 资金结转 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | — |
| “神秘顾客” `band_ducklord` | 未接 | `aceffect_band_16`；`round_start_all_player_change_enemy_2` | 队伍敌波替换及击杀即时金币未接；不等于盟约下半已有的悬赏修补  | `mode_single_funny` |
| 最佳品味 `band_rich` | 服务端有逻辑 | `aceffect_band_53`、`aceffect_band_54`、`aceffect_band_55`；`skill_take_shop_char` | 主动分支：`skill_take_shop_char` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 替身娃娃 `band_substitute` | 已接 | `aceffect_band_98`；`sell_char_swap_shop_char` | 每回合首次出售初始干员时与随机干员商品交换（不收取／结算资金，整备区满则延发）  | `mode_single_funny` |
| 东之极道 `band_sell` | 服务端有逻辑 | `aceffect_band_105`；`skill_sell_char_bond_layer` | 主动分支：`skill_sell_char_bond_layer` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 人才锁定 `band_support` | 服务端有逻辑 | `aceffect_band_74`；`skill_refresh_shop_high_tier` | 主动分支：`skill_refresh_shop_high_tier` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 专享情报 `band_high` | 服务端有逻辑 | `aceffect_band_106`；`skill_refresh_shop_board_char` | 主动分支：`skill_refresh_shop_board_char` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 精巧设计 `band_equipment` | 已接 | `aceffect_band_78`；`promote_equip_extra_award`、`skill_change_shop_equip` | 主动分支：`skill_change_shop_equip`；每回合首次装备合并额外出现免费装备三选一；指令保留原有刷新 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 电气化！ `band_pudd` | 服务端＋客户端 | `aceffect_band_86`；`skill_mark_shop_equip_tag` | 主动分支：`skill_mark_shop_equip_tag` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 打包速递 `band_closeout` | 部分 | `aceffect_band_75`；`skill_cost_round_grow_reset_on_use`、`skill_gain_all_shop_char` | 主动分支：`skill_gain_all_shop_char`；费用按轮增长并在施放后重置；现取本地可见商店候选；满手、候选顺序待测 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 优等生 `band_pith` | 服务端有逻辑 | `aceffect_band_14`；`preparation_start_gain_chess_from_round` | 第 1 回合发放指定调和棋子；隐藏棋子资料只进入本局，不进入调度中心或持久编队 | — |
| 正直教官 `band_limit` | 服务端有逻辑 | `aceffect_band_87`；`skill_layer_limit_grow_round` | 主动分支：`skill_layer_limit_grow_round` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | `mode_single_funny` |
| 二重奏 `band_bonus` | 服务端有逻辑 | `aceffect_band_76`；`promote_char_extra_award` | 每回合首次实际晋升精锐额外排入一次晋升奖励；保留正在选择的奖励。V3_1_1 初始生命 18 | `mode_single_funny` |
| 黑白相易 `band_yan2` | 服务端＋客户端 | `aceffect_band_83`；`auto_chess_effect_replace`、`skill_remove_gain_bond_char` | 主动分支：`skill_remove_gain_bond_char`；服务端部分盟约效果选取采用替代项，战斗由客户端 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 广交豪杰 `band_yan` | 服务端有逻辑 | `aceffect_band_79`；`skill_refresh_shop_bond_char` | 主动分支：`skill_refresh_shop_bond_char` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 沙洲梦魇 `band_sargon` | 已接 | `aceffect_band_69`；`auto_chess_effect_replace`、`gain_bond_cnt_shop_up_discount` | 服务端部分盟约效果选取采用替代项，战斗由客户端；每级获取指定数量萨尔贡干员后立即减升级费用，升级后重新计数 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 博学多通 `band_pepe` | 已接 | `aceffect_band_29`；`shop_up_bond_refresh_once` | 升指定等级获得免费特殊刷新，萨尔贡候选优先，无符合条件候选时回退至正常池  | — |
| 自发制造 `band_victoria` | 已接 | `aceffect_band_66`；`auto_chess_effect_replace`、`buy_bond_char_cnt_gain_equip` | 服务端部分盟约效果选取采用替代项，战斗由客户端；购买维多利亚干员累计达阈值后发放不高于当前商店等级的随机装备，满仓延发 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 人才盲盒 `band_harold` | 已接 | `aceffect_band_30`；`gain_bond_char_per_round` | 从第 4 回合起每 2 回合发放维多利亚干员，满仓延发  | — |
| 猎人战法 `band_egir` | 服务端＋客户端 | `aceffect_band_67`、`aceffect_band_68`；`auto_chess_effect_replace`、`skill_gain_bond_char` | 主动分支：`skill_gain_bond_char`；服务端部分盟约效果选取采用替代项，战斗由客户端 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 崇高牺牲 `band_clementia` | 部分 | `aceffect_band_9`；`env_gbuff_new_with_verify` | 原生战斗 buff；核对下行与实机表现；普通战斗接收叠层回报；Boss/联防增层入口未接  | — |
| 骑士团长 `band_kazimier` | 服务端＋客户端 | `aceffect_band_62`；`auto_chess_effect_replace`、`skill_cost_round_grow_reset_on_use`、`skill_gain_bond_char` | 主动分支：`skill_gain_bond_char`；服务端部分盟约效果选取采用替代项，战斗由客户端；费用按轮增长并在施放后重置 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 业务指标 `band_mlynar` | 服务端有逻辑 | `aceffect_band_20`；`buy_bond_char_gain_coin` | 购买盟约干员返资 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | — |
| 不融信念 `band_kjerag2` | 部分 | `aceffect_band_104`；`auto_chess_effect_replace`、`preparation_start_gain_chess_from_round` | 服务端按内容版本在第 4、7、10、13 回合发放：V3_1 为不融冰，V3_1_1 为耶拉；六人战斗效果由客户端执行 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 雪域礼赠 `band_kjerag` | 服务端有逻辑 | `aceffect_band_81`；`round_buy_bond_char_price` | 每轮购买计数与重定价 [effect_shop](../../crates/dtnext-rules/src/multiplayer/autochess/effect_shop.rs) | — |
| 量体裁衣 `band_siracusa` | 服务端＋客户端 | `aceffect_band_65`；`auto_chess_effect_replace`、`n_round_refresh_cnt_gain_coin` | 服务端部分盟约效果选取采用替代项，战斗由客户端；刷新返资 [effects](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs) | `mode_single_funny` |
| 团伙行动 `band_bond` | 已接 | `aceffect_band_82`；`refresh_shop_count_gain_coin_bond_char_chess` | 每回合主动刷新到配置次数时发放叙拉古干员，满仓延发；V3_1_1 没有资金参数  | — |
| 流动乐章 `band_lethania` | 服务端有逻辑 | `aceffect_band_70`；`skill_cost_grow_per_use`、`skill_gain_bond_char` | 主动分支：`skill_gain_bond_char`；按使用次数调整费用 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 无惧风雪 `band_ursus` | 服务端有逻辑 | `aceffect_band_71`；`skill_cost_reduce_on_buy_bond`、`skill_gain_bond_char` | 主动分支：`skill_gain_bond_char`；购买对应阵营棋子减费用 [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |
| 出航时刻 `band_iberia` | 服务端有逻辑 | `aceffect_band_84`、`aceffect_band_85`；`skill_remove_gain_bond_char` | 主动分支：`skill_remove_gain_bond_char` [effect_skill](../../crates/dtnext-rules/src/multiplayer/autochess/effect_skill.rs) | — |

## 道具实例逐项（116）

| 道具 | 阶与来源 | 实现分类 | 效果 ID / key | 覆盖与缺口 |
| --- | --- | --- | --- | --- |
| 维式重锤 `chess_item_1_01_e_a` | 1／基础／商店表 | 客户端战斗 | `eff_acarm041`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 维式重锤 `chess_item_1_01_e_b` | 1／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm041`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 坚守盾牌 `chess_item_1_02_e_a` | 1／基础／商店表 | 客户端战斗 | `eff_acarm047`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 坚守盾牌 `chess_item_1_02_e_b` | 1／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm047`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 盟约之币 `chess_item_1_03_e_a` | 1／基础／商店表 | 服务端有逻辑 | `eff_acarm066`：`equip_destory_gain_random_coin` | 消耗而非占装备槽；按道具参数随机发金币 |
| 盟约之币 `chess_item_1_03_e_b` | 1／进阶／基础属商店表 | 服务端有逻辑 | `eff_acgarm066`：`equip_destory_gain_random_coin` | 消耗而非占装备槽；按道具参数随机发金币 |
| 随身身份牌 `chess_item_1_04_e_a` | 1／基础／商店表 | 服务端有逻辑 | `eff_acarm124`：`use_equip_bond_layer` | 消耗而非占装备槽；向目标所属的可叠层盟约加层，不要求已激活 |
| 随身身份牌 `chess_item_1_04_e_b` | 1／进阶／基础属商店表 | 服务端有逻辑 | `eff_acgarm124`：`use_equip_bond_layer` | 消耗而非占装备槽；向目标所属的可叠层盟约加层，不要求已激活 |
| 源石溶剂 `chess_item_1_05_e_a` | 1／基础／商店表 | 客户端战斗 | `eff_acarm125`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 源石溶剂 `chess_item_1_05_e_b` | 1／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm125`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 虹彩活血饮料 `chess_item_1_06_e_a` | 1／基础／商店表 | 客户端战斗 | `eff_acarm126`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 虹彩活血饮料 `chess_item_1_06_e_b` | 1／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm126`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 雪祀之衣 `chess_item_1_07_e_a` | 1／基础／商店表 | 客户端战斗 | `eff_acarm127`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 雪祀之衣 `chess_item_1_07_e_b` | 1／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm127`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 不屈弹射器 `chess_item_2_01_e_a` | 2／基础／商店表 | 客户端战斗 | `eff_acarm056`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 不屈弹射器 `chess_item_2_01_e_b` | 2／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm056`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 紧急调度券 `chess_item_2_02_e_a` | 2／基础／商店表 | 未接 | `eff_acarm115`：`use_equip_take_shop` | 免费获取商店棋子的道具入口未接；已有类似主动策略不等价；useEquip 落入通用挂接 |
| 紧急调度券 `chess_item_2_02_e_b` | 2／进阶／基础属商店表 | 未接 | `eff_acgarm115`：`use_equip_take_shop` | 免费获取商店棋子的道具入口未接；已有类似主动策略不等价；useEquip 落入通用挂接 |
| 战栗维式重锤 `chess_item_2_03_e_a` | 2／基础／商店表 | 客户端战斗 | `eff_acarm045`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 战栗维式重锤 `chess_item_2_03_e_b` | 2／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm045`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 萨尔贡浓茶 `chess_item_2_04_e_a` | 2／基础／商店表 | 客户端战斗 | `eff_acarm050`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 萨尔贡浓茶 `chess_item_2_04_e_b` | 2／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm050`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 精打细算玩偶 `chess_item_2_05_e_a` | 2／基础／商店表 | 服务端有逻辑 | `eff_acarm113`：`gain_coin_when_round_start` | 消耗而非占装备槽；以后每次休整增加固定资金 |
| 精打细算玩偶 `chess_item_2_05_e_b` | 2／进阶／基础属商店表 | 服务端有逻辑 | `eff_acgarm113`：`gain_coin_when_round_start` | 消耗而非占装备槽；以后每次休整增加固定资金 |
| 简易通讯机 `chess_item_2_06_e_a` | 2／基础／商店表 | 未接 | `eff_acarm114`：`equip_destory_first_bond_char` | 消耗道具后按第一盟约发干员未接；useEquip 落入通用挂接 |
| 简易通讯机 `chess_item_2_06_e_b` | 2／进阶／基础属商店表 | 未接 | `eff_acgarm114`：`equip_destory_first_bond_char` | 消耗道具后按第一盟约发干员未接；useEquip 落入通用挂接 |
| 见钱眼开玩偶 `chess_item_2_07_e_a` | 2／基础／商店表 | 未接 | `eff_acarm116`：`use_equip_next_gold` | 该道具的延迟金币未接；已有另一 key 的持续加资；useEquip 落入通用挂接 |
| 见钱眼开玩偶 `chess_item_2_07_e_b` | 2／进阶／基础属商店表 | 未接 | `eff_acgarm116`：`use_equip_next_gold` | 该道具的延迟金币未接；已有另一 key 的持续加资；useEquip 落入通用挂接 |
| 卫戍推荐信 `chess_item_2_08_e_a` | 2／基础／商店表 | 未接 | `eff_acarm128`：`prep_end_act_bond` | 休整结束额外激活盟约未接；useEquip 落入通用挂接 |
| 卫戍推荐信 `chess_item_2_08_e_b` | 2／进阶／基础属商店表 | 未接 | `eff_acgarm128`：`prep_end_act_bond` | 休整结束额外激活盟约未接；useEquip 落入通用挂接 |
| 聚合急救箱 `chess_item_2_09_e_a` | 2／基础／商店表 | 客户端战斗 | `eff_acarm136`：`char_dynamic_ability_new` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 聚合急救箱 `chess_item_2_09_e_b` | 2／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm136`：`char_dynamic_ability_new` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 灵巧涡轮手套 `chess_item_2_10_e_a` | 2／基础／商店表 | 客户端战斗 | `eff_acarm132`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 灵巧涡轮手套 `chess_item_2_10_e_b` | 2／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm132`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 叙拉古正装 `chess_item_3_01_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm121`：`char_dynamic_ability_new`、`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 叙拉古正装 `chess_item_3_01_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm121`：`char_dynamic_ability_new`、`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 精准狙击镜 `chess_item_3_02_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm063`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 精准狙击镜 `chess_item_3_02_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm063`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 炎国短刀 `chess_item_3_03_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm040`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 炎国短刀 `chess_item_3_03_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm040`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 迅捷作战粮 `chess_item_3_04_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm051`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 迅捷作战粮 `chess_item_3_04_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm051`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 歌利亚头盔 `chess_item_3_05_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm049`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 歌利亚头盔 `chess_item_3_05_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm049`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 阿戈尔重刃 `chess_item_3_06_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm046`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 阿戈尔重刃 `chess_item_3_06_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm046`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 奥术法阵 `chess_item_3_07_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm048`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 奥术法阵 `chess_item_3_07_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm048`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 坚固维式重锤 `chess_item_3_08_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm043`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 坚固维式重锤 `chess_item_3_08_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm043`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 加速维式重锤 `chess_item_3_09_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm044`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 加速维式重锤 `chess_item_3_09_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm044`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 突袭手雷 `chess_item_3_10_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm064`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 突袭手雷 `chess_item_3_10_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm064`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 驮兽储蓄罐 `chess_item_3_11_e_a` | 3／基础／商店表 | 服务端有逻辑 | `eff_acarm157`：`equip_destory_gain_random_coin` | 消耗而非占装备槽；按道具参数随机发金币 |
| 驮兽储蓄罐 `chess_item_3_11_e_b` | 3／进阶／基础属商店表 | 服务端有逻辑 | `eff_acgarm157`：`equip_destory_gain_random_coin` | 消耗而非占装备槽；按道具参数随机发金币 |
| 乌萨斯呼吸器 `chess_item_3_12_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm138`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 乌萨斯呼吸器 `chess_item_3_12_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm138`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 多功能补剂 `chess_item_3_13_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm131`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 多功能补剂 `chess_item_3_13_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm131`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 伊比利亚骨刺刀 `chess_item_3_14_e_a` | 3／基础／商店表 | 客户端战斗 | `eff_acarm133`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 伊比利亚骨刺刀 `chess_item_3_14_e_b` | 3／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm133`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 定期存折 `chess_item_3_15_e_a` | 3／基础／商店表 | 服务端有逻辑 | `eff_acarm129`：`equip_destory_gain_coin` | 每件持有跨回合独立累计；装备时销毁兑现。初始资金 V3_1 为 0、V3_1_1 为 1；两版都每回合 +1 |
| 不退者之盾 `chess_item_3_16_e_a` | 3／基础／商店表 | 部分 | `eff_acarm146`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_5_11_e_a → chess_item_6_06_e_a） |
| 寻呼模块 `chess_item_4_01_e_a` | 4／基础／商店表 | 未接 | `eff_acarm075`：`use_equip_spe_goods_first_bond` | 第一盟约特招未接；useEquip 落入通用挂接 |
| 蜂鸣器 `chess_item_4_02_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm054`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 蜂鸣器 `chess_item_4_02_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm054`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 伪装服 `chess_item_4_03_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm055`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 伪装服 `chess_item_4_03_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm055`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 卡西米尔竞技旗 `chess_item_4_04_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm119`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 卡西米尔竞技旗 `chess_item_4_04_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm119`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 灼燃维式重锤 `chess_item_4_05_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm042`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 灼燃维式重锤 `chess_item_4_05_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm042`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 护盾无人机 `chess_item_4_07_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm061`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 护盾无人机 `chess_item_4_07_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm061`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| M3茧甲 `chess_item_4_08_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm068`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| M3茧甲 `chess_item_4_08_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm068`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 莱塔尼亚小鼓 `chess_item_4_09_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm134`：`char_dynamic_ability_new` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 莱塔尼亚小鼓 `chess_item_4_09_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm134`：`char_dynamic_ability_new` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 谢拉格不融冰 `chess_item_4_10_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm062`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 谢拉格不融冰 `chess_item_4_10_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm062`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 可靠怀表 `chess_item_4_11_e_a` | 4／基础／商店表 | 客户端战斗 | `eff_acarm137`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 可靠怀表 `chess_item_4_11_e_b` | 4／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm137`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 驱逐者警棍 `chess_item_4_12_e_a` | 4／基础／商店表 | 部分 | `eff_acarm144`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_5_12_e_a → chess_item_6_05_e_a） |
| 动能单手弩 `chess_item_4_13_e_a` | 4／基础／商店表 | 部分 | `eff_acarm150`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_6_07_e_a → chess_item_6_08_e_a） |
| 汲取者之喙 `chess_item_4_14_e_a` | 4／基础／商店表 | 部分 | `eff_acarm152`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_6_09_e_a → chess_item_6_10_e_a） |
| 一次性促销券 `chess_item_4_15_e_a` | 4／基础／商店表 | 未接 | `eff_acarm130`：`use_equip_spe_goods_equip` | 装备特招未接；useEquip 落入通用挂接 |
| 一次性促销券 `chess_item_4_15_e_b` | 4／进阶／基础属商店表 | 未接 | `eff_acgarm130`：`use_equip_spe_goods_equip` | 装备特招未接；useEquip 落入通用挂接 |
| 双模机械臂 `chess_item_5_01_e_a` | 5／基础／商店表 | 客户端战斗 | `eff_acarm067`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 双模机械臂 `chess_item_5_01_e_b` | 5／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm067`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 信标 `chess_item_5_02_e_a` | 5／基础／商店表 | 未接 | `eff_acarm109`：`equip_tier_recr_gift` | 销毁携带者、两名同阶干员的免费二选一及跨席送棋未接；useEquip 落入通用挂接 |
| 拟态物质 `chess_item_5_03_e_a` | 5／基础／商店表 | 未接 | `eff_acarm069`：`use_equip_reward_same_tier` | 同阶奖励未接；useEquip 落入通用挂接 |
| 博士投影 `chess_item_5_04_e_a` | 5／基础／商店表 | 未接 | `eff_acarm071`：`equip_round_start_upgrade_char` | 下轮晋升调度未接；useEquip 落入通用挂接 |
| 博士投影 `chess_item_5_04_e_b` | 5／进阶／基础属商店表 | 未接 | `eff_acgarm071`：`use_equip_upgrade_char` | 即时晋升道具未接（主动策略同类实现不等于可用）；useEquip 落入通用挂接 |
| 天马之盔 `chess_item_5_05_e_a` | 5／基础／商店表 | 部分 | `eff_acarm118`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_6_01_e_a → chess_item_6_12_e_a） |
| 投机骰子 `chess_item_5_06_e_a` | 5／基础／商店表 | 未接 | `eff_acarm139`：`equip_destory_skill_pool` | 销毁道具后抽取指令未接；useEquip 落入通用挂接 |
| 电流维式重锤 `chess_item_5_07_e_a` | 5／基础／商店表 | 客户端战斗 | `eff_acarm140`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 电流维式重锤 `chess_item_5_07_e_b` | 5／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm140`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 佣兵名牌 `chess_item_5_08_e_a` | 5／基础／商店表 | 客户端战斗 | `eff_acarm141`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 佣兵名牌 `chess_item_5_08_e_b` | 5／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm141`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 人事部记录 `chess_item_5_09_e_a` | 5／基础／商店表 | 未接 | `eff_acarm142`：`equip_use_main_bond` | 人事部记录的盟约处理未接；useEquip 落入通用挂接 |
| 瓶装烈性反应 `chess_item_5_10_e_a` | 5／基础／商店表 | 客户端战斗 | `eff_acarm158`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 瓶装烈性反应 `chess_item_5_10_e_b` | 5／进阶／基础属商店表 | 客户端战斗 | `eff_acgarm158`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 不退者力场 `chess_item_5_11_e_a` | 5／基础／商店表 | 部分 | `eff_acarm147`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_3_16_e_a → chess_item_6_06_e_a） |
| 驱逐者瓦斯 `chess_item_5_12_e_a` | 5／基础／商店表 | 部分 | `eff_acarm143`：`char_dynamic_ability_new` | 单件按原生战斗投影；配方未接（chess_item_4_12_e_a → chess_item_6_05_e_a） |
| 天马之枪 `chess_item_6_01_e_a` | 6／基础／商店表 | 部分 | `eff_acarm117`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_5_05_e_a → chess_item_6_12_e_a） |
| 人事部文档 `chess_item_6_02_e_a` | 6／基础／商店表 | 未接 | `eff_acarm070`：`equip_use_deploy` | 额外部署类消耗链未接；useEquip 落入通用挂接 |
| 变形同构体 `chess_item_6_03_e_a` | 6／基础／商店表 | 未接 | `eff_acarm073`：— | 附加盟约未接；通用装备挂接存在，但不解析 canGiveBond 或按另一装备推导阵营 |
| 驱逐者防暴装备 `chess_item_6_05_e_a` | 6／进阶／商店表 | 部分 | `eff_acarm145`：`char_dynamic_ability_new`、`env_gbuff_new_with_verify` | 成品有战斗定义与商店目录，配方产出未接 |
| 不退者卫护系统 `chess_item_6_06_e_a` | 6／进阶／商店表 | 部分 | `eff_acarm148`：`char_dynamic_ability_new`、`env_gbuff_new_with_verify` | 成品有战斗定义与商店目录，配方产出未接 |
| 动能加速器 `chess_item_6_07_e_a` | 6／基础／商店表 | 部分 | `eff_acarm149`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_4_13_e_a → chess_item_6_08_e_a） |
| 动能轰击弩 `chess_item_6_08_e_a` | 6／进阶／商店表 | 部分 | `eff_acarm151`：`char_dynamic_ability_new`、`env_gbuff_new_with_verify` | 成品有战斗定义与商店目录，配方产出未接 |
| 汲取者之心 `chess_item_6_09_e_a` | 6／基础／商店表 | 部分 | `eff_acarm153`：`env_gbuff_new_with_verify` | 单件按原生战斗投影；配方未接（chess_item_4_14_e_a → chess_item_6_10_e_a） |
| 汲取者之镰 `chess_item_6_10_e_a` | 6／进阶／商店表 | 部分 | `eff_acarm154`：`env_gbuff_new_with_verify` | 成品有战斗定义与商店目录，配方产出未接 |
| 终极维式重锤 `chess_item_6_11_e_a` | 6／基础／商店表 | 客户端战斗 | `eff_acarm155`：`env_gbuff_new_with_verify` | 装备与属性入口由服务器投影，战斗效果需实机 |
| 天马之耀 `chess_item_6_12_e_a` | 6／进阶／商店表 | 部分 | `eff_acarm156`：`env_gbuff_new_with_verify` | 成品有战斗定义与商店目录，配方产出未接 |

## 验证边界

既有隔离 TCP 记录已覆盖私募基金、一种战斗目标标记的费用与回执；本审计没有新增原生实机结果，也不把这两组协议结果算作原生战斗验证。下一批验收应至少覆盖：第 4 回合固定发放、进阶前后行为不同的博士投影、召唤物与同实例联防去重、两次晋升奖励、以及原生战斗标记在普通/联防/Boss 的生命周期。
