//! The file picker's logic: where it opens, what a folder lists and in what order, and what the
//! approve button does with what was typed.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const ACCEPT_ALL_DESCRIPTION: &str = "All Files";
/// How long after a press a second press on the same row still opens it.
pub const MULTI_CLICK_MS: u64 = 500;
pub const CHOOSER_COLUMNS: [&str; 3] = ["Name", "Size", "Modified"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogType {
    #[default]
    Open,
    Save,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionMode {
    #[default]
    FilesOnly,
    DirectoriesOnly,
    FilesAndDirectories,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileFilter {
    AcceptAll,
    Extensions { description: String, extensions: Vec<String> },
}

impl FileFilter {
    pub fn extensions(description: &str, extensions: &[&str]) -> FileFilter {
        FileFilter::Extensions { description: description.to_string(), extensions: extensions.iter().map(|e| e.to_lowercase()).collect() }
    }

    pub fn description(&self) -> String {
        match self {
            FileFilter::AcceptAll => ACCEPT_ALL_DESCRIPTION.to_string(),
            FileFilter::Extensions { description, .. } => description.clone(),
        }
    }

    /// A folder always; a file whose name has one of the extensions after its last dot.
    pub fn accept(&self, name: &str, is_dir: bool) -> bool {
        match self {
            FileFilter::AcceptAll => true,
            FileFilter::Extensions { extensions, .. } => {
                if is_dir {
                    return true;
                }
                match name.rfind('.') {
                    Some(i) if i > 0 && i < name.len() - 1 => {
                        let ext = name[i + 1..].to_lowercase();
                        extensions.contains(&ext)
                    }
                    _ => false,
                }
            }
        }
    }
}

pub fn user_home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

static LAST_FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Where the last approved picker was left.
pub fn last_folder() -> Option<PathBuf> {
    LAST_FOLDER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn set_last_folder(folder: Option<PathBuf>) {
    *LAST_FOLDER.lock().unwrap_or_else(|e| e.into_inner()) = folder;
}

/// With single separators and none at the end.
pub fn tidy_path(path: &str) -> PathBuf {
    Path::new(path).components().collect()
}

/// The picker's state: the current directory walks up to a folder that exists, an absolute
/// selected file moves it to the file's folder, the accept-all filter is always listed.
#[derive(Clone, Debug)]
pub struct ChooserConfig {
    dialog_title: Option<String>,
    dialog_type: DialogType,
    approve_button_text: Option<String>,
    mode: SelectionMode,
    selected_file: Option<PathBuf>,
    current_directory: PathBuf,
    folder_given: bool,
    file_filter: Option<FileFilter>,
    ask_to_replace: bool,
}

impl Default for ChooserConfig {
    fn default() -> Self {
        ChooserConfig::new()
    }
}

impl ChooserConfig {
    pub fn new() -> ChooserConfig {
        ChooserConfig {
            dialog_title: None,
            dialog_type: DialogType::Open,
            approve_button_text: None,
            mode: SelectionMode::FilesOnly,
            selected_file: None,
            current_directory: user_home(),
            folder_given: false,
            file_filter: Some(FileFilter::AcceptAll),
            ask_to_replace: true,
        }
    }

    /// Blank text gives no folder.
    pub fn starting_in(start_in: &str) -> ChooserConfig {
        let mut c = ChooserConfig::new();
        c.folder_given = !start_in.trim().is_empty();
        c.set_current_directory(Some(&tidy_path(start_in)));
        c
    }

    pub fn starting_at(start_in: Option<&Path>) -> ChooserConfig {
        let mut c = ChooserConfig::new();
        c.folder_given = start_in.is_some();
        c.set_current_directory(start_in);
        c
    }

    pub fn set_dialog_title(&mut self, title: &str) {
        self.dialog_title = Some(title.to_string());
    }

    pub fn set_dialog_type(&mut self, t: DialogType) {
        self.dialog_type = t;
    }

    pub fn set_approve_button_text(&mut self, text: &str) {
        self.approve_button_text = Some(text.to_string());
    }

    /// Off for a caller that asks by itself, or that adds to the file it is given.
    pub fn set_ask_to_replace(&mut self, on: bool) {
        self.ask_to_replace = on;
    }

    pub fn set_file_selection_mode(&mut self, mode: SelectionMode) {
        self.mode = mode;
    }

    pub fn selected_file(&self) -> Option<&Path> {
        self.selected_file.as_deref()
    }

    /// An absolute file outside the current directory moves the current directory to the file's
    /// folder, which is returned.
    pub fn set_selected_file(&mut self, file: Option<PathBuf>) -> Option<PathBuf> {
        self.selected_file = file.clone();
        let f = file?;
        if f.is_absolute() && f.parent() != Some(self.current_directory.as_path()) {
            let parent = f.parent().map(Path::to_path_buf);
            self.set_current_directory(parent.as_deref());
            return parent;
        }
        None
    }

    /// A folder that does not exist leaves it as it was, none gives the home folder, and a file (or
    /// anything that cannot be listed) gives the nearest folder above.
    pub fn set_current_directory(&mut self, dir: Option<&Path>) {
        let dir = match dir {
            Some(d) if !d.exists() => self.current_directory.clone(),
            Some(d) => d.to_path_buf(),
            None => user_home(),
        };
        if self.current_directory == dir {
            return;
        }
        let mut d = dir;
        while !d.is_dir() {
            match d.parent() {
                Some(p) if p != d => d = p.to_path_buf(),
                _ => break,
            }
        }
        self.current_directory = d;
    }

    pub fn file_filter(&self) -> Option<&FileFilter> {
        self.file_filter.as_ref()
    }

    /// It need not be among the choosable ones.
    pub fn set_file_filter(&mut self, f: Option<FileFilter>) {
        self.file_filter = f;
    }

    /// The choosable filters, then the one in force when it is not among them; and its index.
    pub fn listed_filters(&self) -> (Vec<FileFilter>, Option<usize>) {
        let mut filters = vec![FileFilter::AcceptAll];
        if let Some(f) = &self.file_filter
            && !filters.contains(f)
        {
            filters.push(f.clone());
        }
        let at = self.file_filter.as_ref().and_then(|f| filters.iter().position(|x| x == f));
        (filters, at)
    }

    pub fn folders_only(&self) -> bool {
        self.mode == SelectionMode::DirectoriesOnly
    }

    pub fn is_save(&self) -> bool {
        self.dialog_type == DialogType::Save
    }

    pub fn title(&self) -> String {
        match self.dialog_title.as_deref() {
            Some(t) if !t.trim().is_empty() => t.to_string(),
            _ => default_word(self.folders_only(), self.is_save()).to_string(),
        }
    }

    pub fn approve_word(&self) -> String {
        match self.approve_button_text.as_deref() {
            Some(t) if !t.trim().is_empty() => t.to_string(),
            _ => default_word(self.folders_only(), self.is_save()).to_string(),
        }
    }

    /// The first that applies: the suggested file's folder, the folder the picker was made with,
    /// where the last picker was left, the current directory, the home folder.
    pub fn start_folder(&self, last: Option<&Path>) -> PathBuf {
        let mut start: Option<PathBuf> = None;
        if let Some(s) = &self.selected_file
            && let Some(p) = s.parent().filter(|p| !p.as_os_str().is_empty())
            && p.is_dir()
        {
            start = Some(p.to_path_buf());
        }
        if start.is_none() && self.folder_given {
            start = Some(self.current_directory.clone());
        }
        if start.is_none() {
            start = last.map(Path::to_path_buf);
        }
        if start.as_ref().is_none_or(|s| !s.is_dir()) {
            start = Some(self.current_directory.clone());
        }
        if let Some(s) = &start
            && s.is_file()
        {
            start = s.parent().map(Path::to_path_buf);
        }
        match start {
            Some(s) if s.is_dir() => s,
            _ => user_home(),
        }
    }
}

fn default_word(folders_only: bool, save: bool) -> &'static str {
    if folders_only {
        "Select folder"
    } else if save {
        "Save"
    } else {
        "Open"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChooserEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    /// 0 for a folder or what cannot be read.
    pub len: u64,
    /// Milliseconds since the epoch, 0 when unknown.
    pub modified: i64,
}

impl ChooserEntry {
    pub fn of(path: PathBuf) -> ChooserEntry {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let meta = std::fs::metadata(&path).ok();
        let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        let len = meta.as_ref().filter(|m| m.is_file()).map_or(0, std::fs::Metadata::len);
        let modified = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        ChooserEntry { path, name, is_dir, len, modified }
    }
}

/// On Windows what the system marks hidden or its own (read without following a link); elsewhere
/// a name that starts with a dot.
pub fn hidden(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        if let Ok(m) = std::fs::symlink_metadata(path) {
            return m.file_attributes() & (HIDDEN | SYSTEM) != 0;
        }
    }
    path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// The entries of `folder` to show, sorted; `want` is lower-cased already. `None` when the
/// folder cannot be listed.
pub fn list_folder(folder: &Path, show_hidden: bool, folders_only: bool, filter: Option<&FileFilter>, want: &str, column: usize, ascending: bool) -> Option<Vec<ChooserEntry>> {
    let rd = std::fs::read_dir(folder).ok()?;
    let mut rows = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        if !show_hidden && hidden(&path) {
            continue;
        }
        let f = ChooserEntry::of(path);
        if !f.is_dir && folders_only {
            continue;
        }
        if !f.is_dir && filter.is_some_and(|x| !x.accept(&f.name, false)) {
            continue;
        }
        if !want.is_empty() && !f.name.to_lowercase().contains(want) {
            continue;
        }
        rows.push(f);
    }
    sort_entries(&mut rows, column, ascending);
    Some(rows)
}

/// Folders first, then by the column: name, size or time last modified. Stable.
pub fn sort_entries(rows: &mut [ChooserEntry], column: usize, ascending: bool) {
    rows.sort_by(|a, b| {
        let first = (!a.is_dir).cmp(&!b.is_dir);
        let by = match column {
            1 => {
                let size = |f: &ChooserEntry| if f.is_dir { -1 } else { f.len as i64 };
                size(a).cmp(&size(b))
            }
            2 => a.modified.cmp(&b.modified),
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        };
        first.then(if ascending { by } else { by.reverse() })
    });
}

pub fn column_title(column: usize, sorted: usize, ascending: bool) -> String {
    let mark = if column == sorted { if ascending { "  \u{25B4}" } else { "  \u{25BE}" } } else { "" };
    format!("{}{mark}", CHOOSER_COLUMNS[column])
}

pub fn empty_text(unreadable: bool, filter_text: &str, folders_only: bool) -> String {
    let want = filter_text.trim();
    if unreadable {
        "This folder cannot be read.".to_string()
    } else if !want.is_empty() {
        format!("Nothing here matches \"{want}\".")
    } else if folders_only {
        "No folders here.".to_string()
    } else {
        "This folder is empty.".to_string()
    }
}

pub fn size_of(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0usize;
    v /= 1024.0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.*} {}", usize::from(v < 100.0), UNITS[u])
}

pub fn modified_text(millis: i64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(millis) {
        chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t.format("%-d %b %Y, %H:%M").to_string(),
        chrono::LocalResult::None => String::new(),
    }
}

/// Without the trailing separator when longer than one character: "/" stays "/", `C:\` becomes "C:".
pub fn root_name(root: &Path) -> String {
    let p = root.to_string_lossy();
    if p.len() > 1 && (p.ends_with('\\') || p.ends_with('/')) { p[..p.len() - 1].to_string() } else { p.into_owned() }
}

pub fn list_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        // SAFETY: no arguments; it does not touch the drives, so a disconnected one does not block.
        drive_roots(unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() })
    }
    #[cfg(not(windows))]
    {
        vec![PathBuf::from("/")]
    }
}

