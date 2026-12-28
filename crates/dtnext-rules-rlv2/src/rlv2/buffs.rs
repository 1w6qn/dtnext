//! Phase-scoped interpretation of native and virtual Key/Blackboard effects.
//! Projection never mutates a run, manufactures a collectible or marks an award claimed.
use dtnext_rules_core::prelude::*;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Stack {
    Sum,
    Min,
    Max,
    First,
}

impl Stack {
    fn reduce(self, mut matching: impl Iterator<Item = f64>) -> Option<f64> {
        let first = matching.next()?;
        Some(match self {
            Self::Sum => matching.fold(first, |v, n| v + n),
            Self::Min => matching.fold(first, f64::min),
            Self::Max => matching.fold(first, f64::max),
            Self::First => first,
        })
    }
}

macro_rules! phases {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Phase { $($variant),+ }
        impl Phase {
            pub(super) const fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }
            fn parse(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}
phases! {
    Opening => "opening",
    Battle => "battle",
    AfterBattle => "afterBattle",
    BattleReward => "battleReward",
    Map => "map",
    EnterFloor => "enterFloor",
    EnterNode => "enterNode",
    EnterSpecialArea => "enterSpecialArea",
    EnterViewpoint => "enterViewpoint",
    EnterSafeHouse => "enterSafeHouse",
    Recruit => "recruit",
    Settlement => "settlement",
    Shop => "shop",
    ShopDice => "shopDice",
    SkyShop => "skyShop",
    Copper => "copper",
    CopperDraw => "copperDraw",
    Totem => "totem",
    Mutation => "mutation",
    Camp => "camp",
    Ending => "ending",
    ExpeditionReturn => "expeditionReturn",
    Sacrifice => "sacrifice",
    Employ => "employ",
    Cultivate => "cultivate",
    Wish => "wish",
    Commission => "commission",
    VehicleMove => "vehicleMove",
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Units {
    Count,
    Percent,
    PricePercent,
}

/// Native phase, key, value unit and aggregation are part of one contract.
/// Translators for package descriptions supply rows; consumers do not reparse descriptions.
#[derive(Clone, Copy, Debug)]
pub(super) struct EffectContract<'a> {
    pub phase: Phase,
    pub key: &'a str,
    pub param: &'a str,
    pub units: Units,
    pub stack: Stack,
}

impl<'a> EffectContract<'a> {
    pub(super) const fn new(phase: Phase, key: &'a str, param: &'a str, units: Units, stack: Stack) -> Self {
        Self { phase, key, param, units, stack }
    }

    pub(super) fn encode(self, n: i64) -> f64 {
        match self.units {
            Units::Count => n as f64,
            Units::Percent => n as f64 / 100.0,
            Units::PricePercent => (n as f64 - 100.0) / 100.0,
        }
    }

    pub(super) fn decode(self, n: f64) -> i64 {
        match self.units {
            Units::Count => n.round() as i64,
            Units::Percent => (n * 100.0).round() as i64,
            Units::PricePercent => ((1.0 + n) * 100.0).round() as i64,
        }
    }

    pub(super) fn query(self) -> EffectQuery<'a> {
        EffectQuery::new(self.key, self.param, self.stack)
    }

    pub(super) fn number(self, set: &BuffSet) -> Option<f64> {
        set.query(self.phase.name(), &self.query())
    }

}

/// A target label is required when the consuming rule supplies one.
pub(super) struct EffectQuery<'a> {
    key: &'a str,
    param: &'a str,
    stack: Stack,
    targets: Vec<(&'a str, &'a str)>,
}

impl<'a> EffectQuery<'a> {
    pub(super) const fn new(key: &'a str, param: &'a str, stack: Stack) -> Self {
        Self { key, param, stack, targets: Vec::new() }
    }

    pub(super) fn with_label(mut self, field: &'a str, value: &'a str) -> Self {
        self.targets.push((field, value));
        self
    }

