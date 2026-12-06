//! Is this engine answering the question it was asked?
//!
//! One question, one test: a set of results that shares almost nothing with the query came from
//! an engine that answered something else, and must be dropped before ranking treats it as an
//! answer. `spec/off-query.md` is the written form of the test; this file is one implementation of
//! it, and the two are meant to be read together.
//!
//! It is deliberately abstemious — it abstains whenever it cannot judge, which is most of the time.
//! That is not timidity. A set test that fires on a thin set throws away a real answer, and the
//! case it would have caught is rarer than the case it would break.
//!
//! # Not the per-result test
//!
//! [`crate::score`] asks whether *one* result is about the query, and the decoy check uses that to
//! decide whether an engine should be asked again. That is a different question with a different
//! answer. This file previously applied the per-result test to whole sets and discarded ten real
//! Stack Overflow pages about a borrow-checker error, because none of them repeated the literal
//! query text.

use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub const OFF_QUERY_REASON: &str = "off_query";

/// Fewer results than this cannot be judged as a set.
pub const MIN_SET_SIZE: usize = 3;
/// A set fails when the share of its results touching the query is below this.
pub const MIN_RELEVANT_SHARE: f64 = 0.2;

/// A hit this close to the top keeps the whole set.
const TOP_RESULTS: usize = 3;
/// Only the head of a query is tokenised. A query pasted with a page body must not be judged on
/// the page.
const QUERY_CHARS: usize = 1024;
/// Below this length a token is never treated as a misspelling.
const TYPO_MIN_CHARS: usize = 5;
/// At or above this length a token may be two edits out.
const LONG_TOKEN_CHARS: usize = 9;
const LONG_TOKEN_EDITS: usize = 2;
/// A numeronym only expands when it contracts at least this many characters. Below it the form is
/// an ordinary abbreviation (`e2e`, `b2b`), not a contraction of a longer word.
const NUMERONYM_MIN_GAP: usize = 5;

/// Words that carry no evidence, in six languages, plus the parts every URL shares.
///
/// This is a chosen set, not a derived one: see `spec/off-query.md` § Not covered and
/// `PROVENANCE.md` for why no substitute list is used.
const STOPWORDS: &[&str] = &[
    // en
    "the", "of", "and", "or", "to", "in", "on", "for", "is", "are", "was", "be", "a", "an", "how",
    "what", "why", "when", "where", "who", "with", "by", "at", "as", "it", "this", "that", "from",
    "do", "does", "vs", "can", "could", "would", "should", "will", "you", "your", "me", "my", "we",
    "our", "if", "not", "tell", "please", "about", "which", "have", "has", "but",
    // URL parts: on every pasted URL and every result URL
    "http", "https", "www", "com", "org", "net", "io", // fr
    "le", "la", "les", "un", "une", "des", "du", "de", "et", "ou", "en", "au", "aux", "pour",
    "par", "sur", "dans", "avec", "est", "je", "il", "elle", "nous", "vous", "ce", "qui", "que",
    // es
    "el", "los", "las", "una", "del", "al", "y", "con", "por", "para", "como", "es", "lo", "se",
    "su", "mi", "yo", "cual", "donde", "cuando", // de
    "der", "die", "das", "den", "dem", "ein", "eine", "einen", "und", "oder", "mit", "von", "zu",
    "auf", "für", "im", "ist", "wie", "ich", "sie", "wir", "wo", // pt
    "os", "um", "uma", "da", "dos", "em", "no", "na", "nos", "nas", "eu", "ele", "ela", "onde",
    // it
    "gli", "di", "per", "tra", "fra", "nel", "della", "che", "come", "sono", "tu", "dove",
    // ru
    "и", "в", "во", "на", "с", "со", "по", "для", "как", "что", "не", "от", "к", "из", "у", "за",
    "о", "об", "это", "или", "а", "я", "мы", "вы", "он", "она", "они", "мой", "ли", "где",
];

/// The writing systems this test distinguishes.
///
/// A closed set rather than a name table: a token's script decides which matching rule applies to
/// it, so an unknown script is not a case to fall back on but a case that cannot occur.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Latin,
    Cyrillic,
    Greek,
    Arabic,
    Hebrew,
    Devanagari,
    Hangul,
    Lao,
    Khmer,
    Myanmar,
    Han,
    Kana,
    Thai,
}

