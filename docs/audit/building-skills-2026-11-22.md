# DoctorateNext 基建技能逐组复核报告

> 复核日期：2026-11-22（Asia/Shanghai）。这是基于当前源码、内容包和既有审计证据的静态逐组报告；它不把“已解析 Buff”或“存在通用 fallback”直接等同于官服一比一完成。

## 结论

目标“基建按时间差推进”主链路已落地，入口为 `crates/dtnext-rules/src/base/accrue/elapsed.rs`，按业务时间分段处理心情、暖机、制造、贸易、训练、线索、招募、回收站和跨设施边界。当前内容包的 778 条 `building_data.Buffs` 记录归并为 240 个去档位技能组，覆盖 10 类设施。

严格静态口径下，本报告把主效果已接入且没有已知结构性缺口的组标为 **A**，把主效果已接入但有字段、概率、作用域或官服证据边界的组标为 **B**，把目前只能依赖启发式或没有可靠参数校准的组标为 **C**。A 不是“已证明所有客户端字段与官服逐字节一致”。

| 等级 | 技能组 | 内容包条目 | 解释 |
| --- | ---: | ---: | --- |
| A | 137 | 476 | 主效果已进入当前规则链 |
| B | 92 | 275 | 已接入，但有明确边界或未完整投影 |
| C | 11 | 27 | 启发式/未校准，不计作完整实现 |
| 合计 | 240 | 778 | 10 类设施 |

按这个保守口径，**可计入主效果已接入**的是 137 组、476 条（57.1% 的组、61.2% 的内容包条目）；这不是“官服完整实现率”，而是本轮代码级覆盖统计。

本轮修正了两处可由现有证据确认的规则：资源点转换保留来源点数，按 `M/N` 比例沿无环转换链派生目标点数；宿舍 `dorm_rec_all&tired` 的“X 点以下”现在包含恰好 X 点。覆盖计数仍采用主效果接入定义，不代表所有房间投影、概率参数或状态作用域都已对齐。

2026-11-23 增补：逐条检查 2.7.91 技能描述后，新增时钟载荷版本 37 的活动室范围修正。描述明确排除活动室人员的中枢线索速度、宿舍阵营/职业计数、办公室/贸易站设施计数、发电充能、全基建生产技能和杜林赤金产线现按 `PRIVATE` 槽位排除；版本 37 之前的 WAL 保持原范围。版本 38 修正 `trade_ord_spd&wt` 固定两件交付订单仍按原随机数量计时，旧版本保留原周期。版本 39 让无时钟档案在首次直达基建排班/预设、定时基建操作或驻站干员养成前，先以旧速率结算到请求时刻，再启用当前技能投影；迁移标记进入同一 WAL 记录，历史无标记记录继续按旧规则重放。版本 40 把逐秒累积的基建信赖改为官服的气泡生成：每日 04:00 生成进驻（normal）信赖，每日 04:00/16:00 生成副手（assist）与活动室（private）信赖，未领取的同种气泡在下一次生成时覆盖；旧 WAL 与无标记档案继续按逐秒累积重放。气泡点数按 `floor(氛围 / 32)` 换算并分别封顶 100/500/125/125，对比真实官服档（活动室 3000→93、5000→125，楼层副手 125，中枢副手 500，ts=16:00 本地）逐项一致。既有 `manu_constrLv`、资源点、训练室和指定工作场所规则沿用各自范围实现。贸易站 r448466 记载的暖机阈值后 α、α+α、β/α+β 交付分布与当前峰值表一致；暖机阈值之间的曲线和未实测组合仍不作为已对齐行为。以上修正不改变本报告 A/B/C 覆盖统计。

2026-12-01 全量验收：国服内容包 `690cf020…` 的 778 个档位（240 组）均通过选档与固定阵容的自然／快进对照，但发现部分中枢技能把技能名单误当成干员档案阵营。时钟载荷 v42 先以旧规则结算至切换时刻，再按 `TermDescriptionDict` 名单优先的规则重算对应中枢系数；无名单时回退到档案字段，异格仍读异格标记。v41 及更早的时间记录保留原语义；直达操作的 `buildingSkillScopeVersion=1` 仍按 v39 重放，新标记 `2` 使用 v42。此修正不改变会客室线索倾向、贸易暖机分布等未校准项。

