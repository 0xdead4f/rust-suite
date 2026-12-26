//! The files of a site that is a Git working copy, from its `.git/index`; and what the readers of files share.

use super::Page;
use crate::crawler::Lead;
use crate::crawler::address::from_name;

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if !page.exchange.path().ends_with("/.git/index") {
        return false;
    }
    let response = page.exchange.unpacked();
    let Some(entries) = response.body().strip_prefix(b"DIRC") else { return false };
    let mut urls = Vec::new();
    // What does not hold together ends the list, and the names before it count.
    let _ = read_index(entries, |name| urls.extend((!name.is_empty()).then(|| format!("../{}", from_name(name)))));
    page.add(&urls, page.url(), leads);
    true
}

/// Calls `each` with the name of every file in an index, of which `index` is what follows the signature.
fn read_index(index: &[u8], mut each: impl FnMut(&str)) -> Option<()> {
    let mut reader = Reader(index);
    let version = reader.u32()?;
    let count = reader.u32()?;
    if !(2..=4).contains(&version) {
        return None;
    }
    // From version 4 on a name takes over the start of the one before it, so that a small file could unfold to a huge one.
    let mut allowed = index.len().saturating_mul(8);
    let mut name = Vec::new();
    for _ in 0..count {
        let start = reader.0.len();
        // The state of the file on disk, and its hash.
        reader.take(40 + 20)?;
        let flags = u16::from_be_bytes(reader.array()?);
        if flags & 0x4000 != 0 {
            if version == 2 {
                return None;
            }
            reader.take(2)?;
        }
        let kept = if version == 4 { name.len().checked_sub(cut(&mut reader)?)? } else { 0 };
        name.truncate(kept);
        name.extend_from_slice(reader.take(memchr::memchr(0, reader.0)?)?);
        // The zero after the name, and up to version 3 as many as make the length of the entry a multiple of 8.
        let read = start - reader.0.len();
        reader.take(if version == 4 { 1 } else { 8 - read % 8 })?;
        allowed = allowed.checked_sub(name.len())?;
        each(&String::from_utf8_lossy(&name));
    }
    Some(())
}

/// How many bytes a name leaves out at the end of the one before it: 7 bits in each byte, the last without the highest one. A
/// byte that is not the last also counts 1, so that no number can be written in two ways.
fn cut(reader: &mut Reader) -> Option<usize> {
    let mut value = 0usize;
    loop {
        let [byte] = reader.array()?;
        value = value.checked_mul(128)?.checked_add(usize::from(byte & 0x7f))?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        value = value.checked_add(1)?;
    }
}

/// Bytes that are read from the front. `None` once there are fewer than asked for.
pub(super) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, size: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(taken)
    }

    pub fn array<const SIZE: usize>(&mut self) -> Option<[u8; SIZE]> {
        self.take(SIZE)?.try_into().ok()
    }

    /// The highest byte first.
    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }
}

#[cfg(test)]
pub(super) mod testing {
    use super::super::Parser;
    use super::*;
    use crate::core::{HttpMessage, HttpService};
    use crate::crawler::CrawlOptions;
    use crate::scanner::Exchange;

    /// What `parse` says and finds at `path` of `https://example.com`. The addresses are without the site.
    pub fn found(parse: Parser, path: &str, response_head: &str, body: &[u8]) -> (bool, Vec<String>) {
        let request = HttpMessage::new(format!("GET {path} HTTP/1.1\r\n\r\n").into_bytes());
        let response = HttpMessage::new([format!("HTTP/1.1 {response_head}\r\n\r\n").as_bytes(), body].concat());
        let exchange = Exchange::new(HttpService::new("example.com", 443, true), request, response);
        let mut leads = Vec::new();
        let consumed = parse(&Page::new(&exchange, &CrawlOptions::default()), false, &mut leads);
        (consumed, leads.into_iter().map(|lead| lead.url.strip_prefix("https://example.com").map_or(lead.url.clone(), String::from)).collect())
    }

