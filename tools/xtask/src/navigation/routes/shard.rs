use super::{
    BTreeSet, File, Report, Result, Token, Trace, action_arm, function, path, source, statement,
    walk, word,
};
use crate::navigation::commit;

impl Trace {
    fn enum_command(&mut self, file: &File, ts: &[Token], i: usize, report: &mut Report) {
        let family = &ts[i].word;
        if !self.variants.contains_key(family) {
            return;
        }
        if i > 0 && word(ts, i - 1) == "impl" && word(ts, i + 1) == "[" {
            report.add("command", family, &file.path, ts[i].line);
            if word(&ts[i + 1].inner, 0).starts_with("OP_") && file.text.contains("activity_operation!") {
                self.policies.insert("activity_operation".into());
            }
            self.inspect(&ts[i + 1..], file);
        } else if i == 0 && word(ts, 1) == "[" {
            // player_commands! 的枚举分发。
            for body in ts.iter().filter(|t| t.word == "{") {
                for row in body.inner.split(|t| t.word == ";") {
                    let Some(name) = row.iter().find(|t| t.word.starts_with(char::is_uppercase))
                    else {
                        continue;
                    };
                    if !self.variants[family].contains(&name.word) {
                        continue;
                    }
                    report.add(
                        "command",
                        format!("{family}::{}", name.word),
                        &file.path,
                        name.line,
                    );
                    self.inspect(row, file);
                    if let Some(n) = row.iter().position(|t| t.word == ">") {
                        let method = word(row, n + 1);
                        if !method.starts_with("commit_") && word(row, n + 2) == "(" {
                            self.methods.insert((method.into(), None));
                        }
                    }
                }
            }
        } else if i >= 2
            && word(ts, i - 2) == "Operation"
            && word(ts, i - 1) == "for"
            && word(ts, i + 1) == "{"
        {
            let variants = &self.variants[family];
            walk(&ts[i + 1].inner, "", &mut |arm, j, scope| {
                if scope != "run" || word(arm, j) != "Self" || !variants.contains(word(arm, j + 3))
                {
                    return;
                }
                let pattern = &arm[j + 3..];
                let next = 1 + usize::from(matches!(word(pattern, 1), "{" | "("));
                if word(pattern, next) == "="
                    && word(pattern, next + 1) == ">"
                    && word(pattern, next + 3) == "."
                {
                    report.add(
                        "command",
                        format!("{family}::{}", pattern[0].word),
                        &file.path,
                        pattern[0].line,
                    );
                    self.methods.insert((word(pattern, next + 4).into(), None));
                }
            });
        }
    }

    pub(super) fn shard(&mut self, report: &mut Report, variant: Option<&str>) -> Result<()> {
        if self.requests.is_empty()
            && self.commands.is_empty()
            && self.variants.is_empty()
            && self.updates.is_empty()
            && self.methods.is_empty()
        {
            return Ok(());
        }
        let files = source::files(&["crates/dtnext-shard/src"], &[])?;
        let via_player_ops = self.updates.is_empty();
        if !via_player_ops {
            self.update_policies(&files, report)?;
            if !report.findings.contains_key("policy") {
                report
                    .notes
                    .push(format!("未定位 PlayerUpdate 的策略声明 {:?}", self.updates));
            }
            for file in files
                .iter()
                .filter(|f| f.text.contains("Operation for BoundUpdate"))
            {
                self.methods.insert(("run".into(), Some(file.path.clone())));
            }
        }
        for file in files
            .iter()
            .filter(|f| via_player_ops && f.path.contains("/player_ops/"))
        {
            if !self
                .commands
                .iter()
                .chain(&self.requests)
                .chain(self.variants.keys())
                .any(|s| file.text.contains(s))
            {
                continue;
            }
            let tokens = file.tokens()?;
            walk(tokens, "", &mut |ts, i, _| {
                self.enum_command(file, ts, i, report);
                if let Some(module) = self.command_modules.get(&ts[i].word)
                    && !file.path.ends_with(&format!("/{module}.rs"))
                    && !file.path.contains(&format!("/{module}/"))
                {
                    return;
                }
                if self.commands.contains(&ts[i].word)
                    && word(ts, i + 1) == "{"
                    && file.text.contains("tower_rules!")
                {
                    let row = statement(&ts[i..]);
                    if let Some(run) = row.iter().position(|t| t.word == "run")
                        && word(row, run + 2) == "="
                    {
                        report.add("command", &ts[i].word, &file.path, ts[i].line);
                        self.rules.push(format!("tower::{}", word(row, run + 3)));
                        self.methods
                            .insert(("commit_tower_request".into(), Some(file.path.clone())));
                        return;
                    }
                }
                if !matches!(word(ts, i + 1), "(" | "{") || word(ts, i + 2) != "[" {
                    return;
                }
                let input = &ts[i + 1].inner;
                if !self.commands.contains(&ts[i].word)
                    && !(word(ts, i + 1) == "(" && self.requests.contains(word(input, 2)))
                {
                    return;
                }
                report.add("command", &ts[i].word, &file.path, ts[i].line);
                let row =
                    if word(ts, i + 3) == "=" && word(ts, i + 4) == ">" && word(ts, i + 5) == "{" {
                        &ts[i..i + 6]
                    } else {
                        statement(&ts[i..])
                    };
                let policy = word(&row[2].inner, 0);
                if matches!(policy, "user" | "event" | "building" | "timed") {
                    self.policies.insert(policy.into());
                } else if policy.starts_with("OP_") && file.text.contains("activity_operation!") {
                    self.policies.insert("activity_operation".into());
                }
                self.inspect(row, file);
                if word(row, 3) == "="
                    && word(row, 4) == ">"
                    && word(row, 6) == "("
                    && !word(row, 5).starts_with("commit_")
                {
                    self.methods.insert((word(row, 5).into(), None));
                }
                if policy.starts_with("OP_") && word(row, 4) == "(" {
                    self.rules.push(word(row, 3).into());
                    if let Some(line) = file.text.lines().find(|s| s.contains("persist::$op"))
                        && let Some((method, _)) = line.trim().split_once('(')
                        && method.starts_with("commit_")
                    {
                        self.policies.insert(method.into());
                    }
                }
            });
        }
        let mut visited = BTreeSet::new();
        let mut action_symbols = BTreeSet::new();
        while let Some((method, local)) = self.methods.pop_first() {
            let definition = format!("fn {method}(");
            let generic = format!("fn {method}<");
            for file in files.iter().filter(|f| {
                local.as_ref().is_none_or(|path| path == &f.path)
                    && (f.text.contains(&definition) || f.text.contains(&generic))
            }) {
                if !visited.insert((&file.path, method.clone())) {
                    continue;
                }
                walk(file.tokens()?, "", &mut |ts, i, _| {
                    if word(ts, i) == "fn"
                        && word(ts, i + 1) == method
                        && let Some(body) = function(&ts[i + 2..])
                    {
                        let label =
                            if method == "run" && file.text.contains("Operation for BoundUpdate") {
                                "BoundUpdate::run"
                            } else {
                                &method
                            };
                        report.add("shard", label, &file.path, ts[i].line);
                        if let Some(variant) = variant
                            && let Some((line, arm)) = action_arm(body, variant)
                        {
                            report.add("branch", format!("Action::{variant}"), &file.path, line);
                            walk(arm, "", &mut |branch, k, _| {
                                if let Some(source) = commit::write_source(branch, k) {
                                    action_symbols.insert(source);
                                }
                            });
                        }
                        let inputs = self.write_inputs.get(&method).cloned().unwrap_or_default();
                        self.inspect_body(body, file, inputs);
                    }
                });
            }
        }
        commit::resolve(&self.policies, &self.write_inputs, &action_symbols, &files, report)?;
        Ok(())
    }