impl Script {
    /// In this order. The first script a token shows is the one it is judged by, so a token mixing
    /// Latin and Cyrillic is Latin — which is what makes a Latin query against Cyrillic results
    /// judgeable at all.
    const ALL: [Script; 13] = [
        Script::Latin,
        Script::Cyrillic,
        Script::Greek,
        Script::Arabic,
        Script::Hebrew,
        Script::Devanagari,
        Script::Hangul,
        Script::Lao,
        Script::Khmer,
        Script::Myanmar,
        Script::Han,
        Script::Kana,
        Script::Thai,
    ];

    /// Written without word spaces, so a word cannot be delimited and characters are matched
    /// instead. Hangul is here because its particles attach to the word.
    const UNSPACED: [Script; 7] = [
        Script::Hangul,
        Script::Lao,
        Script::Khmer,
        Script::Myanmar,
        Script::Han,
        Script::Kana,
        Script::Thai,
    ];

    /// One or more regex character-class alternatives, without enclosing brackets, so these can be
    /// both a whole pattern and a member of a larger class.
    fn class(self) -> &'static str {
        match self {
            Script::Latin => r"\p{Script=Latin}",
            Script::Cyrillic => r"\p{Script=Cyrillic}",
            Script::Greek => r"\p{Script=Greek}",
            Script::Arabic => r"\p{Script=Arabic}",
            Script::Hebrew => r"\p{Script=Hebrew}",
            Script::Devanagari => r"\p{Script=Devanagari}",
            Script::Hangul => r"\p{Script=Hangul}",
            Script::Lao => r"\p{Script=Lao}",
            Script::Khmer => r"\p{Script=Khmer}",
            Script::Myanmar => r"\p{Script=Myanmar}",
            Script::Han => r"\p{Script=Han}",
            Script::Kana => r"\p{Script=Hiragana}\p{Script=Katakana}",
            Script::Thai => r"\p{Script=Thai}",
        }
    }

    /// Marks in these scripts are decoration: NFD then drop them.
    fn folds_marks(self) -> bool {
        matches!(self, Script::Latin | Script::Greek | Script::Cyrillic)
    }

    fn of(text: &str) -> Option<Script> {
        Script::ALL
            .into_iter()
            .find(|script| patterns().script(*script).is_match(text))
    }

    fn of_char(ch: char) -> Option<Script> {
        let mut buf = [0u8; 4];
        Script::of(ch.encode_utf8(&mut buf))
    }
}

/// Every regex this test needs, compiled once.
///
/// The script patterns are an array indexed by [`Script`], so the set of scripts and the set of
/// patterns are the same set by construction.
struct Patterns {
    scripts: [Regex; 13],
    unspaced: Regex,
    unspaced_run: Regex,
    split: Regex,
    symbol: Regex,
    short_latin: Regex,
    one_or_two_letters: Regex,
    numeronym: Regex,
    digit: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let unspaced_class =
            Script::UNSPACED
                .iter()
                .fold(String::from("["), |mut class, script| {
                    class.push_str(script.class());
                    class
                })
                + "ー]";
        Patterns {
            scripts: Script::ALL.map(|script| regex(script.class())),
            unspaced: regex(&unspaced_class),
            unspaced_run: regex(&format!(
                "{unspaced_class}+|[^{}]+",
                &unspaced_class[1..unspaced_class.len() - 1]
            )),
            split: regex(r"[^\p{L}\p{N}\p{M}ー]+"),
            // No lookbehind in this engine, so the `.net` half is checked against the preceding
            // character at the call site.
            symbol: regex(r"[a-z0-9]+(?:\+\+|#)|\.net\b"),
            short_latin: regex(r"^\p{Script=Latin}{1,3}$"),
            one_or_two_letters: regex(r"^\p{L}{1,2}$"),
            numeronym: regex(r"^([a-z])(\d+)([a-z])$"),
            digit: regex(r"\p{N}"),
        }
    })
}

impl Patterns {
    fn script(&self, script: Script) -> &Regex {
        &self.scripts[script as usize]
    }
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static pattern")
}

