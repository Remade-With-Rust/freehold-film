//! Freehold: MCP (an agent process, as `freehold-film-cli mcp` marks it) is told which files a project
//! names but can't find, and nothing more: it never reads this PC's link cache, even when the cache knows
//! the files, never asks, and teaches the cache nothing. Its own process, so the process flag stays here.

use std::path::{Path, PathBuf};

use filmcraft_automation::FilmcraftMcp;
use filmcraft_engine::{Session, freehold_paths};
use serde_json::{Value, json};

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

#[tokio::test(flavor = "multi_thread")]
async fn mcp_is_told_what_is_missing_and_never_reads_or_writes_the_link_cache() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root: PathBuf = std::env::temp_dir().join(format!("fh-film-mcp-{}-{nanos}", std::process::id()));
    let cache = root.join("cache.json");
    freehold_paths::set_link_cache_file(Some(cache.clone()));
    // the author saves: this PC's cache learns where the outside files are
    let (a, b) = (root.join("Footage").join("a.wav"), root.join("Footage").join("b.wav"));
    write_wav(&a, 4800, 440.0);
    write_wav(&b, 4800, 660.0);
    let project = root.join("Project").join("cut.free-film");
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    let mut session = Session::default();
    session.execute("file.import", json!({"paths": [s(&a), s(&b)]})).unwrap();
    session.execute("file.save", json!({"path": s(&project)})).unwrap();
    let before = std::fs::read(&cache).unwrap();
    let known: Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(known.as_object().unwrap().len(), 2, "the cache knows both files: {known}");
    // MCP on the same PC, with that cache
    freehold_paths::set_agent_process(true);
    let mcp = FilmcraftMcp::headless(Session::default());
    let r = mcp.run("file.open", json!({"path": s(&project)})).await.unwrap();
    let missing: Vec<&str> = r["missingFiles"].as_array().unwrap().iter().map(|m| m["stored"].as_str().unwrap()).collect();
    assert_eq!(missing, vec!["a.wav", "b.wav"], "MCP can't locate them through this PC's cache: {r}");
    let st = mcp.run("media.status", json!({})).await.unwrap();
    assert!(st.as_array().unwrap().iter().all(|m| m["status"] == "missing"), "{st}");
    let lm = mcp.run("media.linkMedia", json!({})).await.unwrap();
    assert_eq!(lm["missing"].as_array().unwrap().len(), 2);
    // no host folder in what MCP is told about the files
    let text = r.to_string();
    assert!(!text.contains(&s(&root.join("Footage")).replace('\\', "\\\\")), "the cache's folder never reaches the agent: {text}");
    // its relink and save teach the cache nothing, and the file still holds names only
    let st = mcp.run("media.status", json!({})).await.unwrap();
    let item = st.as_array().unwrap().iter().find(|m| m["name"].as_str().is_some_and(|n| n.starts_with('a'))).unwrap()["item"].as_u64().unwrap();
    mcp.run("media.relink", json!({"item": item, "path": s(&a), "relinkOthers": false})).await.unwrap();
    mcp.run("file.save", json!({})).await.unwrap();
    assert_eq!(std::fs::read(&cache).unwrap(), before, "MCP taught the cache nothing");
    let saved = String::from_utf8_lossy(&std::fs::read(&project).unwrap()).into_owned();
    assert!(saved.contains("\"a.wav\"") && saved.contains("\"b.wav\"") && !saved.contains(&s(&root).replace('\\', "\\\\")), "names only");
    freehold_paths::set_agent_process(false);
    freehold_paths::set_link_cache_file(None);
}
