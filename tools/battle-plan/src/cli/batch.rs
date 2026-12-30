//! Per-stage fairness: parallelism across stages, never across competing
//! mutations of a single best solution. Output order follows stage IDs.
use super::*;
use crate::{End, Outcome};
use dtnext_data::resources::sha256;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

#[derive(Args)]
pub(super) struct Sweep {
    #[arg(long, default_value = "main_")]
    prefix: String,
    #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u32).range(1..=16))]
    jobs: u32,
    #[arg(long)]
    budget_ms: Option<u64>,
    #[arg(long)]
    out_dir: Option<PathBuf>,
    #[arg(long)]
    detail: bool,
    /// 遇到可枚举随机组时，允许在同一预算内追加多少轮跨分支搜索（默认不猜分支）
    #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u32).range(0..=1024))]
    robust_rounds: u32,
    #[command(flatten)]
    limits: Options,
}

#[derive(Serialize, Default)]
struct Row {
    id: String,
    code: String,
    status: &'static str,
    elapsed_us: u64,
    preparation_us: u64,
    overrun_us: u64,
    attempts: u64,
    rejected: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    variants: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch_replays: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    certificate_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<Outcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assessment: Option<crate::frames::Assessment>,
    warnings: Vec<String>,
}
fn checkpoint(c: &Catalog, e: &Entry) -> String {
    let key = sha256(
        format!(
            "{}\0{}\0{}\0{}\0{}\0{:?}\0{}",
            MODEL,
            c.release,
            c.package_hash(),
            c.roster().hash,
            e.id,
            c.battle_seed,
            serde_json::to_string(&c.context).expect("serializable context")
        )
        .as_bytes(),
    );
    let name =
        e.id.chars()
            .take(72)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>();
    format!("plan-{name}-{}.json", &key[..16])
}
pub(super) fn library_plan(c: &Catalog, e: &Entry, dir: &Path) -> Result<Plan> {
    let path = dir.join(checkpoint(c, e));
    ensure!(
        path.try_exists()?,
        "当前资源版本和阵容没有 {} 的方案，请先用 sweep 生成或切换方案库",
        e.id
    );
    load_checkpoint(&path, e)
}
fn load_checkpoint(path: &Path, e: &Entry) -> Result<Plan> {
    let p = load_plan(path)?;
    ensure!(p.identity.stage == e.id, "wrong_checkpoint_stage");
    ensure!(
        p.outcome.end == End::Perfect
            && p.observation == Observation::default()
            && p.assessment.gaps.is_empty(),
        "invalid_checkpoint"
    );
    Ok(p)
}
fn one(c: &Catalog, e: &Entry, config: &Sweep) -> Result<Row> {
    let mut r = Row {
        id: e.id.clone(),
        code: e.code.clone(),
        status: "unsupported",
        ..Row::default()
    };
    let ms = config.budget_ms;
    let rounds = config.robust_rounds;
    let file = config.out_dir.as_ref().map(|dir| {
        let name = checkpoint(c, e);
        (dir.join(&name), name)
    });
    if let Some((path, name)) = &file
        && path.try_exists()?
    {
        let b = budget(Instant::now(), ms)?;
        let p = load_checkpoint(path, e)?;
        // An old, branch-specific result may not be counted in an ordinary
        // sweep. In robust mode recompute the whole proof, not just its hash.
        if p.identity.variant.is_some() && rounds == 0 {
            r.reason = Some("random_spawn_group".into());
            return Ok(r);
        }
        let checked = if p.identity.variant.is_some() {
            crate::variants::verify_all(c, &p, &b).and_then(|cert| {
                ensure!(cert.all_model_perfect, "incomplete_branch_checkpoint");
                r.variants = Some(cert.variants);
                r.branch_replays = Some(cert.checked);
                r.certificate_digest = cert.digest;
                Ok(cert.warnings)
            })
        } else {
            c.verify(&p, &b).map(|s| s.warnings)
        };
        r.elapsed_us = micros(b.elapsed());
        r.overrun_us = b.deadline().map_or(0, |d| micros(d.elapsed()));
        if b.should_stop() {
            r.status = "deadline";
            return Ok(r);
        }
        r.warnings = checked?.into_iter().collect();
        r.assessment = Some(p.assessment.clone());
        r.status = "resumed";
        r.checkpoint = Some(name.clone());
        r.outcome = Some(p.outcome);
        return Ok(r);
    }
    let start = Instant::now();
    let v = solve(c, e, None, config.limits, ms, Default::default(), false)?;
    r.preparation_us = v.preparation_us;
    if rounds > 0 && v.reason.as_deref() == Some("random_spawn_group") {
        // Share the absolute cutoff with the initial attempt. All branches
        // must reproduce the same fixed timeline before a file is published.
        let b = budget(start, ms)?;
        let result = crate::variants::robust(c, &e.id, config.limits, rounds, &b);
        r.elapsed_us = micros(b.elapsed());
        r.overrun_us = b.deadline().map_or(0, |d| micros(d.elapsed()));
        let report = match result {
            Ok(v) => v,
            Err(err) => {
                r.reason = Some(format!("{err:#}"));
                return Ok(r);
            }
        };
        r.status = report.stop;
        r.attempts = report.attempts;
        r.rejected = report.rejected;
        r.variants = Some(report.variants);
        r.branch_replays = Some(report.replays);
        if let Some(cert) = &report.certificate {
            r.assessment = report.plan.as_ref().map(|p| p.assessment.clone());
            ensure!(
                cert.all_model_perfect && cert.checked == report.variants,
                "incomplete_certificate"
            );
            r.outcome = Some(
                report
                    .plan
                    .as_ref()
                    .context("missing_certified_plan")?
                    .outcome
                    .clone(),
            );
            r.warnings = cert.warnings.iter().cloned().collect();
            r.certificate_digest = cert.digest.clone();
            if let Some((path, name)) = file {
                write_new(&path, &report)?;
                r.checkpoint = Some(name);
            }
        } else if let Some(f) = &report.last_counterexample {
            r.reason = Some(format!("failed_branch: {}", f.reason))
        }
        return Ok(r);
    }
    r.elapsed_us = v.elapsed_us;
    r.overrun_us = v.overrun_us;
    r.attempts = v.attempts;
    r.rejected = v.rejected;
    r.status = v.stop;
    if let Some(p) = &v.plan {
        r.assessment = Some(p.assessment.clone());
        if !p.assessment.gaps.is_empty() {
            r.status = "incomplete";
        } else if p.outcome.end == End::Perfect
            && let Some((path, name)) = file
        {
            write_new(&path, &v)?;
            r.checkpoint = Some(name);
        }
        r.outcome = Some(p.outcome.clone())
    }
    r.warnings = v.warnings;
    r.reason = v.reason;
    Ok(r)
}

