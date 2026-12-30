use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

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
    entries: Vec<Entry>,
    index: OnceLock<Index>,
}

struct Index {
    docs: Vec<DocIndex>,
    frequency: HashMap<String, usize>,
    absent: Vec<AbsentIndex>,
    mention_phrases: Vec<MentionPhrase>,
    mention_by_first: HashMap<String, Vec<usize>>,
    empty_mentions: Vec<usize>,
    by_lower_name: HashMap<String, Vec<usize>>,
    exact_posting: HashMap<String, Vec<usize>>,
    phrase_first_posting: HashMap<String, Vec<usize>>,
    prefix3_posting: HashMap<[u8; 3], Vec<usize>>,
    prefix2_reverse: HashMap<[u8; 2], Vec<usize>>,
}

struct DocIndex {
    words: WordSet,
    name: TextIndex,
    one_line: TextIndex,
    phrases: Vec<KeywordPhrase>,
    bonus: f64,
}

struct AbsentIndex {
    phrases: Vec<Vec<String>>,
}

struct MentionPhrase {
    words: Vec<String>,
    term: Option<usize>,
}

struct WordSet(Vec<String>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Match {
    None,
    Prefix,
    Exact,
}

struct TextIndex {
    words: WordSet,
    padded_raw: String,
}

struct KeywordPhrase {
    joined: String,
    padded: Option<String>,
    kind: KeywordKind,
}

enum KeywordKind {
    Single(TextIndex),
    Multi(Vec<PhraseTerm>),
}

struct PhraseTerm {
    word: String,
    stemmed: String,
    double_stemmed: String,
}

struct Query {
    raw_words: Vec<String>,
    whole: String,
    padded_whole: String,
    kept: String,
    padded_kept: String,
    terms: Vec<QueryTerm>,
    asked: WordSet,
}

struct QueryTerm {
    word: String,
    stemmed: String,
    idf: f64,
}

impl WordSet {
    fn from_parts(parts: &[String]) -> Self {
        let mut found = Vec::with_capacity(parts.len() * 4 + 1);
        for word in parts {
            found.push(stem(word));
            found.push(word.clone());
        }
        for pair in parts.windows(2) {
            let mut combined = String::with_capacity(pair[0].len() + pair[1].len());
            combined.push_str(&pair[0]);
            combined.push_str(&pair[1]);
            found.push(stem(&combined));
            found.push(combined);
        }
        if parts.len() > 1 {
            found.push(parts.concat());
        }
        Self::from_vec(found)
    }

    fn from_vec(mut words: Vec<String>) -> Self {
        words.sort_unstable();
        words.dedup();
        Self(words)
    }

    fn lookup(&self, key: &str) -> Match {
        match self.0.binary_search_by(|other| other.as_str().cmp(key)) {
            Ok(_) => Match::Exact,
            Err(pos) if self.0.get(pos).is_some_and(|other| other.starts_with(key)) => Match::Prefix,
            Err(_) => Match::None,
        }
    }
}

impl TextIndex {
    fn from_parts(parts: &[String]) -> Self {
        Self { words: WordSet::from_parts(parts), padded_raw: padded_join(parts) }
    }
}

impl Query {
    fn new(raw_words: Vec<String>, frequency: &HashMap<String, usize>, doc_count: usize) -> Self {
        let whole = raw_words.join(" ");
        let padded_whole = padded_join(&raw_words);
        let query_words = filter_stop(&raw_words);
        let kept = query_words.join(" ");
        let padded_kept = padded_join(&query_words);
        let docs = doc_count as f64;
        let mut asked = Vec::with_capacity(query_words.len() * 2);
        let terms: Vec<QueryTerm> = query_words
            .into_iter()
            .map(|word| {
                let stemmed = stem(&word);
                let seen = frequency.get(&stemmed).copied().unwrap_or(0);
                let idf = (docs / (1 + seen) as f64).ln();
                asked.push(word.clone());
                asked.push(stemmed.clone());
                QueryTerm { word, stemmed, idf }
            })
            .collect();
        Self { raw_words, whole, padded_whole, kept, padded_kept, terms, asked: WordSet::from_vec(asked) }
    }
}

impl Index {
    fn build(entries: &[Entry], terms: &[Term], absent_items: &[Absent]) -> Self {
        let mut frequency: HashMap<String, usize> = HashMap::new();
        let mut docs = Vec::with_capacity(entries.len());
        let mut named_mentions = Vec::new();
        let mut by_lower_name: HashMap<String, Vec<usize>> = HashMap::with_capacity(entries.len());
        let mut exact_posting: HashMap<String, Vec<usize>> = HashMap::new();
        let mut phrase_first_posting: HashMap<String, Vec<usize>> = HashMap::new();
        let mut prefix3_posting: HashMap<[u8; 3], Vec<usize>> = HashMap::new();
        let mut prefix2_reverse: HashMap<[u8; 2], Vec<usize>> = HashMap::new();

        for (doc_index, entry) in entries.iter().enumerate() {
            by_lower_name.entry(entry.name.to_ascii_lowercase()).or_default().push(doc_index);
            let entry_name_parts = raw(&entry.name);
            let name_index = match entry.name.split_once(':') {
                Some((_, short)) => TextIndex::from_parts(&raw(short)),
                None => TextIndex::from_parts(&entry_name_parts),
            };
            let one_line_parts = raw(&entry.one_line);
            let one_line_index = TextIndex::from_parts(&one_line_parts);

            let mut doc_stems = Vec::new();
            let mut doc_words = WordSet::from_parts(&entry_name_parts).0;
            doc_words.extend(one_line_index.words.0.iter().cloned());
            for word in entry_name_parts.iter().chain(&one_line_parts) {
                doc_stems.push(stem(word));
            }
            if entry_name_parts.len() > 1 {
                named_mentions.push(MentionPhrase { words: entry_name_parts, term: None });
            }

            let mut phrases = Vec::with_capacity(entry.plain.len() + entry.technical.len());
            for phrase in entry.plain.iter().chain(&entry.technical) {
                let parts = raw(phrase);
                if parts.is_empty() {
                    continue;
                }
                push_posting(&mut phrase_first_posting, &parts[0], doc_index);
                for word in &parts {
                    doc_stems.push(stem(word));
                }
                let joined = parts.join(" ");
                let padded = (parts.len() > 1).then(|| format!(" {joined} "));
                let phrase_terms = filter_stop(&parts);
                if phrase_terms.len() <= 1 {
                    let target = TextIndex::from_parts(&parts);
                    doc_words.extend(target.words.0.iter().cloned());
                    phrases.push(KeywordPhrase { joined, padded, kind: KeywordKind::Single(target) });
                } else {
                    doc_words.extend(WordSet::from_parts(&parts).0);
                    let compiled: Vec<PhraseTerm> = phrase_terms
                        .into_iter()
                        .map(|word| {
                            let stemmed = stem(&word);
                            let double_stemmed = stem(&stemmed);
                            push_posting(&mut exact_posting, &word, doc_index);
                            push_posting(&mut exact_posting, &stemmed, doc_index);
                            push_posting(&mut exact_posting, &double_stemmed, doc_index);
                            push_prefix3(&mut prefix3_posting, &word, doc_index);
                            push_prefix3(&mut prefix3_posting, &stemmed, doc_index);
                            push_prefix3(&mut prefix3_posting, &double_stemmed, doc_index);
                            if word.len() >= 3 && stemmed.len() == 2 {
                                push_prefix2(&mut prefix2_reverse, &stemmed, doc_index);
                            }
                            if stemmed.len() >= 3 && double_stemmed.len() == 2 {
                                push_prefix2(&mut prefix2_reverse, &double_stemmed, doc_index);
                            }
                            PhraseTerm { word, stemmed, double_stemmed }
                        })
                        .collect();
                    phrases.push(KeywordPhrase { joined, padded, kind: KeywordKind::Multi(compiled) });
                }
            }

            doc_stems.sort_unstable();
            doc_stems.dedup();
            for word in doc_stems {
                *frequency.entry(word).or_insert(0) += 1;
            }

            let words = WordSet::from_vec(doc_words);
            for word in words.0.iter().chain(&name_index.words.0) {
                push_posting(&mut exact_posting, word, doc_index);
                push_prefix3(&mut prefix3_posting, word, doc_index);
            }

            docs.push(DocIndex {
                words,
                name: name_index,
                one_line: one_line_index,
                phrases,
                bonus: bonus(&entry.kind),
            });
        }

        let absent: Vec<AbsentIndex> = absent_items
            .iter()
            .map(|item| AbsentIndex {
                phrases: item
                    .plain
                    .iter()
                    .chain(&item.technical)
                    .map(|phrase| said(phrase))
                    .filter(|words| !words.is_empty())
                    .collect(),
            })
            .collect();

        let mut mention_phrases: Vec<MentionPhrase> = terms
            .iter()
            .enumerate()
            .flat_map(|(term_index, term)| {
                [&term.term]
                    .into_iter()
                    .chain(&term.aliases)
                    .map(move |phrase| MentionPhrase { words: raw(phrase), term: Some(term_index) })
            })
            .chain(named_mentions)
            .collect();
        mention_phrases.sort_by_key(|phrase| {
            let chars: usize = phrase.words.iter().map(String::len).sum();
            (Reverse((phrase.words.len(), chars)), phrase.term.is_none(), phrase.term.map(|i| terms[i].term.as_str()))
        });
        let mut mention_by_first: HashMap<String, Vec<usize>> = HashMap::new();
        let mut empty_mentions = Vec::new();
        for (phrase_index, phrase) in mention_phrases.iter().enumerate() {
            match phrase.words.first() {
                Some(first) => mention_by_first.entry(first.clone()).or_default().push(phrase_index),
                None => empty_mentions.push(phrase_index),
            }
        }

        Self {
            docs,
            frequency,
            absent,
            mention_phrases,
            mention_by_first,
            empty_mentions,
            by_lower_name,
            exact_posting,
            phrase_first_posting,
            prefix3_posting,
            prefix2_reverse,
        }
    }
}

impl Finder {
    pub fn load() -> Result<Self, String> {
        Ok(Self::new(catalogue::load()?, catalogue::glossary()?, catalogue::absent()?))
    }

    pub fn new(entries: Vec<Entry>, terms: Vec<Term>, absent: Vec<Absent>) -> Self {
        let entries = entries.into_iter().filter(|entry| entry.hidden.is_none()).collect();
        Self { terms, absent, entries, index: OnceLock::new() }
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    fn index(&self) -> &Index {
        self.index.get_or_init(|| Index::build(&self.entries, &self.terms, &self.absent))
    }

    pub fn find(&self, need: &str, kind: Option<&str>, limit: usize) -> Answer<'_> {
        let index = self.index();
        let raw_need = raw(need);
        let terms = self.mentioned(index, &raw_need);
        let unsupported = self.missing(index, &raw_need);
        if !unsupported.is_empty() {
            return Answer { terms, matches: Vec::new(), unsupported };
        }
        let query = Query::new(raw_need, &index.frequency, self.entries.len());
        let targets: HashSet<&str> = terms.iter().flat_map(|term| &term.points_to).map(String::as_str).collect();
        let asked = need.trim();
        let candidates = self.candidates(index, asked, &query, &targets);
        let mut scored: Vec<(u8, i64, &Entry)> = candidates
            .into_iter()
            .filter_map(|doc_index| {
                let entry = &self.entries[doc_index];
                if kind.is_some_and(|wanted| entry.kind != wanted) {
                    return None;
                }
                let boost = if targets.contains(entry.name.as_str()) { BOOST } else { 0 };
                let score = score_doc(&query, &index.docs[doc_index]) + boost;
                let exact = exactness(asked, &entry.name);
                (exact > 0 || score >= 3).then_some((exact, score, entry))
            })
            .collect();
        scored.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)).then_with(|| a.2.name.cmp(&b.2.name)));
        Answer { terms, matches: scored.into_iter().take(limit).map(|(_, _, entry)| entry).collect(), unsupported }
    }

    fn candidates(&self, index: &Index, asked: &str, query: &Query, targets: &HashSet<&str>) -> Vec<usize> {
        if query.terms.iter().any(|term| term.word.len() >= 3 && term.stemmed.len() < 3) {
            return (0..self.entries.len()).collect();
        }
        let mut ids = Vec::new();
        let lower_asked = asked.to_ascii_lowercase();
        if let Some(list) = index.by_lower_name.get(&lower_asked) {
            ids.extend_from_slice(list);
        }
        for target in targets {
            let lower_target = target.to_ascii_lowercase();
            if let Some(list) = index.by_lower_name.get(&lower_target) {
                ids.extend_from_slice(list);
            }
        }
        for word in &query.raw_words {
            if let Some(list) = index.phrase_first_posting.get(word.as_str()) {
                ids.extend_from_slice(list);
            }
        }
        for word in &query.asked.0 {
            if let Some(list) = index.exact_posting.get(word.as_str()) {
                ids.extend_from_slice(list);
            }
            if let &[a, b, c, ..] = word.as_bytes()
                && let Some(list) = index.prefix3_posting.get(&[a, b, c])
            {
                ids.extend_from_slice(list);
            }
            if let &[a, b, ..] = word.as_bytes()
                && let Some(list) = index.prefix2_reverse.get(&[a, b])
            {
                ids.extend_from_slice(list);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    fn missing(&self, index: &Index, raw_need: &[String]) -> Vec<&Absent> {
        let asked: Vec<String> =
            raw_need.iter().filter(|word| !DETERMINERS.contains(&word.as_str())).map(|word| stem(word)).collect();
        self.absent
            .iter()
            .zip(&index.absent)
            .filter(|(_, indexed)| {
                indexed.phrases.iter().any(|words| asked.windows(words.len()).any(|run| run == words.as_slice()))
            })
            .map(|(absent, _)| absent)
            .collect()
    }

    fn mentioned(&self, index: &Index, asked: &[String]) -> Vec<&Term> {
        let mut candidate_ids = index.empty_mentions.clone();
        for word in asked {
            if let Some(ids) = index.mention_by_first.get(word.as_str()) {
                candidate_ids.extend_from_slice(ids);
            }
            if let Some(base) = word.strip_suffix('s')
                && let Some(ids) = index.mention_by_first.get(base)
            {
                candidate_ids.extend_from_slice(ids);
            }
        }
        candidate_ids.sort_unstable();
        candidate_ids.dedup();
        let mut taken = vec![false; asked.len()];
        let mut found: Vec<&Term> = Vec::new();
        for phrase_id in candidate_ids {
            let phrase = &index.mention_phrases[phrase_id];
            let words = &phrase.words;
            for start in 0..(asked.len() + 1).saturating_sub(words.len()) {
                let span = start..start + words.len();
                let same = asked[span.clone()].iter().zip(words).all(|(a, w)| matches_word(a, w));
                if !same || taken[span.clone()].contains(&true) {
                    continue;
                }
                taken[span].fill(true);
                if let Some(term) = phrase.term.map(|id| &self.terms[id])
                    && !found.contains(&term)
                {
                    found.push(term);
                }
            }
        }
        found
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

fn push_posting(map: &mut HashMap<String, Vec<usize>>, key: &str, doc_index: usize) {
    if let Some(list) = map.get_mut(key) {
        if list.last() != Some(&doc_index) {
            list.push(doc_index);
        }
    } else {
        map.insert(key.to_owned(), vec![doc_index]);
    }
}

fn push_prefix3(map: &mut HashMap<[u8; 3], Vec<usize>>, word: &str, doc_index: usize) {
    if let &[a, b, c, ..] = word.as_bytes() {
        let list = map.entry([a, b, c]).or_default();
        if list.last() != Some(&doc_index) {
            list.push(doc_index);
        }
    }
}

fn push_prefix2(map: &mut HashMap<[u8; 2], Vec<usize>>, word: &str, doc_index: usize) {
    if let &[a, b, ..] = word.as_bytes() {
        let list = map.entry([a, b]).or_default();
        if list.last() != Some(&doc_index) {
            list.push(doc_index);
        }
    }
}

fn matches_word(asked: &str, phrase_word: &str) -> bool {
    asked == phrase_word || asked.strip_suffix('s') == Some(phrase_word)
}

fn padded_join(parts: &[String]) -> String {
    let total: usize = parts.iter().map(String::len).sum::<usize>() + parts.len().saturating_sub(1) + 2;
    let mut out = String::with_capacity(total);
    out.push(' ');
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(part);
    }
    out.push(' ');
    out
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
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut previous = ' ';
    for c in text.chars() {
        if c.is_ascii_uppercase()
            && (previous.is_ascii_lowercase() || previous.is_ascii_digit())
            && !current.is_empty()
        {
            tokens.push(std::mem::take(&mut current));
        }
        if c.is_ascii_alphanumeric() {
            current.push(c.to_ascii_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
        previous = c;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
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

fn filter_stop(all: &[String]) -> Vec<String> {
    let kept: Vec<String> = all.iter().filter(|word| !STOP.contains(&word.as_str())).cloned().collect();
    if kept.is_empty() { all.to_vec() } else { kept }
}

fn token(word: &str, stemmed: &str, within: &WordSet, weight: f64) -> f64 {
    let first = within.lookup(word);
    if first == Match::Exact {
        return weight;
    }
    let second = if stemmed == word { Match::None } else { within.lookup(stemmed) };
    if second == Match::Exact {
        return weight;
    }
    if word.len() >= 3 && (first == Match::Prefix || second == Match::Prefix) {
        weight / 2.0
    } else {
        0.0
    }
}

fn score_text(query: &Query, target: &TextIndex, weight: f64) -> f64 {
    let mut score: f64 = query.terms.iter().map(|term| token(&term.word, &term.stemmed, &target.words, weight)).sum();
    if query.terms.len() > 1 && target.padded_raw.contains(&query.padded_kept) {
        score += weight * 2.0;
    }
    score
}

fn score_keywords(query: &Query, phrases: &[KeywordPhrase]) -> f64 {
    let multi_raw = query.raw_words.len() > 1;
    let mut best: f64 = 0.0;
    for phrase in phrases {
        if phrase.joined == query.whole || phrase.joined == query.kept {
            return 24.0;
        }
        if multi_raw
            && let Some(padded) = &phrase.padded
            && query.padded_whole.contains(padded.as_str())
        {
            best = best.max(20.0);
            continue;
        }
        match &phrase.kind {
            KeywordKind::Single(target) => {
                best = best.max(score_text(query, target, 8.0));
            }
            KeywordKind::Multi(terms) => {
                let matched = terms
                    .iter()
                    .filter(|term| {
                        token(&term.word, &term.stemmed, &query.asked, 1.0) > 0.0
                            || token(&term.stemmed, &term.double_stemmed, &query.asked, 1.0) > 0.0
                    })
                    .count();
                if matched == terms.len() {
                    best = best.max(18.0);
                } else if matched >= 2 {
                    best = best.max(matched as f64 * 6.0);
                }
            }
        }
    }
    best
}

fn score_doc(query: &Query, doc: &DocIndex) -> i64 {
    let cover: f64 = query
        .terms
        .iter()
        .map(|term| token(&term.word, &term.stemmed, &doc.words, 1.0) * term.idf)
        .sum();
    let total = cover * 3.0
        + score_keywords(query, &doc.phrases)
        + score_text(query, &doc.name, 10.0)
        + score_text(query, &doc.one_line, 2.0);
    if total <= 0.0 {
        return 0;
    }
    (total + doc.bonus).round() as i64
}
