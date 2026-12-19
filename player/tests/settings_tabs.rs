//! The settings screen finds the other tracks through `$RADIO_VOICE_BIN` /
//! `$RADIO_WRITER_BIN` (or PATH) and asks them for their descriptor. This
//! file is its own test process, so setting the environment is safe.

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

use radio_player::form::{Form, FormKey, FormOut, Source};

#[test]
fn the_voice_tab_comes_from_its_binary_and_the_writer_is_not_installed() {
    let dir = std::env::temp_dir().join(format!("radio-player-p3-tabs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/settings/voice.settings.json");
    let fake = dir.join("radio-voice");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\ncase \"$1\" in\n  settings) cat '{}' ;;\n  preview) echo '/tmp/preview.wav' ;;\nesac\n",
            fixture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: this test is the only one in its process.
    unsafe {
        std::env::set_var("RADIO_HOME", &dir);
        std::env::set_var("RADIO_VOICE_BIN", &fake);
        std::env::set_var("PATH", "/usr/bin:/bin");
        std::env::remove_var("RADIO_WRITER_BIN");
    }
    // Start outside any git repo: otherwise the `<git top>/writer/target/release`
    // fallback finds a writer that happens to be built in this checkout.
    std::env::set_current_dir(&dir).unwrap();
    let mut form = Form::discover();
    let tracks: Vec<&str> = form.tabs.iter().map(|t| t.track.as_str()).collect();
    assert_eq!(tracks, ["player", "writer", "voice"]);
    match &form.tabs[1].source {
        Source::Missing(why) => assert!(why.contains("not installed"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(form.tabs[2].installed());
    assert_eq!(form.tabs[2].title(), "Voice");
    form.key(FormKey::PrevTab);
    assert_eq!(form.current_tab().track, "voice");
    assert_eq!(
        form.key(FormKey::Right),
        FormOut::Changed {
            track: "voice".into(),
            key: "speed".into()
        }
    );
    // config.toml was created at discovery with every known setting
    // listed (commented-out defaults); setting speed made its line live
    // under its comment.
    let text = std::fs::read_to_string(dir.join("config.toml")).unwrap();
    assert!(
        text.contains("[voice]\n# Talking speed: Tempo change with pitch kept (0.8 to 1.3 x, default 1.08).\nspeed = 1.1\n"),
        "{text}"
    );
    assert!(text.contains("\n# stings = true\n"), "{text}");
    assert!(text.contains("[player]\n# Hiss: "), "{text}");
    assert!(!text.contains("# speed = "), "{text}");
    match form.key(FormKey::Preview) {
        FormOut::Preview { argv, .. } => {
            assert_eq!(argv, [fake.display().to_string(), "preview".into()])
        }
        other => panic!("{other:?}"),
    }
    // A binary that prints junk is reported, not trusted.
    std::fs::write(&fake, "#!/bin/sh\necho '{\"v\": 1}'\n").unwrap();
    let form = Form::discover();
    match &form.tabs[2].source {
        Source::Missing(why) => assert!(why.contains("not a settings v1 descriptor"), "{why}"),
        other => panic!("{other:?}"),
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
