mod anchors;
mod cadence;
mod conflicts;
mod damage;
mod dynamic;
mod ordering;
mod projection;
mod quantities;
mod record;
mod spawns;
mod summons;
mod thresholds;
mod timing;

use crate::{Catalog, Entry};
use anyhow::Result;
use damage::{Changes, Study};
use dtnext_data::resources::sha256;
use dtnext_plan_stream::Budget;
use serde::Serialize;
use serde_json::{Value, json};
use spawns::{Schedule, SpawnScore};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use timing::{Overview, Sample, Timing};

type Spawns = BTreeMap<String, u64>;

#[derive(Default, PartialEq)]
struct Observed {
    version_recorded: bool,
    battle_end: bool,
    aggregate: bool,
    result: Option<bool>,
    spawned: Spawns,
    spawn_order: Vec<String>,
    finished: Spawns,
    killed: Spawns,
    leaked: Spawns,
    summon_finishes: Spawns,
    unharmful_finishes: Spawns,
    nonstandard_finishes: usize,
    operations: Vec<Value>,
    kills: u64,
    leaks: u64,
    other_finishes: u64,
    changes: Changes,
}

#[derive(Default, Serialize)]
struct Partition {
    groups: usize,
    battles: usize,
    unbound_resources: usize,
    shared_levels: usize,
    random_schedules: usize,
    spawns: SpawnScore,
    dynamic_spawns: dynamic::Summary,
    timing: Timing,
    cadence: cadence::Cadence,
    wall_clock: anchors::Check,
    projection: projection::Study,
    hp_threshold: thresholds::Study,
    damage: Study,
}

impl Partition {
    fn add(&mut self, schedule: Schedule, obs: Observed, sample: Sample, split: &str) -> Value {
        self.battles += 1;
        self.unbound_resources += usize::from(!obs.version_recorded);
        self.shared_levels += usize::from(schedule.candidates.len() > 1);
        self.random_schedules += usize::from(schedule.random);
        let (spawns, compatible) = self.spawns.compare(&schedule, &obs);
        let dynamic_spawns = self.dynamic_spawns.add(&schedule, &obs, &sample);
        let cadence = self.cadence.add(
            &schedule.asset,
            schedule.random,
            schedule.slots.as_deref().filter(|_| compatible),
            &sample.spawn,
        );
        let exit = self
            .timing
            .add(&sample, schedule.slots.as_deref().filter(|_| compatible));
        let anchors = self
            .wall_clock
            .add(&sample.clock, &schedule, &obs, compatible);
        let damage = self.damage.add(&schedule, &obs);
        let mut report = json!({"split":split,"asset":schedule.asset,"stage_candidates":schedule.candidates,
            "seed":schedule.seed,"resource_version_recorded":obs.version_recorded,
            "battle_end":obs.battle_end,"aggregate":obs.aggregate,"random_schedule":schedule.random,
            "spawns":spawns,"observed":obs.spawn_order.len(),"operations":obs.operations,
            "kills":obs.kills,"leaks":obs.leaks,"other_finishes":obs.other_finishes,
            "damage":damage,"dynamic_spawns":dynamic_spawns});
        if let Some(travel) = sample.clock.travel(&schedule, &obs) {
            report["travel"] = travel;
        }
        if let Some(v) = anchors {
            report["wall_clock"] = v;
        }
        if let Some(exit) = exit {
            report["exit_to_battle_end"] = exit;
        }
        if let Some(cadence) = cadence {
            report["spawn_clock"] = cadence;
        }
        report
    }
}

