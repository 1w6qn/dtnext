use super::*;

fn numeric_id(value: &str) -> Result<u32> {
    if value.is_empty() || value.len() > 10 || !value.bytes().all(|c| c.is_ascii_digit()) {
        bail!("MAA 分享码须为正整数");
    }
    let id: u32 = value.parse().context("MAA 分享码超出范围")?;
    if id == 0 || id > i32::MAX as u32 {
        bail!("MAA 分享码超出范围");
    }
    Ok(id)
}

fn remote_id(value: &str) -> Result<u32> {
    if value
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("maa://"))
    {
        return numeric_id(&value[6..]);
    }
    let path = value
        .strip_prefix("https://prts.plus/")
        .or_else(|| value.strip_prefix("https://prts.maa.plus/"))
        .context("仅支持官方 HTTPS 作业链接、maa://分享码或 JSON")?;
    // Exact host/path allowlist: no credentials, query strings, fragments,
    // percent escapes or redirection targets become an outbound destination.
    let id = path
        .strip_prefix("copilot/get/")
        .or_else(|| path.strip_prefix("copilot/"))
        .context("不支持该官方站点链接，请复制单份作业的分享码")?;
    numeric_id(id.strip_suffix('/').unwrap_or(id))
}

fn share_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '(' | ')'
                | '['
                | ']'
                | '<'
                | '>'
                | '"'
                | '\''
                | '`'
                | ','
                | ';'
                | '!'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '【'
                | '】'
                | '《'
                | '》'
                | '，'
                | '。'
                | '；'
                | '！'
                | '？'
                | '、'
        )
}

fn explicit_share_text(value: &str) -> Result<u32> {
    if value.len() > 4096 {
        bail!("分享文案超过 4 KiB，请粘贴单份作业代码／链接或完整 JSON");
    }
    let mut target = None;
    let mut record = |id| -> Result<()> {
        if target.is_some_and(|old| old != id) {
            bail!("分享文案包含多个不同作业，请一次只导入一份");
        }
        target = Some(id);
        Ok(())
    };
    for (offset, _) in value.char_indices() {
        let rest = &value[offset..];
        let boundary = offset == 0
            || value[..offset]
                .chars()
                .next_back()
                .is_some_and(|c| share_separator(c) || c == ':' || c == '：');
        if !boundary {
            continue;
        }
        if ["maa://", "https://", "http://"].iter().any(|scheme| {
            rest.get(..scheme.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
        }) {
            let end = rest
                .char_indices()
                .find_map(|(index, c)| share_separator(c).then_some(index))
                .unwrap_or(rest.len());
            record(remote_id(rest[..end].trim_end_matches('.'))?)?;
        }
        // Bare numbers in prose are never guessed. A numeric code must follow
        // one of these explicit MAA/share labels and a real colon separator.
        for label in [
            "MAA作业代码",
            "MAA 作业代码",
            "MAA作业码",
            "MAA 作业码",
            "MAA分享码",
            "MAA 分享码",
            "作业代码",
            "作业码",
        ] {
            if let Some(after) = rest
                .get(..label.len())
                .filter(|prefix| prefix.eq_ignore_ascii_case(label))
                .map(|_| &rest[label.len()..])
            {
                let after = after.trim_start();
                if let Some(code) = after.strip_prefix(':').or_else(|| after.strip_prefix('：')) {
                    let code = code.trim_start();
                    if code.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                        let end = code
                            .char_indices()
                            .find_map(|(index, c)| share_separator(c).then_some(index))
                            .unwrap_or(code.len());
                        if code[end..]
                            .trim_start_matches(|c| share_separator(c) || c == '/' || c == '|')
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_digit)
                        {
                            bail!("分享码字段包含多个数字代码，请一次只导入一份");
                        }
                        record(numeric_id(code[..end].trim_end_matches('.'))?)?;
                    }
                }
            }
        }
    }
    target.context("请输入作业 JSON、数字分享码、maa://代码或唯一官方作业链接")
}

fn classify_text(value: &str) -> Result<Input> {
    if value.starts_with('{') {
        return Ok(Input::Json(value.to_owned()));
    }
    if value.starts_with("```") {
        let (language, rest) = value.split_once('\n').context("JSON 代码围栏缺少正文")?;
        if !language.trim().eq_ignore_ascii_case("```json") && language.trim() != "```" {
            bail!("只支持单个 JSON 代码围栏，不执行其他代码");
        }
        let body = rest
            .trim_end()
            .strip_suffix("```")
            .context("JSON 代码围栏必须完整且末尾不能包含其他内容")?
            .trim();
        if !body.starts_with('{') || !parse_json(body.as_bytes())?.is_object() {
            bail!("代码围栏必须只包含一份 JSON 作业对象");
        }
        return Ok(Input::Json(body.to_owned()));
    }
    if value.bytes().all(|c| c.is_ascii_digit()) {
        return Ok(Input::Remote(numeric_id(value)?));
    }
    Ok(Input::Remote(explicit_share_text(value)?))
}

