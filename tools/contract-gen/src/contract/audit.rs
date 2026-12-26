mod report {
    use std::collections::{BTreeMap, BTreeSet};

    use std::io::Write;

    use serde_json::json;

    use super::*;

    impl Contracts {
        pub fn write_route_index(&self, mut out: impl Write) -> Result<()> {
            let endpoints: Vec<_> = self.routes().collect();
            serde_json::to_writer(
                &mut out,
                &json!({
                    "schemaVersion": 1,
                    "contractVersion": self.manifest_version,
                    "endpoints": endpoints,
                }),
            )?;
            writeln!(out)?;
            Ok(())
        }

        pub fn print_report(&self) {
            let surface = &self.surface;
            let rows = &self.rows;
            let covered = surface.iter().filter(|code| code.implemented).count();
            let implemented = rows.iter().filter(|row| row.implemented).count();
            let aliases = alias_paths(surface);
            println!(
                "contract-gen surface report (schema v{})",
                self.surface_version
            );
            println!("  source: {}", self.surface_source);
            println!(
                "  service codes: {} rows / {} unique paths / {} aliases: {}",
                surface.len(),
                surface.len() - aliases.len(),
                aliases.len(),
                aliases.join(", ")
            );
            println!(
                "  endpoints: {} declared / {} implemented",
                rows.len(),
                implemented
            );
            println!("  covered service codes: {covered}");
            println!(
            "  type map: {} paths / {} request+response / {} unmatched / ground truth {}/{} bind pairs (source: {})",
            self.type_map.mappings.len(),
            self.type_map.stats.both,
            self.type_map.stats.unmatched,
            self.type_map.stats.bind_hits,
            self.type_map.stats.bind_pairs,
            self.type_map.source
        );
            println!();
            let mut domains: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
            for code in surface {
                let domain = code
                    .path
                    .trim_start_matches('/')
                    .split('/')
                    .next()
                    .unwrap_or("");
                let entry = domains.entry(domain).or_insert((0, 0));
                entry.0 += 1;
                if code.implemented {
                    entry.1 += 1;
                }
            }
            println!(
                "  {:<14} {:>6} {:>6} {:>4}",
                "domain", "codes", "done", "pct"
            );
            for (domain, (total, done)) in &domains {
                let pct = if *total == 0 { 0 } else { done * 100 / total };
                println!("  {:<14} {:>6} {:>6} {:>3}%", domain, total, done, pct);
            }
            println!();
            println!(
            "  hint: mark an endpoint \"surface\": \"generic\" when it is not a client ServiceCode."
        );
        }
    }

    fn alias_paths(surface: &[SurfaceRow]) -> Vec<&str> {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        surface
            .iter()
            .filter(|row| !seen.insert(row.path.as_str()))
            .map(|row| row.path.as_str())
            .collect()
    }
}

mod validate {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    mod endpoint {
        include!("audit/endpoint.rs");
    }

    pub(super) fn declarations(rows: &[Row]) -> Result<Declarations> {
        let mut items = Declarations::default();
        let mut requests = BTreeMap::new();
        let mut functions = BTreeSet::new();
        let mut variants = BTreeMap::new();
        for (index, row) in rows.iter().enumerate() {
            if let Some(body) = &row.body {
                let name = row
                    .request
                    .as_deref()
                    .context("body without request type")?;
                match requests.get(name) {
                    Some(previous) if *previous != body => {
                        bail!("conflicting request type in body declarations: {name}");
                    }
                    Some(_) => {}
                    None => {
                        requests.insert(name, body);
                        items.request_rows.push(index);
                    }
                }
            }
            if let Some(handler) = &row.handler {
                let domain = (row.method == Method::Post).then_some(handler.domain.as_str());
                let key = (row.method, domain, handler.variant.as_str());
                match variants.insert(key, handler) {
                    Some(previous) if previous != handler => {
                        bail!(
                            "conflicting declarations for handler variant {}: {} and {} at {}",
                            handler.variant,
                            previous.name,
                            handler.name,
                            row.path
                        );
                    }
                    Some(_) => {}
                    None => items.handlers.push(handler.clone()),
                }
            }
            if row.response_layout.is_some() {
                let handler = row
                    .handler
                    .as_ref()
                    .context("response layout without handler")?;
                let encoder = row
                    .encoder
                    .clone()
                    .unwrap_or_else(|| handler.name.replace("::", "_"));
                if !is_rust_ident(&encoder) {
                    bail!("invalid response encoder {encoder} at {}", row.path);
                }
                let function = format!("{encoder}_body");
                if !functions.insert(function.clone()) {
                    bail!("duplicate generated response function: {function}");
                }
                items.response_functions.push((index, function));
            }
        }
        for handler in &items.handlers {
            if let HandlerInput::Post(PostInput::Request(request) | PostInput::Fallible(request)) =
                &handler.input
            {
                if !requests.contains_key(request.as_str()) {
                    bail!("unknown request decoder {request} for {}", handler.name);
                }
            }
        }
        Ok(items)
    }

