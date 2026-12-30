use crate::{
    DISCLAIMER,
    map::Facing,
    roster::FPS,
    sim::{End, Plan},
    stage::Stage,
};
use anyhow::{Context, Result};
use std::io::{self, Write};

fn clock(t: u32) -> String {
    format!("{:02}:{:02}+{:02}", t / (FPS * 60), t / FPS % 60, t % FPS)
}
fn arrow(f: Facing) -> &'static str {
    match f {
        Facing::Right => "→",
        Facing::Up => "↑",
        Facing::Left => "←",
        Facing::Down => "↓",
    }
}
pub fn sheet(s: &Stage, p: &Plan) -> Result<()> {
    let mut t = io::stdout().lock();
    let o = &p.outcome;
    let status = match o.end {
        End::Perfect => "模型零漏敌",
        End::Cleared => "模型有漏敌通关",
        End::Defeat => "未通关，仅供诊断",
        End::Timeout => "模拟超时",
        End::Stalled => "事件上限",
        End::AwaitingInput => "缺少模式输入，结局未定",
    };
    writeln!(
        t,
        "{} · {} [{}]   {}",
        s.code,
        s.name,
        s.identity.stage,
        if p.assessment.gaps.is_empty() {
            status
        } else {
            "有未实现机制，仅供诊断"
        }
    )?;
    if let Some(seed) = p.identity.battle_seed {
        writeln!(t, "战斗种子 {seed}")?;
    }
    writeln!(
        t,
        "缺少逐帧实测的机制  {}",
        p.assessment.unverified.join("、")
    )?;
    if !p.assessment.gaps.is_empty() {
        writeln!(t, "计算缺口  {}", p.assessment.gaps.join("、"))?;
    }
    writeln!(
        t,
        "{} / {} 击杀 · {} 漏敌 · {} 阵亡 · {} 帧 ({})",
        o.kills,
        o.expected,
        o.leaked,
        o.deaths,
        o.tick,
        clock(o.tick)
    )?;
    writeln!(t, "{DISCLAIMER}")?;
    if let Some(index) = s.identity.variant {
        writeln!(t, "仅展示假设分支 #{index}；跨分支通用性需要另行复验。")?;
    }
    if !s.warnings.is_empty() {
        writeln!(
            t,
            "模型边界：{}",
            s.warnings.iter().cloned().collect::<Vec<_>>().join(" / ")
        )?;
    }
    let mut cells = s
        .board
        .tiles
        .iter()
        .map(|cell| {
            if cell.origin {
                "IN"
            } else if cell.goal {
                "EX"
            } else {
                match cell.deploy {
                    1 => "[]",
                    2 => "^^",
                    3 => "++",
                    _ if cell.walk => "..",
                    _ => "##",
                }
            }
            .to_owned()
        })
        .collect::<Vec<_>>();
    let mut steps = Vec::new();
    for (i, a) in p.deployments().enumerate() {
        let op = s.operator(&a.operator)?;
        let pos = s.board.cell(a.row, a.col).context("invalid_coordinate")? as usize;
        let label = format!("{:02}", i + 1);
        cells[pos].clone_from(&label);
        let skill = if op.income.is_some() || op.skill.is_some() {
            format!(
                " · S{} Lv{}",
                op.member.skill.unwrap_or(1),
                op.member.skill_level.context("已建模技能缺少等级")?
            )
        } else {
            String::new()
        };
        steps.push((
            a.tick,
            format!(
                "{label}  {} 精{} Lv{}  ({},{}) {}  −{} DP{skill}",
                op.name,
                op.member.phase,
                op.member.level,
                a.row,
                a.col,
                arrow(a.facing),
                op.cost
            ),
        ));
    }
    for a in p.activations() {
        let op = s.operator(&a.operator)?;
        steps.push((
            a.tick,
            format!("★   {} 开启 S{}", op.name, op.member.skill.unwrap_or(1)),
        ));
    }
    writeln!(
        t,
        "\n  坐标 (行,列)，原点在左下；编号为部署顺序，同格显示最后一次部署。"
    )?;
    for (r, row) in cells.chunks(s.board.cols as usize).enumerate().rev() {
        writeln!(t, "{r:>3}  {}", row.join(" "))?;
    }
    write!(t, "     ")?;
    for col in 0..s.board.cols {
        write!(t, "{col:02} ")?
    }
    writeln!(
        t,
        "\n  IN 入口 · EX 目标 · [] 地面 · ^^ 高台 · ++ 两用 · .. 道路 · ## 障碍"
    )?;
    steps.sort_by_key(|v| v.0);
    writeln!(t, "\n     帧   分:秒+帧（每秒 {FPS} 帧）   ✓ 为已执行前缀")?;
    for (tick, step) in steps {
        let mark = if tick <= p.observation.tick {
            "✓"
        } else {
            " "
        };
        writeln!(t, " {tick:>6}   {} {mark}  {step}", clock(tick))?;
    }
    if let Some(leak) = o.first_leak {
        writeln!(
            t,
            "\n首次漏敌：第 {} 帧，出敌序号 {}，剩余生命 {}。",
            leak.tick, leak.index, leak.hp
        )?;
    }
    if let Some(death) = o.first_death {
        writeln!(
            t,
            "首次阵亡：第 {} 帧，部署编号 {:02}。",
            death.tick,
            death.index + 1
        )?;
    }
    writeln!(
        t,
        "\n{} · 版本 {} · 复验指纹 {}",
        s.identity.model,
        s.identity.version,
        &p.fingerprint[..16]
    )?;
    Ok(())
}
