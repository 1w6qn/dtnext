use dtnext_rules_core::prelude::*;

#[derive(Default)]
pub(crate) struct ChallengeHoldings {
    pub items: Vec<String>,
    pub random_negative: bool,
}

fn consume_relics(
    detail: &Record<'_>,
    mut names: &str,
    holdings: &mut ChallengeHoldings,
) -> RuleResult {
    const RANDOM_NEGATIVE: &str = "及一件随机负面收藏品";
    let candidates: Vec<_> = dtnext_data::record::key_values(detail.list("Items"))
        .filter_map(|(id, row)| {
            (detail.dict_record("Relics", id).is_some()).then_some((id, row.nonempty_str("Name")?))
        })
        .collect();
    while !names.is_empty() {
        let suffix = |name| {
            names.strip_prefix(name).filter(|rest| {
                rest.is_empty() || rest.starts_with(['、', '，']) || *rest == RANDOM_NEGATIVE
            })
        };
        let mut matching = candidates
            .iter()
            .filter_map(|&(id, name)| suffix(name).map(|rest| (name.len(), id, rest)))
            .collect::<Vec<_>>();
        matching.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
        let &(length, id, rest) = matching
            .first()
            .ok_or_else(|| RuleError::bad_request(format!("原包中无法确认开局收藏品：{names}")))?;
        RuleError::reject_if(
            matching.get(1).is_some_and(|next| next.0 == length),
            "原包内开局收藏品名称不唯一",
        )?;
        holdings.items.push(id.to_owned());
        if rest == RANDOM_NEGATIVE {
            holdings.random_negative = true;
            break;
        }
        names = rest.strip_prefix(['、', '，']).unwrap_or(rest);
        if names.starts_with("初始携带的") {
            break;
        }
    }
    Ok(())
}

fn thought<'a>(
    pkg: &'a Package,
    theme: &str,
    detail: &Record<'a>,
    name: &str,
) -> RuleResult<&'a str> {
    let module = pkg
        .rogue_module(theme)
        .and_then(|row| row.table("Fragment"));
    let mut matching = dtnext_data::record::key_values(detail.list("Items"))
        .filter(|(id, row)| {
            row.str("Name") == Some(name)
                && module
                    .as_ref()
                    .and_then(|row| row.dict_record("FragmentData", id))
                    .is_some()
        })
        .map(|(id, _)| id);
    let item = matching.next().or_bad_request("原包中无法确认开局思绪")?;
    RuleError::reject_if(matching.next().is_some(), "原包内开局思绪名称不唯一")?;
    Ok(item)
}

pub(crate) fn challenge_holdings(
    pkg: &Package,
    detail: &Record<'_>,
    theme: &str,
    id: &str,
) -> RuleResult<ChallengeHoldings> {
    let challenge = detail
        .dict_record("Challenges", id)
        .or_bad_request("当前原包没有该探索条目")?;
    let mut holdings = ChallengeHoldings::default();
    for line in dtnext_data::record::strings(challenge.list("ChallengeConditionDes")) {
        for clause in line.split(['；', '\n']).map(str::trim) {
            if let Some(names) = clause
                .strip_prefix("初始持有收藏品")
                .or_else(|| clause.strip_prefix("初始拥有收藏品"))
                .or_else(|| {
                    clause
                        .strip_prefix("初始持有")
                        .filter(|rest| rest.starts_with('“'))
                })
            {
                consume_relics(detail, names, &mut holdings)?;
            } else if let Some((name, names)) = clause
                .strip_prefix("初始持有思绪")
                .and_then(|rest| rest.split_once("，收藏品"))
            {
                let item = thought(pkg, theme, detail, name)?;
                holdings.items.push(item.to_owned());
                // This preset has always delivered two copies of its repeatable thought.
                if id == "rogue_4_challenge_04" {
                    holdings.items.push(item.to_owned());
                }
                consume_relics(detail, names, &mut holdings)?;
            }
        }
    }
    // The text specifies membership, not assignment of opening slots. Preserve existing slot order.
    match (id, holdings.items.len()) {
        // 原包只注明四件诅咒收藏品，未列出具体编号。
        ("rogue_4_challenge_03", 0) if theme == "rogue_4" => {
            holdings.items = [1, 3, 4, 5].map(|n| format!("rogue_4_relic_curse_{n}")).into();
        }
        ("rogue_2_challenge_09" | "rogue_2_challenge_10", 3) | ("rogue_3_challenge_09", 2) => {
            holdings.items.reverse()
        }
        ("rogue_3_challenge_08", 3) => holdings.items.rotate_right(1),
        ("rogue_3_challenge_11", 3) => holdings.items.rotate_left(1),
        ("rogue_3_challenge_13", 3) => holdings.items.swap(0, 1),
        _ => {}
    }
    Ok(holdings)
}