    pub(super) fn is_rust_ident(name: &str) -> bool {
        let mut chars = name.chars();
        match chars.next() {
            Some(first) if first.is_ascii_lowercase() || first == '_' => {}
            _ => return false,
        }
        chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    }

    pub(super) fn build_rows(endpoints: &[EndpointDef]) -> Result<Vec<Row>> {
        let mut rows = Vec::with_capacity(endpoints.len());
        let mut seen = BTreeSet::new();
        for endpoint in endpoints {
            let method = endpoint::route_method(endpoint)?;
            if !seen.insert((endpoint.path.as_str(), method)) {
                bail!("duplicate endpoint: {} {}", method.as_str(), endpoint.path);
            }
            rows.push(endpoint::build(endpoint, method)?);
        }
        for row in &rows {
            if row.implemented && row.handler.is_none() {
                bail!("implemented endpoint {} needs a handler", row.path);
            }
            if !row.implemented && row.handler.is_some() {
                bail!("planned endpoint {} must not declare a handler", row.path);
            }
        }
        rows.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then(a.method.cmp(&b.method))
                .then(a.service.cmp(&b.service))
        });
        Ok(rows)
    }

    pub(super) fn build_errors(file: &ErrorsFile) -> Result<Vec<ErrorRow>> {
        let mut out = Vec::with_capacity(file.errors.len());
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for def in &file.errors {
            if !is_service_code_name(&def.code) {
                bail!("error code must be UPPER_SNAKE ascii: {}", def.code);
            }
            if !seen.insert(def.code.clone()) {
                bail!("duplicate error code: {}", def.code);
            }
            if !(400..=599).contains(&def.status) {
                bail!(
                    "error {} has a non-error HTTP status {}",
                    def.code,
                    def.status
                );
            }
            if def.body.trim().is_empty() {
                bail!("error {} has an empty body", def.code);
            }
            let wire_code = if def.wire_code.is_empty() {
                def.code.clone()
            } else {
                def.wire_code.clone()
            };
            if !is_service_code_name(&wire_code) {
                bail!(
                    "error {} wire_code must be UPPER_SNAKE ascii: {}",
                    def.code,
                    wire_code
                );
            }
            let placeholders = def.body.matches("{msg}").count();
            let template = match placeholders {
                0 => None,
                1 => Some(def.body.clone()),
                other => bail!(
                    "error {} body has {} {{msg}} placeholders (at most 1)",
                    def.code,
                    other
                ),
            };
            let filled = template
                .clone()
                .unwrap_or_else(|| def.body.clone())
                .replace("{msg}", "x");
            let parsed: serde_json::Value = serde_json::from_str(&filled)
                .with_context(|| format!("error {} body is not JSON: {}", def.code, def.body))?;
            let Some(object) = parsed.as_object() else {
                bail!("error {} body must be a JSON object", def.code);
            };
            if !object.contains_key("msg") {
                bail!("error {} body must carry a msg field", def.code);
            }
            match object.get("code").and_then(|value| value.as_str()) {
                Some(code) if code == wire_code => {}
                Some(code) => bail!(
                    "error {} body declares code {code}, expected {wire_code}",
                    def.code
                ),
                None => {}
            }
            if template.is_none() && wire_code != def.code {
                bail!(
                    "error {} declares wire_code {} but its static body carries no code",
                    def.code,
                    wire_code
                );
            }
            out.push(ErrorRow {
                code: def.code.clone(),
                status: def.status,
                body: def.body.clone(),
                wire_code,
                template,
                note: def.note.clone(),
            });
        }
        Ok(out)
    }

    pub(super) fn build_results(file: &ResultsFile) -> Result<Vec<ResultDefJson>> {
        let mut out = Vec::with_capacity(file.results.len());
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for def in &file.results {
            if !is_service_code_name(&def.code) {
                bail!("result code must be UPPER_SNAKE ascii: {}", def.code);
            }
            if !seen.insert(def.code.clone()) {
                bail!("duplicate result code: {}", def.code);
            }
            if !(0..=999).contains(&def.result) {
                bail!(
                    "result {} has an out-of-range value {}",
                    def.code,
                    def.result
                );
            }
            if def.note.trim() != def.note {
                bail!("result {} note has stray whitespace", def.code);
            }
            let parsed: serde_json::Value = serde_json::from_str(&def.body)
                .with_context(|| format!("result {} body is not JSON: {}", def.code, def.body))?;
            let Some(object) = parsed.as_object() else {
                bail!("result {} body must be a JSON object", def.code);
            };
            match object.get("result").and_then(|value| value.as_i64()) {
                Some(value) if value == def.result => {}
                other => bail!("result {} body declares result {:?}", def.code, other),
            }
            out.push(def.clone());
        }
        Ok(out)
    }

    fn normalize_surface_path(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{}", trimmed.trim_start_matches('/'))
        }
    }

    fn is_service_code_name(name: &str) -> bool {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    }

    pub(super) fn build_surface(
        codes: Vec<SurfaceCodeDef>,
        rows: &[Row],
    ) -> Result<Vec<SurfaceRow>> {
        if codes.is_empty() {
            bail!("service-code manifest has no codes");
        }
        let mut out = Vec::with_capacity(codes.len());
        for def in codes {
            if !is_service_code_name(&def.code) {
                bail!("service code must be UPPER_SNAKE ascii: {}", def.code);
            }
            let path = normalize_surface_path(&def.path);
            if path.len() < 2 || path.split('/').skip(1).any(|seg| seg.is_empty()) {
                bail!(
                    "service code {} has malformed path {:?}",
                    def.code,
                    def.path
                );
            }
            if def.note.trim() != def.note {
                bail!("service code {} note has stray whitespace", def.code);
            }
            if !def.raw_path.is_empty() && normalize_surface_path(&def.raw_path) != path {
                bail!(
                    "service code {} path {:?} does not match raw_path {:?} after normalization",
                    def.code,
                    def.path,
                    def.raw_path
                );
            }
            out.push(SurfaceRow {
                code: def.code,
                path,
                kind: SurfaceKind::parse(&def.match_kind)?,
                refs: def.refs,
                implemented: false,
            });
        }
        out.sort_by(|a, b| a.path.cmp(&b.path).then(a.code.cmp(&b.code)));
        // 两张表均按路径排序，同一路径可能有多个 HTTP 方法或多个服务码。
        let mut implemented = rows.iter().filter(|row| row.implemented).peekable();
        for code in &mut out {
            while implemented.peek().is_some_and(|row| row.path < code.path) {
                implemented.next();
            }
            code.implemented = implemented.peek().is_some_and(|row| row.path == code.path);
        }
        let mut paths = out.iter().peekable();
        for row in rows.iter().filter(|row| row.client_surface) {
            while paths.peek().is_some_and(|code| code.path < row.path) {
                paths.next();
            }
            if paths.peek().is_none_or(|code| code.path != row.path) {
                bail!(
                "endpoint {} is declared client surface but is not in the service-code manifest \
                 (add it there, or mark the endpoint \"surface\": \"generic\")",
                row.path
            );
            }
        }
        Ok(out)
    }

    fn check_body_fields(row: &Row, request: &TypeRefDef) -> Result<()> {
        let Some(body) = row.body.as_ref() else {
            return Ok(());
        };
        for field in &body.fields {
            if !field.client {
                continue;
            }
            let matched = request
                .fields
                .iter()
                .find(|client| field.wire.iter().any(|wire| wire == &client.name));
            let Some(client) = matched else {
                bail!(
                "body field {} ({}) in {} is not a field of client class {} (client fields: {}); \
                 mark it \"source\": \"compat\" if it is deliberate",
                field.name,
                field.wire.join("|"),
                row.path,
                request.class,
                client_field_names(request)
            );
            };
            if let Some(allowed) = allowed_field_types(&client.ty) {
                if !allowed.contains(&field.ty) {
                    bail!(
                        "body field {} in {} declares {} but client class {} has {} {}",
                        field.name,
                        row.path,
                        field.ty.as_str(),
                        request.class,
                        client.ty,
                        client.name
                    );
                }
            }
        }
        Ok(())
    }

    fn allowed_field_types(client_ty: &str) -> Option<&'static [FieldTy]> {
        const STR: &[FieldTy] = &[
            FieldTy::Str,
            FieldTy::NullableStr,
            FieldTy::StrOrNumber,
            FieldTy::StrOrInteger,
        ];
        const INT: &[FieldTy] = &[FieldTy::I64, FieldTy::StrOrNumber, FieldTy::StrOrInteger];
        const INT_LIST: &[FieldTy] = &[FieldTy::I64List, FieldTy::I64Items];
        const STR_LIST: &[FieldTy] = &[FieldTy::StringList, FieldTy::StringItems];
        match client_ty.trim() {
            "string" => Some(STR),
            "int" | "long" | "short" | "byte" | "uint" | "ulong" => Some(INT),
            "List<int>" | "List<long>" | "List<short>" => Some(INT_LIST),
            "List<string>" => Some(STR_LIST),
            _ => None,
        }
    }

    fn client_field_names(request: &TypeRefDef) -> String {
        let names: Vec<&str> = request
            .fields
            .iter()
            .take(12)
            .map(|field| field.name.as_str())
            .collect();
        if names.is_empty() {
            "(none)".to_string()
        } else {
            names.join(", ")
        }
    }

    fn check_response_layout(
        row: &Row,
        layout: &[ResponseFieldRow],
        response: &TypeRefDef,
    ) -> Result<()> {
        let declared: Vec<&str> = response.fields.iter().map(|f| f.name.as_str()).collect();
        // 未能提取字段的响应类（如 syncPushMessage）无法校验字段类型。
        if declared.is_empty() {
            return Ok(());
        }
        for field in layout {
            if !field.client {
                continue;
            }
            let Some(info) = response.fields.iter().find(|info| info.name == field.wire) else {
                bail!(
                "response layout field {} (wire {}) for {} is not a field of client class {} (client fields: {:?})",
                field.name,
                field.wire,
                row.path,
                response.class,
                declared
            );
            };
            match field.kind {
                RespKind::I64 => {
                    if !matches!(
                        info.ty.as_str(),
                        "long" | "int" | "short" | "sbyte" | "byte" | "uint" | "ulong" | "ushort"
                        // 这些客户端枚举没有 StringEnumConverter，线形为整数。
                        | "GachaDetailData.GachaObjGroupType"
                        | "Act24SideEatResponse.EndingAction"
                    ) {
                        bail!(
                        "response field {} in {} declares i64 but client class field type is {}",
                        field.name,
                        row.path,
                        info.ty
                    );
                    }
                }
                RespKind::Bool => {
                    if info.ty != "bool" {
                        bail!(
                        "response field {} in {} declares bool but client class field type is {}",
                        field.name,
                        row.path,
                        info.ty
                    );
                    }
                }
                RespKind::Delta => {
                    if !info.ty.contains("PlayerDataDelta") {
                        bail!(
                        "response field {} in {} declares delta but client class field type is {}",
                        field.name,
                        row.path,
                        info.ty
                    );
                    }
                }
                RespKind::Json | RespKind::OptionalJson => {}
            }
        }
        Ok(())
    }

    /// 类型名校验（fail-closed）：声明为 client 的端点，其 request/response 类名与响应 envelope
    /// 必须与客户端类型映射一致；服务端自有类型必须显式标 type_source = internal。
    pub(super) fn validate_types(rows: &[Row], type_map: &TypeMapFile) -> Result<()> {
        let lookup: BTreeMap<&str, &TypeMapEntry> = type_map
            .mappings
            .iter()
            .map(|entry| (entry.path.as_str(), entry))
            .collect();
        for row in rows {
            if !row.client_types {
                continue;
            }
            if !row.client_surface {
                bail!(
                "endpoint {} is generic surface but keeps client types (set \"type_source\": \"internal\")",
                row.path
            );
            }
            let Some(entry) = lookup.get(row.path.as_str()) else {
                bail!(
                "endpoint {} has no client type mapping (run cargo xtask contract type-map, or mark \"type_source\": \"internal\")",
                row.path
            );
            };
            let Some(response) = entry.response.as_ref() else {
                bail!(
                "client type map has no response class for {} (mark \"type_source\": \"internal\" if it is not a client contract)",
                row.path
            );
            };
            if response.class != row.response {
                bail!(
                    "endpoint {} declares response {} but the client contract is {} ({})",
                    row.path,
                    row.response,
                    response.class,
                    response.confidence
                );
            }
            if let Some(declared) = row.request.as_ref() {
                match entry.request.as_ref() {
                    Some(request) if &request.class == declared => {
                        check_body_fields(row, request)?;
                    }
                    Some(request) => bail!(
                        "endpoint {} declares request {} but the client contract is {} ({})",
                        row.path,
                        declared,
                        request.class,
                        request.confidence
                    ),
                    None => bail!(
                    "endpoint {} declares request {} but the client contract has no request class",
                    row.path,
                    declared
                ),
                }
            }
            if entry.envelope != row.envelope.as_str() {
                bail!(
                    "endpoint {} declares envelope {} but client response {} implies {}",
                    row.path,
                    row.envelope.as_str(),
                    response.class,
                    entry.envelope
                );
            }
            if row.envelope == Envelope::Delta {
                let declared: Vec<&str> = response.fields.iter().map(|f| f.name.as_str()).collect();
                if !declared.iter().any(|name| *name == "playerDataDelta") {
                    bail!(
                    "delta endpoint {} response class {} does not declare playerDataDelta (client fields: {:?})",
                    row.path,
                    response.class,
                    declared
                );
                }
            }
            if let Some(layout) = &row.response_layout {
                check_response_layout(row, layout, response)?;
            }
        }
        Ok(())
    }
}
