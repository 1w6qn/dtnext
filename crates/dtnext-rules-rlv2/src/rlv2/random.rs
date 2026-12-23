use dtnext_rules_core::{
    ext,
    prelude::*,
    random::{fnv1a_add, mix64},
};

fn part(h: &mut u64, text: &str) {
    fnv1a_add(h, &(text.len() as u64).to_le_bytes());
    fnv1a_add(h, text.as_bytes());
}

pub(super) fn bind(
    s: &mut PlayerState,
    theme: &str,
    mode: &str,
    grade: i64,
    now: i64,
    predefined: Option<&str>,
) -> RuleResult {
    let mut root = 0xcbf29ce484222325;
    part(&mut root, "dtnext/run/v1");
    part(&mut root, theme);
    if let Some(code) = ext::ext_get_str(s, &["rlv2", "run", "seed"]) {
        part(&mut root, &code);
    } else {
        let uid = s.get(&["status", "uid"]).or_internal("缺失玩家标识")?;
        part(&mut root, &uid.to_string());
        part(&mut root, mode);
        part(&mut root, predefined.unwrap_or_default());
        fnv1a_add(&mut root, &grade.to_le_bytes());
        fnv1a_add(&mut root, &now.to_le_bytes());
    }
    ext::ext_set(
        s,
        &["rlv2", "run", "randomRoot"],
        json!({"version":1,"value":root}),
    )?;
    Ok(())
}
pub(super) fn below(
    s: &mut PlayerState,
    domain: &str,
    address: &str,
    upper: usize,
) -> RuleResult<usize> {
    RuleError::internal_if(upper == 0, "抽取池为空")?;
    let root = ext::ext_get(s, &["rlv2", "run", "randomRoot"]).or_internal("单局随机根缺失")?;
    RuleError::internal_if(root["version"] != 1, "未知随机规则版本")?;
    let mut h = root["value"].as_u64().or_internal("单局随机根无效")?;
    let path = ["rlv2", "run", "randomStreams", domain, address];
    let mut cursor = ext::ext_get_i64(s, &path).unwrap_or(0);
    part(&mut h, domain);
    part(&mut h, address);
    let range = upper as u64;
    let threshold = range.wrapping_neg() % range;
    loop {
        let value = mix64(h.wrapping_add((cursor as u64).wrapping_mul(0x9e3779b97f4a7c15)));
        cursor = cursor.checked_add(1).or_internal("随机序列耗尽")?;
        if value >= threshold {
            ext::ext_set_i64(s, &path, cursor)?;
            return Ok((value % range) as usize);
        }
    }
}
