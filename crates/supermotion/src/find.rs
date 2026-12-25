use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::catalogue::{self, Absent, Entry, Term};

const BOOST: i64 = 1000;

const DETERMINERS: &[&str] = &["a", "an", "the", "my", "our", "your", "this", "that", "some"];

const STOP: &[&str] = &[
    "a", "an", "and", "add", "build", "create", "for", "get", "how", "i", "in", "into", "like", "make", "my", "need",
    "of", "on", "or", "some", "the", "to", "video", "want", "with", "effect", "scene",
];

pub struct Answer<'a> {
    pub terms: Vec<&'a Term>,
    pub matches: Vec<&'a Entry>,
    pub unsupported: Vec<&'a Absent>,
}

pub struct Finder {
    terms: Vec<Term>,
    absent: Vec<Absent>,
    docs: Vec<Doc>,
    frequency: BTreeMap<String, usize>,
}

struct Doc {
    entry: Entry,
    words: BTreeSet<String>,
}

impl Finder {
    pub fn load() -> Result<Self, String> {
        Ok(Self::new(catalogue::load()?, catalogue::glossary()?, catalogue::absent()?))
    }

    pub fn new(entries: Vec<Entry>, terms: Vec<Term>, absent: Vec<Absent>) -> Self {
        let mut frequency = BTreeMap::new();
        let docs: Vec<Doc> = entries
            .into_iter()
            .filter(|entry| entry.hidden.is_none())
            .map(|entry| {
                let texts = [&entry.name, &entry.one_line].into_iter().chain(&entry.plain).chain(&entry.technical);
                let stems: BTreeSet<String> =
                    texts.clone().flat_map(|text| raw(text)).map(|word| stem(&word)).collect();
                for word in stems {
                    *frequency.entry(word).or_insert(0) += 1;
                }
                let words = texts.flat_map(|text| words(text)).collect();
                Doc { entry, words }
            })
            .collect();
        Self { terms, absent, docs, frequency }
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.docs.iter().map(|doc| &doc.entry)
    }

    pub fn find(&self, need: &str, kind: Option<&str>, limit: usize) -> Answer<'_> {
        let query = query(need);
        let terms = self.mentioned(need);
        let unsupported = self.missing(need);
        if !unsupported.is_empty() {
            return Answer { terms, matches: Vec::new(), unsupported };
        }
        let targets: BTreeSet<&str> = terms.iter().flat_map(|term| &term.points_to).map(String::as_str).collect();
        let asked = need.trim();
        let mut scored: Vec<(u8, i64, &Entry)> = self
            .docs
            .iter()
            .filter(|doc| kind.is_none_or(|kind| doc.entry.kind == kind))
            .filter_map(|doc| {
                let boost = if targets.contains(doc.entry.name.as_str()) { BOOST } else { 0 };
                let score = self.score(need, &query, doc) + boost;
                let exact = exactness(asked, &doc.entry.name);
                (exact > 0 || score >= 3).then_some((exact, score, &doc.entry))
            })
            .collect();
        scored.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)).then_with(|| a.2.name.cmp(&b.2.name)));
        Answer { terms, matches: scored.into_iter().take(limit).map(|(_, _, entry)| entry).collect(), unsupported }
    }

    fn missing(&self, need: &str) -> Vec<&Absent> {
        let asked = said(need);
        self.absent
            .iter()
            .filter(|absent| {
                absent.plain.iter().chain(&absent.technical).any(|phrase| {
                    let words = said(phrase);
                    !words.is_empty() && asked.windows(words.len()).any(|run| run == words)
                })
            })
            .collect()
    }

    fn mentioned(&self, need: &str) -> Vec<&Term> {
        let asked = raw(need);
        let named =
            self.docs.iter().map(|doc| raw(&doc.entry.name)).filter(|words| words.len() > 1).map(|words| (words, None));
        let mut phrases: Vec<(Vec<String>, Option<&Term>)> = self
            .terms
            .iter()
            .flat_map(|term| [&term.term].into_iter().chain(&term.aliases).map(move |phrase| (raw(phrase), Some(term))))
            .chain(named)
            .collect();
        phrases.sort_by_key(|(words, term)| {
            (Reverse((words.len(), words.concat().len())), term.is_none(), term.map(|term| &term.term))
        });
        let mut taken = vec![false; asked.len()];
        let mut found: Vec<&Term> = Vec::new();
        for (words, term) in phrases {
            for start in 0..(asked.len() + 1).saturating_sub(words.len()) {
                let span = start..start + words.len();
                let same = asked[span.clone()].iter().zip(&words).all(|(a, w)| a == w || *a == format!("{w}s"));
                if !same || taken[span.clone()].contains(&true) {
                    continue;
                }
                taken[span].fill(true);
                if let Some(term) = term
                    && !found.contains(&term)
                {
                    found.push(term);
                }
            }
        }
        found
    }

    fn score(&self, need: &str, query: &[String], doc: &Doc) -> i64 {
        let entry = &doc.entry;
        let cover: f64 = query
            .iter()
            .map(|word| {
                let seen = self.frequency.get(&stem(word)).copied().unwrap_or(0);
                token(word, &doc.words, 1.0) * (self.docs.len() as f64 / (1 + seen) as f64).ln()
            })
            .sum();
        let name = entry.name.split_once(':').map_or(entry.name.as_str(), |(_, name)| name);
        let total =
            cover * 3.0 + keywords(need, query, entry) + text(query, name, 10.0) + text(query, &entry.one_line, 2.0);
        if total <= 0.0 {
            return 0;
        }
        (total + bonus(&entry.kind)).round() as i64
    }
}

