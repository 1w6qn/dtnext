use super::opening::Roster;
use super::{
    basic_speed_buff, character_name, facility_family, prefix, term_member_names, zeroes_others,
    ActiveBuff, BTreeMap, Context, PowerLinks,
};
use crate::mood::{ControlBound, Hunt};

#[derive(Default)]
struct Members {
    normal: Vec<(i64, f64)>,
    abyss: Vec<(i64, f64)>,
    automation: Vec<(i64, f64)>,
    retained: usize,
    team_caps: BTreeMap<i64, Option<i64>>,
    fresh_caps: BTreeMap<i64, i64>,
}

pub(super) struct Profile {
    pub(super) rates: Vec<i64>,
    pub(super) retained_rooms: usize,
    pub(super) automation: Vec<(i64, f64)>,
    pub(super) normal: Vec<(i64, f64)>,
    pub(super) team_base: i64,
    pub(super) team_caps: BTreeMap<i64, Option<i64>>,
    pub(super) fresh_caps: BTreeMap<i64, i64>,
}

impl Context<'_> {
    fn member_bound(&self, buffs: &[ActiveBuff]) -> Result<(f64, bool), String> {
        self.member(buffs).ok_or_else(|| {
            buffs
                .iter()
                .find(|b| self.member(std::slice::from_ref(b)).is_none())
                .map_or_else(
                    || "多技能叠加尚无已核对的工时上界".into(),
                    |b| format!("制造技能 {} 尚无已核对的工时上界", b.buff_id),
                )
        })
    }

    fn members(&self, roster: &Roster, links: &PowerLinks<'_>) -> Result<Members, String> {
        let names = term_member_names(self.package, "cc.g.abyssal");
        let mut members = Members::default();
        for (&inst, buffs) in roster.ids.iter().zip(self.workers) {
            let (known, stale) = self.member_bound(buffs)?;
            members.retained += usize::from(stale);
            // 存档可包含晚于内容包的干员。实际投影只对能解析姓名的成员计算具名联动。
            let name = character_name(self.package, &roster.chars[&inst]);
            let named = name
                .and_then(|name| links.manufacture_speed.get(name))
                .copied()
                .unwrap_or_default()
                .max(0.0);
            let value = known + named;
            let rate = (value.max(0.0) * 10000.0 + 0.5).ceil() as i64;
            // 某个技能可能让整站保留旧投影，成功刷新时其余技能仍能生效。
            members.fresh_caps.insert(inst, rate);
            members.team_caps.insert(inst, (!stale).then_some(rate));
            let hunter = name.is_some_and(|name| names.iter().any(|n| n == name));
            if links.manufacture_speed.is_empty()
                && buffs.iter().any(|b| facility_family(&b.buff_id))
            {
                if hunter
                    || !buffs
                        .iter()
                        .any(|b| facility_family(&b.buff_id) && zeroes_others(&b.description))
                {
                    return Err("自动化与深海或普通生产技能混合，尚不能分离上界".into());
                }
                members.automation.push((inst, value));
            } else if hunter {
                members.abyss.push((inst, value));
            } else {
                members.normal.push((inst, value));
            }
        }
        Ok(members)
    }

    pub(super) fn profile(
        &self,
        rooms: usize,
        roster: &Roster,
        links: &PowerLinks<'_>,
        control: &ControlBound,
    ) -> Result<Profile, String> {
        let seats = self.facilities.members as usize;
        let mut members = self.members(roster, links)?;
        let places = rooms * seats;
        let frontier = self.ordinary_frontier(&roster.ids, &members.normal, &members.abyss, rooms);
        let regular = prefix(&mut members.normal, places);
        let hunters = prefix(&mut members.abyss, places);
        let facilities = prefix(&mut members.automation, places);
        let base = 1.0
            + basic_speed_buff(self.package, "MANUFACTURE")
                .ok_or("内容包缺少制造站基础效率")?
                .max(0.0)
                * seats as f64;
        let hunt = control.hunt.as_ref().map(|h| {
            let available = members
                .abyss
                .iter()
                .filter(|(id, _)| *id != h.holder)
                .count();
            (h, available)
        });
        // 自动化站的普通生产力和集群狩猎归零，仍可提供全局深海人数。
        // 有发电站具名加成时不分离自动化组，允许它和所有普通加成并存。
        let fresh = |n: usize| {
            let mut best = 0.0_f64;
            for z in 0..=members.automation.len().min(n) {
                let staffed = n - z;
                for k in 0..=members.abyss.len().min(staffed * seats) {
                    let mut bonus = control.speed * n as f64;
                    if let Some((h, available)) =
                        hunt.filter(|(_, available)| k > 0 && k <= *available)
                    {
                        // 其余站也可提供人数，自动化站至少留一座给归零技能。
                        let count = available.min(k + (rooms - staffed) * seats - z);
                        let local = hunt_gain(h, k, staffed, count);
                        bonus = bonus.max(h.control_speed * n as f64 + local);
                    }
                    let mut ordinary = regular[staffed * seats - k];
                    if let Some(rows) = &frontier {
                        ordinary = ordinary.min(rows[staffed][staffed * seats - k]);
                    }
                    best = best.max(facilities[z * seats] + hunters[k] + ordinary + bonus);
                }
            }
            ((base * n as f64 + best) * 10000.0 + n as f64 * 0.5).ceil() as i64
        };
        let rates = (0..=rooms).map(fresh).collect();
        let center_peak = control.hunt.as_ref().map_or(control.speed, |h| {
            control.speed.max(h.control_speed + h.cap)
        });
        let team_base = ((base + center_peak) * 10000.0 + 0.5).ceil() as i64;
        Ok(Profile {
            rates,
            retained_rooms: members.retained.min(rooms),
            automation: members.automation,
            normal: members.normal,
            team_base,
            team_caps: members.team_caps,
            fresh_caps: members.fresh_caps,
        })
    }
}

// 各站收益随人数线性增加，达到上限后不再增加。固定总人数时均分最优，余数必须整人分配。
fn hunt_gain(hunt: &Hunt, hunters: usize, staffed: usize, count: usize) -> f64 {
    let per = hunt.per * count as f64;
    let gain = |members: usize| (per * members as f64).min(hunt.cap);
    let q = hunters / staffed;
    let r = hunters % staffed;
    gain(q) * (staffed - r) as f64 + gain(q + 1) * r as f64
}
