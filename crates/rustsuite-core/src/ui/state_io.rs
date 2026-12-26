//! Saving and opening the project file: a single-file store (`core::ProjectStore`) whose index and
//! snapshot records are JSON. The dialogs are the view's; the texts they show are here.

use crate::core::{Debug, InvalidClass, LogEntry, ProjectObjectFilter, ProjectOptions, ProjectStore, Scope, Settings, SuiteContext, ToolModule, WebSocketMessage, os};
use crate::intruder::{IntruderSettings, IntruderTool};
use crate::proxy::BrowserFlags;
use indexmap::IndexMap;
use parking_lot::{Mutex, ReentrantMutex, ReentrantMutexGuard};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

pub struct StateIO;

/// The history, the WebSocket frames and the latest snapshot.
type Records = (Vec<Arc<LogEntry>>, Vec<Arc<WebSocketMessage>>, Option<Vec<u8>>);

/// What a write keeps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveOptions {
    pub in_scope_only: bool,
    /// By tool tag; `None` keeps every tool.
    pub tools: Option<HashSet<String>>,
    /// 0 for no cap.
    pub body_cap_bytes: i32,
}

impl SaveOptions {
    pub fn from_settings(ctx: &SuiteContext) -> SaveOptions {
        SaveOptions { body_cap_bytes: ProjectOptions::body_cap_bytes(ctx.settings()), ..SaveOptions::default() }
    }
}

/// Called with the project file's size in bytes after an autosave wrote it.
pub type OnSaved = Box<dyn FnOnce(u64) + Send>;

// One writer at a time: the autosave timer, a restart and an explicit save can overlap.
// Re-entrant: a save that compacts the file binds it anew under the same lock.
static SAVE_LOCK: ReentrantMutex<()> = ReentrantMutex::new(());
static AUTOSAVING: AtomicBool = AtomicBool::new(false);
/// The session change stamp the file holds.
static SAVED_STAMP: AtomicI64 = AtomicI64::new(-1);
static TRUSTED_ONCE: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
static OPENING: Mutex<Option<PathBuf>> = Mutex::new(None);
/// A project file converted as it opened, and what to tell about it once it is open.
static CONVERTED: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

const MB: u64 = 1024 * 1024;

impl StateIO {
    pub const EXT: &'static str = ".rsuite";
    /// The extension project files had before the suite was renamed; they still open.
    pub const OLD_EXT: &'static str = ".otrap";

    /// Marks the installation that saved a project; it travels in the file with the other settings.
    pub const INSTALL_ID: &'static str = "suite.installId";
    pub const ALWAYS_TRUST: &'static str = "startup.trustProjects";

    pub const SAVE_TITLE: &'static str = "save state";
    pub const RESTORE_TITLE: &'static str = "restore state";
    pub const IMPORT_TITLE: &'static str = "import project file";
    pub const OVERWRITE_QUESTION: &'static str = "This file already exists. Overwrite it?";
    pub const CONFIRM_TITLE: &'static str = "confirm";
    pub const ERROR_TITLE: &'static str = "error";
    pub const OPENING_TITLE: &'static str = "Opening project";

    pub fn is_project_name(name: &str) -> bool {
        let n = name.to_lowercase();
        n.ends_with(Self::EXT) || n.ends_with(Self::OLD_EXT)
    }

