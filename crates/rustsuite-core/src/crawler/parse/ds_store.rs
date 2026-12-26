//! The files of a folder that Finder kept a `.DS_Store` in.

use std::collections::HashSet;

use super::Page;
use super::git::Reader;
use crate::crawler::Lead;
use crate::crawler::address::from_name;

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if !page.exchange.path().ends_with(".DS_Store") || page.exchange.status() != 200 {
        return false;
    }
    let Some(names) = file_names(page.exchange.unpacked().body()) else { return false };
    // So that a colon in a name does not make a scheme of what is before it.
    page.add(names.iter().map(|name| format!("./{}", from_name(name))), page.url(), leads);
    true
}

/// Every name once. `None` for a file that is no store.
///
/// A store is divided into blocks. One of them lists where the others are, and for each tree in the store the block that says
/// which block its root is in.
fn file_names(store: &[u8]) -> Option<Vec<String>> {
    let mut reader = Reader(store.strip_prefix(b"\0\0\0\x01Bud1")?);
    // Every place but this one has the length of the block in its lowest five bits.
    let block_at = |place: usize| store.get(place.checked_add(4)?..);
    let mut list = Reader(block_at(usize::try_from(reader.u32()?).ok()?)?);
    let count = usize::try_from(list.u32()?).ok()?;
    list.take(4)?;
    // The list has room for 256 of them, or for a multiple.
    let (places, _) = list.take(count.max(1).checked_next_multiple_of(256)?.checked_mul(4)?)?.as_chunks::<4>();
    let block = |id: u32| {
        let place = u32::from_be_bytes(*places.get(usize::try_from(id).ok()?)?);
        let from = block_at(usize::try_from(place & !0x1f).ok()?)?;
        Some(Reader(&from[..from.len().min(1 << (place & 0x1f))]))
    };

    let mut blocks = Vec::new();
    for _ in 0..list.u32()? {
        let [length] = list.array()?;
        list.take(length.into())?;
        blocks.extend(block(list.u32()?).and_then(|mut tree| tree.u32()));
    }
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    // Blocks do not overlap, so no more is read than there is, unless they go round in a circle.
    let mut left = store.len();
    while let Some(id) = blocks.pop() {
        let Some(mut reader) = block(id) else { continue };
        let size = reader.0.len();
        // Where a block breaks off, the names before it count.
        let _ = read_block(&mut reader, &mut blocks, |name| {
            if seen.insert(name.clone()) {
                names.push(name);
            }
        });
        // At least one byte, for a block that is empty.
        let Some(rest) = left.checked_sub((size - reader.0.len()).max(1)) else { break };
        left = rest;
    }
    Some(names)
}

/// Calls `each` with the name of every record in a block of a tree, and adds the blocks under it to `blocks`. A file has a record
/// for each thing that is known about it.
fn read_block(reader: &mut Reader, blocks: &mut Vec<u32>, mut each: impl FnMut(String)) -> Option<()> {
    let last = reader.u32()?;
    blocks.extend((last != 0).then_some(last));
    for _ in 0..reader.u32()? {
        if last != 0 {
            blocks.push(reader.u32()?);
        }
        let name = text(reader)?;
        each(String::from_utf16_lossy(&name.as_chunks::<2>().0.iter().map(|unit| u16::from_be_bytes(*unit)).collect::<Vec<_>>()));
        // What the record is about.
        reader.take(4)?;
        match &reader.array()? {
            b"bool" => reader.take(1)?,
            b"long" | b"shor" | b"type" => reader.take(4)?,
            b"comp" | b"dutc" => reader.take(8)?,
            b"ustr" => text(reader)?,
            b"blob" => {
                let size = reader.u32()?.try_into().ok()?;
                reader.take(size)?
            }
            _ => return None,
        };
    }
    Some(())
}

/// Text in UTF-16, after the number of its units.
fn text<'a>(reader: &mut Reader<'a>) -> Option<&'a [u8]> {
    let units = usize::try_from(reader.u32()?).ok()?;
    reader.take(units.checked_mul(2)?)
}

#[cfg(test)]
mod tests {
    use super::super::git::testing::{damage, found};
    use super::*;

    const PATH: &str = "/.DS_Store";

    fn utf16(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let bytes = units.iter().flat_map(|unit| unit.to_be_bytes());
        (units.len() as u32).to_be_bytes().into_iter().chain(bytes).collect()
    }

