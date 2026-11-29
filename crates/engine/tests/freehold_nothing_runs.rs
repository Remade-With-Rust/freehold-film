//! FH-21, nothing in a file runs on open. Film has no script, expression, macro or plug-in engine.
//! What a project can name that leaves the app is a marker's web link and a clip's media file, and
//! both only on a person's click: a marker link through "Open Link", a media file through Edit
//! Original or Reveal. This counts what would be handed to the system opener: a link only when it
//! is http or https, and a file only when it is a regular media file (upstream's
//! `project_tools::tests::edit_original_opens_media_files_only` covers that one through the command).
//! Model downloads (Whisper, Kokoro voices) are behind the off-by-default `whisper` and
//! `neural-voices` features and start only when a person asks. Written by brandkit; upstream
//! behaves the same, and this keeps it so.
#![allow(clippy::unwrap_used)]

use filmcraft_engine::Session;
use filmcraft_project::marker_web_url;
use serde_json::json;

fn handed_over(links: &[&str]) -> usize {
    links.iter().filter(|l| marker_web_url(l).is_some()).count()
}

#[test]
fn a_marker_link_reaches_the_browser_only_as_a_web_address() {
    let refused = [
        r"C:\Windows\System32\calc.exe",
        "/usr/bin/xterm",
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
        "ms-msdt:/id PCWDiagnostic",
        "search-ms:query=calc&crumb=location:\\\\host\\share",
        "smb://host/share/run.exe",
        "mailto:someone@example.org",
        "https://user:pass@example.org/",
    ];
    assert_eq!(handed_over(&refused), 0);
    // The same path does hand over a web link, so the count above means something.
    assert_eq!(handed_over(&["https://example.org/review", "http://localhost:8080/notes"]), 2);
}

/// Opening a project runs no command of its own: the session's history after an open is empty,
/// and nothing is queued for export or download.
#[test]
fn opening_a_project_queues_nothing() {
    let dir = std::env::temp_dir().join(format!("freehold-film-nothing-runs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cut.free-film").to_string_lossy().into_owned();
    let mut s = Session::default();
    s.execute("file.openDemoProject", json!({})).unwrap();
    s.execute("file.saveAs", json!({"path": path})).unwrap();
    let mut t = Session::default();
    t.execute("file.open", json!({"path": path})).unwrap();
    assert!(t.history.undo.is_empty(), "an open is not an edit");
    let jobs = t.execute("jobs.list", json!({})).unwrap();
    assert_eq!(jobs.as_array().map(Vec::len), Some(0), "{jobs}");
    let _ = std::fs::remove_dir_all(&dir);
}