    pub fn default_project_file_name() -> String {
        format!("project-{}{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), Self::EXT)
    }

    /// `f`, with the project extension added when its name has neither.
    pub fn with_extension(f: &Path) -> PathBuf {
        let name = file_name(f);
        if Self::is_project_name(&name) {
            return f.to_path_buf();
        }
        f.with_file_name(format!("{name}{}", Self::EXT))
    }

    /// The file the save chooser starts on: the session's own, otherwise a timestamped name.
    pub fn save_dialog_file(ctx: &SuiteContext) -> PathBuf {
        ctx.project_file().unwrap_or_else(|| PathBuf::from(Self::default_project_file_name()))
    }

    /// Write the project to `chosen` (its extension added) and bind the session to it. The view has
    /// asked [`OVERWRITE_QUESTION`](Self::OVERWRITE_QUESTION) first.
    pub fn save_chosen(ctx: &SuiteContext, chosen: &Path) -> Result<PathBuf, String> {
        let f = Self::with_extension(chosen);
        match Self::save_or_bind(ctx, &f, &SaveOptions::from_settings(ctx)) {
            Ok(()) => {
                ctx.alert("suite", &format!("state saved to {}", file_name(&f)));
                Ok(f)
            }
            Err(e) => Err(Self::error_text(&e)),
        }
    }

    pub fn restored(ctx: &SuiteContext, n: usize, file: &Path) -> String {
        ctx.alert("suite", &format!("restored {n} items from {}", file_name(file)));
        format!("Restore completed. {n} history items loaded.")
    }

    pub fn imported(ctx: &SuiteContext, (items, frames): (usize, usize), file: &Path) -> String {
        ctx.alert("suite", &format!("imported {items} items and {frames} WebSocket frames from {}", file_name(file)));
        format!(
            "{items} history items and {frames} WebSocket frames were added to this project.\n\n\
             The scope, settings, tool tabs, findings and AI Agent chats of the file were not taken over. To open it as it is, use RustSuite > Restore state."
        )
    }

    pub fn error_text(e: &io::Error) -> String {
        format!("An error occurred: {e}")
    }

    pub fn reading_text(file: &Path) -> String {
        let len = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        format!("Reading {} ({} MB)...", file_name(file), len / MB)
    }

    /// Save the session to its project file in the background, unless another autosave runs.
    /// `on_saved` is called on the saving thread, when something had changed since the last write.
    pub fn autosave(ctx: &Arc<SuiteContext>, on_saved: Option<OnSaved>) {
        if ctx.project_file().is_none() || AUTOSAVING.swap(true, Ordering::SeqCst) {
            return;
        }
        let ctx = Arc::clone(ctx);
        let spawned = std::thread::Builder::new().name("project-autosave".into()).spawn(move || {
            let stamp = ctx.change_stamp();
            let saved = Debug::catch(|| Self::save_project(&ctx));
            let f = ctx.project_file().unwrap_or_default();
            match saved {
                Ok(Ok(wrote)) => {
                    let recorded = SAVED_STAMP.swap(stamp, Ordering::SeqCst) != stamp;
                    if (wrote || recorded)
                        && let Some(done) = on_saved
                    {
                        done(std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0));
                    }
                }
                Ok(Err(e)) => {
                    ctx.alert("suite", &format!("Could not save the project to {}: {e}", file_name(&f)));
                }
                Err(p) => {
                    ctx.alert("suite", &format!("Could not save the project to {}: {}", file_name(&f), panic_text(&*p)));
                }
            }
            AUTOSAVING.store(false, Ordering::SeqCst);
        });
        if spawned.is_err() {
            AUTOSAVING.store(false, Ordering::SeqCst);
        }
    }