/// Fold case, `ß` and diacritics on both sides of a comparison.
///
/// Latin, Greek and Cyrillic lose their combining marks: `café` is `cafe`. Devanagari vowel signs,
/// Thai tone marks and kana dakuten change the word and are kept. Arabic harakat and Hebrew niqqud
/// are omitted in ordinary writing, so they fold.
pub fn normalise(text: &str) -> String {
    let folded = text
        .nfkc()
        .collect::<String>()
        .to_lowercase()
        .replace('ß', "ss")
        .replace('ı', "i");

    let mut out = String::with_capacity(folded.len());
    for ch in folded.chars() {
        match Script::of_char(ch) {
            Some(script) if script.folds_marks() => {
                for base in ch.to_string().nfd().filter(|c| !is_combining(*c)) {
                    out.push(base);
                }
            }
            _ if is_optional_mark(ch) => {}
            _ => out.push(bare_alef(ch)),
        }
    }
    out
}

/// Combining marks of the Latin/Greek/Cyrillic decomposition blocks.
fn is_combining(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Arabic harakat and tatweel, Hebrew niqqud: optional in ordinary writing.
fn is_optional_mark(c: char) -> bool {
    matches!(c as u32,
        0x064B..=0x065F | 0x0670 | 0x0640 | 0x0591..=0x05BD | 0x05BF | 0x05C1 | 0x05C2 | 0x05C4 | 0x05C5 | 0x05C7)
}

/// The alef variants spell the same letter; matching one against another is not a miss.
fn bare_alef(c: char) -> char {
    match c {
        '\u{0623}' | '\u{0625}' | '\u{0622}' | '\u{0671}' => '\u{0627}',
        other => other,
    }
}

/// An ordered set of tokens.
#[derive(Default)]
struct Tokens {
    order: Vec<String>,
    seen: HashSet<String>,
}

impl Tokens {
    fn push(&mut self, token: impl Into<String>) {
        let token = token.into();
        if self.seen.insert(token.clone()) {
            self.order.push(token);
        }
    }

    fn has_longer_than_two(&self) -> bool {
        self.order.iter().any(|t| t.chars().count() > 2)
    }
}

/// The tokens a query is judged by.
pub fn query_tokens(query: &str) -> Vec<String> {
    let head: String = query.chars().take(QUERY_CHARS).collect();
    let query = normalise(&head);
    let patterns = patterns();
    let mut tokens = Tokens::default();

    // Symbol-bearing names first: splitting `c++` yields a token that matches everything, and the
    // symbol is the name.
    for symbol in patterns.symbol.find_iter(&query) {
        let text = symbol.as_str();
        // `.net` after a letter or digit is the end of a domain, not a name.
        if text == ".net" && follows_word(&query, symbol.start()) {
            continue;
        }
        tokens.push(text);
    }

    let stopwords = stopwords();
    for piece in patterns
        .split
        .split(&query)
        .filter(|piece| !piece.is_empty())
    {
        for run in patterns.unspaced_run.find_iter(piece) {
            let run = run.as_str();
            if patterns.unspaced.is_match(run) {
                let chars: Vec<char> = run.chars().collect();
                // A lone Hangul syllable is a fragment of a word; a Han character carries meaning
                // alone.
                if chars.len() == 1 && Script::of_char(chars[0]) != Some(Script::Hangul) {
                    tokens.push(chars[0].to_string());
                }
                for pair in chars.windows(2) {
                    tokens.push(pair.iter().collect::<String>());
                }
            } else if run.chars().count() >= 2 && !stopwords.contains(run) {
                tokens.push(run.to_string());
            }
        }
    }

    // One- and two-letter words (`os`, `js`, `de`) match almost anything, so they only survive when
    // the query has nothing longer to judge by.
    if !tokens.has_longer_than_two() {
        return tokens.order;
    }
    tokens
        .order
        .retain(|t| patterns.unspaced.is_match(t) || !patterns.one_or_two_letters.is_match(t));
    tokens.order
}

fn follows_word(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric())
}

fn stopwords() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| STOPWORDS.iter().map(|word| normalise(word)).collect())
}

/// One candidate the set test judges.
#[derive(Debug, Clone, Copy)]
pub struct Judge<'a> {
    pub title: &'a str,
    pub snippet: &'a str,
    pub url: &'a str,
}

