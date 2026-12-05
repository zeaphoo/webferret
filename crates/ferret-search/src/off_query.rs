//! Is this engine's answer about the query?
//!
//! Ported from the reference's `off-query.ts`, which is 240 lines of careful matching for
//! one question: an engine whose whole result set shares almost nothing with the query was
//! answering something else, and should be dropped before it is ranked as if it were an
//! answer.
//!
//! It is deliberately lenient. It only fires when it can judge the set — enough results, a
//! query token in a script the set actually uses, or a non-Latin query whose script the
//! set never shows — and then finds near-zero overlap *after* allowing for typos,
//! numeronyms and spelling variants.
//!
//! # Why this is not the per-result test
//!
//! `score::is_off_query` asks about one result and is used by [`crate::engines::is_decoy`]
//! to decide whether an engine should be asked again. That is a different question with a
//! different answer, and the two are not interchangeable: the port used to apply the
//! per-result test to whole sets, and it discarded ten real Stack Overflow pages about a
//! borrow-checker error because none of them repeated the literal query text.

use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub const OFF_QUERY_REASON: &str = "off_query";

/// Fewer results than this cannot be judged as a set.
pub const MIN_SET_SIZE: usize = 3;
/// A set fails when the share of its results touching the query is below this.
pub const MIN_RELEVANT_SHARE: f64 = 0.2;

/// Words that are on every page and in every query, in six languages.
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

/// Scripts written without word spaces, plus Hangul whose particles break whole-word
/// matching. These are matched on character bigrams instead.
fn unspaced_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}ー]").expect("static")
    })
}

/// Runs of unspaced characters, and runs of everything else, in order.
fn unspaced_run_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}ー]+|[^\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}ー]+").expect("static")
    })
}

fn split_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^\p{L}\p{N}\p{M}ー]+").expect("static"))
}

fn symbol_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // No lookbehind: this regex engine does not have one, so the `.net` half is
    // checked against the preceding character at the call site.
    RE.get_or_init(|| Regex::new(r"[a-z0-9]+(?:\+\+|#)|\.net\b").expect("static"))
}

fn short_latin_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\p{Script=Latin}{1,3}$").expect("static"))
}

fn one_or_two_letters_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\p{L}{1,2}$").expect("static"))
}

fn numeronym_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^([a-z])(\d+)([a-z])$").expect("static"))
}

fn digit_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\p{N}").expect("static"))
}

/// The scripts the reference distinguishes, in its order.
fn script_re(name: &str) -> &'static Regex {
    static LATIN: OnceLock<Regex> = OnceLock::new();
    static CYRILLIC: OnceLock<Regex> = OnceLock::new();
    static GREEK: OnceLock<Regex> = OnceLock::new();
    static ARABIC: OnceLock<Regex> = OnceLock::new();
    static HEBREW: OnceLock<Regex> = OnceLock::new();
    static DEVANAGARI: OnceLock<Regex> = OnceLock::new();
    static HANGUL: OnceLock<Regex> = OnceLock::new();
    static LAO: OnceLock<Regex> = OnceLock::new();
    static KHMER: OnceLock<Regex> = OnceLock::new();
    static MYANMAR: OnceLock<Regex> = OnceLock::new();
    static HAN: OnceLock<Regex> = OnceLock::new();
    static KANA: OnceLock<Regex> = OnceLock::new();
    static THAI: OnceLock<Regex> = OnceLock::new();
    let (cell, pattern) = match name {
        "latin" => (&LATIN, r"\p{Script=Latin}"),
        "cyrillic" => (&CYRILLIC, r"\p{Script=Cyrillic}"),
        "greek" => (&GREEK, r"\p{Script=Greek}"),
        "arabic" => (&ARABIC, r"\p{Script=Arabic}"),
        "hebrew" => (&HEBREW, r"\p{Script=Hebrew}"),
        "devanagari" => (&DEVANAGARI, r"\p{Script=Devanagari}"),
        "hangul" => (&HANGUL, r"\p{Script=Hangul}"),
        "lao" => (&LAO, r"\p{Script=Lao}"),
        "khmer" => (&KHMER, r"\p{Script=Khmer}"),
        "myanmar" => (&MYANMAR, r"\p{Script=Myanmar}"),
        "han" => (&HAN, r"\p{Script=Han}"),
        "kana" => (&KANA, r"[\p{Script=Hiragana}\p{Script=Katakana}]"),
        "thai" => (&THAI, r"\p{Script=Thai}"),
        _ => return LATIN.get_or_init(|| Regex::new("$^").expect("static")),
    };
    cell.get_or_init(|| Regex::new(pattern).expect("static"))
}

const SCRIPT_NAMES: &[&str] = &[
    "latin",
    "cyrillic",
    "greek",
    "arabic",
    "hebrew",
    "devanagari",
    "hangul",
    "lao",
    "khmer",
    "myanmar",
    "han",
    "kana",
    "thai",
];