    /// No save, rename or opening of a project starts until the guard is dropped.
    pub(super) fn hold() -> ReentrantMutexGuard<'static, ()> {
        SAVE_LOCK.lock()
    }

    /// Save the session to its project file; a temporary session has none. Returns whether anything
    /// was written. The file is looked up once it is this save's turn: it may have been renamed, or
    /// another project opened, since the save was asked for.
    pub fn save_project(ctx: &SuiteContext) -> io::Result<bool> {
        let _turn = Self::hold();
        ctx.project_file().map_or(Ok(false), |f| Self::write(ctx, &f, &SaveOptions::from_settings(ctx)))
    }

    pub fn save(ctx: &SuiteContext, file: &Path) -> io::Result<()> {
        Self::save_with(ctx, file, &SaveOptions::from_settings(ctx))
    }

    /// When the session already records into `file`, only a state snapshot is appended and flushed.
    /// Otherwise the project is written beside its final name and moved into place, so a crash
    /// never leaves a truncated project behind.
    pub fn save_with(ctx: &SuiteContext, file: &Path, o: &SaveOptions) -> io::Result<()> {
        Self::write(ctx, file, o).map(drop)
    }

    /// [`save_with`](Self::save_with); returns whether anything was written.
    fn write(ctx: &SuiteContext, file: &Path, o: &SaveOptions) -> io::Result<bool> {
        let _turn = Self::hold();
        if let Some(live) = Self::live_on(ctx, file) {
            let wrote = live.append_snapshot(&Self::session_state_bytes(ctx)?)?;
            live.sync()?;
            // Every changed snapshot leaves the one before it as dead space. Once that is a good part of
            // the file, write the file out afresh.
            let dead = live.dead_snapshot_bytes();
            if dead > 8 * MB as i64
                && dead > live.size() / 4
                && live.skipped() == 0
                && let Err(e) = Self::bind_new(ctx, file, o)
            {
                Debug::error("could not compact the project file", Some(&e));
            }
            return Ok(wrote);
        }
        ProjectStore::check_free(file)?;
        let tmp = sibling(file, ".saving");
        // What a crash left there would become part of this one.
        let _ = os::remove_file(&tmp);
        let target = Arc::new(ProjectStore::new(&tmp, 32 * MB)?);
        let written = Self::write_all_to(ctx, &target, o).and_then(|unread| target.sync().map(|()| unread));
        let _ = target.close();
        let moved = written.and_then(|unread| {
            Self::told_unread(ctx, unread, file, file.exists())?;
            move_replacing(&tmp, file)
        });
        let _ = os::remove_file(&tmp);
        moved.map(|()| true)
    }

    /// The store the session records into, when that is open on `file`.
    fn live_on(ctx: &SuiteContext, file: &Path) -> Option<Arc<ProjectStore>> {
        ctx.store().disk_store().filter(|live| same_file(&live.path(), file))
    }

    /// `unread` messages are missing from a copy just written for `file`. It may stand as a new
    /// file, and the user is told; it may not take the place of one that perhaps still has them.
    fn told_unread(ctx: &SuiteContext, unread: usize, file: &Path, replaces: bool) -> io::Result<()> {
        if unread == 0 {
            return Ok(());
        }
        let name = file_name(file);
        let text = format!("The project file is damaged: the messages of {unread} {} could not be read back", if unread == 1 { "item" } else { "items" });
        if replaces {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{text}, so {name} was not replaced. Save under a new name to keep the rest.")));
        }
        ctx.alert("suite", &format!("{text} and are missing from {name}."));
        Ok(())
    }

    /// Save to `file`, and bind the session to it when it is another file than its own.
    pub fn save_or_bind(ctx: &SuiteContext, file: &Path, o: &SaveOptions) -> io::Result<()> {
        match Self::live_on(ctx, file) {
            Some(_) => Self::save_with(ctx, file, o),
            None => Self::bind_new(ctx, file, o),
        }
    }

    /// Create a project at `file`, move what is recorded into it and keep recording there. A file
    /// of that name, which may be the session's own being compacted, is replaced only once the new
    /// one is complete; on a failure it is back in its place.
    pub fn bind_new(ctx: &SuiteContext, file: &Path, o: &SaveOptions) -> io::Result<()> {
        let _turn = Self::hold();
        let compacting = Self::live_on(ctx, file);
        if compacting.is_none() {
            ProjectStore::check_free(file)?;
        }
        let replaced = Replaced::set_aside(file)?;
        let store = Arc::new(ProjectStore::new(file, 32 * MB)?);
        let unread = Cell::new(0);
        let entries = copy_all(
            || ctx.store().all(),
            |e| {
                let (copy, whole) = e.written_to(&store, o.body_cap_bytes)?;
                unread.update(|n| n + usize::from(!whole));
                store.append(ProjectStore::ENTRY, &copy.index_bytes()?)?;
                Ok(copy)
            },
        )?;
        let frames = copy_all(
            || ctx.ws_store().all(),
            |m| {
                let (copy, whole) = m.written_to(&store)?;
                unread.update(|n| n + usize::from(!whole));
                store.append(ProjectStore::WS, &copy.index_bytes()?)?;
                Ok(copy)
            },
        )?;
        if let Some(live) = compacting {
            live.skip(unread.get()); // not tried again
        }
        Self::told_unread(ctx, unread.get(), file, replaced.aside.is_some())?;
        // Last: a file with a snapshot is a complete one (see `undo_cut_short`).
        store.append(ProjectStore::SNAPSHOT, &Self::session_state_bytes(ctx)?)?;
        store.sync()?;
        // The history and the frames may share the old store, so both leave it before it closes.
        let close_frames = ctx.ws_store().move_to(Arc::clone(&store), frames);
        let close_traffic = ctx.store().move_to(store, entries);
        close_frames();
        close_traffic();
        replaced.discard();
        ctx.set_project_file(Some(file.to_path_buf()));
        Ok(())
    }

    /// What a snapshot record holds: seven JSON values one after another, the scope, the settings,
    /// three nulls, the tools' states by name and a last null. The nulls stand where older files
    /// hold the state of tools this build does not have, so those files still open.
    pub fn session_state_bytes(ctx: &SuiteContext) -> io::Result<Vec<u8>> {
        Self::state_bytes(ctx, None)
    }

    /// `tools` are those a copy of the project is to keep the work of, when not of all.
    fn state_bytes(ctx: &SuiteContext, tools: Option<&HashSet<String>>) -> io::Result<Vec<u8>> {
        Self::install_id(ctx.settings()); // only a setting that has been read is in the snapshot
        let mut out = Vec::new();
        let mut tool_states = IndexMap::new();
        for t in ctx.tools().iter() {
            if tools.is_some_and(|kept| t.has_contents() && !kept.contains(&t.name())) {
                continue;
            }
            if let Some(s) = t.save_state() {
                tool_states.insert(t.name(), s);
            }
        }
        write_value(&mut out, ctx.scope().as_ref())?;
        write_value(&mut out, &Self::project_settings(&ctx.settings().snapshot()).into_iter().collect::<IndexMap<_, _>>())?;
        write_value(&mut out, &Value::Null)?;
        write_value(&mut out, &Value::Null)?;
        write_value(&mut out, &Value::Null)?;
        write_value(&mut out, &tool_states)?;
        write_value(&mut out, &Value::Null)?;
        Ok(out)
    }

    /// Copy every live entry the options keep, and a state snapshot, into `target`; the running
    /// session is not disturbed. Returns how many items have a message that could not be read back.
    pub fn write_all_to(ctx: &SuiteContext, target: &Arc<ProjectStore>, o: &SaveOptions) -> io::Result<usize> {
        let mut unread = 0;
        for e in ctx.store().all() {
            if o.tools.as_ref().is_some_and(|t| !t.contains(e.tool())) {
                continue;
            }
            if o.in_scope_only && !ctx.scope().is_entry_in_scope(&e) {
                continue;
            }
            let (rec, whole) = e.written_to(target, o.body_cap_bytes)?;
            unread += usize::from(!whole);
            target.append(ProjectStore::ENTRY, &rec.index_bytes()?)?;
        }
        for m in ctx.ws_store().all() {
            let (rec, whole) = m.written_to(target)?;
            unread += usize::from(!whole);
            target.append(ProjectStore::WS, &rec.index_bytes()?)?;
        }
        target.append(ProjectStore::SNAPSHOT, &Self::state_bytes(ctx, o.tools.as_ref())?)?;
        Ok(unread)
    }

    /// Whether renaming `from` to `to` would replace another file. Where case does not count, `to`
    /// can be `from` itself in other letters.
    pub fn name_taken(from: &Path, to: &Path) -> bool {
        to.exists() && (from.is_symlink() || !same_file(from, to))
    }

    /// Rename the project file the session is bound to. A store open on it follows, so the
    /// session keeps recording into it and its saves stay cheap.
    pub fn rename(ctx: &SuiteContext, from: &Path, to: &Path) -> io::Result<()> {
        let _turn = Self::hold();
        if Self::name_taken(from, to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let live = Self::live_on(ctx, from);
        if from.exists() {
            os::rename(from, to)?;
        }
        if let Some(live) = live {
            live.set_path(to);
        }
        ctx.set_project_file(Some(to.to_path_buf()));
        Ok(())
    }

    /// Open a project file in place of this session, which is saved to its own file first, and keep
    /// recording into it. Returns the number of history items.
    pub fn restore(ctx: &SuiteContext, file: &Path) -> io::Result<usize> {
        let _turn = Self::hold();
        Self::save_project(ctx).map_err(|e| io::Error::new(e.kind(), format!("The open project could not be saved first: {e}")))?;
        if Self::live_on(ctx, file).is_some() {
            return Ok(ctx.store().size()); // the file holds just this
        }
        // After a restart, the instance that started this one may still be closing the project.
        let patience = Instant::now() + Duration::from_secs(5);
        while let Err(e) = ProjectStore::check_free(file) {
            if Instant::now() > patience {
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        *OPENING.lock() = Some(file.to_path_buf());
        Self::install_id(ctx.settings());
        Replaced::undo_cut_short(file)?;
        if ProjectStore::looks_like_store(file) {
            return Self::open_v7(ctx, file);
        }
        Self::restore_v6(file)
    }

    /// Add the history and the WebSocket frames of another project file to this session. The file is
    /// only read, and the session stays with its own. Returns how many of each were added.
    pub fn import(ctx: &SuiteContext, file: &Path) -> io::Result<(usize, usize)> {
        let _turn = Self::hold();
        if Self::live_on(ctx, file).is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "This is the project that is open"));
        }
        // Another instance that has it open may be in the middle of rewriting it.
        if ProjectStore::check_free(file).is_ok() {
            Replaced::undo_cut_short(file)?;
        }
        if !ProjectStore::looks_like_store(file) {
            return Self::restore_v6(file).map(|n| (n, 0));
        }
        let store = Arc::new(ProjectStore::open_to_read(file, 32 * MB)?);
        let (entries, frames, _) = Self::read_records(ctx, &store)?;
        let mut unread = ctx.store().add_all(&entries);
        for m in &frames {
            unread += usize::from(!m.recall());
            ctx.ws_store().add(m);
        }
        store.close()?;
        Self::told_unread(ctx, unread, file, false)?;
        ctx.touch();
        ctx.site_map_reloaded(&ctx.store().all());
        Ok((entries.len(), frames.len()))
    }

    /// What a project file holds: the history rebuilt from the index records, seeking over the
    /// bodies, the frames, and the latest snapshot. The user is told what had to be left out.
    fn read_records(ctx: &SuiteContext, store: &Arc<ProjectStore>) -> io::Result<Records> {
        let mut by_number = ByNumber::default();
        let mut frames = Vec::new();
        let mut snapshot: Option<Vec<u8>> = None;
        let mut refused = 0usize;
        let mut unreadable = 0;
        store.scan(Some(&mut |kind, offset, data: Option<Vec<u8>>| {
            let bytes = data.as_deref().unwrap_or_default();
            let read = match kind {
                ProjectStore::ENTRY => LogEntry::from_index(bytes, store).map(|e| by_number.put(Arc::new(e))),
                ProjectStore::TOMBSTONE => tombstone(data.as_deref()).map(|n| by_number.remove(n)),
                ProjectStore::WS => WebSocketMessage::from_index(bytes, store).map(|m| frames.push(Arc::new(m))),
                ProjectStore::SNAPSHOT => {
                    snapshot = data;
                    Ok(())
                }
                _ => Ok(()),
            };
            match read {
                Ok(()) => {}
                // One record holding something a project file has no business holding: nothing of it was
                // created, so it is left out and the rest still opens.
                Err(e) if InvalidClass::of(&e).is_some() => {
                    refused += 1;
                    Debug::error(&format!("skipped a project record at {offset} that contains a class not allowed in project files"), Some(&e));
                }
                Err(e) => {
                    unreadable += 1;
                    Debug::error(&format!("skipping a corrupt project record at {offset}"), Some(&e));
                }
            }
        }))?;
        store.skip(unreadable);
        if refused > 0 {
            let (records, was) = if refused == 1 { (" record", "was") } else { (" records", "were") };
            ctx.alert("suite", &format!("{refused}{records} in this project file contained data that is not allowed in project files and {was} excluded."));
        }
        if let Some(text) = Self::damage(store) {
            ctx.alert("suite", &text);
        }
        Ok((by_number.values(), frames, snapshot))
    }

    /// What to tell about a project file just opened: its damaged records, or the copy kept of it in
    /// the older format; `None` when there is nothing to tell.
    pub fn damage(store: &ProjectStore) -> Option<String> {
        let (n, name) = (store.skipped(), file_name(&store.path()));
        if let Some((_, text)) = CONVERTED.lock().take_if(|(f, _)| same_file(f, &store.path())) {
            return Some(text);
        }
        match store.stopped() {
            Some(Some(aside)) => {
                Some(format!("{name} is damaged and could not be read past the damage, so it was cut off there. The whole file was kept as {}.", file_name(&aside)))
            }
            Some(None) => {
                let records = if n == 1 { "1 record from there on was" } else { &format!("{n} records from there on were") };
                Some(format!("{name} is damaged and could not be read past the damage: {records} left out. The file was left as it is."))
            }
            None => {
                let records = if n == 1 { "1 damaged record was" } else { &format!("{n} damaged records were") };
                (n > 0).then(|| format!("{records} skipped in {name}; the rest of it was read. The file was left as it is."))
            }
        }
    }

    /// Take the place of this session with the project in `file`, and keep recording into it.
    pub fn open_v7(ctx: &SuiteContext, file: &Path) -> io::Result<usize> {
        let _turn = Self::hold();
        let store = Arc::new(ProjectStore::new(file, 32 * MB)?);
        let (entries, frames, snapshot) = Self::read_records(ctx, &store)?;
        // The settings block is all or nothing: if any of it is refused the file is not opened at all.
        if let Some(block) = &snapshot
            && let Err(e) = ProjectObjectFilter::check_snapshot(block, 7)
            && InvalidClass::of(&e).is_some()
        {
            let _ = store.close();
            return Err(e);
            // Anything else is dealt with where the block is applied.
        }
        // From here on the session is this project's, whatever of its state can be read.
        ctx.set_restoring(true);
        let restoring = Restoring(ctx);
        // What a tool still sends, as a crawl does, is not for the project that is opened.
        ctx.each_tool("clear its state", |t| t.clear_state());
        // The history and the frames may share the old store, so both leave it before it closes.
        let close_traffic = ctx.store().open(Arc::clone(&store), &entries);
        let close_frames = ctx.ws_store().open(Arc::clone(&store), &frames);
        close_traffic();
        close_frames();
        ctx.set_project_file(Some(file.to_path_buf()));
        ctx.settings().restore(&[]); // what only the project before this one set
        // Again: until the switch, what had come in was still scanned and may have raised issues.
        ctx.each_tool("clear its state", |t| t.clear_state());
        if let Some(block) = &snapshot
            && let Err(e) = Self::apply_session_state(ctx, block)
        {
            ctx.alert("suite", &format!("The scope, settings, tool tabs, findings and AI Agent chats saved in {} could not be read: {e}", file_name(file)));
        }
        ctx.scope_changed();
        ctx.site_map_reloaded(&entries);
        drop(restoring);
        // Superseded records, tombstoned bodies and old snapshots are dead space: rewrite the file
        // when it has grown well past the live data, or into the format with a key.
        if store.skipped() == 0 && store.first_format() {
            if let Err(e) = Self::convert(ctx, file) {
                Debug::error("could not convert the project file", Some(&e));
            }
        } else if store.skipped() == 0
            && should_compact(file, &entries, snapshot.as_ref().map_or(0, Vec::len))
            && let Err(e) = Self::bind_new(ctx, file, &SaveOptions::from_settings(ctx))
        {
            Debug::error("compaction on open failed", Some(&e));
        }
        Ok(entries.len())
    }

    /// Rewrite the open project, a file of the first format, in the format with a key. The file as it
    /// was is kept beside it, for the builds that cannot open the new one, and the user is told.
    fn convert(ctx: &SuiteContext, file: &Path) -> io::Result<()> {
        let mut kept = sibling(file, ".otr1");
        for n in 2.. {
            if !kept.exists() {
                break;
            }
            kept = sibling(file, &format!(".otr1-{n}"));
        }
        // A second name, so the rewrite still sets the file aside, where an open after a crash finds it.
        let linked = std::fs::hard_link(file, &kept).or_else(|_| std::fs::copy(file, &kept).map(drop));
        if let Err(e) = linked.and_then(|()| Self::bind_new(ctx, file, &SaveOptions::from_settings(ctx))) {
            let _ = os::remove_file(&kept);
            return Err(e);
        }
        let text = format!(
            "{} was converted to the new project file format, which earlier versions of RustSuite cannot open. The file as it was is kept as {}.",
            file_name(file),
            file_name(&kept)
        );
        ctx.alert("suite", &text);
        *CONVERTED.lock() = Some((file.to_path_buf(), text));
        Ok(())
    }

    /// Made the first time it is asked for.
    pub fn install_id(s: &Settings) -> String {
        let id = s.get(Self::INSTALL_ID, "");
        if !id.is_empty() {
            return id;
        }
        let id = random_uuid();
        s.set(Self::INSTALL_ID, &id);
        id
    }

    /// The owner chose to trust this file for the open that follows.
    pub fn trust_once(f: Option<&Path>) {
        if let Some(f) = f {
            TRUSTED_ONCE.lock().insert(absolute(f));
        }
    }

    /// Whether the settings a file brings are taken as they are: it was saved here, or the owner trusts it.
    pub fn trusted(ctx: &SuiteContext, saved: Option<&[(String, String)]>) -> bool {
        let opening = OPENING.lock().clone();
        let once = opening.is_some_and(|f| TRUSTED_ONCE.lock().remove(&absolute(&f)));
        if once || ctx.settings().get_bool(Self::ALWAYS_TRUST, true) {
            return true;
        }
        let theirs = saved.unwrap_or_default().iter().find(|(k, _)| k == Self::INSTALL_ID);
        theirs.is_some_and(|(_, id)| *id == Self::install_id(ctx.settings()))
    }

    /// What an untrusted file may still set: only what describes the project itself. Everything that
    /// could make this machine do something (services, paths, the browser, upstream proxies,
    /// hotkeys) stays as it is here.
    pub fn harmless(saved: Option<&[(String, String)]>) -> Vec<(String, String)> {
        let kept = |k: &str| k.starts_with("project.") || [ProjectOptions::LOG_OUT_OF_SCOPE, ProjectOptions::OUT_OF_SCOPE_CHOICE, ProjectOptions::SCOPE_ADVANCED].contains(&k);
        saved.unwrap_or_default().iter().filter(|(k, _)| kept(k)).cloned().collect()
    }

    /// Whether a setting is the agent's or its MCP server's. No file brings those or carries them away:
    /// opening one must not start a server or loosen a permission.
    pub fn stays_here(key: &str) -> bool {
        key.starts_with("agent.") || key.starts_with("mcp.")
    }

    /// Everything, less the overridable blocks whose switch is off, the folders of this machine and
    /// what [stays here](Self::stays_here).
    pub fn project_settings(all: &[(String, String)]) -> Vec<(String, String)> {
        let on = |block: &str| all.iter().any(|(k, v)| k.strip_prefix(block) == Some("overrideProject") && v == "true");
        let machine = |k: &str| k.starts_with("temp.") || [BrowserFlags::DATA_FOLDER, BrowserFlags::LOG_FOLDER, IntruderSettings::LISTS_DIR].contains(&k);
        let dropped = |k: &str| machine(k) || Self::stays_here(k) || Settings::OVERRIDABLE.iter().any(|block| k.starts_with(block) && !on(block));
        all.iter().filter(|(k, _)| !dropped(k)).cloned().collect()
    }

    /// Whether the file they came from is trusted.
    fn apply_settings(ctx: &SuiteContext, settings: Option<Vec<(String, String)>>) -> bool {
        let trusted = Self::trusted(ctx, settings.as_deref());
        ctx.set_project_trusted(trusted);
        if trusted {
            // The mark of the installation that saved it is theirs, not ours. A block the file does not
            // override is left out, so this user's own values for it stand.
            if let Some(s) = &settings {
                let mut all = Self::project_settings(s);
                all.retain(|(k, _)| k != Self::INSTALL_ID);
                ctx.settings().restore(&all);
            }
        } else {
            ctx.settings().restore(&Self::harmless(settings.as_deref()));
            ctx.alert(
                "suite",
                "This project file was saved by another installation and is not trusted: its history and scope were \
                 loaded; its settings were not applied (Settings > Suite > Startup behavior).",
            );
        }
        Self::install_id(ctx.settings());
        trusted
    }

    /// Apply a state snapshot. One holding what a project file may not is refused
    /// ([`InvalidClass`]) and nothing is applied.
    pub fn apply_session_state(ctx: &SuiteContext, block: &[u8]) -> io::Result<()> {
        ProjectObjectFilter::check_snapshot(block, 7)?;
        let mut de = serde_json::Deserializer::from_slice(block);
        let scope: Option<Scope> = read_value(&mut de)?;
        let settings: Option<IndexMap<String, String>> = read_value(&mut de)?;
        for _ in 0..3 {
            read_value::<IgnoredAny>(&mut de)?;
        }
        let mut tool_states: Option<IndexMap<String, Value>> = read_value(&mut de)?;
        read_value::<IgnoredAny>(&mut de)?;
        if let Some(scope) = scope {
            *ctx.scope().include_mut() = scope.include();
            *ctx.scope().exclude_mut() = scope.exclude();
        }
        let trusted = Self::apply_settings(ctx, settings.map(|s| s.into_iter().collect()));
        if !trusted && let Some(intruder) = tool_states.as_mut().and_then(|t| t.get_mut(IntruderTool::NAME)) {
            *intruder = IntruderTool::without_files(intruder.take());
        }
        Self::restore_tool_states(ctx, tool_states);
        Ok(())
    }

    /// The state of a tool that is not registered is dropped.
    fn restore_tool_states(ctx: &SuiteContext, tool_states: Option<IndexMap<String, Value>>) {
        let Some(states) = tool_states else { return };
        let mut by_name: HashMap<String, Arc<dyn ToolModule>> = HashMap::new();
        for t in ctx.tools().iter() {
            by_name.entry(t.name()).or_insert_with(|| Arc::clone(t));
        }
        for (name, state) in states {
            let Some(t) = by_name.get(&name) else { continue };
            if let Err(p) = Debug::catch(|| t.restore_state(state)) {
                // Name the tool: a panel that comes up empty after a project opens is otherwise mystifying.
                Debug::error(&format!("tool '{}' failed to restore its saved state", t.name()), Some(anyhow::anyhow!(panic_text(&*p)).as_ref()));
            }
        }
    }

    /// The error for a file that is not a single-file project: the older zip format is named.
    pub fn restore_v6(file: &Path) -> io::Result<usize> {
        let mut head = Vec::new();
        std::fs::File::open(file)?.take(4).read_to_end(&mut head)?;
        if head != b"PK\x03\x04" {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Input file is not in correct format"));
        }
        Err(io::Error::new(io::ErrorKind::InvalidData, InvalidClass { reason: ProjectObjectFilter::JAVA_RECORD.to_string() }))
    }

    /// Open `file` on a thread of its own and hand `done`, on that thread, the number of history
    /// items or the failure.
    pub fn restore_async(ctx: &Arc<SuiteContext>, file: &Path, done: impl FnOnce(io::Result<usize>) + Send + 'static) -> io::Result<std::thread::JoinHandle<()>> {
        Self::read_async(ctx, file, Self::restore, done)
    }

    /// [`import`](Self::import), as [`restore_async`](Self::restore_async) does it.
    pub fn import_async(ctx: &Arc<SuiteContext>, file: &Path, done: impl FnOnce(io::Result<(usize, usize)>) + Send + 'static) -> io::Result<std::thread::JoinHandle<()>> {
        Self::read_async(ctx, file, Self::import, done)
    }

    fn read_async<T: 'static>(
        ctx: &Arc<SuiteContext>,
        file: &Path,
        read: fn(&SuiteContext, &Path) -> io::Result<T>,
        done: impl FnOnce(io::Result<T>) + Send + 'static,
    ) -> io::Result<std::thread::JoinHandle<()>> {
        let ctx = Arc::clone(ctx);
        let file = file.to_path_buf();
        std::thread::Builder::new().name("project-restore".into()).spawn(move || {
            let r = match Debug::catch(|| read(&ctx, &file)) {
                Ok(r) => r,
                Err(p) => Err(io::Error::other(panic_text(&*p))),
            };
            done(r);
        })
    }
}

