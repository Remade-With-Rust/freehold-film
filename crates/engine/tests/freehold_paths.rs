//! Freehold: no absolute paths in saved files, and the per-PC link cache (the user's rule, 2026-11-18).
//! Each test points the link cache at its own file; none of them touches the app-data one.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_engine::freehold_paths::{self, stored};
use filmcraft_engine::{FsServices, Services, Session};
use serde_json::{Value, json};

/// The link cache is one file per process: tests that point it somewhere run one at a time.
static CACHE: Mutex<()> = Mutex::new(());

fn tmp_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("fh-film-paths-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A 16-bit stereo 48 kHz WAV of `frames` samples of a tone at `hz` (different files differ in content).
fn write_wav(path: &Path, frames: usize, hz: f32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data = (frames * 4) as u32;
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(48_000u32.to_le_bytes());
    b.extend((48_000u32 * 4).to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(data.to_le_bytes());
    for i in 0..frames {
        let v = ((i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * 8000.0) as i16;
        b.extend(v.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn ok(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// Each media item's (stored or in-memory) path, by clip name.
fn paths(s: &Session) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = s
        .project
        .items
        .values()
        .filter_map(|i| match i.as_media().map(|m| &m.media) {
            Some(filmcraft_project::MediaRef::File { path }) => Some((i.name.clone(), path.clone())),
            _ => None,
        })
        .collect();
    v.sort();
    v
}

fn status(s: &mut Session) -> Vec<(String, String)> {
    let st = ok(s, "media.status", json!({}));
    let mut v: Vec<(String, String)> =
        st.as_array().unwrap().iter().map(|m| (m["name"].as_str().unwrap_or_default().to_string(), m["status"].as_str().unwrap_or_default().to_string())).collect();
    v.sort();
    v
}

/// The saved file's media and proxy paths.
fn file_paths(file: &Path) -> Vec<String> {
    let doc: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let mut out = Vec::new();
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if let Some(Value::Object(f)) = o.get("File")
                    && let Some(Value::String(p)) = f.get("path")
                {
                    out.push(p.clone());
                }
                o.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(&doc, &mut out);
    out.sort();
    out
}

/// Nothing in the saved file names a folder of this PC, its drive, the user or the machine.
fn assert_no_host_names(file: &Path, roots: &[&Path]) {
    let text = String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
    let lower = text.to_lowercase();
    for root in roots {
        for spelling in [s(root), s(root).replace('\\', "/"), s(root).replace('\\', "\\\\")] {
            assert!(!lower.contains(&spelling.to_lowercase()), "the file names {spelling}");
        }
    }
    let temp = s(&std::env::temp_dir());
    assert!(!lower.contains(&temp.replace('\\', "\\\\").to_lowercase().trim_end_matches('\\').to_string()), "the file names the temp folder");
    for var in ["USERNAME", "USER", "COMPUTERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(var)
            && v.len() >= 3
        {
            assert!(!lower.contains(&format!("\\\\{}", v.to_lowercase())) && !lower.contains(&format!("/{}/", v.to_lowercase())), "the file names {var}");
            assert!(!text.contains(&format!("\"{v}\"")), "the file holds {var} as a value");
        }
    }
    let drive = regex_like_drive(&text);
    assert!(drive.is_none(), "the file holds a drive path: {drive:?}");
}

/// The first `X:\` or `X:/` inside a JSON string, if any.
fn regex_like_drive(text: &str) -> Option<String> {
    let b = text.as_bytes();
    (1..b.len().saturating_sub(2)).find(|&i| b[i - 1] == b'"' && b[i].is_ascii_alphabetic() && b[i + 1] == b':' && (b[i + 2] == b'\\' || b[i + 2] == b'/')).map(|i| text[i..(i + 12).min(text.len())].to_string())
}

/// A project at `<root>/Project/cut.free-film` using `Project/Media/inside.wav` and `<root>/Footage/outside.wav`
/// (and `second.wav` beside it), saved; returns (project file, inside, outside, second).
fn saved_project(root: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let project = root.join("Project").join("cut.free-film");
    let inside = root.join("Project").join("Media").join("inside.wav");
    let outside = root.join("Footage").join("outside.wav");
    let second = root.join("Footage").join("second.wav");
    write_wav(&inside, 4800, 440.0);
    write_wav(&outside, 4800, 660.0);
    write_wav(&second, 4800, 880.0);
    let mut session = Session::default();
    let r = ok(&mut session, "file.import", json!({"paths": [s(&inside), s(&outside), s(&second)]}));
    // a sequence, so the Project Manager has something to collect
    ok(&mut session, "file.newSequenceFromClip", json!({"items": [r["items"][0]]}));
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    ok(&mut session, "file.save", json!({"path": s(&project)}));
    (project, inside, outside, second)
}

fn open(path: &Path) -> (Session, Value) {
    let mut session = Session::default();
    let r = ok(&mut session, "file.open", json!({"path": s(path)}));
    (session, r)
}

#[test]
fn the_rule() {
    let base = std::env::temp_dir().join("fh-rule");
    let owner = s(&base.join("cut.free-film"));
    let o = Some(owner.as_str());
    assert_eq!(stored(o, &s(&base.join("Media").join("a b.mov"))), "Media/a b.mov", "inside: relative");
    assert_eq!(stored(o, &s(&base.join("a.mov"))), "a.mov");
    assert_eq!(stored(o, r"\\host\share\clips\x.mov"), "x.mov", "a share: the name");
    assert_eq!(stored(o, r"C:\Users\someone\Desktop\x.mov"), "x.mov", "another PC's folder: the name");
    assert_eq!(stored(o, "/home/someone/x.mov"), "x.mov");
    assert_eq!(stored(o, "../elsewhere/x.mov"), "x.mov", "no climbing out");
    assert_eq!(stored(None, &s(&base.join("a.mov"))), "a.mov", "no folder: the name");
    assert_eq!(stored(o, "Media/a.mov"), "Media/a.mov", "a stored name stays");
    assert_eq!(stored(o, "file:///C:/Users/someone/x%20y.mov"), "x y.mov", "a file URL: the name");
    assert_eq!(stored(o, "https://example.com/x.mov"), "https://example.com/x.mov", "a URL stays");
    assert_eq!(freehold_paths::leaf(r"C:\a\b\look.cube"), "look.cube");
}

#[test]
fn the_authors_pc_reopens_silently_and_the_file_holds_no_absolute_path() {
    let _one = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tmp_dir("author");
    let cache = root.join("appdata").join("link-cache.json");
    freehold_paths::set_link_cache_file(Some(cache.clone()));
    let (project, inside, outside, second) = saved_project(&root);
    assert_eq!(file_paths(&project), vec!["Media/inside.wav".to_string(), "outside.wav".into(), "second.wav".into()]);
    assert_no_host_names(&project, &[&root]);
    // the cache holds the two outside files, keyed by the project, and nothing else
    let c: Value = serde_json::from_slice(&std::fs::read(&cache).unwrap()).unwrap();
    let c = c.as_object().unwrap();
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!(c[&format!("{}|outside.wav", s(&project))], json!(s(&outside)));
    // the author's reopen: everything online, paths absolute in memory, nothing reported missing
    let (mut session, reply) = open(&project);
    assert_eq!(reply["missingFiles"], json!([]), "{reply}");
    assert!(status(&mut session).iter().all(|(_, st)| st == "online"), "{:?}", status(&mut session));
    let p = paths(&session);
    assert_eq!(p.iter().map(|(_, x)| x.clone()).collect::<Vec<_>>(), vec![s(&inside), s(&outside), s(&second)]);
    assert!(!session.offline.prompt, "nothing to ask");
    freehold_paths::set_link_cache_file(None);
}

#[test]
fn another_pc_reports_what_is_missing_and_linking_one_file_finds_the_others_and_is_cached() {
    let _one = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tmp_dir("other");
    freehold_paths::set_link_cache_file(Some(root.join("author-cache.json")));
    let (project, _inside, outside, second) = saved_project(&root);
    // "another PC": a fresh cache, and the footage somewhere else, one level down
    let cache = root.join("other-cache.json");
    freehold_paths::set_link_cache_file(Some(cache.clone()));
    let moved = root.join("Elsewhere").join("Day 1");
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::rename(&outside, moved.join("outside.wav")).unwrap();
    std::fs::rename(&second, moved.join("second.wav")).unwrap();
    let (mut session, reply) = open(&project);
    let missing: Vec<&str> = reply["missingFiles"].as_array().unwrap().iter().map(|m| m["stored"].as_str().unwrap()).collect();
    assert_eq!(missing, vec!["outside.wav", "second.wav"], "{reply}");
    assert!(session.offline.prompt, "a person's open asks (the Link Media dialog)");
    assert_eq!(status(&mut session).iter().filter(|(_, st)| st == "missing").count(), 2);
    // the person links one (Link Media); the other is found in that folder's tree
    let item = session.project.items.values().find(|i| i.name.starts_with("outside")).unwrap().id.0;
    let r = ok(&mut session, "media.relink", json!({"item": item, "path": s(&root.join("Elsewhere").join("Day 1").join("outside.wav"))}));
    assert_eq!(r["relinked"].as_array().unwrap().len(), 2, "{r}");
    assert!(status(&mut session).iter().all(|(_, st)| st == "online"));
    // a relink of a moved folder from a bare name: picked in the parent's tree too
    let c: Value = serde_json::from_slice(&std::fs::read(&cache).unwrap()).unwrap();
    assert!(c.as_object().unwrap().len() >= 1, "the answer is cached: {c}");
    ok(&mut session, "file.save", json!({}));
    assert_eq!(file_paths(&project), vec!["Media/inside.wav".to_string(), "outside.wav".into(), "second.wav".into()], "still names only");
    let (mut again, reply) = open(&project);
    assert_eq!(reply["missingFiles"], json!([]), "this PC now reopens silently: {reply}");
    assert!(status(&mut again).iter().all(|(_, st)| st == "online"));
    freehold_paths::set_link_cache_file(None);
}

#[test]
fn a_file_beside_the_project_with_the_clips_name_but_not_its_content_stays_missing() {
    let _one = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tmp_dir("fingerprint");
    freehold_paths::set_link_cache_file(Some(root.join("author-cache.json")));
    let (project, _inside, outside, _second) = saved_project(&root);
    freehold_paths::set_link_cache_file(Some(root.join("other-cache.json")));
    // beside the project: the real second.wav, and a different file named outside.wav
    std::fs::copy(root.join("Footage").join("second.wav"), root.join("Project").join("second.wav")).unwrap();
    write_wav(&root.join("Project").join("outside.wav"), 4800, 220.0);
    let (mut session, reply) = open(&project);
    let missing: Vec<&str> = reply["missingFiles"].as_array().unwrap().iter().map(|m| m["stored"].as_str().unwrap()).collect();
    assert_eq!(missing, vec!["outside.wav"], "the same name, not the same file: {reply}");
    let st = status(&mut session);
    assert_eq!(st.iter().find(|(n, _)| n.starts_with("second")).unwrap().1, "online", "the real file beside the project is used");
    assert_eq!(st.iter().find(|(n, _)| n.starts_with("outside")).unwrap().1, "missing");
    // the person links the real one
    let item = session.project.items.values().find(|i| i.name.starts_with("outside")).unwrap().id.0;
    ok(&mut session, "media.relink", json!({"item": item, "path": s(&outside), "relinkOthers": false}));
    assert!(status(&mut session).iter().all(|(_, st)| st == "online"));
    freehold_paths::set_link_cache_file(None);
}

/// A project file as -2 and upstream wrote it: absolute paths.
fn old_style(project: &Path, paths: &[&str]) {
    let (mut session, _) = open(project);
    let mut doc: Value = serde_json::from_slice(&std::fs::read(project).unwrap()).unwrap();
    let mut k = 0;
    fn walk(v: &mut Value, paths: &[&str], k: &mut usize) {
        match v {
            Value::Object(o) => {
                if let Some(Value::Object(f)) = o.get_mut("File")
                    && let Some(p) = f.get_mut("path")
                    && *k < paths.len()
                {
                    *p = json!(paths[*k]);
                    *k += 1;
                }
                o.values_mut().for_each(|x| walk(x, paths, k));
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, paths, k)),
            _ => {}
        }
    }
    walk(&mut doc, paths, &mut k);
    assert_eq!(k, paths.len());
    std::fs::write(project, serde_json::to_vec(&doc).unwrap()).unwrap();
    let _ = ok(&mut session, "media.status", json!({}));
}

/// The file system, remembering every path it is asked about.
#[derive(Default)]
struct Recording(Arc<Mutex<Vec<String>>>);

impl Services for Recording {
    fn read_file(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0.lock().unwrap().push(path.into());
        FsServices.read_file(path)
    }
    fn write_file(&self, path: &str, data: &[u8]) -> std::io::Result<()> {
        self.0.lock().unwrap().push(path.into());
        FsServices.write_file(path, data)
    }
    fn file_size(&self, path: &str) -> std::io::Result<u64> {
        self.0.lock().unwrap().push(path.into());
        FsServices.file_size(path)
    }
    fn read_range(&self, path: &str, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        self.0.lock().unwrap().push(path.into());
        FsServices.read_range(path, offset, len)
    }
    fn reader(&self, path: &str) -> Option<std::io::Result<filmcraft_media::SharedReader>> {
        self.0.lock().unwrap().push(path.into());
        FsServices.reader(path)
    }
    fn list_dir(&self, dir: &str) -> Option<std::io::Result<Vec<String>>> {
        self.0.lock().unwrap().push(dir.into());
        FsServices.list_dir(dir)
    }
}

#[test]
fn an_old_project_with_absolute_paths_opens_local_ones_only_and_the_next_save_strips_them() {
    let _one = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tmp_dir("old");
    let cache = root.join("cache.json");
    freehold_paths::set_link_cache_file(Some(cache.clone()));
    let (project, inside, outside, _second) = saved_project(&root);
    let _ = std::fs::remove_file(&cache);
    // inside and outside absolute, as an old project names them; the third on another computer
    let share = r"\\192.0.2.1\share\Footage\second.wav";
    old_style(&project, &[&s(&inside), &s(&outside), share]);
    let seen = Arc::<Mutex<Vec<String>>>::default();
    let mut session = Session::default();
    session.services = Arc::new(Recording(seen.clone()));
    let reply = ok(&mut session, "file.open", json!({"path": s(&project)}));
    let st = status(&mut session);
    assert_eq!(st.iter().find(|(n, _)| n.starts_with("outside")).unwrap().1, "online", "a local absolute path is followed: {st:?}");
    assert_eq!(st.iter().find(|(n, _)| n.starts_with("inside")).unwrap().1, "online");
    assert_eq!(st.iter().find(|(n, _)| n.starts_with("second")).unwrap().1, "missing", "a share path is never followed");
    assert_eq!(reply["missingFiles"][0]["stored"], "second.wav");
    let second = paths(&session).into_iter().find(|(n, _)| n.starts_with("second")).unwrap().1;
    assert_eq!(second, share, "held as the file named it, and never followed (the media pool refuses a share path)");
    assert!(seen.lock().unwrap().iter().all(|p| !p.contains("192.0.2.1")), "nothing asked the other computer: {:?}", seen.lock().unwrap());
    ok(&mut session, "file.save", json!({}));
    assert_eq!(file_paths(&project), vec!["Media/inside.wav".to_string(), "outside.wav".into(), "second.wav".into()], "stripped on save");
    assert_no_host_names(&project, &[&root]);
    freehold_paths::set_link_cache_file(None);
}

#[test]
fn an_agent_is_told_what_is_missing_asks_nobody_and_teaches_the_cache_nothing() {
    let _one = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tmp_dir("agent");
    let cache = root.join("cache.json");
    freehold_paths::set_link_cache_file(Some(cache.clone()));
    let (project, _inside, outside, _second) = saved_project(&root);
    // the app's control channel (an agent on this thread): the open resolves silently from the cache
    let (session, reply) = freehold_paths::as_agent(|| open(&project));
    assert_eq!(reply["missingFiles"], json!([]));
    assert!(!session.offline.prompt);
    // with the file gone: missing is reported, and nothing asks
    let gone = root.join("gone.wav");
    std::fs::rename(&outside, &gone).unwrap();
    let before = std::fs::read(&cache).unwrap();
    let (mut session, reply) = freehold_paths::as_agent(|| open(&project));
    assert_eq!(reply["missingFiles"][0]["stored"], "outside.wav", "{reply}");
    assert!(!session.offline.prompt, "an agent's open never asks");
    let r = freehold_paths::as_agent(|| ok(&mut session, "media.linkMedia", json!({})));
    assert_eq!(r["missing"].as_array().unwrap().len(), 1);
    assert!(!session.offline.prompt, "nor does its Link Media");
    // an agent's relink and save change nothing in this PC's cache
    let item = session.project.items.values().find(|i| i.name.starts_with("outside")).unwrap().id.0;
    freehold_paths::as_agent(|| ok(&mut session, "media.relink", json!({"item": item, "path": s(&gone), "force": true, "relinkOthers": false})));
    freehold_paths::as_agent(|| ok(&mut session, "file.save", json!({})));
    assert_eq!(std::fs::read(&cache).unwrap(), before, "the agent taught the cache nothing");
    assert_eq!(file_paths(&project), vec!["Media/inside.wav".to_string(), "gone.wav".into(), "second.wav".into()], "and its save stores names");
    // a person's open of the same project asks
    let (session, _) = open(&project);
    assert!(session.offline.prompt, "a person's open asks for gone.wav");
    freehold_paths::set_link_cache_file(None);
}

#[test]
fn luts_scratch_disks_ingest_templates_selections_and_collected_projects_store_no_host_folder() {
    let _one = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tmp_dir("settings");
    let cache = root.join("cache.json");
    freehold_paths::set_link_cache_file(Some(cache.clone()));
    let (project, ..) = saved_project(&root);
    let (mut session, _) = open(&project);
    // a LUT imported from outside: its file name only (the LUT itself is embedded)
    let lut = root.join("Looks").join("teal.cube");
    std::fs::create_dir_all(lut.parent().unwrap()).unwrap();
    std::fs::write(&lut, "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").unwrap();
    ok(&mut session, "lut.import", json!({"path": s(&lut)}));
    // Scratch Disks: previews inside the project, auto-saves outside; ingest destination outside
    let previews = root.join("Project").join("Previews");
    let autosaves = root.join("Backups");
    let ingest = root.join("Ingest Here");
    for d in [&previews, &autosaves, &ingest] {
        std::fs::create_dir_all(d).unwrap();
    }
    ok(&mut session, "file.projectSettings.scratchDisks", json!({"videoPreviews": s(&previews), "autoSave": s(&autosaves)}));
    ok(&mut session, "project.ingestSettings", json!({"destination": s(&ingest)}));
    ok(&mut session, "file.save", json!({}));
    let doc: Value = serde_json::from_slice(&std::fs::read(&project).unwrap()).unwrap();
    let text = doc.to_string();
    assert!(text.contains("\"teal.cube\""), "the LUT's file name");
    let sc = &doc["project"]["settings"]["scratch"];
    let sc = if sc.is_null() { &doc["settings"]["scratch"] } else { sc };
    assert_eq!(sc["videoPreviews"], "Previews", "inside: relative ({doc})");
    assert!(sc["autoSave"].is_null(), "outside: kept on this PC, not in the file");
    assert_no_host_names(&project, &[&root]);
    // the author's reopen gets both folders back
    let (session, _) = open(&project);
    let st = &session.project.settings;
    assert_eq!(st.scratch.video_previews.as_deref(), Some(s(&previews).as_str()));
    assert_eq!(st.scratch.auto_save.as_deref(), Some(s(&autosaves).as_str()), "from this PC's link cache");
    assert_eq!(st.ingest.destination.as_deref(), Some(s(&ingest).as_str()));
    // Save as Template, Export Selection as Project, Collect Files (Project Manager)
    let mut session = session;
    let template = root.join("Templates").join("t.free-film");
    std::fs::create_dir_all(template.parent().unwrap()).unwrap();
    ok(&mut session, "file.saveAsTemplate", json!({"path": s(&template)}));
    assert_eq!(file_paths(&template), vec!["inside.wav".to_string(), "outside.wav".into(), "second.wav".into()]);
    assert_no_host_names(&template, &[&root]);
    let items: Vec<u64> = session.project.items.values().filter(|i| i.as_media().is_some()).map(|i| i.id.0).collect();
    let selection = root.join("Project").join("part.free-film");
    ok(&mut session, "file.exportSelectionProject", json!({"path": s(&selection), "items": items}));
    assert_eq!(file_paths(&selection), vec!["Media/inside.wav".to_string(), "outside.wav".into(), "second.wav".into()]);
    let collected = root.join("Collected");
    ok(&mut session, "file.projectManager", json!({"destination": s(&collected), "mode": "collect", "excludeUnused": false, "projectName": "collected", "wait": true}));
    let mut file = collected.join("collected.free-film");
    for _ in 0..200 {
        if file_paths_ok(&file) {
            break;
        }
        session.poll_persistence();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    if !file.exists() {
        file = std::fs::read_dir(&collected).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "free-film")).expect("a collected project");
    }
    let collected_paths = file_paths(&file);
    assert_eq!(collected_paths.len(), 3, "{collected_paths:?}");
    assert!(collected_paths.iter().all(|p| !Path::new(p).is_absolute() && !p.contains(':')), "relative to the collected project: {collected_paths:?}");
    assert_no_host_names(&file, &[&root]);
    freehold_paths::set_link_cache_file(None);
}

fn file_paths_ok(file: &Path) -> bool {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).is_some()
}

#[test]
fn auto_save_copies_are_stored_relative_to_themselves_and_the_journal_keeps_its_paths() {
    let root = tmp_dir("autosave");
    let _one = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    freehold_paths::set_link_cache_file(Some(root.join("cache.json")));
    let (project, inside, outside, _) = saved_project(&root);
    let (session, _) = open(&project);
    freehold_paths::set_link_cache_file(None);
    let auto = root.join("Project").join("Auto-Save");
    let bytes = freehold_paths::autosave_bytes(&session.project, &auto, false);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("\"inside.wav\"") && text.contains("\"outside.wav\""), "names: the media aren't inside the Auto-Save folder");
    assert!(!text.contains(&s(&root).replace('\\', "\\\\")), "no host folder in an Auto-Save copy");
    let inner = freehold_paths::autosave_bytes(&session.project, &root.join("Project").join("Media").join("x"), false);
    assert!(String::from_utf8_lossy(&inner).contains("\"inside.wav\""));
    let journal = String::from_utf8_lossy(&freehold_paths::autosave_bytes(&session.project, &auto, true)).into_owned();
    assert!(journal.contains(&s(&inside).replace('\\', "\\\\")) && journal.contains(&s(&outside).replace('\\', "\\\\")), "the recovery journal (app data) keeps them");
}

#[test]
fn an_export_preset_file_names_its_watermark_and_an_import_finds_it_beside_the_file() {
    let root = tmp_dir("presets");
    let mark = root.join("Brand").join("logo.png");
    std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
    std::fs::write(&mark, b"not read here").unwrap();
    let mut session = Session::default();
    let settings = json!({"effects": {"imageOverlay": {"enabled": true, "path": s(&mark)}}});
    ok(&mut session, "export.presets.save", json!({"name": "Branded", "from": "Match Source - Adaptive High Bitrate", "settings": settings}));
    let file = root.join("Shared").join("branded.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    ok(&mut session, "export.presets.export", json!({"path": s(&file), "names": ["Branded"]}));
    let doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let path = doc["presets"][0]["settings"]["effects"]["image_overlay"]["path"].clone();
    let path = if path.is_null() { doc["presets"][0]["settings"]["effects"]["imageOverlay"]["path"].clone() } else { path };
    assert_eq!(path, "logo.png", "{doc}");
    assert_no_host_names(&file, &[&root]);
    // another PC: the logo beside the preset file
    std::fs::copy(&mark, root.join("Shared").join("logo.png")).unwrap();
    let mut other = Session::default();
    ok(&mut other, "export.presets.import", json!({"path": s(&file)}));
    let got = ok(&mut other, "export.presets.get", json!({"name": "Branded"}));
    assert!(got.to_string().contains(&s(&root.join("Shared").join("logo.png")).replace('\\', "\\\\")), "{got}");
}