2026-12-01 后续修订：基建时间载荷 v43 将训练职业改成按内容包 ProfessionID 位读取，补齐缺失的制造站基础仓容，并使制造配方的心情减免回包与结算使用相同条件。旧日志继续按原版本推进，改动不回溯已结算产出。加工 WAL v5 解码九色鹿的实际蓄力配置，v4 及更早使用原解码；当前技能投影也读取修正后的配置。快进的会客室交流判定固定在真实业务时间，线索抽取用持久化序号；该管理操作回放已提交的分区状态。概率校准和制造计划取消的原生协议仍不在本次修订范围。

## 资源与清理状态

- 内容包：`D:/develop/DoctorateNext/data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`。
- 检查（2026-11-23）：`cargo check --offline --all-targets -p dtnext-rules` 与 `cargo check --offline -p dtnext-shard` 通过；按仓库约定未运行自动化测试。
- 仅用于字面量扫描的临时覆盖示例及补丁探针已清理；保留用户已有未提交改动。

## 设施统计

| 设施 | 技能组 | 内容包条目 | A | B | C |
| --- | ---: | ---: | ---: | ---: | ---: |
| CONTROL | 52 | 90 | 0 | 49 | 3 |
| DORMITORY | 27 | 88 | 25 | 2 | 0 |
| HIRE | 12 | 47 | 8 | 3 | 1 |
| MANUFACTURE | 39 | 113 | 37 | 2 | 0 |
| MEETING | 21 | 77 | 0 | 14 | 7 |
| POWER | 12 | 42 | 12 | 0 | 0 |
| RECYCLE | 1 | 6 | 0 | 1 | 0 |
| TRADING | 40 | 96 | 39 | 1 | 0 |
| TRAINING | 16 | 110 | 16 | 0 | 0 |
| WORKSHOP | 20 | 109 | 0 | 20 | 0 |

## 关键代码证据

- 时间差分段：`crates/dtnext-rules/src/base/accrue/elapsed.rs`；下一技能/暖机/订单/线索/招募边界会被选为推进边界。
- 心情与中枢投影：`crates/dtnext-rules/src/base/mood.rs`；宿舍目标、全局恢复、心情消耗、控制中枢全局系数在此汇总。
- 房间速率与跨设施条件：`crates/dtnext-rules/src/base/room_speed.rs`；制造、贸易、发电、人力、训练及中枢回灌均从这里进入房间 `buff`。
- 会客室搜集与倾向：`crates/dtnext-rules/src/base/clue.rs`、`crates/dtnext-rules/src/base/clue/tendency.rs`；速度条件与倾向概率是两条不同证据链。
- 加工站结算：`crates/dtnext-rules/src/base/workshop_synth.rs`；房间展示投影：`crates/dtnext-rules/src/base/workshop.rs`。
- 资源点产出与跨设施消费池：`crates/dtnext-rules/src/base/resource_points.rs`；转换关系由有类型的 `ResourceConversion` 表示并按依赖顺序投影。
- 回收站：`crates/dtnext-rules/src/base/recycle.rs`；使用内容包池和稳定抽样，但仍有 `TargetTags` 与额外池边界未校准。

## 仍未闭合的范围

