use super::{
    File, Report, Result, Route, Token, Trace, function, path, source, statement, walk, word,
};
use anyhow::Context;

impl Trace {
    pub(super) fn handler(
        &mut self,
        file: &File,
        route: &Route<'_>,
        domain: &str,
        action: &str,
        report: &mut Report,
    ) -> Result<()> {
        let own = file.path.ends_with(&format!("/{domain}.rs"));
        let tokens = file.tokens()?;
        let mut line = None;
        for (i, token) in tokens.iter().enumerate() {
            if own && token.word == "fn" && word(tokens, i + 1) == action {
                line = Some(token.line);
                if let Some(body) = function(&tokens[i + 2..]) {
                    self.find_constructors(body, tokens, file, report);
                }
                break;
            }
            if own
                && token.word == "macro_rules"
                && word(tokens, i + 2) == "bind_purchase"
                && let Some(body) = tokens.get(i + 3)
                && word(&body.inner, 0) == "("
                && word(&body.inner[0].inner, 0) == action
            {
                line = Some(token.line);
                self.purchase(domain, token.line, file, report);
                break;
            }
            if word(tokens, i + 1) != "!" || word(tokens, i + 2) != "{" {
                continue;
            }
            let args = &tokens[i + 2].inner;
            match token.word.as_str() {
                "forward_commands" if word(args, 0) == domain => {
                    let header = statement(args);
                    if let Some(block) = header.last().filter(|t| t.word == "{")
                        && let Some(row) = block
                            .inner
                            .split(|t| t.word == ";")
                            .find(|row| word(row, 0) == action)
                    {
                        line = Some(row[0].line);
                        self.find_constructors(row, tokens, file, report);
                        continue;
                    }
                    let mut scope = header.get(3);
                    let mut name = route.variant;
                    for group in args[header.len() + 1..].chunks_exact(2) {
                        let list = &group[1].inner;
                        if let Some(index) = list.iter().position(|t| t.word == action) {
                            scope = Some(&group[0]);
                            line = Some(list[index].line);
                            if word(list, index + 1) == "as" {
                                name = Some(word(list, index + 2));
                            }
                            break;
                        }
                    }
                    let Some(scope) = scope.filter(|s| s.word != "manual") else {
                        continue;
                    };
                    line.get_or_insert(scope.line);
                    if scope.word == "request" {
                        if let Some(input) = route.request {
                            self.requests.insert(input.into());
                        }
                    } else if word(&scope.inner, 1) == "{" {
                        self.commands.insert(word(&scope.inner, 0).into());
                    } else if let Some(parent) = scope.inner.last() {
                        self.constructor(&parent.word, name.context("转发缺少契约变体")?);
                    }
                }
                "social_handlers" if own => {
                    if let Some(entry) = args.chunks_exact(3).find(|row| row[0].word == action) {
                        line = Some(entry[0].line);
                    }
                }
                "bind_purchases" if own => {
                    if let Some(row) = args
                        .split(|t| t.word == ";")
                        .find(|row| word(row, 0) == action)
                    {
                        line = Some(row[0].line);
                        self.inspect(row, file);
                        self.purchase("shop", row[0].line, file, report);
                    }
                }
                "player_commands" if own => {
                    for row in args.split(|t| t.word == ";") {
                        if word(row, 0) == action {
                            line = Some(row[0].line);
                            self.find_constructors(row, tokens, file, report);
                        }
                    }
                }
                "scoped_commands" if own => {
                    if let Some(block) = args.last()
                        && let Some(entry) = block.inner.iter().find(|t| t.word == action)
                    {
                        line = Some(entry.line);
                        let name = if word(args, 0) == "contract" {
                            word(args, 4)
                        } else {
                            word(args, 0)
                        };
                        self.commands.insert(name.into());
                    }
                }
                "json_commands" | "lobby_commands" if word(args, 0) == domain => {
                    let index = args.iter().position(|t| t.word == action);
                    line = Some(index.map_or(token.line, |n| args[n].line));
                    if token.word == "lobby_commands" && word(args, 4) == "(" {
                        self.commands.insert(word(&args[4].inner, 0).into());
                    } else if word(args, 3) == "operation" {
                        self.commands.insert(word(args, 4).into());
                    }
                }
                _ => {}
            }
        }
        if let Some(line) = line {
            report.add("handler", format!("{domain}::{action}"), &file.path, line);
        }
        Ok(())
    }

    fn purchase(&mut self, factory: &str, line: usize, file: &File, report: &mut Report) {
        report.add(
            "command",
            format!("PlayerUpdate::{factory}"),
            &file.path,
            line,
        );
        self.methods.insert((
            factory.into(),
            Some("crates/dtnext-shard/src/update/shop.rs".into()),
        ));
    }

    fn find_constructors(
        &mut self,
        tokens: &[Token],
        declarations: &[Token],
        file: &File,
        report: &mut Report,
    ) {
        walk(tokens, "", &mut |ts, i, _| {
            if word(ts, i) == "PlayerUpdate" && word(ts, i + 3) == "new" && word(ts, i + 4) == "(" {
                let mut args = ts[i + 4].inner.split(|t| t.word == ",");
                if let (Some([.., policy]), Some(rule @ [.., _])) = (args.next(), args.next()) {
                    let rule = path(rule, rule.len() - 1);
                    self.updates.insert(policy.word.clone());
                    report.add(
                        "command",
                        format!("PlayerUpdate::new({}, {rule}, …)", policy.word),
                        &file.path,
                        ts[i].line,
                    );
                    self.rules.push(rule);
                }
                return;
            }
            if word(ts, i + 1) == "."
                && word(ts, i + 2) == "bind"
                && let Some(index) = declarations
                    .windows(2)
                    .position(|pair| pair[0].word == "const" && pair[1].word == ts[i].word)
                && let Some((_, value)) = source::binding(declarations, index)
            {
                self.find_constructors(value, &[], file, report);
                return;
            }
            if !ts[i].word.starts_with(char::is_uppercase) {
                return;
            }
            let parent = if i >= 3 && word(ts, i - 1) == ":" && word(ts, i - 2) == ":" {
                word(ts, i - 3)
            } else {
                ""
            };
            if word(ts, i + 1) == "{" || parent.starts_with(char::is_uppercase) {
                self.constructor(parent, &ts[i].word);
            }
        });
    }

    pub(super) fn update_policies(&mut self, files: &[File], report: &mut Report) -> Result<()> {
        if self.updates.is_empty() {
            return Ok(());
        }
        for file in files.iter().filter(|f| f.text.contains("UpdatePolicy")) {
            let tokens = file.tokens()?;
            walk(tokens, "", &mut |ts, i, _| {
                if word(ts, i) != "const" || !self.updates.contains(word(ts, i + 1)) {
                    return;
                }
                let decl = statement(&ts[i..]);
                if let Some(index) = decl.iter().position(|t| t.word == "(") {
                    let factory = path(decl, index - 1);
                    report.add(
                        "policy",
                        format!("{} → {factory}", decl[1].word),
                        &file.path,
                        decl[0].line,
                    );
                    self.inspect(&decl[index].inner, file);
                }
            });
        }
        Ok(())
    }

    fn constructor(&mut self, parent: &str, name: &str) {
        if parent.starts_with(char::is_uppercase) {
            self.variants
                .entry(parent.into())
                .or_default()
                .insert(name.into());
        } else {
            self.commands.insert(name.into());
            if !parent.is_empty() {
                self.command_modules.insert(name.into(), parent.into());
            }
        }
    }
}
