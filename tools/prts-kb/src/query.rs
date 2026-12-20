use std::ops::Range;

use anyhow::{anyhow, Context, Result};
use clap::Args;
use regex::{Regex, RegexBuilder};

use crate::{Catalog, Index, Section};

#[derive(Args)]
pub(super) struct Show {
    title: String,
    /// 章节号，如 2.8 或 5.2.1
    #[arg(long)]
    section: Option<String>,
    /// 只保留匹配行
    #[arg(long)]
    grep: Option<String>,
    /// 把 --grep 当作正则
    #[arg(long)]
    regex: bool,
    /// --grep 的上下文行数
    #[arg(long, default_value_t = 1, allow_negative_numbers = true)]
    context: isize,
    /// 最多输出行数，0 为不限
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    max_lines: isize,
}

#[derive(Args)]
pub(super) struct Search {
    query: String,
    /// 只搜某个主题 id
    #[arg(long)]
    topic: Option<String>,
    /// 把查询当作正则
    #[arg(long)]
    regex: bool,
    /// 上下文行数
    #[arg(long, default_value_t = 1, allow_negative_numbers = true)]
    context: isize,
    /// 最多命中条数
    #[arg(long, default_value_t = 40, allow_negative_numbers = true)]
    limit: isize,
}

fn pattern(query: &str, regex: bool) -> Result<Regex> {
    let source = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    Ok(RegexBuilder::new(&source).case_insensitive(true).build()?)
}

fn hits<'a>(
    lines: &'a [&'a str],
    pattern: &'a Regex,
    context: isize,
) -> impl Iterator<Item = (usize, Range<usize>)> + 'a {
    let context = context.max(0) as usize;
    lines
        .iter()
        .enumerate()
        .filter(move |(_, line)| pattern.is_match(line))
        .map(move |(i, _)| {
            let range = i.saturating_sub(context)..(i + context + 1).min(lines.len());
            (i, range)
        })
}

fn section_key(number: &str) -> Result<Vec<u64>> {
    number
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .with_context(|| format!("无效的章节号：{number}"))
}

fn select_section<'a>(
    lines: &'a [&'a str],
    sections: &[Section],
    spec: &str,
) -> Result<&'a [&'a str]> {
    let prefix = format!("{spec}.");
    let section = sections
        .iter()
        .find(|s| s.number == spec)
        .or_else(|| sections.iter().find(|s| s.number.starts_with(&prefix)))
        .ok_or_else(|| anyhow!("没有匹配的章节号：{spec}"))?;
    let level = section
        .level
        .parse::<usize>()
        .with_context(|| format!("章节 {} 的层级无效：{}", section.number, section.level))?;
    let key = section_key(&section.number)?;
    let mut occurrence = 0;
    for s in sections {
        if s.level == section.level
            && s.line == section.line
            && s.number != section.number
            && section_key(&s.number)? < key
        {
            occurrence += 1;
        }
    }

    let mut headings = lines.iter().enumerate().filter_map(|(i, line)| {
        let text = line.trim_start_matches('#');
        let depth = line.len() - text.len();
        ((1..=6).contains(&depth) && text.starts_with(char::is_whitespace)).then_some((
            i,
            depth,
            text.trim(),
        ))
    });
    let (start, _, _) = headings
        .by_ref()
        .filter(|&(_, depth, text)| depth == level && text == section.line)
        .nth(occurrence)
        .ok_or_else(|| anyhow!("正文中找不到章节标题：{} {}", section.number, section.line))?;
    let end = headings
        .find(|&(_, depth, _)| depth <= level)
        .map_or(lines.len(), |(i, _, _)| i);
    Ok(&lines[start..end])
}

impl Show {
    pub(super) fn run(self, index: &Index) -> Result<()> {
        let resolved = index.resolve(&self.title);
        let entry = index
            .pages
            .get(resolved)
            .ok_or_else(|| anyhow!("未收录：{}（先运行 sync）", self.title))?;
        let page = entry.load()?;
        let timestamp = entry
            .timestamp
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("时间未知");
        println!("# {}", page.title);
        println!("修订 {} · {timestamp} · {}", page.revid, page.url);
        if resolved != self.title {
            println!("重定向：{} -> {resolved}", self.title);
        }
        println!();

        let all: Vec<_> = page.text.lines().collect();
        let mut lines = all.as_slice();
        if let Some(spec) = self.section.filter(|s| !s.is_empty()) {
            lines = select_section(lines, &page.sections, &spec)?;
        }
        let mut selected = Vec::new();
        if let Some(query) = self.grep.filter(|s| !s.is_empty()) {
            let pattern = pattern(&query, self.regex)?;
            let mut end = 0;
            for (_, range) in hits(lines, &pattern, self.context) {
                selected.extend_from_slice(&lines[range.start.max(end)..range.end]);
                end = range.end;
            }
            lines = &selected;
        }
        if self.max_lines != 0 && self.max_lines < lines.len() as isize {
            let limit = if self.max_lines < 0 {
                lines.len().saturating_add_signed(self.max_lines)
            } else {
                self.max_lines as usize
            };
            for line in &lines[..limit] {
                println!("{line}");
            }
            println!(
                "……（已截断，共 {} 行；用 --max-lines 0 查看全部）",
                all.len()
            );
        } else {
            println!("{}", lines.join("\n"));
        }
        Ok(())
    }
}

impl Search {
    pub(super) fn run(self, catalog: &Catalog, index: &Index) -> Result<()> {
        let pattern = pattern(&self.query, self.regex)?;
        let topic = self.topic.filter(|t| !t.is_empty());
        let mut count = 0;
        for title in catalog.pages().keys() {
            let Some(entry) = index.pages.get(index.resolve(title)) else {
                continue;
            };
            if topic.as_ref().is_some_and(|t| !entry.topics.contains(t)) {
                continue;
            }
            let page = entry.load()?;
            let lines: Vec<_> = page.text.lines().collect();
            for (i, range) in hits(&lines, &pattern, self.context) {
                count += 1;
                println!("\n{}:{}", page.title, i + 1);
                for j in range {
                    let marker = if j == i { '>' } else { ' ' };
                    println!("  {marker} {}", lines[j]);
                }
                if count >= self.limit {
                    println!("\n达到上限 {} 条，用 --limit 调整。", self.limit);
                    return Ok(());
                }
            }
        }
        if count == 0 {
            println!("没有匹配内容。");
        }
        Ok(())
    }
}
