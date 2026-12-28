use std::collections::BTreeSet;

use anyhow::{bail, Context, Result};

use super::{
    handler_variant, is_rust_ident, BodyRow, CheckDef, CommandField, CommandRead, EndpointDef, Envelope, FieldDef,
    FieldRead, FieldRow, FieldTy, GenBodyMode, HandlerDecl, HandlerInput, Method, PostInput,
    RespKind, ResponseFieldRow, Row,
};

pub(super) fn route_method(endpoint: &EndpointDef) -> Result<Method> {
    if !endpoint.path.starts_with('/') {
        bail!("endpoint path must start with '/': {}", endpoint.path);
    }
    let method = Method::parse(&endpoint.method)?;
    if endpoint.query.is_some() && (method != Method::Get || endpoint.handler.is_none()) {
        bail!("query requires a GET binding at {}", endpoint.path);
    }
    if method == Method::Get && endpoint.body.is_some() {
        bail!("GET cannot declare a body at {}", endpoint.path);
    }
    Ok(method)
}

pub(super) fn build(endpoint: &EndpointDef, method: Method) -> Result<Row> {
    let path = &endpoint.path;
    let envelope = Envelope::parse(&endpoint.envelope)?;
    let body = request_body(endpoint)?;
    let response_fields = response_fields(endpoint, envelope)?;
    let handler = handler(endpoint, method)?;
    if endpoint.update != Default::default()
        && (envelope != Envelope::Delta
            || !endpoint.auth
            || endpoint.status != 200
            || response_fields.is_none()
            || !matches!(handler.as_ref().map(|h| &h.input), Some(HandlerInput::Post(PostInput::Request(_)))))
    {
        bail!("update requires an authenticated, typed POST delta binding at {path}");
    }
    let client_surface = match endpoint.surface.as_deref() {
        None | Some("client") => true,
        Some("generic") => false,
        Some(other) => bail!("endpoint {path} has unsupported surface class: {other}"),
    };
    let client_types = match endpoint.type_source.as_deref() {
        None | Some("client") => true,
        Some("internal") => false,
        Some(other) => bail!("endpoint {path} has unsupported type source: {other}"),
    };
    let status = endpoint.status;
    let implemented = endpoint.state == "implemented";
    if !matches!(status, 200 | 202) {
        bail!(
            "endpoint {path} declares unsupported success status {status} (only 200/202 supported)"
        );
    }
    if !implemented && status != 200 {
        bail!("planned endpoint {path} must not declare a non-200 success status ({status})");
    }
    let service = endpoint.service.as_deref().unwrap_or(path);
    Ok(Row {
        file: endpoint.file.clone(),
        service: if service.starts_with('/') {
            service.to_owned()
        } else {
            format!("/{service}")
        },
        path: path.clone(),
        method,
        request: endpoint.request.clone(),
        response: endpoint.response.clone(),
        envelope,
        status,
        implemented,
        body,
        response_fields,
        handler,
        auth: endpoint.auth,
        client_surface,
        client_types,
    })
}

fn handler(endpoint: &EndpointDef, method: Method) -> Result<Option<HandlerDecl>> {
    let Some(name) = endpoint.handler.as_deref() else {
        if endpoint.input.is_some() {
            bail!("input requires a handler at {}", endpoint.path);
        }
        return Ok(None);
    };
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
        Method::Post => (
            HandlerInput::Post(post_input(endpoint)?),
            handler_variant(action),
        ),
    };
    if !variant.starts_with(|c: char| c.is_ascii_alphabetic()) || variant == "Self" {
        bail!("invalid generated handler variant {variant:?} for {name}");
    }
    // 同一解码类型可投递给不同命令，投影属于处理器，不参与请求结构去重。
    let arguments = endpoint.body.as_ref()
        .filter(|body| body.fields.iter().any(|f| f.command != CommandField::default()))
        .map(|body| body.fields.iter()
            .filter_map(|f| f.command.argument(&f.name))
            .collect::<Vec<_>>().join(", "));
    Ok(Some(HandlerDecl {
        arguments,
        name: name.to_owned(),
        variant,
        domain: domain.to_owned(),
        action: action.to_owned(),
        input,
        update: endpoint.update.clone(),
    }))
}