fn stages<'a>(c: &'a Catalog, prefix: &'a str) -> impl Iterator<Item = &'a Entry> {
    c.entries
        .values()
        .filter(move |e| !e.script_only && e.id.starts_with(prefix))
}

fn parallel<T: Send>(
    entries: &[&Entry],
    jobs: usize,
    f: impl Fn(&Entry) -> T + Sync,
) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    thread::scope(|scope| -> Result<Vec<T>> {
        let mut handles = Vec::new();
        for _ in 0..jobs.min(entries.len()) {
            handles.push(scope.spawn(|| {
                let mut batch = Vec::new();
                while let Some(e) = entries.get(next.fetch_add(1, Ordering::Relaxed)) {
                    batch.push(f(e))
                }
                batch
            }));
        }
        let mut rows = Vec::with_capacity(entries.len());
        for h in handles {
            rows.append(
                &mut h
                    .join()
                    .map_err(|_| anyhow::anyhow!("batch_worker_failed"))?,
            )
        }
        Ok(rows)
    })
}

pub(super) fn execute(c: &Catalog, config: Sweep) -> Result<Value> {
    let jobs = config.jobs as usize;
    let _ = budget(Instant::now(), config.budget_ms)?;
    let entries: Vec<_> = stages(c, &config.prefix).collect();
    ensure!(!entries.is_empty(), "没有匹配的可战斗关卡记录");
    if let Some(path) = &config.out_dir {
        fs::create_dir_all(path)?
    }
    let t = Instant::now();
    let mut rows = parallel(&entries, jobs, |e| {
        one(c, e, &config).unwrap_or_else(|err| Row {
            id: e.id.clone(),
            code: e.code.clone(),
            status: "error",
            reason: Some(format!("{err:#}")),
            ..Row::default()
        })
    })?;
    rows.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    let mut states = BTreeMap::new();
    let mut reasons = BTreeMap::new();
    let mut risks = BTreeMap::new();
    let mut elapsed = Vec::new();
    let mut expected = 0;
    let mut perfect = 0;
    let mut cleared = 0;
    let mut no_leak_first = 0;
    let mut clean = 0;
    let mut rejects = 0;
    let mut overrun = 0;
    for r in &rows {
        *states.entry(r.status).or_insert(0usize) += 1;
        if let Some(reason) = &r.reason {
            *reasons.entry(reason).or_insert(0usize) += 1
        }
        for w in &r.warnings {
            *risks.entry(w).or_insert(0usize) += 1
        }
        if !matches!(r.status, "unsupported" | "error" | "resumed") {
            elapsed.push(r.elapsed_us)
        }
        if let Some(o) = &r.outcome {
            expected += o.expected;
            if o.end == End::Perfect && r.status != "incomplete" {
                perfect += 1;
                clean += usize::from(r.warnings.is_empty());
                if r.attempts == 1 {
                    no_leak_first += 1
                }
            }
            if o.end == End::Cleared && r.status != "incomplete" {
                cleared += 1
            }
        }
        rejects += r.rejected;
        overrun += usize::from(r.overrun_us > 0);
    }
    elapsed.sort_unstable();
    let quantile = |n: usize| {
        elapsed
            .get((elapsed.len() * n).div_ceil(100).saturating_sub(1))
            .copied()
    };
    let certified: Vec<_> = rows
        .iter()
        .filter(|r| r.certificate_digest.is_some())
        .collect();
    let mut v = json!({"scope":DISCLAIMER,"model":MODEL,"client_verified":false,"release":c.release,"package":c.package_hash(),
        "roster_hash":c.roster().hash,"max_base":c.roster().max_base,"prefix":config.prefix,"search_seed":config.limits.seed,
        "battle_seed":c.battle_seed,"context":c.context,
        "robust_rounds":config.robust_rounds,"robust_assumption":crate::variants::ASSUMPTION,
        "all_branch_perfect":certified.len(),"certified_variants":certified.iter().filter_map(|r|r.variants).sum::<u64>(),
        "attempt_limit":config.limits.attempts,"budget_ms":config.budget_ms,"jobs":jobs,"records":rows.len(),"states":states,
        "reasons":reasons,"warnings":risks,"model_perfect":perfect,"model_cleared_with_leaks":cleared,
        "first_attempt_perfect":no_leak_first,"replayed_enemy_count":expected,"rejected":rejects,"over_budget":overrun,
        "modeled_records":rows.len()-states.get("unsupported").copied().unwrap_or_default()-states.get("error").copied().unwrap_or_default(),
        "perfect_without_stage_warnings":clean,"new_searches":elapsed.len(),"stage_us":{"p50":quantile(50),"p95":quantile(95),"p99":quantile(99),"max":elapsed.last()},
        "elapsed_us":micros(t.elapsed())});
    if config.detail {
        v["records_detail"] = serde_json::to_value(rows)?
    }
    Ok(v)
}

