//! Per-sentence language for the announcer: English most of the time, a few words of Russian
//! and Spanish for the team. Detection is deliberately simple and rule based:
//! - any Cyrillic letter -> Russian;
//! - `¡` or `¿` -> Spanish;
//! - a Spanish letter (ñ á é í ó ú) plus one distinctive Spanish word, or two distinctive
//!   Spanish words, -> Spanish;
//! - anything else -> English.
//!
//! Short function words (el, y, es, con, una, que, para, los, ...) never count: they show up in
//! English names ("Con Edison", "Y combinator"). Capitalised words after the first word of the
//! sentence are treated as proper nouns and ignored, letters included ("El Niño", "Una Corp").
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

/// Distinctive Spanish words: not English words and not short function words.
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
    "buena",
    "día",
    "días",
    "dias",
    "noches",
    "noche",
    "tardes",
    "gracias",
    "muchas",
    "muchos",
    "mucha",
    "suerte",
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
    "compañeras",
    "nuestro",
    "nuestra",
    "ánimo",
    "animo",
    "trabajo",
    "vamos",
    "adelante",
    "sigan",
    "tengan",
    "hasta",
    "pronto",
    "mañana",
    "noticias",
];

fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{04FF}' | '\u{0500}'..='\u{052F}')
}

fn is_spanish_letter(c: char) -> bool {
    matches!(c, 'ñ' | 'á' | 'é' | 'í' | 'ó' | 'ú')
}

/// Language of one sentence.
pub fn detect(s: &str) -> Lang {
    if s.chars().any(is_cyrillic) {
        return Lang::Ru;
    }
    if s.chars().any(|c| matches!(c, '¡' | '¿')) {
        return Lang::Es;
    }
    // Words that decide: the first word, plus every later word that is not capitalised (a
    // capitalised word mid-sentence is taken as a proper noun: "El Niño", "Los Angeles").
    let words = s
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .enumerate()
        .filter(|(i, w)| *i == 0 || !w.starts_with(char::is_uppercase))
        .map(|(_, w)| w.to_lowercase());
    let (mut letter, mut hits) = (false, 0);
    for w in words {
        letter |= w.chars().any(is_spanish_letter);
        hits += usize::from(SPANISH_WORDS.contains(&w.as_str()));
    }
    if hits >= 2 || (letter && hits >= 1) {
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
    fn english_with_spanish_looking_names_stays_english() {
        for s in [
            "Con Edison and Una Corp report earnings today.",
            "The ES module loader and Y combinator met.",
            "El Niño returns this winter.",
            "Los Angeles traffic is heavy.",
            "Señor Frog's opens a new café in Buenos Aires.",
            "Shares of Banco Santander rose y-o-y, para analysts.",
            "The team said que sera, sera.",
        ] {
            assert_eq!(detect(s), Lang::En, "{s}");
        }
    }

    #[test]
    fn writer_phrases_keep_their_language() {
        for s in [
            "¡Ánimo, equipo!",
            "¡Buen trabajo, amigos!",
            "¡Adelante, equipo!",
            "¡Mucha suerte, amigos!",
            "¡Hasta pronto, amigos!",
            "¡Sigan así, equipo!",
            "¡Que tengan un buen día!",
            "¡Buenos días, amigos!",
            "¡Buenas tardes, amigos!",
            "¡Buenas noches, amigos!",
            // The same lines without ¡ still read as Spanish.
            "Ánimo, equipo.",
            "Buen trabajo, amigos.",
            "Sigan así, equipo.",
            "Que tengan un buen día, amigos.",
            "Buenas noches, amigos.",
        ] {
            assert_eq!(detect(s), Lang::Es, "{s}");
        }
        for s in [
            "Хорошего дня, команда!",
            "Удачи, друзья!",
            "Так держать, команда!",
            "Отличная работа, друзья!",
            "Вперёд, команда!",
            "До встречи в эфире!",
            "Берегите себя, друзья!",
            "Доброе утро, друзья!",
            "Добрый день, друзья!",
            "Добрый вечер, друзья!",
        ] {
            assert_eq!(detect(s), Lang::Ru, "{s}");
        }
    }

    #[test]
    fn mixed_line_with_names_splits_right() {
        let t = "Con Edison and Una Corp report earnings today. ¡Ánimo, equipo! \
                 El Niño returns this winter. Вперёд, команда! Sigan así, equipo.";
        let c = chunks(t, Split::Sentence, Mode::Auto);
        let got: Vec<(&str, Lang)> = c.iter().map(|(c, l)| (c.text.as_str(), *l)).collect();
        assert_eq!(
            got,
            [
                ("Con Edison and Una Corp report earnings today.", Lang::En),
                ("¡Ánimo, equipo!", Lang::Es),
                ("El Niño returns this winter.", Lang::En),
                ("Вперёд, команда!", Lang::Ru),
                ("Sigan así, equipo.", Lang::Es),
            ]
        );
        // Forced still wins over the names.
        assert!(
            chunks(t, Split::Sentence, Mode::Force(Lang::Es))
                .iter()
                .all(|(_, l)| *l == Lang::Es)
        );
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