1. **控制中枢字段投影**：`hire.spUp{base,up}`、`sSpeed`、`roomSpeed` 等子字段没有完整投影；当前主要保证规则计算和生产消费链，不声称客户端所有展示字段齐全。
2. **会客室倾向**：当前 `tendency.rs` 使用固定步长 `0.30`、最多 10 层；基础权重、暖机斜率、叠加上限及部分已拥有/未拥有倾向没有可靠官服对照。内容包描述没有说明“已拥有”按库存还是线索板判定，当前按板处理，待官服存档确认。载荷版本 35 已修正 `meet_team&char` 的同伴来源，并将 `control_clue_cost` 限定为放大会客室实际产生的倾向；这只收口作用域，不校准概率参数。
3. **加工站 DTO**：`activeBonus` 已投影九色鹿的已证实配置；`frate`、`fFix`、按配方的 `costFormula` 仍没有非空官服样本，不猜测数值。心情成本四字段（`cost`/`costRe`/`costForce`/`costDevide`）的 `limit`/`from`/`reduction`/`change`/`cost` 均为 **raw AP**（360000/点）：客户端用配方 `moodCost`（内容包 `ApCost`，raw AP）与 `limit`/`from` 比较，2024 官服响应 `account_syncStatus_res_1008` 的 `costRe.from=720000`、`change=-360000` 直接印证 2 点 / -1 点；旧投影误写点数，现已换算。条件技能在合成结算中有实现，不应据 DTO 空字段误判为全完成。合成 WAL 版本 3 已将铁匠天赋的成本与余料利用的副产物概率同时限定到异铁组产物 `30043`；版本 1/2 保留原作用域。
   - 2.7.91 内容包对照：配方 `26`（`30043`）与配方 `29`（`30033`）的基础心情成本都是 2 点；同时启用两条异铁组技能后，前者变为 1 点、副产物倍率 1.9，后者仍是 2 点、倍率 1.0。探针覆盖当前规则函数；历史 WAL 兼容仅经代码核对，未做整条日志回放。
   - 九色鹿蓄力已由合成 WAL v4 修正。官服进驻响应 `building_assignChar_res_1159.json` 与合成响应 `building_workshopSynthesis_res_1173.json` 显示：`activeBonus` 是技能配置，`status.workshop.bonus` 才是计数。因果的 `apCond` 为 `1440000` raw AP、`bonusNeed` 为 `40`；服务端已按同一结构投影，业报使用已知的 8 点/80 点档位。`frate`、`costFormula`、`fFix.asRarity` 仍没有非空样本，暂不据字段名猜测数值语义。
