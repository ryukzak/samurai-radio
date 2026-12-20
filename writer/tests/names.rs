//! T3d: names in the news, on the throwaway repo of `t3d_fixture.sh` (real-name, email-only and
//! handle-only authors, a Co-authored-by trailer with a person and an AI, a bot, a .mailmap
//! entry). Offline: templates, and a stub `claude` (RADIO_WRITER_CLAUDE) that records the
//! prompt. Outputs stay in target/test-t3d and are checked with contracts/validate.py.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-t3d")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The fixture repo under `t`; returns (repo, base sha).
fn fixture(t: &Path) -> (PathBuf, String) {
    let o = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/t3d_fixture.sh"))
        .arg(t)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    (
        t.join("repo"),
        String::from_utf8_lossy(&o.stdout).trim().to_string(),
    )
}

fn run(home: &Path, args: &[&str], claude: Option<&Path>) -> Output {
    let mut c = Command::new(BIN);
    c.arg("--home").arg(home).args(args);
    match claude {
        Some(p) => c
            .env("RADIO_WRITER_CLAUDE", p)
            .env("RADIO_WRITER_BACKEND", "claude"),
        None => c
            .env("RADIO_WRITER_CLAUDE", "/nonexistent/claude")
            .env("RADIO_WRITER_BACKEND", "claude"),
    };
    let o = c.output().unwrap();
    assert!(
        o.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    o
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn line<'a>(out: &'a str, starts: &str) -> &'a str {
    out.lines()
        .find(|l| l.starts_with(starts))
        .unwrap_or_else(|| panic!("no {starts:?} line in {out}"))
}

fn validate(d: &Path) {
    let o = Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../contracts/validate.py"
        ))
        .arg(d)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
}

fn texts(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d)
        .unwrap()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with(".script.json"))
        .map(|f| {
            let j: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap();
            j["text"].as_str().unwrap().to_string()
        })
        .collect();
    v.sort();
    v
}

#[test]
fn every_author_shape_gets_a_speakable_name() {
    let t = dir("names");
    let (repo, base) = fixture(&t);
    let home = t.join("home");
    let out = stdout(&run(
        &home,
        &[
            "people",
            "--repo",
            repo.to_str().unwrap(),
            "--since-commit",
            &base,
            "--offline",
        ],
        None,
    ));
    // Real name -> first name; co-author counted, the AI co-author left out.
    assert_eq!(
        line(&out, "merge of the player track"),
        format!("{:<44} Ivan, Anna", "merge of the player track")
    );
    // Email-only name: the same address's real name (Nino Beridze) else the local part (maria.lopez).
    assert!(
        line(&out, "merge of the voice track").ends_with("Maria, Nino"),
        "{out}"
    );
    // .mailmap (old-handle -> Olga Ivanova), a handle (kenji_s -> Kenji), the bot left out.
    assert!(
        line(&out, "merge of the writer track").ends_with("Olga, Kenji"),
        "{out}"
    );
    // The tagger.
    assert!(line(&out, "new milestone").ends_with("Ivan"), "{out}");
    assert!(
        line(&out, "roundup crew:").ends_with("and friends"),
        "{out}"
    );
    for bad in [
        "@",
        "Claude",
        "dependabot",
        "old-handle",
        "kenji_s",
        "Petrov",
        "Beridze",
    ] {
        assert!(!out.contains(bad), "{bad:?} in {out}");
    }
}

#[test]
fn aliases_and_never_name_from_config() {
    let t = dir("config");
    let (repo, base) = fixture(&t);
    let home = t.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.toml"),
        "[writer]\n\n[writer.people]\naliases = { kenji_s = \"Ken\", \"Olga\" = \"Olya\" }\n\
         never_name = [\"maria.lopez@example.invalid\"]\n",
    )
    .unwrap();
    let out = stdout(&run(
        &home,
        &[
            "people",
            "--repo",
            repo.to_str().unwrap(),
            "--since-commit",
            &base,
            "--offline",
        ],
        None,
    ));
    assert!(
        line(&out, "merge of the writer track").ends_with("Olya, Ken"),
        "{out}"
    );
    assert!(
        line(&out, "merge of the voice track").ends_with(" Nino"),
        "{out}"
    );
    assert!(!out.contains("Maria"), "{out}");

    // The templates follow the config too.
    let scripts = t.join("scripts");
    run(
        &home,
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--since",
            "1d",
            "--max",
            "3",
            "--out-dir",
            scripts.to_str().unwrap(),
            "--offline",
            "--phrase-chance",
            "0",
        ],
        None,
    );
    let all = texts(&scripts).join("\n");
    assert!(all.contains("Olya and Ken"), "{all}");
    assert!(!all.contains("Maria"), "{all}");
    validate(&scripts);
}