    /// A block with these records: the block under each, the name, what it is about with the type, and the value.
    fn node(last: u32, records: &[(u32, &str, &str, &[u8])]) -> Vec<u8> {
        let mut node = [last.to_be_bytes(), (records.len() as u32).to_be_bytes()].concat();
        for (under, name, kind, value) in records {
            node.extend(under.to_be_bytes().iter().take(if last == 0 { 0 } else { 4 }));
            node.extend([&utf16(name), kind.as_bytes(), value].concat());
        }
        node
    }

    /// A store with a tree whose root is the first of `nodes`, which are the blocks from 2 on. Each has 256 bytes.
    fn store(nodes: &[Vec<u8>]) -> Vec<u8> {
        let count = nodes.len() as u32 + 2;
        let mut store = b"\0\0\0\x01Bud1\0\0\x08\0\0\0\x08\0\0\0\x08\0".to_vec();
        store.resize(0x804, 0);
        store.extend([count, 0, 0x80b].map(u32::to_be_bytes).concat());
        store.extend((1..256).flat_map(|id: u32| if id < count { (0x1000 + (id - 1) * 256) | 8 } else { 0 }.to_be_bytes()));
        store.extend(b"\0\0\0\x01\x04DSDB\0\0\0\x01");
        for (i, block) in std::iter::once(&2u32.to_be_bytes().to_vec()).chain(nodes).enumerate() {
            store.resize(0x1004 + i * 256, 0);
            store.extend(block);
        }
        store
    }

    #[test]
    fn a_store_leads_to_the_files_of_its_folder() {
        let blob = |size: usize| [&(size as u32).to_be_bytes()[..], &vec![b'b'; size]].concat();
        let one =
            store(&[node(0, &[(0, "code", "bwspblob", &blob(20)), (0, "code", "dsclbool", &[1]), (0, "code", "lsvCblob", &blob(9)), (0, "code", "vSrnlong", &[0, 0, 0, 1])])]);
        let of = |name| [(0, name, "lg1Scomp", &[0; 8][..]), (0, name, "moDDdutc", &[0; 8])];
        let four = [node(0, &[of(".settings"), of("libs")].concat()), node(0, &[of("res"), of("src")].concat())];
        let tree = [node(3, &[(4, "k", "ph1Scomp", &[0; 8]), (5, "s", "Iloctype", b"icnv")]), four[0].clone(), four[1].clone(), node(0, &[(0, "é b:#?", "cmmtustr", &utf16("a"))])];
        let four = node(0, &[of(".settings"), of("libs"), of("res"), of("src")].concat());
        for (path, status, body, expected) in [
            (PATH, "200 Ok", one.clone(), Some(&["/code"][..])),
            (PATH, "200 Ok", store(&[four]), Some(&["/.settings", "/libs", "/res", "/src"])),
            (PATH, "200 Ok", b"foo bar".to_vec(), None),
            (PATH, "200 Ok", vec![0; 4], None),
            (PATH, "200 Ok", Vec::new(), None),
            (PATH, "404 Not Found", one.clone(), None),
            (PATH, "500 Internal Server Error", one.clone(), None),
            // Beside ZAP's cases.
            ("/", "200 Ok", one.clone(), None),
            ("/a/b.DS_Store?c", "200 Ok", one, Some(&["/a/code"])),
            (PATH, "200 Ok", store(&tree), Some(&["/k", "/s", "/%C3%A9%20b:%23%3F", "/res", "/src", "/.settings", "/libs"])),
            (PATH, "200 Ok", store(&[node(0, &[(0, "a", "xxxxwhat", &[]), (0, "b", "vSrnlong", &[0; 4])])]), Some(&["/a"])),
        ] {
            let expected = (expected.is_some(), expected.unwrap_or_default().iter().map(|url| url.to_string()).collect());
            assert_eq!(found(parse, path, status, &body), expected, "{path} {status}");
        }
    }

    #[test]
    fn a_hostile_store_does_no_harm() {
        // Two blocks under each other.
        let circle = store(&[node(3, &[(3, "a", "vSrnlong", &[0; 4])]), node(2, &[(2, "b", "vSrnlong", &[0; 4])])]);
        assert_eq!(found(parse, PATH, "200 OK", &circle), (true, vec!["/a".into(), "/b".into()]));
        let store = store(&[node(3, &[(3, "a", "bwspblob", &[0, 0, 0, 1, 9])]), node(0, &[(0, "b", "cmmtustr", &utf16("c"))])]);
        damage(parse, PATH, &store);
    }
}