/// True when the engine's whole answer is about something else.
pub fn is_off_query_set(query: &str, results: &[Judge<'_>]) -> bool {
    if results.len() < MIN_SET_SIZE {
        return false;
    }

    // Each result's visible text, normalised once: the script test reads the joined form and the
    // matching test reads the per-result form, and folding the same strings twice was waste.
    let visible: Vec<String> = results
        .iter()
        .map(|result| normalise(&format!("{} {}", result.title, result.snippet)))
        .collect();
    let texts: Vec<String> = results
        .iter()
        .zip(&visible)
        .map(|(result, seen)| format!("{seen} {} {}", join_hyphens(seen), url_text(result.url)))
        .collect();

    let all = query_tokens(query);
    let shown = visible.join(" ");
    let tokens: Vec<&String> = all
        .iter()
        .filter(|token| judgeable_against(token, &shown))
        .collect();

    if tokens.is_empty() {
        // Nothing is judgeable — except that a query written only in scripts the set never shows
        // is an engine answering in the wrong language with unrelated pages, which is exactly the
        // case this test exists for.
        return !all.is_empty()
            && all
                .iter()
                .all(|token| !matches!(Script::of(token), None | Some(Script::Latin)));
    }

    let touches = |text: &str| {
        let words: HashSet<&str> = patterns()
            .split
            .split(text)
            .filter(|word| !word.is_empty())
            .collect();
        tokens
            .iter()
            .any(|token| token_touches(token, text, &words))
    };

    // A top-three hit keeps the set: fuzzy engines pair a few exact hits with a junk tail, and
    // those hits are the answer.
    if texts.iter().take(TOP_RESULTS).any(|text| touches(text)) {
        return false;
    }

    let relevant = texts.iter().filter(|text| touches(text)).count();
    (relevant as f64) / (results.len() as f64) < MIN_RELEVANT_SHARE
}

/// A token in a script the set never shows cannot be judged: that is a cross-language answer, and
/// it is not counted against the set. URLs are excluded — a Latin URL says nothing about the
/// language of the page.
fn judgeable_against(token: &str, shown: &str) -> bool {
    match Script::of(token) {
        None => true,
        Some(script) => patterns().script(script).is_match(shown),
    }
}

/// Does this token appear in this text? The first rule that applies answers.
fn token_touches(token: &str, text: &str, words: &HashSet<&str>) -> bool {
    let patterns = patterns();
    if patterns.unspaced.is_match(token) {
        // Bigrams, not words: a substring is the only thing that can match.
        return text.contains(token);
    }
    if words.contains(token) {
        return true;
    }
    if numeronym_covers(token, words) {
        return true;
    }
    if patterns.short_latin.is_match(token) {
        // A short Latin token was just rejected as a whole word, and that is final: `new` must not
        // match `news`.
        return false;
    }
    if text.contains(token) {
        return true;
    }
    typo_covers(token, words)
}

/// `k8s` is `kubernetes`: a letter, a count, a letter.
fn numeronym_covers(token: &str, words: &HashSet<&str>) -> bool {
    let Some(caps) = patterns().numeronym.captures(token) else {
        return false;
    };
    let count: usize = caps[2].parse().unwrap_or(0);
    if count < NUMERONYM_MIN_GAP {
        return false;
    }
    let first = caps[1].chars().next().unwrap_or_default();
    let last = caps[3].chars().next().unwrap_or_default();
    words.iter().any(|word| {
        let chars: Vec<char> = word.chars().collect();
        chars.len() == count + 2 && chars[0] == first && chars[count + 1] == last
    })
}

/// Engines silently correct spellings, so a near miss still touches — with limits.
///
/// Numbers are never typos of each other, the first character rarely slips, and a *substituted*
/// letter usually makes a different word (`react`/`reach`, `spring`/`string`).
fn typo_covers(token: &str, words: &HashSet<&str>) -> bool {
    let token_chars: Vec<char> = token.chars().collect();
    if token_chars.len() < TYPO_MIN_CHARS || patterns().digit.is_match(token) {
        return false;
    }
    words.iter().any(|word| {
        let word_chars: Vec<char> = word.chars().collect();
        if word_chars.first() != token_chars.first() {
            return false;
        }
        if token_chars.len() >= LONG_TOKEN_CHARS {
            edit_distance(&token_chars, &word_chars, LONG_TOKEN_EDITS) <= LONG_TOKEN_EDITS
        } else {
            one_slip(&token_chars, &word_chars)
        }
    })
}

/// Optimal string alignment distance, abandoned once a row exceeds `max`.
fn edit_distance(a: &[char], b: &[char], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut before_previous: Vec<usize> = Vec::new();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut current = vec![i];
        let mut row_min = i;
        for j in 1..=b.len() {
            let mut distance = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                distance = distance.min(before_previous[j - 2] + 1);
            }
            current.push(distance);
            row_min = row_min.min(distance);
        }
        if row_min > max {
            return max + 1;
        }
        before_previous = previous;
        previous = current;
    }
    previous[b.len()]
}

