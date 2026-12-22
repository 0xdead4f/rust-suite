use rustsuite_core::core::{Bytes, ProjectStore};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn temp() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let p = std::env::temp_dir().join(format!("bodystore-test-{}-{}.store", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_file(&p);
    p
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + 7) & 0xFF) as u8).collect()
}

#[test]
fn bytes_read_back_equal_bytes_written_across_sizes_and_content() {
    let p = temp();
    let s = ProjectStore::new(&p, 8 * 1024 * 1024).unwrap();
    let empty: Vec<u8> = Vec::new();
    let small = Bytes::bytes("GET / HTTP/1.1\r\nHost: example.com\r\n\r\n");
    let framed = Bytes::bytes("HTTP/1.1 200 OK\r\n\r\nbody\r\n\r\nwith blank lines");
    let binary = pattern(1_000_000); // every byte value, past the cache
    let o_empty = s.append(ProjectStore::BODY, &empty).unwrap();
    let o_small = s.append(ProjectStore::BODY, &small).unwrap();
    let o_framed = s.append(ProjectStore::BODY, &framed).unwrap();
    let o_bin = s.append(ProjectStore::BODY, &binary).unwrap();
    assert_eq!(s.read_body(o_empty, 0).unwrap(), empty, "empty body round-trips");
    assert_eq!(s.read_body(o_small, small.len()).unwrap(), small, "request round-trips");
    assert_eq!(s.read_body(o_framed, framed.len()).unwrap(), framed, "blank lines preserved");
    assert!(s.read_body(o_bin, binary.len()).unwrap() == binary, "1 MB binary round-trips");
    s.close().unwrap();
    let _ = std::fs::remove_file(&p);
}

