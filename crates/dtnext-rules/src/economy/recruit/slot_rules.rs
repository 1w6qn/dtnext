use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::BUILDING_TABLE;

pub(super) enum Gate {
    StagePassed { id: String },
    OfficeCompletedLevel { level: i64 },
}

fn main_stage(package: &Package, code: &str) -> Option<String> {
    const KIND: &str = "enum__Torappu_StageType";
    const DIFFICULTY: &str = "enum__Torappu_LevelData_Difficulty";
    let main = package.enum_value(KIND, "MAIN")?;
    let normal = package.enum_value(DIFFICULTY, "NORMAL")?;
    let mut ids = package.keys(STAGE_TABLE, STAGES_CONTAINER)?.into_iter().filter(|id| {
        package.record(STAGE_TABLE, STAGES_CONTAINER, id).is_some_and(|stage| {
            stage.str("Code") == Some(code)
                && stage.i64_or_zero("StageType") == main
                && stage.i64("Difficulty") == Some(normal)
        })
    });
    let first = ids.next()?;
    ids.next().is_none().then_some(first)
}

fn load(package: &Package) -> Option<Vec<Gate>> {
    let constants = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?;
    let labels = constants.list("NormalRecruitLockedString")?;
    // 旧字段仍由客户端用来确定招募槽位数量，不是购买价格。
    let slots = constants.list("NormalGachaUnlockPrice")?.len();
    if slots == 0 || slots != labels.len() { return None }
    (0..slots).map(|i| {
        let text = labels.str(i)?.trim();
        let requirement = text.strip_suffix("后解锁")?;
        if let Some(code) = requirement.strip_prefix("通关").filter(|code| !code.is_empty()) {
            return Some(Gate::StagePassed { id: main_stage(package, code)? });
        }
        let office = requirement.strip_prefix("人力办公室")?.strip_suffix("级")?;
        let level = office.parse::<i64>().ok()?;
        let phases = package.record(BUILDING_TABLE, "Rooms", "HIRE")?.list("Phases")?;
        (level > 0 && usize::try_from(level).ok()? <= phases.len())
            .then_some(Gate::OfficeCompletedLevel { level })
    }).collect()
}

pub(super) fn rules(package: &Package) -> std::sync::Arc<Option<Vec<Gate>>> {
    package.cached_projection(|| load(package))
}
