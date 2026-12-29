use super::*;

pub(super) fn load_overrides(path: &Path) -> Result<OverrideFile> {
    if !path.exists() {
        return Ok(OverrideFile {
            version: 0,
            overrides: Vec::new(),
        });
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("read type overrides {}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(OverrideFile {
            version: 0,
            overrides: Vec::new(),
        });
    }
    let parsed: OverrideFile = serde_json::from_str(&text).context("parse type overrides json")?;
    Ok(parsed)
}

fn override_type_ref(
    class: &str,
    scan: &Scan,
    path: &str,
    explicit_fields: Option<&[FieldOverride]>,
    explicit_base: Option<&str>,
) -> Result<TypeRef> {
    let info = scan.classes.get(class);
    if info.is_none() && !(explicit_fields.is_some() && explicit_base.is_some()) {
        bail!(
            "type override for {} references unknown client class {}",
            path,
            class
        );
    }
    let fields = match explicit_fields {
        Some(list) => list
            .iter()
            .map(|field| FieldInfo {
                name: field.name.clone(),
                ty: field.ty.clone(),
            })
            .collect(),
        None => resolved_fields(class, &scan.classes),
    };
    Ok(TypeRef {
        class: class.to_string(),
        confidence: "manual-override",
        base: match info {
            Some(info) => info.base.clone(),
            None => explicit_base.map(str::to_owned),
        },
        fields,
    })
}

pub(super) fn apply_overrides(
    mappings: &mut [Mapping],
    overrides: &OverrideFile,
    scan: &Scan,
) -> Result<usize> {
    let mut applied = 0usize;
    for def in &overrides.overrides {
        if def.evidence.trim().is_empty() {
            bail!("type override for {} needs evidence", def.path);
        }
        if def.unmatched {
            if def.request.is_some() || def.response.is_some() || def.envelope.is_some() {
                bail!("unmatched path {} cannot declare client types or an envelope", def.path);
            }
        } else if def.request.is_none() && def.response.is_none() {
            bail!(
                "type override for {} declares neither request nor response",
                def.path
            );
        }
        if (def.request_fields.is_some() || def.request_base.is_some()) && def.request.is_none() {
            bail!(
                "type override for {} declares request fields/base without request class",
                def.path
            );
        }
        if (def.response_fields.is_some() || def.response_base.is_some()) && def.response.is_none() {
            bail!(
                "type override for {} declares response fields/base without response class",
                def.path
            );
        }
        let path = normalize_path(&def.path);
        let index = mappings.partition_point(|mapping| mapping.path < path);
        if mappings.get(index).is_none_or(|mapping| mapping.path != path) {
            bail!("type override for {} is not a service path", path);
        }
        let request = match def.request.as_deref() {
            None if def.unmatched => None,
            None => mappings[index].request.clone(),
            Some(class) => Some(override_type_ref(
                class,
                scan,
                &path,
                def.request_fields.as_deref(),
                def.request_base.as_deref(),
            )?),
        };
        let response = match def.response.as_deref() {
            None if def.unmatched => None,
            None => mappings[index].response.clone(),
            Some(class) => Some(override_type_ref(
                class,
                scan,
                &path,
                def.response_fields.as_deref(),
                def.response_base.as_deref(),
            )?),
        };
        let envelope = match def.envelope.as_deref() {
            Some("plain") => "plain",
            Some("delta") => "delta",
            Some("init") => "init",
            Some(value) => bail!("type override for {} has unknown envelope {}", path, value),
            None => response
                .as_ref()
                .map(|reference| response_envelope(&reference.class, &scan.classes))
                .unwrap_or("plain"),
        };
        mappings[index] = Mapping {
            path,
            request,
            response,
            envelope,
            evidence: Some(def.evidence.clone()),
        };
        applied += 1;
    }
    Ok(applied)
}