    pub(super) fn matches(&self, buff: &super::RelicBuff) -> bool {
        buff.key == self.key && self.targets.iter().all(|&(field, value)| buff.label_value(field) == Some(value))
    }
}

/// A blackboard target binds rarity, class and subclass to one character form.
#[derive(Clone, Copy)]
pub(super) struct OperatorTarget<'a> {
    pub rarity: Option<i64>,
    pub rarity_name: Option<&'a str>,
    pub profession: Option<&'a str>,
    pub sub_profession: Option<&'a str>,
}

impl OperatorTarget<'_> {
    pub(super) fn accepts(self, buff: &super::RelicBuff) -> bool {
        if let Some(list) = buff.label_value("rarity") {
            if !list.split(',').map(str::trim).any(|value| {
                value.parse::<i64>().ok().is_some_and(|n| Some(n) == self.rarity)
                    || self.rarity_name == Some(value)
            }) {
                return false;
            }
        } else if let Some(stars) = buff.num("rarity") {
            if self.rarity != Some(stars as i64 - 1) {
                return false;
            }
        }
        [("profession", self.profession), ("sub_profession", self.sub_profession)]
            .into_iter()
            .all(|(field, value)| {
                buff.label_value(field).is_none_or(|list| {
                    value.is_some_and(|name| list_contains(list, name))
                })
            })
    }
}

pub(super) fn list_contains(list: &str, expected: &str) -> bool {
    list.split(',').map(str::trim).any(|value| value.eq_ignore_ascii_case(expected))
}

#[derive(Clone, Copy)]
pub(super) enum HpCondition {
    Always,
    HpAbove(i64),
    HpAtMost(i64),
}

