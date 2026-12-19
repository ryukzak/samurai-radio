//! T2c: a few words for the team's Russian and Spanish speakers.
//!
//! The intro greets every configured language once (fixed, vetted greetings), and a news script
//! now and then ends with one short friendly phrase in one configured language. Which scripts get
//! a phrase, in which language, and which vetted phrase is the offline choice are all derived
//! from the script id, so the same script always gets the same choice.

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ru,
    Es,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::Es => "es",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::Ru => "Russian",
            Lang::Es => "Spanish",
        }
    }

    pub fn from_code(c: &str) -> Option<Lang> {
        match c.trim().to_ascii_lowercase().as_str() {
            "ru" | "rus" | "russian" => Some(Lang::Ru),
            "es" | "spa" | "spanish" => Some(Lang::Es),
            _ => None,
        }
    }

    /// Vetted phrases: a few common, friendly words; never news.
    pub fn phrases(self) -> &'static [&'static str] {
        match self {
            Lang::Ru => &[
                "Хорошего дня, команда!",
                "Удачи, друзья!",
                "Так держать, команда!",
                "Отличная работа, друзья!",
                "Вперёд, команда!",
                "До встречи в эфире!",
                "Берегите себя, друзья!",
            ],
            Lang::Es => &[
                "¡Ánimo, equipo!",
                "¡Buen trabajo, amigos!",
                "¡Adelante, equipo!",
                "¡Mucha suerte, amigos!",
                "¡Hasta pronto, amigos!",
                "¡Sigan así, equipo!",
                "¡Que tengan un buen día!",
            ],
        }
    }

    /// The fixed greeting for the part of the day.
    pub fn greeting(self, part: DayPart) -> &'static str {
        match (self, part) {
            (Lang::Ru, DayPart::Morning) => "Доброе утро, друзья!",
            (Lang::Ru, DayPart::Afternoon) => "Добрый день, друзья!",
            (Lang::Ru, DayPart::Evening) => "Добрый вечер, друзья!",
            (Lang::Es, DayPart::Morning) => "¡Buenos días, amigos!",
            (Lang::Es, DayPart::Afternoon) => "¡Buenas tardes, amigos!",
            (Lang::Es, DayPart::Evening) => "¡Buenas noches, amigos!",
        }
    }

    /// The fixed farewell for the closing jingle: good night in the evening, a good evening or
    /// a good day earlier.
    pub fn farewell(self, part: DayPart) -> &'static str {
        match (self, part) {
            (Lang::Ru, DayPart::Morning) => "Хорошего дня, друзья!",
            (Lang::Ru, DayPart::Afternoon) => "Хорошего вечера, друзья!",
            (Lang::Ru, DayPart::Evening) => "Спокойной ночи, друзья!",
            (Lang::Es, DayPart::Morning) => "¡Que tengan un buen día!",
            (Lang::Es, DayPart::Afternoon) => "¡Buenas tardes, amigos!",
            (Lang::Es, DayPart::Evening) => "¡Buenas noches, amigos!",
        }
    }

    fn letter_ok(self, c: char) -> bool {
        match self {
            Lang::Ru => matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё'),
            Lang::Es => c.is_ascii_alphabetic() || "áéíóúñüÁÉÍÓÚÑÜ".contains(c),
        }
    }
}

/// "ru,es" -> [Ru, Es]. Unknown codes are skipped (returned second), duplicates dropped.
pub fn parse_languages(s: &str) -> (Vec<Lang>, Vec<String>) {
    let mut out = Vec::new();
    let mut unknown = Vec::new();
    for c in s
        .split([',', ' ', ';'])
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        match Lang::from_code(c) {
            Some(l) if !out.contains(&l) => out.push(l),
            Some(_) => {}
            None => unknown.push(c.to_string()),
        }
    }
    (out, unknown)
}

pub fn codes(langs: &[Lang]) -> String {
    langs.iter().map(|l| l.code()).collect::<Vec<_>>().join(",")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayPart {
    Morning,
    Afternoon,
    Evening,
}

impl DayPart {
    /// Local hour -> part of the day: 5-11 morning, 12-17 afternoon, otherwise evening.
    pub fn of_hour(h: u32) -> DayPart {
        match h {
            5..=11 => DayPart::Morning,
            12..=17 => DayPart::Afternoon,
            _ => DayPart::Evening,
        }
    }

    pub fn english(self) -> &'static str {
        match self {
            DayPart::Morning => "Good morning, ladies and gentlemen!",
            DayPart::Afternoon => "Good afternoon, ladies and gentlemen!",
            DayPart::Evening => "Good evening, ladies and gentlemen!",
        }
    }

    /// English sign-off for the closing jingle.
    pub fn english_farewell(self) -> &'static str {
        match self {
            DayPart::Morning => "Good day, ladies and gentlemen!",
            DayPart::Afternoon => "Good evening to you, ladies and gentlemen!",
            DayPart::Evening => "Good night, ladies and gentlemen!",
        }
    }
}

