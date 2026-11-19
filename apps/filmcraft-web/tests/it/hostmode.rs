//! The page host mode's pure rules (open names, project or media). They run
//! natively even though the rest of the crate is wasm32-only.

#[path = "../../src/hostmode.rs"]
mod rules;

use rules::{DEFAULT_OPEN_NAME, MAX_OPEN_BYTES, PROJECT_OPEN_MAX, is_project, is_save_as, open_name, open_size_ok, project_open_ok};

#[test]
fn open_names_fall_back_to_the_default_and_lose_path_separators() {
    assert_eq!(open_name("Trailer v2.free-film"), "Trailer v2.free-film");
    assert_eq!(open_name("Sheet2/../etc.free-film"), "Sheet2_.._etc.free-film");
    assert_eq!(open_name("document"), DEFAULT_OPEN_NAME, "what the crate says for a missing or blank name");
    assert_eq!(open_name(""), DEFAULT_OPEN_NAME);
    assert_eq!(open_name("   "), DEFAULT_OPEN_NAME);
}

#[test]
fn only_project_files_open_as_projects() {
    assert!(is_project("Trailer.free-film"));
    assert!(is_project("TRAILER.FREE-FILM"));
    assert!(!is_project("clip.mp4"));
    assert!(!is_project("notes.txt"));
    assert!(!is_project("free-film"));
    assert!(!is_project(""));
}

#[test]
fn save_as_only_when_the_host_gains_a_new_document_file() {
    // Save of the document the host opened, under its own name — and a Save As back to the
    // file the host already has as the document: it stays the document, so `false`.
    assert!(!is_save_as("/projects/Movie.free-film", Some("/projects/Movie.free-film"), Some("/projects/Movie.free-film")));
    // Save As (the session adopts the written path), and the first Save of an untitled
    // project: the file becomes the document's file, new to the host.
    assert!(is_save_as("/projects/Trailer.free-film", Some("/projects/Movie.free-film"), Some("/projects/Trailer.free-film")));
    assert!(is_save_as("/projects/Untitled.free-film", None, Some("/projects/Untitled.free-film")));
    // Save a Copy, exports, captions, the schema backup: copies; the document's file stays.
    assert!(!is_save_as("/projects/Movie copy.free-film", Some("/projects/Movie.free-film"), Some("/projects/Movie.free-film")));
    assert!(!is_save_as("/exports/trailer.mp4", Some("/projects/Movie.free-film"), Some("/projects/Movie.free-film")));
    assert!(!is_save_as("/exports/captions.srt", None, None));
}

#[test]
fn open_sizes_up_to_the_limit_are_accepted() {
    assert!(open_size_ok(0));
    assert!(open_size_ok(MAX_OPEN_BYTES));
    assert!(!open_size_ok(MAX_OPEN_BYTES + 1));
    assert_eq!(MAX_OPEN_BYTES >> 20, 512);
}

#[test]
fn a_project_over_256_mib_is_refused_before_it_would_be_copied() {
    assert!(project_open_ok(PROJECT_OPEN_MAX));
    assert!(!project_open_ok(PROJECT_OPEN_MAX + 1));
    assert!(open_size_ok(PROJECT_OPEN_MAX + 1), "media may still be that large, as a Blob");
    assert_eq!(PROJECT_OPEN_MAX >> 20, 256);
}
