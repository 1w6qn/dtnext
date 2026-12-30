use anyhow::{Context, Result, ensure};
use dtnext_data::Package;
use serde::{Deserialize, Serialize};
use serde_json::Number;

mod basement;
mod resolve;
mod sandbox;
pub use crate::stage::racing::{RacingEnemyData, RacingInput};
pub(crate) use sandbox::RushSpawn;
pub use sandbox::SandboxBattle;

pub const HELP: &str = r#"本局已生效的额外条件 JSON。默认 {}。示例
{"conditions":[{"source":"difficulty","id":"elite","runes":[{"key":"enemy_attribute_mul","blackboard":[{"key":"max_hp","value":0.2},{"key":"selector.enemy_level_type","valueStr":"ELITE|BOSS"}]}]}]}
敌人出生偏移使用关卡 RandomSeed，独立于战斗种子。关卡没有固定种子时，可用 {"map_seed":1234} 传入该局实际的地图种子。缺失时采用中心点试算并保留缺口。覆盖关卡自带种子会标记为假设条件。
集成战略可传 {"rogue_battle":{"seed":0,"boxInfo":{"trap_066_rarebox":1},"chestCnt":0,"goldTrapCnt":0}}，取本局 pending[0].content.battle。未提供时按本地普通开战的缺省值 0 和空箱表试算并标记，无法据此确认实际模式分支。排程使用独立模式随机流。
生息演算 V3 可传 {"sandbox_battle":{"base_placed_tick":0}} 指定基地放置的逻辑帧，0 表示开局已放置。
生息演算 V2 赛虫用 --modes inspect --stage sandbox_1_88 查看起跑槽、路线、随机动作和未模拟项。另加 --context 文件可核对开赛名单。JSON 顶层字段 racing 对应本局 RacingInput，内含 sandboxTopicId、nodeId、stageId、enemyDataList。每个参赛者按实际起跑顺序提供 instId、isMine、enemyKey、maxRacingSpeed、racingAcceleration、maxRacingHp、endurance、massLevel、talentBlackboards。保留开赛参数原值，无需换算。天赋黑板缺失会单列缺口。静态地图只能查节点是否出现，无法确认本局节点与赛道绑定。此诊断不接受 --observation 或 --variant，不推演比赛名次。
生息演算 V2 在 sandbox_1_26 可传 {"sandbox_battle":{"rush_group":"deer_god"}}。来袭组用本主题 EnemyGroupKey，默认满编。分支有多条候选路线时，按 BranchId 指定本局使用的 ExtraRoutes 下标。例如 {"sandbox_battle":{"rush_group":"messenger_group","rush_routes":{"normal_route1":0},"rush_remaining":[2]}}。rush_remaining 依次为组内各 Enemy 行的剩余数，含已清空的行，按各行前若干个名义时点试算。剩余单位原有伤势、重排时间和陌域敌人替换未在此输入中推断。
source 取 difficulty、relic、tool、node、basement_npc、skill 或 other。缺省 runes 时按当前内容包查找具备完整词条的来源，例如 {"conditions":[{"source":"relic","id":"rogue_6_relic_legacy_33"}]}。无法确认整组效果时列为缺口。也可用 runes 显式指定已生效的词条。先处理关卡规则，再处理额外条件，同一属性按下述公式合并，其余规则按数组顺序处理。
生息演算 V3 基地用 {"conditions":[{"source":"basement_npc","id":"sandbox_2/basenpc_xbhung_enemy"}]} 逐项列出本局已生效的基地 NPC。必须指定主题和 NpcId，词条由同版内容包提供，回读方案时重新核对。名单按 ID 排序后在其他条件之后生效，仅启用本级基地已有的隐藏组，不推断招募状态或基地结局。
来源不唯一时写主题/ID，例如 node 的 sandbox_1/node_upgrade_scout 和 difficulty 的 sandbox_2/difficulty_2。生效于单人的 tool 还需指定干员，例如 sandbox_1_food_31@char_264_f12yin，强化和配料另行指定。
char_attribute_add / enemy_attribute_add 为固定加值。此文件中 char_attribute_mul / enemy_attribute_mul 为相对增量，0.2 表示提升 20%，-0.5 表示减半。额外条件共用集成战略的叠加方式，属性值 =（关卡结算值 + 固定加值之和）×（1 + 相对增量之和）× 独立倍率之积，再计入面板加值与天赋。共有属性为 max_hp、atk、def、magic_resistance、attack_speed。干员另有 cost、block_cnt、respawn_time（秒），敌人另有 move_speed。
valueStr 可指定 selector.char、selector.profession（如 warrior|sniper）、selector.enemy、selector.enemy_exclude、selector.enemy_level_type（NORMAL、ELITE、BOSS）。同个筛选器内用 | 表示任选，不同筛选器同时匹配。
level_init_cost_add、level_char_limit_add、level_life_point_add 和 char_respawntime_add（秒）用 value。char_skill_cost_mul、char_respawntime_mul 用直接倍率 scale。global_buff_stack 的 key=modify_sp[born] 用 sp 增加部署初始技力。
global_buff_normal 的 key=enemy_atk_down、enemy_max_hp_down、enemy_def_down、enemy_move_speed_down 在对应属性中填直接倍率，enemy_attack_speed_down 填攻速加值。仅调整已建模的技能。未展开的来源和未支持的效果列入警告。"#;

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BattleContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_seed: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rogue_battle: Option<RogueBattle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_battle: Option<SandboxBattle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub racing: Option<RacingInput>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct RogueBattle {
    pub seed: i32,
    pub chest_cnt: u32,
    pub gold_trap_cnt: u32,
    pub box_info: std::collections::BTreeMap<String, u32>,
}

