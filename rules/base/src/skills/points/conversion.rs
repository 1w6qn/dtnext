use super::*;

fn resource_tag_after(text: &str, from: usize) -> Option<&str> {
    cc_terms(&text[from..]).next().filter(|term| term.starts_with("bd_"))
}

pub(super) fn transformation_rules(buffs: &[ActiveBuff]) -> Vec<ResourceConversion> {
    let mut rules = Vec::new();
    for buff in buffs {
        let desc = buff.description.as_str();
        if !desc.contains("转化为") {
            continue;
        }
        for clause in desc.split("；").flat_map(|part| part.split(";")) {
            let convert = some_or!(clause.find("转化为"), continue);
            let head = &clause[..convert];
            let per_pos = some_or!(head.rfind("每"), continue);
            let per = some_or!(first_number_after(head, per_pos), continue);
            let input_points = per.value as i64;
            if input_points <= 0 {
                continue;
            }
            let from_tag = some_or!(resource_tag_after(head, per_pos), continue);
            let tail = &clause[convert + "转化为".len()..];
            let multiplier = some_or!(first_number_after(tail, 0), continue);
            let to_tag = some_or!(resource_tag_after(tail, 0), continue);
            let output_points = multiplier.value as i64;
            if output_points <= 0 || from_tag == to_tag {
                continue;
            }
            rules.push(ResourceConversion {
                input_points,
                source: from_tag.to_string(),
                output_points,
                target: to_tag.to_string(),
            });
        }
    }
    rules
}

#[derive(Debug, Clone)]
pub(super) struct ResourceConversion {
    input_points: i64,
    source: String,
    output_points: i64,
    target: String,
}

pub(super) fn apply_rules(pool: &mut HashMap<String, i64>, rules: &[ResourceConversion]) -> RuleResult {
    let mut outgoing = BTreeMap::<String, Vec<&ResourceConversion>>::new();
    let mut edges = BTreeMap::<String, BTreeSet<String>>::new();
    let mut indegree = BTreeMap::<String, usize>::new();
    for rule in rules {
        outgoing.entry(rule.source.clone()).or_default().push(rule);
        indegree.entry(rule.source.clone()).or_default();
        indegree.entry(rule.target.clone()).or_default();
        if edges
            .entry(rule.source.clone())
            .or_default()
            .insert(rule.target.clone())
        {
            *indegree.entry(rule.target.clone()).or_default() += 1;
        }
    }
    for conversions in outgoing.values_mut() {
        conversions.sort_by(|left, right| {
            (&left.target, left.input_points, left.output_points).cmp(&(
                &right.target,
                right.input_points,
                right.output_points,
            ))
        });
    }

    let mut ready: BTreeSet<String> = indegree
        .iter()
        .filter_map(|(tag, degree)| (*degree == 0).then_some(tag.clone()))
        .collect();
    let mut converted = pool.clone();
    let mut visited = 0;
    while let Some(source) = ready.iter().next().cloned() {
        ready.remove(&source);
        visited += 1;
        let available = converted.get(&source).copied().unwrap_or(0).max(0);
        if let Some(conversions) = outgoing.get(&source) {
            for rule in conversions {
                let gained = (available / rule.input_points).saturating_mul(rule.output_points);
                if gained > 0 {
                    let target = converted.entry(rule.target.clone()).or_default();
                    *target = target.saturating_add(gained);
                }
            }
        }
        if let Some(targets) = edges.get(&source) {
            for target in targets {
                let degree = indegree.get_mut(target).or_internal("基建资源转化图索引不完整")?;
                *degree -= 1;
                if *degree == 0 {
                    ready.insert(target.clone());
                }
            }
        }
    }

    RuleError::internal_if(visited != indegree.len(), "基建资源点转化关系存在循环")?;
    *pool = converted;
    Ok(())
}
