//! 同一批查询共享不可变输入和惰性构造的离线视图。子命令只解析参数，不交给系统 shell。
use crate::{run, Cli, Command};
use anyhow::{bail, ensure, Context, Result};
use clap::{CommandFactory, Parser};
use il2cpp_metadata::{Metadata, PeFile, RuntimeView};
use std::{
    cell::OnceCell,
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
};

pub struct Session<'a> {
    pub md: &'a Metadata,
    pub dll: Option<&'a Path>,
    pe: &'a OnceCell<PeFile>,
    view: OnceCell<RuntimeView<'a>>,
}

impl<'a> Session<'a> {
    pub fn new(md: &'a Metadata, dll: Option<&'a Path>, pe: &'a OnceCell<PeFile>) -> Self {
        Self {
            md,
            dll,
            pe,
            view: OnceCell::new(),
        }
    }
    pub fn view(&self) -> Result<Option<&RuntimeView<'a>>> {
        let Some(path) = self.dll else {
            return Ok(None);
        };
        if self.view.get().is_none() {
            if self.pe.get().is_none() {
                let pe = PeFile::open(path).with_context(|| format!("解析 {}", path.display()))?;
                let _ = self.pe.set(pe);
            }
            let pe = self.pe.get().context("无法读取 DLL")?;
            let view = RuntimeView::open(pe, self.md)
                .with_context(|| format!("读取 {} 的离线类型信息", path.display()))?;
            let _ = self.view.set(view);
        }
        Ok(self.view.get())
    }
}

fn words(line: &str) -> Result<Vec<String>> {
    if line.starts_with('[') {
        return Ok(serde_json::from_str(line)?);
    }
    let mut parts = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut active = false;
    for ch in line.chars() {
        match quote {
            Some(q) if q == ch => quote = None,
            Some(_) => word.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                active = true;
            }
            None if ch.is_whitespace() => {
                if active {
                    parts.push(std::mem::take(&mut word));
                    active = false;
                }
            }
            None => {
                word.push(ch);
                active = true;
            }
        }
    }
    ensure!(quote.is_none(), "引号未闭合");
    if active {
        parts.push(word);
    }
    Ok(parts)
}

fn allowed(name: &str) -> bool {
    matches!(
        name,
        "info"
            | "images"
            | "sections"
            | "stats"
            | "type"
            | "types"
            | "fields"
            | "methods"
            | "parameters"
            | "properties"
            | "events"
            | "find-fields"
            | "find-returns"
            | "strings"
            | "generics"
            | "inheritance"
            | "interfaces"
            | "references"
            | "nested"
            | "dependencies"
            | "signature"
            | "enums"
            | "attributes"
            | "defaults"
            | "diff"
            | "schema-diff"
            | "coverage"
            | "diagnose"
    )
}

fn parse(args: Vec<String>) -> Result<Command> {
    let name = args.first().context("缺少命令")?;
    ensure!(
        allowed(name),
        "批量和交互模式仅支持离线查询，不能执行 {name}"
    );
    let cli = Cli::try_parse_from(std::iter::once("metadata".to_owned()).chain(args))?;
    ensure!(
        cli.dll.is_none() && cli.metadata.is_none() && cli.cache_dir.is_none(),
        "请在会话启动时指定输入文件和索引目录"
    );
    Ok(cli.command)
}

pub fn batch(session: &Session<'_>, input: Option<&Path>, json: bool) -> Result<()> {
    let reader: Box<dyn BufRead> = match input {
        Some(path) => Box::new(io::BufReader::new(
            std::fs::File::open(path).with_context(|| format!("读取 {}", path.display()))?,
        )),
        None => Box::new(io::stdin().lock()),
    };
    let mut failed = 0;
    let mut count = 0;
    if json {
        print!("[");
    }
    for (i, line) in reader.lines().enumerate() {
        let line = match line {
            Ok(line) => line,
            Err(err) => {
                if json {
                    println!("]");
                }
                return Err(err).with_context(|| format!("读取批量命令第 {} 行", i + 1));
            }
        };
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if json {
            if count != 0 {
                print!(",");
            }
            print!("{{\"line\":{},\"result\":", i + 1);
        } else {
            println!("--- 第 {} 行 ---", i + 1);
        }
        count += 1;
        let result = words(line)
            .and_then(parse)
            .and_then(|c| run(c, json, session));
        if let Err(e) = result {
            failed += 1;
            if json {
                print!("null,\"error\":{}", crate::diagnostics::error(&e));
            } else {
                eprintln!("第 {} 行失败，{e:#}", i + 1);
            }
        }
        if json {
            print!("}}");
        }
    }
    if json {
        println!("]");
    }
    ensure!(failed == 0, "{count} 条查询中有 {failed} 条失败");
    Ok(())
}

