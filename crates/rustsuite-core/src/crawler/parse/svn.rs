//! The files of a site that is a Subversion working copy, from its `.svn/entries` or `.svn/wc.db`, and a small reader of SQLite
//! files for the latter.

use std::sync::LazyLock;

use regex::Regex;

use super::Page;
use super::git::Reader;
use super::sitemap::read_xml;
use crate::crawler::Lead;
use crate::crawler::address::from_name;

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    let path = page.exchange.path();
    if !path.ends_with("/.svn/entries") && !path.ends_with("/.svn/wc.db") {
        return false;
    }
    let response = page.exchange.unpacked();
    let body = response.body();
    let urls = if body.starts_with(b"SQLite format ") { from_database(body).unwrap_or_default() } else { from_entries(page.exchange.body()) };
    page.add(&urls, page.url(), leads);
    true
}

/// An `entries` file: XML up to Subversion 1.3, and up to 1.6 lines of text.
fn from_entries(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let original = |name: &str| Some(format!("text-base/{}.svn-base", from_name(name)));
    if text.contains("<wc-entries") {
        let read = read_xml(text, |open| {
            let Some(entry) = open.last().filter(|e| e.name == "entry") else { return };
            let [name, kind, url, origin] = ["name", "kind", "url", "copyfrom-url"].map(|name| entry.attribute(name).unwrap_or_default());
            add_entry(&mut urls, &name, &kind, "entries", original(&name));
            // The folder itself.
            if name.is_empty() && kind == "dir" && is_http(&url) {
                urls.push(format!("{url}/"));
            }
            if is_http(&origin) {
                urls.push(origin.into_owned());
            }
        });
        return if read.is_some() { urls } else { Vec::new() };
    }
    let mut before = "";
    for line in text.lines() {
        // The kind of an entry comes after its name.
        if matches!(line, "file" | "dir") {
            add_entry(&mut urls, before, line, "entries", original(before));
        } else if is_http(line) {
            urls.push(format!("{line}/"));
        }
        before = line;
    }
    urls
}

/// A `wc.db`, which Subversion has from 1.7 on. `None` for one of a version whose tables are not known.
fn from_database(data: &[u8]) -> Option<Vec<String>> {
    let version = u32::from_be_bytes(*data.get(60..)?.first_chunk()?);
    if !(29..=31).contains(&version) {
        return None;
    }
    let mut database = Database::open(data)?;
    let schema = database.rows(1);
    let mut urls = Vec::new();
    for [kind, name, checksum] in database.table(&schema, "nodes", ["kind", "local_relpath", "checksum"]).unwrap_or_default() {
        // The copy of a file is named by its hash, which follows `$sha1$`.
        let hash = checksum.as_deref().and_then(|sum| sum.get(6..));
        let original = hash.and_then(|hash| Some(format!("pristine/{}/{hash}.svn-base", hash.get(..2)?)));
        add_entry(&mut urls, &name.unwrap_or_default(), &kind.unwrap_or_default(), "wc.db", original);
    }
    let repositories = database.table(&schema, "repository", ["root"]).unwrap_or_default();
    urls.extend(repositories.into_iter().flatten().flatten().filter(|root| is_http(root)).map(|root| format!("{root}/")));
    Some(urls)
}

/// Adds where the entry `name` is served, and with it the copy that Subversion keeps of a file, `original`, or what a folder has in
/// place of this `list`: the site may be made of several working copies.
fn add_entry(urls: &mut Vec<String>, name: &str, kind: &str, list: &str, original: Option<String>) {
    if name.is_empty() {
        return;
    }
    let name = from_name(name);
    if kind == "dir" {
        urls.extend([format!("../{name}/"), format!("../{name}/.svn/{list}")]);
    } else {
        urls.push(format!("../{name}"));
        urls.extend(original.filter(|_| kind == "file"));
    }
}

/// A repository may also be on the disk of the server, or need Subversion's own protocol.
fn is_http(url: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

/// A SQLite file, of which only tables are read.
struct Database<'a> {
    data: &'a [u8],
    page_size: usize,
    /// How much of a page SQLite uses.
    usable: usize,
    /// Whether each page was read. It is in one place of one tree, so none is read twice.
    read: Vec<bool>,
}

impl<'a> Database<'a> {
    fn open(data: &'a [u8]) -> Option<Self> {
        let [high, low, _, _, unused] = *data.get(16..)?.first_chunk()?;
        let page_size = match u16::from_be_bytes([high, low]) {
            1 => 65536,
            size => usize::from(size),
        };
        let usable = page_size.checked_sub(unused.into()).filter(|usable| *usable >= 480)?;
        Some(Database { data, page_size, usable, read: vec![false; data.len() / page_size] })
    }