/// Fold case, ß and diacritics on both sides.
///
/// Diacritics fold only for Latin, Greek and Cyrillic — `café` is `Cafe`, but Devanagari
/// vowel signs, Thai tones and kana dakuten change the word. Arabic harakat and Hebrew
/// niqqud are optional in normal writing, so those fold too.
pub fn normalise(text: &str) -> String {
    let nfkc: String = text.nfkc().collect();
    let mut out = String::with_capacity(nfkc.len());
    let lower = nfkc.to_lowercase().replace('ß', "ss").replace('ı', "i");
    // Fold optional combining marks per character, leaving scripts whose marks are
    // semantic untouched.
    for ch in lower.chars() {
        let base = ch.to_string();
        let foldable = script_re("latin").is_match(&base)
            || script_re("greek").is_match(&base)
            || script_re("cyrillic").is_match(&base);
        if foldable {
            for c in ch.to_string().nfd().filter(|c| !is_mark(*c)) {
                out.push(c);
            }
        } else if is_optional_mark(ch) {
            continue;
        } else if matches!(ch, '\u{0623}' | '\u{0625}' | '\u{0622}' | '\u{0671}') {
            out.push('\u{0627}');
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Arabic harakat and tatweel, Hebrew niqqud.
fn is_optional_mark(c: char) -> bool {
    matches!(c as u32,
        0x064B..=0x065F | 0x0670 | 0x0640 | 0x0591..=0x05BD | 0x05BF | 0x05C1 | 0x05C2 | 0x05C4 | 0x05C5 | 0x05C7)
}

fn script_of(token: &str) -> Option<&'static str> {
    SCRIPT_NAMES
        .iter()
        .find(|name| script_re(name).is_match(token))
        .copied()
}

/// The tokens a query is judged by.
pub fn query_tokens(query: &str) -> Vec<String> {
    let head: String = query.chars().take(1024).collect();
    let q = normalise(&head);
    let mut out: Vec<String> = Vec::new();
    let mut push = |token: String| {
        if !out.contains(&token) {
            out.push(token);
        }
    };

    for symbol in symbol_re().find_iter(&q) {
        let text = symbol.as_str();
        // Symbol-bearing names (`c++`, `c#`, `.net`) lose their meaning when split. A
        // `.net` that follows a letter or digit is part of a domain, not a name.
        if text == ".net" {
            let preceded_by_word = symbol.start() > 0
                && q[..symbol.start()]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric());
            if preceded_by_word {
                continue;
            }
        }
        push(text.to_string());
    }
    let stopwords = stopwords();
    for word in split_re().split(&q) {
        if word.is_empty() {
            continue;
        }
        for run in unspaced_run_re().find_iter(word) {
            let run = run.as_str();
            if unspaced_re().is_match(run) {
                let chars: Vec<char> = run.chars().collect();
                // A lone Hangul syllable sits inside unrelated words; Han characters
                // carry meaning alone.
                if chars.len() == 1 && !script_re("hangul").is_match(&chars[0].to_string()) {
                    push(chars[0].to_string());
                }
                for pair in chars.windows(2) {
                    push(pair.iter().collect());
                }
            } else if run.chars().count() >= 2 && !stopwords.contains(run) {
                push(run.to_string());
            }
        }
    }

    // One- and two-letter words (`os`, `js`, `de`) match almost anything; they only
    // survive when the query has nothing longer to judge by.
    if !out.iter().any(|t| t.chars().count() > 2) {
        return out;
    }
    out.retain(|t| !one_or_two_letters_re().is_match(t) || unspaced_re().is_match(t));
    out
}

fn stopwords() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| STOPWORDS.iter().map(|w| normalise(w)).collect())
}

fn visible_text(title: &str, snippet: &str) -> String {
    normalise(&format!("{title} {snippet}"))
}

fn url_text(url: &str) -> String {
    let decoded = percent_decode(url);
    // The scheme and `www.` are on every URL; matching them would make a query like
    // "http 502" touch every result.
    let stripped = strip_scheme(&decoded);
    normalise(stripped)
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
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Optimal string alignment distance, abandoned once it exceeds `max`.
fn edit_distance(a: &[char], b: &[char], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut prev2: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        let mut row_min = i;
        for j in 1..=b.len() {
            let mut d = (prev[j] + 1)
                .min(cur[j - 1] + 1)
                .min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(prev2[j - 2] + 1);
            }
            cur.push(d);
            row_min = row_min.min(d);
        }
        if row_min > max {
            return max + 1;
        }
        prev2 = prev;
        prev = cur;
    }
    prev[b.len()]
}