/// The file a rewrite replaces, set aside beside it until the new one is complete. Dropped
/// before [`discard`](Self::discard), it takes the place of the unfinished file again.
struct Replaced<'a> {
    file: &'a Path,
    /// `None` when there was no file to replace.
    aside: Option<PathBuf>,
    done: bool,
}

impl<'a> Replaced<'a> {
    const SUFFIX: &'static str = ".replaced";

    fn set_aside(file: &'a Path) -> io::Result<Self> {
        if file.is_dir() {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        let aside = sibling(file, Self::SUFFIX);
        let aside = match os::rename(file, &aside) {
            Ok(()) => Some(aside),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(Replaced { file, aside, done: false })
    }

    fn discard(mut self) {
        self.done = true;
        if let Some(Err(e)) = self.aside.as_ref().map(os::remove_file) {
            Debug::error("could not delete the replaced project file", Some(&e));
        }
    }

    /// When a crash cut a rewrite of `file` short, put the replaced file back. The snapshot is
    /// written last, so an unfinished file has none.
    fn undo_cut_short(file: &Path) -> io::Result<()> {
        let aside = sibling(file, Self::SUFFIX);
        if !ProjectStore::looks_like_store(&aside) {
            return Ok(());
        }
        let mut complete = false;
        // Only read: the open that follows deals with what is damaged in it.
        match ProjectStore::open_to_read(file, 0) {
            Ok(store) => store.scan(Some(&mut |kind, _, _| complete |= kind == ProjectStore::SNAPSHOT))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        if complete { Ok(()) } else { os::rename(aside, file) }
    }
}

impl Drop for Replaced<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let _ = os::remove_file(self.file);
        if let Some(aside) = &self.aside
            && let Err(e) = os::rename(aside, self.file)
        {
            Debug::error(&format!("could not put the project file back; it is at {}", aside.display()), Some(&e));
        }
    }
}

/// Copy with `copy` everything `all` lists, then what was recorded meanwhile, until nothing is
/// new. The passes are bounded; what a last one leaves goes over when the stores are switched.
fn copy_all<T, C>(all: impl Fn() -> Vec<Arc<T>>, copy: impl Fn(&T) -> io::Result<C>) -> io::Result<Vec<(Arc<T>, C)>> {
    let mut seen = HashSet::new();
    let mut copied = Vec::new();
    for _ in 0..8 {
        let before = copied.len();
        for e in all() {
            if seen.insert(Arc::as_ptr(&e)) {
                let c = copy(&e)?;
                copied.push((e, c));
            }
        }
        if copied.len() == before {
            break;
        }
    }
    Ok(copied)
}

/// Resets the restoring flag however the restore ends.
struct Restoring<'a>(&'a SuiteContext);

