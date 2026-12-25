use std::cmp::Reverse;

pub(crate) fn nearest<'a>(input: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let typed = input.to_lowercase();
    let allowed = (typed.chars().count() / 4).max(1);
    let mut typo: Option<(usize, &str)> = None;
    let mut part: Option<&str> = None;
    for name in known {
        let lower = name.to_lowercase();
        let distance = edit_distance(&typed, &lower);
        if distance <= allowed && typo.is_none_or(|(best, _)| distance < best) {
            typo = Some((distance, name));
        }
        let inside = lower.chars().count() >= SHORTEST_PART && (typed.starts_with(&lower) || typed.ends_with(&lower));
        if inside && part.is_none_or(|best| name.len() > best.len()) {
            part = Some(name);
        }
    }
    typo.map(|(_, name)| name).or(part)
}

pub(crate) fn closest<'a>(input: &str, known: impl IntoIterator<Item = &'a str>, count: usize) -> Vec<&'a str> {
    let typed = input.to_lowercase();
    let allowed = (typed.chars().count() / 4).max(1);
    let typed_words: Vec<&str> = words(&typed).collect();
    let mut ranked: Vec<(Closeness, usize, &str)> = known
        .into_iter()
        .filter_map(|name| {
            let lower = name.to_lowercase();
            let distance = edit_distance(&typed, &lower);
            let shared = words(&lower).filter(|word| typed_words.contains(word)).count();
            let closeness = if distance <= allowed {
                Closeness::Typo
            } else if shared > 0 {
                Closeness::SharedWords(Reverse(shared))
            } else {
                return None;
            };
            Some((closeness, distance, name))
        })
        .collect();
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, _, name)| name).take(count).collect()
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Closeness {
    Typo,
    SharedWords(Reverse<usize>),
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty())
}

pub(crate) fn search_hint<'a>(asked: &str, known: impl IntoIterator<Item = &'a str>) -> String {
    let near = nearest(asked, known).map_or_else(String::new, |name| format!("nearest: {name}; "));
    format!("{near}run supermotion find \"{asked}\"")
}

const SHORTEST_PART: usize = 4;

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut before = vec![0; b.len() + 1];
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut row = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        row[0] = i;
        for j in 1..=b.len() {
            let kept = previous[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            row[j] = kept.min(previous[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut row);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROPS: [&str; 5] = ["name", "title", "side", "style", "theme"];

    #[test]
    fn a_swap_of_two_letters_is_one_edit() {
        assert_eq!(nearest("titel", PROPS), Some("title"));
    }

    #[test]
    fn a_name_inside_the_input_is_offered_when_no_typo_fits() {
        assert_eq!(nearest("subtitle", PROPS), Some("title"));
        assert_eq!(nearest("titleText", PROPS), Some("title"));
    }

    #[test]
    fn case_is_ignored_and_the_first_of_equals_wins() {
        assert_eq!(nearest("TITLE", PROPS), Some("title"));
        assert_eq!(nearest("sade", ["side", "safe"]), Some("side"));
    }

    #[test]
    fn the_closest_names_are_typos_first_and_then_names_that_share_words() {
        let known = ["arrow-up", "house", "arrow-big-up", "arrow-up-left", "arrow-us"];
        assert_eq!(closest("arrow-uo", known, 2), ["arrow-up", "arrow-us"]);
        assert_eq!(closest("big arrow", known, 2), ["arrow-big-up", "arrow-up"]);
        assert!(closest("zebra", known, 2).is_empty());
    }

    #[test]
    fn a_name_that_is_nothing_like_the_others_gets_no_suggestion() {
        assert_eq!(nearest("zzz", PROPS), None);
        assert_eq!(nearest("photo", ["to"]), None);
        assert_eq!(nearest("", PROPS), None);
    }
}
