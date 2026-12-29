use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;

use super::{ValueRef, JSON_MAX_DEPTH, JSON_MAX_VALUES};
use crate::schema::{ClassDef, FieldType, Kind, Schema, SchemaField};

pub(crate) fn validate_json_record(value: &Value, class: &ClassDef, schema: &Schema) -> Result<()> {
    JsonValidator {
        schema,
        remaining: JSON_MAX_VALUES,
    }
    .record(value, class, "$", 0)
}

struct JsonValidator<'a> {
    schema: &'a Schema,
    remaining: usize,
}

impl JsonValidator<'_> {
    fn record(&mut self, value: &Value, class: &ClassDef, path: &str, depth: usize) -> Result<()> {
        ensure!(
            depth < JSON_MAX_DEPTH,
            "{path}: record nesting exceeds {JSON_MAX_DEPTH}"
        );
        self.count(1, path)?;
        let object = value
            .as_object()
            .with_context(|| format!("{path}: expected object for {}", class.name))?;
        if class.name.starts_with("dict__") {
            ensure!(
                object.get("Key").is_some_and(|key| !key.is_null()),
                "{path}.Key: dictionary key is required"
            );
            ensure!(
                object.contains_key("Value"),
                "{path}.Value: dictionary value is required"
            );
        }
        for (name, value) in object {
            let field = class
                .field(name)
                .with_context(|| format!("{path}.{name}: unknown field for {}", class.name))?;
            self.field(value, field, &format!("{path}.{name}"), depth + 1)?;
        }
        Ok(())
    }

    fn field(
        &mut self,
        value: &Value,
        field: &SchemaField,
        path: &str,
        depth: usize,
    ) -> Result<()> {
        if value.is_null() {
            ensure!(
                matches!(field.kind, FieldType::Scalar(Kind::Str | Kind::Table))
                    || field.kind.is_list(),
                "{path}: expected {}, got null",
                field.ty
            );
            return Ok(());
        }
        let ty = field.element_type();
        let class = field.class.as_deref();
        match field.kind {
            FieldType::Scalar(kind) => self.value(value, kind, ty, class, path, depth),
            FieldType::List(kind) => self.list(value, kind, ty, class, path, depth),
            FieldType::NestedList(kind) => {
                for (i, row) in self.array(value, path)?.iter().enumerate() {
                    self.list(row, kind, ty, class, &format!("{path}[{i}]"), depth)?;
                }
                Ok(())
            }
        }
    }

    fn list(
        &mut self,
        value: &Value,
        kind: Kind,
        ty: &str,
        class: Option<&str>,
        path: &str,
        depth: usize,
    ) -> Result<()> {
        for (i, elem) in self.array(value, path)?.iter().enumerate() {
            self.value(elem, kind, ty, class, &format!("{path}[{i}]"), depth)?;
        }
        Ok(())
    }

    fn value(
        &mut self,
        value: &Value,
        kind: Kind,
        ty: &str,
        class: Option<&str>,
        path: &str,
        depth: usize,
    ) -> Result<()> {
        let value_ref = ValueRef::Json(value);
        let valid = match kind {
            Kind::Str => value_ref.str().is_some(),
            Kind::Bool => value_ref.bool().is_some(),
            Kind::F32 => value_ref.f32().is_some(),
            Kind::F64 => value_ref.f64().is_some(),
            Kind::Int(integer) => value_ref.i64(integer).is_some(),
            Kind::Table => {
                let class = class
                    .and_then(|name| self.schema.class(name))
                    .with_context(|| format!("{path}: missing schema for {ty}"))?;
                return self.record(value, class, path, depth);
            }
            _ => bail!("{path}: unsupported schema type {ty}"),
        };
        ensure!(valid, "{path}: expected {ty}");
        Ok(())
    }

    fn array<'a>(&mut self, value: &'a Value, path: &str) -> Result<&'a [Value]> {
        let values = value
            .as_array()
            .with_context(|| format!("{path}: expected array"))?;
        self.count(values.len(), path)?;
        Ok(values)
    }

    fn count(&mut self, count: usize, path: &str) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(count)
            .with_context(|| format!("{path}: record exceeds {JSON_MAX_VALUES} values"))?;
        Ok(())
    }
}
