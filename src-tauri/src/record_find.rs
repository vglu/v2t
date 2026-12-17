//! Card 155: the rule of "find and replace", the same as the preview in the
//! window (`src/lib/record/findReplace.ts`, which states it in full). Both run
//! the cases of `src/lib/record/findReplaceCases.json`.
//!
//! The search text is literal, matches are taken from left to right without
//! overlap, and "whole word" is decided by letters (`\p{L}`), not by `\b`: a
//! hyphen between two word characters belongs to the word.

use regex::{Regex, RegexBuilder};

/// A letter, a digit, a mark or "_".
const WORD: &str = r"^[\p{L}\p{N}\p{M}_]$";
const HYPHENS: [char; 3] = ['-', '\u{2010}', '\u{2011}'];

pub(crate) struct Finder {
    re: Regex,
    word: Regex,
    whole_word: bool,
    leading: bool,
    trailing: bool,
}

impl Finder {
    /// `None` for an empty search: it finds nothing.
    pub(crate) fn new(find: &str, case_sensitive: bool, whole_word: bool) -> Option<Finder> {
        if find.is_empty() {
            return None;
        }
        let re = RegexBuilder::new(&regex::escape(find))
            .case_insensitive(!case_sensitive)
            .build()
            .ok()?;
        let word = Regex::new(WORD).expect("the word class is valid");
        let is_word = |c: Option<char>| c.is_some_and(|c| word.is_match(c.encode_utf8(&mut [0; 4])));
        let leading = is_word(find.chars().next());
        let trailing = is_word(find.chars().next_back());
        Some(Finder { re, word, whole_word, leading, trailing })
    }

    fn is_word(&self, c: Option<char>) -> bool {
        c.is_some_and(|c| self.word.is_match(c.encode_utf8(&mut [0; 4])))
    }

    fn fits(&self, text: &str, from: usize, to: usize) -> bool {
        if !self.whole_word {
            return true;
        }
        if self.leading {
            let mut before = text[..from].chars().rev();
            let near = before.next();
            if self.is_word(near) {
                return false;
            }
            if near.is_some_and(|c| HYPHENS.contains(&c)) && self.is_word(before.next()) {
                return false;
            }
        }
        if self.trailing {
            let mut after = text[to..].chars();
            let near = after.next();
            if self.is_word(near) {
                return false;
            }
            if near.is_some_and(|c| HYPHENS.contains(&c)) && self.is_word(after.next()) {
                return false;
            }
        }
        true
    }

    /// `text` with every match given `with`, and the number of matches.
    pub(crate) fn replace(&self, text: &str, with: &str) -> (String, usize) {
        let mut out = String::with_capacity(text.len());
        let (mut done, mut at, mut count) = (0, 0, 0);
        while let Some(found) = self.re.find_at(text, at) {
            let (from, to) = (found.start(), found.end());
            if self.fits(text, from, to) {
                out.push_str(&text[done..from]);
                out.push_str(with);
                done = to;
                at = to;
                count += 1;
            } else {
                // Skipped by one character: a later, overlapping match is still found.
                at = from + text[from..].chars().next().map_or(1, char::len_utf8);
            }
            if at >= text.len() {
                break;
            }
        }
        out.push_str(&text[done..]);
        (out, count)
    }
}

#[cfg(test)]
mod tests {
    use super::Finder;
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        name: String,
        text: String,
        find: String,
        replace: String,
        case_sensitive: bool,
        whole_word: bool,
        result: String,
        count: usize,
    }

    /// The window runs the same cases through `findReplace.ts`.
    #[test]
    fn the_cases_shared_with_the_preview_of_the_window() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../src/lib/record/findReplaceCases.json")).unwrap();
        assert!(cases.len() > 15);
        for c in cases {
            let got = match Finder::new(&c.find, c.case_sensitive, c.whole_word) {
                Some(finder) => finder.replace(&c.text, &c.replace),
                None => (c.text.clone(), 0),
            };
            assert_eq!(got, (c.result.clone(), c.count), "{}", c.name);
        }
    }

    #[test]
    fn a_search_that_is_not_a_pattern_is_not_one() {
        let finder = Finder::new("(a+", true, false).unwrap();
        assert_eq!(finder.replace("x (a+ y", "!"), ("x ! y".to_string(), 1));
    }
}
