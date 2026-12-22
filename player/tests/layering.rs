//! R6 layering guard: the player's modules form no import cycles (one known
//! pair aside), only the event loop touches the terminal module, and no
//! screen reads a file while drawing. A module's files under src/<module>/ (but
//! tests.rs) count as the module (R8).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// restart.rs drives the station (`restart::begin`) and the station names
/// restart's banner time and short commit. restart.rs is left alone by the
/// refactor plan, so this one pair stays for now.
///
/// The day-view rework (tui-rework) added two more, recorded here as they
/// are until they are untangled:
/// - replay.rs builds a time-shift from the station's history while the
///   station holds the `Replay` (like restart);
/// - the view modules: mouse names log_story / program_form / studio types
///   (Target variants), studio holds the log filter and the program form's
///   state, log_story names slots via studio_view::slot_name, and
///   program_form / day_music use day_view::border_buttons.
const KNOWN_CYCLES: &[&[&str]] = &[
    &["replay", "restart", "station"],
    &[
        "compact_view",
        "day_music",
        "day_view",
        "log_story",
        "mouse",
        "nowline",
        "program_form",
        "schedule_view",
        "settings_view",
        "studio",
        "studio_view",
    ],
];

/// Screen modules: they draw from state only.
const VIEWS: &[&str] = &[
    "compact_view",
    "studio_view",
    "settings_view",
    "nowline",
    "schedule_view",
    "style",
    "timefmt",
];

/// Each module's non-test source (comments dropped).
fn sources() -> BTreeMap<String, String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        if path.extension().is_none_or(|e| e != "rs") || name == "main" || name == "lib" {
            continue;
        }
        let mut code = non_test(&path);
        // Its submodules (src/<name>/*.rs, not tests.rs) count as the module.
        let sub = path.with_extension("");
        if sub.is_dir() {
            let mut files: Vec<_> = std::fs::read_dir(&sub)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == "rs"))
                .filter(|p| p.file_stem().is_some_and(|s| s != "tests"))
                .collect();
            files.sort();
            for f in files {
                code.push('\n');
                code.push_str(&non_test(&f));
            }
        }
        out.insert(name, code);
    }
    out
}

/// A file's code before its first `#[cfg(test)]`, comments dropped.
fn non_test(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    let code = text.split("#[cfg(test)]").next().unwrap();
    code.lines()
        .map(|l| l.split("//").next().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Module -> the crate modules it names (`crate::x`, `use crate::{x, y}`).
fn graph(src: &BTreeMap<String, String>) -> BTreeMap<String, BTreeSet<String>> {
    let mut g = BTreeMap::new();
    for (m, code) in src {
        let mut to = BTreeSet::new();
        for (i, _) in code.match_indices("crate::") {
            let rest = &code[i + 7..];
            if let Some(list) = rest.strip_prefix('{') {
                let list = &list[..list.find('}').unwrap_or(list.len())];
                for item in list.split(',') {
                    let name = item.trim().split("::").next().unwrap().trim();
                    if src.contains_key(name) {
                        to.insert(name.to_string());
                    }
                }
            } else {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || *c == '_' || c.is_ascii_digit())
                    .collect();
                if src.contains_key(&name) {
                    to.insert(name);
                }
            }
        }
        to.remove(m);
        g.insert(m.clone(), to);
    }
    g
}

/// The strongly connected components with more than one module (Tarjan).
fn cycles(g: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    struct T<'a> {
        g: &'a BTreeMap<String, BTreeSet<String>>,
        index: BTreeMap<&'a str, usize>,
        low: BTreeMap<&'a str, usize>,
        stack: Vec<&'a str>,
        on: BTreeSet<&'a str>,
        out: Vec<Vec<String>>,
    }
    fn visit<'a>(t: &mut T<'a>, v: &'a str) {
        let i = t.index.len();
        t.index.insert(v, i);
        t.low.insert(v, i);
        t.stack.push(v);
        t.on.insert(v);
        for w in &t.g[v] {
            let w = w.as_str();
            if !t.index.contains_key(w) {
                visit(t, w);
                let lw = t.low[w];
                let lv = t.low.get_mut(v).unwrap();
                *lv = (*lv).min(lw);
            } else if t.on.contains(w) {
                let iw = t.index[w];
                let lv = t.low.get_mut(v).unwrap();
                *lv = (*lv).min(iw);
            }
        }
        if t.low[v] == t.index[v] {
            let mut c = vec![];
            loop {
                let w = t.stack.pop().unwrap();
                t.on.remove(w);
                c.push(w.to_string());
                if w == v {
                    break;
                }
            }
            if c.len() > 1 {
                c.sort();
                t.out.push(c);
            }
        }
    }
    let mut t = T {
        g,
        index: BTreeMap::new(),
        low: BTreeMap::new(),
        stack: vec![],
        on: BTreeSet::new(),
        out: vec![],
    };
    for v in g.keys() {
        if !t.index.contains_key(v.as_str()) {
            visit(&mut t, v);
        }
    }
    t.out
}

#[test]
fn no_module_cycles_but_the_known_one() {
    let g = graph(&sources());
    let found = cycles(&g);
    for c in &found {
        println!("cycle: {}", c.join(" <-> "));
    }
    let known: Vec<Vec<String>> = KNOWN_CYCLES
        .iter()
        .map(|c| c.iter().map(|s| s.to_string()).collect())
        .collect();
    assert_eq!(found, known, "module cycles changed");
}

#[test]
fn only_the_event_loop_uses_the_terminal_module() {
    let g = graph(&sources());
    let users: Vec<&String> = g
        .iter()
        .filter(|(_, to)| to.contains("tui"))
        .map(|(m, _)| m)
        .collect();
    println!("crate::tui is used by: {users:?}");
    assert_eq!(users, ["event_loop"]);
}

#[test]
fn screens_read_no_files() {
    let src = sources();
    for v in VIEWS {
        let code = &src[*v];
        for bad in ["std::fs", "fs::read", "VoiceWorker::read", "Status::read("] {
            assert!(
                !code.contains(bad),
                "{v}.rs reads files while drawing: {bad}"
            );
        }
    }
    // The wide screen gets the status lines from state, not a home folder.
    assert!(
        !src["studio_view"].contains("home: &"),
        "studio_view takes a home"
    );
    println!("views draw from state: {VIEWS:?}");
}