    /// Pages count from 1.
    fn page(&mut self, number: u32) -> Option<&'a [u8]> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        if std::mem::replace(self.read.get_mut(index)?, true) {
            return None;
        }
        self.data.get(index * self.page_size..)?.get(..self.usable)
    }

    /// The rows in the tree that starts at page `root`, in their order. What is damaged is left out.
    fn rows(&mut self, root: u32) -> Vec<Vec<u8>> {
        let mut rows = Vec::new();
        let mut pages = vec![root];
        while let Some(number) = pages.pop() {
            if let Some(page) = self.page(number) {
                // The first page begins with the header of the file.
                let _ = self.read_page(page, if number == 1 { 100 } else { 0 }, &mut pages, &mut rows);
            }
        }
        rows
    }

    /// Adds the rows of a leaf to `rows`, or the pages under another page to `pages`, the first of them last.
    fn read_page(&mut self, page: &'a [u8], start: usize, pages: &mut Vec<u32>, rows: &mut Vec<Vec<u8>>) -> Option<()> {
        let mut header = Reader(page.get(start..)?);
        let [kind, _, _, high, low, _, _, _] = header.array()?;
        let last = match kind {
            5 => Some(header.u32()?),
            13 => None,
            _ => return None,
        };
        let count = usize::from(u16::from_be_bytes([high, low]));
        let (places, _) = header.take(count * 2)?.as_chunks::<2>();
        let cells = places.iter().filter_map(|at| page.get(usize::from(u16::from_be_bytes(*at))..)).map(Reader);
        if last.is_some() {
            pages.extend(last);
            pages.extend(cells.rev().filter_map(|mut cell| cell.u32()));
            return Some(());
        }
        // Cells do not overlap.
        let mut left = page.len();
        for mut cell in cells {
            let size = usize::try_from(varint(&mut cell)?).ok()?;
            // The number of the row.
            varint(&mut cell)?;
            let here = self.size_in_page(size);
            left = left.checked_sub(here)?;
            let mut row = cell.take(here)?.to_vec();
            // The rest of a long row is in a chain of pages.
            let mut next = if here < size { cell.u32()? } else { 0 };
            while row.len() < size {
                let Some((link, content)) = self.page(next).and_then(|page| page.split_first_chunk()) else { break };
                next = u32::from_be_bytes(*link);
                row.extend(content.iter().take(size - row.len()));
            }
            rows.push(row);
        }
        Some(())
    }

    /// How much of a row of `size` bytes is in the page of the tree.
    fn size_in_page(&self, size: usize) -> usize {
        let most = self.usable - 35;
        if size <= most {
            return size;
        }
        let least = (self.usable - 12) * 32 / 255 - 23;
        let filled = least + (size - least) % (self.usable - 4);
        if filled <= most { filled } else { least }
    }

    /// Of every row of the table `name` the text in `columns`. `schema` has the rows of the first tree, which say what tables
    /// there are: their kind, name, table, first page and SQL.
    fn table<const N: usize>(&mut self, schema: &[Vec<u8>], name: &str, columns: [&str; N]) -> Option<Vec<[Option<String>; N]>> {
        let table = schema.iter().find(|row| text(row, 0).as_deref() == Some("table") && text(row, 1).is_some_and(|n| n.eq_ignore_ascii_case(name)))?;
        let root = value(table, 3)?.1.iter().fold(0, |number, byte| number << 8 | u32::from(*byte));
        let sql = text(table, 4)?;
        let columns = columns.map(|column| column_index(&sql, column));
        Some(self.rows(root).iter().map(|row| columns.map(|at| text(row, at?))).collect())
    }
}

/// Which column of the table that `sql` creates is called `name`.
fn column_index(sql: &str, name: &str) -> Option<usize> {
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)/\*.*?(?:\*/|\z)|--[^\n]*").expect("static pattern"));
    let sql = COMMENT.replace_all(sql, " ");
    let mut depth = 0i64;
    let mut parts = sql.split_once('(')?.1.split(|c| {
        depth += i64::from(c == '(') - i64::from(c == ')');
        c == ',' && depth == 0
    });
    parts.position(|part| part.split_whitespace().next().is_some_and(|word| word.trim_matches(['"', '`', '[', ']']).eq_ignore_ascii_case(name)))
}

