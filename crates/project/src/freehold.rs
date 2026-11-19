//! Freehold's names for Film's own files (written by brandkit). Freehold writes the new names and
//! still reads the ones FilmCraft wrote, so a project, template, preset or shortcut file saved by
//! FilmCraft keeps opening. A file takes a new name only when a person saves it; nothing on disk is
//! renamed.
//!
//! | What | FilmCraft wrote, still read | Freehold writes |
//! |---|---|---|
//! | Project extension | `.fcproj` | `.free-film` |
//! | Graphics template extension | `.fcgt` | `.free-film-template` |
//! | Project format id | `filmcraft.project` | `freehold-film.project` |
//! | Graphics template format id | `filmcraft.graphicsTemplate` | `freehold-film.graphicsTemplate` |
//! | Export presets file | `filmcraft.export-presets` | `freehold-film.export-presets` |
//! | Effect presets file | `filmcraft.effect-presets` | `freehold-film.effect-presets` |
//! | Effect preset library index | `filmcraft.effect-preset-library` | `freehold-film.effect-preset-library` |
//! | Keyboard shortcuts file | `filmcraft-keyboard-shortcuts` | `freehold-film-keyboard-shortcuts` |
//! | OTIO metadata dictionary | `filmcraft` | `freehold-film` |
//! | FCP 7 XML effect id prefix | `filmcraft:` | `freehold-film:` |
//! | Project renderer setting | `FilmCraft GPU Acceleration (wgpu)`, `FilmCraft Software Only (CPU)` | `Freehold Film …` |
//!
//! **Read-old proof.** Each old-name read asks [`reads_old`] with its own name (the old name
//! itself). In a debug build, `FH_PROOF_OFF=<name>[,<name>…]` turns that read off, so the names
//! tests can show they fail without it; a release build ignores the variable.

use std::path::Path;

/// A project file's extension, as Freehold writes it.
pub const PROJECT_EXTENSION: &str = "free-film";
/// The project extension FilmCraft wrote, still opened.
pub const OLD_PROJECT_EXTENSION: &str = concat!("fc", "proj");
/// A graphics template's extension, as Freehold writes it.
pub const TEMPLATE_EXTENSION: &str = "free-film-template";
/// The graphics template extension FilmCraft wrote, still imported.
pub const OLD_TEMPLATE_EXTENSION: &str = concat!("fc", "gt");

/// Format ids written into Film's own JSON files: Freehold's, then FilmCraft's.
const FORMAT_IDS: [(&str, &str); 6] = [
    ("freehold-film.project", concat!("film", "craft.project")),
    ("freehold-film.graphicsTemplate", concat!("film", "craft.graphicsTemplate")),
    ("freehold-film.export-presets", concat!("film", "craft.export-presets")),
    ("freehold-film.effect-presets", concat!("film", "craft.effect-presets")),
    ("freehold-film.effect-preset-library", concat!("film", "craft.effect-preset-library")),
    ("freehold-film-keyboard-shortcuts", concat!("film", "craft-keyboard-shortcuts")),
];

/// An old name as a whole string, kept whole in the binary (`black_box` stops the compiler from
/// splitting a comparison with it into pieces), so the binary guard sees exactly the names that are
/// read, each allowed by name in `tools/filmcraft.toml`.
pub fn old_name(name: &'static str) -> &'static str {
    std::hint::black_box(name)
}

/// Whether the read of the old name `name` is on: always, except in a debug build whose
/// `FH_PROOF_OFF` lists it (the read-old proof).
pub fn reads_old(name: &str) -> bool {
    if !cfg!(debug_assertions) {
        return true;
    }
    !std::env::var("FH_PROOF_OFF").is_ok_and(|off| off.split(',').any(|n| n.trim() == name))
}

/// The id FilmCraft wrote for the format Freehold writes as `id`.
pub fn old_format_id(id: &str) -> Option<&'static str> {
    FORMAT_IDS.iter().find(|(new, _)| *new == id).map(|(_, old)| *old)
}

/// Whether a file's `format` field, `found`, names the format Freehold writes as `id`: Freehold's
/// id, or the one FilmCraft wrote.
pub fn is_format(found: &str, id: &str) -> bool {
    found == id || old_format_id(id).is_some_and(|old| found == old && reads_old(old))
}

fn has_extension(name: &str, ext: &str) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// Whether `name` (a file name or path) is a project by its extension, in any letter case:
/// `.free-film`, or FilmCraft's `.fcproj`.
pub fn is_project_name(name: &str) -> bool {
    has_extension(name, PROJECT_EXTENSION) || (has_extension(name, OLD_PROJECT_EXTENSION) && reads_old(OLD_PROJECT_EXTENSION))
}

