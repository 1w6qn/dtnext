use super::*;

pub(super) fn scan_tree(root: &Path) -> Result<Scan> {
    if !root.is_dir() {
        bail!("reference tree not found: {}", root.display());
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).with_context(|| format!("read dir {}", dir.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("cs") {
                paths.push(path);
            }
        }
    }
    paths.sort();

    let protocol_dir = root.join("Assembly-CSharp").join("Torappu");
    let mut scan = Scan::default();
    for path in &paths {
        let source = std::fs::read_to_string(path).unwrap_or_default();
        let relative = path.strip_prefix(root).unwrap_or(path);
        scan.files += 1;
        scan_file(&source, relative, path.parent() == Some(protocol_dir.as_path()), &mut scan);
    }
    scan.binds
        .sort_by(|a, b| a.path.cmp(&b.path).then(a.response.cmp(&b.response)));
    scan.binds
        .dedup_by(|a, b| a.path == b.path && a.response == b.response);
    Ok(scan)
}

fn scan_file(source: &str, relative: &Path, root_protocol: bool, scan: &mut Scan) {
    let mut depth = 0usize;
    let mut classes = Vec::new();
    let mut property_name = None;
    for raw_line in source.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            if let Some(args) = line.strip_prefix("[JsonProperty(") {
                let value = args.strip_prefix("PropertyName = ").unwrap_or(args);
                property_name = value.strip_prefix('"').and_then(|s| s.split_once('"')).map(|(name, _)| name);
            }
            continue;
        }
        let wire = property_name.take();
        if line == "{" {
            depth += 1;
            continue;
        }
        if line.starts_with('}') {
            if classes.last().is_some_and(|&(level, _)| level == depth) {
                classes.pop();
            }
            depth = depth.saturating_sub(1);
            continue;
        }
        if let Some((name, base)) = parse_class_decl(line) {
            scan.classes.entry(name.to_owned()).or_insert(ClassInfo {
                base,
                root_protocol,
                fields: Vec::new(),
            });
            if root_protocol {
                classes.push((depth + 1, name));
            }
            continue;
        }
        let Some(&(level, class_name)) = classes.last() else { continue };
        if depth != level {
            continue;
        }
        let Some(mut field) = parse_field(line) else {
            continue;
        };
        if let Some(name) = wire {
            field.name = name.to_owned();
        }
        if let Some(info) = scan.classes.get_mut(class_name) {
            if !info
                .fields
                .iter()
                .any(|existing| existing.name == field.name)
            {
                info.fields.push(field);
            }
        }
    }
    for bind in parse_binds(source, relative) {
        scan.binds.push(bind);
    }
}

fn parse_class_decl(line: &str) -> Option<(&str, Option<String>)> {
    if !line.starts_with("public ") {
        return None;
    }
    let (_, after) = line.split_once(" class ")?;
    let len = after.bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_').count();
    let name = &after[..len];
    if name.is_empty() {
        return None;
    }
    let rest = &after[name.len()..];
    let base = rest.split_once(':').and_then(|(_, tail)| {
        let candidate = tail
            .trim()
            .split(|c: char| c == ' ' || c == '{' || c == ',' || c == '<')
            .next()
            .unwrap_or("")
            .trim();
        if candidate.is_empty() || candidate == "where" {
            None
        } else {
            Some(candidate.to_string())
        }
    });
    Some((name, base))
}

fn parse_field(line: &str) -> Option<FieldInfo> {
    let rest = line.strip_prefix("public ")?;
    // Cpp2Il 的集合初始化器可含构造调用，对象初始化器的分号则可能在后续行。
    let decl = match rest.split_once('=') {
        Some((decl, value)) if !value.starts_with('>') => decl.trim_end(),
        _ => rest.strip_suffix(';')?.trim_end(),
    };
    if decl.contains('(') {
        return None;
    }
    // 字段名是最后一个空白分隔的 token：泛型类型（Dictionary<string, List<ItemBundle>>）
    // 自身可能含空格，不能按第一个空格切类型/名字。
    let (ty, name) = decl.rsplit_once(char::is_whitespace)?;
    let ty = ty.trim();
    let name = name.trim();
    if ty.is_empty() || name.is_empty() {
        return None;
    }
    // 修饰符不是字段：public static int foo; 之类不能在根协议类里当数据字段。
    if ty
        .split_whitespace()
        .any(|word| matches!(word, "static" | "const" | "readonly"))
    {
        return None;
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(FieldInfo {
        name: name.to_string(),
        ty: ty.to_string(),
    })
}

fn parse_binds(source: &str, relative: &Path) -> Vec<Bind> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(found) = source[cursor..].find("BindToResponse") {
        let after_name = cursor + found + "BindToResponse".len();
        let start = cursor + found;
        cursor = after_name;
        let Some(rest) = source[after_name..].strip_prefix('<') else {
            continue;
        };
        let Some(gt) = rest.find('>') else { continue };
        let class = rest[..gt].trim();
        let tail = rest[gt + 1..].trim_start();
        let Some(tail) = tail.strip_prefix('(') else {
            continue;
        };
        let tail = tail.trim_start();
        let Some(tail) = tail.strip_prefix('"') else {
            continue;
        };
        let Some(end) = tail.find('"') else { continue };
        let line_no = source[..start].lines().count();
        let relative = relative.to_string_lossy().replace('\\', "/");
        out.push(Bind {
            path: normalize_path(&tail[..end]),
            response: class.to_string(),
            location: format!("{relative}:{line_no}"),
        });
    }
    out
}
