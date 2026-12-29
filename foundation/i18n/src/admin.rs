mod messages;
mod rules;

pub fn english(message: &str) -> Option<String> {
    // 存档校验用 anyhow 叠加干员或主题、字段说明和规则错误。只拆已知的上下文，
    // 物品名、路径和外部错误详情本身也可能包含冒号。
    if let Some((scope, cause)) = message.split_once(": ") {
        let target = if let Some(id) = scope.strip_prefix("干员 ").filter(|id| digits(id)) {
            Some(format!("Operator {id}"))
        } else {
            scope.strip_prefix("主题 ").map(|id| format!("Theme {id}"))
        };
        if let Some(target) = target {
            let detail = diagnostic(cause);
            return Some(format!("{target}: {}", detail.as_deref().unwrap_or(cause)));
        }
    }
    diagnostic(message)
}

fn diagnostic(message: &str) -> Option<String> {
    if let Some((context, cause)) = message.split_once(": ") {
        match context {
            "BAD_REQUEST" | "INTERNAL_ERROR" => {
                return translated(cause).map(|detail| format!("{context}: {detail}"));
            }
            "背包数量和货币余额必须是整数"
            | "里程碑点数无效"
            | "可用成长点无效"
            | "投资余额无效"
            | "历史最高投资余额无效" => {
                let label = rules::english(context)?.trim_end_matches('.');
                let detail = integer_range(cause);
                return Some(format!("{label}: {}", detail.as_deref().unwrap_or(cause)));
            }
            "读取请求体失败" => {
                return Some(format!("Failed to read the request body: {cause}"))
            }
            _ => {}
        }
    }
    translated(message)
}

fn translated(message: &str) -> Option<String> {
    messages::english(message)
        .or_else(|| rules::english(message))
        .map(str::to_owned)
        .or_else(|| request(message))
        .or_else(|| validation(message))
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn between<'a>(message: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    message
        .strip_prefix(prefix)?
        .strip_suffix(suffix)
        .filter(|s| !s.is_empty())
}

fn request(message: &str) -> Option<String> {
    if let Some(max) = between(message, "请求体超过上限 ", " 字节").filter(|s| digits(s)) {
        return Some(format!(
            "The request body exceeds the limit of {max} bytes."
        ));
    }
    if let Some(max) = between(message, "单次上报最多 ", " 条").filter(|s| digits(s)) {
        return Some(format!("Upload up to {max} captures per request."));
    }
    if let Some(minutes) =
        between(message, "申请过于频繁，请 ", " 分钟后再试").filter(|s| digits(s))
    {
        let unit = if minutes == "1" { "minute" } else { "minutes" };
        return Some(format!(
            "Too many friend requests. Try again in {minutes} {unit}."
        ));
    }
    if let Some(options) = message.strip_prefix("source 必须为 ") {
        let names = options.split('、').collect::<Vec<_>>().join(", ");
        return Some(format!("source must be one of {names}."));
    }
    let (seq, detail) = message.strip_prefix("序号 ")?.split_once(' ')?;
    if !digits(seq) {
        return None;
    }
    if detail == "不在该玩家当前保留的历史中，请刷新时间轴" {
        return Some(format!(
            "Entry #{seq} is no longer in this player’s history. Refresh the timeline."
        ));
    }
    let key = between(detail, "的 ", " 分区变化过大，无法准确还原更早的内容")?;
    Some(format!("The change to partition {key} at #{seq} was too large to reconstruct earlier data accurately."))
}

fn integer_range(message: &str) -> Option<String> {
    let (field, bounds) = message.strip_suffix(" 的整数")?.rsplit_once(" 必须是 ")?;
    let (min, max) = bounds.split_once(" 到 ")?;
    min.parse::<i64>().ok()?;
    max.parse::<i64>().ok()?;
    Some(format!(
        "{field} must be an integer between {min} and {max}."
    ))
}

fn validation(message: &str) -> Option<String> {
    if let Some(range) = integer_range(message) {
        return Some(range);
    }
    if let Some(path) = message.strip_suffix(" 的数据类型不正确") {
        return Some(format!("Incorrect data type for {path}."));
    }
    if let Some(max) =
        between(message, "该精英阶段的干员等级必须在 1 到 ", " 之间").filter(|s| digits(s))
    {
        return Some(format!(
            "Operator level must be between 1 and {max} at this Elite rank."
        ));
    }
    if let Some(id) = between(message, "干员模板 ", " 必须是对象") {
        return Some(format!("Operator template {id} must be an object."));
    }
    if let Some(id) = message.strip_prefix("当前资源中没有物品 ") {
        return Some(format!(
            "Item {id} is missing from the current content pack."
        ));
    }
    if let Some(name) = message.strip_suffix(" 请在基础状态中修改") {
        return Some(format!("Edit {name} in the status partition."));
    }
    if let Some(name) = message.strip_suffix(" 请在 consumable 分区中修改") {
        return Some(format!("Edit {name} in the consumable partition."));
    }
    if let Some(id) = between(message, "关卡 ", " 必须是对象") {
        return Some(format!("Stage {id} must be an object."));
    }
    if let Some(id) = between(message, "关卡 ", " 的 stageId 不匹配") {
        return Some(format!("The stageId does not match stage {id}."));
    }
    if message.starts_with("/collect/") {
        if let Some(path) = message.strip_suffix(" 必须是对象") {
            return Some(format!("{path} must be an object."));
        }
        if let Some(path) = message.strip_suffix(" 状态无效") {
            return Some(format!("Invalid state at {path}."));
        }
    }
    if let Some(theme) = message.strip_prefix("未知集成战略主题：") {
        return Some(format!("Unknown Integrated Strategies theme: {theme}"));
    }
    if let Some(field) = between(message, "集成战略累计记录 ", " 格式无效") {
        return Some(format!(
            "Invalid format for the Integrated Strategies record {field}."
        ));
    }
    if let Some(cap) = message
        .strip_prefix("当前技能等级须为 1 到 ")
        .filter(|s| digits(s))
    {
        return Some(format!("Skill level must be between 1 and {cap}."));
    }
    if let Some(field) = between(message, "内容包字段 ", "）") {
        let (name, types) = field.split_once(" 无法按 ")?;
        let (expected, actual) = types.split_once(" 读取（")?;
        let expected = match expected {
            "整数" => "integer",
            "枚举" => "enum",
            "布尔值" => "boolean",
            "字符串" => "string",
            other => other,
        };
        let actual = if actual == "未声明" {
            "undeclared"
        } else {
            actual
        };
        return Some(format!(
            "Cannot read content pack field {name} as {expected} ({actual})."
        ));
    }
    let field = message.strip_prefix("无效的卫戍协议操作字段 ")?;
    Some(format!("Invalid Stronghold Protocol action field: {field}"))
}