/// One insertion, one deletion or one adjacent transposition — and not a substitution.
fn one_slip(a: &[char], b: &[char]) -> bool {
    if a == b {
        return false;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if long.len() - short.len() > 1 {
        return false;
    }
    let mut at = 0;
    while at < short.len() && short[at] == long[at] {
        at += 1;
    }
    if short.len() < long.len() {
        return short[at..] == long[at + 1..];
    }
    // Both the same length: every position matches after swapping `at` and `at + 1`.
    if at + 1 >= short.len() {
        return false;
    }
    short[at] == long[at + 1]
        && short[at + 1] == long[at]
        && short.get(at + 2..) == long.get(at + 2..)
}

/// The text a URL contributes: no scheme, no `www.`, percent escapes decoded.
///
/// The scheme is on every URL, so leaving it in would make a query containing `http` touch every
/// result.
fn url_text(url: &str) -> String {
    normalise(strip_scheme(&percent_decode(url)))
}

fn strip_scheme(url: &str) -> &str {
    match url.find("://") {
        Some(at) => {
            let rest = &url[at + 3..];
            rest.strip_prefix("www.").unwrap_or(rest)
        }
        None => url,
    }
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escape = (bytes[at] == b'%' && at + 2 < bytes.len())
            .then(|| std::str::from_utf8(&bytes[at + 1..at + 3]).ok())
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escape {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Remove hyphens that sit between two letters, so a compound also offers its joined form.
/// `en-US` is not a word, and its URL half is left alone.
fn join_hyphens(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (at, ch) in chars.iter().enumerate() {
        let between_letters = *ch == '-'
            && at > 0
            && at + 1 < chars.len()
            && chars[at - 1].is_alphabetic()
            && chars[at + 1].is_alphabetic();
        if !between_letters {
            out.push(*ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_of(items: &[(&'static str, &'static str, &'static str)]) -> Vec<Judge<'static>> {
        items
            .iter()
            .map(|(title, snippet, url)| Judge {
                title,
                snippet,
                url,
            })
            .collect()
    }

    #[test]
    fn an_empty_query_is_never_off_query() {
        let results = set_of(&[
            ("anything", "", "https://a.example/1"),
            ("at all", "", "https://a.example/2"),
            ("yes", "", "https://a.example/3"),
        ]);
        assert!(!is_off_query_set("", &results));
        assert!(!is_off_query_set("   ", &results));
    }

    #[test]
    fn a_two_result_set_is_never_judged() {
        let results = set_of(&[
            ("garden furniture", "sofas", "https://sofas.example/a"),
            ("powerball result", "numbers", "https://lottery.example/b"),
        ]);
        assert!(!is_off_query_set("rust borrow checker", &results));
    }

    #[test]
    fn an_incoherent_set_is_off_query() {
        let results = set_of(&[
            (
                "Powerball Draw Result",
                "winning numbers",
                "https://lottery.example/a",
            ),
            (
                "King Seiko straps",
                "leather bands",
                "https://watch.example/b",
            ),
            ("Yoga Clothes", "activewear", "https://shop.example/c"),
            ("Quick, Draw!", "a game", "https://game.example/d"),
        ]);
        assert!(is_off_query_set("rust borrow checker", &results));
    }

    #[test]
    fn a_top_three_hit_keeps_the_whole_set() {
        let results = set_of(&[
            (
                "Rust ownership and borrowing",
                "the borrow checker explained",
                "https://doc.rust-lang.org/a",
            ),
            (
                "Powerball Draw Result",
                "numbers",
                "https://lottery.example/b",
            ),
            ("Yoga Clothes", "activewear", "https://shop.example/c"),
            ("Quick, Draw!", "a game", "https://game.example/d"),
            ("Garden furniture", "sofas", "https://shop.example/e"),
        ]);
        assert!(!is_off_query_set("rust borrow checker", &results));
    }

    #[test]
    fn one_relevant_result_in_ten_is_off_query() {
        let results = set_of(&[
            (
                "Powerball Draw Result",
                "numbers",
                "https://lottery.example/a",
            ),
            (
                "King Seiko straps",
                "leather bands",
                "https://watch.example/b",
            ),
            ("Yoga Clothes", "activewear", "https://shop.example/c"),
            ("Garden furniture", "sofas", "https://shop.example/d"),
            // The only relevant result, and it is outside the top three.
            (
                "Rust borrowing",
                "borrow checker",
                "https://doc.rust-lang.org/x",
            ),
            ("one", "nothing", "https://noise.example/1"),
            ("two", "nothing", "https://noise.example/2"),
            ("three", "nothing", "https://noise.example/3"),
            ("four", "nothing", "https://noise.example/4"),
            ("five", "nothing", "https://noise.example/5"),
        ]);
        assert_eq!(results.len(), 10);
        assert!(is_off_query_set("rust borrow checker", &results));
    }

    #[test]
    fn the_url_is_part_of_the_text() {
        let results = set_of(&[
            (
                "Untitled",
                "",
                "https://doc.rust-lang.org/book/ch04-00-understanding-ownership.html",
            ),
            (
                "Untitled",
                "",
                "https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html",
            ),
            (
                "Untitled",
                "",
                "https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html",
            ),
        ]);
        assert!(
            !is_off_query_set("ownership", &results),
            "the word is in every URL and nowhere in the titles"
        );
    }

    #[test]
    fn a_url_contributes_neither_scheme_nor_www() {
        assert_eq!(url_text("https://www.example.com/a%20b"), "example.com/a b");
        assert_eq!(url_text("http://a.example/1"), "a.example/1");
        assert!(query_tokens("http").is_empty(), "the scheme is a stopword");
    }

    #[test]
    fn a_hyphenated_compound_also_matches_joined() {
        let results = set_of(&[
            ("en-US locale", "", "https://a.example/1"),
            ("en-US locale", "", "https://a.example/2"),
            ("en-US locale", "", "https://a.example/3"),
        ]);
        assert!(
            !is_off_query_set("enUS", &results),
            "the joined form of a hyphenated compound counts"
        );
    }

    #[test]
    fn a_one_letter_slip_still_touches() {
        let results = set_of(&[
            ("javascript closures", "", "https://a.example/1"),
            ("javascript scopes", "", "https://a.example/2"),
            ("javascript hoisting", "", "https://a.example/3"),
        ]);
        assert!(!is_off_query_set("javascirpt", &results));
    }

    #[test]
    fn a_substituted_letter_does_not_touch() {
        // `react` -> `reach` is one substitution, which makes a different word.
        let results = set_of(&[
            ("reach for the stars", "", "https://a.example/1"),
            ("reach out to friends", "", "https://a.example/2"),
            ("reach the summit", "", "https://a.example/3"),
        ]);
        assert!(is_off_query_set("react", &results));
    }

    #[test]
    fn a_numeronym_matches_its_expansion() {
        let results = set_of(&[
            ("Kubernetes documentation", "", "https://a.example/1"),
            ("Kubernetes tutorials", "", "https://a.example/2"),
            ("Kubernetes operators", "", "https://a.example/3"),
        ]);
        assert!(!is_off_query_set("k8s", &results));
    }

    #[test]
    fn a_short_numeronym_is_just_an_abbreviation() {
        let results = set_of(&[
            ("end to end testing", "", "https://a.example/1"),
            ("end to end flows", "", "https://a.example/2"),
            ("end to end notes", "", "https://a.example/3"),
        ]);
        assert!(
            is_off_query_set("e2e", &results),
            "a two-character contraction does not expand"
        );
    }

    #[test]
    fn stopwords_do_not_count_as_touching() {
        // Every result contains "how" and "to"; none contains "sqlite".
        let results = set_of(&[
            ("How to garden", "how to plant", "https://a.example/1"),
            ("How to cook", "how to boil", "https://a.example/2"),
            ("How to swim", "how to float", "https://a.example/3"),
        ]);
        assert!(is_off_query_set("how to sqlite", &results));
    }

    #[test]
    fn han_text_is_matched_on_bigrams() {
        let results = set_of(&[
            ("数据库连接池", "如何使用", "https://a.example/1"),
            ("数据库优化", "索引", "https://a.example/2"),
            ("数据库事务", "锁", "https://a.example/3"),
        ]);
        assert!(
            !is_off_query_set("数据库", &results),
            "no spaces, so the bigram 数据 is what matches"
        );
    }

    #[test]
    fn a_query_in_a_script_the_set_does_not_use_is_not_counted() {
        let results = set_of(&[
            ("数据库连接池", "", "https://a.example/1"),
            ("数据库优化", "", "https://a.example/2"),
            ("数据库事务", "", "https://a.example/3"),
        ]);
        // The Latin `sqlite` cannot be judged against Chinese results.
        assert!(!is_off_query_set("sqlite 数据库", &results));
    }

    #[test]
    fn a_wholly_non_latin_query_with_wholly_latin_results_is_incoherent() {
        let results = set_of(&[
            ("garden furniture", "", "https://a.example/1"),
            ("powerball", "", "https://a.example/2"),
            ("yoga clothes", "", "https://a.example/3"),
        ]);
        assert!(is_off_query_set("数据库 连接池", &results));
    }

    #[test]
    fn a_latin_only_query_with_latin_results_is_judged_normally() {
        let results = set_of(&[
            ("Databases explained", "", "https://a.example/1"),
            ("Indexes", "", "https://a.example/2"),
            ("Transactions", "", "https://a.example/3"),
        ]);
        assert!(is_off_query_set("数据库 连接池", &results));
        assert!(!is_off_query_set("databases", &results));
    }

    #[test]
    fn short_tokens_only_match_whole_words() {
        // "new" must not match "news", and "os" must not match "most".
        let results = set_of(&[
            ("news roundup", "", "https://a.example/1"),
            ("newspaper archive", "", "https://a.example/2"),
            ("most read", "", "https://a.example/3"),
        ]);
        assert!(is_off_query_set("new os", &results));
    }

    #[test]
    fn short_tokens_survive_when_the_query_has_nothing_longer() {
        let results = set_of(&[
            ("apple os release notes", "", "https://a.example/1"),
            ("another os", "", "https://a.example/2"),
            ("os news", "", "https://a.example/3"),
        ]);
        assert!(
            !is_off_query_set("os", &results),
            "with nothing longer to judge by, a two-letter token is the whole evidence"
        );
    }

    #[test]
    fn diacritics_fold_on_both_sides() {
        let results = set_of(&[
            ("Café culture", "", "https://a.example/1"),
            ("Café menus", "", "https://a.example/2"),
            ("Café history", "", "https://a.example/3"),
        ]);
        assert!(!is_off_query_set("cafe", &results));
    }

    #[test]
    fn marks_that_change_a_word_are_kept() {
        // Devanagari vowel sign, Thai tone mark: both semantic.
        assert_eq!(normalise("कि").chars().count(), 2);
        assert_eq!(normalise("ก่").chars().count(), 2);
        // Arabic harakat and Hebrew niqqud: both optional.
        assert_eq!(normalise("مُحَمَّد"), "محمد");
        assert_eq!(normalise("שָׁלוֹם"), "שלום");
        // The alef variants are one letter.
        assert_eq!(normalise("أحمد"), "احمد");
    }

    #[test]
    fn a_symbol_bearing_name_is_not_split() {
        assert_eq!(query_tokens("c++ templates"), vec!["c++", "templates"]);
        assert_eq!(query_tokens(".net core"), vec![".net", "core"]);
        assert_eq!(
            query_tokens("nuget.net"),
            vec!["nuget"],
            "a .net inside a domain is not a name"
        );
    }

    #[test]
    fn a_long_query_is_cut_before_tokenising() {
        let long = "rust ".repeat(400);
        assert!(query_tokens(&long).len() <= 4);
    }
}
