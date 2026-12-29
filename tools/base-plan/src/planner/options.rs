use super::*;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct Options {
    pub start: Option<i64>,
    pub hours: i64,
    pub shift_hours: i64,
    pub beam: usize,
    pub branches: usize,
    pub refine_rounds: usize,
    pub gold_reserve: Option<i64>,
    pub max_drones: i64,
    pub boost_beam: usize,
    pub drain_natural_drones: bool,
    pub shift_pattern: Vec<i64>,
    pub visit_schedule: Option<VisitSchedule>,
    pub objective: Objective,
    pub lmd_weight: i64,
    pub exp_weight: i64,
    pub min_lmd: i64,
    pub min_exp: i64,
    pub end_gold_reserve: Option<i64>,
    pub max_drones_per_shift: Option<i64>,
    pub drone_priority: DronePriority,
    pub default_production: Option<Production>,
    pub room_production: BTreeMap<String, Production>,
    pub change_staff: bool,
    pub locked_rooms: BTreeSet<String>,
    #[serde(skip_serializing_if = "DailyOptions::is_empty")]
    pub daily: DailyOptions,
    pub max_staff_rooms_per_shift: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_total_staff_room_changes: Option<usize>,
    pub orundum: Option<OrundumPlan>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            start: None,
            hours: 48,
            shift_hours: 8,
            beam: 4,
            branches: 24,
            refine_rounds: 0,
            gold_reserve: None,
            max_drones: 0,
            boost_beam: 3,
            drain_natural_drones: false,
            shift_pattern: Vec::new(),
            visit_schedule: None,
            objective: Objective::Lmd,
            lmd_weight: 1,
            exp_weight: 1,
            min_lmd: 0,
            min_exp: 0,
            end_gold_reserve: None,
            max_drones_per_shift: None,
            drone_priority: DronePriority::TradeFirst,
            default_production: None,
            room_production: BTreeMap::new(),
            change_staff: true,
            locked_rooms: BTreeSet::new(),
            daily: DailyOptions::default(),
            max_staff_rooms_per_shift: None,
            max_total_staff_room_changes: None,
            orundum: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Objective {
    #[default]
    Lmd,
    Experience,
    Balanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DronePriority {
    TradeFirst,
    ExperienceFirst,
    ExperienceOnly,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Production {
    Mode(ProductionMode),
    Formula(ExactFormula),
    Formulas(RecipeChoices),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExactFormula {
    pub formula: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductionMode {
    Keep,
    Gold,
    Experience,
    Auto,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeChoices {
    pub formulas: Vec<String>,
}

impl Options {
    pub(super) fn uses_drones_or_orundum(&self) -> bool {
        self.max_drones != 0 || self.drain_natural_drones || self.orundum.is_some()
    }

    pub(crate) fn validate(&self) -> Result<schedule::Schedule<'_>> {
        ensure!(
            (1..=168).contains(&self.hours) && (1..=24).contains(&self.shift_hours),
            "hours must be 1..=168 and shift-hours 1..=24"
        );
        ensure!(
            (1..=12).contains(&self.beam) && (2..=96).contains(&self.branches),
            "beam must be 1..=12 and branches 2..=96"
        );
        ensure!(self.refine_rounds <= 6, "refine-rounds must be 0..=6");
        ensure!(
            self.max_total_staff_room_changes.is_none_or(|n| n <= 4096),
            "max_total_staff_room_changes must be 0..=4096"
        );
        ensure!(
            !self.drain_natural_drones || self.max_drones == 0,
            "natural drones and a fixed drone budget cannot be combined"
        );
        ensure!(
            (0..=2000).contains(&self.max_drones),
            "max-drones must be 0..=2000"
        );
        ensure!(
            (1..=8).contains(&self.boost_beam),
            "boost-beam must be 1..=8"
        );
        ensure!(
            self.shift_pattern.len() <= 24
                && self.shift_pattern.iter().all(|h| (1..=24).contains(h)),
            "shift_pattern must contain at most 24 intervals of 1..=24 hours"
        );
        for production in self
            .default_production
            .iter()
            .chain(self.room_production.values())
        {
            if let Production::Formulas(list) = production {
                let distinct: BTreeSet<_> = list.formulas.iter().collect();
                ensure!(
                    (1..=8).contains(&list.formulas.len())
                        && distinct.len() == list.formulas.len()
                        && list.formulas.iter().all(|r| !r.is_empty()),
                    "formula choices must contain 1..=8 distinct formula IDs"
                );
            }
        }
        ensure!(
            self.min_exp >= 0
                && (self.orundum.is_some() || self.min_lmd >= 0)
                && self.end_gold_reserve.is_none_or(|b| b >= 0),
            "min_exp and end_gold_reserve cannot be negative; a negative min_lmd requires orundum"
        );
        ensure!(
            (0..=1000).contains(&self.lmd_weight)
                && (0..=1000).contains(&self.exp_weight)
                && (self.lmd_weight > 0 || self.exp_weight > 0),
            "weights must be 0..=1000 and not both zero"
        );
        ensure!(
            self.max_drones_per_shift
                .is_none_or(|d| (0..=2000).contains(&d)),
            "max_drones_per_shift must be 0..=2000"
        );
        schedule::validate(self)
    }
}