    /// Reads every start of `body`, and `body` with each byte in turn set to 0, 0x7f and 0xff. Nothing may panic.
    pub fn damage(parse: Parser, path: &str, body: &[u8]) {
        for at in 0..body.len() {
            found(parse, path, "200 OK", &body[..at]);
            for byte in [0, 0x7f, 0xff] {
                let mut damaged = body.to_vec();
                damaged[at] = byte;
                found(parse, path, "200 OK", &damaged);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{damage, found};
    use super::*;

    const PATH: &str = "/a/.git/index";

    /// An index with these entries: whether one has the extended flags, how many bytes of the name before it do not count, and what
    /// follows them. A name before version 4 is given whole.
    fn index(version: u32, entries: &[(bool, &[u8], &str)]) -> Vec<u8> {
        let mut index = [&b"DIRC"[..], &version.to_be_bytes(), &(entries.len() as u32).to_be_bytes()].concat();
        for (extended, cut, name) in entries {
            let start = index.len();
            index.extend([7; 60]);
            index.extend((if *extended { 0x4000 } else { 0 } | name.len().min(0xfff) as u16).to_be_bytes());
            index.extend([1, 1].iter().take(if *extended { 2 } else { 0 }));
            index.extend(*cut);
            index.extend(name.as_bytes());
            index.push(0);
            while version < 4 && (index.len() - start) % 8 != 0 {
                index.push(0);
            }
        }
        // An extension and the checksum.
        index.extend(b"TREE\0\0\0\x01a01234567890123456789");
        index
    }

    #[test]
    fn a_git_index_leads_to_its_files() {
        let plain: [(bool, &[u8], &str); 4] = [(false, &[], "a.php"), (false, &[], "é/b c"), (false, &[], "12345678"), (false, &[], "d")];
        let names = ["/a/a.php", "/a/%C3%A9/b%20c", "/a/12345678", "/a/d"];
        let long = "x".repeat(200) + &"/y".repeat(2_000);
        for (index, expected) in [
            (index(2, &plain), &names[..]),
            (index(3, &plain), &names),
            (index(3, &[(true, &[], "a.php"), plain[1], (true, &[], "12345678"), plain[3]]), &names),
            // Version 2 has no extended flags.
            (index(2, &[plain[0], (true, &[], "b"), plain[3]]), &names[..1]),
            (index(1, &plain), &[]),
            (index(5, &plain), &[]),
            (
                index(4, &[(false, &[0], "lib/a.php"), (true, &[5], "bc.php"), (false, &[0], "5"), (false, &[11], "z")]),
                &["/a/lib/a.php", "/a/lib/bc.php", "/a/lib/bc.php5", "/a/z"],
            ),
            // 0x80 0x00 is 128.
            (index(4, &[(false, &[0], &long[..200]), (false, &[0x80, 0], "/a"), (false, &[75], "")]), &[&format!("/a/{}", &long[..200]), &format!("/a/{}/a", &long[..72])]),
            // One that cuts more than there is.
            (index(4, &[(false, &[0], "a"), (false, &[2], "b")]), &["/a/a"]),
            // Longer than its flags can say.
            (index(2, &[(false, &[], &long), plain[3]]), &[&format!("/a/{long}"), "/a/d"]),
            (index(2, &[(false, &[], "a#b?c%")]), &["/a/a%23b%3Fc%25"]),
            (index(2, &[(false, &[], "../../../etc/passwd"), (false, &[], "")]), &["/etc/passwd"]),
        ] {
            assert_eq!(found(parse, PATH, "200 OK", &index), (true, expected.iter().map(|url| url.to_string()).collect()));
        }
        let index = index(2, &plain);
        assert_eq!(found(parse, "/.git/index", "200 OK", &index).1[0], "/a.php");
        assert_eq!(found(parse, "/a/index", "200 OK", &index), (false, Vec::new()));
        assert_eq!(found(parse, PATH, "404 Not Found", b"<html>"), (false, Vec::new()));
        // The names before the place where it breaks off.
        assert_eq!(found(parse, PATH, "200 OK", &index[..200]).1, names[..2]);
    }

    #[test]
    fn a_hostile_git_index_does_no_harm() {
        damage(parse, PATH, &index(3, &[(true, &[], "a.php"), (false, &[], "b")]));
        damage(parse, PATH, &index(4, &[(true, &[0], "a.php"), (false, &[0x80, 0], "b"), (false, &[1], "c")]));
        // One long name that many take over.
        let long = "x".repeat(10_000);
        let bomb: Vec<(bool, &[u8], &str)> = std::iter::once((false, &[0][..], long.as_str())).chain((0..3_000).map(|_| (false, &[0][..], "y"))).collect();
        let bomb = index(4, &bomb);
        let read = found(parse, PATH, "200 OK", &bomb).1;
        assert!(read.len() > 1 && read.iter().map(String::len).sum::<usize>() < 9 * bomb.len());
    }
}