    pub(super) fn inspect(&mut self, row: &[Token], file: &File) {
        self.inspect_body(row, file, BTreeSet::new());
    }

    fn inspect_body(&mut self, row: &[Token], file: &File, mut inputs: BTreeSet<String>) {
        let mut entries = BTreeSet::new();
        walk(row, "", &mut |ts, i, _| {
            let name = &ts[i].word;
            if let Some(source) = commit::write_source(ts, i) {
                inputs.insert(source);
            }
            if name.starts_with("OP_") {
                self.operations.insert(name.clone());
            }
            if name == "WithShardResources"
                && word(ts, i + 1) == "("
                && let Some(method) = ts[i + 1].inner.last()
            {
                self.methods
                    .insert((method.word.clone(), Some(file.path.clone())));
            }
            if word(ts, i + 1) != "(" {
                return;
            }
            let args = &ts[i + 1].inner;
            let commit = name.starts_with("commit_");
            if commit {
                self.policies.insert(name.clone());
                entries.insert(name.clone());
            }
            if i >= 2 && name == "operation" && word(ts, i - 2) == "activities" && word(ts, i - 1) == "." {
                let module = file.path.trim_end_matches(".rs");
                self.methods.insert((name.clone(), Some(format!("{module}/activity.rs"))));
            } else if i >= 3 && name == "start_operation" && word(ts, i - 3) == "activity" {
                self.methods.insert((name.clone(), None));
            } else if i > 0 && word(ts, i - 1) == "." && matches!(word(args, 0), "self" | "worker")
                && matches!(name.as_str(), "finish" | "settle" | "commit")
            {
                let path = if file.text.contains(&format!("fn {name}(")) {
                    file.path.clone()
                } else if let Some((parent, _)) = file.path.rsplit_once('/') {
                    format!("{parent}.rs")
                } else {
                    return;
                };
                self.methods.insert((name.clone(), Some(path)));
                entries.insert(name.clone());
            } else if commit || (i >= 2 && word(ts, i - 2) == "self" && word(ts, i - 1) == ".") {
                if file.text.contains(&format!("fn {name}(")) {
                    self.methods.insert((name.clone(), Some(file.path.clone())));
                }
            } else if i >= 2
                && word(ts, i - 2) == "worker"
                && word(ts, i - 1) == "."
                && (name.ends_with("_command") || (word(args, 0) == "uid" && word(args, 2) == "now"))
            {
                self.methods.insert((name.clone(), None));
            } else if i >= 3 && word(ts, i - 1) == ":" {
                let call = path(ts, i);
                if (call.starts_with("rules::")
                    || call.starts_with("dtnext_rules::")
                    || file
                        .text
                        .contains(&format!("use dtnext_rules::{};", word(ts, i - 3)))
                    || file.text.contains(&format!("{}::{{self", word(ts, i - 3)))
                    || file
                        .text
                        .contains(&format!("use dtnext_rules::{}::", word(ts, i - 3))))
                    && !self.rules.contains(&call)
                {
                    self.rules.push(call);
                }
            }
        });
        if !inputs.is_empty() {
            for entry in entries {
                self.write_inputs.entry(entry).or_default().extend(inputs.iter().cloned());
            }
        }
    }
}
