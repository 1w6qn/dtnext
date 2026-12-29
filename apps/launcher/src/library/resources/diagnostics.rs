pub(super) fn package_error(line: &str) -> String {
    if !crate::window::is_english() {
        return line.to_owned();
    }
    // data-package 使用 dtnext-log 的文本格式，error 字段是经过脱敏的 JSON 字符串。
    let error = line
        .split_once(": command failed error=")
        .and_then(|(_, value)| serde_json::from_str::<String>(value).ok());
    let mut rest = error.as_deref().unwrap_or(line);
    let mut parts = Vec::new();
    loop {
        let (cause, next) = rest.split_once(": ").unwrap_or((rest, ""));
        let Some(text) = english(cause) else {
            if parts.is_empty() {
                return crate::window::tr(line).to_owned();
            }
            parts.push(rest.to_owned());
            break;
        };
        parts.push(text);
        if next.is_empty() {
            break;
        }
        rest = next;
    }
    parts.join(": ")
}

fn english(message: &str) -> Option<String> {
    if let Some((client, detail)) = message
        .strip_prefix("PC ")
        .and_then(|s| s.split_once(" · 资源 "))
    {
        if let Some(version) = detail
            .strip_suffix("。本机文件缺失或发生变化时，可在「本机资源」导入对应版本的完整发布。")
        {
            return Some(format!(
                "PC {client} · Resources {version}. If local files are missing or have changed, import a complete matching release in Resources."
            ));
        }
        if let Some(version) =
            detail.strip_suffix(" 准备失败。请补齐下列文件，或在「本机资源」导入同版本完整发布。")
        {
            return Some(format!(
                "Could not prepare PC {client} · Resources {version}. Restore the files below or import a complete matching release in Resources."
            ));
        }
    }
    let between = |prefix: &str, suffix: &str| message.strip_prefix(prefix)?.strip_suffix(suffix);
    if let Some(version) = between("本机 PC ", " 尚不在本版本 DTNext 支持的表结构范围内")
    {
        return Some(format!(
            "This version of DTNext does not support the schemas for PC {version}."
        ));
    }
    if let Some(name) = between("安装目录缺少匹配的表包 ", "，请先在游戏里完成资源更新")
    {
        return Some(format!(
            "The installation lacks a matching {name} bundle. Finish updating resources in the game first."
        ));
    }
    if let Some(path) = between(
        "缺少客户端表结构：",
        "。请选择匹配版本的完整资源发布，或补齐 schemas 目录。",
    ) {
        return Some(format!(
            "Missing client schema: {path}. Select a matching full release or complete the schemas folder."
        ));
    }
    if let Some(counts) = between("本机表包未能完整读取或解析（", "）") {
        return Some(format!(
            "Could not read or parse all local table bundles ({counts})."
        ));
    }
    for (prefix, label) in [
        ("读取本机资源 ", "Reading local resource"),
        (
            "无法读取必需的资源目录 ",
            "Could not read required resource directory",
        ),
        (
            "资源目录缺少 JSON 文件：",
            "Resource directory has no JSON files:",
        ),
        ("本机表包读取失败：", "Could not read local table bundle:"),
        (
            "读取时安装表包已改变：",
            "Installed table bundle changed while reading:",
        ),
        (
            "资源载荷不是本地普通文件：",
            "Resource payload is not a regular local file:",
        ),
    ] {
        if let Some(value) = message.strip_prefix(prefix) {
            return Some(format!("{label} {value}"));
        }
    }
    Some(match message {
        "请选择已经保存的本机资源库" => "Select a saved local resource library.",
        "资源库必须是目录" => "The resource library must be a directory.",
        "缓存目录不能指向其他位置" => "The cache directory cannot be redirected.",
        "无法识别游戏安装目录" => "Could not identify the game installation folder.",
        "从安装目录准备资源需要使用本地配置源" => "Preparing installed resources requires a local configuration source.",
        "资源库或缓存不能写入游戏安装目录" => "The resource library and cache must be outside the game folder.",
        "无法确认资源输出目录" => "Could not verify the resource output folder.",
        "本机资源路径越过安装目录" => "The local resource path is outside the installation folder.",
        "本机资源大小异常" => "Invalid local resource size.",
        "本机游戏安装目录不可读" => "Could not read the game installation folder.",
        "找不到游戏客户端" => "Game client not found.",
        "本机资源版本格式无效" => "Invalid local resource version format.",
        "本机资源版本与请求不一致" => "Local resources do not match the requested version.",
        "游戏正在更新资源，请等更新结束后重试" => "The game is updating resources. Try again when it finishes.",
        "缺少客户端版本" => "Missing client version.",
        "准备期间游戏资源已变化，请等更新结束后重试" => "Game resources changed during preparation. Try again after the update.",
        "安装包缺少资源目录" => "The installation lacks a resource folder.",
        "本机资源清单缺少条目" => "The local resource manifest lacks entries.",
        "安装目录没有可读取的表包" => "No readable table bundles in the installation folder.",
        "表包名称不合法" => "Invalid table bundle name.",
        "本机清单存在非法或重复的表包名" => "The local manifest contains invalid or duplicate table bundle names.",
        "本机表包大小不合法" => "Invalid local table bundle size.",
        "安装包尚未生成带表版本的热更新清单，请先让游戏完成资源更新" => "The update manifest lacks table versions. Finish updating resources in the game first.",
        "读取表包名称" => "Reading table bundle name",
        "安装表包不完整" => "Incomplete installed table bundle.",
        "本机表包在读取期间发生变化" => "The local table bundle changed while it was being read.",
        _ => return None,
    }.to_owned())
}