impl Drop for Restoring<'_> {
    fn drop(&mut self) {
        self.0.set_restoring(false);
    }
}

/// The history as it is rebuilt: the latest record of a number replaces the one before in place;
/// a removed number leaves a hole, so removing costs no move.
#[derive(Default)]
struct ByNumber {
    order: Vec<Option<Arc<LogEntry>>>,
    at: HashMap<i32, usize>,
}

impl ByNumber {
    fn put(&mut self, e: Arc<LogEntry>) {
        match self.at.get(&e.number()) {
            Some(&i) => self.order[i] = Some(e),
            None => {
                self.at.insert(e.number(), self.order.len());
                self.order.push(Some(e));
            }
        }
    }

    fn remove(&mut self, n: i32) {
        if let Some(i) = self.at.remove(&n) {
            self.order[i] = None;
        }
    }

    fn values(self) -> Vec<Arc<LogEntry>> {
        self.order.into_iter().flatten().collect()
    }
}

fn tombstone(data: Option<&[u8]>) -> io::Result<i32> {
    match data {
        Some(&[a, b, c, d, ..]) => Ok(i32::from_be_bytes([a, b, c, d])),
        _ => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "a removal record too short to name an entry")),
    }
}

/// Only for files large enough to matter, and only when more than half is dead.
fn should_compact(file: &Path, entries: &[Arc<LogEntry>], snapshot: usize) -> bool {
    let live = entries.iter().map(|e| e.bytes()).sum::<i64>() + snapshot as i64;
    let size = std::fs::metadata(file).map(|m| m.len() as i64).unwrap_or(0);
    size > 16 * MB as i64 && size > live * 2 + 4 * MB as i64
}