fn completions(md: &Metadata, line: &str) -> Vec<String> {
    let (head, last) = line.rsplit_once(char::is_whitespace).unwrap_or(("", line));
    let mut items = Vec::new();
    if head.is_empty() {
        for cmd in Cli::command().get_subcommands() {
            let name = cmd.get_name();
            if allowed(name) && name.starts_with(last) {
                items.push(name.to_owned());
            }
        }
    } else if head.ends_with("--type") || head == "type" {
        for ty in md.types() {
            let name = md.type_full_name(ty);
            if name.starts_with(last) {
                items.push(name);
                if items.len() >= 40 {
                    break;
                }
            }
        }
    } else if head.ends_with("--image") {
        for img in md.images() {
            let name = md.strings().get_lossy_ref(img.name_index);
            if name.starts_with(last) {
                items.push(name.into_owned());
            }
        }
    } else if let Some(cmd) =
        Cli::command().find_subcommand(head.split_whitespace().next().unwrap_or(""))
    {
        for arg in cmd.get_arguments() {
            if let Some(name) = arg.get_long() {
                let flag = format!("--{name}");
                if flag.starts_with(last) {
                    items.push(flag);
                }
            }
        }
    }
    items.sort();
    items.dedup();
    items
}

pub fn shell(session: &Session<'_>, json: bool) -> Result<()> {
    let mut history: Vec<String> = Vec::new();
    let interactive = io::stdin().is_terminal();
    if interactive {
        eprintln!("help 查看命令，Tab 补全，history 查看历史，!N 重用，exit 退出");
    }
    loop {
        let mut line = String::new();
        if interactive {
            eprint!("metadata> ");
            io::stderr().flush()?;
            #[cfg(windows)]
            {
                let Some(input) = editor(session.md, &history)? else {
                    break;
                };
                line = input;
            }
            #[cfg(not(windows))]
            if io::stdin().read_line(&mut line)? == 0 {
                break;
            }
        } else if io::stdin().read_line(&mut line)? == 0 {
            break;
        }
        let line = line
            .trim_start_matches('\u{feff}')
            .trim_end_matches(['\n', '\r']);
        if let Some(prefix) = line
            .strip_suffix('\t')
            .or_else(|| line.strip_prefix("complete "))
        {
            eprintln!("{}", completions(session.md, prefix).join("  "));
            continue;
        }
        let line = line.trim();
        match line {
            "" => continue,
            "exit" | "quit" => break,
            "history" => {
                for (i, item) in history.iter().enumerate() {
                    eprintln!("{}  {item}", i + 1);
                }
                continue;
            }
            "help" => {
                eprintln!("{}", completions(session.md, "").join("  "));
                continue;
            }
            _ => {}
        }
        let line = if let Some(number) = line.strip_prefix('!') {
            let Some(cmd) = number
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| history.get(i))
            else {
                eprintln!("没有这条历史记录");
                continue;
            };
            cmd.clone()
        } else {
            line.to_owned()
        };
        let result = (|| -> Result<()> {
            let mut args = words(&line)?;
            if let Some(cmd) = args.first_mut() {
                if !allowed(cmd) {
                    let choices = completions(session.md, cmd);
                    if choices.len() == 1 {
                        *cmd = choices[0].clone();
                    } else if !choices.is_empty() {
                        bail!("命令前缀有多个匹配项 {}", choices.join(" "));
                    }
                }
            }
            let cmd = parse(args)?;
            history.push(line.clone());
            run(cmd, json, session)
        })();
        if let Err(e) = result {
            if json {
                eprintln!("{}", crate::diagnostics::error(&e));
            } else {
                eprintln!("{e:#}");
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn editor(md: &Metadata, history: &[String]) -> Result<Option<String>> {
    // Windows 的行缓冲会截获 Tab。只在交互控制台使用 CRT 的宽字符读取。
    extern "C" {
        fn _getwch() -> u16;
    }
    let mut line = String::new();
    let mut pos = history.len();
    let mut draft = String::new();
    let mut high = None;
    loop {
        let key = unsafe { _getwch() };
        match key {
            3 | 4 | 26 | 65535 => {
                eprintln!();
                return Ok(None);
            }
            13 | 10 => {
                eprintln!();
                return Ok(Some(line));
            }
            8 => {
                line.pop();
            }
            0 | 224 => {
                let code = unsafe { _getwch() };
                if pos == history.len() {
                    draft = line.clone();
                }
                match code {
                    72 => pos = pos.saturating_sub(1),
                    80 => pos = (pos + 1).min(history.len()),
                    _ => continue,
                }
                line = history.get(pos).unwrap_or(&draft).clone();
            }
            9 => {
                let choices = completions(md, &line);
                if choices.len() == 1 {
                    line.truncate(
                        line.char_indices()
                            .rev()
                            .find(|(_, c)| c.is_whitespace())
                            .map_or(0, |(i, c)| i + c.len_utf8()),
                    );
                    line.push_str(&choices[0]);
                    line.push(' ');
                } else if !choices.is_empty() {
                    eprintln!("\n{}", choices.join("  "));
                }
            }
            0xd800..=0xdbff => {
                high = Some(key);
                continue;
            }
            32.. => {
                line.extend(
                    char::decode_utf16(high.take().into_iter().chain([key]))
                        .map(|x| x.unwrap_or('\u{fffd}')),
                );
            }
            _ => continue,
        }
        eprint!("\r\x1b[2Kmetadata> {line}");
        io::stderr().flush()?;
    }
}