impl BattleContext {
    pub fn is_empty(&self) -> bool {
        self.map_seed.is_none()
            && self.rogue_battle.is_none()
            && self.sandbox_battle.is_none()
            && self.racing.is_none()
            && self.conditions.is_empty()
    }

    pub(crate) fn has_mode_input(&self, table: &str) -> bool {
        !self.conditions.is_empty()
            || (table == "sandbox_perm_table"
                && (self.racing.is_some()
                    || self.sandbox_battle.as_ref().is_some_and(|sb| {
                        sb.base_placed_tick.is_some() || sb.rush_group.is_some()
                    })))
    }

    pub(crate) fn resolved(&self, pkg: &Package) -> Result<Self> {
        let mut out = self.clone();
        if let Some(sandbox) = &self.sandbox_battle {
            sandbox.validate()?;
            if *sandbox == SandboxBattle::default() {
                out.sandbox_battle = None;
            }
        }
        if let Some(racing) = &out.racing {
            ensure!(
                out.rogue_battle.is_none() && out.sandbox_battle.is_none(),
                "mixed_racing_battle_modes"
            );
            racing.validate()?;
        }
        let mut missing = std::collections::BTreeSet::new();
        for c in self.conditions.iter().filter(|c| c.needs_resolution()) {
            let table = match c.source {
                Source::Difficulty => {
                    if pkg.table("roguelike_topic_table").is_none() {
                        missing.insert("roguelike_topic_table");
                    }
                    "sandbox_perm_table"
                }
                Source::Relic => "roguelike_topic_table",
                Source::Node | Source::Tool | Source::BasementNpc => "sandbox_perm_table",
                _ => continue,
            };
            if pkg.table(table).is_none() {
                missing.insert(table);
            }
        }
        let extra = if missing.is_empty() {
            None
        } else {
            let p = Package::open_tables(&pkg.root, &missing.into_iter().collect::<Vec<_>>())?;
            ensure!(
                p.content_hash == pkg.content_hash,
                "模式条件与当前内容包不一致"
            );
            Some(p)
        };
        for c in out.conditions.iter_mut().filter(|c| c.needs_resolution()) {
            let mut rules = resolve::resolve(pkg, c)?;
            if rules.is_none()
                && let Some(pkg) = &extra
            {
                rules = resolve::resolve(pkg, c)?;
            }
            if c.source == Source::BasementNpc {
                let runes = rules.with_context(|| format!("unresolved_basement_npc:{}", c.id))?;
                ensure!(
                    c.runes.is_empty() || c.runes == runes,
                    "basement_npc_rune_mismatch:{}",
                    c.id
                );
                c.runes = runes;
            } else if let Some(runes) = rules {
                c.runes = runes;
            }
        }
        out.order_basement_npcs()?;
        Ok(out)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub source: Source,
    pub id: String,
    #[serde(default)]
    pub runes: Vec<Rune>,
}

impl Condition {
    fn needs_resolution(&self) -> bool {
        self.runes.is_empty() || self.source == Source::BasementNpc
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Difficulty,
    Relic,
    Tool,
    Node,
    BasementNpc,
    Skill,
    Other,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Difficulty => "difficulty",
            Self::Relic => "relic",
            Self::Tool => "tool",
            Self::Node => "node",
            Self::BasementNpc => "basement_npc",
            Self::Skill => "skill",
            Self::Other => "other",
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rune {
    pub key: String,
    #[serde(default)]
    pub blackboard: Vec<Parameter>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Parameter {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_str: Option<String>,
}