impl HpCondition {
    pub(super) fn accepts(self, hp: Option<i64>) -> bool {
        match self {
            Self::Always => true,
            Self::HpAbove(n) => hp.is_some_and(|hp| hp > n),
            Self::HpAtMost(n) => hp.is_some_and(|hp| hp > 0 && hp <= n),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum RewardTarget<'a> {
    Item(&'a str),
    Pool(&'a str),
}

impl<'a> RewardTarget<'a> {
    pub(super) fn parse(id: &'a str) -> Self {
        if id.starts_with("pool_") || id == "drop_extra_pool" {
            Self::Pool(id)
        } else {
            Self::Item(id)
        }
    }
}

pub(super) fn configured_item(buff: &super::RelicBuff) -> RuleResult<(&str, i64)> {
    let id = buff.label_value("id").filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal(format!("{} 缺少物品或奖励池编号", buff.key)))?;
    let count = buff.num("count").filter(|n| n.fract() == 0.0)
        .ok_or_else(|| RuleError::internal(format!("{} 的 {id} 缺少整数数量", buff.key)))?;
    Ok((id, count as i64))
}

#[derive(Clone, Copy)]
pub(super) enum ImmediateEffect<'a> {
    Reward(RewardTarget<'a>, i64),
    Cost(&'a str, i64),
    Cover(&'a str, i64),
    Convert { from: &'a str, to: &'a str },
}

impl<'a> ImmediateEffect<'a> {
    pub(super) fn read(buff: &'a super::RelicBuff) -> RuleResult<Option<Self>> {
        let effect = match buff.key.as_str() {
            "immediate_reward" => {
                let (id, count) = configured_item(buff)?;
                Self::Reward(RewardTarget::parse(id), count)
            }
            "immediate_cost" => {
                let (id, count) = configured_item(buff)?;
                Self::Cost(id, count)
            }
            "item_cover_set" => {
                let (id, count) = configured_item(buff)?;
                Self::Cover(id, count)
            }
            "count_a_to_b" => Self::Convert {
                from: buff.label_value("id_a").or_internal("资源转换缺少原物品编号")?,
                to: buff.label_value("id_b").or_internal("资源转换缺少目标物品编号")?,
            },
            _ => return Ok(None),
        };
        Ok(Some(effect))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OpeningEffect<'a> {
    SetDice { id: &'a str },
    LevelLimitUp { delta: i64 },
    ItemCover { id: &'a str, count: i64 },
    ImmediateReward { id: &'a str, count: i64 },
    ImmediateRecruit { chars: &'a str },
}

impl<'a> OpeningEffect<'a> {
    pub(super) fn read(buff: &'a super::RelicBuff) -> Option<Self> {
        Some(match buff.key.as_str() {
            "set_dice" => Self::SetDice { id: buff.label_value("id")? },
            "level_limitation_up" => Self::LevelLimitUp {
                delta: buff.num("up").unwrap_or_default() as i64,
            },
            "item_cover_set" | "immediate_reward" => {
                let (id, count) = configured_item(buff).ok()?;
                if buff.key == "item_cover_set" {
                    Self::ItemCover { id, count }
                } else {
                    Self::ImmediateReward { id, count }
                }
            }
            "immediate_recruit" => Self::ImmediateRecruit { chars: buff.label_value("char_list")? },
            _ => return None,
        })
    }
}

/// Commands retained in emission order. Repeated operations, including two
/// different inventory slots with an identical relic, are observable.
pub(super) struct ActiveEffects {
    phase: Phase,
    set: BuffSet,
}

impl ActiveEffects {
    pub(super) fn rows<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a super::RelicBuff> + 'a {
        self.set.iter(self.phase.name(), key)
    }

    pub(super) fn numbers<'a>(&'a self, query: EffectQuery<'a>) -> impl Iterator<Item = f64> + 'a {
        let param = query.param;
        self.rows(query.key).filter(move |buff| query.matches(buff)).filter_map(move |buff| buff.num(param))
    }

    pub(super) fn percentages<'a>(&'a self, query: EffectQuery<'a>) -> impl Iterator<Item = i64> + 'a {
        self.numbers(query).map(|n| (n * 100.0).round() as i64)
    }

    pub(super) fn amount(&self, query: EffectQuery<'_>) -> Option<f64> {
        query.stack.reduce(self.numbers(query))
    }

    pub(super) fn opening(&self) -> impl Iterator<Item = OpeningEffect<'_>> {
        self.set.rows.iter().filter_map(|(phase, buff)| {
            (self.phase == Phase::Opening && phase == Phase::Opening.name())
                .then(|| OpeningEffect::read(buff))
                .flatten()
        })
    }

    pub(super) fn into_buffs(self) -> impl Iterator<Item = super::RelicBuff> {
        self.set.into_buffs()
    }
}

pub(super) fn reward_percentages(
    buffs: &[super::RelicBuff],
    item: &str,
    accepts_mask: impl Fn(Option<&str>) -> bool,
) -> Vec<i64> {
    buffs.iter()
        .filter(|buff| buff.key == "up_reward" && buff.label_value("id") == Some(item))
        .filter(|buff| accepts_mask(buff.label_value("mask")))
        .filter_map(|buff| buff.num("up"))
        .map(|ratio| (ratio * 100.0).round() as i64)
        .collect()
}

/// The generic EXP settlement applies each earned percentage separately to
/// the multiplier, floors once, and leaves the existing positive-base floor.
pub(super) fn experience(base: i64, percentages: impl IntoIterator<Item = i64>) -> i64 {
    let (multiplier, divisor) = percentages.into_iter().fold((1i64, 1i64), |(n, d), p| {
        (n.saturating_mul(100 + p), d.saturating_mul(100))
    });
    (base.saturating_mul(multiplier) / divisor).max(i64::from(base > 0))
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Scope {
    #[default]
    Local,
    Custom,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Theme,
    Difficulty,
    Development,
    Band,
    Relic,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Trigger {
    kind: Kind,
    id: Option<String>,
    #[serde(default)]
    modes: Vec<String>,
    min_grade: Option<i64>,
    max_grade: Option<i64>,
    predefined: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Rule {
    pub theme: String,
    pub phase: String,
    pub buff: super::RelicBuff,
    pub trigger: Trigger,
    pub stack: Stack,
    #[serde(default)]
    pub scope: Scope,
    pub content_hash: Option<String>,
}

impl Rule {
    pub(super) fn validate(&self) -> RuleResult {
        let source = &self.trigger;
        if !matches!(
            self.theme.as_str(),
            "rogue_1" | "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6"
        ) || Phase::parse(&self.phase).is_none()
            || self.buff.key.is_empty()
            || (!matches!(source.kind, Kind::Theme | Kind::Difficulty))
                != source.id.as_deref().is_some_and(|id| !id.is_empty())
            || source
                .min_grade
                .zip(source.max_grade)
                .is_some_and(|(a, b)| a > b)
            || self
                .content_hash
                .as_ref()
                .is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(RuleError::internal(format!(
                "data/rlv2.json 中 Buff 来源无效：{}/{}/{}",
                self.theme, self.phase, self.buff.key
            )));
        }
        Ok(())
    }
}

/// Preserves package ordering and repeated blackboard operations. Two different
/// inventory slots may intentionally supply the very same effect.
#[derive(Clone, Debug, Default)]
pub(super) struct BuffSet {
    rows: Vec<(String, super::RelicBuff)>,
    dispatched: std::collections::BTreeSet<(String, String, usize)>,
}

impl BuffSet {
    pub(super) fn push(&mut self, phase: &str, buff: super::RelicBuff) {
        self.rows.push((phase.to_owned(), buff));
    }

    pub(super) fn emit_once(
        &mut self,
        phase: &str,
        owner: &str,
        ordinal: usize,
        buff: super::RelicBuff,
    ) {
        if self
            .dispatched
            .insert((phase.to_owned(), owner.to_owned(), ordinal))
        {
            self.push(phase, buff);
        }
    }

    pub(super) fn replace(&mut self, phase: &str, buff: super::RelicBuff) {
        self.rows.retain(|(p, b)| p != phase || b.key != buff.key);
        self.push(phase, buff);
    }

    pub(super) fn iter<'a>(
        &'a self,
        phase: &'a str,
        key: &'a str,
    ) -> impl Iterator<Item = &'a super::RelicBuff> + 'a {
        self.rows
            .iter()
            .filter(move |(p, b)| p == phase && b.key == key)
            .map(|(_, b)| b)
    }

    pub(super) fn amount(
        &self,
        phase: &str,
        key: &str,
        parameter: &str,
        stack: Stack,
    ) -> Option<f64> {
        self.query(phase, &EffectQuery::new(key, parameter, stack))
    }

    fn query(&self, phase: &str, query: &EffectQuery<'_>) -> Option<f64> {
        query.stack.reduce(self.iter(phase, query.key)
            .filter(|buff| query.matches(buff))
            .filter_map(|buff| buff.num(query.param)))
    }

    pub(super) fn extend_source(
        &mut self,
        phase: &str,
        owner: &str,
        buffs: impl IntoIterator<Item = super::RelicBuff>,
    ) {
        for (ordinal, buff) in buffs.into_iter().enumerate() {
            self.emit_once(phase, owner, ordinal, buff);
        }
    }

    /// Import the ordered rows of a virtual origin into an actual event.
    /// Re-importing the same origin does not duplicate the event.
    pub(super) fn append_phase(&mut self, phase: &str, owner: &str, from: &BuffSet) {
        self.extend_source(
            phase,
            owner,
            from.rows
                .iter()
                .filter(|(p, _)| p == phase)
                .map(|(_, b)| b.clone()),
        );
    }

    pub(super) fn into_buffs(self) -> impl Iterator<Item = super::RelicBuff> {
        self.rows.into_iter().map(|(_, b)| b)
    }
}

#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    theme: &'a str,
    mode: Option<&'a str>,
    grade: Option<i64>,
    predefined: Option<&'a str>,
    unlocked: Option<&'a Value>,
    current: Option<&'a Value>,
    band: Option<&'a str>,
    package: Option<&'a Package>,
}

impl<'a> View<'a> {
    pub(super) fn new(theme: &'a str) -> Self {
        Self {
            theme,
            mode: None,
            grade: None,
            predefined: None,
            unlocked: None,
            current: None,
            band: None,
            package: None,
        }
    }
    pub(super) fn for_run(package: &'a Package, current: &'a Value) -> Self {
        Self::new(current["game"]["theme"].as_str().unwrap_or_default())
            .with_package(package)
            .with_current(current)
    }

    pub(super) fn with_current(mut self, current: &'a Value) -> Self {
        let game = &current["game"];
        if game["theme"]
            .as_str()
            .is_some_and(|theme| theme != self.theme)
        {
            self.current = None;
            self.grade = None;
            self.mode = None;
            self.predefined = None;
            return self;
        }
        self.current = Some(current);
        self.mode = game["mode"].as_str();
        self.grade = game["equivalentGrade"]
            .as_i64()
            .or_else(|| game["modeGrade"].as_i64());
        self.predefined = game["predefined"].as_str();
        self
    }
    pub(super) fn at_grade(mut self, grade: i64) -> Self {
        self.grade = Some(grade);
        self
    }
    pub(super) fn with_unlocked(mut self, unlocked: Option<&'a Value>) -> Self {
        self.unlocked = unlocked;
        self
    }
    pub(super) fn with_band(mut self, band: &'a str) -> Self {
        self.band = Some(band);
        self
    }
    pub(super) fn with_package(mut self, package: &'a Package) -> Self {
        self.package = Some(package);
        self
    }

    fn band_projection(self, phase: &str, include_used: bool) -> BuffSet {
        self.package
            .zip(self.current)
            .map(|(pkg, current)| {
                super::content::dispatch_held(pkg, current, self.theme, phase, include_used, true)
            })
            .unwrap_or_default()
    }

    pub(super) fn bands_at(self, phase: &str, include_used: bool) -> impl Iterator<Item = super::RelicBuff> {
        self.band_projection(phase, include_used).into_buffs()
    }

    pub(super) fn bands(self, phase: Phase, include_used: bool) -> ActiveEffects {
        ActiveEffects { phase, set: self.band_projection(phase.name(), include_used) }
    }

    fn selected_projection(self, phase: &str) -> BuffSet {
        let mut set = BuffSet::default();
        if let Some((pkg, id)) = self
            .package
            .zip(self.band)
            .filter(|(pkg, id)| super::content::is_band(pkg, self.theme, id))
        {
            super::content::dispatch_relic(pkg, self.theme, id, phase, id, &mut set);
        }
        set
    }

    /// A native definition used as a virtual effect (mastery, fixed system
    /// modifier, etc.). Reading it never adds a relic instance.
    pub(super) fn definition(self, phase: Phase, id: &str) -> ActiveEffects {
        self.definition_if_present(phase, id).unwrap_or_else(|| ActiveEffects {
            phase,
            set: BuffSet::default(),
        })
    }

    pub(super) fn definition_if_present(self, phase: Phase, id: &str) -> Option<ActiveEffects> {
        let mut set = BuffSet::default();
        super::content::dispatch_relic(self.package?, self.theme, id, phase.name(), id, &mut set)?;
        Some(ActiveEffects { phase, set })
    }

    pub(super) fn selected(self, phase: Phase) -> ActiveEffects {
        ActiveEffects { phase, set: self.selected_projection(phase.name()) }
    }

    pub(super) fn held(self, phase: Phase, include_used: bool) -> ActiveEffects {
        let set = self.package.zip(self.current).map(|(pkg, current)| {
            super::content::dispatch_held(pkg, current, self.theme, phase.name(), include_used, false)
        }).unwrap_or_default();
        ActiveEffects { phase, set }
    }

    pub(super) fn has_development(&self, id: &str) -> bool {
        (!id.starts_with("rogue_")
            || id
                .strip_prefix(self.theme)
                .is_some_and(|suffix| suffix.starts_with('_')))
            && super::buff_unlocked(self.unlocked, id)
    }

    fn owns(&self, id: &str) -> bool {
        self.current
            .and_then(|current| current["inventory"]["relic"].as_object())
            .is_some_and(|rows| {
                rows.values().any(|item| {
                    item["id"].as_str() == Some(id) && item["used"].as_bool() != Some(true)
                })
            })
    }

    fn matches(&self, rule: &Rule) -> bool {
        if rule.scope == Scope::Custom
            && !self.package.is_some_and(Package::allows_custom_rlv2_rules)
            || rule.content_hash.as_ref().is_some_and(|hash| {
                !self
                    .package
                    .is_some_and(|pkg| pkg.content_hash.eq_ignore_ascii_case(hash))
            })
        {
            return false;
        }
        let s = &rule.trigger;
        if !s.modes.is_empty()
            && !self
                .mode
                .is_some_and(|mode| s.modes.iter().any(|m| m == mode))
            || s.min_grade
                .is_some_and(|min| self.grade.is_none_or(|v| v < min))
            || s.max_grade
                .is_some_and(|max| self.grade.is_none_or(|v| v > max))
            || s.predefined
                .as_deref()
                .is_some_and(|id| self.predefined != Some(id))
        {
            return false;
        }
        match s.kind {
            Kind::Theme => self
                .current
                .is_some_and(|current| current["game"]["theme"].as_str() == Some(self.theme)),
            Kind::Difficulty => self.grade.is_some(),
            Kind::Band => {
                s.id.as_deref()
                    .is_some_and(|id| self.band.map_or_else(|| self.owns(id), |band| band == id))
            }
            Kind::Relic => s.id.as_deref().is_some_and(|id| self.owns(id)),
            Kind::Development => s.id.as_deref().is_some_and(|id| self.has_development(id)),
        }
    }

    fn profile(&self, phase: &str, effect: &str, into: &mut BuffSet) -> Option<Stack> {
        let entries = self.package?.rule_input::<super::catalog::Catalog>()?.buffs.get(&(
            self.theme.to_owned(),
            phase.to_owned(),
            effect.to_owned(),
        ))?;
        let owner = format!("profile/{}/{effect}", self.theme);
        for (ordinal, rule) in entries
            .iter()
            .enumerate()
            .filter(|(_, rule)| self.matches(rule))
        {
            into.emit_once(phase, &owner, ordinal, rule.buff.clone());
        }
        Some(entries.first()?.stack)
    }

    /// Source eligibility is independent of application. The returned set
    /// drives the same node/target matcher for real and virtual collectibles.
    /// Passing no growth snapshot intentionally omits growth at this event.
    pub(super) fn phase(&self, phase: &str) -> BuffSet {
        self.phase_with_used(phase, false)
    }

    pub(super) fn phase_with_used(&self, phase: &str, include_used: bool) -> BuffSet {
        let (Some(pkg), Some(current)) = (self.package, self.current) else {
            return BuffSet::default();
        };
        let mut into =
            super::content::dispatch_held(pkg, current, self.theme, phase, include_used, false);
        super::difficulty_effects::current(pkg, current).project_phase(phase, &mut into);
        self.append_growth(phase, true, &mut into);
        for (theme, p, key) in pkg.rule_input::<super::catalog::Catalog>().into_iter().flat_map(|catalog| catalog.buffs.keys()) {
            if theme == self.theme && p == phase {
                self.profile(phase, key, &mut into);
            }
        }
        into
    }

    fn append_growth(&self, phase: &str, include_linked: bool, into: &mut BuffSet) {
        let (Some(pkg), Some(unlocked)) = (self.package, self.unlocked) else {
            return;
        };
        let hp = self.current.and_then(|run| run["player"]["property"]["hp"]["current"].as_i64());
        if include_linked {
            if let Some(current) = self.current {
                super::development::effects::project_phase(
                    pkg, self.theme, Some(unlocked), &current["game"], phase, hp, into,
                );
            }
        } else {
            super::development::effects::project_paid_phase(pkg, self.theme, unlocked, phase, hp, into);
        }
    }

    /// Frozen permanent growth; no held relics, theme overrides or ordinary difficulty.
    pub(super) fn growth(&self, phase: Phase) -> ActiveEffects {
        let mut set = BuffSet::default();
        self.append_growth(phase.name(), true, &mut set);
        ActiveEffects { phase, set }
    }

    /// Only the paid tree. Some legacy phases apply linked tiers separately.
    pub(super) fn paid_growth(&self, phase: Phase) -> ActiveEffects {
        let mut set = BuffSet::default();
        self.append_growth(phase.name(), false, &mut set);
        ActiveEffects { phase, set }
    }

    pub(super) fn active(&self, phase: Phase) -> ActiveEffects {
        self.active_with_used(phase, false)
    }

    pub(super) fn active_with_used(&self, phase: Phase, include_used: bool) -> ActiveEffects {
        ActiveEffects { phase, set: self.phase_with_used(phase.name(), include_used) }
    }

    pub(super) fn profile_amount(&self, phase: Phase, key: &str) -> Option<f64> {
        self.amount(phase.name(), key)
    }

    pub(super) fn amount(&self, phase: &str, effect: &str) -> Option<f64> {
        let mut effects = BuffSet::default();
        let stack = self.profile(phase, effect, &mut effects)?;
        effects.amount(phase, effect, "value", stack)
    }
}

pub(in crate::rlv2) mod runes {
    use dtnext_rules_core::prelude::*;

    pub(in crate::rlv2) struct Runes {
        theme: &'static str,
        pub entries: Vec<Value>,
    }

    impl Runes {
        pub(in crate::rlv2) fn new(theme: &'static str) -> Self {
            Self { theme, entries: Vec::new() }
        }

        pub(in crate::rlv2) fn emit(&mut self, key: &str, numbers: &[(&str, f64)], labels: &[(&str, &str)]) {
            self.entries.push(encode(self.theme, key, labels, numbers));
        }

        pub(in crate::rlv2) fn attr(&mut self, key: &str, numbers: &[(&str, f64)]) {
            self.emit(key, numbers, &[]);
        }

        pub(in crate::rlv2) fn prefab(&mut self, key: &str, prefab: &str, numbers: &[(&str, f64)]) {
            self.emit(key, numbers, &[("key", prefab)]);
        }

        pub(in crate::rlv2) fn global(&mut self, prefab: &str, numbers: &[(&str, f64)]) {
            self.prefab("global_buff_normal", prefab, numbers);
        }

        pub(in crate::rlv2) fn targeted(&mut self, prefab: &str, numbers: &[(&str, f64)], selectors: &[(&str, &str)]) {
            let mut labels = vec![("key", prefab)];
            labels.extend_from_slice(selectors);
            self.emit("global_buff_normal", numbers, &labels);
        }
    }

    pub(in crate::rlv2) fn encode(theme: &str, key: &str, labels: &[(&str, &str)], numbers: &[(&str, f64)]) -> Value {
        // Only wire ordering/optional fields vary by client theme. Values, labels
        // and the actual encode all belong to the shared collectible Buff type.
        let texts = labels.iter().map(|(key,text)| ((*key).to_owned(),None,Some((*text).to_owned())));
        let values = numbers.iter().map(|(key,n)| ((*key).to_owned(),Some(*n),None));
        let entries = if theme == "rogue_5" { values.chain(texts).collect() } else { texts.chain(values).collect() };
        crate::rlv2::RelicBuff { key:key.to_owned(),entries }.into_theme_rune(theme)
    }
}