#[test]
fn templates_name_the_people() {
    let t = dir("templates");
    let (repo, base) = fixture(&t);
    let home = t.join("home");
    // Three singles: each story credits its people once.
    let singles = t.join("singles");
    run(
        &home,
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--since",
            "1d",
            "--max",
            "3",
            "--out-dir",
            singles.to_str().unwrap(),
            "--offline",
            "--phrase-chance",
            "0",
        ],
        None,
    );
    let v = texts(&singles);
    assert_eq!(v.len(), 3);
    for (who, story) in [
        ("Ivan and Anna", "player track"),
        ("Maria and Nino", "voice track"),
        ("Olga and Kenji", "writer track"),
    ] {
        let s = v.iter().find(|s| s.contains(story)).unwrap();
        assert!(s.contains(who), "{who} in {s}");
        assert_eq!(s.matches(who).count(), 1, "named once: {s}");
    }
    let all = v.join("\n");
    for bad in ["@", "Claude", "dependabot", "Petrov"] {
        assert!(!all.contains(bad), "{bad:?} in {all}");
    }
    validate(&singles);

    // Four items after the base: one roundup naming at most three, then "and friends".
    let merged = t.join("merged");
    run(
        &home,
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--since-commit",
            &base,
            "--air-asap",
            "--out-dir",
            merged.to_str().unwrap(),
            "--offline",
            "--phrase-chance",
            "0",
        ],
        None,
    );
    let r = texts(&merged);
    assert_eq!(r.len(), 1);
    assert!(r[0].contains("Ivan, Anna, Maria and friends"), "{}", r[0]);
    validate(&merged);
}

#[test]
fn prompts_carry_the_names() {
    let t = dir("prompt");
    let (repo, base) = fixture(&t);
    let home = t.join("home");
    let log = t.join("args.log");
    let fake = t.join("claude");
    let reply = serde_json::json!({
        "type": "result", "is_error": false,
        "result": "Flash! The workshop is back on the air, and Ivan and Anna have done it again."
    })
    .to_string();
    std::fs::write(t.join("reply.json"), reply).unwrap();
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done >> '{}'\ncat '{}'\n",
            log.display(),
            t.join("reply.json").display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

    let singles = t.join("singles");
    run(
        &home,
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--since",
            "1d",
            "--max",
            "1",
            "--out-dir",
            singles.to_str().unwrap(),
            "--phrase-chance",
            "0",
        ],
        Some(&fake),
    );
    let p = std::fs::read_to_string(&log).unwrap();
    assert!(p.contains("Who did it: Olga and Kenji."), "{p}");
    assert!(p.contains("not in every sentence"), "{p}");
    let merged = t.join("merged");
    std::fs::remove_file(&log).unwrap();
    run(
        &home,
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--since-commit",
            &base,
            "--out-dir",
            merged.to_str().unwrap(),
            "--phrase-chance",
            "0",
        ],
        Some(&fake),
    );
    let p = std::fs::read_to_string(&log).unwrap();
    assert!(p.contains("[by: Ivan and Anna]"), "{p}");
    assert!(p.contains("[by: Maria and Nino]"), "{p}");
    assert!(
        p.contains("The main contributors: Ivan, Anna, Maria (and others)"),
        "{p}"
    );
    assert!(p.contains("\"and friends\""), "{p}");
    for bad in ["@", "Claude <", "dependabot", "Petrov", "kenji_s"] {
        assert!(!p.contains(bad), "{bad:?} in {p}");
    }
    let all = texts(&merged).join("\n");
    assert!(all.contains("Ivan and Anna"), "{all}");
    validate(&merged);
}
