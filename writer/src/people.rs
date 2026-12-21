//! T3d: the people behind a story, as names an announcer can say.
//!
//! Everything comes from the data (git authors, `Co-authored-by` trailers, `.mailmap`, the GitHub
//! PR author); no name is ever written into the code or the prompts. A [`Person`] is one
//! contributor as git knows them (mailmap applied, the best name seen for the same email); the
//! [`Namer`] turns people into speakable first names with the `[writer.people]` config applied
//! (`aliases` and `never_name`).
//!
//! Emails are only used to tell people apart and to derive a name when nothing better is known:
//! they are never printed ([`Person`]'s `Debug` leaves them out) and never reach a prompt.

use crate::gitlog::GitEvent;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// `[writer.people]` in config.toml.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PeopleCfg {
    /// (who, spoken name): `who` is a git name, a first name, an email, its local part or a
    /// GitHub login (case is ignored).
    pub aliases: Vec<(String, String)>,
    /// People who prefer not to be named on air (same forms as alias keys).
    pub never_name: Vec<String>,
}

/// Most names a roundup says before "and friends".
pub const CREW_MAX: usize = 3;

/// One contributor to a story.
#[derive(Clone, PartialEq, Eq)]
pub struct Person {
    /// The best name known: a real name when any commit with the same email has one, else the
    /// raw git name (may be a handle or an email-like string).
    pub name: String,
    /// Lower-case identities to match aliases and `never_name` against: the name, the email, the
    /// email's local part, a GitHub login.
    pub keys: Vec<String>,
    /// Commits (or co-authored commits) in the story; 0 for the merger / tagger only.
    pub commits: usize,
}

impl std::fmt::Debug for Person {
    // Never the keys: they hold emails.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Person({:?}, {})", self.name, self.commits)
    }
}

const AI_NAMES: [&str; 12] = [
    "claude",
    "claude code",
    "anthropic",
    "copilot",
    "github copilot",
    "chatgpt",
    "openai",
    "codex",
    "gemini",
    "cursor",
    "cursor agent",
    "devin",
];

/// Bots and AI co-authors: never credited on air. `[bot]` names, single-word names ending in
/// "bot" (dependabot, renovate-bot), CI accounts, and AI assistants (an AI name with a noreply or
/// vendor address, or with no address; "Claude Dupont <claude@dupont.fr>" is a person).
pub fn is_bot(name: &str, email: &str) -> bool {
    let n = name.trim().to_lowercase();
    let e = email.trim().to_lowercase();
    let local = e.split('@').next().unwrap_or("");
    if n.contains("[bot]") || e.contains("[bot]") {
        return true;
    }
    if !n.contains(' ') && (n.ends_with("bot") || n.ends_with("-bot")) && n.len() > 3 {
        return true;
    }
    if matches!(
        n.as_str(),
        "github-actions" | "github actions" | "renovate" | "github" | "gitlab" | "ci" | "jenkins"
    ) {
        return true;
    }
    if local.ends_with("bot") && local.len() > 3 && !local.contains('.') {
        return true;
    }
    // AI coding agents commit from their vendor's domain (cursoragent@cursor.com, ...).
    if e == "noreply@github.com"
        || [
            "@anthropic.com",
            "@openai.com",
            "@cursor.com",
            "@cursor.sh",
            "@devin.ai",
            "@codeium.com",
        ]
        .iter()
        .any(|d| e.ends_with(d))
        || n.ends_with(" agent")
    {
        return true;
    }
    let ai = AI_NAMES.contains(&n.as_str())
        || AI_NAMES.iter().any(|a| {
            n.starts_with(&format!("{a} "))
                && n.split_whitespace().count() <= 4
                && n.split_whitespace().skip(1).all(|w| {
                    w.chars().any(|c| c.is_ascii_digit())
                        || [
                            "opus",
                            "sonnet",
                            "haiku",
                            "code",
                            "agent",
                            "assistant",
                            "ai",
                        ]
                        .contains(&w)
                })
        });
    ai && (e.is_empty() || e.contains("noreply") || e.contains("no-reply"))
}