4. **回收站字段语义**：输出池 `TargetTags` 是 `vec<string>`，其中一些值能解析为物品 ID，但与加速输入表不是一一对应；不能把它当作回收输入过滤条件。2.7.91 客户端元数据将 `_LoadPoolItems` / `_FindDuplicates` 列在产物池详情弹窗类下，但本地映射未取得方法体，不能据此断言字段用途。请求与 `productList` 也未记录日常产物的输入来源。`IsNew`、`RecycleTwoPersonUnlockLevel` 同样仅确认存在，未确认应由服务端如何投影；额外池计数与提效软/硬上限仍缺官服状态对照。
5. **贸易概率**：2.7.91 的 `ShopFormulas` 是空的兑换配方表，不提供订单权重；`OrderLimit`（6/8/10）与 `OrderRarity`（1/2/3）是不同字段。基建载荷版本 36 的新常规订单使用后者选择权重表，当前包的普通订单行为不变。`trade_ord_wt&cost` 共 5 条 α、3 条 β，判档与内容包描述一致；[PRTS 贸易站 r448466](https://prts.wiki/w/罗德岛基建/贸易站?oldid=448466) 记录的暖机阈值后 α 55/30/15、α+α 65/22/13、β 与实测 α+β 85/10/5 与当前离散峰值表一致。该来源同时说明 α+β 的具体叠加模型未知；中间时段曲线、低等级站和更多组合仍未校准。
6. **建造时长数据**：已复核 schema `RoomData.BuildCost.Time` 为 `long`，现有内容包 13 类房间各相位均解码为 0（同结构的 `Items`/`Labor` 非空，排除解码缺失）；代码的 1 秒兜底不改变实际建造节奏。换包后若出现非零值，现有数据路径会直接使用。
7. **基建信赖生成**：时钟载荷版本 40 起按官服刷新点生成 normal/assist/private 气泡，旧 WAL 保持逐秒累积。活动室费率由真实档唯一非封顶样本确定（3000→93）；normal/assist 目前只有封顶样本，共用 1/32 费率与 100/500/125 上限是推断，仍需官服低氛围样本校准。之前记录的“气泡生成与 04:00/16:00 刷新未实现”已由版本 40 覆盖。
8. **旧 WAL**：本轮审计时 op 3/280 仍可重放；该实现现已移除，升级条件见[基建设计](../design.md#基建)。
9. **宿舍作用域与投影**：描述明确排除活动室使用者的全基建计数已由时钟载荷版本 37 修正。`dorm_rec_all&bd` 当前消费全基建资源池，参考实现按宿舍局部池，但 2.7.91 技能描述没有限定池范围；`dorm_rec_toone` 是否要求摩根同住也未由描述/PRTS 明确。`apCost.self`、`exclude` 与撤空会客室后的 `speed` 字段缺少有技能/空房官服存档，暂不推断投影语义。
10. **历史未标记 WAL**：版本 39 后新直达基建/干员养成请求会初始化当前技能投影，版本 40 后新基建同步会安装信赖气泡生成；更早的无时钟 `assignChar`、预设与养成日志仍按历史静态分支解释。此为有意保留的重放边界，不代表新请求继续走旧逻辑。

## 逐组清单

状态定义：A = 主效果已接入；B = 已接入但有边界；C = 启发式或未校准。每行按去掉 `[档位]` 后缀的技能组统计，`条目` 是该组在内容包中的档位行数。

| 设施 | 技能组 | 条目 | 状态 | 复核结论 |
| --- | --- | ---: | :---: | --- |
| CONTROL | `control_allCost_condChar` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_bd_spd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_clue_cost` | 3 | **C** | 会客室派系倾向采用固定权重步长；官服基础分布与叠加上限未校准。 |
| CONTROL | `control_clue_cost&faction` | 1 | **C** | 未拥有线索倾向采用固定权重步长；官服基础分布与叠加上限未校准。 |
| CONTROL | `control_clue_faction` | 1 | **C** | 指定派系倾向采用固定权重步长和暖机；概率斜率/上限未官服对照。 |
| CONTROL | `control_costToBD` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_dorm_bd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_dorm_rec` | 3 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_dorm_rec_tag` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_dorm_rec2` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_facCostReset` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_hire_spd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_hire_spd_all` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_hire_spd&bd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_meeting_bd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_meeting_spd&bd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_meeting&mp_cost` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_meeting&ord` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_aegir1` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_aegir2` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_bd` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_bd_cost_expand` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_bd&trade` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_bd2` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost` | 15 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost_double` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost_reset` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost&bd_up` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost&bd1` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost&bd2` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost&bd3` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost&faction` | 5 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_cost&faction2` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_expand_double` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_lonely` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp_psk` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_mp&meet_spd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_pow_bot` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_prod_bd_spd` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_prod_fraction` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_prod_spd` | 3 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_prod_tra_spd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_token_prod_spd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_token_prod_spd2` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_token_prod_spd3` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_token_tra_spd` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_tra_limit&spd` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_tra_limit&spd2` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_tra_limit&spd3` | 1 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_tra_spd` | 4 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_train_spd` | 3 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| CONTROL | `control_upMeetingSpeed` | 2 | **B** | 中枢效果已进入心情/全局速度/资源点消费链；但 hire.spUp、sSpeed、roomSpeed 等客户端字段未完整投影。 |
| DORMITORY | `dorm_bd_num` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_exchangeAp` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_hireToRecAll` | 4 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_powToRecAll` | 2 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all` | 18 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&bd` | 1 | **B** | 资源点恢复已接入，但当前按全基建资源池；参考实现按房间局部池，作用域差异保留。 |
| DORMITORY | `dorm_rec_all&group` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&lv` | 2 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&oneself` | 8 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&profession` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&single` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&tag` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&tired` | 2 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_all&unfull` | 3 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_bd_dungeon` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_bd_n1` | 2 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_bd_n1_n2` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_bd_n1_n3` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_oneself` | 8 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_oneself2` | 2 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_single` | 9 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_single_P` | 3 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_single_power` | 3 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_single&oneself` | 9 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_single&tag` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| DORMITORY | `dorm_rec_toone` | 1 | **B** | 按内容包术语名单选同宿舍目标；“推进之王必须同住”等独立条件未官服对照。 |
| DORMITORY | `dorm_recExcludeOther` | 1 | **A** | 心情恢复、目标选择、资源点/人数/等级条件和入住顺序已进入时间差结算。 |
| HIRE | `hire_spd` | 10 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd_bd_n1` | 1 | **B** | 资源点转换和心情耗尽清空路径已接入；跨状态边界的官服存档证据不足。 |
| HIRE | `hire_spd_bd_n1_n1` | 3 | **B** | 联络速度与招募位资源转换已接入；资源点累计/刷新边界未单独对拍。 |
| HIRE | `hire_spd_blitz` | 1 | **B** | 多资源点联络速度已接入；依赖资源池投影，内容包外部刷新边界未单独对拍。 |
| HIRE | `hire_spd_cost` | 15 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd_cost&char` | 2 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd_cost&clue` | 2 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd_cost&extra` | 1 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd_dorm&lv` | 2 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd_tag` | 1 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd&clue` | 6 | **A** | 联络速度、招募位、满库停工和跨会客速度链已接入。 |
| HIRE | `hire_spd&clue2` | 3 | **C** | 办公室产出次数驱动线索倾向已接入；概率参数仍受 tendency.rs 启发式限制。 |
| MANUFACTURE | `manu_bd_to_bd` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_constrLv` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_cost` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_cost_all` | 1 | **A** | 时钟 v32 起只抑制当前制造站干员自身耗心技能，不清零房间基础消耗；旧 WAL 仍按其版本口径重放。 |
| MANUFACTURE | `manu_formula_cost` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_limit` | 3 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_spd` | 18 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_spd_P` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_spd&bd` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_spd&cost` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_spd&cost_bd` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_spd&dorm&lv` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_formula_spd&limit&cost` | 3 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_bd` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_cost_min` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_limit&cost` | 11 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd` | 12 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_addition` | 5 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_addition&cost` | 1 | **B** | 生产力与心情落差条件已接入；同技能的容量/边界显示仍依赖通用投影，缺独立官服对拍。 |
| MANUFACTURE | `manu_prod_spd_bd` | 8 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_bd_n1` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_double` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_reduce` | 1 | **B** | 生产力和心情落差扣减进入通用计算；负向叠加与同组选择缺少独立官服样本。 |
| MANUFACTURE | `manu_prod_spd_train&lv` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_variable` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_variable2` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd_variable3` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&bd` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&fraction` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&limit` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&limit&bd` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&limit&cost` | 10 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&manu` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&power` | 3 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_prod_spd&trade` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_skill_change` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_skill_limit` | 1 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_skill_spd1` | 3 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MANUFACTURE | `manu_token_prod_spd` | 2 | **A** | 生产力、配方 Targets、仓容、暖机、资源点和跨设施条件已接入。 |
| MEETING | `meet_flag` | 5 | **C** | 线索倾向/已拥有或未拥有偏好进入 tendency.rs 启发式；基础分布、暖机斜率、叠加上限未取得可靠官服对照。 |
| MEETING | `meet_spd` | 14 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd_bd` | 3 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd_condChar` | 1 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd_ext&P` | 1 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd_hast` | 1 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd_notOwned` | 6 | **C** | 线索倾向/已拥有或未拥有偏好进入 tendency.rs 启发式；基础分布、暖机斜率、叠加上限未取得可靠官服对照。 |
| MEETING | `meet_spd_notOwned_P` | 1 | **C** | 线索倾向/已拥有或未拥有偏好进入 tendency.rs 启发式；基础分布、暖机斜率、叠加上限未取得可靠官服对照。 |
| MEETING | `meet_spd_notOwned&exchange` | 1 | **C** | 线索倾向/已拥有或未拥有偏好进入 tendency.rs 启发式；基础分布、暖机斜率、叠加上限未取得可靠官服对照。 |
| MEETING | `meet_spd_Owned` | 1 | **C** | 线索倾向/已拥有或未拥有偏好进入 tendency.rs 启发式；基础分布、暖机斜率、叠加上限未取得可靠官服对照。 |
| MEETING | `meet_spd&bd` | 4 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&clue` | 1 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&condChar_mustget` | 2 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&cost` | 3 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&cost_char` | 1 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&cost_condChar` | 6 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&exchange` | 3 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&sami` | 5 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_spd&team` | 13 | **B** | 搜集速度与条件分支已接入；线索概率/倾向仍受 heuristic 参数与缺少官服分布约束。 |
| MEETING | `meet_team` | 4 | **C** | 线索倾向/已拥有或未拥有偏好进入 tendency.rs 启发式；基础分布、暖机斜率、叠加上限未取得可靠官服对照。 |
| MEETING | `meet_team&char` | 1 | **C** | 载荷版本 35 已按同房其他干员所属派系施加倾向；基础分布、暖机斜率、叠加上限仍未取得可靠官服对照。 |
| POWER | `power_count` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_prod_spd_P` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_drone` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_rhine` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd` | 28 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd_ext&faction` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd_ext&tag` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd_P` | 2 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd_P2` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd&addition` | 2 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd&cost` | 2 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| POWER | `power_rec_spd&dorm&lv` | 1 | **A** | 无人机充能、资源/派系/设施条件和暖机已接入。 |
| RECYCLE | `recycle_spd&cost` | 6 | **B** | 时间差、提效、权重与累积阈值已接入；TargetTags、额外池计数及软/硬上限未取得官服对照。 |
| TRADING | `trade_cost` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_cost&bd2` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_against` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_closure` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_law` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_limit_count` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_limit_diff` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_limit&cost` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_limit&cost_P` | 4 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_limit&trade&lv` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_line_durin` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_line_gold` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_long` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_par&per` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_pepe` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd` | 8 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_bd` | 3 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_bd_n1` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_bd_n2` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_ext` | 4 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_par` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_variable` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_variable2` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd_variable3` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&cost` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&cost_P` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&dorm&lv` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&formula` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&gold` | 3 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&limit` | 15 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&limit_tag` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&limit&bd` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&meet` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&multiPar` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&par` | 2 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&share` | 5 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&tag` | 3 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_spd&wt` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_vodfox` | 1 | **A** | 订单效率、订单上限、特殊订单与违约/投资结算已接入。 |
| TRADING | `trade_ord_wt&cost` | 8 | **B** | 5 条 α、3 条 β；暖机阈值和峰值概率已接入。版本 38 按固定后的交付数计时；阈值前曲线、低等级站及未实测组合未校准。 |
| TRAINING | `train_cost&profession` | 6 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd` | 4 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_bd` | 1 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_bd&reduceTime` | 1 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_branches` | 1 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_doubleProf` | 9 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_doubleProf2` | 2 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_doubleProf3` | 3 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_power` | 1 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_power_down` | 1 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_reduceTime` | 2 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd_tag` | 7 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd&level` | 1 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd&profession` | 26 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd&profession2` | 30 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| TRAINING | `train_spd&profession3` | 15 | **A** | 专精速度、职业/标签条件、协助暖机减时与分支条件已接入。 |
| WORKSHOP | `workshop_formula_bonus1` | 1 | **B** | v4 因果按实际心情消耗和自然落空积点，满 40 点当次保底并保留余量；`activeBonus` 已按官服结构投影。 |
| WORKSHOP | `workshop_formula_bonus2` | 1 | **B** | v4 业报需精二以及基础 8 点配方，满 80 点当次保底；投影结构按因果样本和内容包档位生成。 |
| WORKSHOP | `workshop_formula_cost` | 3 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_cost&dorm` | 1 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_cost2` | 3 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_cost3` | 16 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_cost4` | 3 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_cost5` | 2 | **B** | 合成 WAL 版本 3 将 `workshop_formula_cost5[100]` 限定异铁组产物 `30043`；版本 1/2 保持历史行为。房间 DTO 字段仍未完整投影。 |
| WORKSHOP | `workshop_formula_device` | 9 | **B** | 合成 WAL 版本 3 将 `workshop_formula_device[021]` 限定异铁组产物 `30043`；版本 1/2 保持历史行为。房间 DTO 字段仍未完整投影。 |
| WORKSHOP | `workshop_formula_dorm` | 3 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_drop` | 4 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_free` | 1 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_frost` | 1 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_lolxh` | 1 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_probability` | 41 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_recovery` | 1 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_formula_rub` | 1 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_proc_cost` | 1 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_proc_probability` | 14 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |
| WORKSHOP | `workshop_proc_probability&ext` | 2 | **B** | 合成结算已接入；房间 DTO 的 frate、fFix、activeBonus、costFormula 等未完整投影，条件类不作全量显示对齐。 |

## 复核判定

- 当前状态应保持 **进行中/部分完成**，不能把 778 条内容包技能宣布为 778 条逻辑均已实现。
- 时间差推进主链路可作为下一轮增量工作的基线；优先级应为：会客室倾向参数、加工站 DTO/晶体字段、回收站池语义、控制中枢展示字段、贸易概率数据源。
- 本报告只记录当前源码和当前内容包能支持的结论；缺少官服证据的地方保留 B/C，不用猜测填平。

生成依据：`building_data.Buffs` manifest/index、`dtnext-rules` 当前实现、`docs/audit/building.md`、`docs/audit/building-2026-11-17.md`、`docs/design.md`.
