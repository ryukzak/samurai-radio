//! Text preparation: split a script into chunks that are rendered one at a time.
//!
//! Contract (script.v1): plain text, `...` = short pause, blank line = longer pause.
//! Qwen3-TTS drifts and occasionally fails to stop on long inputs, so long scripts are
//! rendered sentence by sentence and the audio is concatenated with explicit pauses.

/// How to cut the text into render chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Split {
    /// One chunk per sentence (very short sentences are merged into a neighbour).
    Sentence,
    /// One chunk per paragraph (blank-line separated).
    Paragraph,
    /// The whole text in one pass.
    None,
}

/// A piece of text to render, followed by a pause.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub text: String,
    /// Silence to insert after this chunk, in milliseconds (0 for the last chunk).
    pub pause_ms: u32,
}

/// Pause after an ordinary sentence end.
pub const SENTENCE_PAUSE_MS: u32 = 220;
/// Pause after a chunk that ends in an ellipsis ("...").
pub const ELLIPSIS_PAUSE_MS: u32 = 450;
/// Pause at a paragraph break (blank line).
pub const PARAGRAPH_PAUSE_MS: u32 = 700;
/// Sentences with fewer words than this are merged into the next one (or the previous one
/// at the end of a paragraph): single-word renders sound clipped and waste a model call.
pub const MIN_WORDS: usize = 3;

const ABBREVIATIONS: &[&str] = &[
    "mr.", "mrs.", "ms.", "dr.", "st.", "jr.", "sr.", "prof.", "vs.", "etc.", "e.g.", "i.e.",
    "no.", "mt.", "ft.", "approx.", "dept.", "inc.", "ltd.", "co.",
];

/// Latin macron vowels (romanized Japanese: "Hanzō") as plain ones: the writer already
/// spells the cast's names plain in spoken text; this catches a model that did not.
pub fn fold_macrons(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ā' => 'a',
            'ē' => 'e',
            'ī' => 'i',
            'ō' => 'o',
            'ū' => 'u',
            'Ā' => 'A',
            'Ē' => 'E',
            'Ī' => 'I',
            'Ō' => 'O',
            'Ū' => 'U',
            c => c,
        })
        .collect()
}

/// Normalize whitespace and typography the tokenizer handles poorly, and fold macron vowels.
pub fn normalize(text: &str) -> String {
    let t = fold_macrons(text)
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"")
        .replace('\u{2026}', "...")
        .replace("\r\n", "\n");
    // Collapse runs of spaces/tabs inside lines; keep newlines for paragraph detection.
    t.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the model is given for one chunk: the text made easy to speak. Glitches cluster on
/// text a person would not read out as written, so: a leading speaker label ("Hattori Hanzo:")
/// is dropped, `...` inside a chunk becomes a comma and at its end a full stop (the chunk's
/// pause already stands for it), a dash a comma, and file names and web addresses are spelled
/// out ("health-samurai.io" -> "health samurai dot io", "playlist.json" -> "playlist dot json").
pub fn speakable(chunk: &str) -> String {
    let mut t = drop_label(chunk.trim()).to_string();
    t = t.replace('\u{2026}', "...");
    while t.contains("....") {
        t = t.replace("....", "...");
    }
    // A trailing ellipsis (before closing quotes) is a full stop; inside, a comma.
    let body = t.trim_end_matches(['"', '\'', ')', ']']);
    let tail = t[body.len()..].to_string();
    let body = match body.strip_suffix("...") {
        Some(b) => format!("{}.", b.trim_end().trim_end_matches([',', ';'])),
        None => body.to_string(),
    };
    t = body
        .replace(" ... ", ", ")
        .replace("... ", ", ")
        .replace(" ...", ",")
        .replace("...", ", ")
        + &tail;
    t = t
        .replace(" \u{2014} ", ", ")
        .replace('\u{2014}', ", ")
        .replace(" -- ", ", ");
    let words: Vec<String> = t
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(spell_address)
        .collect();
    words.join(" ").replace(" ,", ",").replace(",,", ",")
}

/// "Hattori Hanzo: Samurai Radio..." -> "Samurai Radio...": two or three capitalized words
/// and a colon at the very start, followed by more text.
fn drop_label(t: &str) -> &str {
    let Some((label, rest)) = t.split_once(':') else {
        return t;
    };
    let words: Vec<&str> = label.split_whitespace().collect();
    let named = (2..=3).contains(&words.len())
        && words.iter().all(|w| {
            w.chars().next().is_some_and(char::is_uppercase)
                && w.chars()
                    .all(|c| c.is_alphabetic() || c == '-' || c == '\'')
        });
    let rest = rest.trim_start();
    if named && !rest.is_empty() && label.len() == label.trim_start().len() {
        rest
    } else {
        t
    }
}

