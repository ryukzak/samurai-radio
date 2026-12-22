//! Duets (docs/cast-design.md section 7): two voices in one jingle. 2 to 4 lines, each one
//! speaker, alternating, the lead first; `text` = the lines joined with a blank line.
//!
//! The model is asked for `{"lines": [{"speaker", "text"}, ...], "title"}` ([`SYSTEM_PROMPT`],
//! [`crate::llm::Reply::Lines`]); [`check`] refuses a wrong shape (one retry, then the
//! template). The template ([`Duet::template`]) is 2 lines made from the single-voice template:
//! the facts verbatim, the co-host's line with a gendered phrase in a team language.

use crate::cast::{self, Speaker};
use crate::lang::Lang;
use serde::{Deserialize, Serialize};

pub const MAX_LINES: usize = 4;

/// One line of a duet (script v1 `$defs/line`, without the voice: the plan adds it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub speaker: String,
    pub text: String,
}

/// The lines' texts joined with a blank line: the script's `text`.
pub fn joined(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// What a duet is: who leads, who answers, on which occasion.
#[derive(Debug, Clone, PartialEq)]
pub struct Duet {
    pub lead: Speaker,
    pub cohost: Speaker,
    /// sign_on, sign_off, retro, roundup.
    pub occasion: String,
    /// Team languages (the co-host's line may greet in the first one).
    pub langs: Vec<Lang>,
}

/// The system prompt of a duet: the house style and the `{"lines", "title"}` reply.
pub const SYSTEM_PROMPT: &str = concat!(
    "You write copy for Samurai Radio, a small station whose announcers are original 1930s \
mid-Atlantic AM radio hosts: brisk, warm, a little theatrical, period phrasing.",
    " Reply with ONLY a JSON object, no markdown fences, no prose around it: {\"lines\": \
[{\"speaker\": \"<speaker id>\", \"text\": \"...\"}, ...], \"title\": \"...\"}. Each line's \
\"text\": what that host says aloud: plain English sentences, no markdown, no lists, no emoji, no \
stage directions, no speaker names as labels, no commit hashes, no URLs, no file paths. Use \"...\" \
for a short pause. \"title\": a short headline for the station's display, at most 60 characters, \
plain text. Never invent facts beyond the ones given; you may leave details out."
);

impl Duet {
    /// The lines' order: lead, co-host, lead, co-host.
    pub fn speaker_at(&self, i: usize) -> &Speaker {
        if i.is_multiple_of(2) {
            &self.lead
        } else {
            &self.cohost
        }
    }

    /// What the prompt adds for a duet.
    pub fn request(&self, required: &[&str]) -> String {
        let keep = if required.is_empty() {
            String::new()
        } else {
            format!(
                " The lines together must say these words exactly as written: {}.",
                required
                    .iter()
                    .map(|r| format!("\"{r}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let mut s = format!(
            "\nThis is a TWO-VOICE jingle: write it as a short exchange of 2 to {MAX_LINES} lines \
             between {lead} (speaker id \"{lid}\", {lg}) and {co} (speaker id \"{cid}\", {cg}). \
             The lines alternate and {lcall} speaks first; each line at most two sentences. Light \
             banter around the facts, the facts stay verbatim; they address each other by first \
             name (\"{lcall}\", \"{ccall}\"). Reply with {{\"lines\": [{{\"speaker\": \"{lid}\", \
             \"text\": \"...\"}}, {{\"speaker\": \"{cid}\", \"text\": \"...\"}}], \"title\": \"...\"}}.",
            lead = self.lead.spoken(),
            lid = self.lead.id,
            lg = self.lead.gender.as_str(),
            co = self.cohost.spoken(),
            cid = self.cohost.id,
            cg = self.cohost.gender.as_str(),
            lcall = self.lead.spoken_call(),
            ccall = self.cohost.spoken_call(),
        );
        if let Some(st) = &self.cohost.style {
            s.push_str(&format!(
                " {}'s manner: {}",
                self.cohost.spoken_call(),
                cast::spoken_name(st)
            ));
        }
        s.push_str(&keep);
        s
    }

    /// The template duet: 2 lines from the single-voice template text. The lead reads the
    /// first half of the sentences, the co-host answers and reads the rest (the facts survive
    /// verbatim); a one-sentence template gets the occasion's answer.
    pub fn template(&self, text: &str) -> Vec<Line> {
        let sents = sentences(text);
        // A "..." pause at the cut belongs to neither line.
        let (a, b) = if sents.len() >= 2 {
            let h = sents.len().div_ceil(2);
            let a = sents[..h].join(" ");
            let a = match a.trim_end().strip_suffix("...") {
                Some(x) => x.trim_end().to_string(),
                None => a,
            };
            let b = sents[h..].join(" ");
            let b = match b.trim_start().strip_prefix("...") {
                Some(x) => x.trim_start().to_string(),
                None => b,
            };
            (a, b)
        } else {
            (text.trim().to_string(), String::new())
        };
        let co = &self.cohost;
        let lead = &self.lead;
        let lang_line = self
            .langs
            .first()
            .map(|l| format!(" {}", cast::glad(*l, co.gender)))
            .unwrap_or_default();
        let answer = match self.occasion.as_str() {
            "sign_on" => format!(
                "And I'm {}, right here beside {}.{lang_line}",
                co.spoken(),
                lead.spoken_call()
            ),
            "sign_off" => format!(
                "And from me, {}: thank you for listening, folks.{}",
                co.spoken(),
                self.langs
                    .first()
                    .map(|l| format!(" {}", cast::colleague_ready(*l, lead)))
                    .unwrap_or_default()
            ),
            _ => format!("Right you are, {}!", lead.spoken_call()),
        };
        let second = if b.is_empty() {
            answer
        } else {
            match self.occasion.as_str() {
                "sign_on" | "sign_off" => format!("{answer} {b}"),
                _ => format!("Right you are, {}! {b}", lead.spoken_call()),
            }
        };
        vec![
            Line {
                speaker: lead.id.clone(),
                text: a,
            },
            Line {
                speaker: co.id.clone(),
                text: second,
            },
        ]
    }
}

/// Split into sentences, keeping the end marks ("...", "!", "?", ".") and paragraph breaks as
/// sentence ends.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = vec![];
    for para in text.split("\n\n") {
        let mut cur = String::new();
        let chars: Vec<char> = para.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            cur.push(c);
            let end = matches!(c, '.' | '!' | '?');
            let next_space = chars.get(i + 1).is_none_or(|n| n.is_whitespace());
            if end && next_space {
                // "..." inside a sentence is a pause, not an end, unless a capital follows.
                let pause = c == '.' && cur.ends_with("...");
                let next_cap = chars
                    .get(i + 2)
                    .is_some_and(|n| n.is_uppercase() || matches!(n, '¡' | '¿'));
                if !pause || next_cap {
                    let s = cur.trim().to_string();
                    if !s.is_empty() {
                        out.push(s);
                    }
                    cur.clear();
                }
            }
            i += 1;
        }
        let s = cur.trim().to_string();
        if !s.is_empty() {
            out.push(s);
        }
    }
    out
}

/// A model's duet reply as lines (and its title), or why it is unusable: JSON with 2 to 4
/// lines, known speakers, alternating, the lead first, each line plain spoken text, the whole
/// within the length, every `required` string somewhere in it.
pub fn check(
    raw: &str,
    duet: &Duet,
    target_seconds: f64,
    required: &[&str],
) -> Result<(Vec<Line>, Option<String>), String> {
    #[derive(Deserialize)]
    struct Reply {
        lines: Vec<Line>,
        #[serde(default)]
        title: Option<String>,
    }
    let t = raw.trim();
    let (a, b) = (t.find('{'), t.rfind('}'));
    let r: Reply = match (a, b) {
        (Some(a), Some(b)) if a < b => serde_json::from_str(&t[a..=b])
            .map_err(|e| format!("duet reply is not the lines JSON: {e}"))?,
        _ => return Err("duet reply has no JSON object".into()),
    };
    if !(2..=MAX_LINES).contains(&r.lines.len()) {
        return Err(format!(
            "duet has {} lines, want 2 to {MAX_LINES}",
            r.lines.len()
        ));
    }
    let mut lines = vec![];
    for (i, l) in r.lines.iter().enumerate() {
        let want = duet.speaker_at(i);
        if l.speaker != want.id {
            return Err(format!(
                "duet line {} is by {:?}, want {:?} (alternating, {} first)",
                i + 1,
                l.speaker,
                want.id,
                duet.lead.id
            ));
        }
        if crate::speak::meta_talk(&l.text) {
            return Err(format!("duet line {} talks about the task", i + 1));
        }
        let text = clean_line(&l.text).ok_or(format!("duet line {} is empty", i + 1))?;
        lines.push(Line {
            speaker: l.speaker.clone(),
            text: crate::numbers::tidy_punct(&crate::numbers::spell_digits(&text, required)),
        });
    }
    let all = joined(&lines);
    if crate::speak::sanitize(&all, target_seconds).is_none() {
        return Err("duet too long or too short".into());
    }
    if let Some(r) = required.iter().find(|r| !all.contains(*r)) {
        return Err(format!("duet leaves out {r:?}"));
    }
    let title = r.title.as_deref().and_then(crate::headline::clean);
    Ok((lines, title))
}

/// One line as plain spoken text (one paragraph), or `None` when nothing speakable is left.
fn clean_line(raw: &str) -> Option<String> {
    let t = raw.replace("\n\n", " ");
    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t
        .trim_matches(|c| c == '"' || c == '\u{201c}' || c == '\u{201d}')
        .trim();
    match crate::speak::sanitize(t, 60.0) {
        Some(s) => Some(s.replace("\n\n", " ")),
        // Shorter than the bulletin minimum ("Not one, Hanzo?"): kept when it has letters.
        None if !t.is_empty()
            && t.chars().any(|c| c.is_alphabetic())
            && t.split_whitespace().count() <= 60
            && !t.contains(['*', '#', '`', '<', '>']) =>
        {
            Some(t.to_string())
        }
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cast::Station;

    fn duet(occ: &str, langs: Vec<Lang>) -> Duet {
        let st = Station::default();
        Duet {
            lead: st.speakers[0].clone(),
            cohost: st.speakers[1].clone(),
            occasion: occ.into(),
            langs,
        }
    }

    #[test]
    fn sentences_split() {
        assert_eq!(
            sentences("Hello there. Twelve merges... and a release! Good?\n\nBye now."),
            vec![
                "Hello there.",
                "Twelve merges... and a release!",
                "Good?",
                "Bye now."
            ]
        );
    }

    #[test]
    fn template_is_two_alternating_lines_with_the_facts() {
        let d = duet("retro", vec![]);
        let l =
            d.template("Twelve merges today. One release. The build is green. Have a good night.");
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].speaker.as_str(), l[1].speaker.as_str()),
            ("kenta", "kaede")
        );
        assert_eq!(l[0].text, "Twelve merges today. One release.");
        assert_eq!(
            l[1].text,
            "Right you are, Hanzo! The build is green. Have a good night."
        );
        let l = d.template("Word from the workshop ... At sansara, a merge. ... At codegen, a fix. ... Back to the music!");
        assert_eq!(l[0].text, "Word from the workshop ... At sansara, a merge.");
        assert_eq!(
            l[1].text,
            "Right you are, Hanzo! At codegen, a fix. ... Back to the music!"
        );
        let d = duet("sign_on", vec![Lang::Ru]);
        let l = d.template("Good morning, this is Samurai Radio.");
        assert_eq!(
            l[1].text,
            "And I'm Gogo Yubari, right here beside Hanzo. Я рада быть с вами!"
        );
        // A male co-host: the masculine form.
        let st = Station::default();
        let d = Duet {
            lead: st.speakers[1].clone(),
            cohost: st.speakers[0].clone(),
            occasion: "sign_on".into(),
            langs: vec![Lang::Es],
        };
        let l = d.template("Good morning.");
        assert!(
            l[1].text.ends_with("¡Encantado de estar con ustedes!"),
            "{}",
            l[1].text
        );
        assert_eq!(l[0].speaker, "kaede");
    }

    #[test]
    fn check_accepts_good_and_refuses_bad_shapes() {
        let d = duet("retro", vec![]);
        let good = r#"{"lines":[{"speaker":"kenta","text":"Well, Kaede, that's the week: twelve merges!"},
            {"speaker":"kaede","text":"Not one red build, Kenta?"},
            {"speaker":"kenta","text":"Not one, folks!"}], "title":"A fine week"}"#;
        let (l, t) = check(good, &d, 35.0, &[]).unwrap();
        assert_eq!(l.len(), 3);
        assert_eq!(t.as_deref(), Some("A fine week"));
        assert!(joined(&l).contains("\n\nNot one red build"));
        let one = r#"{"lines":[{"speaker":"kenta","text":"Only me here today, folks."}]}"#;
        assert!(check(one, &d, 35.0, &[]).unwrap_err().contains("1 lines"));
        let five = format!(
            "{{\"lines\":[{}]}}",
            (0..5)
                .map(|i| format!(
                    "{{\"speaker\":\"{}\",\"text\":\"Line number {i} here.\"}}",
                    if i % 2 == 0 { "kenta" } else { "kaede" }
                ))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(check(&five, &d, 35.0, &[]).is_err());
        let wrong_lead = r#"{"lines":[{"speaker":"kaede","text":"Me first, Kenta."},{"speaker":"kenta","text":"Fine by me, Kaede."}]}"#;
        assert!(
            check(wrong_lead, &d, 35.0, &[])
                .unwrap_err()
                .contains("kenta")
        );
        let same = r#"{"lines":[{"speaker":"kenta","text":"Me first."},{"speaker":"kenta","text":"Me again."}]}"#;
        assert!(check(same, &d, 35.0, &[]).is_err());
        let stranger = r#"{"lines":[{"speaker":"kenta","text":"Hello there."},{"speaker":"zed","text":"Hi there."}]}"#;
        assert!(check(stranger, &d, 35.0, &[]).is_err());
        assert!(check("not json", &d, 35.0, &[]).is_err());
        assert!(
            check(good, &d, 35.0, &["sansara"])
                .unwrap_err()
                .contains("sansara")
        );
    }
}