pub(super) fn classify(kind: &str, value: &str) -> Result<Input> {
    if value.len() > MAX_BYTES {
        bail!("作业内容超过 512 KiB");
    }
    let value = value.trim().trim_start_matches('\u{feff}').trim();
    if value.is_empty() {
        bail!("剪贴板或文件路径为空");
    }
    match kind {
        "text" => classify_text(value),
        "file" => {
            let value = value
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(value);
            validate_path(value)?;
            Ok(Input::File(PathBuf::from(value)))
        }
        _ => bail!("未知导入类型"),
    }
}

fn validate_path(value: &str) -> Result<()> {
    if value.len() > 4096
        || value.chars().any(|c| c.is_control())
        || value.starts_with("\\\\")
        || value.starts_with("//")
        || value.starts_with("\\??\\")
    {
        bail!("仅可读取明确指定的本地 JSON 文件，不支持网络或设备路径");
    }
    let path = Path::new(value);
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
    {
        bail!("请复制本地 .json 文件的绝对路径");
    }
    // Win32 treats reserved DOS names as devices even with an extension.
    for (index, component) in value.split(['/', '\\']).enumerate() {
        if index == 0 && component.len() == 2 && component.ends_with(':') {
            continue;
        }
        if component.contains(':') {
            bail!("不支持备用数据流或设备路径");
        }
        let stem = component
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            bail!("不支持 Windows 设备文件");
        }
    }
    Ok(())
}

fn read_limited(mut reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .context("作业正文读取失败")?;
    if bytes.len() > MAX_BYTES {
        bail!("作业内容超过 512 KiB");
    }
    Ok(bytes)
}

pub(super) fn load(input: Input) -> Result<Value> {
    let (bytes, remote) = match input {
        Input::Json(text) => (text.into_bytes(), false),
        Input::Remote(id) => (download(id)?, true),
        Input::Search(stage) => return search(&stage),
        Input::File(path) => {
            let canonical = path.canonicalize().context("无法定位本地 JSON 文件")?;
            let canonical_text = canonical.to_string_lossy();
            // Rust canonicalize returns the Win32 extended local-drive form.
            // It is an internal result, never an accepted user device path.
            let normalized = canonical_text
                .strip_prefix("\\\\?\\")
                .unwrap_or(&canonical_text);
            validate_path(normalized)?;
            let file = File::open(&canonical).context("无法打开本地 JSON 文件")?;
            let metadata = file.metadata().context("无法读取 JSON 文件信息")?;
            if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
                bail!("作业文件不是普通文件或超过 512 KiB");
            }
            (read_limited(file)?, false)
        }
    };
    decode(&bytes, remote)
}

pub(super) fn parse_json(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX_BYTES {
        bail!("作业内容超过 512 KiB");
    }
    let text = std::str::from_utf8(bytes).context("作业不是有效 UTF-8 文本")?;
    let text = text.trim_start_matches('\u{feff}');
    let result: Value = dtnext_json::from_str(text).context("作业不是有效 JSON")?;
    let mut stack = vec![(&result, 0)];
    let mut count = 0;
    while let Some((value, depth)) = stack.pop() {
        count += 1;
        if count > MAX_NODES || depth > MAX_DEPTH {
            bail!("作业 JSON 的深度或节点数超过上限");
        }
        match value {
            Value::Array(values) => stack.extend(values.iter().map(|v| (v, depth + 1))),
            Value::Object(values) => stack.extend(values.values().map(|v| (v, depth + 1))),
            _ => (),
        }
    }
    Ok(result)
}

fn decode(bytes: &[u8], remote: bool) -> Result<Value> {
    let mut value = parse_json(bytes)?;
    if remote || (value.get("status_code").is_some() && value.get("stage_name").is_none()) {
        if value["status_code"] != 200 {
            bail!("MAA 作业服务未返回成功状态，请检查分享码");
        }
        value = match value
            .get_mut("data")
            .and_then(|data| data.get_mut("content"))
        {
            Some(Value::String(text)) => parse_json(text.as_bytes())?,
            Some(content @ Value::Object(_)) => content.take(),
            _ => bail!("MAA 服务响应缺少作业 data.content"),
        };
    }
    if !value.is_object()
        || !value["stage_name"]
            .as_str()
            .is_some_and(|name| !name.trim().is_empty())
        || !value["actions"].is_array()
    {
        bail!("不是标准战斗作业：需要 stage_name 和 actions；不支持保全派驻作业集");
    }
    Ok(value)
}
