use super::{
    BTreeMap, BTreeSet, File, Report, Result, Token, Trace, action_arm, function, path, source,
    statement, variant_arm, walk, word,
};
use crate::navigation::commit;

const REFRESH: &str = "engine/shard/src/activities/refresh.rs";

fn imported_rules(file: &File) -> BTreeMap<&str, &str> {
    let tokens = file.tokens().expect("处理链来自已分词的文件");
    let mut modules = BTreeMap::new();
    walk(tokens, "", &mut |ts, i, _| {
        if word(ts, i) != "use" || !matches!(word(ts, i + 1), "dtnext_rules" | "rules") {
            return;
        }
        if word(ts, i + 4) == "{" {
            for entry in ts[i + 4].inner.split(|t| t.word == ",") {
                if let Some(name) = entry.first() {
                    modules.insert(name.word.as_str(), name.word.as_str());
                }
            }
        } else if let Some(name) = ts.get(i + 4) {
            let module = name.word.as_str();
            modules.insert(module, module);
            if word(ts, i + 5) != ":" || word(ts, i + 7) != "{" {
                return;
            }
            for entry in ts[i + 7].inner.split(|t| t.word == ",") {
                if let [item, rename, alias] = entry
                    && item.word == "self"
                    && rename.word == "as"
                {
                    modules.insert(alias.word.as_str(), module);
                }
            }
        }
    });
    modules
}

