//! Searchable after-action reference. No game assets, scripts, external links
//! or local paths from the installation are copied into the standalone report.
use super::*;
use crate::variants::Certificate;

pub(super) fn card(s: &Stage, p: &Plan, cert: Option<&Certificate>) -> Result<Value> {
    let cells: String = s
        .board
        .tiles
        .iter()
        .map(|cell| {
            if cell.origin {
                'I'
            } else if cell.goal {
                'E'
            } else {
                match cell.deploy {
                    1 => 'G',
                    2 => 'H',
                    3 => 'B',
                    _ if cell.walk => 'R',
                    _ => 'X',
                }
            }
        })
        .collect();
    let mut ops = Vec::new();
    for a in &p.actions {
        let o = s
            .ops
            .iter()
            .find(|o| o.member.id == a.operator)
            .context("unknown_operator")?;
        let skill = (o.income.is_some() || o.skill.is_some()).then(|| o.member.skill.unwrap_or(1));
        ops.push(
            json!({"name":o.name,"id":o.member.id,"phase":o.member.phase,
            "level":o.member.level,"skill":skill,"rank":o.member.skill_level,
            "cost":o.cost,"row":a.row,"col":a.col,"tick":a.tick,"facing":a.facing}),
        );
    }
    let warnings = cert.map_or(&s.warnings, |proof| &proof.warnings);
    Ok(
        json!({"id":s.identity.stage,"code":s.code,"name":s.name,"version":s.identity.version,
        "variant":s.identity.variant,"branches":cert.map(|proof|proof.checked),
        "minKills":cert.and_then(|proof|proof.min_kills),"maxKills":cert.and_then(|proof|proof.max_kills),
        "fingerprint":p.fingerprint,"cols":s.board.cols,"cells":cells,"ops":ops,
        "skills":p.skills,"warnings":warnings,"end":p.outcome.tick,
        "kills":p.outcome.kills,"deaths":p.outcome.deaths}),
    )
}

pub(super) fn write(path: &Path, c: &Catalog, cards: Vec<Value>) -> Result<()> {
    let page = include_str!("atlas.html");
    let (prefix, suffix) = page
        .split_once("<!--PLANNER_DATA-->")
        .context("missing_atlas_slot")?;
    let data = json!({"model":MODEL,"fps":FPS,"release":c.release,"package":c.package_hash(),
        "roster":c.roster().hash,"maxBase":c.roster().max_base,
        "scope":DISCLAIMER,"client_verified":false,"cards":cards});
    // Inline JSON lives in a script data block: an untrusted stage, operator
    // or skill name must not be able to close it or produce executable markup.
    let encoded = serde_json::to_string(&data)?
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    publish(path, |out| {
        out.write_all(prefix.as_bytes())?;
        out.write_all(encoded.as_bytes())?;
        out.write_all(suffix.as_bytes())?;
        Ok(())
    })
}