fn write_value<T: Serialize + ?Sized>(out: &mut Vec<u8>, v: &T) -> io::Result<()> {
    serde_json::to_writer(&mut *out, v)?;
    out.push(b'\n');
    Ok(())
}

fn read_value<'de, T: DeserializeOwned>(de: &mut serde_json::Deserializer<serde_json::de::SliceRead<'de>>) -> io::Result<Option<T>> {
    Ok(Option::<T>::deserialize(de)?)
}

pub fn random_uuid() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// The last part of a path, empty when it has none.
pub fn file_name(f: &Path) -> String {
    f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `f` made absolute against the working directory; itself when that cannot be told.
pub fn absolute(f: &Path) -> PathBuf {
    std::path::absolute(f).unwrap_or_else(|_| f.to_path_buf())
}

/// Also for a file that does not exist yet.
fn canonical(f: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(f).ok().or_else(|| {
        let parent = f.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Some(std::fs::canonicalize(parent).ok()?.join(f.file_name()?))
    })
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (canonical(a), canonical(b)) {
        (Some(x), Some(y)) => x == y,
        _ => absolute(a) == absolute(b),
    }
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Atomic where the filesystem allows it.
fn move_replacing(from: &Path, to: &Path) -> io::Result<()> {
    match os::rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            std::fs::copy(from, to)?;
            os::remove_file(from)
        }
        r => r,
    }
}

pub(crate) fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "null".to_string())
}