/// One insertion, deletion or adjacent transposition.
///
/// A *substituted* letter usually makes a different word (`react`/`reach`,
/// `spring`/`string`), so substitution is not a slip.
fn one_slip(a: &[char], b: &[char]) -> bool {
    if a == b {
        return false;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if long.len() - short.len() > 1 {
        return false;
    }
    let mut i = 0;
    while i < short.len() && short[i] == long[i] {
        i += 1;
    }
    if short.len() < long.len() {
        return short[i..] == long[i + 1..];
    }
    // Adjacent transposition: every position matches after swapping `i` and `i+1`.
    if i + 1 >= short.len() {
        return false;
    }
    short[i] == long[i + 1] && short[i + 1] == long[i] && short.get(i + 2..) == long.get(i + 2..)
}

fn token_present(token: &str, text: &str, words: &HashSet<&str>) -> bool {
    if unspaced_re().is_match(token) {
        return text.contains(token);
    }
    if words.contains(token) {
        return true;
    }
    // k8s = kubernetes, i18n = internationalization; low counts (e2e, b2b) are ordinary
    // abbreviations.
    if let Some(caps) = numeronym_re().captures(token) {
        let count: usize = caps[2].parse().unwrap_or(0);
        if count >= 5 {
            let len = count + 2;
            let first = &caps[1];
            let last = &caps[3];
            return words.iter().any(|w| {
                let chars: Vec<char> = w.chars().collect();
                chars.len() == len
                    && chars[0].to_string() == *first
                    && chars[len - 1].to_string() == *last
            });
        }
    }
    // Short Latin tokens (new, os, api) only as whole words: "new" is not "news".
    if short_latin_re().is_match(token) {
        return false;
    }
    if text.contains(token) {
        return true;
    }
    // Engines silently correct typos. Numbers are never typos of each other, and the
    // first letter is rarely the slip.
    let token_chars: Vec<char> = token.chars().collect();
    if token_chars.len() < 5 || digit_re().is_match(token) {
        return false;
    }
    for word in words {
        let word_chars: Vec<char> = word.chars().collect();
        if word_chars.is_empty() || word_chars[0] != token_chars[0] {
            continue;
        }
        if token_chars.len() >= 9 {
            if edit_distance(&token_chars, &word_chars, 2) <= 2 {
                return true;
            }
        } else if one_slip(&token_chars, &word_chars) {
            return true;
        }
    }
    false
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
    let visible = results
        .iter()
        .map(|r| visible_text(r.title, r.snippet))
        .collect::<Vec<_>>()
        .join(" ");
    // Hyphenated compounds in titles and snippets also match their joined form; URLs are
    // left alone (`en-US` is not a word).
    let texts: Vec<String> = results
        .iter()
        .map(|r| {
            let v = visible_text(r.title, r.snippet);
            format!("{} {} {}", v, join_hyphens(&v), url_text(r.url))
        })
        .collect();

    let all = query_tokens(query);
    // A token in a script the set never uses cannot be judged (cross-language results),
    // so it is not counted against the set. URLs are ignored here: a Latin URL says
    // nothing about the language.
    let tokens: Vec<String> = all
        .iter()
        .filter(|t| match script_of(t) {
            None => true,
            Some(script) => script_re(script).is_match(&visible),
        })
        .cloned()
        .collect();

    // ...except that a query written only in non-Latin scripts whose set shows none of
    // them is an engine answering in the wrong language with unrelated pages.
    if tokens.is_empty() {
        return !all.is_empty()
            && all
                .iter()
                .all(|t| !matches!(script_of(t), None | Some("latin")));
    }

    let touches = |text: &str| {
        let words: HashSet<&str> = split_re().split(text).filter(|w| !w.is_empty()).collect();
        tokens
            .iter()
            .any(|token| token_present(token, text, &words))
    };

    // A top-three hit keeps the set: fuzzy engines pair a few exact hits with a junk tail,
    // and those hits are the answer.
    if texts.iter().take(3).any(|t| touches(t)) {
        return false;
    }
    let relevant = texts.iter().filter(|t| touches(t)).count();
    (relevant as f64) / (results.len() as f64) < MIN_RELEVANT_SHARE
}

fn join_hyphens(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, ch) in chars.iter().enumerate() {
        if *ch == '-' && i > 0 && i + 1 < chars.len() {
            let before = chars[i - 1];
            let after = chars[i + 1];
            if before.is_alphabetic() && after.is_alphabetic() {
                continue;
            }
        }
        out.push(*ch);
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
            // The only relevant result, outside the top three.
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
        // `react` -> `reach` is one substitution, which is a different word.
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
        // The Latin `sqlite` cannot be judged against Chinese results...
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
    fn diacritics_fold_on_both_sides() {
        let results = set_of(&[
            ("Café culture", "", "https://a.example/1"),
            ("Café menus", "", "https://a.example/2"),
            ("Café history", "", "https://a.example/3"),
        ]);
        assert!(!is_off_query_set("cafe", &results));
    }
}
