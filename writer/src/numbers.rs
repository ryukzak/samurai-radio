//! L3: numbers as words a 1930s announcer reads, for model output ("version 0.3.1" ->
//! "version zero point three point one"), and tidy punctuation ("Hooray!." -> "Hooray!").
//!
//! The prompts already ask every model for words, not digits; Claude complies, a small local
//! model does not always. [`spell_digits`] is applied to every model reply that airs
//! ([`crate::news::judge`], [`crate::polish`]), so the voice never gets digits. Template words are
//! not touched (their texts are fixed: changing them would re-air stories).

use regex::Regex;
use std::sync::LazyLock;

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// 0..=999 in words: "seven", "forty-two", "three hundred and five".
fn under_thousand(n: u64) -> String {
    let (h, r) = (n / 100, n % 100);
    let rest = match r {
        0..=19 => ONES[r as usize].to_string(),
        _ if r % 10 == 0 => TENS[(r / 10) as usize].to_string(),
        _ => format!("{}-{}", TENS[(r / 10) as usize], ONES[(r % 10) as usize]),
    };
    match (h, r) {
        (0, _) => rest,
        (h, 0) => format!("{} hundred", ONES[h as usize]),
        (h, _) => format!("{} hundred and {rest}", ONES[h as usize]),
    }
}

/// A cardinal number in words: 0 -> "zero", 1234 -> "one thousand two hundred and thirty-four".
pub fn cardinal(n: u64) -> String {
    if n < 1000 {
        return under_thousand(n);
    }
    const SCALES: [(u64, &str); 4] = [
        (1_000_000_000_000, "trillion"),
        (1_000_000_000, "billion"),
        (1_000_000, "million"),
        (1_000, "thousand"),
    ];
    let mut parts = vec![];
    let mut n = n;
    for (s, name) in SCALES {
        if n >= s {
            parts.push(format!("{} {name}", cardinal(n / s)));
            n %= s;
        }
    }
    if n > 0 {
        parts.push(if n < 100 {
            format!("and {}", under_thousand(n))
        } else {
            under_thousand(n)
        });
    }
    parts.join(" ")
}

/// An ordinal in words: 1 -> "first", 22 -> "twenty-second", 100 -> "one hundredth".
pub fn ordinal(n: u64) -> String {
    let c = cardinal(n);
    let (head, last) = match c.rfind([' ', '-']) {
        Some(i) => (&c[..=i], &c[i + 1..]),
        None => ("", c.as_str()),
    };
    let last = match last {
        "one" => "first".to_string(),
        "two" => "second".to_string(),
        "three" => "third".to_string(),
        "five" => "fifth".to_string(),
        "eight" => "eighth".to_string(),
        "nine" => "ninth".to_string(),
        "twelve" => "twelfth".to_string(),
        w if w.ends_with('y') => format!("{}ieth", &w[..w.len() - 1]),
        w => format!("{w}th"),
    };
    format!("{head}{last}")
}

/// A year as said on air: 1930 -> "nineteen thirty", 1905 -> "nineteen oh five", 1900 ->
/// "nineteen hundred", 2000 -> "two thousand", 2007 -> "two thousand seven", 2026 -> "twenty
/// twenty-six".
pub fn year(y: u64) -> String {
    let (hi, lo) = (y / 100, y % 100);
    if (2000..2010).contains(&y) {
        return cardinal(y).replace(" and ", " ");
    }
    match lo {
        0 => format!("{} hundred", under_thousand(hi)),
        1..=9 => format!("{} oh {}", under_thousand(hi), ONES[lo as usize]),
        _ => format!("{} {}", under_thousand(hi), under_thousand(lo)),
    }
}