/// The offline intro: English opening, one greeting per language, then English again.
pub fn intro_template(langs: &[Lang], part: DayPart) -> String {
    let mut s = part.english().to_string();
    for l in langs {
        s.push(' ');
        s.push_str(l.greeting(part));
    }
    s.push_str(
        " This is Samurai Radio, bringing you the latest from the workshop. ... Stay tuned!",
    );
    s
}

/// A phrase decision for one script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub lang: Lang,
    /// The vetted phrase (the offline text, and the fallback when claude's phrase is unusable).
    pub phrase: &'static str,
}

fn seed(id: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"samurai-radio/phrase/v1\0");
    h.update(id.as_bytes());
    h.finalize().into()
}

/// Deterministic per script id: with probability `chance` a phrase in one of `langs`.
pub fn pick(id: &str, langs: &[Lang], chance: f64) -> Option<Pick> {
    if langs.is_empty() || chance <= 0.0 {
        return None;
    }
    let s = seed(id);
    let roll = u64::from_be_bytes(s[0..8].try_into().unwrap()) as f64 / (u64::MAX as f64 + 1.0);
    if roll >= chance {
        return None;
    }
    let lang = langs[u32::from_be_bytes(s[8..12].try_into().unwrap()) as usize % langs.len()];
    let list = lang.phrases();
    let phrase = list[u32::from_be_bytes(s[12..16].try_into().unwrap()) as usize % list.len()];
    Some(Pick { lang, phrase })
}

/// Claude's phrase, if it is short, in the right alphabet and properly punctuated.
pub fn clean_phrase(lang: Lang, raw: &str) -> Option<String> {
    let t = raw
        .trim()
        .trim_matches(|c: char| {
            c == '"' || c == '\'' || c == '\u{201c}' || c == '\u{201d}' || c == '«' || c == '»'
        })
        .trim();
    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
    // L3: "Удачи!." -> "Удачи!".
    let t = crate::numbers::tidy_punct(&t);
    let words = t.split_whitespace().count();
    if words == 0 || words > 5 || t.chars().count() > 60 {
        return None;
    }
    if !t
        .chars()
        .all(|c| lang.letter_ok(c) || c == ' ' || ",.!?¡¿-".contains(c))
    {
        return None;
    }
    if !t.chars().any(|c| lang.letter_ok(c)) || !t.ends_with(['!', '.']) {
        return None;
    }
    if lang == Lang::Es {
        // Spanish opens what it closes: "¡...!" and "¿...?".
        if t.ends_with('!') != t.starts_with('¡') || t.contains('?') != t.contains('¿') {
            return None;
        }
    }
    if unnatural(lang, &t) {
        return None;
    }
    Some(t)
}

