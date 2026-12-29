use super::*;

#[derive(Deserialize)]
pub(super) struct Manifest {
    pub(super) version: u32,
    #[serde(default)]
    pub(super) web_portal: Vec<(String, String)>,
    pub(super) files: Vec<EndpointSource>,
    #[serde(default)]
    pub(super) fields: FieldSets,
}

#[derive(Default, Deserialize)]
pub(super) struct FieldSets {
    pub(super) request: BTreeMap<String, Value>,
    pub(super) response: BTreeMap<String, Value>,
}

impl FieldSets {
    pub(super) fn endpoint(&self, mut row: Value) -> Result<EndpointDef> {
        for (section, definitions) in [
            ("/body/fields", &self.request),
            ("/response_fields", &self.response),
        ] {
            let Some(fields) = row.pointer_mut(section).and_then(Value::as_array_mut) else {
                continue;
            };
            for field in fields {
                if let Some(name) = field.as_str() {
                    *field = definitions.get(name)
                        .with_context(|| format!("unknown {section} field {name:?}"))?
                        .clone();
                }
            }
        }
        Ok(serde_json::from_value(row)?)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum EndpointSource {
    File(PathBuf),
    Section(EndpointSection),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EndpointSection {
    bundle: PathBuf,
    section: String,
}

pub(super) fn load_endpoints(base: &Path, manifest: &Manifest) -> Result<Vec<EndpointDef>> {
    let mut endpoints = Vec::new();
    let mut bundles = BTreeMap::<&Path, BTreeMap<String, Vec<Value>>>::new();
    for source in &manifest.files {
        let (file, rows) = match source {
            EndpointSource::File(file) => {
                (file, read_json::<Vec<Value>>(&base.join(file))?)
            }
            EndpointSource::Section(EndpointSection { bundle, section }) => {
                let sections = match bundles.entry(bundle.as_path()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(read_json(&base.join(bundle))?)
                    }
                };
                let rows = sections.remove(section).with_context(|| {
                    format!(
                        "unknown or duplicated endpoint section {section} in {}",
                        bundle.display()
                    )
                })?;
                (bundle, rows)
            }
        };
        let file = base.join(file);
        for row in rows {
            let path = row["path"].as_str().unwrap_or_default().to_owned();
            let location = || format!("{}: {path}", file.display());
            let mut endpoint = manifest.fields.endpoint(row).with_context(location)?;
            endpoint.file.clone_from(&file);
            endpoints.push(endpoint);
        }
    }
    for (bundle, sections) in bundles {
        if let Some(section) = sections.keys().next() {
            bail!(
                "unlisted endpoint section {section} in {}",
                bundle.display()
            );
        }
    }
    Ok(endpoints)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponseCodes {
    errors: ErrorsFile,
    results: ResultsFile,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ErrorCodesInput {
    Bundled(ResponseCodes),
    Separate(ErrorsFile),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BusinessResultsInput {
    Bundled(ResponseCodes),
    Separate(ResultsFile),
}

pub(super) fn load_response_codes(
    errors_path: &Path,
    results_path: &Path,
) -> Result<(ErrorsFile, ResultsFile)> {
    if errors_path == results_path {
        let codes: ResponseCodes = read_json(errors_path)?;
        return Ok((codes.errors, codes.results));
    }
    // Old callers can still provide the original standalone files or override either half.
    let errors = match read_json(errors_path)? {
        ErrorCodesInput::Bundled(codes) => codes.errors,
        ErrorCodesInput::Separate(file) => file,
    };
    let results = match read_json(results_path)? {
        BusinessResultsInput::Bundled(codes) => codes.results,
        BusinessResultsInput::Separate(file) => file,
    };
    Ok((errors, results))
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
}