/// Digits one by one: "042" -> "zero four two".
fn digit_by_digit(s: &str) -> String {
    s.chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| ONES[d as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

/// A whole number as read: a leading zero or a very long run digit by digit, else cardinal.
fn whole(s: &str) -> String {
    let s = s.replace(',', "");
    if (s.len() > 1 && s.starts_with('0')) || s.len() > 15 {
        return digit_by_digit(&s);
    }
    s.parse::<u64>()
        .map(cardinal)
        .unwrap_or_else(|_| digit_by_digit(&s))
}

/// "0.3.1" -> "zero point three point one", "1.0.0" -> "one point oh point oh" (as a newsreader
/// says a version).
fn dotted(s: &str) -> String {
    s.split('.')
        .enumerate()
        .map(|(i, p)| {
            if i > 0 && p == "0" {
                "oh".into()
            } else {
                whole(p)
            }
        })
        .collect::<Vec<_>>()
        .join(" point ")
}

/// One number token of [`TOKEN`] in words.
fn say(c: &regex::Captures) -> String {
    if let Some(v) = c.name("ver") {
        let prefix = if c.name("v").is_some() {
            "version "
        } else {
            ""
        };
        return format!("{prefix}{}", dotted(v.as_str()));
    }
    if let (Some(h), Some(m)) = (c.name("h"), c.name("m")) {
        let h = whole(h.as_str());
        let m: u64 = m.as_str().parse().unwrap_or(0);
        return match m {
            0 => format!("{h} o'clock"),
            1..=9 => format!("{h} oh {}", ONES[m as usize]),
            _ => format!("{h} {}", cardinal(m)),
        };
    }
    if let Some(d) = c.name("dec") {
        let (i, f) = d.as_str().split_once('.').unwrap_or((d.as_str(), ""));
        return format!("{} point {}", whole(i), digit_by_digit(f));
    }
    if let Some(o) = c.name("ord") {
        return o
            .as_str()
            .replace(',', "")
            .parse()
            .map(ordinal)
            .unwrap_or_else(|_| digit_by_digit(o.as_str()));
    }
    let n = c.name("n").map(|m| m.as_str()).unwrap_or("");
    let words = match n.parse::<u64>() {
        Ok(y) if n.len() == 4 && (1900..2100).contains(&y) => year(y),
        _ => whole(n),
    };
    if c.name("pct").is_some() {
        format!("{words} percent")
    } else {
        words
    }
}

/// A number in the text: a version (`v1.2`, `0.3.1`), a clock time (`7:30`), a decimal
/// (`2.5`), an ordinal (`21st`), or a whole number (`1,200`, `42`, `95%`).
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        (?:(?P<v>\b[vV])(?P<ver>\d+(?:\.\d+)*)\b)
        | (?P<ver2>\d+(?:\.\d+){2,})
        | (?:\b(?P<h>\d{1,2}):(?P<m>\d{2})\b)
        | (?P<dec>\d+\.\d+)
        | (?:(?P<ord>\d+)(?:st|nd|rd|th)\b)
        | (?:(?P<n>\d{1,3}(?:,\d{3})+|\d+)(?P<pct>%)?)
        ",
    )
    .unwrap()
});

