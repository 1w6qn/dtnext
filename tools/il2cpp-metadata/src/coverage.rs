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
    let mut metrics = BTreeMap::<&str, Metric>::new();
    let mut images = Vec::new();
    for (index, image) in md.images().iter().enumerate() {
        let module = view.modules().iter().find(|m| m.image_index == Some(index));
        let status = module.ok_or(if view.code_registration().is_some() { "unmatched" } else { "registration_missing" });
        metrics.entry("images").or_default().record(status);
        images.push(serde_json::json!({
            "index":index, "name":md.strings().get_lossy(image.name_index),
            "slot":module.map(|m| m.slot), "status":status.err().or_else(|| module.and_then(|m| m.method_table_issue)).unwrap_or("matched")
        }));
    }
    for i in 0..view.registration().types_count {
        metrics.entry("runtimeTypeNames").or_default().record(view.resolved_name(md, i as i32));
    }
    for (i, ty) in md.types().iter().enumerate() {
        metrics.entry("typeNames").or_default().record(view.resolved_name(md, ty.byval_type_index));
        metrics.entry("typeSizes").or_default().record(view.type_sizes(i).ok_or("size_missing"));
        for (j, field) in md.fields_of(ty).iter().enumerate() {
            metrics.entry("fieldTypes").or_default().record(view.resolved_name(md, field.type_index));
            metrics.entry("fieldOffsets").or_default().record(view.field_offset(i,j).ok_or("offset_missing"));
        }
    }
    for (i, method) in md.methods().iter().enumerate() {
        metrics.entry("methodReturns").or_default().record(view.resolved_name(md, method.return_type));
        metrics.entry("methodBodies").or_default().record(view.method_binding(md, i));
    }
    for parameter in md.parameters() {
        metrics.entry("parameterTypes").or_default().record(view.resolved_name(md, parameter.type_index));
    }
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
        for issue in validation { println!("  {issue}"); }
        for (name, metric) in metrics {
            println!("{name:20} {:>8} / {:<8} {:.3}%", metric.resolved, metric.total, 100.0 * metric.resolved as f64 / metric.total as f64);
            for (reason, count) in metric.reasons { println!("  {reason}  {count}"); }
        }
        for issue in view.module_issues() { println!("slot {}  {}", issue.slot, issue.reason); }
        for image in images {
            println!("image {}  {}  {}  slot={}", image["index"], image["name"], image["status"], image["slot"]);
        }
    }
    Ok(())
}
