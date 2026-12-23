mod report {
    use std::collections::{BTreeMap, BTreeSet};

    use std::io::Write;

    use serde_json::json;

    use super::*;

    impl Contracts {
        pub fn write_route_index(&self, mut out: impl Write) -> Result<()> {
            let endpoints: Vec<_> = self
                .rows
                .iter()
                .map(|row| {
                    json!({
                        "method": row.method.as_str(),
                        "path": row.path,
                        "service": row.service,
                        "handler": row.handler.as_ref().map(|handler| &handler.name),
                        "implemented": row.implemented,
                        "envelope": row.envelope.as_str(),
                        "request": row.request,
                        "response": row.response,
                        "clientSurface": row.client_surface,
                    })
                })
                .collect();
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

    fn parse_handler(name: &str, endpoint: &EndpointDef, method: Method) -> Result<HandlerDecl> {
        let (domain, action) = name
            .split_once("::")
            .filter(|(domain, action)| is_rust_ident(domain) && is_rust_ident(action))
            .with_context(|| {
                format!(
                    "expected a domain::action {} binding at {}",
                    method.as_str(),
                    endpoint.path
                )
            })?;
        let (input, variant) = match method {
            Method::Get => {
                match (&endpoint.query, endpoint.input.as_deref()) {
                    (Some(query), None) => query.validate(&endpoint.path)?,
                    (None, Some("ignored")) => {}
                    _ => bail!(
                        "GET requires query fields or ignored input at {}",
                        endpoint.path
                    ),
                }
                (
                    HandlerInput::Get(endpoint.query.clone()),
                    handler_variant(name),
                )
            }
            Method::Post => {
                let request = || {
                    endpoint
                        .request
                        .clone()
                        .with_context(|| format!("binding without a request at {}", endpoint.path))
                };
                let input = match endpoint.input.as_deref() {
                    None if endpoint.body.is_some() => PostInput::Request(request()?),
                    Some("raw") => PostInput::Raw,
                    Some("ignored") => PostInput::Ignored,
                    Some("fallible") if endpoint.body.is_some() => PostInput::Fallible(request()?),
                    Some(parser)
                        if parser.starts_with(|c: char| c.is_ascii_uppercase())
                            && parser
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '_') =>
                    {
                        PostInput::Request(parser.to_owned())
                    }
                    _ => bail!("missing or invalid POST input at {}", endpoint.path),
                };
                (HandlerInput::Post(input), handler_variant(action))
            }
        };
        if !variant.starts_with(|c: char| c.is_ascii_alphabetic()) || variant == "Self" {
            bail!("invalid generated handler variant {variant:?} for {name}");
        }
        Ok(HandlerDecl {
            name: name.to_owned(),
            variant,
            domain: domain.to_owned(),
            action: action.to_owned(),
            input,
        })
    }

    fn normalize_service(raw: &str) -> String {
        if raw.starts_with('/') {
            raw.to_string()
        } else {
            format!("/{}", raw.trim_start_matches('/'))
        }
    }

    fn validate_check(check: &CheckDef, ty: FieldTy, name: &str, path: &str) -> Result<()> {
        match ty {
            FieldTy::StrOrNumber | FieldTy::StrOrInteger => {
                bail!(
                "body field {name} in {path} has multiple wire types; value checks are not supported"
            );
            }
            FieldTy::I64 => {
                if check.has_string_bounds() {
                    bail!("body field {name} in {path} is numeric but declares string checks");
                }
            }
            FieldTy::Str | FieldTy::NullableStr => {
                if check.has_integer_bounds() {
                    bail!("body field {name} in {path} is a string but declares min/max");
                }
            }
            FieldTy::I64List | FieldTy::StringList | FieldTy::I64Items | FieldTy::StringItems => {
                bail!("body field {name} in {path} is a list; list checks are not supported yet");
            }
            FieldTy::Json | FieldTy::Bool => {
                bail!("body field {name} in {path} has no supported value checks");
            }
        }
        if let (Some(min), Some(max)) = (check.min, check.max) {
            if min > max {
                bail!("body field {name} in {path} declares min {min} > max {max}");
            }
        }
        if let Some(limit) = check.len_max {
            if limit == 0 {
                bail!("body field {name} in {path} declares len_max = 0");
            }
        }
        Ok(())
    }

    pub(super) fn build_rows(endpoints: &[EndpointDef]) -> Result<Vec<Row>> {
        let mut rows = Vec::with_capacity(endpoints.len());
        let mut seen: BTreeSet<(&str, Method)> = BTreeSet::new();
        for e in endpoints {
            if e.path.is_empty() || !e.path.starts_with('/') {
                bail!("endpoint path must start with '/': {}", e.path);
            }
            let method = Method::parse(&e.method)?;
            if e.query.is_some() && (method != Method::Get || e.handler.is_none()) {
                bail!("query requires a GET binding at {}", e.path);
            }
            if method == Method::Get && e.body.is_some() {
                bail!("GET cannot declare a body at {}", e.path);
            }
            if !seen.insert((e.path.as_str(), method)) {
                bail!("duplicate endpoint: {} {}", method.as_str(), e.path);
            }
            let envelope = Envelope::parse(&e.envelope)?;
            let body = match &e.body {
                None => None,
                Some(def) => {
                    if e.request.is_none() {
                        bail!("endpoint {} declares a body but no request type", e.path);
                    }
                    let mode = GenBodyMode::parse(&def.mode)?;
                    let mut fields = Vec::with_capacity(def.fields.len());
                    let mut seen_names: BTreeSet<&str> = BTreeSet::new();
                    let mut seen_wire: BTreeSet<&str> = BTreeSet::new();
                    for f in &def.fields {
                        if !is_rust_ident(&f.name) {
                            bail!(
                                "body field name must be a snake_case Rust identifier: {}",
                                f.name
                            );
                        }
                        if !seen_names.insert(&f.name) {
                            bail!("duplicate body field in {}: {}", e.path, f.name);
                        }
                        if f.wire.is_empty() {
                            bail!(
                                "body field {} in {} needs at least one wire name",
                                f.name,
                                e.path
                            );
                        }
                        for wire in &f.wire {
                            if wire.is_empty() {
                                bail!("body field {} in {} has an empty wire name", f.name, e.path);
                            }
                            if !seen_wire.insert(wire) {
                                bail!("duplicate wire name {wire} in {}", e.path);
                            }
                        }
                        let field_ty = FieldTy::parse(&f.ty)?;
                        if f.required && matches!(field_ty, FieldTy::StrOrNumber) {
                            bail!(
                                "required string-or-number field is not supported: {}",
                                f.name
                            );
                        }
                        if f.read == FieldRead::Project {
                            if f.required || f.check.is_some() || field_ty.projection().is_none() {
                                bail!("invalid field projection for {} in {}: expected an optional projectable type without checks", f.name, e.path);
                            }
                        } else if matches!(field_ty, FieldTy::I64Items | FieldTy::StringItems) {
                            bail!("{} in {} requires read: project", f.name, e.path);
                        }
                        if let Some(check) = &f.check {
                            validate_check(check, field_ty, &f.name, &e.path)?;
                        }
                        let client = match f.source.as_deref() {
                            None | Some("client") => true,
                            Some("compat") => false,
                            Some(other) => bail!(
                                "body field {} in {} has unsupported source: {other}",
                                f.name,
                                e.path
                            ),
                        };
                        fields.push(FieldRow {
                            name: f.name.clone(),
                            wire: f.wire.clone(),
                            ty: field_ty,
                            required: f.required,
                            read: f.read,
                            client,
                            check: f.check.clone(),
                        });
                    }
                    Some(BodyRow { mode, fields })
                }
            };
            let response_layout = match &e.response_layout {
                None => None,
                Some(def) => {
                    if e.state != "implemented" {
                        bail!(
                            "planned endpoint {} must not declare a response layout",
                            e.path
                        );
                    }
                    if def.fields.is_empty() {
                        bail!("response layout in {} has no fields", e.path);
                    }
                    let mut fields = Vec::with_capacity(def.fields.len());
                    let mut seen_names: BTreeSet<&str> = BTreeSet::new();
                    let mut seen_wire: BTreeSet<&str> = BTreeSet::new();
                    let mut deltas = 0usize;
                    for f in &def.fields {
                        if f.name.is_empty()
                            || !f
                                .name
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '_')
                            || f.name.starts_with(|c: char| c.is_ascii_digit())
                        {
                            bail!(
                                "response field name must be alphanumeric/underscore: {}",
                                f.name
                            );
                        }
                        if !seen_names.insert(&f.name) {
                            bail!("duplicate response field in {}: {}", e.path, f.name);
                        }
                        let kind = RespKind::parse(&f.kind)?;
                        let wire = f.wire.as_deref().unwrap_or(&f.name);
                        if wire.is_empty() {
                            bail!(
                                "response field {} in {} has an empty wire name",
                                f.name,
                                e.path
                            );
                        }
                        let client = match f.source.as_deref() {
                            None | Some("client") => true,
                            Some("compat") => false,
                            Some(other) => bail!(
                                "response field {} in {} has unsupported source: {other}",
                                f.name,
                                e.path
                            ),
                        };
                        if kind == RespKind::Delta {
                            if wire != "playerDataDelta" {
                                bail!(
                                "delta response field in {} must use wire name playerDataDelta (found {wire})",
                                e.path
                            );
                            }
                            deltas += 1;
                        } else if !is_rust_ident(&f.name) {
                            bail!(
                            "response field {} in {} is used as a function parameter and must be snake_case",
                            f.name,
                            e.path
                        );
                        }
                        if !seen_wire.insert(wire) {
                            bail!("duplicate response wire name {wire} in {}", e.path);
                        }
                        fields.push(ResponseFieldRow {
                            name: f.name.clone(),
                            wire: wire.to_owned(),
                            kind,
                            client,
                        });
                    }
                    // delta envelope 必须恰好一个 playerDataDelta；plain/init 只允许至多一个
                    // （官方无 delta 基类的响应可以不带 playerDataDelta，见 /social/getFriendAndRequestSendList）。
                    if envelope == Envelope::Delta && deltas != 1 {
                        bail!(
                        "delta endpoint {} response layout must declare exactly one delta field (found {deltas})",
                        e.path
                    );
                    }
                    if envelope != Envelope::Delta && deltas > 1 {
                        bail!(
                        "non-delta endpoint {} response layout declares {deltas} delta fields (at most one allowed)",
                        e.path
                    );
                    }
                    Some(fields)
                }
            };
            let handler = e
                .handler
                .as_deref()
                .map(|name| parse_handler(name, e, method))
                .transpose()?;
            if handler.is_none() && e.input.is_some() {
                bail!("input requires a handler at {}", e.path);
            }
            let client_surface = match e.surface.as_deref() {
                None | Some("client") => true,
                Some("generic") => false,
                Some(other) => bail!("endpoint {} has unsupported surface class: {other}", e.path),
            };
            let client_types = match e.type_source.as_deref() {
                None | Some("client") => true,
                Some("internal") => false,
                Some(other) => bail!("endpoint {} has unsupported type source: {other}", e.path),
            };
            if !matches!(e.status, 200 | 202) {
                bail!(
                    "endpoint {} declares unsupported success status {} (only 200/202 supported)",
                    e.path,
                    e.status
                );
            }
            if e.state != "implemented" && e.status != 200 {
                bail!(
                    "planned endpoint {} must not declare a non-200 success status ({})",
                    e.path,
                    e.status
                );
            }
            rows.push(Row {
                service: normalize_service(&e.service),
                path: e.path.clone(),
                method,
                request: e.request.clone(),
                response: e.response.clone(),
                envelope,
                priority: e.priority,
                status: e.status,
                implemented: e.state == "implemented",
                source: e.source.clone(),
                body,
                response_layout,
                encoder: e.response_layout.as_ref().and_then(|r| r.encoder.clone()),
                handler,
                auth: e.auth,
                client_surface,
                client_types,
            });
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
            let parsed: serde_json::Value = dtnext_json::from_str(&filled)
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
            let parsed: serde_json::Value = dtnext_json::from_str(&def.body)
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
                    ) && !(response.class == "RoguelikeTopicSetSeedResponse"
                        && field.wire == "result" && info.ty == "ResultCode") {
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
