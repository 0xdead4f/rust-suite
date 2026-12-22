use flate2::Compression;
use flate2::bufread::ZlibDecoder;
use flate2::write::ZlibEncoder;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Called by [`ProjectStore::scan`] with a record's type, offset and data.
pub type Visitor<'a> = dyn FnMut(u8, i64, Option<Vec<u8>>) + 'a;

/// The single-file, append-only project store: opening is a scan of record headers, saving a flush.
///
/// Layout (big-endian): a 16 byte header (magic, format version, key, CRC-32 of the key), then records of `[payloadLen: i32]
/// [crc32: i32][type: u8][data]`. An offset points at the length field, and `payloadLen` counts the
/// type byte and the data. The CRC-32 starts from the file's random key, so a record that a recorded
/// body imitates does not check out: whoever sent the body cannot know the key. A file of the first
/// format ("OTR1", an 8 byte header) has none, so its bodies are checked as well.
///
/// - [`BODY`](Self::BODY): a raw request, response or frame, referenced by offset.
/// - [`ENTRY`](Self::ENTRY), [`WS`](Self::WS): the JSON index of an exchange or frame.
/// - [`SNAPSHOT`](Self::SNAPSHOT): the JSON session state (scope, settings, tool states).
/// - [`TOMBSTONE`](Self::TOMBSTONE): marks an earlier entry removed.
///
/// The latest ENTRY for a number and the latest SNAPSHOT win. Damage is stepped over onto the next
/// whole record and stays in the file; without a key only by a damaged record's own length. Otherwise
/// the file is cut where the damage starts, after a copy of it was kept when whole records follow
/// (what a crash leaves has none); where no copy can be kept, it is not opened to be written.
pub struct ProjectStore {
    /// `None` once closed. Each operation takes its own handle, so no lock is held during I/O.
    file: Mutex<Option<Arc<File>>>,
    path: Mutex<PathBuf>,
    /// Every checksum starts from it; 0 in the first format.
    key: u32,
    /// Where the first record starts.
    start: i64,
    /// False when the file is only read.
    writable: bool,
    state: Mutex<State>,
    /// Held for a whole append, so a write that fails leaves no hole before the next record.
    writer: Mutex<()>,
    dirty: AtomicBool,
    skipped: AtomicUsize,
    /// See [`stopped`](Self::stopped).
    aside: Mutex<Option<Option<PathBuf>>>,
    cache_cap: u64,
}

impl std::fmt::Debug for ProjectStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectStore").field("path", &self.path).finish_non_exhaustive()
    }
}

struct State {
    end: i64,
    // What is not the latest snapshot is dead space.
    snapshot_bytes: i64,
    last_snapshot_bytes: i64,
    last_snapshot_hash: Option<[u8; 32]>,
    cache: Cache,
}

/// Bodies by offset, least recently used out first.
#[derive(Default)]
struct Cache {
    by_offset: HashMap<i64, (Vec<u8>, u64)>,
    /// Last use to offset, oldest first.
    order: BTreeMap<u64, i64>,
    clock: u64,
    bytes: u64,
}

impl Cache {
    fn get(&mut self, off: i64) -> Option<Vec<u8>> {
        let (data, used) = self.by_offset.get_mut(&off)?;
        self.clock += 1;
        self.order.remove(used);
        *used = self.clock;
        self.order.insert(self.clock, off);
        Some(data.clone())
    }

    /// Always keeps one, so a single huge body stays cached.
    fn put(&mut self, off: i64, b: Vec<u8>, cap: u64) {
        self.clock += 1;
        self.bytes += b.len() as u64;
        if let Some((old, used)) = self.by_offset.insert(off, (b, self.clock)) {
            self.order.remove(&used);
            self.bytes -= old.len() as u64;
        }
        self.order.insert(self.clock, off);
        while self.bytes > cap && self.by_offset.len() > 1 {
            let Some((_, eldest)) = self.order.pop_first() else { break };
            if let Some((gone, _)) = self.by_offset.remove(&eldest) {
                self.bytes -= gone.len() as u64;
            }
        }
    }
}

