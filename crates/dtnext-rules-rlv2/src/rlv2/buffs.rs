//! Pure source selection. Projection never awards items or changes persistent state.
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
    /// Membership/qualifiers are RLV2 behavior. Pure loot amounts live in
    /// the drop catalog; resolve once before executing an ordinary RelicBuff.
    pub(super) fn resolve_drop_numbers(&mut self) -> RuleResult {
        for (param, number, label) in &mut self.buff.entries {
            let Some(key) = label.as_deref().and_then(|s| s.strip_prefix("drop:")) else {
                continue;
            };
            RuleError::internal_if(
                param != "value" || number.is_some() || key.is_empty(),
                "RLV2 的掉落引用不能同时声明本地数值",
            )?;
            let value = dtnext_rules_core::drop_catalog::rlv2_table(key)?
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| {
                    RuleError::internal(format!("data/drop.json 的 {key} 不是非负数"))
                })?;
            if key.ends_with("Chance") && value > 1.0
                || key.ends_with("Choices")
                    && (value < 1.0 || value.fract() != 0.0 || value >= usize::MAX as f64)
            {
                return Err(RuleError::internal(format!(
                    "data/drop.json 的 {key} 超出业务范围"
                )));
            }
            *number = Some(value);
            *label = None;
        }
        Ok(())
    }

    pub(super) fn validate(&self) -> RuleResult {
        let source = &self.trigger;
        if !matches!(
            self.theme.as_str(),
            "rogue_1" | "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6"
        ) || self.phase.is_empty()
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
        let mut matching = self.iter(phase, key).filter_map(|buff| buff.num(parameter));
        let first = matching.next()?;
        Some(match stack {
            Stack::Sum => matching.fold(first, |v, n| v + n),
            Stack::Min => matching.fold(first, f64::min),
            Stack::Max => matching.fold(first, f64::max),
            Stack::First => first,
        })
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

    pub(super) fn bands_at(
        self,
        phase: &str,
        include_used: bool,
    ) -> impl Iterator<Item = super::RelicBuff> {
        self.package
            .zip(self.current)
            .map(|(pkg, current)| {
                super::content::dispatch_held(pkg, current, self.theme, phase, include_used, true)
            })
            .unwrap_or_default()
            .into_buffs()
    }

    pub(super) fn selected_at(self, phase: &str) -> impl Iterator<Item = super::RelicBuff> {
        let mut set = BuffSet::default();
        if let Some((pkg, id)) = self
            .package
            .zip(self.band)
            .filter(|(pkg, id)| super::content::is_band(pkg, self.theme, id))
        {
            super::content::dispatch_relic(pkg, self.theme, id, phase, id, &mut set);
        }
        set.into_buffs()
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
        let entries = super::catalog::active().buffs.get(&(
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
        if self.unlocked.is_some() {
            let hp = current["player"]["property"]["hp"]["current"].as_i64();
            super::development::effects::project_phase(
                pkg,
                self.theme,
                self.unlocked,
                &current["game"],
                phase,
                hp,
                &mut into,
            );
        }
        for (theme, p, key) in super::catalog::active().buffs.keys() {
            if theme == self.theme && p == phase {
                self.profile(phase, key, &mut into);
            }
        }
        into
    }

    pub(super) fn amount(&self, phase: &str, effect: &str) -> Option<f64> {
        let mut effects = BuffSet::default();
        let stack = self.profile(phase, effect, &mut effects)?;
        effects.amount(phase, effect, "value", stack)
    }
}