/// Whether `name` is a graphics template by its extension: `.free-film-template`, or `.fcgt`.
pub fn is_template_name(name: &str) -> bool {
    has_extension(name, TEMPLATE_EXTENSION) || (has_extension(name, OLD_TEMPLATE_EXTENSION) && reads_old(OLD_TEMPLATE_EXTENSION))
}

/// The extensions an Open Project dialog shows, the written one first.
pub fn project_open_extensions() -> Vec<&'static str> {
    let mut exts = vec![PROJECT_EXTENSION];
    if reads_old(OLD_PROJECT_EXTENSION) {
        exts.push(OLD_PROJECT_EXTENSION);
    }
    exts
}

/// The extensions a graphics template import dialog shows, the written one first.
pub fn template_open_extensions() -> Vec<&'static str> {
    let mut exts = vec![TEMPLATE_EXTENSION];
    if reads_old(OLD_TEMPLATE_EXTENSION) {
        exts.push(OLD_TEMPLATE_EXTENSION);
    }
    exts
}

/// Where Save writes a project opened from `path` when that is a file FilmCraft saved: the same name
/// with [`PROJECT_EXTENSION`]. `None` for any other name. (The caller keeps to `path` when this name
/// is taken, and the old file is never changed.)
pub fn renamed_project_path(path: &str) -> Option<String> {
    has_extension(path, OLD_PROJECT_EXTENSION).then(|| Path::new(path).with_extension(PROJECT_EXTENSION).to_string_lossy().into_owned())
}

/// A project's renderer as FilmCraft named it (`FilmCraft GPU Acceleration (wgpu)`, `FilmCraft
/// Software Only (CPU)`) becomes Freehold's name for the same renderer, so a project FilmCraft
/// saved keeps the renderer it chose. Applied to every project read. Other values are kept.
pub fn read_old_settings(settings: &mut crate::ProjectSettings) {
    let renderers = [
        (old_name(concat!("Film", "Craft GPU Acceleration (wgpu)")), "Freehold Film GPU Acceleration (wgpu)"),
        (old_name(concat!("Film", "Craft Software Only (CPU)")), "Freehold Film Software Only (CPU)"),
    ];
    for (old, new) in renderers {
        if settings.renderer == old && reads_old("renderer") {
            settings.renderer = new.into();
        }
    }
}

/// `path` without its project extension, old or new (`a/cut.fcproj` → `a/cut`).
pub fn strip_project_extension(path: &str) -> &str {
    for ext in [PROJECT_EXTENSION, OLD_PROJECT_EXTENSION] {
        if let Some(stem) = path.len().checked_sub(ext.len() + 1).and_then(|at| path.get(at..).filter(|tail| tail.eq_ignore_ascii_case(&format!(".{ext}"))).map(|_| &path[..at])) {
            return stem;
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_old_and_new() {
        for p in ["cut.free-film", "CUT.FREE-FILM", "/edits/a b.free-film", r"C:\Edits\cut.fcproj", "Cut.FcProj"] {
            assert!(is_project_name(p), "{p}");
        }
        for p in ["cut.mp4", "free-film", ".free-film", "a.free-film.mov", "a.free-filmx", "a.free-film-template", ""] {
            assert!(!is_project_name(p), "{p}");
        }
        assert!(is_template_name("lower third.free-film-template") && is_template_name("old.FCGT"));
        assert!(!is_template_name("a.free-film"));
        assert_eq!(project_open_extensions().first(), Some(&PROJECT_EXTENSION));
        assert_eq!(strip_project_extension("/a/Trailer v2.free-film"), "/a/Trailer v2");
        assert_eq!(strip_project_extension("/a/Trailer v2.FCPROJ"), "/a/Trailer v2");
        assert_eq!(strip_project_extension("/a/notes.txt"), "/a/notes.txt");
        assert_eq!(renamed_project_path("/a/Trailer.fcproj").as_deref(), Some("/a/Trailer.free-film"));
        assert_eq!(renamed_project_path("/a/Trailer.free-film"), None);
        assert_eq!(renamed_project_path("/a/Trailer.otio"), None);
    }

    #[test]
    fn format_ids_old_and_new() {
        for (new, old) in FORMAT_IDS {
            assert!(is_format(new, new) && is_format(old, new), "{new}");
            assert!(!is_format(new, old) || new == old);
            assert!(!new.contains(concat!("film", "craft")));
        }
        assert!(!is_format("something.else", "freehold-film.project"));
        let mut st = crate::ProjectSettings { renderer: concat!("Film", "Craft Software Only (CPU)").into(), ..Default::default() };
        read_old_settings(&mut st);
        assert_eq!(st.renderer, "Freehold Film Software Only (CPU)");
        let mut st = crate::ProjectSettings { renderer: "Something else".into(), ..Default::default() };
        read_old_settings(&mut st);
        assert_eq!(st.renderer, "Something else");
    }
}