fn text(row: &[u8], column: usize) -> Option<String> {
    let (_, bytes) = value(row, column).filter(|(kind, _)| *kind >= 13 && kind % 2 == 1)?;
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// The value in a column of a row, and what kind it is. A row starts with the length of a list, itself included, of the kinds of
/// its values, which also say how long these are.
fn value(row: &[u8], column: usize) -> Option<(u64, &[u8])> {
    let mut kinds = Reader(row);
    let list = usize::try_from(varint(&mut kinds)?).ok()?;
    let mut kinds = Reader(row.get(row.len() - kinds.0.len()..list)?);
    let mut values = Reader(row.get(list..)?);
    for at in 0..=column {
        let kind = varint(&mut kinds)?;
        let size = match kind {
            0 | 8..=11 => 0,
            1..=4 => kind,
            5 => 6,
            6 | 7 => 8,
            _ => (kind - 12) / 2,
        };
        let value = values.take(usize::try_from(size).ok()?)?;
        if at == column {
            return Some((kind, value));
        }
    }
    None
}

/// A number with 7 bits in each byte, the last without the highest one; a ninth byte is the last, and has 8.
fn varint(reader: &mut Reader) -> Option<u64> {
    let mut value = 0;
    for _ in 0..8 {
        let [byte] = reader.array()?;
        value = value << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    let [byte] = reader.array()?;
    Some(value << 8 | u64::from(byte))
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    use super::super::git::testing::{damage, found};
    use super::*;

    const ENTRIES: &str = "/a/.svn/entries";
    const DATABASE: &str = "/a/.svn/wc.db";

    /// A database that `sqlite3` made, packed with gzip. It has pages of 512 bytes, so that a table has several; the SQL of
    /// `nodes`, which has comments, and one of its rows are longer than a page. Its `user_version` is 31.
    const SAMPLE: &str = "
        H4sIAAAAAAAC/+1Yz2/bVBx/3zhO4rRus5UqDDT6mk2oWbOkaZK2QiCtXd1RLaRd6gqmHCIneW2sJraxnbQ7TprEZdyQkLjCkdv4B/ghceHMDYkDaOLGCU1w4T0nrpPOqyKEENB8v3nx+3z9/X7e8/frON9k715R
        tQk+0M22YuMcCiAAdAtjhNBlOiaRJwE6ggMY6JhD58tllP7wmQjPaOBTBLfga/QUZtE/L48iXDgej8MHuq3UWqS0syntOW/B22VpXZawvL5RlDA1UedQMhiKvxUHpGoNcmK936IZqiodW3dw1YmrZp0D/xBBOD4/
        Dw/vOsRlaXdnb1veKd/3ZoGhJTw7XlAbeLskS3ekMt4tb7+zTm13pfspbOq6jWXpPRnvl7bv7bN9ybi0XyymcKdDg5xTri2ZC4Tid+ZftFtvvWrWm3P0MiMsMSIdHHyO4Af4lh7G8i+WK1wQFabfluXdNzIZcqK0
        jRZJ6+Zhpnb8UiCIFqcP1BahpzKW2c1YXa07D0EkTTdt27ComVrSg1EmMfRO1Kn/EwRP4Dv4cZzj/4C8zBXA7ybgZrhFOHMLBOY4STjvBuDZgx1+Y7yT8EdvMpYLIBPsqz0aZp//Kcgj+B1+hS/gM/gIHoENDZBh
        E/LwDfwM34+TNSzTvDAXgZZay6yljaYx5eFVhkUPrzA86eECwxMezjMc9XCOYcHDywxHPJxlOOzhJYZDl3jhWg/X1ENm4ad44WoENF0jafvEDkZ5YZY5aEecwAszjm+A5wUxIrDrkfbwQhTjzA38bpOYBKs2Vq0U
        VjVsN1ULH+vmkaod4rpuPMALlBPrB9giXWIqrSS+kaGhx/XqQC/jdSstva60qiZpGYrdHG5bUlg3qg1iUPvzcYZiEs0eCkzRZdgDyxpcqSxtSWWpdJtewXBflUz1nb14auiqlqprbjRdxiQW0erkzM7oSm29SxpV
        Jxun3j2brZ9u5+ZNnGDP20QKJxqqmcC6iRPWgzZLNLUdN9V6k7rR5DWeX8EwdYOYtkosvFHc2UjhXi56W603Sf3I6rT7sKF0q3WFGnuuNHqgXcQLTvbPJNtLbzKaPP92jhhjubBC6y+Ms3Ch64/GWfg/yXWrqWSv
        K7XRlP3+D6MGgp/gK/gE2vAa+pLCv1Uq4RhtWERhDq4gNIuQik57Ga+p0dg/UC32ddq7gKXsaFoJ+ZEvueRL/uQjyuM3+Uu0txKFaw77x5t9+n6fNTAdWOKFH7TwYjBG+zJRuNrfK0Jui+YeB2he52K0axOFWeb8
        KnNmfQUbfad+p4EDMdrSicIM85vp+dXoq+9FG5NXIEZbPVEQTz28c6z+PMog+BS20C/oMZ2eW8pJv2yvuMlY8c/2ymhamfAjL7jkBX/ywmhaifqR513yvD95fjStCH7kOZc850+eG00rET/yZZd82Z98eTQVnd//
        W736j+WvPuGm/Eq05pZozb9Ea6NpRfQjX3XJV/3JV0fTPwEcLamjABgAAA==";

    fn sample() -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode(SAMPLE.split_whitespace().collect::<String>()).unwrap()
    }

    fn unpacked_sample() -> Vec<u8> {
        let mut database = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(sample().as_slice()), &mut database).unwrap();
        database
    }

    #[test]
    fn entries_lead_to_files_folders_and_repositories() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
            <wc-entries xmlns="svn:"><entry name="" kind="dir" url="http://svn.example.org/repo"/>
            <entry name="lib" kind="dir"/><entry name="a&amp;b#?.php" kind="file" url="http://example.org/no"/>
            <entry name="new" copyfrom-url="HTTPS://svn.example.org/old"/><entry name="" kind="dir" url="file:///srv"/></wc-entries>"#;
        let xml_found = [
            "http://svn.example.org/repo/",
            "/a/lib/",
            "/a/lib/.svn/entries",
            "/a/a&b%23%3F.php",
            "/a/.svn/text-base/a&b%23%3F.php.svn-base",
            "/a/new",
            "https://svn.example.org/old",
        ];
        let text =
            "10\n\ndir\n7\nhttp://svn.example.org/repo/trunk\nHTTP://svn.example.org/repo\n\x0c\nlib\ndir\n\x0c\nindex.php\nfile\n7\nsvn://example.org/no\nfiles\ndirs\n\nfile\n";
        let text_found =
            ["http://svn.example.org/repo/trunk/", "http://svn.example.org/repo/", "/a/lib/", "/a/lib/.svn/entries", "/a/index.php", "/a/.svn/text-base/index.php.svn-base"];
        for (path, body, consumed, expected) in [
            (ENTRIES, xml, true, &xml_found[..]),
            (ENTRIES, text, true, &text_found),
            (DATABASE, text, true, &text_found),
            (ENTRIES, &text.replace('\n', "\r\n"), true, &text_found),
            (ENTRIES, &xml.replace("</wc-entries>", ""), true, &[]),
            (ENTRIES, &xml.replace("<wc-entries", "<!DOCTYPE a><wc-entries"), true, &[]),
            (ENTRIES, "", true, &[]),
            ("/a/svn/entries", text, false, &[]),
            ("/a/.svn/entries/", text, false, &[]),
        ] {
            assert_eq!(found(parse, path, "200 OK", body.as_bytes()), (consumed, expected.iter().map(|url| url.to_string()).collect()), "{path} {body}");
        }
    }

    #[test]
    fn a_database_leads_to_files_folders_and_repositories() {
        let mut expected: Vec<String> = ["/a/lib/", "/a/lib/.svn/wc.db", "/a/link", "/a/none.txt", "/a/lib/big.php"].map(String::from).into();
        expected.push(format!("/a/.svn/pristine/ab/{}.svn-base", "ab".repeat(20)));
        for i in 0..9 {
            expected.extend([format!("/a/lib/{i}.php"), format!("/a/.svn/pristine/0{i}/{}.svn-base", format!("0{i}").repeat(20))]);
        }
        expected.extend(["https://svn.example.org/repo/", "http://example.org/b/"].map(String::from));
        assert_eq!(found(parse, DATABASE, "200 OK\r\nContent-Encoding: gzip", &sample()), (true, expected.clone()));

        let mut database = unpacked_sample();
        assert_eq!(found(parse, DATABASE, "200 OK", &database), (true, expected.clone()));
        // The last page is missing: it has only rows of the one table.
        let read = found(parse, DATABASE, "200 OK", &database[..database.len() - 1]).1;
        assert!(read.len() > 4 && read.len() < expected.len() && read.iter().all(|url| expected.contains(url)), "{read:?}");
        for (version, known) in [(28, false), (29, true), (32, false)] {
            database[63] = version;
            assert_eq!(found(parse, DATABASE, "200 OK", &database), (true, if known { expected.clone() } else { Vec::new() }), "{version}");
        }
    }

    #[test]
    fn a_column_is_found_by_its_name() {
        let sql = "CREATE TABLE t (/* a, b( */ \"id\" INTEGER, -- c, d)\n [a] DECIMAL(1, 2) CHECK (a IN (1, 2)),`B` TEXT, PRIMARY KEY (id, b)) /* x";
        for (name, expected) in [("id", Some(0)), ("a", Some(1)), ("b", Some(2)), ("d", None)] {
            assert_eq!(column_index(sql, name), expected, "{name}");
        }
        assert_eq!(column_index("CREATE TABLE t", "t"), None);
    }

    #[test]
    fn a_hostile_database_does_no_harm() {
        let database = unpacked_sample();
        for at in (0..database.len()).filter(|at| database[*at] != 0) {
            for byte in [1, 0xff] {
                let mut damaged = database.clone();
                damaged[at] = byte;
                let _ = from_database(&damaged);
            }
        }
        damage(parse, DATABASE, &database[..200]);
    }
}
