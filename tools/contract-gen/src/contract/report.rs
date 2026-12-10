use std::collections::{BTreeMap, BTreeSet};

use std::io::Write;

use serde_json::json;

use super::*;

impl Contracts {
    pub(crate) fn write_route_index(&self, mut out: impl Write) -> Result<()> {
        let endpoints: Vec<_> = self.rows.iter().map(|row| json!({
            "method": row.method.as_str(),
            "path": row.path,
            "service": row.service,
            "handler": row.handler.as_ref().map(|handler| &handler.name),
            "implemented": row.implemented,
            "envelope": row.envelope.as_str(),
            "request": row.request,
            "response": row.response,
            "clientSurface": row.client_surface,
        })).collect();
        serde_json::to_writer(&mut out, &json!({
            "schemaVersion": 1,
            "contractVersion": self.manifest_version,
            "endpoints": endpoints,
        }))?;
        writeln!(out)?;
        Ok(())
    }

    pub(crate) fn print_report(&self) {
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