pub(crate) fn report(answers: &[(&String, Answer<'_>)]) -> Value {
    let results: Vec<_> = answers
        .iter()
        .map(|(need, answer)| {
            let matches: Vec<_> = answer
                .matches
                .iter()
                .map(|entry| {
                    json!({
                        "name": entry.name,
                        "kind": entry.kind,
                        "one_line": entry.one_line,
                        "example": entry.example,
                        "related": entry.related,
                    })
                })
                .collect();
            let terms: Vec<_> =
                answer.terms.iter().map(|term| json!({ "term": term.term, "line": term.line })).collect();
            let unsupported: Vec<_> = answer
                .unsupported
                .iter()
                .map(|absent| json!({ "absent": absent.absent, "nearest": absent.nearest, "note": absent.note }))
                .collect();
            json!({ "need": need, "terms": terms, "matches": matches, "unsupported": unsupported })
        })
        .collect();
    json!({ "type": "find", "results": results })
}

fn exactness(asked: &str, name: &str) -> u8 {
    if asked == name { 2 } else { u8::from(asked.eq_ignore_ascii_case(name)) }
}

pub fn stems(text: &str) -> Vec<String> {
    raw(text).iter().map(|word| stem(word)).collect()
}

fn said(text: &str) -> Vec<String> {
    raw(text).iter().filter(|word| !DETERMINERS.contains(&word.as_str())).map(|word| stem(word)).collect()
}

fn bonus(kind: &str) -> f64 {
    match kind {
        "component" | "function" | "recipe" => 3.0,
        "effect" | "transition" | "setting" => 2.0,
        "template" | "cli" => 1.0,
        _ => 0.0,
    }
}

fn raw(text: &str) -> Vec<String> {
    let mut spaced = String::new();
    let mut previous = ' ';
    for c in text.chars() {
        if c.is_ascii_uppercase() && (previous.is_ascii_lowercase() || previous.is_ascii_digit()) {
            spaced.push(' ');
        }
        spaced.push(c.to_ascii_lowercase());
        previous = c;
    }
    spaced.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_owned).collect()
}

fn stem(word: &str) -> String {
    let length = word.len();
    let cut = |count: usize| word[..length - count].to_owned();
    if length <= 3 {
        word.to_owned()
    } else if length > 4 && word.ends_with("ies") {
        cut(3) + "y"
    } else if ["ses", "xes", "zes", "ches", "shes"].iter().any(|end| word.ends_with(end)) {
        cut(2)
    } else if length > 5 && word.ends_with("ing") {
        cut(3)
    } else if word.ends_with('s') && !word.ends_with("ss") {
        cut(1)
    } else {
        word.to_owned()
    }
}

fn words(text: &str) -> BTreeSet<String> {
    let parts = raw(text);
    let mut found = BTreeSet::new();
    let pairs = parts.windows(2).map(|pair| pair.concat());
    for word in parts.iter().cloned().chain(pairs) {
        found.insert(stem(&word));
        found.insert(word);
    }
    if parts.len() > 1 {
        found.insert(parts.concat());
    }
    found
}

fn query(need: &str) -> Vec<String> {
    let all = raw(need);
    let kept: Vec<String> = all.iter().filter(|word| !STOP.contains(&word.as_str())).cloned().collect();
    if kept.is_empty() { all } else { kept }
}

fn token(word: &str, within: &BTreeSet<String>, weight: f64) -> f64 {
    let stemmed = stem(word);
    if within.contains(word) || within.contains(&stemmed) {
        weight
    } else if word.len() >= 3 && within.iter().any(|other| other.starts_with(word) || other.starts_with(&stemmed)) {
        weight / 2.0
    } else {
        0.0
    }
}

fn text(query: &[String], against: &str, weight: f64) -> f64 {
    let found = words(against);
    let mut score: f64 = query.iter().map(|word| token(word, &found, weight)).sum();
    if query.len() > 1 && format!(" {} ", raw(against).join(" ")).contains(&format!(" {} ", query.join(" "))) {
        score += weight * 2.0;
    }
    score
}

fn keywords(need: &str, words_asked: &[String], entry: &Entry) -> f64 {
    let whole = raw(need).join(" ");
    let kept = words_asked.join(" ");
    let asked: BTreeSet<String> = words_asked.iter().flat_map(|word| [word.clone(), stem(word)]).collect();
    let mut best: f64 = 0.0;
    for phrase in entry.plain.iter().chain(&entry.technical) {
        let joined = raw(phrase).join(" ");
        if joined.is_empty() {
            continue;
        }
        if joined == whole || joined == kept {
            return 24.0;
        }
        if joined.contains(' ') && format!(" {whole} ").contains(&format!(" {joined} ")) {
            best = best.max(20.0);
            continue;
        }
        let terms = query(phrase);
        if terms.len() <= 1 {
            best = best.max(text(words_asked, phrase, 8.0));
            continue;
        }
        let matched =
            terms.iter().filter(|term| token(term, &asked, 1.0) > 0.0 || token(&stem(term), &asked, 1.0) > 0.0).count();
        if matched == terms.len() {
            best = best.max(18.0);
        } else if matched >= 2 {
            best = best.max(matched as f64 * 6.0);
        }
    }
    best
}
