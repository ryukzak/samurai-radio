//! Per-sentence language for the announcer: English most of the time, a few words of Russian
//! and Spanish for the team. Detection is deliberately simple and rule based:
//! - any Cyrillic letter -> Russian;
//! - `¡`, `¿` or `ñ` -> Spanish; an accented vowel (á é í ó ú) plus one common Spanish word, or
//!   two common Spanish words, -> Spanish;
//! - anything else -> English.
//!
//! The `language` setting (auto | en | ru | es) can force one language for the whole text.

use crate::text::{self, Chunk, Split};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    Ru,
    Es,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ru => "ru",
            Lang::Es => "es",
        }
    }
}

/// The `language` setting: detect per sentence, or force one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Force(Lang),
}

/// Choices of the `language` setting, in descriptor order.
pub const CHOICES: &[&str] = &["auto", "en", "ru", "es"];

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim().to_lowercase().as_str() {
            "auto" => Some(Mode::Auto),
            "en" => Some(Mode::Force(Lang::En)),
            "ru" => Some(Mode::Force(Lang::Ru)),
            "es" => Some(Mode::Force(Lang::Es)),
            _ => None,
        }
    }

    pub fn of(self, s: &str) -> Lang {
        match self {
            Mode::Auto => detect(s),
            Mode::Force(l) => l,
        }
    }
}

/// Common Spanish words that are not also everyday English words.
const SPANISH_WORDS: &[&str] = &[
    "hola",
    "amigos",
    "amigas",
    "amigo",
    "amiga",
    "equipo",
    "buenos",
    "buenas",
    "buen",
    "días",
    "dias",
    "noches",
    "tardes",
    "gracias",
    "muchas",
    "muchos",
    "todos",
    "todas",
    "bienvenidos",
    "bienvenidas",
    "señoras",
    "señores",
    "saludos",
    "queridos",
    "queridas",
    "compañeros",
    "nuestro",
    "nuestra",
    "para",
    "el",
    "los",
    "las",
    "del",
    "y",
    "es",
    "está",
    "muy",
    "que",
    "qué",
    "una",
    "con",
    "esta",
    "noche",
];

fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{04FF}' | '\u{0500}'..='\u{052F}')
}

/// Language of one sentence.
pub fn detect(s: &str) -> Lang {
    if s.chars().any(is_cyrillic) {
        return Lang::Ru;
    }
    if s.chars().any(|c| matches!(c, '¡' | '¿' | 'ñ' | 'Ñ')) {
        return Lang::Es;
    }
    let lower = s.to_lowercase();
    let accent = lower
        .chars()
        .any(|c| matches!(c, 'á' | 'é' | 'í' | 'ó' | 'ú'));
    let hits = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty() && SPANISH_WORDS.contains(w))
        .count();
    if hits >= 2 || (accent && hits >= 1) {
        Lang::Es
    } else {
        Lang::En
    }
}