fn post_input(endpoint: &EndpointDef) -> Result<PostInput> {
    let request = || {
        endpoint
            .request
            .clone()
            .with_context(|| format!("binding without a request at {}", endpoint.path))
    };
    Ok(match endpoint.input.as_deref() {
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
    })
}

fn client_field(source: Option<&str>, section: &str, name: &str, path: &str) -> Result<bool> {
    match source {
        None | Some("client") => Ok(true),
        Some("compat") => Ok(false),
        Some(other) => bail!("{section} field {name} in {path} has unsupported source: {other}"),
    }
}

fn request_body(endpoint: &EndpointDef) -> Result<Option<BodyRow>> {
    let Some(body) = &endpoint.body else {
        return Ok(None);
    };
    let path = &endpoint.path;
    if endpoint.request.is_none() {
        bail!("endpoint {path} declares a body but no request type");
    }
    let mode = GenBodyMode::parse(&body.mode)?;
    let mut fields = Vec::with_capacity(body.fields.len());
    let mut names = BTreeSet::new();
    let mut command_names = BTreeSet::new();
    let mut wires = BTreeSet::new();
    for field in &body.fields {
        let name = field.name.as_str();
        if !is_rust_ident(name) {
            bail!("body field name must be a snake_case Rust identifier: {name}");
        }
        if !names.insert(name) {
            bail!("duplicate body field in {path}: {name}");
        }
        let command = &field.command;
        if let Some(other) = &command.or {
            let fallback = body.fields.iter().find(|f| &f.name == other);
            if !matches!(command.via, CommandRead::Direct | CommandRead::OrDefault)
                || field.required || field.ty == "json"
                || !fallback.is_some_and(|f| !f.required && f.ty == field.ty && f.command.via == CommandRead::Skip)
            {
                bail!("expected a skipped optional field of the same type for {name} or {other} in {path}");
            }
        }
        if command.via == CommandRead::Skip {
            if command.name.is_some() {
                bail!("skipped command field {name} in {path} cannot be renamed");
            }
        } else {
            let target = command.name.as_deref().unwrap_or(name);
            if !is_rust_ident(target) || !command_names.insert(target) {
                bail!("invalid or duplicate command field in {path}: {target}");
            }
        }
        if field.wire.is_empty() {
            bail!("body field {name} in {path} needs at least one wire name");
        }
        for wire in &field.wire {
            if wire.is_empty() {
                bail!("body field {name} in {path} has an empty wire name");
            }
            if !wires.insert(wire) {
                bail!("duplicate wire name {wire} in {path}");
            }
        }
        fields.push(request_field(field, path)?);
    }
    Ok(Some(BodyRow { mode, fields }))
}

fn request_field(field: &FieldDef, path: &str) -> Result<FieldRow> {
    let name = &field.name;
    let ty = FieldTy::parse(&field.ty)?;
    match field.command.via {
        CommandRead::NonZero if ty != FieldTy::I64 => {
            bail!("non-zero for {name} in {path} requires an integer field");
        }
        CommandRead::Decode | CommandRead::DecodeOrDefault | CommandRead::NonNull
            if ty != FieldTy::Json =>
        {
            bail!("JSON command projection for {name} in {path} requires a JSON field");
        }
        CommandRead::Parse if !matches!(ty, FieldTy::StrOrNumber | FieldTy::StrOrInteger | FieldTy::Str | FieldTy::NullableStr) => {
            bail!("parse for {name} in {path} requires a string field");
        }
        CommandRead::OrDefault | CommandRead::Required
            if ty == FieldTy::Json || (field.required && ty != FieldTy::NullableStr) =>
        {
            bail!("command projection for {name} in {path} requires an optional field");
        }
        _ => {}
    }
    if field.required && ty == FieldTy::StrOrNumber {
        bail!("required string-or-number field is not supported: {name}");
    }
    if field.read == FieldRead::Project {
        if field.required || field.check.is_some() || ty.projection().is_none() {
            bail!("invalid field projection for {name} in {path}: expected an optional projectable type without checks");
        }
    } else if matches!(ty, FieldTy::I64Items | FieldTy::StringItems) {
        bail!("{name} in {path} requires read: project");
    }
    if let Some(check) = &field.check {
        validate_check(check, ty, name, path)?;
    }
    Ok(FieldRow {
        name: name.clone(),
        wire: field.wire.clone(),
        ty,
        required: field.required,
        read: field.read,
        client: client_field(field.source.as_deref(), "body", name, path)?,
        check: field.check.clone(),
    })
}