impl Trace {
    fn enum_command(&mut self, file: &File, ts: &[Token], i: usize, report: &mut Report) {
        let family = &ts[i].word;
        if !self.variants.contains_key(family) {
            return;
        }
        if i > 0 && word(ts, i - 1) == "impl" && word(ts, i + 1) == "[" {
            report.add("command", family, &file.path, ts[i].line);
            if word(&ts[i + 1].inner, 0).starts_with("OP_")
                && file.text.contains("activity_operation!")
            {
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
                        if method != "request"
                            && !method.starts_with("commit_")
                            && word(row, n + 2) == "("
                        {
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
            let implementation = &ts[i + 1].inner;
            if let Some(run) = implementation
                .windows(2)
                .position(|row| row[0].word == "fn" && row[1].word == "run")
                && let Some(body) = function(&implementation[run + 2..])
            {
                for variant in &self.variants[family] {
                    report.add(
                        "command",
                        format!("{family}::{variant}"),
                        &file.path,
                        implementation[run].line,
                    );
                }
                self.inspect(body, file);
            }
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
        let files = source::files(&["engine/shard/src"], &[])?;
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
                        self.policies.insert("tower_rules".into());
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
                let row = if word(ts, i + 4) == "=" && file.text.contains("mission_rewards!") {
                    let binding = &ts[i..];
                    let Some(end) = binding[3..].iter().position(|t| t.word == "{") else {
                        return;
                    };
                    self.policies.insert("mission_rewards".into());
                    self.rules.push(format!("mission::{}", word(binding, 3)));
                    &binding[..=end + 3]
                } else if word(ts, i + 3) == "=" && word(ts, i + 4) == ">" && word(ts, i + 5) == "{"
                {
                    &ts[i..i + 6]
                } else {
                    statement(&ts[i..])
                };
                let policy = word(&row[2].inner, 0);
                if policy.starts_with("commit_") {
                    self.policies.insert(policy.into());
                    self.write_inputs
                        .entry(policy.into())
                        .or_default()
                        .insert("PlayerWrite::ordinary".into());
                } else if policy.starts_with("OP_") && file.text.contains("activity_operation!") {
                    self.policies.insert("activity_operation".into());
                }
                self.inspect(row, file);
                if word(row, 3) == "="
                    && word(row, 4) == ">"
                    && word(row, 6) == "("
                    && word(row, 5) != "request"
                    && !word(row, 5).starts_with("commit_")
                {
                    self.methods.insert((word(row, 5).into(), None));
                }
                if policy.starts_with("OP_") && word(row, 4) == "(" {
                    self.rules.push(word(row, 3).into());
                    if file.text.contains("growth_operations!") {
                        self.policies.insert("growth_operations".into());
                    }
                }
            });
        }
        let mut visited = BTreeSet::new();
        let mut action_symbols = BTreeSet::new();
        let refresh = files.iter().find(|file| file.path == REFRESH);
        loop {
            if let Some(name) = self.refreshes.pop_first() {
                if let Some(file) = refresh
                    && visited.insert((&file.path, name.clone()))
                {
                    let ts = file.tokens()?;
                    if let Some(i) = ts
                        .windows(2)
                        .position(|row| row[0].word == "const" && row[1].word == name)
                    {
                        report.add("shard", &name, &file.path, ts[i].line);
                        self.inspect(statement(&ts[i + 2..]), file);
                    }
                }
                continue;
            }
            let Some((method, local)) = self.methods.pop_first() else {
                break;
            };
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
                        if let Some(arm) = action_arm(body, variant, file, report) {
                            walk(arm, "", &mut |branch, k, _| {
                                if let Some(source) = commit::write_source(branch, k) {
                                    action_symbols.insert(source);
                                }
                            });
                        }
                        let inputs = self
                            .write_inputs
                            .get(&format!("{}::{method}", file.path))
                            .or_else(|| self.write_inputs.get(&method))
                            .cloned()
                            .unwrap_or_default();
                        self.inspect_body(body, file, inputs);
                    }
                });
            }
        }
        commit::resolve(
            &self.policies,
            &self.write_inputs,
            &action_symbols,
            &mut self.operations,
            &files,
            report,
        )?;
        Ok(())
    }

    pub(super) fn inspect(&mut self, row: &[Token], file: &File) {
        self.inspect_body(row, file, BTreeSet::new());
    }

    // 只收窄能从构造式确定的枚举分支，保留 match 前后的公共读写。
    fn dispatch<'a>(&self, body: &'a [Token]) -> Option<[&'a [Token]; 3]> {
        for (i, row) in body.windows(3).enumerate() {
            if row[0].word != "match" || row[2].word != "{" {
                continue;
            }
            let arms = &row[2].inner;
            let family = word(arms, 0);
            if let Some(variants) = self.variants.get(family)
                && variants.len() == 1
                && let Some((_, arm)) = variant_arm(arms, family, variants.first()?)
            {
                return Some([&body[..i], arm, &body[i + 3..]]);
            }
        }
        None
    }

    fn inspect_body(&mut self, row: &[Token], file: &File, mut inputs: BTreeSet<String>) {
        let mut entries = BTreeSet::new();
        let modules = imported_rules(file);
        let parts = self.dispatch(row).unwrap_or([row, &[], &[]]);
        let mut inspect = |ts: &[Token], i: usize, _: &str| {
            let name = &ts[i].word;
            if let Some(source) = commit::write_source(ts, i) {
                inputs.insert(source);
            }
            if name.starts_with("OP_") {
                self.operations.insert(name.clone());
            } else if name.starts_with(char::is_uppercase)
                && !name.contains(char::is_lowercase)
                && ((i >= 3 && word(ts, i - 3) == "refresh" && word(ts, i - 1) == ":")
                    || (file.path == REFRESH && file.text.contains(&format!("const {name}:"))))
            {
                self.refreshes.insert(name.clone());
            }
            if name == "rogue_action"
                && word(ts, i + 1) == "!"
                && word(ts, i + 2) == "{"
                && let [open, _, close, _, assign, rule, args, ..] = ts[i + 2].inner.as_slice()
                && open.word == "|"
                && close.word == "|"
                && assign.word == "="
                && args.word == "("
            {
                self.rules.push(format!("rlv2::{}", rule.word));
            }
            if name == "refresh" && word(ts, i + 1) == "!" && word(ts, i + 2) == "(" {
                let args = &ts[i + 2].inner;
                if word(args, 0) == "unlock" {
                    self.rules
                        .push(format!("rules::{}::refresh", word(args, 3)));
                } else if let Some(rule) = args.get(2) {
                    let end = args[2..]
                        .iter()
                        .position(|t| t.word == ",")
                        .map_or(args.len(), |j| j + 2);
                    if word(args, 3) == ":" {
                        self.rules.push(path(args, end - 1));
                    } else {
                        self.methods
                            .insert((rule.word.clone(), Some(file.path.clone())));
                    }
                }
            }
            if name == "prepare"
                && word(ts, i + 1) == "("
                && word(&ts[i + 1].inner, 0) == "ShardWorker"
                && let Some(method) = ts[i + 1].inner.last()
            {
                self.methods
                    .insert((method.word.clone(), Some(file.path.clone())));
            }
            if name == "request" || word(ts, i + 1) != "(" {
                return;
            }
            let args = &ts[i + 1].inner;
            let commit = name.starts_with("commit_");
            if commit {
                self.policies.insert(name.clone());
                if let Some(sources) = commit::request_inputs(ts, i) {
                    self.write_inputs
                        .entry(name.clone())
                        .or_default()
                        .extend(sources);
                } else {
                    entries.insert(name.clone());
                }
            }
            if i >= 3 && name == "operation" && word(ts, i - 3) == "activity" {
                let module = file.path.trim_end_matches(".rs").trim_end_matches("/start");
                self.methods
                    .insert((name.clone(), Some(format!("{module}/activity.rs"))));
            } else if i > 0
                && word(ts, i - 1) == "."
                && matches!(word(args, 0), "self" | "worker")
                && matches!(name.as_str(), "finish" | "settle" | "commit")
            {
                let path = if i >= 5 && word(ts, i - 5) == "refresh" && word(ts, i - 3) == ":" {
                    REFRESH.into()
                } else if file.text.contains(&format!("fn {name}(")) {
                    file.path.clone()
                } else if let Some((parent, _)) = file.path.rsplit_once('/') {
                    format!("{parent}.rs")
                } else {
                    return;
                };
                entries.insert(format!("{path}::{name}"));
                self.methods.insert((name.clone(), Some(path)));
            } else if commit
                || (i >= 2
                    && word(ts, i - 1) == "."
                    && matches!(word(ts, i - 2), "worker" | "self"))
            {
                let player_method = name.ends_with("_command")
                    || (word(args, 0) == "uid" && matches!(word(args, 2), "now" | "ts"));
                if file.text.contains(&format!("fn {name}("))
                    || file.text.contains(&format!("fn {name}<"))
                {
                    self.methods.insert((name.clone(), Some(file.path.clone())));
                } else if !commit && player_method {
                    self.methods.insert((name.clone(), None));
                }
            } else if i >= 3 && word(ts, i - 1) == ":" {
                let call = path(ts, i);
                if call.starts_with("rules::")
                    || call.starts_with("dtnext_rules::")
                    || modules.contains_key(word(ts, i - 3))
                {
                    let call = match call.split_once("::") {
                        Some((alias, action)) if modules.contains_key(alias) => {
                            format!("{}::{action}", modules[alias])
                        }
                        _ => call,
                    };
                    if !self.rules.contains(&call) {
                        self.rules.push(call);
                    }
                }
            }
        };
        for part in parts {
            walk(part, "", &mut inspect);
        }
        if !inputs.is_empty() {
            for entry in entries {
                self.write_inputs
                    .entry(entry)
                    .or_default()
                    .extend(inputs.iter().cloned());
            }
        }
    }
}