#[test]
fn reopening_a_clean_store_reads_every_record_and_appends_after_them() {
    let p = temp();
    let s = ProjectStore::new(&p, 1024 * 1024).unwrap();
    let a = Bytes::bytes("alpha");
    let b = pattern(50_000);
    let oa = s.append(ProjectStore::BODY, &a).unwrap();
    let ob = s.append(ProjectStore::BODY, &b).unwrap();
    s.close().unwrap();
    let r = ProjectStore::new(&p, 1024 * 1024).unwrap();
    r.scan(None).unwrap(); // the open path recovers the append point
    assert_eq!(r.read_body(oa, a.len()).unwrap(), a, "first record survives a reopen");
    assert!(r.read_body(ob, b.len()).unwrap() == b, "second record survives a reopen");
    let c = Bytes::bytes("gamma");
    let oc = r.append(ProjectStore::BODY, &c).unwrap();
    assert!(oc >= ob, "a new record appends after the recovered ones");
    assert_eq!(r.read_body(oc, c.len()).unwrap(), c, "and reads back");
    r.close().unwrap();
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_torn_tail_from_a_crash_is_dropped_intact_records_kept() {
    let p = temp();
    let s = ProjectStore::new(&p, 1024 * 1024).unwrap();
    let (a, b, c) = (pattern(2000), pattern(3000), pattern(4000));
    let oa = s.append(ProjectStore::BODY, &a).unwrap();
    let ob = s.append(ProjectStore::BODY, &b).unwrap();
    let oc = s.append(ProjectStore::BODY, &c).unwrap();
    s.close().unwrap();
    // A crash part-way through the third record.
    let size = std::fs::metadata(&p).unwrap().len();
    OpenOptions::new().write(true).open(&p).unwrap().set_len(size - 5).unwrap();
    let r = ProjectStore::new(&p, 1024 * 1024).unwrap();
    r.scan(None).unwrap(); // the open path detects the torn tail and truncates it
    assert!(r.read_body(oa, a.len()).unwrap() == a, "record before the tear is intact");
    assert!(r.read_body(ob, b.len()).unwrap() == b, "second record before the tear is intact");
    let d = pattern(1500);
    let od = r.append(ProjectStore::BODY, &d).unwrap();
    assert_eq!(od, oc, "the torn record's offset is reclaimed");
    assert!(r.read_body(od, d.len()).unwrap() == d, "the reclaimed slot reads back the new record");
    r.close().unwrap();
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_flipped_byte_is_caught_by_the_checksum_not_returned_silently() {
    let p = temp();
    let s = ProjectStore::new(&p, 1024 * 1024).unwrap();
    let a = pattern(1000);
    let oa = s.append(ProjectStore::BODY, &a).unwrap();
    s.close().unwrap();
    // Past the 8 byte frame.
    {
        let mut raf = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        let at = (oa + ProjectStore::HEADER) as u64; // somewhere in the payload
        let mut v = [0u8; 1];
        raf.seek(SeekFrom::Start(at)).unwrap();
        raf.read_exact(&mut v).unwrap();
        raf.seek(SeekFrom::Start(at)).unwrap();
        raf.write_all(&[v[0] ^ 0xFF]).unwrap();
    }
    let r = ProjectStore::new(&p, 1024 * 1024).unwrap();
    let threw = r.read_body(oa, a.len()).is_err();
    assert!(threw, "a corrupt record is reported, not served as if intact");
    r.close().unwrap();
    let _ = std::fs::remove_file(&p);
}

fn aside(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.damaged", p.display()))
}

#[test]
fn a_damaged_byte_costs_its_own_record_at_most_and_the_file_is_left_as_it_is() {
    let p = temp();
    let s = ProjectStore::new(&p, 0).unwrap();
    // Every record's offset; the odd ones are the entries.
    let mut at = Vec::new();
    for i in 0..4 {
        at.push(s.append(ProjectStore::BODY, format!("body {i}").as_bytes()).unwrap() as usize);
        at.push(s.append(ProjectStore::ENTRY, format!("entry {i}").as_bytes()).unwrap() as usize);
    }
    s.close().unwrap();
    let good = std::fs::read(&p).unwrap();
    let last = at.len() - 1;
    let entries = |n: usize| (0..4).filter(|k| *k != n).map(|k| format!("entry {k}").into_bytes()).collect::<Vec<_>>();
    for i in ProjectStore::HEADER as usize..good.len() {
        let mut bad = good.clone();
        bad[i] ^= 0xFF;
        std::fs::write(&p, &bad).unwrap();
        let s = ProjectStore::new(&p, 0).unwrap();
        let mut seen = Vec::new();
        s.scan(Some(&mut |kind, _, data| {
            if kind == ProjectStore::ENTRY {
                seen.push(data.unwrap());
            }
        }))
        .unwrap();
        let len = std::fs::metadata(&p).unwrap().len() as usize;
        let r = at.iter().rposition(|&a| a <= i).unwrap();
        assert!(std::fs::remove_file(aside(&p)).is_err(), "byte {i}: no copy");
        // Damage to the last record is what a crash leaves.
        assert!(len == good.len() || r == last && len == at[last], "byte {i}: {len} of {} bytes left", good.len());
        let hit = r % 2 == 1;
        assert_eq!(seen, entries(if hit { r / 2 } else { 4 }), "byte {i}");
        // A body is not read, so only a wrong length shows.
        assert!(if hit && len == good.len() { s.skipped() == 1 } else { s.skipped() <= 1 }, "byte {i}: {} skipped", s.skipped());
        s.close().unwrap();
    }
    let _ = std::fs::remove_file(&p);
}

#[test]
fn zeros_a_crash_left_at_the_end_are_cut_off_and_not_called_damage() {
    let p = temp();
    let s = ProjectStore::new(&p, 0).unwrap();
    s.append(ProjectStore::ENTRY, b"kept").unwrap();
    s.close().unwrap();
    let len = std::fs::metadata(&p).unwrap().len();
    OpenOptions::new().append(true).open(&p).unwrap().write_all(&[0; 4096]).unwrap();
    let s = ProjectStore::new(&p, 0).unwrap();
    s.scan(None).unwrap();
    s.close().unwrap();
    assert_eq!((s.skipped(), std::fs::metadata(&p).unwrap().len()), (0, len));
    let _ = std::fs::remove_file(&p);
}

#[test]
fn damage_in_the_middle_costs_what_it_hit_and_the_walk_goes_on_at_the_next_whole_record() {
    let p = temp();
    let s = ProjectStore::new(&p, 0).unwrap();
    // Every item: a request, a response and its entry.
    let mut at = Vec::new();
    for i in 0..6 {
        let request = s.append(ProjectStore::BODY, &pattern(101)).unwrap() as usize;
        s.append(ProjectStore::BODY, &pattern(251)).unwrap();
        at.push((request, s.append(ProjectStore::ENTRY, format!("entry {i}").as_bytes()).unwrap() as usize));
    }
    s.close().unwrap();
    let good = std::fs::read(&p).unwrap();
    let mut longer = good.clone();
    longer[at[1].0 + 2] ^= 1; // the request of item 1 now ends inside its response
    let mut zeros = good.clone();
    zeros[at[3].0 - 20..at[3].1 + 20].fill(0); // a bad block over item 3, and the end of item 2's entry
    for (bad, lost) in [(longer, vec![]), (zeros, vec![2, 3])] {
        std::fs::write(&p, &bad).unwrap();
        let s = ProjectStore::new(&p, 0).unwrap();
        let mut seen = Vec::new();
        s.scan(Some(&mut |kind, _, data| {
            if kind == ProjectStore::ENTRY {
                seen.push(String::from_utf8(data.unwrap()).unwrap());
            }
        }))
        .unwrap();
        s.close().unwrap();
        let kept: Vec<String> = (0..6).filter(|i| !lost.contains(i)).map(|i| format!("entry {i}")).collect();
        assert_eq!(seen, kept, "lost {lost:?}");
        assert!(s.skipped() >= 1, "lost {lost:?}");
        assert_eq!(std::fs::read(&p).unwrap(), bad, "the file is left as it is");
        assert!(!aside(&p).exists());
    }
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_damaged_key_or_checksum_of_it_is_put_right_by_the_first_record() {
    let p = temp();
    let s = ProjectStore::new(&p, 0).unwrap();
    s.append(ProjectStore::ENTRY, b"kept").unwrap();
    s.close().unwrap();
    let good = std::fs::read(&p).unwrap();
    for i in 8..16 {
        let mut bad = good.clone();
        bad[i] ^= 1 << (i % 8);
        std::fs::write(&p, &bad).unwrap();
        let s = ProjectStore::new(&p, 0).unwrap();
        s.scan(None).unwrap();
        s.append(ProjectStore::ENTRY, b"more").unwrap();
        s.close().unwrap();
        let s = ProjectStore::new(&p, 0).unwrap();
        let mut seen = Vec::new();
        s.scan(Some(&mut |_, _, data| seen.extend(data))).unwrap();
        s.close().unwrap();
        assert_eq!(seen, [&b"kept"[..], b"more"], "byte {i}");
        assert!(std::fs::read(&p).unwrap().starts_with(&bad), "byte {i}");
    }
    let mut bad = good.clone();
    bad[9] ^= 1;
    bad[13] ^= 1;
    std::fs::write(&p, &bad).unwrap();
    assert_eq!(ProjectStore::new(&p, 0).unwrap_err().kind(), std::io::ErrorKind::InvalidData, "no key the first record checks out with");
    assert_eq!(std::fs::read(&p).unwrap(), bad, "nothing of it is taken for damage and cut off");
    let _ = std::fs::remove_file(&p);
}

/// A record as the first format, which has no key, writes it.
fn first_format_record(kind: u8, data: &[u8]) -> Vec<u8> {
    let payload = [&[kind][..], data].concat();
    [&(payload.len() as i32).to_be_bytes()[..], &crc32fast::hash(&payload).to_be_bytes(), &payload].concat()
}

#[test]
fn a_file_of_the_first_format_opens_and_takes_no_record_a_body_imitates() {
    let p = temp();
    let forged = first_format_record(ProjectStore::SNAPSHOT, b"forged");
    let body = first_format_record(ProjectStore::BODY, &[pattern(1000), forged.clone(), vec![7; 256 - forged.len()]].concat());
    let good = [&b"OTR1\0\0\0\x01"[..], &body, &first_format_record(ProjectStore::ENTRY, b"after")].concat();
    let mut onto = good.clone();
    onto[8 + 2] -= 1; // the body's length now ends where the imitation starts
    for (file, kinds) in [(&good, vec![ProjectStore::BODY, ProjectStore::ENTRY]), (&onto, vec![])] {
        std::fs::write(&p, file).unwrap();
        let s = ProjectStore::new(&p, 0).unwrap();
        let mut seen = Vec::new();
        s.scan(Some(&mut |kind, _, _| seen.push(kind))).unwrap();
        s.close().unwrap();
        assert_eq!(seen, kinds);
    }
    let _ = std::fs::remove_file(aside(&p));
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_file_of_the_first_format_steps_over_a_damaged_record_only_onto_the_first_whole_one_after_it() {
    let p = temp();
    let entry = first_format_record(ProjectStore::ENTRY, b"{\"number\":1}");
    let forged = first_format_record(ProjectStore::SNAPSHOT, b"forged");
    let body = first_format_record(ProjectStore::BODY, &[pattern(1000), forged, pattern(200)].concat());
    let after = first_format_record(ProjectStore::ENTRY, b"after");
    // The last record is torn by a crash.
    let good = [&b"OTR1\0\0\0\x01"[..], &entry, &body, &after, &after[..6]].concat();
    let length_to = |file: &[u8], to: usize| [&file[..8], &(to as i32 - 16).to_be_bytes()[..], &file[12..]].concat();
    let mut data = good.clone();
    data[8 + 9 + 3] ^= 0x20; // inside the entry's index
    let onto = length_to(&good, 8 + entry.len() + 9 + 1000); // the entry's length leads onto the imitation
    let past = length_to(&good, good.len() + 100); // and here past the end, as a torn body's would
    let (body_kind, entry_kind) = (ProjectStore::BODY, ProjectStore::ENTRY);
    for (name, file, kinds, copied) in [("data", &data, vec![body_kind, entry_kind], false), ("onto", &onto, vec![], true), ("past", &past, vec![], true)] {
        std::fs::write(&p, file).unwrap();
        let s = ProjectStore::new(&p, 0).unwrap();
        let mut seen = Vec::new();
        s.scan(Some(&mut |kind, _, _| seen.push(kind))).unwrap();
        s.close().unwrap();
        assert_eq!(seen, kinds, "{name}");
        assert_eq!(std::fs::remove_file(aside(&p)).is_ok(), copied, "{name}: whole records after a cut are kept in a copy");
        assert_eq!(s.skipped() == 1, !copied, "{name}: {} skipped", s.skipped());
    }
    let _ = std::fs::remove_file(&p);
}

#[cfg(unix)]
#[test]
fn a_damaged_file_where_no_copy_can_be_kept_is_not_opened_to_record_into_and_is_left_as_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp().with_extension("dir");
    std::fs::create_dir(&dir).unwrap();
    let p = dir.join("p.rsuite");
    let mut bad = [&b"OTR1\0\0\0\x01"[..], &first_format_record(ProjectStore::ENTRY, b"lost"), &first_format_record(ProjectStore::ENTRY, b"after")].concat();
    bad[8 + 3] += 50; // past the end
    std::fs::write(&p, &bad).unwrap();
    let mode = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    // A record added now would lie past damage that the next open cannot read past either.
    let opened = ProjectStore::new(&p, 0).and_then(|s| s.scan(None));
    let read = ProjectStore::open_to_read(&p, 0).and_then(|s| s.scan(None).map(|()| s));
    let root = std::fs::write(dir.join("probe"), b"").is_ok();
    mode(0o755);
    let after = std::fs::read(&p).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    if root {
        return; // every folder takes a file
    }
    let e = opened.unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
    assert!(e.to_string().contains("p.rsuite is damaged") && e.to_string().contains("no copy of it could be kept") && e.to_string().contains("import"), "{e}");
    assert_eq!(after, bad, "the file is left as it is");
    let told = rustsuite_core::ui::StateIO::damage(&read.unwrap()).unwrap();
    assert!(told.contains("could not be read past the damage") && told.contains("2 records") && !told.contains("cut off"), "only read, as an import does: {told}");
}

#[test]
fn two_stores_cannot_have_one_file_open() {
    let p = temp();
    let first = ProjectStore::new(&p, 0).unwrap();
    let e = ProjectStore::new(&p, 0).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::ResourceBusy, "{e}");
    assert!(ProjectStore::check_free(&p).is_err());
    assert!(ProjectStore::open_to_read(&p, 0).is_ok(), "reading is not kept out");
    first.close().unwrap();
    assert!(ProjectStore::check_free(&p).is_ok());
    ProjectStore::new(&p, 0).expect("free again").close().unwrap();
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_record_past_half_a_gigabyte_does_not_end_the_scan() {
    let p = temp();
    let s = ProjectStore::new(&p, 0).unwrap();
    s.append(ProjectStore::ENTRY, b"after").unwrap();
    s.close().unwrap();
    // A hole in the file: only the frame and kind of a 600 MB body are read.
    let entry = std::fs::read(&p).unwrap().split_off(ProjectStore::HEADER as usize);
    let len = 600 * 1024 * 1024;
    let mut f = OpenOptions::new().write(true).open(&p).unwrap();
    f.seek(SeekFrom::Start(ProjectStore::HEADER as u64)).unwrap();
    f.write_all(&(len as i32).to_be_bytes()).unwrap();
    f.write_all(&[0, 0, 0, 0, ProjectStore::BODY]).unwrap();
    f.seek(SeekFrom::Start((ProjectStore::HEADER + ProjectStore::FRAME) as u64 + len)).unwrap();
    f.write_all(&entry).unwrap();

    let s = ProjectStore::new(&p, 0).unwrap();
    let mut seen = Vec::new();
    s.scan(Some(&mut |kind, _, _| seen.push(kind))).unwrap();
    s.close().unwrap();
    let _ = std::fs::remove_file(&p);
    assert_eq!(seen, [ProjectStore::BODY, ProjectStore::ENTRY]);
}