/// Whether a git name reads like a person's name ("Ivan Petrov", "Ivan") rather than a handle
/// or an address ("ryukzak", "ivan_p", "nino.beridze@x.io").
pub fn looks_real(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() || n.contains('@') || !n.chars().any(char::is_alphabetic) {
        return false;
    }
    if n.split_whitespace().count() >= 2 {
        return true;
    }
    let first = n.chars().next().unwrap_or(' ');
    first.is_uppercase()
        && n.chars()
            .all(|c| c.is_alphabetic() || c == '-' || c == '\'')
}

fn capital_word(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f
            .to_uppercase()
            .chain(c.flat_map(char::to_lowercase))
            .collect(),
        None => String::new(),
    }
}

/// The local part of an address, with GitHub's `12345+login@users.noreply.github.com` giving the
/// login.
pub fn email_handle(email: &str) -> Option<String> {
    let local = email.trim().split('@').next()?.trim();
    let local = local.rsplit('+').next().unwrap_or(local);
    (!local.is_empty()).then(|| local.to_string())
}

/// A speakable name from a handle or an email local part: "nino.beridze" -> "Nino",
/// "ivan_p" -> "Ivan", "ryukzak" -> "Ryukzak", "ivanPetrov" -> "Ivan", "jdoe42" -> "Jdoe".
pub fn from_handle(h: &str) -> Option<String> {
    let h = if h.contains('@') {
        email_handle(h)?
    } else {
        h.trim().to_string()
    };
    // camelCase: cut at the first lower -> upper step.
    let mut cut = h.clone();
    let cs: Vec<char> = h.chars().collect();
    for i in 1..cs.len() {
        if cs[i - 1].is_lowercase() && cs[i].is_uppercase() {
            cut = cs[..i].iter().collect();
            break;
        }
    }
    let pieces: Vec<&str> = cut
        .split(|c: char| !c.is_alphabetic())
        .filter(|p| !p.is_empty())
        .collect();
    let best = pieces
        .iter()
        .find(|p| p.chars().count() >= 2)
        .or(pieces.first())?;
    Some(capital_word(best))
}

/// The first name to say: "Ivan Petrov" -> "Ivan", "Petrov, Ivan" -> "Ivan", the first word of
/// two letters or more ("J. Robert Smith" -> "Robert"); a handle or an address goes through
/// [`from_handle`].
pub fn first_name(name: &str) -> Option<String> {
    let n = name.trim();
    if !looks_real(n) {
        return from_handle(n);
    }
    let n = match n.split_once(',') {
        Some((last, first)) if !first.trim().is_empty() && !last.contains(' ') => first.trim(),
        _ => n,
    };
    let word = |w: &str| {
        w.trim_matches(|c: char| !(c.is_alphabetic() || c == '-' || c == '\''))
            .to_string()
    };
    let words: Vec<String> = n.split_whitespace().map(word).collect();
    let pick = words
        .iter()
        .find(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2)
        .or(words.first())?;
    if pick.is_empty() {
        return None;
    }
    // Keep the person's own casing ("McKenzie", "Jean-Luc"), only raise a lower-case start.
    let mut c = pick.chars();
    let f = c.next()?;
    Some(f.to_uppercase().chain(c).collect())
}

/// "Name <email>" (a `Co-authored-by` value) -> (name, email).
pub fn parse_contact(s: &str) -> Option<(String, String)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    match (s.find('<'), s.rfind('>')) {
        (Some(a), Some(b)) if b > a => {
            Some((s[..a].trim().to_string(), s[a + 1..b].trim().to_string()))
        }
        _ => Some((s.to_string(), String::new())),
    }
}

/// The better of two names for one email: a real name beats a handle; else the first seen.
pub fn better(a: &str, b: &str) -> bool {
    looks_real(a) && !looks_real(b)
}