/// One word: a file name or web address spelled out ("dot"; hyphens and underscores as
/// spaces). Numbers ("2.14") and abbreviations ("e.g.") stay as they are.
fn spell_address(w: &str) -> String {
    let lead = w.len() - w.trim_start_matches(['(', '"', '\'']).len();
    let core = w[lead..].trim_end_matches(['.', ',', '!', '?', ';', ':', ')', '"', '\'']);
    let tail = &w[lead + core.len()..];
    let parts: Vec<&str> = core.split('.').collect();
    let wordy = |p: &str| p.chars().filter(|c| c.is_alphabetic()).count() >= 2;
    let last = parts.last().copied().unwrap_or_default();
    let address = parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty() && wordy(p))
        && (2..=6).contains(&last.len())
        && last.chars().all(|c| c.is_ascii_lowercase());
    if !address {
        return w.replace('_', " ");
    }
    let spoken = parts
        .iter()
        .map(|p| p.replace(['-', '_'], " "))
        .collect::<Vec<_>>()
        .join(" dot ");
    format!("{}{spoken}{tail}", &w[..lead])
}

/// Split into paragraphs on blank lines. Single newlines are treated as spaces.
pub fn paragraphs(text: &str) -> Vec<String> {
    let norm = normalize(text);
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for line in norm.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                out.push(cur.join(" "));
                cur.clear();
            }
        } else {
            cur.push(line.trim());
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

fn is_abbreviation(word: &str) -> bool {
    let w = word.trim_start_matches(['"', '\'', '(']).to_lowercase();
    ABBREVIATIONS.contains(&w.as_str())
}

/// Split one paragraph into sentences.
///
/// A sentence ends at `.`, `!` or `?` (plus any closing quotes/brackets) followed by whitespace
/// and a word that starts with an uppercase letter, a digit or an opening quote (or the Spanish
/// `¡`/`¿`). So
/// "the crew... and do keep" stays together, "2.14" never splits, and "Mr. Smith" is protected
/// by the abbreviation list.
pub fn sentences(paragraph: &str) -> Vec<String> {
    let words: Vec<&str> = paragraph.split_whitespace().collect();
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        cur.push(w);
        let core = w.trim_end_matches(['"', '\'', ')', ']']);
        let ends = core.ends_with(['.', '!', '?']);
        if !ends || is_abbreviation(core) {
            continue;
        }
        let next_starts_sentence = match words.get(i + 1) {
            None => true,
            Some(n) => n
                .chars()
                .find(|c| !matches!(c, '"' | '\'' | '(' | '[' | '¡' | '¿' | '«'))
                .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit()),
        };
        if next_starts_sentence {
            out.push(cur.join(" "));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

/// Merge sentences shorter than `MIN_WORDS` into the following sentence (or the previous one
/// if it is the last of the paragraph).
pub fn merge_short(sents: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut carry: Option<String> = None;
    for s in sents {
        let s = match carry.take() {
            Some(c) => format!("{c} {s}"),
            None => s,
        };
        if word_count(&s) < MIN_WORDS {
            carry = Some(s);
        } else {
            out.push(s);
        }
    }
    if let Some(c) = carry {
        match out.last_mut() {
            Some(last) => {
                last.push(' ');
                last.push_str(&c);
            }
            None => out.push(c),
        }
    }
    out
}

pub fn pause_after(text: &str) -> u32 {
    let t = text.trim_end_matches(['"', '\'', ')', ']']);
    if t.ends_with("...") || t.ends_with('\u{2014}') || t.ends_with('-') {
        ELLIPSIS_PAUSE_MS
    } else {
        SENTENCE_PAUSE_MS
    }
}

/// Re-base a chunk pause on a configured sentence pause, keeping the extra length that
/// `...` and blank lines get: 220 -> sp, 450 -> sp + 230, 700 -> sp + 480, 0 stays 0.
pub fn scale_pause(pause_ms: u32, sentence_pause_ms: u32) -> u32 {
    if pause_ms == 0 {
        0
    } else {
        sentence_pause_ms + pause_ms.saturating_sub(SENTENCE_PAUSE_MS)
    }
}

/// Cut `text` into render chunks with the pause that follows each one.
pub fn chunks(text: &str, split: Split) -> Vec<Chunk> {
    let paras = paragraphs(text);
    let mut out: Vec<Chunk> = Vec::new();
    match split {
        Split::None => {
            let joined = paras.join(" ");
            if !joined.is_empty() {
                out.push(Chunk {
                    text: joined,
                    pause_ms: 0,
                });
            }
        }
        Split::Paragraph => {
            for p in paras {
                out.push(Chunk {
                    text: p,
                    pause_ms: PARAGRAPH_PAUSE_MS,
                });
            }
        }
        Split::Sentence => {
            for p in paras {
                let sents = merge_short(sentences(&p));
                let n = sents.len();
                for (i, s) in sents.into_iter().enumerate() {
                    let pause = if i + 1 == n {
                        PARAGRAPH_PAUSE_MS
                    } else {
                        pause_after(&s)
                    };
                    out.push(Chunk {
                        text: s,
                        pause_ms: pause,
                    });
                }
            }
        }
    }
    if let Some(last) = out.last_mut() {
        last.pause_ms = 0;
    }
    out
}

/// Upper bound on generated codec frames for a chunk (12.5 frames per second).
///
/// Announcers speak ~15 characters per second; allow 2.5x that plus 4 s of slack. This stops a
/// chunk that never emits EOS from babbling for the model's full 164 s budget, and it sizes the
/// pre-allocated KV cache.
pub fn max_frames_for(text: &str) -> usize {
    let chars = text.chars().count() as f64;
    let seconds = 4.0 + chars / 6.0;
    ((seconds * 12.5).ceil() as usize).clamp(50, 2048)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_pause_keeps_extra_length() {
        assert_eq!(scale_pause(SENTENCE_PAUSE_MS, 300), 300);
        assert_eq!(scale_pause(ELLIPSIS_PAUSE_MS, 300), 530);
        assert_eq!(scale_pause(PARAGRAPH_PAUSE_MS, 0), 480);
        assert_eq!(scale_pause(0, 300), 0);
        assert_eq!(
            scale_pause(SENTENCE_PAUSE_MS, SENTENCE_PAUSE_MS),
            SENTENCE_PAUSE_MS
        );
    }

    const S1: &str = "Good evening, ladies and gentlemen, and welcome \u{2014} welcome! \u{2014} to Samurai Radio, broadcasting live from the engine room of your very own code. Stay tuned, folks!";

    #[test]
    fn spanish_openers_and_cyrillic_start_sentences() {
        assert_eq!(
            sentences("Good evening! Добрый вечер, друзья! ¡Buenas noches! ¿Qué tal? Bye."),
            [
                "Good evening!",
                "Добрый вечер, друзья!",
                "¡Buenas noches!",
                "¿Qué tal?",
                "Bye."
            ]
        );
    }

    #[test]
    fn splits_simple_sentences() {
        let s = sentences("Hello there. How are you? Fine!");
        assert_eq!(s, vec!["Hello there.", "How are you?", "Fine!"]);
    }

    #[test]
    fn ellipsis_followed_by_lowercase_does_not_split() {
        let s = sentences(
            "Three cheers for the crew... and do keep those tests green, won't you? Ha-HA!",
        );
        assert_eq!(
            s,
            vec![
                "Three cheers for the crew... and do keep those tests green, won't you?",
                "Ha-HA!"
            ]
        );
    }

    #[test]
    fn version_numbers_and_abbreviations_do_not_split() {
        let s = sentences("Version 2.14.1 shipped today. Mr. Tanaka approved it, e.g. Twice.");
        assert_eq!(
            s,
            vec![
                "Version 2.14.1 shipped today.",
                "Mr. Tanaka approved it, e.g. Twice."
            ]
        );
    }

    #[test]
    fn exclamation_before_lowercase_or_dash_stays_together() {
        // "welcome! — to" continues the sentence.
        let s = sentences(&normalize(S1));
        assert_eq!(s.len(), 2, "{s:?}");
        assert!(s[0].ends_with("very own code."));
        assert_eq!(s[1], "Stay tuned, folks!");
    }

    #[test]
    fn closing_quotes_are_kept_with_sentence() {
        let s = sentences("He said \"Extra, extra!\" Then he left.");
        assert_eq!(s, vec!["He said \"Extra, extra!\"", "Then he left."]);
    }

    #[test]
    fn short_sentences_merge_forward_and_last_merges_back() {
        let c = chunks(
            "Oh dear. The nightly build has fallen over. Calm down.",
            Split::Sentence,
        );
        let texts: Vec<_> = c.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["Oh dear. The nightly build has fallen over. Calm down."]
        );
        let c = chunks(
            "Extra! A pull request has been merged into main. Three cheers for the crew!",
            Split::Sentence,
        );
        let texts: Vec<_> = c.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "Extra! A pull request has been merged into main.",
                "Three cheers for the crew!"
            ]
        );
    }

    #[test]
    fn paragraphs_and_pauses() {
        let text = "First news item is here. It has two sentences...\n\nSecond paragraph starts now. Done and dusted, folks!\n";
        let c = chunks(text, Split::Sentence);
        assert_eq!(c.len(), 4);
        assert_eq!(c[0].pause_ms, SENTENCE_PAUSE_MS);
        assert_eq!(c[1].pause_ms, PARAGRAPH_PAUSE_MS);
        assert_eq!(c[2].pause_ms, SENTENCE_PAUSE_MS);
        assert_eq!(c[3].pause_ms, 0);
        let c = chunks(text, Split::Paragraph);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].pause_ms, PARAGRAPH_PAUSE_MS);
        let c = chunks(text, Split::None);
        assert_eq!(c.len(), 1);
        assert!(c[0].text.contains("sentences... Second paragraph"));
    }

    #[test]
    fn ellipsis_end_gets_longer_pause() {
        let c = chunks("Wait for it, folks... Here it comes now!", Split::Sentence);
        assert_eq!(c.len(), 2, "{c:?}");
        assert_eq!(c[0].pause_ms, ELLIPSIS_PAUSE_MS);
    }

    #[test]
    fn macron_vowels_read_plain() {
        assert_eq!(
            normalize("Over to you, Hattori Hanzō! Ōsaka, Tōkyō."),
            "Over to you, Hattori Hanzo! Osaka, Tokyo."
        );
        // Spanish and Russian letters stay.
        assert_eq!(normalize("¡Señora! Гого Юбари"), "¡Señora! Гого Юбари");
    }

    #[test]
    fn normalize_typography() {
        assert_eq!(
            normalize("It\u{2019}s  \u{201C}fine\u{201D}\u{2026}"),
            "It's \"fine\"..."
        );
        assert_eq!(paragraphs("a\nb\n\n\n c "), vec!["a b", "c"]);
    }

    #[test]
    fn empty_text_gives_no_chunks() {
        assert!(chunks("  \n\n ", Split::Sentence).is_empty());
        assert!(chunks("", Split::None).is_empty());
    }

    #[test]
    fn frame_cap_scales_and_clamps() {
        assert_eq!(max_frames_for(""), 50);
        let short = max_frames_for("Stay tuned, folks!");
        let long = max_frames_for(&"word ".repeat(200));
        assert!(short < long);
        assert_eq!(max_frames_for(&"x".repeat(100_000)), 2048);
        // 150 chars ~ 10 s of speech -> cap must allow at least 20 s.
        assert!(max_frames_for(&"x".repeat(150)) as f64 / 12.5 >= 20.0);
    }

    #[test]
    fn speakable_text_for_the_model() {
        assert_eq!(
            speakable("Hattori Hanzo: Samurai Radio just updated! Music follows."),
            "Samurai Radio just updated! Music follows."
        );
        assert_eq!(
            speakable("Flash: the build is green."),
            "Flash: the build is green."
        );
        assert_eq!(
            speakable("Contracts now randomize hosts per run ... fair, fresh, no repeats."),
            "Contracts now randomize hosts per run, fair, fresh, no repeats."
        );
        assert_eq!(speakable("And then the crew..."), "And then the crew.");
        assert_eq!(speakable("Wait for it...\""), "Wait for it.\"");
        assert_eq!(
            speakable("The portal links shifted to health-samurai.io. Thanks to Ivan."),
            "The portal links shifted to health samurai dot io. Thanks to Ivan."
        );
        assert_eq!(
            speakable("Playlist details live in playlist.json, see?"),
            "Playlist details live in playlist dot json, see?"
        );
        assert_eq!(
            speakable("Version 2.14 ships, e.g. today."),
            "Version 2.14 ships, e.g. today."
        );
        assert_eq!(speakable("the new_flag is on"), "the new flag is on");
        assert_eq!(speakable("Hold on \u{2014} news!"), "Hold on, news!");
    }
}
