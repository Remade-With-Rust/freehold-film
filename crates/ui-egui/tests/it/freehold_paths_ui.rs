//! Freehold: the ask-once for files a project names by file name only is upstream's Link Media dialog. A
//! person's open on another PC asks (here the app started with the project, as main.rs opens a project
//! named on the command line: a double-click), Locate… answers through the real dialog code with the
//! native picker answered by the test, the other files are found in the chosen file's folder, and this
//! PC's link cache learns every answer, so the next open is silent. The app's control channel (an agent)
//! opens silently: no dialog, and the cache learns nothing.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_engine::freehold_paths;
use filmcraft_ui_egui::FilmcraftApp;
use filmcraft_ui_egui::control::ControlRequest;
use serde_json::{Value, json};

/// The link cache is one file per process.
static CACHE: Mutex<()> = Mutex::new(());

fn tmp_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("fh-film-ui-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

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

struct Driver {
    harness: Harness<'static, FilmcraftApp>,
    tx: Sender<ControlRequest>,
}

impl Driver {
    fn new(session: Session) -> Self {
        let (tx, rx) = channel();
        let app = FilmcraftApp::new(session).with_control(rx);
        let harness = Harness::builder().with_size(egui::vec2(1600.0, 980.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
        let mut d = Driver { harness, tx };
        d.frames(4);
        d
    }
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            let ctx = self.harness.ctx.clone();
            let mut raw = std::mem::take(self.harness.input_mut());
            eframe::App::raw_input_hook(self.harness.state_mut(), &ctx, &mut raw);
            *self.harness.input_mut() = raw;
            self.harness.step();
        }
    }
    /// A request over the app's control channel (an agent's).
    fn call(&mut self, method: &str, params: Value) -> Value {
        let (req, reply) = ControlRequest::new(method, params.clone());
        self.tx.send(req).unwrap();
        for _ in 0..600 {
            self.frames(1);
            if let Ok(v) = reply.try_recv() {
                return v;
            }
        }
        panic!("no reply to {method} {params}");
    }
    fn ok(&mut self, method: &str, params: Value) -> Value {
        let v = self.call(method, params.clone());
        assert_eq!(v["ok"], json!(true), "{method} {params} failed: {v}");
        v["result"].clone()
    }
    fn click(&mut self, id: &str) {
        self.ok("ui.click", json!({"id": id}));
        self.frames(3);
    }
    fn ids(&mut self, prefix: &str) -> Vec<String> {
        let v = self.ok("ui.elements", json!({"prefix": prefix}));
        v.as_array().unwrap().iter().filter_map(|e| e["id"].as_str().map(str::to_string)).collect()
    }
    fn app(&mut self) -> &mut FilmcraftApp {
        self.harness.state_mut()
    }
}

/// `<root>/Project/cut.free-film` using `<root>/Footage/{a,b}.wav`, saved with this PC's cache at `cache`.
fn project(root: &Path, cache: &Path) -> PathBuf {
    freehold_paths::set_link_cache_file(Some(cache.to_path_buf()));
    let files = [root.join("Footage").join("a.wav"), root.join("Footage").join("b.wav")];
    write_wav(&files[0], 9600, 440.0);
    write_wav(&files[1], 9600, 660.0);
    let mut session = Session::default();
    session.execute("file.import", json!({"paths": files.iter().map(|f| s(f)).collect::<Vec<_>>()})).unwrap();
    let path = root.join("Project").join("cut.free-film");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    session.execute("file.save", json!({"path": s(&path)})).unwrap();
    path
}

/// The cache entries for the project at `project`.
fn entries(cache: &Path, project: &Path) -> Vec<(String, String)> {
    let Ok(b) = std::fs::read(cache) else { return Vec::new() };
    let v: Value = serde_json::from_slice(&b).unwrap();
    let prefix = format!("{}|", s(project));
    let mut out: Vec<(String, String)> =
        v.as_object().unwrap().iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(k, v)| (k[prefix.len()..].to_string(), v.as_str().unwrap_or_default().replace('/', std::path::MAIN_SEPARATOR_STR))).collect();
    out.sort();
    out
}