/// People from raw (name, email, commits) contributions, most commits first (ties: first seen).
/// Bots are left out. A name that is a handle or an address takes the `best` name the repo knows
/// for the same email (email -> best name); a real name is kept (a shared address like
/// team@x.io never folds two real people into one). One person per name, and per email unless
/// both names are real.
pub fn gather(raw: &[(String, String, usize)], best: &HashMap<String, String>) -> Vec<Person> {
    let mut v: Vec<Person> = Vec::new();
    for (name, email, n) in raw {
        if is_bot(name, email) {
            continue;
        }
        let e = email.trim().to_lowercase();
        let name = if looks_real(name) {
            name.trim().to_string()
        } else {
            best.get(&e)
                .filter(|b| !b.is_empty())
                .cloned()
                .unwrap_or_else(|| name.trim().to_string())
        };
        if name.is_empty() || is_bot(&name, email) {
            continue;
        }
        let mut keys = vec![name.to_lowercase()];
        if !e.is_empty() {
            keys.push(e.clone());
            if let Some(h) = email_handle(&e) {
                keys.push(h);
            }
        }
        let same = v.iter_mut().find(|p| {
            p.name.eq_ignore_ascii_case(&name)
                || (!e.is_empty()
                    && p.keys.contains(&e)
                    && !(looks_real(&name) && looks_real(&p.name)))
        });
        match same {
            Some(p) => {
                p.commits += n;
                if better(&name, &p.name) {
                    p.name = name.clone();
                }
                for k in keys {
                    if !p.keys.contains(&k) {
                        p.keys.push(k);
                    }
                }
            }
            None => v.push(Person {
                name,
                keys,
                commits: *n,
            }),
        }
    }
    // Stable: equal counts keep their order.
    v.sort_by_key(|p| std::cmp::Reverse(p.commits));
    v
}

/// "Ivan", "Ivan and Nino", "Ivan, Nino and Anna", "Ivan, Nino, Anna and friends".
pub fn crew_phrase(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        n if n <= CREW_MAX => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
        _ => format!("{} and friends", names[..CREW_MAX].join(", ")),
    }
}

/// One spoken credit sentence for a story, phrased by `seed` so it varies between scripts.
pub fn credit(names: &[String], seed: &str) -> String {
    if names.is_empty() {
        return String::new();
    }
    let who = crew_phrase(names);
    let h = seed
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    match h % 5 {
        0 => format!("Hats off to {who}!"),
        1 => format!("That fine work comes from {who}."),
        2 => format!("Our thanks to {who} for that one."),
        3 => format!("Credit where it is due: {who}."),
        _ => format!("Tip your hats to {who}, folks."),
    }
}

/// The prompt rule for naming people (empty when nobody is known).
pub fn prompt_rule(names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    format!(
        "Who did it: {}. Credit them by these first names, naturally and once or twice (\"thanks \
         to ...\", \"... has done it again\"), not in every sentence; never invent other names.",
        crew_phrase(names)
    )
}

/// The prompt rule for a roundup's crew.
pub fn crew_rule(names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let shown: Vec<String> = names.iter().take(CREW_MAX).cloned().collect();
    format!(
        "The main contributors: {}{}. Name them once, naturally (at most {CREW_MAX} names{}), and \
         you may credit an item's person in its sentence; not every sentence; never invent other \
         names.",
        shown.join(", "),
        if names.len() > CREW_MAX {
            " (and others)"
        } else {
            ""
        },
        if names.len() > CREW_MAX {
            ", then \"and friends\""
        } else {
            ""
        },
    )
}

/// Speakable names with the `[writer.people]` config, plus the GitHub PR author when `gh` is
/// allowed (online).
pub struct Namer {
    pub cfg: PeopleCfg,
    /// Ask `gh` for a merged PR's author (off when offline).
    pub gh: bool,
    /// The `gh` binary (default: `gh` on PATH); tests point it at a stub.
    pub gh_bin: Option<PathBuf>,
    /// (repo, PR) -> the author, looked up once per run.
    cache: Mutex<HashMap<(String, u32), Option<Person>>>,
}

impl Default for Namer {
    fn default() -> Self {
        Namer::new(PeopleCfg::default(), false)
    }
}