const MAGIC: i32 = 0x4F54_5232; // "OTR2"
const MAGIC_V1: i32 = 0x4F54_5231; // "OTR1"
const VERSION: i32 = 2;
/// How much a search through the file reads at a time.
const BLOCK: usize = 64 * 1024;

fn corrupt(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn closed() -> io::Error {
    io::Error::other("the project store is closed")
}

/// Open a project file for this process alone; others may still read it.
fn open_alone(how: &mut OpenOptions, path: &Path) -> io::Result<File> {
    let busy = || io::Error::new(io::ErrorKind::ResourceBusy, "This project is already open in another RustSuite window");
    how.read(true).write(true);
    #[cfg(windows)]
    {
        // Share reading (1) and renaming (4). A lock would keep readers out too.
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let opened = std::os::windows::fs::OpenOptionsExt::share_mode(how, 1 | 4).open(path);
        opened.map_err(|e| if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) { busy() } else { e })
    }
    #[cfg(not(windows))]
    {
        let f = how.open(path)?;
        match f.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => Err(busy()),
            // A file system without locks still opens.
            _ => Ok(f),
        }
    }
}

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], pos: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, buf, pos)
}

#[cfg(windows)]
fn read_at(f: &File, buf: &mut [u8], pos: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, buf, pos)
}

#[cfg(unix)]
fn write_at(f: &File, buf: &[u8], pos: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::write_at(f, buf, pos)
}

#[cfg(windows)]
fn write_at(f: &File, buf: &[u8], pos: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_write(f, buf, pos)
}