fn all_online(session: &mut Session) -> bool {
    let st = session.execute("media.status", json!({})).unwrap();
    st.as_array().unwrap().iter().all(|m| m["status"] == "online")
}

#[test]
fn a_person_opening_on_another_pc_is_asked_once_and_the_answer_is_cached() {
    let _one = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tmp_dir("ask");
    let path = project(&root, &root.join("author.json"));
    // the author's PC: the app started with the project asks nothing
    let mut session = Session::default();
    session.execute("file.open", json!({"path": s(&path)})).unwrap();
    let mut d = Driver::new(session);
    d.frames(6);
    assert!(d.app().ui.link_media.is_none(), "the author's PC finds everything");
    drop(d);
    // another PC: a fresh cache, the footage elsewhere; the app started with the project (main.rs's open)
    let other = root.join("other.json");
    freehold_paths::set_link_cache_file(Some(other.clone()));
    let moved = root.join("Elsewhere").join("Day 1");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(root.join("Footage"), &moved).unwrap();
    let mut session = Session::default();
    let r = session.execute("file.open", json!({"path": s(&path)})).unwrap();
    assert_eq!(r["missingFiles"].as_array().unwrap().len(), 2, "{r}");
    let mut d = Driver::new(session);
    d.frames(6);
    assert!(d.app().ui.link_media.is_some(), "a person's open asks: the Link Media dialog");
    assert_eq!(d.ids("linkMedia.row.").len(), 2);
    // Locate… through the dialog's own code; the native picker is answered by the test
    let answer = s(&moved.join("a.wav"));
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = asked.clone();
    d.app().hooks.pick_file_for_relink = Some(Box::new(move |_, _| {
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(answer.clone())
    }));
    d.click("linkMedia.locate");
    d.frames(6);
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "asked once");
    assert!(d.app().ui.link_media.is_none(), "both files linked (the other found in the same folder), the dialog closed");
    assert!(all_online(&mut d.app().session));
    assert_eq!(entries(&other, &path), vec![("a.wav".to_string(), s(&moved.join("a.wav"))), ("b.wav".into(), s(&moved.join("b.wav")))], "this PC cached both");
    drop(d);
    // the next open on this PC is silent
    let mut session = Session::default();
    let r = session.execute("file.open", json!({"path": s(&path)})).unwrap();
    assert_eq!(r["missingFiles"], json!([]));
    let mut d = Driver::new(session);
    d.frames(6);
    assert!(d.app().ui.link_media.is_none(), "asked once: never again on this PC");
    freehold_paths::set_link_cache_file(None);
}

#[test]
fn the_control_channel_opens_silently_and_teaches_the_cache_nothing() {
    let _one = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tmp_dir("agent");
    let path = project(&root, &root.join("author.json"));
    let fresh = root.join("fresh.json");
    freehold_paths::set_link_cache_file(Some(fresh.clone()));
    let mut d = Driver::new(Session::default());
    let r = d.ok("engine.execute", json!({"command": "file.open", "params": {"path": s(&path)}}));
    let missing: Vec<&str> = r["missingFiles"].as_array().unwrap().iter().map(|m| m["stored"].as_str().unwrap()).collect();
    assert_eq!(missing, vec!["a.wav", "b.wav"], "the agent is told what is missing: {r}");
    d.frames(6);
    assert!(d.app().ui.link_media.is_none(), "no dialog for an agent's open");
    assert!(!d.app().session.offline.prompt);
    // nor for its Link Media
    d.ok("ui.menu.invoke", json!({"id": "media.linkMedia"}));
    d.frames(4);
    assert!(d.app().ui.link_media.is_none(), "no dialog for an agent's Link Media");
    // an agent's relink and save teach this PC nothing
    let item = d.app().session.project.items.values().find(|i| i.name.starts_with('a')).unwrap().id.0;
    d.ok("engine.execute", json!({"command": "media.relink", "params": {"item": item, "path": s(&root.join("Footage").join("a.wav")), "relinkOthers": false}}));
    d.ok("engine.execute", json!({"command": "file.save", "params": {}}));
    assert!(entries(&fresh, &path).is_empty(), "nothing cached: {:?}", entries(&fresh, &path));
    freehold_paths::set_link_cache_file(None);
}