/// The drives a `GetLogicalDrives` mask names: bit 0 is A:.
#[cfg(any(windows, test))]
fn drive_roots(mask: u32) -> Vec<PathBuf> {
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char))).collect()
}

/// Home, its Desktop, Documents and Downloads where they exist, where the last picker was left,
/// then the roots, none twice.
pub fn places_of(home: &Path, last: Option<&Path>, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![home.to_path_buf()];
    for n in ["Desktop", "Documents", "Downloads"] {
        let f = home.join(n);
        if f.is_dir() {
            out.push(f);
        }
    }
    if let Some(l) = last
        && l.is_dir()
        && !out.iter().any(|o| o == l)
    {
        out.push(l.to_path_buf());
    }
    for r in roots {
        if !out.contains(r) {
            out.push(r.clone());
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    Home,
    Disk,
    Folder,
}

pub fn place_label(place: &Path, home: &Path) -> (String, PlaceKind) {
    let root = place.parent().is_none();
    if place == home {
        ("Home".to_string(), PlaceKind::Home)
    } else if root {
        (if place.as_os_str() == "/" { "File system".to_string() } else { root_name(place) }, PlaceKind::Disk)
    } else {
        (place.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), PlaceKind::Folder)
    }
}

/// Each folder from the root down, with its label.
pub fn steps(folder: &Path) -> Vec<(PathBuf, String)> {
    let mut chain: Vec<PathBuf> = folder.ancestors().map(Path::to_path_buf).collect();
    chain.reverse();
    chain
        .into_iter()
        .map(|f| {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let text = if name.is_empty() { root_name(&f) } else { name };
            (f, text)
        })
        .collect()
}

/// Typing on a list goes to the row whose name starts with what was typed within a second of the key
/// before; the same letter again moves on.
#[derive(Clone, Debug, Default)]
pub struct TypeAhead {
    typed: String,
    prefix: String,
    last: Option<Instant>,
}

impl TypeAhead {
    /// The row for the key `c` pressed at `now`, looked for from the selected one on and round again.
    pub fn next(&mut self, c: &str, now: Instant, selected: Option<usize>, names: &[&str]) -> Option<usize> {
        let mut start = selected.unwrap_or(0);
        let goes_on = self.last.is_some_and(|t| now - t < Duration::from_millis(1000));
        self.last = Some(now);
        if !goes_on {
            self.typed.clear();
        }
        self.typed.push_str(c);
        if !goes_on || self.prefix == c {
            self.prefix = c.to_string();
            start = selected.map_or(0, |s| s + 1);
        } else {
            self.prefix = self.typed.clone();
        }
        let (n, prefix) = (names.len(), self.prefix.to_lowercase());
        (0..n).map(|k| (start + k) % n).find(|&i| names[i].to_lowercase().starts_with(&prefix))
    }
}

/// Two presses on one row within the interval open it. Counted from presses, not clicks: a
/// click is lost when the pointer moves between press and release.
#[derive(Clone, Copy, Debug, Default)]
pub struct PressCounter {
    last_press: Option<u64>,
    last_row: Option<usize>,
}

impl PressCounter {
    /// A press on `row` (`None` off the rows) at `when` ms: whether it is the second of a pair.
    pub fn press(&mut self, row: Option<usize>, when: u64) -> bool {
        let second = row.is_some() && row == self.last_row && self.last_press.is_some_and(|l| when.saturating_sub(l) <= MULTI_CLICK_MS);
        self.last_row = if second { None } else { row };
        self.last_press = Some(when);
        second
    }
}

/// What the approve button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcceptAction {
    Answer(PathBuf),
    /// Answer this file, which is there already, once the user agrees to lose it.
    Replace(PathBuf),
    Show(PathBuf),
    /// Clear the name box, then open this folder.
    ClearAndShow(PathBuf),
    Warn(String),
    Nothing,
}

