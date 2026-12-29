use super::*;

pub(super) fn validate_arguments(value: &Value, schema: &Value) -> Result<()> {
    let mut nodes = 0usize;
    bound_json(value, 0, &mut nodes)?;
    validate(value, schema, "arguments")
}

fn bound_json(value: &Value, depth: usize, nodes: &mut usize) -> Result<()> {
    *nodes += 1;
    if depth > 40 || *nodes > 65536 {
        bail!("Arguments exceed JSON depth/node limits");
    }
    match value {
        Value::Array(values) => {
            for value in values {
                bound_json(value, depth + 1, nodes)?;
            }
        }
        Value::Object(values) => {
            for value in values.values() {
                bound_json(value, depth + 1, nodes)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate(value: &Value, schema: &Value, path: &str) -> Result<()> {
    if let Some(choices) = schema["anyOf"].as_array() {
        if choices
            .iter()
            .any(|choice| validate(value, choice, path).is_ok())
        {
            return Ok(());
        }
        bail!("{path} has an unsupported value or type");
    }
    if let Some(kind) = schema["type"].as_str() {
        let valid = match kind {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "number" => value.is_number(),
            _ => false,
        };
        if !valid {
            bail!("{path} must be {kind}");
        }
    }
    if let Some(values) = schema["enum"].as_array() {
        if !values.contains(value) {
            bail!("{path} is not an allowed value");
        }
    }
    if let Some(string) = value.as_str() {
        let length = string.chars().count() as u64;
        if schema["minLength"].as_u64().is_some_and(|min| length < min)
            || schema["maxLength"].as_u64().is_some_and(|max| length > max)
            || schema["x-maxBytes"]
                .as_u64()
                .is_some_and(|max| string.len() as u64 > max)
        {
            bail!("{path} exceeds its string length limits");
        }
        if schema["x-pointer"] == true
            && string
                .strip_prefix("0x")
                .or_else(|| string.strip_prefix("0X"))
                .is_none_or(|hex| u64::from_str_radix(hex, 16).is_err())
        {
            bail!("{path} must be a hexadecimal pointer with a 0x prefix");
        }
        if schema["x-tagId"] == true
            && (!string.bytes().all(|byte| byte.is_ascii_digit())
                || !string
                    .parse::<u32>()
                    .is_ok_and(|value| (1..=2147483647).contains(&value)))
        {
            bail!("{path} must be a positive recruitment tag ID");
        }
    }
    if let Some(number) = value.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|min| number < min)
            || schema["maximum"].as_f64().is_some_and(|max| number > max)
        {
            bail!("{path} is outside its numeric range");
        }
    }
    if let Some(values) = value.as_array() {
        if schema["minItems"]
            .as_u64()
            .is_some_and(|min| (values.len() as u64) < min)
            || schema["maxItems"]
                .as_u64()
                .is_some_and(|max| values.len() as u64 > max)
        {
            bail!("{path} has an invalid number of items");
        }
        if let Some(item) = schema.get("items") {
            for (index, value) in values.iter().enumerate() {
                validate(value, item, &format!("{path}[{index}]"))?;
            }
        }
    }
    if let Some(values) = value.as_object() {
        if let Some(dependencies) = schema["dependentRequired"].as_object() {
            for (key, required) in dependencies {
                if values.contains_key(key) {
                    for dependency in required
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if !values.contains_key(dependency) {
                            bail!("{path}.{key} requires {dependency}");
                        }
                    }
                }
            }
        }
        if let Some(required) = schema["required"].as_array() {
            for key in required.iter().filter_map(Value::as_str) {
                if !values.contains_key(key) {
                    bail!("{path} is missing {key}");
                }
            }
        }
        for (key, value) in values {
            if let Some(child) = schema["properties"].get(key) {
                validate(value, child, &format!("{path}.{key}"))?;
            } else if schema["additionalProperties"] == false {
                bail!("Unknown parameter: {path}.{key}");
            }
        }
    }
    Ok(())
}
