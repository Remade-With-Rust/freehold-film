//! Freehold: no absolute paths in the files a project travels in (the user's rule, 2026-11-18). Upstream
//! stored every media and proxy path as the absolute path it was imported from, so a shared project carried
//! the sender's folders and Windows user name. Now, as in Freehold Texture and Material:
//!
//! - a file inside the project's folder is stored relative to the project (`Media/take 1.mov`);
//! - a file anywhere else is stored as its file name only (`take 1.mov`): no folders, drive or user name;
//! - in memory the paths stay absolute, so everything that reads media works as before;
//! - each PC keeps a private **link cache** in Freehold Film's app-data folder (`data/link-cache.json`, never
//!   in a project, Freehold Material's format): project + stored name -> the absolute path where the file
//!   was. Saves, Link Media and the Scratch Disks folders fill it, so the author's own PC reopens silently;
//! - a name-only file found beside the project counts only when its size and content fingerprint
//!   (MediaIdentity, recorded at import) match: a different take with the same name stays missing;
//! - on another PC, what is found neither beside the project nor in the cache is missing, and when a
//!   person opened the project (the Open dialog, Recent, a dropped file, the app started with the project)
//!   the Link Media dialog asks for it; linking one file searches its folder for the others, and every
//!   answer goes into the cache. **Agents never ask:** over MCP the open reply lists what is missing and
//!   nothing reads the link cache; the app's control channel opens silently and shows no dialog;
//! - an old project's absolute path still opens when it is a file on a local drive (never a network
//!   `\\host\share` path), and the next save strips it (`reads_old("media-path:absolute")`).
//!
//! Also stored by the rule: ProjectLut.source_path (informational) keeps the file name; the Scratch Disks
//! and the ingest destination keep a folder inside the project relative, and a folder outside it moves to
//! this PC's link cache (it was chosen here, and upstream only uses such a folder when it was); Auto-Save
//! copies are stored relative to the auto-save file itself; an export preset file names its watermark by
//! file name (looked for beside the preset file on import). The recovery journal stays absolute: it lives
//! in the app-data folder and never travels. Written by brandkit.

use std::path::{Path, PathBuf};

use filmcraft_project::{ItemId, MediaRef, Project};
use serde_json::{Value, json};

/// How `source` (an absolute path in memory, a stored name, or a `file:` URL) is stored in a project
/// saved at `owner` (`None`: no folder to be relative to).
pub fn stored(owner: Option<&str>, source: &str) -> String {
    if source.is_empty() {
        return String::new();
    }
    if is_file_url(source) {
        return match craft_docpath::resolve(source, None) {
            Ok(p) => stored(owner, &p.to_string_lossy()),
            Err(_) => leaf(source),
        };
    }
    if source.contains("://") {
        return source.to_string();
    }
    let path = Path::new(source);
    if path.is_absolute() || path.has_root() || has_drive(source) {
        if let Some(owner) = owner.map(absolute_of)
            && let Some(folder) = owner.parent()
            && let Ok(inside) = path.strip_prefix(folder)
            && !inside.as_os_str().is_empty()
            && safe_relative(inside)
        {
            return slashes(inside);
        }
        return leaf(source);
    }
    if safe_relative(path) { slashes(path) } else { leaf(source) }
}

fn is_file_url(source: &str) -> bool {
    source.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:"))
}

/// `C:` or `C:\...` read on any OS.
fn has_drive(source: &str) -> bool {
    let b = source.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// A path's last part, whichever separator it was written with (an old project may come from another OS).
pub fn leaf(source: &str) -> String {
    let name = source.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(source);
    name.rsplit(':').next().unwrap_or(name).to_string()
}

/// Only plain names below the folder: no root, drive, `..`, `:` (drive-relative and stream names) or `\` (a
/// Windows path read on another OS).
fn safe_relative(path: &Path) -> bool {
    use std::path::Component;
    path.components().all(|c| match c {
        Component::Normal(part) => !part.to_string_lossy().contains([':', '\\']),
        Component::CurDir => true,
        _ => false,
    }) && path.components().any(|c| matches!(c, Component::Normal(_)))
}

fn slashes(path: &Path) -> String {
    use std::path::Component;
    path.components().filter_map(|c| if let Component::Normal(part) = c { Some(part.to_string_lossy().into_owned()) } else { None }).collect::<Vec<_>>().join("/")
}

fn absolute_of(path: &str) -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path))
    }
    #[cfg(target_arch = "wasm32")]
    {
        PathBuf::from(path)
    }
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// A folder setting (Scratch Disks, ingest destination) as a file at `owner` stores it: relative when it
/// is inside the project's folder, else not at all (it stays in this PC's link cache).
fn stored_folder(owner: Option<&str>, dir: Option<&str>) -> Option<String> {
    let dir = dir.filter(|d| !d.trim().is_empty())?;
    let path = Path::new(dir);
    if !(path.is_absolute() || path.has_root() || has_drive(dir)) {
        return safe_relative(path).then(|| slashes(path));
    }
    let folder = owner.map(absolute_of)?.parent()?.to_path_buf();
    let inside = path.strip_prefix(&folder).ok()?;
    (!inside.as_os_str().is_empty() && safe_relative(inside)).then(|| slashes(inside))
}