fn read_fully(f: &File, mut buf: &mut [u8], mut pos: i64) -> io::Result<()> {
    while !buf.is_empty() {
        match read_at(f, buf, pos as u64) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("short read at {pos}"))),
            Ok(n) => {
                buf = &mut buf[n..];
                pos += n as i64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn write_fully(f: &File, mut buf: &[u8], mut pos: i64) -> io::Result<()> {
    while !buf.is_empty() {
        match write_at(f, buf, pos as u64) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, format!("short write at {pos}"))),
            Ok(n) => {
                buf = &buf[n..];
                pos += n as i64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn be_i32(b: &[u8]) -> i32 {
    i32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// The key whose CRC-32 is `sum`: on four bytes CRC-32 has an inverse, its 32 shifts run backwards.
fn key_of(sum: u32) -> u32 {
    let mut r = !sum;
    for _ in 0..32 {
        r = if r & 0x8000_0000 != 0 { ((r ^ 0xEDB8_8320) << 1) | 1 } else { r << 1 };
    }
    (!r).swap_bytes()
}

impl ProjectStore {
    pub const BODY: u8 = 1;
    pub const ENTRY: u8 = 2;
    pub const SNAPSHOT: u8 = 3;
    pub const TOMBSTONE: u8 = 4;
    pub const WS: u8 = 5;
    /// A body or a snapshot stored deflated, when that is smaller; read back as the plain kind.
    pub const BODY_Z: u8 = 6;
    pub const SNAPSHOT_Z: u8 = 7;

    /// magic(4) + version(4) + key(4) + crc32 of the key(4)
    pub const HEADER: i64 = 16;
    /// payloadLen(4) + crc32(4)
    pub const FRAME: i64 = 8;

    /// Creates the file when it holds nothing. Until [`scan`](Self::scan) finds the real end, appends go
    /// after everything. Fails with [`ResourceBusy`](io::ErrorKind::ResourceBusy) while the file is
    /// open in another store.
    pub fn new(path: impl AsRef<Path>, cache_cap_bytes: u64) -> io::Result<ProjectStore> {
        let f = open_alone(OpenOptions::new().create(true).truncate(false), path.as_ref())?;
        Self::on(f, path.as_ref(), cache_cap_bytes, true)
    }

    /// Only to be read: the file stays exactly as it is.
    pub fn open_to_read(path: &Path, cache_cap_bytes: u64) -> io::Result<ProjectStore> {
        Self::on(File::open(path)?, path, cache_cap_bytes, false)
    }

    /// Fails with [`ResourceBusy`](io::ErrorKind::ResourceBusy) while the file is open in a store.
    pub fn check_free(path: &Path) -> io::Result<()> {
        match open_alone(&mut OpenOptions::new(), path) {
            Err(e) if e.kind() == io::ErrorKind::ResourceBusy => Err(e),
            _ => Ok(()),
        }
    }

    fn on(f: File, path: &Path, cache_cap_bytes: u64, writable: bool) -> io::Result<ProjectStore> {
        let size = f.metadata()?.len() as i64;
        let mut h = [0u8; Self::HEADER as usize];
        read_fully(&f, &mut h[..size.min(Self::HEADER) as usize], 0)?;
        let (key, start) = match be_i32(&h[..4]) {
            MAGIC_V1 if size >= 8 => (0, 8),
            // Nothing in it yet.
            _ if size < Self::HEADER && !writable => (0, size),
            _ if size < Self::HEADER => {
                let key = rand::random_range(1..=u32::MAX);
                h[..4].copy_from_slice(&MAGIC.to_be_bytes());
                h[4..8].copy_from_slice(&VERSION.to_be_bytes());
                h[8..12].copy_from_slice(&key.to_be_bytes());
                h[12..].copy_from_slice(&crc32fast::hash(&key.to_be_bytes()).to_be_bytes());
                write_fully(&f, &h, 0)?;
                f.sync_all()?;
                (key, Self::HEADER)
            }
            // The version is not checked, so a newer file still opens.
            MAGIC => (be_i32(&h[8..]) as u32, Self::HEADER),
            _ => return Err(corrupt("not an RustSuite project file".into())),
        };
        let mut s = ProjectStore {
            file: Mutex::new(Some(Arc::new(f))),
            path: Mutex::new(path.to_path_buf()),
            key,
            start,
            writable,
            // The real end is set by scan(); until then, append after everything.
            state: Mutex::new(State { end: size.max(start), snapshot_bytes: 0, last_snapshot_bytes: 0, last_snapshot_hash: None, cache: Cache::default() }),
            writer: Mutex::new(()),
            dirty: AtomicBool::new(false),
            skipped: AtomicUsize::new(0),
            aside: Mutex::new(None),
            cache_cap: cache_cap_bytes,
        };
        let sum = be_i32(&h[12..]) as u32;
        if start == Self::HEADER && crc32fast::hash(&h[8..12]) != sum {
            // The key or its checksum is damaged. Without the key no record would check out, and the
            // whole file would be taken for damage: take the one the first record checks out with.
            let f = s.file()?;
            for key in [key, key_of(sum)] {
                s.key = key;
                if s.is_whole(&f, start, size)? {
                    return Ok(s);
                }
            }
            return Err(corrupt("The head of the project file is damaged".into()));
        }
        Ok(s)
    }

    fn file(&self) -> io::Result<Arc<File>> {
        self.file.lock().clone().ok_or_else(closed)
    }

    pub fn dead_snapshot_bytes(&self) -> i64 {
        let st = self.state.lock();
        st.snapshot_bytes - st.last_snapshot_bytes
    }

    pub fn size(&self) -> i64 {
        self.state.lock().end
    }

    /// The file this store is open on.
    pub fn path(&self) -> PathBuf {
        self.path.lock().clone()
    }

    /// The file was renamed to `path`; the open handle is still good.
    pub fn set_path(&self, path: &Path) {
        *self.path.lock() = path.to_path_buf();
    }

    /// How many damaged records of the file were left out. While there are any, rewriting the file
    /// would lose for good what may still be rescued from them.
    pub fn skipped(&self) -> usize {
        self.skipped.load(Ordering::SeqCst)
    }

    /// Count `n` records as damaged that [`scan`](Self::scan) itself took for whole.
    pub fn skip(&self, n: usize) {
        self.skipped.fetch_add(n, Ordering::SeqCst);
    }

    /// Set when [`scan`](Self::scan) could not read past damage that whole records follow: the copy it
    /// kept of the file before it cut that part off, or `None` when the file is only read.
    pub fn stopped(&self) -> Option<Option<PathBuf>> {
        self.aside.lock().clone()
    }

    /// Whether the file is of the first format, which has no key.
    pub fn first_format(&self) -> bool {
        self.key == 0
    }

    pub fn looks_like_store(file: &Path) -> bool {
        let mut magic = [0u8; 4];
        File::open(file).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && [MAGIC, MAGIC_V1].contains(&i32::from_be_bytes(magic))
    }

    fn hasher(&self) -> crc32fast::Hasher {
        crc32fast::Hasher::new_with_initial(self.key)
    }

    /// Skips a snapshot equal to the last one written. Returns whether it was written.
    pub fn append_snapshot(&self, data: &[u8]) -> io::Result<bool> {
        let h: [u8; 32] = Sha256::digest(data).into();
        if self.state.lock().last_snapshot_hash == Some(h) {
            return Ok(false);
        }
        self.append(Self::SNAPSHOT, data)?;
        self.state.lock().last_snapshot_hash = Some(h);
        Ok(true)
    }

    /// Returns the record's offset.
    pub fn append(&self, kind: u8, data: &[u8]) -> io::Result<i64> {
        let mut kind = kind;
        let mut stored = data;
        let packed;
        if (kind == Self::BODY || kind == Self::SNAPSHOT)
            && data.len() >= 256
            && let Some(z) = Self::deflate(data).filter(|z| z.len() < data.len() * 9 / 10)
        {
            packed = z;
            stored = &packed;
            kind = if kind == Self::BODY { Self::BODY_Z } else { Self::SNAPSHOT_Z };
        }
        let plen = i32::try_from(1 + stored.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too large for a project file"))?;
        let f = self.file()?;
        let mut rec = Vec::with_capacity(Self::FRAME as usize + plen as usize);
        rec.extend_from_slice(&plen.to_be_bytes());
        rec.extend_from_slice(&[0; 4]);
        rec.push(kind);
        rec.extend_from_slice(stored);
        let mut sum = self.hasher();
        sum.update(&rec[Self::FRAME as usize..]);
        let crc = sum.finalize();
        rec[4..8].copy_from_slice(&crc.to_be_bytes());
        let _writer = self.writer.lock();
        let off = self.state.lock().end;
        if let Err(e) = write_fully(&f, &rec, off) {
            let _ = f.set_len(off as u64); // what was written of it would be read as records
            return Err(e);
        }
        self.dirty.store(true, Ordering::SeqCst);
        let mut st = self.state.lock();
        st.end = off + rec.len() as i64;
        if kind == Self::BODY || kind == Self::BODY_Z {
            st.cache.put(off, data.to_vec(), self.cache_cap);
        }
        if kind == Self::SNAPSHOT || kind == Self::SNAPSHOT_Z {
            st.snapshot_bytes += rec.len() as i64;
            st.last_snapshot_bytes = rec.len() as i64;
        }
        Ok(off)
    }

    /// The frame is authoritative, so the length is not needed. A negative offset (no body) reads as empty.
    pub fn read_body(&self, off: i64, _len: usize) -> io::Result<Vec<u8>> {
        if off < 0 {
            return Ok(Vec::new());
        }
        if let Some(hit) = self.state.lock().cache.get(off) {
            return Ok(hit);
        }
        let data = self.read_record(off, Self::BODY)?;
        self.state.lock().cache.put(off, data.clone(), self.cache_cap);
        Ok(data)
    }

    /// Checks the record's type (0 for any) and checksum.
    fn read_record(&self, off: i64, expect: u8) -> io::Result<Vec<u8>> {
        let f = self.file()?;
        let mut frame = [0u8; 8];
        read_fully(&f, &mut frame, off)?;
        let plen = be_i32(&frame[..4]);
        let crc = be_i32(&frame[4..]) as u32;
        if plen < 1 || off + Self::FRAME + i64::from(plen) > self.size() {
            return Err(corrupt(format!("corrupt record length at {off}")));
        }
        let mut payload = vec![0u8; plen as usize];
        read_fully(&f, &mut payload, off + Self::FRAME)?;
        let mut sum = self.hasher();
        sum.update(&payload);
        if sum.finalize() != crc {
            return Err(corrupt(format!("corrupt record (bad checksum) at {off}")));
        }
        let packed = payload[0] == Self::BODY_Z || payload[0] == Self::SNAPSHOT_Z;
        let kind = match payload[0] {
            Self::BODY_Z => Self::BODY,
            Self::SNAPSHOT_Z => Self::SNAPSHOT,
            k => k,
        };
        if expect != 0 && kind != expect {
            return Err(corrupt(format!("record at {off} is type {}, expected {expect}", payload[0] as i8)));
        }
        payload.remove(0);
        if packed { Self::inflate(&payload) } else { Ok(payload) }
    }

    /// The kind and the end of the record at `pos`, when its length is possible. `head` is its frame
    /// and kind.
    fn frame(head: &[u8], pos: i64, size: i64) -> Option<(u8, i64)> {
        let plen = i64::from(be_i32(head));
        let end = pos + Self::FRAME + plen;
        (plen >= 1 && end <= size).then_some((head[8], end))
    }

    fn frame_at(f: &File, pos: i64, size: i64) -> io::Result<Option<(u8, i64)>> {
        if pos + Self::FRAME >= size {
            return Ok(None);
        }
        let mut head = [0u8; 9];
        read_fully(f, &mut head, pos)?;
        Ok(Self::frame(&head, pos, size))
    }

    fn known(kind: u8) -> bool {
        (Self::BODY..=Self::SNAPSHOT_Z).contains(&kind)
    }

    fn is_whole(&self, f: &File, pos: i64, size: i64) -> io::Result<bool> {
        let Some((_, end)) = Self::frame_at(f, pos, size)? else { return Ok(false) };
        let mut crc = [0u8; 4];
        read_fully(f, &mut crc, pos + 4)?;
        let mut sum = self.hasher();
        let mut block = vec![0u8; BLOCK];
        let mut at = pos + Self::FRAME;
        while at < end {
            let n = block.len().min((end - at) as usize);
            read_fully(f, &mut block[..n], at)?;
            sum.update(&block[..n]);
            at += n as i64;
        }
        Ok(sum.finalize() == u32::from_be_bytes(crc))
    }

    /// The first whole record after `from`. Without a key it may be one that a body imitates.
    fn whole_after(&self, f: &File, from: i64, size: i64) -> io::Result<Option<i64>> {
        let mut block = vec![0u8; BLOCK];
        let mut base = from + 1;
        while base + Self::FRAME < size {
            let n = block.len().min((size - base) as usize);
            read_fully(f, &mut block[..n], base)?;
            for i in 0..n - Self::FRAME as usize {
                let pos = base + i as i64;
                let Some((_, end)) = Self::frame(&block[i..], pos, size).filter(|(kind, _)| Self::known(*kind)) else { continue };
                if (end - pos <= BLOCK as i64 || Self::leads_on(f, end, size)?) && self.is_whole(f, pos, size)? {
                    return Ok(Some(pos));
                }
            }
            base += n as i64 - Self::FRAME;
        }
        Ok(None)
    }

    /// Whether the next few frames from `pos` on look like records. Damaged data is full of lengths
    /// that are possible by chance, and reading up to each of their ends would take hours.
    fn leads_on(f: &File, mut pos: i64, size: i64) -> io::Result<bool> {
        for _ in 0..3 {
            if pos == size {
                break;
            }
            match Self::frame_at(f, pos, size)? {
                Some((kind, end)) if Self::known(kind) => pos = end,
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// How many records lie between `from` and `to`, as far as their lengths still tell.
    fn count(f: &File, from: i64, to: i64) -> io::Result<usize> {
        let (mut pos, mut n) = (from, 0);
        while pos < to {
            n += 1;
            match Self::frame_at(f, pos, to)? {
                Some((_, end)) => pos = end,
                None => break,
            }
        }
        Ok(n)
    }

    /// Copy the file beside itself, under a name no other file has.
    fn keep_aside(&self) -> io::Result<PathBuf> {
        let path = self.path();
        for n in 1.. {
            let mut name = path.as_os_str().to_owned();
            name.push(if n == 1 { ".damaged".to_string() } else { format!(".damaged-{n}") });
            let aside = PathBuf::from(name);
            let mut to = match OpenOptions::new().write(true).create_new(true).open(&aside) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                to => to?,
            };
            let copied = io::copy(&mut File::open(&path)?, &mut to).and_then(|_| to.sync_all());
            return match copied {
                Ok(()) => Ok(aside),
                Err(e) => {
                    let _ = std::fs::remove_file(&aside);
                    Err(e)
                }
            };
        }
        unreachable!()
    }

    /// Walk every record in write order. Bodies are skipped over, without data, unless the file has
    /// no key; other records are checksum-verified. Damage is stepped over onto the next whole record,
    /// see [`skipped`](Self::skipped); without a key only by a damaged record's own length. Where that
    /// is not possible the file is cut, see [`stopped`](Self::stopped); when no copy of it can be kept,
    /// the scan fails: what is recorded after the damage would never be read back.
    pub fn scan(&self, mut v: Option<&mut Visitor<'_>>) -> io::Result<()> {
        let f = self.file()?;
        let size = f.metadata()?.len() as i64;
        let mut pos = self.start;
        let mut skipped = 0;
        // Stepped over on the word of their length alone, since the last checksum that was right.
        let mut bodies = Vec::new();
        loop {
            if let Some((kind, end)) = Self::frame_at(&f, pos, size)? {
                if kind == Self::BODY || kind == Self::BODY_Z {
                    // Without a key, a record that a body imitates checks out too: every length must be proven ours.
                    if self.key != 0 || self.is_whole(&f, pos, size)? {
                        bodies.push(pos);
                        if let Some(v) = v.as_mut() {
                            v(Self::BODY, pos, None);
                        }
                        pos = end;
                        continue;
                    }
                } else {
                    let mut crc = [0u8; 4];
                    read_fully(&f, &mut crc, pos + 4)?;
                    let mut data = vec![0u8; (end - pos - Self::FRAME) as usize];
                    read_fully(&f, &mut data, pos + Self::FRAME)?;
                    let mut sum = self.hasher();
                    sum.update(&data);
                    if sum.finalize() == u32::from_be_bytes(crc) {
                        bodies.clear();
                        data.remove(0);
                        let snapshot = kind == Self::SNAPSHOT || kind == Self::SNAPSHOT_Z;
                        let data = if kind == Self::SNAPSHOT_Z { Self::inflate(&data).ok() } else { Some(data) };
                        match data {
                            Some(data) => {
                                if snapshot {
                                    let mut st = self.state.lock();
                                    st.snapshot_bytes += end - pos;
                                    st.last_snapshot_bytes = end - pos;
                                }
                                if let Some(v) = v.as_mut() {
                                    v(if snapshot { Self::SNAPSHOT } else { kind }, pos, Some(data));
                                }
                            }
                            None => skipped += 1,
                        }
                        pos = end;
                        continue;
                    }
                }
            }
            // What is here is no record, or the file ends. A body with a wrong length may have led here.
            let mut from = pos;
            for at in bodies.drain(..) {
                if !self.is_whole(&f, at, size)? {
                    from = at;
                    break;
                }
            }
            if from == size {
                break;
            }
            // Its length may be what is damaged, so it is only followed onto a whole record, and only
            // the key tells one of ours from one that a body imitates.
            if self.key != 0
                && let Some((_, end)) = Self::frame_at(&f, from, size)?
                && end < size
                && self.is_whole(&f, end, size)?
            {
                skipped += 1;
                pos = end;
                continue;
            }
            let next = self.whole_after(&f, from, size)?;
            // Without a key, only where its own length leads and no body comes before: a body may hold an imitation.
            let own = Self::frame_at(&f, from, size)?.filter(|(kind, _)| *kind != Self::BODY && *kind != Self::BODY_Z).map(|(_, end)| end);
            if let Some(next) = next
                && (self.key != 0 || own == Some(next))
            {
                skipped += Self::count(&f, from, next)?;
                pos = next;
                continue;
            }
            pos = from;
            if let Some(next) = next {
                skipped += Self::count(&f, from, next)? + Self::count(&f, next, size)?;
                let kept = if self.writable {
                    Some(self.keep_aside().map_err(|e| {
                        let name = self.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let text = format!(
                            "{name} is damaged and could not be read past the damage, and no copy of it could be kept beside it ({e}). It was not opened and was \
                             left as it is: open it from a folder where files can be created, or import it (Project > Import project file) to read what comes \
                             before the damage."
                        );
                        io::Error::new(e.kind(), text)
                    })?)
                } else {
                    None
                };
                *self.aside.lock() = Some(kept);
            }
            break;
        }
        self.state.lock().end = pos;
        self.skipped.store(skipped, Ordering::SeqCst);
        if pos < size && self.writable {
            f.set_len(pos as u64)?;
        }
        Ok(())
    }

    pub fn sync(&self) -> io::Result<()> {
        if self.dirty.swap(false, Ordering::SeqCst)
            && let Err(e) = self.file().and_then(|f| f.sync_data())
        {
            self.dirty.store(true, Ordering::SeqCst);
            return Err(e);
        }
        Ok(())
    }

    /// Later reads and writes fail; closing twice is harmless.
    pub fn close(&self) -> io::Result<()> {
        if let Some(f) = self.file.lock().take() {
            let _ = f.sync_all();
            // Another thread may hold the handle a moment longer.
            let _ = f.unlock();
        }
        Ok(())
    }

    /// In the zlib format.
    pub(crate) fn deflate(data: &[u8]) -> Option<Vec<u8>> {
        let mut z = ZlibEncoder::new(Vec::with_capacity(64.max(data.len() / 3)), Compression::fast());
        z.write_all(data).ok()?;
        z.finish().ok()
    }

    pub(crate) fn inflate(data: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        ZlibDecoder::new(data).read_to_end(&mut out).map_err(|_| corrupt("corrupt compressed record".into()))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_append_leaves_no_hole_before_the_records_after_it() {
        let p = std::env::temp_dir().join(format!("store-hole-{}.store", std::process::id()));
        let s = ProjectStore::new(&p, 0).unwrap();
        let writable = s.file.lock().replace(Arc::new(File::open(&p).unwrap()));
        assert!(s.append(ProjectStore::ENTRY, b"lost").is_err(), "the file cannot be written");
        *s.file.lock() = writable;
        s.append(ProjectStore::ENTRY, b"kept").unwrap();
        s.close().unwrap();

        let mut seen = Vec::new();
        let s = ProjectStore::new(&p, 0).unwrap();
        s.scan(Some(&mut |_, _, data| seen.extend(data))).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert_eq!(seen, [b"kept"]);
    }
}
