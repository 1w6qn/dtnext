use super::*;

fn split_words(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut words = Vec::new();
    let mut start = 0usize;
    for i in 1..chars.len() {
        let prev = chars[i - 1];
        let cur = chars[i];
        let next_lower = chars
            .get(i + 1)
            .map(|c| c.is_ascii_lowercase())
            .unwrap_or(false);
        let boundary = (prev.is_ascii_lowercase() || prev.is_ascii_digit())
            && cur.is_ascii_uppercase()
            || (prev.is_ascii_uppercase() && cur.is_ascii_uppercase() && next_lower)
            || (prev.is_ascii_alphabetic() && cur.is_ascii_digit())
            || (prev.is_ascii_digit() && cur.is_ascii_alphabetic());
        if boundary {
            if start < i {
                words.push(
                    chars[start..i]
                        .iter()
                        .collect::<String>()
                        .to_ascii_lowercase(),
                );
            }
            start = i;
        }
    }
    if start < chars.len() {
        words.push(
            chars[start..]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase(),
        );
    }
    words
}

pub(super) fn path_words(path: &str) -> (Vec<String>, usize) {
    let mut segments = path.split('/').filter(|segment| !segment.is_empty());
    let mut words = segments.next().map(split_words).unwrap_or_default();
    let domain_len = words.len();
    words.extend(segments.flat_map(split_words));
    (words, domain_len)
}

fn token_matches(left: &str, right: &str, allow_prefix: bool) -> bool {
    if left == right {
        return true;
    }
    if !allow_prefix || left.len() < 4 || right.len() < 4 {
        return false;
    }
    left.starts_with(right) || right.starts_with(left)
}

fn tier_for(candidate: &[String], path: &[String], allow_prefix: bool) -> Option<Tier> {
    let same = |left: &str, right: &str| token_matches(left, right, allow_prefix);
    if candidate.len() == path.len() && candidate.iter().zip(path).all(|(c, p)| same(c, p)) {
        return Some(if allow_prefix {
            Tier::PrefixExact
        } else {
            Tier::Exact
        });
    }
    let stripped = &path[1.min(path.len())..];
    if candidate.len() == stripped.len() && candidate.iter().zip(stripped).all(|(c, p)| same(c, p))
    {
        return Some(if allow_prefix {
            Tier::PrefixStripped
        } else {
            Tier::DomainStripped
        });
    }
    if path.len() >= 3 && !stripped.is_empty() && stripped.len() <= candidate.len() {
        let tail = &candidate[candidate.len() - stripped.len()..];
        if tail.iter().zip(stripped).all(|(c, p)| same(c, p)) {
            return Some(if allow_prefix {
                Tier::PrefixSuffix
            } else {
                Tier::Suffix
            });
        }
    }
    None
}

pub(super) struct Candidate<'a> {
    name: &'a str,
    root_protocol: bool,
    words: Vec<String>,
}

fn match_key(words: &[String]) -> &[u8] {
    let last = words.last().map_or(&[][..], |word| word.as_bytes());
    &last[..last.len().min(4)]
}

type Candidates<'a> = BTreeMap<Vec<u8>, Vec<Candidate<'a>>>;

pub(super) fn candidates<'a>(classes: &'a BTreeMap<String, ClassInfo>, suffix: &str) -> Candidates<'a> {
    let mut index = Candidates::new();
    for (name, info) in classes {
        if !name.ends_with(suffix) {
            continue;
        }
        let mut words = split_words(name);
        if words.len() < 2 {
            continue;
        }
        words.pop();
        index.entry(match_key(&words).to_vec()).or_default().push(Candidate {
            name,
            root_protocol: info.root_protocol,
            words,
        });
    }
    index
}

pub(super) fn best_match(words: &[String], domain_len: usize, candidates: &Candidates<'_>) -> Option<(String, Tier)> {
    candidates
        .get(match_key(words))?
        .iter()
        .filter_map(|candidate| {
            let tier = if candidate.root_protocol && candidate.words.as_slice() == &words[domain_len..] {
                Tier::DomainStripped
            } else {
                tier_for(&candidate.words, words, false)
                    .or_else(|| tier_for(&candidate.words, words, true))?
            };
            Some((
                tier,
                candidate.root_protocol,
                candidate.words.len(),
                std::cmp::Reverse(candidate.name),
            ))
        })
        .max()
        .map(|(tier, _, _, std::cmp::Reverse(name))| (name.to_owned(), tier))
}

pub(super) fn response_envelope(class: &str, classes: &BTreeMap<String, ClassInfo>) -> &'static str {
    let mut cursor = Some(class);
    for _ in 0..6 {
        let Some(name) = cursor else { break };
        match name {
            "PlayerDeltaResponse" => return "delta",
            "PlayerInitResponse" => return "init",
            _ => {}
        }
        cursor = classes.get(name).and_then(|info| info.base.as_deref());
    }
    "plain"
}

pub(super) fn resolved_fields(class: &str, classes: &BTreeMap<String, ClassInfo>) -> Vec<FieldInfo> {
    let mut chain: Vec<&[FieldInfo]> = Vec::with_capacity(6);
    let mut cursor = Some(class);
    for _ in 0..6 {
        let Some(name) = cursor else { break };
        let Some(info) = classes.get(name) else {
            break;
        };
        chain.push(&info.fields);
        cursor = info.base.as_deref();
    }
    let mut out: Vec<FieldInfo> = Vec::new();
    for fields in chain.into_iter().rev() {
        for field in fields {
            if !out.iter().any(|existing| existing.name == field.name) {
                out.push(field.clone());
            }
        }
    }
    out
}