fn validate_check(check: &CheckDef, ty: FieldTy, name: &str, path: &str) -> Result<()> {
    if check.shape.is_some() {
        if ty != FieldTy::Json || check.has_string_bounds() || check.has_integer_bounds() {
            bail!("shape for {name} in {path} requires a JSON field without other checks");
        }
        return Ok(());
    }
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
    if check.len_max == Some(0) {
        bail!("body field {name} in {path} declares len_max = 0");
    }
    Ok(())
}

fn response_fields(
    endpoint: &EndpointDef,
    envelope: Envelope,
) -> Result<Option<Vec<ResponseFieldRow>>> {
    let Some(layout) = &endpoint.response_fields else {
        return Ok(None);
    };
    let path = &endpoint.path;
    if endpoint.state != "implemented" {
        bail!("planned endpoint {path} must not declare a response layout");
    }
    if layout.is_empty() {
        bail!("response layout in {path} has no fields");
    }
    let mut fields = Vec::with_capacity(layout.len());
    let mut names = BTreeSet::new();
    let mut wires = BTreeSet::new();
    let mut deltas = 0usize;
    for field in layout {
        let name = field.name.as_str();
        if name.is_empty()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || name.starts_with(|c: char| c.is_ascii_digit())
        {
            bail!("response field name must be alphanumeric/underscore: {name}");
        }
        if !names.insert(name) {
            bail!("duplicate response field in {path}: {name}");
        }
        let kind = RespKind::parse(&field.kind)?;
        let wire = field.wire.as_deref().unwrap_or(name);
        if wire.is_empty() {
            bail!("response field {name} in {path} has an empty wire name");
        }
        let client = client_field(field.source.as_deref(), "response", name, path)?;
        if kind == RespKind::Delta {
            if wire != "playerDataDelta" {
                bail!("delta response field in {path} must use wire name playerDataDelta (found {wire})");
            }
            deltas += 1;
        } else if !is_rust_ident(name) {
            bail!("response field {name} in {path} is used as a function parameter and must be snake_case");
        }
        if !wires.insert(wire) {
            bail!("duplicate response wire name {wire} in {path}");
        }
        if let Some(value) = &field.fixed {
            let valid = match kind {
                RespKind::I64 => value.is_i64(),
                RespKind::Bool => value.is_boolean(),
                RespKind::Json | RespKind::OptionalJson => true,
                RespKind::Delta => false,
            };
            if !valid {
                bail!("invalid fixed {kind:?} value for {name} in {path}: {value}");
            }
        }
        fields.push(ResponseFieldRow {
            name: name.to_owned(),
            fixed: field.fixed.as_ref().map(ToString::to_string),
            wire: wire.to_owned(),
            kind,
            client,
        });
    }
    // /social/getFriendAndRequestSendList 等响应没有 delta 基类，可以省略 playerDataDelta。
    if envelope == Envelope::Delta && deltas != 1 {
        bail!("delta endpoint {path} response layout must declare exactly one delta field (found {deltas})");
    }
    if envelope != Envelope::Delta && deltas > 1 {
        bail!("non-delta endpoint {path} response layout declares {deltas} delta fields (at most one allowed)");
    }
    Ok(Some(fields))
}