#[derive(Args)]
pub(super) struct Polish {
    /// 要读取的方案库
    #[arg(long)]
    library: PathBuf,
    /// 另存到此目录；同内容可重跑，不替换冲突文件
    #[arg(long)]
    out_dir: PathBuf,
    /// 另存离线可搜索部署图与时间线为单个 HTML 文件；不覆盖已有文件
    #[arg(long)]
    atlas: Option<PathBuf>,
    /// 限定关卡 ID 前缀；默认读取当前资源及阵容下所有可用计划
    #[arg(long, default_value = "")]
    prefix: String,
    #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u32).range(1..=16))]
    jobs: u32,
}

#[derive(Default)]
struct Reduction {
    before: [usize; 2],
    after: [usize; 2],
    variants: u64,
    existing: bool,
    card: Option<Value>,
}

fn reduce(c: &Catalog, e: &Entry, config: &Polish) -> Result<Reduction> {
    let mut p = library_plan(c, e, &config.library)?;
    let b = Budget::unlimited();
    let before = [p.actions.len(), p.skills.len()];
    let parent = p.fingerprint.clone();
    let s = c.verify(&p, &b)?;
    // 单个分支删减后的指令未必适用于其他分支，因此保留原指令并复验所有分支。
    let (warnings, certificate) = if p.identity.variant.is_some() {
        let cert = crate::variants::verify_all(c, &p, &b)?;
        ensure!(
            cert.all_model_perfect && cert.checked == cert.variants,
            "incomplete_branch_checkpoint"
        );
        (cert.warnings.clone(), Some(cert))
    } else {
        let mut trial = p.clone();
        crate::compact(&s, &mut trial, &b)?;
        if trial.outcome.deaths <= p.outcome.deaths {
            trial.check(&s, &b)?;
            p = trial;
        }
        (s.warnings.clone(), None)
    };
    let mut delta = Reduction {
        before,
        after: [p.actions.len(), p.skills.len()],
        variants: certificate.as_ref().map_or(0, |cert| cert.checked),
        existing: false,
        card: if config.atlas.is_some() {
            Some(atlas::card(&s, &p, certificate.as_ref())?)
        } else {
            None
        },
    };
    let doc = json!({"scope":DISCLAIMER, "client_verified":false, "model_clear":true,
        "quality":"perfect", "source_fingerprint":parent, "warnings":warnings, "plan":p,
        "certificate":certificate});
    let target = config.out_dir.join(checkpoint(c, e));
    if target.try_exists()? {
        let bytes = read_file(&target, 16 * 1024 * 1024)?;
        let existing: Value = dtnext_json::from_slice(&bytes)?;
        ensure!(existing == doc, "output_conflict");
        delta.existing = true;
    } else {
        write_new(&target, &doc)?;
    }
    Ok(delta)
}

