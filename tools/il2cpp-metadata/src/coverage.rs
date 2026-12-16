use anyhow::Result;
use il2cpp_metadata::{Metadata, RuntimeView};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default, Serialize)]
struct Metric {
    total: usize,
    resolved: usize,
    reasons: BTreeMap<&'static str, usize>,
}

impl Metric {
    fn record<T>(&mut self, value: std::result::Result<T, &'static str>) {
        self.total += 1;
        match value {
            Ok(_) => self.resolved += 1,
            Err(reason) => *self.reasons.entry(reason).or_default() += 1,
        }
    }
}

pub fn report(md: &Metadata, view: &RuntimeView<'_>, json: bool) -> Result<()> {
    let mut matched = Metric::default();
    let mut images = Vec::new();
    for (index, image) in md.images().iter().enumerate() {
        let module = view.modules().iter().find(|m| m.image_index == Some(index));
        let status = module.ok_or(if view.code_registration().is_some() {
            "unmatched"
        } else {
            "registration_missing"
        });
        matched.record(status);
        images.push(serde_json::json!({
            "index":index, "name":md.strings().get_lossy(image.name_index),
            "slot":module.map(|m| m.slot), "status":status.err().or_else(|| module.and_then(|m| m.method_table_issue)).unwrap_or("matched")
        }));
    }
    // 类型会被大量字段和参数复用。只保留每个下标的解析结论，避免重复复制长类型名。
    let mut runtime_names = Metric::default();
    let names: Vec<_> = (0..view.registration().types_count)
        .map(|i| {
            let result = view.resolved_name(md, i as i32).map(|_| ());
            runtime_names.record(result);
            result
        })
        .collect();
    let name = |index: i32| {
        names
            .get(index as usize)
            .copied()
            .unwrap_or(Err("invalid_type_index"))
    };
    let mut type_names = Metric::default();
    let mut sizes = Metric::default();
    let mut offsets = Metric::default();
    let mut field_types = Metric::default();
    let mut returns = Metric::default();
    let mut bodies = Metric::default();
    let mut parameters = Metric::default();
    for (i, ty) in md.types().iter().enumerate() {
        type_names.record(name(ty.byval_type_index));
        sizes.record(view.type_sizes(i).ok_or("size_missing"));
        for (j, field) in md.fields_of(ty).iter().enumerate() {
            field_types.record(name(field.type_index));
            offsets.record(view.field_offset(i, j).ok_or("offset_missing"));
        }
    }
    for (i, method) in md.methods().iter().enumerate() {
        returns.record(name(method.return_type));
        bodies.record(view.method_binding(md, i));
    }
    for parameter in md.parameters() {
        parameters.record(name(parameter.type_index));
    }
    let metrics = BTreeMap::from([
        ("images", matched),
        ("runtimeTypeNames", runtime_names),
        ("typeNames", type_names),
        ("typeSizes", sizes),
        ("fieldTypes", field_types),
        ("fieldOffsets", offsets),
        ("methodReturns", returns),
        ("methodBodies", bodies),
        ("parameterTypes", parameters),
    ]);
    let validation = md.validate();
    if json {
        let report = serde_json::json!({
            "version":md.version(), "validationIssues":validation, "metrics":metrics,
            "images":images, "moduleIssues":view.module_issues(),
            "moduleSlots":view.code_registration().map(|reg| reg.code_gen_modules_count)
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("metadata v{}  结构问题 {}", md.version(), validation.len());
        for issue in validation {
            println!("  {issue}");
        }
        for (name, metric) in metrics {
            if metric.total == 0 {
                println!("{name:20} 无记录");
                continue;
            }
            println!(
                "{name:20} {:>8} / {:<8} {:.3}%",
                metric.resolved,
                metric.total,
                100.0 * metric.resolved as f64 / metric.total as f64
            );
            for (reason, count) in metric.reasons {
                println!("  {reason}  {count}");
            }
        }
        for issue in view.module_issues() {
            println!("slot {}  {}", issue.slot, issue.reason);
        }
        for image in images {
            println!(
                "image {}  {}  {}  slot={}",
                image["index"], image["name"], image["status"], image["slot"]
            );
        }
    }
    Ok(())
}