fn inputs(path: &Path) -> Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(vec![path.to_owned()]);
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("ark-battle-truth-")
            && name.ends_with(".jsonl")
            && entry.file_type()?.is_file()
        {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

pub fn distill(c: &Catalog, path: &Path, budget: &Budget) -> Result<Value> {
    let files = inputs(path)?;
    let index = record::index(c);
    let mut groups = BTreeMap::<String, Vec<(Schedule, Observed, Sample)>>::new();
    let mut overview = Overview::default();
    let mut controls = projection::Controls::default();
    let mut travel_only = Vec::new();
    let mut stage_spawn_conflicts = Vec::new();
    let mut by_client_version = BTreeMap::new();
    let mut excluded = BTreeMap::<&str, usize>::new();
    let mut processed = 0;
    for path in &files {
        if budget.should_stop() {
            break;
        }
        let mut sample = Sample::default();
        let mut conflict = None;
        let exclusion = match record::read(
            c,
            path,
            &index,
            budget,
            &mut by_client_version,
            &mut sample,
            &mut conflict,
            &mut controls,
        ) {
            Ok((schedule, obs)) if !obs.aggregate && !obs.battle_end => {
                if let Some(candidates) = sample.clock.travel(&schedule, &obs) {
                    travel_only.push(json!({"asset":schedule.asset,"seed":schedule.seed,
                        "stage_candidates":schedule.candidates,"resource_version_recorded":obs.version_recorded,"travel":candidates}));
                }
                overview.add(&sample, true);
                Some("incomplete_capture")
            }
            Ok((schedule, obs)) => {
                let key = sha256(&serde_json::to_vec(&(
                    &c.client_version,
                    &schedule.asset,
                    schedule.seed,
                ))?);
                let group = groups.entry(key).or_default();
                let duplicate = group
                    .iter()
                    .any(|(s, o, _)| s.candidates == schedule.candidates && *o == obs);
                overview.add(&sample, duplicate);
                if duplicate {
                    Some("duplicate_observation")
                } else {
                    group.push((schedule, obs, sample));
                    None
                }
            }
            Err("interrupted") => break,
            Err(reason) => {
                sample.broken |= matches!(reason, "open_failed" | "read_failed");
                overview.add(&sample, true);
                Some(reason)
            }
        };
        if let Some(mut row) = conflict {
            row["file_index"] = processed.into();
            row["excluded_reason"] = json!(exclusion);
            stage_spawn_conflicts.push(row);
        }
        if let Some(reason) = exclusion {
            *excluded.entry(reason).or_default() += 1;
        }
        processed += 1;
    }
    let train_groups = if groups.len() < 2 {
        groups.len()
    } else {
        groups.len() - groups.len().div_ceil(5)
    };
    let mut training = Partition::default();
    let mut holdout = Partition::default();
    let mut battles = Vec::new();
    for (i, group) in groups.into_values().enumerate() {
        let (partition, split) = if i < train_groups {
            (&mut training, "training")
        } else {
            (&mut holdout, "holdout")
        };
        partition.groups += 1;
        let unique = group.len() == 1;
        for (schedule, obs, sample) in group {
            let timing = partition
                .projection
                .add(&schedule, &obs, &sample, &controls, unique);
            let thresholds = partition
                .hp_threshold
                .add(&schedule, &obs, &sample, &controls, unique);
            let mut battle = partition.add(schedule, obs, sample, split);
            battle["projection"] = timing;
            if let Some(result) = thresholds {
                battle["hp_threshold"] = result;
            }
            battles.push(battle);
        }
    }
    let status = if processed < files.len() {
        "interrupted"
    } else if holdout.groups == 0 {
        "insufficient"
    } else {
        "observations_only"
    };
    Ok(
        json!({"format":"dtnext-distillation-v1","status":status,"files":files.len(),"processed":processed,
        "by_client_version":by_client_version,"excluded":excluded,"clock_overview":overview.report(),
        "client_version":c.client_version,"release":c.release,"version":c.version,"package":c.package_hash(),
        "context":c.context,"model":crate::MODEL,
        "split":"按客户端版本、地图和种子的 SHA-256 排序，同组整局不跨集合。至少两组时留出末尾 20%（向上取整）。",
        "training":training,"holdout":holdout,"damage_rules":damage::rules(&training.damage, &holdout.damage),
        "spawn_order_rule":ordering::select(&training.spawns.ordering,&holdout.spawns.ordering),
        "spawn_clock_rule":cadence::select(&training.cadence,&holdout.cadence),
        "branch_count_limit":crate::variants::MAX_CASES,"battles":battles,
        "travel_without_terminal":travel_only,
        "stage_spawn_conflicts":stage_spawn_conflicts,
        "scope":[
            "训练与留出只使用同客户端版本、从开局到结束且序号连续、报告零丢失的记录。缺资源版本的记录只作探索性对照。",
            "hp_threshold 仅对共用地图、固定同排程、全部常规击杀（reason=2）的候选关卡做观测诊断。按敌人类型与实例号累计非元素物理、法术和真实掉血，要求各类型的计划、出生、击杀和受击实例数相等，排除回血、复活、特殊退场和不完整的目标记录。",
            "假定各实例从满血开始、末次负 delta 为致死一击，则末次之前的累计损失 < 候选初始 HP ≤ 含末次的累计损失。HP 取各关卡内容与上下文计算值。击杀回调缺实例号，seq 只表示记录顺序。唯一吻合也不确证难度、实际生命或死亡时点，不反选关卡或改动其他评分。paired_next_battle 仅作同种子、可见阵容与操作一致的独立记录旁证，不增加主样本数。",
            "整局出怪差异只统计有明文胜利结算的记录。战斗关闭、结算耗时、击杀数和退场守恒均不能单独证明胜利。",
            "按已见 spawn 数截取计划前缀，分别核对敌人计数和记录顺序。未观察的尾部不算漏刷。召唤、同帧排序、阶段变化及随机算法均可能带来差异。",
            "stage_spawn_conflicts 按原始文件列出关卡候选间的数量、原顺序或预约槽位差异。file_index 从 0 起。excluded_reason 保留原排除原因，空值表示仍按候选共识计入研究。逐候选核对不认定实际关卡，不参与统计或去重。",
            "各候选的 spawns.observed_prefix.dispatch 按原始预约顺序对照出生回调。dispatch_tail 另按预约前缀比较数量，列出重叠区最后一处顺序差异、未观测的计划尾部和超出计划的记录尾部。summons 单独检验扣除带标记的退场后是否可行。",
            "出生事件只含敌人类型，seq 是回调写入顺序。未提供实例或权威出生帧，重复类型按第几次出现关联候选槽位，不代表同一实例。波次、片段、动作、序号及记录索引均从 0 起，wave_tick 与 fragment_start_tick 相对本波开始。",
            "同帧重排仅在同波同一计划帧内交换。截断末组允许观察该组的任意子集。总数和类型相同但仍不兼容时，标为跨帧或跨波冲突。每波起点受场上状态影响，未推算绝对逻辑帧。",
            "只在同帧重排可解释的局检验稳定次序。完整且含不同类型的组才计入信息组，训练集先按命中组数、再按含信息组的整段前缀命中局数选规则，平局按列出顺序。track 是本地轨迹序号。fragment_partition 使用客户端队列的片段内预约顺序。dispatch 另按预约时刻对整波出场排序，包含跨计划帧提前的出场，汇总排除有随机分支和无观测的局。客户端 2.8.01 的 Scheduler 将出场、预览与提示按时间排序。队列的时间推进、波次交接和动态分支仍待逐帧验证。留出局不参与规则选择。",
            "extra 使用已见数量超出所选方案整局计划的部分。召唤和无害标记取自退场，可能重叠。summon_finish_overlap 是按类型可对应的数量上界，未给任何出生事件补标召唤。",
            "summons 只在出生与退场按类型和总量均守恒时，按退场中的 isSummon 标记扣除对应数量。prefix_possible 核对扣除后的类型数量能否与预约队列前缀相同，且能否按顺序嵌入原始出生序列。ambiguous_slots 表示最早、最晚两种嵌入不一致的槽位数。保留原始差异，不用于修正帧时标。集成战略缺少 rogue_battle 时，排程按本地普通待战事件的默认 0 种子和空箱表独立试算，不认定真实分支。",
            "dynamic_spawns 是独立诊断。只检查本关实际环境、可见预置装置或排程父敌人的生效技能支持的类型，不改原始回调、去重、分组、时钟和规则评分。null 表示没有绑定的来源。marked_or_adjacent 采用该类型带召唤标记的退场数，梦境通讯另核对紧邻干员部署之前且 observedTick 相同的出生；两者不累加。",
            "trigger_hypothesis 未证实，额外假设一次脚本放置、钢笔首次实际掉血、开场积雪银凇装置施法各产生一次对应出生。只对照数量与先后，不以时差选取事件。入戏状态、汲取引导完成次数缺失时只使用退场标记，不用计划与实测的差额补齐。observedTick 是回调时标，不能确定真实触发帧。两种对照均按类型扣除，再用预约序列的双向嵌入检查余下前缀。order_only 单看顺序，数量不合仍判前缀不符。ambiguous_slots 大于零时无法唯一确定出生槽位。即使能对齐，也不证实触发关系、退场守恒或通关。",
            "branch_counts 仅比较已建模的正权重组合和关联动作的整局类型计数，不校验出现时机或真实选项。各类型上界不保证可同时达到。中间组合超过限额时仅按上界排除，未知为 null。",
            "生命耗尽是按候选关卡初始生命与漏怪代价计算的条件性判断。退场守恒按敌人 ID 汇总，退出记录缺少实例，不能按回调先后配对。",
            "仅纳入双方 ID、实例明确的干员与敌人间非元素物理或法术事件。按来源、类型、暴击分别取训练集倍率万分位众数，平票取较小值。留出集不参与拟合。",
            "原始倍率为 -delta / originValue。护甲假设倍率为 (-delta + 防御) / (originValue + 防御)。按物理原值加防御、法术原值除以抗性后比例估计未减伤原值，按百分之一单位统计。只使用候选一致的防御或法抗，不推断实际攻击力。",
            "按敌人实例汇总原始伤害并与候选标称生命范围对照。超出标称生命不证明实际过量击杀，护盾、治疗和技能可能影响结果。零变化不等于闪避，缺少独立闪避与完整出手记录。",
            "clock_overview 按原始文件计数，包含训练、留出及排除文件，可能重复同局。版本、关卡和关闭原因仅供观察，不扩大规则研究样本。possible_direct_rows 只查顶层整数时标候选，不能证实逻辑帧。",
            "exit_to_battle_end 只配对按记录顺序最后一次 kill、leak 或 enemy_finish 与唯一的 battle_end，取后者 observedTick 减前者。不用 aggregate 或 end 补位。保留负差，p10 和 p90 使用最近秩。",
            "spawn_intervals 只使用同帧重排可解释的相邻出生。跨波次不比较，间隔为正时两端都须为单独的出怪。差值为回调观测间隔减本地计划间隔。同一计划帧可查观测散布，同一动作重复可查出怪间隔，同片段不同动作与片段边界可查调度衔接。",
            "wall_clock 在完整单波、出场可对齐且无随机分支的局中，试取每秒 30、60、120、240、480、960 帧。按出生预约预测与 capturedAtMs 之差查找唯一最长匀速尾段。保留至少两次出场且两两间隔误差均小于半帧的尾段。",
            "terminal_hypothesis 要求每个锚点估出的末次退场帧一致，退场守恒且无召唤和无害标记，末次出生至该事件的回调不能早于估计。battle_end 和 aggregate 分开统计。consistent_tail 另要求至少三个出生锚点，末段所有事件的最大回调滞后不超过锚点处最大滞后，用来排除明显变速。墙钟只用于比较假设，末次出生后的变速及绝对偏移仍然未知，不生成官方逻辑帧。",
            "projection 在单波、无随机和特殊退场、按预约顺序完全吻合的记录中复用匀速尾段，还要求至少三个不同的预约时刻，跨度至少一秒。排除早段的原因可含变速和抖动。时标倒退、事件回调早于整个投影区间或滞后超过锚点上限时拒绝。锚内与最后出生之后的延伸分列，尾段不一致时只统计锚内。",
            "投影按每个锚点的预约时刻加 capturedAtMs 差乘候选速度后取整，保留所有锚点给出的最小和最大值。区间相对本地排程，不能排除未知时钟偏移或锚间变速，也不代表实测逻辑帧。terminal_after_exit 用终局回调读数减末次退场投影，终局回调本身仍有延迟。",
            "projection 的命中只取有实例号、来源和目标明确的干员对敌物理或法术掉血。same_target 限同一干员实例相邻两次命中同一敌人实例。cast_to_first_hit 是同实例最近施法回调至下一次命中，不证明该技能造成伤害。均非出手时点。单局仅列命中最多的六名干员和各自前六种唯一间隔及出现次数。",
            "paired_next_battle 只旁证同组唯一主样本。另份须有独立 battle_end、完整序号、零丢失、同关同种子、可见队伍及操作顺序参数一致，仍按 next_battle 排除，不加入训练和留出评分。操作帧及完整养成未知。按干员逐次比对完全相同的目标类型、伤害类型、暴击和数值序列，跨记录不按实例号认定同一单位。unique_equal 含尾段假设，bracketed_unique_equal 仅计两边都在锚内的唯一相等投影。",
            "travel 仅列出完整单波且按队列假设的预约顺序与出生记录一致的记录，在至少三个连续匀速锚点覆盖的尾段中，将漏敌墙钟估计与同类型固定路线的无干扰抵达时刻比较。仅当所有关卡候选推算一致时保留。closest 按帧差绝对值列并列最近者，不配对实例，可能多次引用同一槽位。未知阻挡、减速、技能、变速或回调延迟均可能改变结果。travel_without_terminal 只有漏敌观测，没有结算，不计入训练或留出。",
            "observedTick 是回调处理时的延迟观测，差值受采样、队列和时钟重置影响。以上间隔只供核查，不作为逻辑帧、不插值、不修改模拟参数，也不能证明真实随机数序列。"
        ]}),
    )
}