pub(super) fn polish(c: &Catalog, config: Polish) -> Result<Value> {
    let t = Instant::now();
    ensure!(config.library.is_dir(), "未找到输入方案库");
    if let Some(out) = &config.atlas {
        ensure!(
            out.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("html")),
            "图册输出须为 .html 文件"
        );
        ensure!(!out.try_exists()?, "图册文件已存在，请另选路径");
    }
    let mut entries = Vec::new();
    for e in stages(c, &config.prefix) {
        if config.library.join(checkpoint(c, e)).try_exists()? {
            entries.push(e);
        }
    }
    ensure!(!entries.is_empty(), "当前关卡、资源或阵容没有匹配的方案");
    fs::create_dir_all(&config.out_dir)?;
    ensure!(
        config.library.canonicalize()? != config.out_dir.canonicalize()?,
        "必须指定独立的输出目录"
    );
    let mut rows = parallel(&entries, config.jobs as usize, |e| {
        (e.id.clone(), reduce(c, e, &config))
    })?;
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut before = [0usize; 2];
    let mut after = [0usize; 2];
    let (mut shorter, mut certified, mut variants, mut existing) = (0usize, 0usize, 0u64, 0usize);
    let mut cards = Vec::new();
    let mut errors = Vec::new();
    for (id, row) in rows {
        match row {
            Ok(d) => {
                for i in 0..2 {
                    before[i] += d.before[i];
                    after[i] += d.after[i];
                }
                shorter += usize::from(d.before != d.after);
                existing += usize::from(d.existing);
                certified += usize::from(d.variants > 0);
                variants += d.variants;
                if let Some(card) = d.card {
                    cards.push(card)
                }
            }
            Err(e) => errors.push(json!({"id":id,"reason":format!("{e:#}")})),
        }
    }
    let atlas_written = if let Some(out) = &config.atlas
        && errors.is_empty()
    {
        ensure!(cards.len() == entries.len(), "incomplete_atlas");
        atlas::write(out, c, cards)?;
        true
    } else {
        false
    };
    Ok(
        json!({"model":MODEL,"client_verified":false,"scope":DISCLAIMER,"atlas_written":atlas_written,
        "release":c.release,"package":c.package_hash(),"roster_hash":c.roster().hash,
        "matched":entries.len(),"verified":entries.len()-errors.len(),"existing":existing,
        "shortened":shorter,"all_branch_perfect":certified,"certified_variants":variants,
        "before":{"deployments":before[0],"skills":before[1]},
        "after":{"deployments":after[0],"skills":after[1]},
        "errors":errors,"elapsed_us":micros(t.elapsed())}),
    )
}