/// Render chunks with their language. With `Split::Sentence` short sentences are merged into a
/// neighbour only when it is in the same language, so a two-word greeting in Spanish is still
/// rendered in Spanish. Other splits take the language of the whole chunk.
pub fn chunks(full_text: &str, split: Split, mode: Mode) -> Vec<(Chunk, Lang)> {
    if split != Split::Sentence {
        return text::chunks(full_text, split)
            .into_iter()
            .map(|c| {
                let l = mode.of(&c.text);
                (c, l)
            })
            .collect();
    }
    let mut out: Vec<(Chunk, Lang)> = Vec::new();
    for p in text::paragraphs(full_text) {
        let sents = text::sentences(&p);
        // Runs of consecutive sentences in one language, each merged on its own.
        let mut runs: Vec<(Lang, Vec<String>)> = Vec::new();
        for s in sents {
            let l = mode.of(&s);
            match runs.last_mut() {
                Some((rl, v)) if *rl == l => v.push(s),
                _ => runs.push((l, vec![s])),
            }
        }
        let merged: Vec<(Lang, String)> = runs
            .into_iter()
            .flat_map(|(l, v)| text::merge_short(v).into_iter().map(move |s| (l, s)))
            .collect();
        let n = merged.len();
        for (i, (l, s)) in merged.into_iter().enumerate() {
            let pause = if i + 1 == n {
                text::PARAGRAPH_PAUSE_MS
            } else {
                text::pause_after(&s)
            };
            out.push((
                Chunk {
                    text: s,
                    pause_ms: pause,
                },
                l,
            ));
        }
    }
    if let Some((last, _)) = out.last_mut() {
        last.pause_ms = 0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_the_default() {
        for s in [
            "Good evening, ladies and gentlemen!",
            "This is Samurai Radio.",
            "The café on Main Street is open.",
            "Los Angeles reports sunshine.",
            "",
        ] {
            assert_eq!(detect(s), Lang::En, "{s}");
        }
    }

    #[test]
    fn cyrillic_is_russian() {
        for s in [
            "Добрый вечер, друзья!",
            "Привет",
            "Samurai Radio говорит.",
            "ё",
        ] {
            assert_eq!(detect(s), Lang::Ru, "{s}");
        }
    }

    #[test]
    fn spanish_markers() {
        for s in [
            "¡Buenas noches, amigos!",
            "¿Qué tal?",
            "Mañana más noticias.",
            "Buenos días, equipo.",    // accent + Spanish words
            "Muchas gracias, amigos.", // three Spanish words, no accent
            "Hola equipo",
        ] {
            assert_eq!(detect(s), Lang::Es, "{s}");
        }
        // One Spanish-looking word in English is still English.
        assert_eq!(detect("Gracias to the whole crew tonight."), Lang::En);
    }

    #[test]
    fn mixed_line_gets_one_language_per_sentence() {
        let t = "Good evening, ladies and gentlemen! Добрый вечер, друзья! ¡Buenas noches, amigos! This is Samurai Radio.";
        let c = chunks(t, Split::Sentence, Mode::Auto);
        let got: Vec<(&str, Lang)> = c.iter().map(|(c, l)| (c.text.as_str(), *l)).collect();
        assert_eq!(
            got,
            [
                ("Good evening, ladies and gentlemen!", Lang::En),
                ("Добрый вечер, друзья!", Lang::Ru),
                ("¡Buenas noches, amigos!", Lang::Es),
                ("This is Samurai Radio.", Lang::En),
            ]
        );
        assert_eq!(c.last().unwrap().0.pause_ms, 0);
        assert!(
            c[..3]
                .iter()
                .all(|(c, _)| c.pause_ms == text::SENTENCE_PAUSE_MS)
        );
    }

    #[test]
    fn short_sentences_merge_only_within_one_language() {
        let c = chunks(
            "¡Hola, equipo! Stay tuned. Привет! Here is the news tonight.",
            Split::Sentence,
            Mode::Auto,
        );
        let got: Vec<(&str, Lang)> = c.iter().map(|(c, l)| (c.text.as_str(), *l)).collect();
        assert_eq!(
            got,
            [
                ("¡Hola, equipo!", Lang::Es),
                ("Stay tuned.", Lang::En),
                ("Привет!", Lang::Ru),
                ("Here is the news tonight.", Lang::En)
            ]
        );
        // Same language: the old merge rule still applies.
        let c = chunks(
            "Hello there. Stay tuned for the news tonight.",
            Split::Sentence,
            Mode::Auto,
        );
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn forced_language_wins() {
        let t = "Good evening! Добрый вечер, друзья! ¡Buenas noches, amigos!";
        for (m, l) in [("en", Lang::En), ("ru", Lang::Ru), ("es", Lang::Es)] {
            let mode = Mode::parse(m).unwrap();
            assert!(
                chunks(t, Split::Sentence, mode)
                    .iter()
                    .all(|(_, x)| *x == l),
                "{m}"
            );
        }
        assert_eq!(Mode::parse("auto"), Some(Mode::Auto));
        assert_eq!(Mode::parse("fr"), None);
        // Forced: one run, so the short greeting merges into its neighbour as before.
        assert_eq!(chunks(t, Split::Sentence, Mode::Force(Lang::En)).len(), 2);
    }

    #[test]
    fn whole_chunk_splits_take_the_chunk_language() {
        let c = chunks(
            "Добрый вечер, друзья! Good evening.",
            Split::None,
            Mode::Auto,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].1, Lang::Ru);
    }
}