/// The four Scratch Disks slots and the ingest destination, by the names the link cache keys them with.
fn folder_slots(p: &mut Project) -> [(&'static str, &mut Option<String>); 5] {
    let st = &mut p.settings;
    [
        ("scratch:captured", &mut st.scratch.captured),
        ("scratch:videoPreviews", &mut st.scratch.video_previews),
        ("scratch:audioPreviews", &mut st.scratch.audio_previews),
        ("scratch:autoSave", &mut st.scratch.auto_save),
        ("ingest:destination", &mut st.ingest.destination),
    ]
}

/// `project` as it is written into a file at `owner` (`None`: a file with no folder).
pub fn for_file(project: &Project, owner: Option<&str>) -> Project {
    // the web build's media paths are the host's virtual names, never a host folder
    if cfg!(target_arch = "wasm32") {
        return project.clone();
    }
    let mut p = project.clone();
    for item in p.items.values_mut() {
        let Some(m) = item.as_media_mut() else { continue };
        if let MediaRef::File { path } = &mut m.media {
            *path = stored(owner, path);
        }
        if let Some(MediaRef::File { path }) = &mut m.proxy {
            *path = stored(owner, path);
        }
    }
    for lut in &mut p.luts {
        lut.source_path = lut.source_path.as_deref().map(leaf).filter(|n| !n.is_empty());
    }
    for (_, slot) in folder_slots(&mut p) {
        *slot = stored_folder(owner, slot.as_deref());
    }
    p
}

/// [`for_file`] encoded with `view`, for the file at `owner`; this PC's link cache learns where the files are.
pub fn file_bytes_with_view(project: &Project, view: Option<&filmcraft_project::ProjectView>, owner: &str) -> Vec<u8> {
    remember(project, owner);
    filmcraft_format::encode_with_view(&for_file(project, Some(owner)), view, false)
}

/// [`file_bytes_with_view`] without a view.
pub fn file_bytes(project: &Project, owner: &str) -> Vec<u8> {
    file_bytes_with_view(project, None, owner)
}

/// Auto-save and recovery-journal bytes: an Auto-Save copy (`journal` false) is stored relative to its own
/// folder `dir`; the recovery journal (app data, never travels) keeps the paths as they are.
pub fn autosave_bytes(project: &Project, dir: &Path, journal: bool) -> Vec<u8> {
    if journal {
        return filmcraft_format::encode(project, false);
    }
    filmcraft_format::encode(&for_file(project, Some(&text(&dir.join("auto-save")))), false)
}

/// Export presets as a preset file stores them: a watermark (Image Overlay) by its file name.
pub fn presets_for_file(presets: &[filmcraft_export::ExportPreset]) -> Vec<filmcraft_export::ExportPreset> {
    let mut out = presets.to_vec();
    for p in &mut out {
        let o = &mut p.settings.effects.image_overlay;
        if !o.path.is_empty() {
            o.path = leaf(&o.path);
        }
    }
    out
}

/// An imported preset's watermark: a stored file name is looked for beside the preset file `file`; an old
/// absolute path stays as it was (a local file is used as before).
pub fn preset_from_file(preset: &mut filmcraft_export::ExportPreset, file: &str) {
    let o = &mut preset.settings.effects.image_overlay;
    let path = Path::new(&o.path);
    if o.path.is_empty() || path.is_absolute() || path.has_root() || has_drive(&o.path) {
        return;
    }
    if let Some(dir) = absolute_of(file).parent() {
        o.path = text(&dir.join(leaf(&o.path)));
    }
}

/// What an open found out about the project's files.
#[derive(Debug, Default)]
pub struct Opened {
    /// Media files found neither beside the project nor in the link cache: (item, stored name).
    pub missing: Vec<(ItemId, String)>,
    /// Files found through this PC's link cache: followed as the user's own choice.
    pub allow: Vec<String>,
    /// Name-only files beside the project whose fingerprint differs from the clip's: kept missing.
    pub refuse: Vec<String>,
}

impl Opened {
    /// The `missingFiles` of an open's reply.
    pub fn json(&self) -> Value {
        Value::Array(self.missing.iter().map(|(item, stored)| json!({"item": item.0, "stored": stored})).collect())
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::{Services, Session};
    use filmcraft_project::MediaIdentity;
    use std::cell::Cell;
    use std::collections::HashSet;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    static CACHE_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);
    /// One reader or writer of a cache file at a time in this process (a read during another thread's
    /// write could see no file and lose its entries).
    static CACHE_LOCK: Mutex<()> = Mutex::new(());
    static AGENT_PROCESS: AtomicBool = AtomicBool::new(false);
    static REFUSED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    thread_local! {
        static AGENT_HERE: Cell<bool> = const { Cell::new(false) };
    }

    /// Set by the command line for its agent channel (MCP): the whole process.
    pub fn set_agent_process(on: bool) {
        AGENT_PROCESS.store(on, Ordering::SeqCst);
    }

    /// Whether this process is an agent channel (MCP): it never reads or writes the link cache.
    pub fn agent_process() -> bool {
        AGENT_PROCESS.load(Ordering::SeqCst)
    }

    /// Whether the command running on this thread came from an agent channel (MCP, the app's control channel).
    pub fn agent_channel() -> bool {
        agent_process() || AGENT_HERE.with(Cell::get)
    }

    /// Runs `f` as an agent's request on this thread (the app's control channel): an open it makes asks
    /// nobody and teaches the link cache nothing.
    pub fn as_agent<T>(f: impl FnOnce() -> T) -> T {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                AGENT_HERE.with(|a| a.set(self.0));
            }
        }
        let _restore = Restore(AGENT_HERE.with(|a| a.replace(true)));
        f()
    }

    /// Where this PC's link cache lives: Freehold Film's app-data folder (tests point it elsewhere with
    /// [`set_link_cache_file`]).
    pub fn link_cache_file() -> Option<PathBuf> {
        if let Some(p) = CACHE_FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
            return Some(p);
        }
        if cfg!(test) {
            return None;
        }
        let base = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
        } else {
            std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        }?;
        Some(base.join("Freehold Film").join("data").join("link-cache.json"))
    }

    /// Points the link cache at `file` (`None`: back to the app-data folder). For tests.
    pub fn set_link_cache_file(file: Option<PathBuf>) {
        *CACHE_FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = file;
    }

    /// The link cache that serves the document at `document`: the file a test pointed it at; for a
    /// document in the temp folder, a cache of this process's own in the temp folder (so the test suites'
    /// throwaway projects behave as on the author's PC without ever reaching the person's app-data
    /// cache); otherwise [`link_cache_file`].
    fn cache_file_for(document: &str) -> Option<PathBuf> {
        if let Some(p) = CACHE_FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
            return Some(p);
        }
        let temp = std::env::temp_dir();
        let real = std::fs::canonicalize(&temp).unwrap_or_else(|_| temp.clone());
        let doc = absolute_of(document);
        let in_temp = doc.starts_with(&temp) || doc.starts_with(&real) || std::fs::canonicalize(&doc).is_ok_and(|d| d.starts_with(&real));
        if in_temp {
            return Some(temp.join(format!("freehold-film-link-cache-{}.json", std::process::id())));
        }
        link_cache_file()
    }

    fn cache_key(document: &str, stored: &str) -> String {
        format!("{}|{stored}", text(&absolute_of(document)))
    }

    fn read_cache(file: &Path) -> serde_json::Map<String, Value> {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }

    /// Writes `cache`, leaving out the entries of Auto-Save copies that are gone (each copy has its own
    /// entries, and old copies are rotated away).
    fn write_cache(file: &Path, mut cache: serde_json::Map<String, Value>) {
        cache.retain(|key, _| {
            let document = Path::new(key.rsplit_once('|').map_or(key.as_str(), |(d, _)| d));
            let auto_save = document.parent().and_then(Path::file_name).is_some_and(|n| n == filmcraft_format::autosave::AUTO_SAVE_DIR);
            !auto_save || document.is_file()
        });
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&Value::Object(cache)) {
            let _ = filmcraft_format::atomic_write(file, &bytes);
        }
    }

    /// The absolute path this PC last found `stored` at, for the document at `document`.
    pub fn cached(document: &str, stored: &str) -> Option<String> {
        let file = cache_file_for(document)?;
        let _one = CACHE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        read_cache(&file).get(&cache_key(document, stored)).and_then(Value::as_str).map(str::to_string)
    }

    /// Absolute paths in `project` that a file at `owner` stores by name only, with their stored names, and
    /// the folder settings it leaves out.
    fn entries(project: &Project, owner: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for m in project.items.values().filter_map(|i| i.as_media()) {
            for r in [Some(&m.media), m.proxy.as_ref()].into_iter().flatten() {
                if let MediaRef::File { path } = r
                    && Path::new(path).is_absolute()
                    && Path::new(path).is_file()
                {
                    let name = stored(Some(owner), path);
                    if !name.contains('/') {
                        out.push((name, path.clone()));
                    }
                }
            }
        }
        let mut p = project.clone();
        for (slot, dir) in folder_slots(&mut p) {
            if let Some(d) = dir.as_deref()
                && Path::new(d).is_absolute()
                && stored_folder(Some(owner), Some(d)).is_none()
            {
                out.push((slot.to_string(), d.to_string()));
            }
        }
        out
    }

    fn put(owner: &str, new: Vec<(String, String)>) {
        let Some(file) = cache_file_for(owner) else { return };
        let _one = CACHE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut cache = read_cache(&file);
        let mut changed = false;
        for (name, path) in new {
            let key = cache_key(owner, &name);
            if cache.get(&key).and_then(Value::as_str) != Some(path.as_str()) {
                cache.insert(key, Value::String(path));
                changed = true;
            }
        }
        if changed {
            write_cache(&file, cache);
        }
    }

    /// Remembers, on this PC only, where the files of `project` saved at `owner` are. Not for agents.
    pub fn remember(project: &Project, owner: &str) {
        if agent_channel() || owner.is_empty() {
            return;
        }
        let new = entries(project, owner);
        if !new.is_empty() {
            put(owner, new);
        }
    }

    /// Remembers one file the person linked (Link Media) for the project at `owner`. Not for agents.
    pub fn remember_path(owner: &str, path: &str) {
        if agent_channel() || owner.is_empty() || !Path::new(path).is_absolute() {
            return;
        }
        let name = stored(Some(owner), path);
        if !name.contains('/') {
            put(owner, vec![(name, path.to_string())]);
        }
    }

    /// A local absolute path: on Windows a drive path, never a network (`\\host\share`) or device path, so an
    /// old project can't make this PC contact another computer on open.
    pub fn local_absolute(path: &Path) -> bool {
        if !path.is_absolute() {
            return false;
        }
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    enum Found {
        /// Leave the path as it is (generated media, a URL, an old local absolute path that is there).
        Keep,
        At(String),
        Cached(String),
        Missing(String),
        Different(String),
    }

    fn find(raw: &str, document: &Path, identity: Option<MediaIdentity>, use_cache: bool, services: &dyn Services) -> (Found, String) {
        if raw.is_empty() || (raw.contains("://") && !is_file_url(raw)) {
            return (Found::Keep, String::new());
        }
        let local = if is_file_url(raw) { craft_docpath::resolve(raw, None).ok().map(|p| text(&p)) } else { Some(raw.to_string()) };
        if let Some(abs) = local.as_deref().map(Path::new)
            && (abs.is_absolute() || abs.has_root())
            && filmcraft_project::freehold::reads_old("media-path:absolute")
            && local_absolute(abs)
            && abs.is_file()
        {
            return (Found::Keep, String::new());
        }
        let doc = text(document);
        let name = stored(Some(&doc), local.as_deref().unwrap_or(raw));
        let mut beside = document.parent().map(Path::to_path_buf).unwrap_or_default();
        beside.extend(name.split('/'));
        let beside_text = text(&beside);
        let mut different = false;
        if beside.is_file() {
            // a name-only path: the file beside the project must be the clip's own (size + fingerprint)
            let same = name.contains('/') || identity.is_none_or(|want| crate::relink::identity_of(services, &beside_text).is_ok_and(|have| have == want));
            if same {
                return (Found::At(beside_text), name);
            }
            different = true;
        }
        let last = if use_cache { cached(&doc, &name) } else { None };
        if let Some(found) = &last
            && Path::new(found).is_file()
        {
            return (Found::Cached(found.clone()), name);
        }
        if different {
            return (Found::Different(beside_text), name);
        }
        // Not found. Held in memory (Link Media shows it, a folder remap starts from it, Save stores the
        // name): the last place this PC knew; else an old file's own absolute path (a network path stays
        // as it is and is never followed: the media pool refuses it); else the place beside the project.
        let old = local.filter(|l| (Path::new(l).is_absolute() || Path::new(l).has_root() || has_drive(l)) && filmcraft_project::freehold::reads_old("media-path:absolute"));
        (Found::Missing(last.or(old).unwrap_or(beside_text)), name)
    }

    /// On open: finds every media and proxy file the project at `document` names, silently, and sets the
    /// in-memory paths absolute. An old absolute path is followed when it is a local file; a stored name is
    /// looked for beside the project (a name-only one must match the clip's fingerprint), then in this PC's
    /// link cache (never for an agent process). Not found, it is held at the last place this PC knew, the
    /// old file's own path, or the place beside the project, so Save stores the same name and Link Media
    /// lists the file missing. Folder settings left out of the file come back from the link cache; relative
    /// ones become absolute.
    pub fn open_document(project: &mut Project, document: &str, services: &dyn Services) -> Opened {
        let mut out = Opened::default();
        let document = absolute_of(document);
        let use_cache = !agent_process();
        for item in project.items.values_mut() {
            let id = item.id;
            let Some(m) = item.as_media_mut() else { continue };
            let identity = m.identity;
            let refs = [(&mut m.media, identity, true)].into_iter().chain(m.proxy.as_mut().map(|p| (p, None, false)));
            for (r, identity, is_media) in refs {
                let MediaRef::File { path } = r else { continue };
                match find(path, &document, identity, use_cache, services) {
                    (Found::Keep, _) => {}
                    (Found::At(p), _) => *path = p,
                    (Found::Cached(p), _) => {
                        out.allow.push(p.clone());
                        *path = p;
                    }
                    (Found::Missing(p), name) => {
                        if is_media {
                            out.missing.push((id, name));
                        }
                        *path = p;
                    }
                    (Found::Different(p), name) => {
                        if is_media {
                            out.missing.push((id, name));
                        }
                        out.refuse.push(p.clone());
                        *path = p;
                    }
                }
            }
        }
        let doc = text(&document);
        let folder = document.parent().map(Path::to_path_buf).unwrap_or_default();
        for (slot, dir) in folder_slots(project) {
            match dir.as_deref() {
                Some(d) if !d.trim().is_empty() && !(Path::new(d).is_absolute() || Path::new(d).has_root() || has_drive(d)) => {
                    let mut abs = folder.clone();
                    abs.extend(slashes(Path::new(d)).split('/'));
                    *dir = Some(text(&abs));
                }
                None if use_cache => {
                    if let Some(found) = cached(&doc, slot) {
                        *dir = Some(found);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// After [`open_document`] and the media pool has the project: files found through the link cache are
    /// followed as the person's own (they may be on a share the project isn't on), and files beside the
    /// project that aren't the clip's stay missing.
    pub fn after_install(s: &mut Session, opened: &Opened) {
        for p in &opened.allow {
            s.media.allow(p);
        }
        if opened.refuse.is_empty() {
            return;
        }
        {
            let mut r = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            r.get_or_insert_with(HashSet::new).extend(opened.refuse.iter().cloned());
        }
        log::warn!("media beside the project with the right name but not the clip's content: {}", opened.refuse.join(", "));
        s.toast(format!(
            "{} file(s) beside the project have a clip's name but not its content, so they aren't used; File > Link Media… reconnects the clips",
            opened.refuse.len()
        ));
    }

    /// Whether `path` is a file beside a project that isn't its clip's ([`after_install`]).
    pub fn is_refused(path: &str) -> bool {
        REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().is_some_and(|r| r.contains(path))
    }

    /// The person chose `path` (Link Media, import): it is used from now on.
    pub fn clear_refused(path: &str) {
        if let Some(r) = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
            r.remove(path);
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    pub fn set_agent_process(_: bool) {}
    pub fn agent_process() -> bool {
        false
    }
    pub fn agent_channel() -> bool {
        false
    }
    pub fn as_agent<T>(f: impl FnOnce() -> T) -> T {
        f()
    }
    pub fn remember(_: &Project, _: &str) {}
    pub fn remember_path(_: &str, _: &str) {}
    pub fn is_refused(_: &str) -> bool {
        false
    }
    pub fn clear_refused(_: &str) {}
    /// The web build's media paths are the host's virtual names: nothing to find.
    pub fn open_document(_: &mut Project, _: &str, _: &dyn crate::Services) -> Opened {
        Opened::default()
    }
    pub fn after_install(_: &mut crate::Session, _: &Opened) {}
}

#[cfg(target_arch = "wasm32")]
pub use web::*;