impl Namer {
    pub fn new(cfg: PeopleCfg, gh: bool) -> Self {
        Namer {
            cfg,
            gh,
            gh_bin: None,
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn matches(&self, p: &Person, first: &str, key: &str) -> bool {
        let k = key.trim().to_lowercase();
        !k.is_empty() && (p.keys.contains(&k) || first.to_lowercase() == k)
    }

    /// The spoken name of one person (`None`: never_name, or nothing speakable).
    pub fn spoken(&self, p: &Person) -> Option<String> {
        let first = first_name(&p.name).unwrap_or_default();
        if self
            .cfg
            .never_name
            .iter()
            .any(|k| self.matches(p, &first, k))
        {
            return None;
        }
        if let Some((_, alias)) = self
            .cfg
            .aliases
            .iter()
            .find(|(k, _)| self.matches(p, &first, k))
        {
            let a = alias.trim();
            return (!a.is_empty()).then(|| a.to_string());
        }
        (!first.is_empty()).then_some(first)
    }

    /// Spoken names of people, most commits first, each name once.
    pub fn names_of(&self, people: &[Person]) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for p in people {
            if let Some(n) = self.spoken(p)
                && !v.iter().any(|x| x.eq_ignore_ascii_case(&n))
            {
                v.push(n);
            }
        }
        v
    }

    /// The people of one story: its git people, with the PR author first when known.
    pub fn people(&self, e: &GitEvent) -> Vec<Person> {
        let mut people = e.people.clone();
        if let Some((repo, n)) = &e.pr
            && let Some(author) = self.pr_author(repo, *n)
        {
            // The same person as a git author (login = email handle, or the same name): move
            // them first, keep the git name when it is a real one.
            match people.iter().position(|p| {
                author.keys.iter().any(|k| p.keys.contains(k))
                    || p.name.eq_ignore_ascii_case(&author.name)
            }) {
                Some(i) => {
                    let mut p = people.remove(i);
                    if better(&author.name, &p.name) {
                        p.name = author.name.clone();
                    }
                    for k in &author.keys {
                        if !p.keys.contains(k) {
                            p.keys.push(k.clone());
                        }
                    }
                    people.insert(0, p);
                }
                None => people.insert(0, author),
            }
        }
        people
    }

    /// Spoken names for one story.
    pub fn names(&self, e: &GitEvent) -> Vec<String> {
        self.names_of(&self.people(e))
    }

    /// The main contributors across several stories (most commits first).
    pub fn crew(&self, events: &[GitEvent]) -> Vec<String> {
        let mut all: Vec<Person> = Vec::new();
        for e in events {
            for p in self.people(e) {
                match all.iter_mut().find(|q| {
                    q.name.eq_ignore_ascii_case(&p.name)
                        || q.keys.iter().any(|k| p.keys.contains(k))
                }) {
                    Some(q) => q.commits += p.commits.max(1),
                    None => all.push(Person {
                        commits: p.commits.max(1),
                        ..p
                    }),
                }
            }
        }
        all.sort_by_key(|p| std::cmp::Reverse(p.commits));
        self.names_of(&all)
    }

    /// The PR's author via `gh` (login, and the profile name when set). `None` offline, without
    /// gh, or on any failure (8 s each call).
    fn pr_author(&self, repo: &str, n: u32) -> Option<Person> {
        if !self.gh {
            return None;
        }
        let key = (repo.to_string(), n);
        if let Some(hit) = self.cache.lock().ok()?.get(&key) {
            return hit.clone();
        }
        let login = self.gh_api(&format!("repos/{repo}/pulls/{n}"), ".user.login");
        let person = login
            .filter(|l| !l.is_empty() && !is_bot(l, ""))
            .map(|login| {
                let name = self
                    .gh_api(&format!("users/{login}"), ".name // \"\"")
                    .filter(|n| !n.trim().is_empty() && !n.trim().eq("null"))
                    .unwrap_or_else(|| login.clone());
                let mut keys = vec![name.to_lowercase()];
                if !keys.contains(&login.to_lowercase()) {
                    keys.push(login.to_lowercase());
                }
                Person {
                    name,
                    keys,
                    commits: 0,
                }
            });
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key, person.clone());
        }
        person
    }

    fn gh_api(&self, path: &str, jq: &str) -> Option<String> {
        let bin = self
            .gh_bin
            .clone()
            .unwrap_or_else(|| PathBuf::from(crate::sources::github::gh_bin()));
        let mut child = Command::new(bin)
            .args(["api", path, "--jq", jq])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let start = Instant::now();
        loop {
            match child.try_wait().ok()? {
                Some(st) if st.success() => break,
                Some(_) => return None,
                None if start.elapsed() > Duration::from_secs(8) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                None => std::thread::sleep(Duration::from_millis(30)),
            }
        }
        let mut out = String::new();
        use std::io::Read;
        child.stdout.take()?.read_to_string(&mut out).ok()?;
        let out = out.trim().to_string();
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_string()
    }

    #[test]
    fn first_names() {
        assert_eq!(first_name("Ivan Petrov").as_deref(), Some("Ivan"));
        assert_eq!(first_name("Petrov, Ivan").as_deref(), Some("Ivan"));
        assert_eq!(first_name("J. Robert Smith").as_deref(), Some("Robert"));
        assert_eq!(first_name("Jean-Luc Picard").as_deref(), Some("Jean-Luc"));
        assert_eq!(first_name("Ivan").as_deref(), Some("Ivan"));
        assert_eq!(first_name("Иван Петров").as_deref(), Some("Иван"));
    }

    #[test]
    fn handles_and_emails() {
        assert_eq!(
            first_name("nino.beridze@example.com").as_deref(),
            Some("Nino")
        );
        assert_eq!(first_name("ryukzak").as_deref(), Some("Ryukzak"));
        assert_eq!(first_name("ivan_p").as_deref(), Some("Ivan"));
        assert_eq!(first_name("ivanPetrov").as_deref(), Some("Ivan"));
        assert_eq!(first_name("jdoe42").as_deref(), Some("Jdoe"));
        assert_eq!(
            email_handle("12345+octo-cat@users.noreply.github.com").as_deref(),
            Some("octo-cat")
        );
        assert_eq!(
            from_handle("12345+octo-cat@users.noreply.github.com").as_deref(),
            Some("Octo")
        );
    }

    #[test]
    fn bots_and_ai() {
        assert!(is_bot(
            "dependabot[bot]",
            "49699333+dependabot[bot]@users.noreply.github.com"
        ));
        assert!(is_bot("renovate-bot", ""));
        assert!(is_bot(
            "github-actions",
            "41898282+github-actions@users.noreply.github.com"
        ));
        assert!(is_bot("Claude", "noreply@anthropic.com"));
        assert!(is_bot("Claude Opus 4.5", "noreply@anthropic.com"));
        assert!(is_bot(
            "Copilot",
            "175728472+Copilot@users.noreply.github.com"
        ));
        assert!(!is_bot("Claude Dupont", "claude@dupont.example"));
        assert!(!is_bot("Claude", "claude@dupont.example"));
        assert!(!is_bot("John Talbot", "jt@example.com"));
        assert!(!is_bot("ryukzak", "ryukzak@example.com"));
    }

    #[test]
    fn same_email_takes_the_best_name() {
        let mut best = HashMap::new();
        best.insert(s("nino.beridze@example.com"), s("Nino Beridze"));
        let raw = vec![
            (
                s("nino.beridze@example.com"),
                s("nino.beridze@example.com"),
                2,
            ),
            (s("Ivan Petrov"), s("ivan@example.com"), 1),
            (s("Nino Beridze"), s("nino.beridze@example.com"), 1),
            (
                s("dependabot[bot]"),
                s("x[bot]@users.noreply.github.com"),
                9,
            ),
        ];
        let p = gather(&raw, &best);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].name, "Nino Beridze");
        assert_eq!(p[0].commits, 3);
        let n = Namer::default();
        assert_eq!(n.names_of(&p), vec![s("Nino"), s("Ivan")]);
        // Debug never shows an email.
        assert!(!format!("{p:?}").contains('@'));
        // A shared address never folds two real people into one.
        let p = gather(
            &[
                (s("Alice Anders"), s("team@example.com"), 1),
                (s("Carol Cruz"), s("team@example.com"), 2),
            ],
            &best,
        );
        assert_eq!(n.names_of(&p), vec![s("Carol"), s("Alice")]);
    }

    #[test]
    fn aliases_and_never_name() {
        let p = gather(
            &[
                (s("ryukzak"), s("ryukzak@example.com"), 3),
                (s("Anna Smith"), s("anna@example.com"), 2),
                (s("Bob Stone"), s("bob@example.com"), 1),
            ],
            &HashMap::new(),
        );
        let n = Namer::new(
            PeopleCfg {
                aliases: vec![(s("Ryukzak"), s("Alex"))],
                never_name: vec![s("bob@example.com")],
            },
            false,
        );
        assert_eq!(n.names_of(&p), vec![s("Alex"), s("Anna")]);
        let n = Namer::new(
            PeopleCfg {
                aliases: vec![],
                never_name: vec![s("anna")],
            },
            false,
        );
        assert_eq!(n.names_of(&p), vec![s("Ryukzak"), s("Bob")]);
    }

    #[test]
    fn crew_and_credit() {
        let v = |xs: &[&str]| xs.iter().map(|x| s(x)).collect::<Vec<_>>();
        assert_eq!(crew_phrase(&v(&["A"])), "A");
        assert_eq!(crew_phrase(&v(&["A", "B"])), "A and B");
        assert_eq!(crew_phrase(&v(&["A", "B", "C"])), "A, B and C");
        assert_eq!(
            crew_phrase(&v(&["A", "B", "C", "D"])),
            "A, B, C and friends"
        );
        assert!(credit(&v(&["Ivan"]), "x").contains("Ivan"));
        assert_eq!(credit(&[], "x"), "");
        let phrasings: std::collections::BTreeSet<String> = (0..20)
            .map(|i| credit(&v(&["Ivan"]), &format!("id-{i}")))
            .collect();
        assert!(phrasings.len() >= 3, "{phrasings:?}");
    }

    #[test]
    fn pr_author_from_gh_only_when_online() {
        use crate::gitlog::{GitEvent, GitKind};
        let tmp = tempfile::tempdir().unwrap();
        let gh = tmp.path().join("gh");
        let log = tmp.path().join("gh.log");
        std::fs::write(
            &gh,
            format!(
                "#!/bin/sh\necho \"$2\" >> '{}'\ncase \"$2\" in\n  repos/o/r/pulls/7) echo octo-dev ;;\n  \
                 users/octo-dev) echo 'Octavia Dev' ;;\n  *) exit 1 ;;\nesac\n",
                log.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let e = GitEvent {
            id: "git-merge-x".into(),
            kind: GitKind::Merge,
            subject: "feature/x".into(),
            title: "t".into(),
            details: vec![],
            count: 2,
            ts: chrono::Utc::now(),
            score: 90,
            commits: vec![],
            // The PR author's own commit (a noreply address with the login) and a reviewer's.
            people: gather(
                &[
                    (s("octo-dev"), s("1+octo-dev@users.noreply.github.com"), 1),
                    (s("Bob Stone"), s("bob@example.com"), 1),
                ],
                &HashMap::new(),
            ),
            pr: Some((s("o/r"), 7)),
            repo: None,
            sha: None,
        };
        let mut n = Namer::new(PeopleCfg::default(), true);
        n.gh_bin = Some(gh.clone());
        assert_eq!(n.names(&e), vec![s("Octavia"), s("Bob")]);
        // Asked once per run.
        assert_eq!(n.names(&e), vec![s("Octavia"), s("Bob")]);
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2);
        // Offline: never runs gh.
        let mut off = Namer::new(PeopleCfg::default(), false);
        off.gh_bin = Some(gh);
        assert_eq!(off.names(&e), vec![s("Octo"), s("Bob")]);
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2);
    }

    #[test]
    fn contacts() {
        assert_eq!(
            parse_contact("Nino Beridze <nino.beridze@example.com>"),
            Some((s("Nino Beridze"), s("nino.beridze@example.com")))
        );
        assert_eq!(parse_contact("Ivan"), Some((s("Ivan"), s(""))));
        assert_eq!(parse_contact("  "), None);
    }

    #[test]
    fn ai_agent_co_authors_are_not_credited() {
        assert!(is_bot("Cursor Agent", "cursoragent@cursor.com"));
        assert!(is_bot("Some Coding Agent", "x@example.com"));
        assert!(!is_bot("Ivan Petrov", "ivan@example.com"));
    }
}
