//! Freehold's names in Film's own files (Tim, 2026-11-07 and 2026-11-08): a save carries only the
//! Freehold names (`.free-film`, `freehold-film.project`, ...), and a file FilmCraft wrote (`.fcproj`,
//! `.fcgt`, its format ids) still opens. A file takes the new name only when a person saves it.
//! Each old-name read can be turned off in a debug build with `FH_PROOF_OFF=<old name>`
//! (`filmcraft_project::freehold`), and the test that covers it then fails. Written by brandkit.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use filmcraft_engine::Session;
use filmcraft_engine::project::freehold;
use serde_json::{Value, json};

/// What FilmCraft wrote, spelled out here so a rename can't change both sides of the test.
const OLD_PROJECT_ID: &str = concat!("film", "craft.project");
const OLD_TEMPLATE_ID: &str = concat!("film", "craft.graphicsTemplate");
const OLD_EFFECT_PRESETS_ID: &str = concat!("film", "craft.effect-presets");
const OLD_EXPORT_PRESETS_ID: &str = concat!("film", "craft.export-presets");
const OLD_SHORTCUTS_ID: &str = concat!("film", "craft-keyboard-shortcuts");
const OLD_FCP7_PREFIX: &str = concat!("film", "craft:");
const OLD_PROJECT_EXT: &str = concat!("fc", "proj");
const OLD_TEMPLATE_EXT: &str = concat!("fc", "gt");
const OLD: &str = concat!("film", "craft");

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("freehold-film-names-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ps(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn demo(data: &Path) -> Session {
    let mut s = Session::default();
    s.execute("file.openDemoProject", json!({})).unwrap();
    s.prefs_path = Some(data.join("preferences.json"));
    s
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

/// `bytes`, a Freehold save, rewritten into what FilmCraft wrote: its format id and generator.
fn as_filmcraft_wrote(path: &Path, old_id: &str) -> Vec<u8> {
    let mut v = read_json(path);
    let new = v["format"].as_str().unwrap().to_string();
    assert_eq!(freehold::old_format_id(&new), Some(old_id));
    v["format"] = json!(old_id);
    if v.get("generator").is_some() {
        v["generator"] = json!(concat!("Film", "Craft 0.20.1"));
    }
    serde_json::to_vec_pretty(&v).unwrap()
}

#[test]
fn a_fresh_save_carries_only_freehold_names() {
    let dir = temp("fresh");
    let mut s = demo(&dir);
    let path = dir.join("cut.free-film");
    s.execute("file.saveAs", json!({"path": ps(&path)})).unwrap();
    let v = read_json(&path);
    assert_eq!(v["format"], "freehold-film.project");
    assert!(v["generator"].as_str().unwrap().starts_with("Freehold Film "), "{}", v["generator"]);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(OLD_PROJECT_ID) && !text.contains(&format!(".{OLD_PROJECT_EXT}\"")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_project_filmcraft_wrote_opens_and_save_writes_it_beside_under_the_new_name() {
    let dir = temp("old-project");
    let mut s = demo(&dir);
    let fresh = dir.join("fresh.free-film");
    s.execute("file.saveAs", json!({"path": ps(&fresh)})).unwrap();
    let old_path = dir.join(format!("talk.{OLD_PROJECT_EXT}"));
    let old = as_filmcraft_wrote(&fresh, OLD_PROJECT_ID);
    std::fs::write(&old_path, &old).unwrap();

    let mut t = Session::default();
    t.execute("file.open", json!({"path": ps(&old_path)})).unwrap();
    assert_eq!(*t.project, *s.project, "opens as the same project");
    let r = t.execute("file.save", json!({})).unwrap();
    let new_path = dir.join("talk.free-film");
    assert_eq!(r["path"].as_str(), Some(&*ps(&new_path)), "{r}");
    assert_eq!(t.path.as_deref(), Some(&*ps(&new_path)), "the project is now the new file");
    assert_eq!(read_json(&new_path)["format"], "freehold-film.project");
    assert_eq!(std::fs::read(&old_path).unwrap(), old, "the old file is untouched");

    // With the new name taken, Save keeps to the file that was opened rather than replace another.
    let mut u = Session::default();
    u.execute("file.open", json!({"path": ps(&old_path)})).unwrap();
    let r = u.execute("file.save", json!({})).unwrap();
    assert_eq!(r["path"].as_str(), Some(&*ps(&old_path)), "{r}");
    assert_eq!(read_json(&old_path)["format"], "freehold-film.project", "and writes Freehold's format id");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_old_project_extension_is_still_a_project() {
    let old = format!("cut.{OLD_PROJECT_EXT}");
    assert!(freehold::is_project_name(&old) && freehold::is_project_name(&old.to_uppercase()));
    assert!(freehold::is_project_name("cut.free-film"));
    assert_eq!(filmcraft_engine::media_browser::kind_of(&old), Some("project"));
    assert_eq!(filmcraft_engine::media_browser::kind_of("cut.free-film"), Some("project"));
    assert_eq!(freehold::project_open_extensions(), ["free-film", OLD_PROJECT_EXT]);
    assert_eq!(freehold::PROJECT_EXTENSION, "free-film");
}

#[test]
fn a_graphics_template_filmcraft_wrote_installs() {
    let dir = temp("template");
    let mut s = demo(&dir);
    s.execute("playhead.set", json!({"seconds": 600})).unwrap();
    let r = s.execute("graphics.newText", json!({"text": "Headline"})).unwrap();
    let clip = r["clip"].as_u64().unwrap_or_else(|| panic!("{r}"));
    let r = s.execute("graphics.template.export", json!({"clip": clip, "name": "Show Title"})).unwrap();
    let path = PathBuf::from(r["path"].as_str().unwrap());
    assert!(ps(&path).ends_with("show-title.free-film-template"), "{}", path.display());
    assert_eq!(read_json(&path)["format"], "freehold-film.graphicsTemplate");

    let old_path = dir.join(format!("old title.{OLD_TEMPLATE_EXT}"));
    let mut v = read_json(&path);
    v["format"] = json!(OLD_TEMPLATE_ID);
    v["name"] = json!("Old Title");
    std::fs::write(&old_path, serde_json::to_vec(&v).unwrap()).unwrap();
    let ins = s.execute("graphics.template.install", json!({"path": ps(&old_path)})).unwrap();
    let dest = ins["path"].as_str().unwrap();
    assert!(dest.ends_with("old-title.free-film-template"), "installs under the new name: {dest}");
    assert_eq!(read_json(Path::new(dest))["format"], "freehold-film.graphicsTemplate");

    // A template FilmCraft left in the library folder is listed.
    let lib = Path::new(dest).parent().unwrap().to_path_buf();
    v["name"] = json!("Left Behind");
    std::fs::write(lib.join(format!("left-behind.{OLD_TEMPLATE_EXT}")), serde_json::to_vec(&v).unwrap()).unwrap();
    let list = s.execute("graphics.template.list", json!({"source": "user"})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|t| t["name"] == "Left Behind"), "{list}");
    assert_eq!(freehold::template_open_extensions(), ["free-film-template", OLD_TEMPLATE_EXT]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn effect_presets_filmcraft_wrote_import() {
    let dir = temp("effect-presets");
    let mut s = demo(&dir);
    let path = dir.join("p.json");
    s.execute("presets.export", json!({"path": ps(&path), "names": ["Fade In"]})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("freehold-film.effect-presets") && !text.contains(OLD_EFFECT_PRESETS_ID));
    let old_path = dir.join("old.json");
    let old = as_filmcraft_wrote(&path, OLD_EFFECT_PRESETS_ID);
    std::fs::write(&old_path, &old).unwrap();
    assert!(filmcraft_engine::presets::is_preset_file(&old_path, &old), "recognised by its content");
    let mut t = demo(&dir);
    t.execute("presets.import", json!({"path": ps(&old_path)})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_presets_filmcraft_wrote_import() {
    let dir = temp("export-presets");
    let mut s = demo(&dir);
    let path = dir.join("e.json");
    s.execute("export.presets.export", json!({"path": ps(&path)})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("freehold-film.export-presets") && !text.contains(OLD_EXPORT_PRESETS_ID), "{text}");
    let old_path = dir.join("old.json");
    std::fs::write(&old_path, as_filmcraft_wrote(&path, OLD_EXPORT_PRESETS_ID)).unwrap();
    s.execute("export.presets.import", json!({"path": ps(&old_path)})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keyboard_shortcuts_filmcraft_wrote_import() {
    let dir = temp("shortcuts");
    let mut s = demo(&dir);
    let path = dir.join("keys.json");
    s.execute("shortcuts.export", json!({"path": ps(&path)})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("freehold-film-keyboard-shortcuts") && !text.contains(OLD_SHORTCUTS_ID));
    let old_path = dir.join("old.json");
    std::fs::write(&old_path, as_filmcraft_wrote(&path, OLD_SHORTCUTS_ID)).unwrap();
    s.execute("shortcuts.import", json!({"path": ps(&old_path), "activate": false})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// FCP 7 XML carries Film's own generators under an effect id prefix.
#[test]
fn fcp7_xml_filmcraft_wrote_keeps_its_generators() {
    let dir = temp("fcp7");
    let mut s = demo(&dir);
    let new_dir = dir.join("new");
    let old_dir = dir.join("old");
    std::fs::create_dir_all(&new_dir).unwrap();
    std::fs::create_dir_all(&old_dir).unwrap();
    let path = new_dir.join("demo.xml");
    s.execute("file.exportFcp7Xml", json!({"path": ps(&path)})).unwrap();
    let xml = std::fs::read_to_string(&path).unwrap();
    assert!(xml.contains("<effectid>freehold-film:"), "the demo has Film's own generators");
    assert!(!xml.contains(OLD_FCP7_PREFIX));
    // The demo's generators are named after their scenes, which the reader would also recognise
    // without the effect id; renamed, only the id says what each one is.
    const ID: &str = "<effectid>freehold-film:";
    let mut parts: Vec<String> = xml.split(ID).map(str::to_string).collect();
    let n = parts.len();
    for p in parts.iter_mut().take(n - 1) {
        let at = p.rfind("<name>").unwrap();
        let end = at + p[at..].find("</name>").unwrap() + "</name>".len();
        p.replace_range(at..end, "<name>Renamed generator</name>");
    }
    let xml = parts.join(ID);
    std::fs::write(&path, &xml).unwrap();
    let old_path = old_dir.join("demo.xml");
    std::fs::write(&old_path, xml.replace("<effectid>freehold-film:", &format!("<effectid>{OLD_FCP7_PREFIX}"))).unwrap();

    let import = |p: &Path| {
        let mut t = Session::default();
        t.execute("file.import", json!({"paths": [ps(p)]})).unwrap();
        t.project.to_json()
    };
    assert_eq!(import(&old_path), import(&path), "the old prefix reads as the new one");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each name in the module's table, old to new, for MATA's catalogue; no new name carries the old one.
#[test]
fn no_new_name_carries_the_old_one() {
    for new in [
        "freehold-film.project",
        "freehold-film.graphicsTemplate",
        "freehold-film.export-presets",
        "freehold-film.effect-presets",
        "freehold-film.effect-preset-library",
        "freehold-film-keyboard-shortcuts",
    ] {
        assert!(freehold::old_format_id(new).is_some_and(|old| old.starts_with(OLD)), "{new}");
        assert!(!new.contains(OLD));
    }
    assert_eq!(filmcraft_format::FORMAT_ID, "freehold-film.project");
    assert_eq!(filmcraft_project::gtemplate::TEMPLATE_FORMAT, "freehold-film.graphicsTemplate");
    assert_eq!(filmcraft_project::gtemplate::TEMPLATE_EXTENSION, "free-film-template");
}

/// A project FilmCraft saved with its software renderer chosen opens on Freehold's software renderer.
#[test]
fn a_project_filmcraft_wrote_keeps_its_renderer() {
    let dir = temp("renderer");
    let mut s = demo(&dir);
    let fresh = dir.join("fresh.free-film");
    s.execute("file.saveAs", json!({"path": ps(&fresh)})).unwrap();
    let mut v: Value = serde_json::from_slice(&as_filmcraft_wrote(&fresh, OLD_PROJECT_ID)).unwrap();
    v["project"]["settings"]["renderer"] = json!(concat!("Film", "Craft Software Only (CPU)"));
    let old_path = dir.join(format!("cpu.{OLD_PROJECT_EXT}"));
    std::fs::write(&old_path, serde_json::to_vec(&v).unwrap()).unwrap();
    let mut t = Session::default();
    t.execute("file.open", json!({"path": ps(&old_path)})).unwrap();
    assert_eq!(t.project.settings.renderer, filmcraft_engine::project_tools::RENDERER_SOFTWARE);
    let _ = std::fs::remove_dir_all(&dir);
}