/// Every digit in `text` said in words; the spans that are one of `keep` (a required name, a
/// fixed greeting) stay exactly as they are. A number glued to letters ("Qwen3", "4B") is set
/// apart by a space ("Qwen three", "four B").
pub fn spell_digits(text: &str, keep: &[&str]) -> String {
    if !text.chars().any(|c| c.is_ascii_digit()) {
        return text.to_string();
    }
    // Protected byte ranges.
    let mut kept: Vec<(usize, usize)> = vec![];
    for k in keep
        .iter()
        .filter(|k| k.chars().any(|c| c.is_ascii_digit()))
    {
        let mut from = 0;
        while let Some(i) = text[from..].find(k) {
            kept.push((from + i, from + i + k.len()));
            from += i + k.len();
        }
    }
    let mut out = String::with_capacity(text.len() + 32);
    let mut last = 0;
    for c in TOKEN.captures_iter(text) {
        let m = c.get(0).unwrap();
        if kept.iter().any(|&(a, b)| m.start() < b && m.end() > a) {
            continue;
        }
        out.push_str(&text[last..m.start()]);
        let words = match c.name("ver2") {
            Some(v) => dotted(v.as_str()),
            None => say(&c),
        };
        if out.chars().last().is_some_and(char::is_alphabetic) {
            out.push(' ');
        }
        out.push_str(&words);
        if text[m.end()..]
            .chars()
            .next()
            .is_some_and(char::is_alphabetic)
        {
            out.push(' ');
        }
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

/// Whether the text has digits outside `keep` (the eval's `digits` check).
pub fn has_digits(text: &str, keep: &[&str]) -> bool {
    let mut t = text.to_string();
    for k in keep {
        t = t.replace(k, "");
    }
    t.chars().any(|c| c.is_ascii_digit())
}

/// Doubled punctuation made single: "Hooray!." -> "Hooray!", "Really?!." -> "Really?!",
/// "done.." -> "done.", "news,." -> "news.", "!!" -> "!". An ellipsis ("...") stays.
pub fn tidy_punct(text: &str) -> String {
    const P: &str = ".!?,;:";
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if !P.contains(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && P.contains(chars[i]) {
            i += 1;
        }
        let run: String = chars[start..i].iter().collect();
        let keep = if run.chars().count() == 1 || run == "..." || run == "?!" {
            run
        } else if run.chars().all(|c| c == '.') {
            // "...." is an ellipsis too long; ".." a stray dot.
            if run.len() > 3 {
                "...".into()
            } else {
                ".".into()
            }
        } else if run.starts_with("...") && !run[3..].contains(['!', '?']) {
            "...".into()
        } else if run.contains('?') && run.contains('!') {
            "?!".into()
        } else if let Some(c) = run.chars().find(|c| matches!(c, '!' | '?')) {
            c.to_string()
        } else if run.contains('.') {
            ".".into()
        } else {
            run.chars().next().unwrap().to_string()
        };
        out.push_str(&keep);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cardinals_ordinals_years() {
        assert_eq!(cardinal(0), "zero");
        assert_eq!(cardinal(42), "forty-two");
        assert_eq!(cardinal(305), "three hundred and five");
        assert_eq!(cardinal(1200), "one thousand two hundred");
        assert_eq!(cardinal(1_000_007), "one million and seven");
        assert_eq!(ordinal(1), "first");
        assert_eq!(ordinal(22), "twenty-second");
        assert_eq!(ordinal(40), "fortieth");
        assert_eq!(ordinal(12), "twelfth");
        assert_eq!(year(1930), "nineteen thirty");
        assert_eq!(year(1905), "nineteen oh five");
        assert_eq!(year(2000), "two thousand");
        assert_eq!(year(2007), "two thousand seven");
        assert_eq!(year(2026), "twenty twenty-six");
    }

    #[test]
    fn digits_become_words() {
        let s = |t: &str| spell_digits(t, &[]);
        assert_eq!(
            s("Flash! version 0.3.1 is out."),
            "Flash! version zero point three point one is out."
        );
        assert_eq!(
            s("Release v1.2 landed."),
            "Release version one point two landed."
        );
        assert_eq!(s("The 1.0.0 tag."), "The one point oh point oh tag.");
        assert_eq!(s("At 7:30 and 10:00."), "At seven thirty and ten o'clock.");
        assert_eq!(s("At 9:05."), "At nine oh five.");
        assert_eq!(s("It grew 2.5 times."), "It grew two point five times.");
        assert_eq!(s("The 21st merge."), "The twenty-first merge.");
        assert_eq!(
            s("95% done, 1,200 lines, 3 PRs."),
            "ninety-five percent done, one thousand two hundred lines, three PRs."
        );
        assert_eq!(s("In 2026 we ship."), "In twenty twenty-six we ship.");
        assert_eq!(s("Qwen3 on a 4B model."), "Qwen three on a four B model.");
        assert_eq!(s("No digits here."), "No digits here.");
        for t in [
            "v0.3.1, 7:30, 2.5, 21st",
            "95%, 1,200, Qwen3-4B, 007",
            "12345678901234567890",
        ] {
            assert!(!has_digits(&s(t), &[]), "{}", s(t));
        }
    }

    #[test]
    fn kept_spans_stay() {
        assert_eq!(
            spell_digits("Room 101 says hi to 3 friends.", &["Room 101"]),
            "Room 101 says hi to three friends."
        );
        assert!(!has_digits("Room 101 is open", &["Room 101"]));
    }

    #[test]
    fn doubled_punctuation_is_single() {
        assert_eq!(tidy_punct("Hooray!. Back."), "Hooray! Back.");
        assert_eq!(tidy_punct("Done.. Next!!"), "Done. Next!");
        assert_eq!(tidy_punct("Really?!. Yes,. ok"), "Really?! Yes. ok");
        assert_eq!(
            tidy_punct("Wait ... and .... then"),
            "Wait ... and ... then"
        );
        assert_eq!(tidy_punct("¡Ánimo, equipo!."), "¡Ánimo, equipo!");
        assert_eq!(tidy_punct("Удачи, друзья!!"), "Удачи, друзья!");
        assert_eq!(tidy_punct("a, b; c: d."), "a, b; c: d.");
    }
}