/// L3: phrases a native speaker would not say, as small models write them: word-for-word
/// English ("keep up the good work", "well done", "happy coding", "have a good day" in the
/// wrong form), passive "Хорошо делается", a repeated word, a lower-case start. A vetted phrase
/// airs instead.
fn unnatural(lang: Lang, t: &str) -> bool {
    let low = t.to_lowercase();
    let bare: String = low
        .chars()
        .map(|c| {
            if c.is_alphabetic() || c == ' ' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = bare.split_whitespace().collect();
    if words.windows(2).any(|w| w[0] == w[1]) {
        return true;
    }
    let first = t.trim_start_matches(['¡', '¿']).chars().next();
    if first.is_some_and(|c| c.is_lowercase()) {
        return true;
    }
    let bare = format!(" {} ", words.join(" "));
    let bad: &[&str] = match lang {
        Lang::Ru => &[
            " хорошо делается ",
            " хорошо сделано ",
            " хорошо делать ",
            " делайте хорошо ",
            " держите себя ",
            " продолжайте хорошую ",
            " продолжайте в том же ",
            " счастливого кодирования ",
            " счастливого дня ",
            " счастливой работы ",
            " имейте ",
            " иметь хороший ",
            " хороший день ",
            " хорошо работа ",
            " удачи работа ",
        ],
        Lang::Es => &[
            " buen hecho ",
            " buena trabajo ",
            " buenos trabajo ",
            " buen trabajos ",
            " mantener el buen ",
            " mantengan el buen ",
            " mantén el buen ",
            " manten el buen ",
            " feliz codificación ",
            " feliz codificacion ",
            " feliz programación ",
            " ten un buen ",
            " tener un buen ",
            " bien trabajo ",
            " hacer bien ",
        ],
    };
    if bad.iter().any(|b| bare.contains(b)) {
        return true;
    }
    // "Хорошо делается" and the like: an adverb, then a passive present verb.
    lang == Lang::Ru
        && words.windows(2).any(|w| {
            matches!(w[0], "хорошо" | "отлично" | "прекрасно" | "здорово")
                && (w[1].ends_with("ается") || w[1].ends_with("яется") || w[1].ends_with("ется"))
        })
}

/// The prompt lines that ask claude for the phrase on its own last line.
pub fn phrase_request(p: &Pick) -> String {
    format!(
        "\nThe team includes {name} speakers. At the end of \"text\", after the bulletin, on its own last line, write \
         \"PHRASE: \" followed by one short friendly phrase in {name} for them: at most 5 words, \
         correct {name} grammar, spelling and punctuation, a cheer or a good wish only (never news \
         content, never a translation of the bulletin). For example: {ex}",
        name = p.lang.name(),
        ex = p.phrase
    )
}

/// Split a model's reply into (bulletin, phrase line if any). The marker is `PHRASE:` at the
/// start of a line (any case, markdown bullets tolerated), or, L2, an upper-case `PHRASE:` inside
/// a line ("... back to the music. PHRASE: Удачи, друзья!", as a small model writes it): the rest
/// of that line is the phrase, and the marker never reaches the spoken text.
pub fn split_phrase(raw: &str) -> (String, Option<String>) {
    let mut body = Vec::new();
    let mut phrase = None;
    let take = |s: &str| {
        s.trim_matches(|c: char| c == '*' || c == '_' || c.is_whitespace())
            .to_string()
    };
    for line in raw.lines() {
        let l = line.trim().trim_start_matches(['*', '_', '-', ' ']);
        if l.get(..7)
            .is_some_and(|h| h.eq_ignore_ascii_case("phrase:"))
        {
            phrase = Some(take(&l[7..]));
        } else if let Some(i) = line.find("PHRASE:") {
            let head = line[..i].trim_end().trim_end_matches(['*', '_']).trim_end();
            if !head.is_empty() {
                body.push(head.to_string());
            }
            phrase = Some(take(&line[i + 7..]));
        } else {
            body.push(line.to_string());
        }
    }
    (body.join("\n"), phrase)
}

/// Append the phrase as its own paragraph.
pub fn with_phrase(text: &str, phrase: &str) -> String {
    format!("{}\n\n{}", text.trim_end(), phrase)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// L3: what a small model wrote that a native speaker would not say is refused; every
    /// vetted phrase passes; doubled punctuation is made single.
    #[test]
    fn unnatural_phrases_are_refused() {
        for (l, p) in [
            (Lang::Ru, "Хорошо делается!"),
            (Lang::Ru, "Хорошо делается, команда!"),
            (Lang::Ru, "Держите себя в форме!"),
            (Lang::Ru, "Продолжайте хорошую работу!"),
            (Lang::Ru, "Счастливого кодирования!"),
            (Lang::Ru, "Имейте хороший день!"),
            (Lang::Ru, "Удачи удачи!"),
            (Lang::Ru, "удачи, друзья!"),
            (Lang::Es, "¡Buen hecho, equipo!"),
            (Lang::Es, "¡Mantengan el buen trabajo!"),
            (Lang::Es, "¡Feliz codificación!"),
            (Lang::Es, "¡Ten un buen día!"),
            (Lang::Es, "¡Buena trabajo!"),
        ] {
            assert!(clean_phrase(l, p).is_none(), "{p} passed");
        }
        for l in [Lang::Ru, Lang::Es] {
            for p in l.phrases() {
                assert_eq!(clean_phrase(l, p).as_deref(), Some(*p));
            }
        }
        assert_eq!(
            clean_phrase(Lang::Ru, "Удачи, друзья!.").as_deref(),
            Some("Удачи, друзья!")
        );
        assert_eq!(
            clean_phrase(Lang::Es, "¡Bien hecho, equipo!!").as_deref(),
            Some("¡Bien hecho, equipo!")
        );
        assert_eq!(
            clean_phrase(Lang::Ru, "Спасибо за хорошую работу!").as_deref(),
            Some("Спасибо за хорошую работу!")
        );
        assert_eq!(
            clean_phrase(Lang::Ru, "Всё получится!").as_deref(),
            Some("Всё получится!")
        );
    }

    #[test]
    fn languages_parse() {
        let (l, u) = parse_languages("ru, es,xx,ru");
        assert_eq!(l, [Lang::Ru, Lang::Es]);
        assert_eq!(u, ["xx"]);
        assert!(parse_languages("").0.is_empty());
    }

    #[test]
    fn vetted_phrases_pass_the_checker() {
        for l in [Lang::Ru, Lang::Es] {
            assert!(l.phrases().len() >= 6);
            for p in l.phrases() {
                assert_eq!(clean_phrase(l, p).as_deref(), Some(*p), "{p}");
            }
            for part in [DayPart::Morning, DayPart::Afternoon, DayPart::Evening] {
                assert!(clean_phrase(l, l.greeting(part)).is_some());
                assert!(clean_phrase(l, l.farewell(part)).is_some());
            }
        }
    }

    #[test]
    fn bad_phrases_are_refused() {
        assert!(clean_phrase(Lang::Ru, "Good luck, team!").is_none());
        assert!(clean_phrase(Lang::Ru, "Сегодня ветка плеера слита в мастер ветку!").is_none());
        assert!(
            clean_phrase(Lang::Es, "Ánimo, equipo!").is_none(),
            "missing ¡"
        );
        assert!(clean_phrase(Lang::Es, "Удачи!").is_none());
        assert_eq!(
            clean_phrase(Lang::Es, "\"¡Ánimo, equipo!\"").as_deref(),
            Some("¡Ánimo, equipo!")
        );
    }

    #[test]
    fn split_finds_the_phrase_line() {
        let (b, p) = split_phrase("Flash! News.\nBack to the music!\nPHRASE: Удачи, друзья!");
        assert_eq!(b, "Flash! News.\nBack to the music!");
        assert_eq!(p.as_deref(), Some("Удачи, друзья!"));
        assert_eq!(split_phrase("Just news.").1, None);
        // L2: the marker inside the last line (seen from the 1.7B model).
        let (b, p) = split_phrase(
            "Flash! The writer track landed. Back to the music! PHRASE: Удачи, друзья!",
        );
        assert_eq!(b, "Flash! The writer track landed. Back to the music!");
        assert_eq!(p.as_deref(), Some("Удачи, друзья!"));
        let (b, p) = split_phrase("Flash! News.\n\n**PHRASE:** ¡Ánimo, equipo!");
        assert_eq!(b, "Flash! News.\n");
        assert_eq!(p.as_deref(), Some("¡Ánimo, equipo!"));
        // A lower-case "phrase:" inside a sentence is just words.
        assert_eq!(split_phrase("His favourite phrase: carry on.").1, None);
    }

    #[test]
    fn greetings_by_hour() {
        assert_eq!(DayPart::of_hour(8), DayPart::Morning);
        assert_eq!(DayPart::of_hour(14), DayPart::Afternoon);
        assert_eq!(DayPart::of_hour(21), DayPart::Evening);
        assert_eq!(DayPart::of_hour(2), DayPart::Evening);
        let t = intro_template(&[Lang::Ru, Lang::Es], DayPart::Evening);
        assert!(t.starts_with("Good evening, ladies and gentlemen! Добрый вечер, друзья! ¡Buenas noches, amigos! This is Samurai Radio"), "{t}");
    }

    #[test]
    fn phrase_choice_is_deterministic_and_near_the_chance() {
        let langs = [Lang::Ru, Lang::Es];
        assert_eq!(
            pick("git-merge-abc", &langs, 0.25),
            pick("git-merge-abc", &langs, 0.25)
        );
        assert_eq!(pick("x", &langs, 0.0), None);
        assert_eq!(pick("x", &[], 1.0), None);
        assert!(pick("x", &langs, 1.0).is_some());
        for chance in [0.1, 0.25, 0.5] {
            let n = 4000;
            let picks: Vec<_> = (0..n)
                .filter_map(|i| pick(&format!("git-merge-{i:016x}"), &langs, chance))
                .collect();
            let rate = picks.len() as f64 / n as f64;
            assert!((rate - chance).abs() < 0.03, "chance {chance}: rate {rate}");
            let ru =
                picks.iter().filter(|p| p.lang == Lang::Ru).count() as f64 / picks.len() as f64;
            assert!((ru - 0.5).abs() < 0.08, "ru share {ru}");
        }
    }
}