/// `typed` is the name box's text, `picked` the selected rows in order.
pub fn accept(config: &ChooserConfig, rows: &[ChooserEntry], picked: &[usize], typed: &str, folder: &Path, home: &Path) -> AcceptAction {
    let save = config.is_save();
    let folders_only = config.folders_only();
    let typed = typed.trim();
    if typed.is_empty() {
        if folders_only {
            return AcceptAction::Answer(folder.to_path_buf());
        }
        return match picked.first().and_then(|&i| rows.get(i)) {
            Some(f) if f.is_dir => AcceptAction::Show(f.path.clone()),
            _ => AcceptAction::Nothing,
        };
    }
    let typed = match typed.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", home.display()),
        None => typed.to_string(),
    };
    let mut named = tidy_path(&typed);
    if !named.is_absolute() {
        named = tidy_path(&folder.join(&typed).to_string_lossy());
    }
    if named.is_dir() && !folders_only {
        return AcceptAction::ClearAndShow(named);
    }
    if folders_only && !named.is_dir() {
        return AcceptAction::Warn("There is no folder of that name here.".to_string());
    }
    if !save && !named.exists() {
        return AcceptAction::Warn(format!("There is no file of that name here:\n{}", named.display()));
    }
    if save
        && let Some(parent) = named.parent().filter(|p| !p.as_os_str().is_empty())
        && !parent.is_dir()
    {
        return AcceptAction::Warn(format!("The folder for that file does not exist:\n{}", parent.display()));
    }
    if save && config.ask_to_replace && named.exists() {
        return AcceptAction::Replace(named);
    }
    AcceptAction::Answer(named)
}

/// `None` when it could not be made (it exists, or the folder is read-only).
pub fn make_folder(folder: &Path, name: &str) -> Option<PathBuf> {
    let made = folder.join(name.trim());
    std::fs::create_dir(&made).ok().map(|_| made)
}

#[cfg(test)]
mod tests {
    #[test]
    fn drive_roots_follow_the_mask() {
        let roots: Vec<String> = super::drive_roots(0b101 | 1 << 25).iter().map(|p| p.display().to_string()).collect();
        assert_eq!(roots, ["A:\\", "C:\\", "Z:\\"]);
        assert!(super::drive_roots(0).is_empty());
    }
}
