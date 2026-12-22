use super::body_encoding::attribute;
use super::{BodyEncoding, Bytes, Param, ParamType, rooted};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::OnceLock;

/// An HTTP request or response over its original bytes, which are the source of truth: parsing is
/// advisory, so malformed traffic passes unchanged. Text accessors give one char per byte, offsets
/// are byte offsets into `raw`, and a clone shares the bytes.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct HttpMessage {
    #[serde(with = "raw_base64")]
    raw: ::bytes::Bytes,
    #[serde(skip)]
    body_offset_cache: OnceLock<usize>,
}

mod raw_base64 {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(raw: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(raw))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<::bytes::Bytes, D::Error> {
        STANDARD.decode(String::deserialize(d)?).map(|v| v.into_boxed_slice().into()).map_err(serde::de::Error::custom)
    }
}

impl PartialEq for HttpMessage {
    fn eq(&self, o: &Self) -> bool {
        (self.raw.as_ptr() == o.raw.as_ptr() && self.raw.len() == o.raw.len()) || self.raw == o.raw
    }
}

impl Eq for HttpMessage {}

impl fmt::Debug for HttpMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("HttpMessage").field(&Bytes::str(&self.raw)).finish()
    }
}

impl fmt::Display for HttpMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_request() { write!(f, "{} {}", self.method(), self.request_target()) } else { f.write_str(&self.start_line()) }
    }
}

/// Bounds the recursive walk, so nested brackets cannot overflow the stack.
const MAX_JSON_DEPTH: usize = 200;

impl HttpMessage {
    pub fn new(raw: Vec<u8>) -> Self {
        HttpMessage {
            // Shrunk once so every clone shares a tight buffer, not the reader's spare capacity.
            raw: raw.into_boxed_slice().into(),
            body_offset_cache: OnceLock::new(),
        }
    }

    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    pub fn set_raw(&mut self, b: Vec<u8>) {
        self.raw = b.into_boxed_slice().into();
        self.body_offset_cache = OnceLock::new();
    }

    pub fn length(&self) -> usize {
        self.raw.len()
    }

    /// Equals the length when there is no body.
    pub fn body_offset(&self) -> usize {
        *self.body_offset_cache.get_or_init(|| {
            if let Some(i) = Bytes::index_of(&self.raw, Bytes::CRLF2) {
                return i + 4;
            }
            self.raw.windows(2).position(|w| w == b"\n\n").map_or(self.raw.len(), |k| k + 2)
        })
    }

    pub fn body(&self) -> &[u8] {
        &self.raw[self.body_offset()..]
    }

    pub fn header_text(&self) -> String {
        Bytes::str(&self.raw[..self.body_offset()])
    }

    pub fn body_text(&self) -> String {
        Bytes::str(self.body())
    }

    pub fn header_lines(&self) -> Vec<String> {
        self.header_text().lines().skip(1).take_while(|l| !l.is_empty()).map(str::to_string).collect()
    }

    fn start_line_bytes(&self) -> &[u8] {
        let head = &self.raw[..self.body_offset()];
        match head.iter().position(|&b| b == b'\n') {
            Some(i) if i > 0 && head[i - 1] == b'\r' => &head[..i - 1],
            Some(i) => &head[..i],
            None => head,
        }
    }

    pub fn start_line(&self) -> String {
        Bytes::str(self.start_line_bytes())
    }

    pub fn header(&self, name: &str) -> Option<String> {
        if name.is_ascii() {
            return self.ascii_header_values(name).next();
        }
        self.headers(name).into_iter().next()
    }

    pub fn headers(&self, name: &str) -> Vec<String> {
        if name.is_ascii() {
            return self.ascii_header_values(name).collect();
        }
        let prefix = format!("{}:", name.to_lowercase());
        self.header_lines().iter().filter_map(|l| strip_prefix_lower(l, &prefix).map(|v| Bytes::trim(v).to_string())).collect()
    }

    /// Reads the raw head without copying it; no Latin-1 byte outside ASCII lower-cases into ASCII.
    fn ascii_header_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = String> + 'a {
        let n = name.len();
        self.raw[..self.body_offset()]
            .split(|&b| b == b'\n')
            .skip(1)
            .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
            .take_while(|l| !l.is_empty())
            .filter(move |l| l.len() > n && l[n] == b':' && l[..n].eq_ignore_ascii_case(name.as_bytes()))
            .map(move |l| Bytes::str(trim_bytes(&l[n + 1..])))
    }

    pub fn set_header(&mut self, name: &str, value: &str) {
        let head = self.header_text();
        let want = format!("{}:", name.to_lowercase());
        let line = format!("{name}: {value}\r\n");
        let mut found = false;
        let mut sb = String::new();
        for (i, l) in head.lines().enumerate() {
            if l.is_empty() {
                break;
            }
            if i > 0 && strip_prefix_lower(l, &want).is_some() {
                if !found {
                    sb.push_str(&line);
                    found = true;
                }
            } else {
                sb.push_str(l);
                sb.push_str("\r\n");
            }
        }
        if !found {
            sb.push_str(&line);
        }
        sb.push_str("\r\n");
        let raw = Bytes::concat(&[&Bytes::bytes(&sb), self.body()]);
        self.set_raw(raw);
    }

    pub fn remove_header(&mut self, name: &str) {
        let head = self.header_text();
        let want = format!("{}:", name.to_lowercase());
        let mut sb = String::new();
        for (i, l) in head.lines().enumerate() {
            if l.is_empty() {
                break;
            }
            if i > 0 && strip_prefix_lower(l, &want).is_some() {
                continue;
            }
            sb.push_str(l);
            sb.push_str("\r\n");
        }
        sb.push_str("\r\n");
        let raw = Bytes::concat(&[&Bytes::bytes(&sb), self.body()]);
        self.set_raw(raw);
    }

    pub fn set_body(&mut self, new_body: &[u8]) {
        let raw = Bytes::concat(&[&self.raw[..self.body_offset()], new_body]);
        self.set_raw(raw);
    }

    /// One that chunks frame does not get a second framing.
    pub fn update_content_length(&mut self) {
        if (self.body_offset() >= self.raw.len() || self.header("Transfer-Encoding").is_some()) && self.header("Content-Length").is_none() {
            return;
        }
        let n = self.body().len();
        self.set_header("Content-Length", &n.to_string());
    }

    pub fn is_request(&self) -> bool {
        // No Latin-1 char outside ASCII upper-cases into "HTTP/".
        let s = self.start_line_bytes();
        !(s.len() >= 5 && s[..5].eq_ignore_ascii_case(b"HTTP/"))
    }

    pub fn method(&self) -> String {
        let s = self.start_line_bytes();
        s.iter().position(|&b| b == b' ').map_or_else(String::new, |i| Bytes::str(&s[..i]))
    }

    fn target_span(&self) -> Option<(usize, usize)> {
        let s = self.start_line_bytes();
        let a = s.iter().position(|&b| b == b' ')? + 1;
        let b = s[a..].iter().position(|&c| c == b' ').map_or(s.len(), |k| a + k);
        Some((a, b))
    }

    pub fn request_target(&self) -> String {
        self.target_span().map_or_else(String::new, |(a, b)| Bytes::str(&self.raw[a..b]))
    }

    pub fn path(&self) -> String {
        let mut t = self.request_target();
        if let Some(rest) = t.strip_prefix("http://").or_else(|| t.strip_prefix("https://")) {
            t = rooted(rest.find(['/', '\\', '?', '#']).map_or("", |i| &rest[i..]));
        }
        match t.find('?') {
            Some(q) => t[..q].to_string(),
            None => t,
        }
    }

    pub fn query(&self) -> String {
        let t = self.request_target();
        t.find('?').map_or_else(String::new, |q| t[q + 1..].to_string())
    }

    pub fn set_request_target(&mut self, target: &str) {
        let Some((a, b)) = self.target_span() else { return };
        self.set_raw(Bytes::concat(&[&self.raw[..a], &Bytes::bytes(target), &self.raw[b..]]));
    }

    pub fn set_method(&mut self, m: &str) {
        let Some((a, _)) = self.target_span() else { return };
        self.set_raw(Bytes::concat(&[&Bytes::bytes(m), &self.raw[a - 1..]]));
    }

    pub fn file_extension(&self) -> String {
        let p = self.path();
        let last = p.rfind('/').map_or(p.as_str(), |i| &p[i + 1..]);
        let Some(dot) = last.rfind('.') else {
            return String::new();
        };
        let ext = &last[dot + 1..];
        if !ext.is_empty() && ext.len() <= 8 && ext.bytes().all(|b| b.is_ascii_alphanumeric()) { ext.to_ascii_lowercase() } else { String::new() }
    }

    pub fn status_code(&self) -> i32 {
        let s = self.start_line();
        status_parts(&s).and_then(|(code, _)| code.parse().ok()).unwrap_or(0)
    }

    /// `^HTTP/[0-9.]+\s+\d{3}\s*(.*)$`, where `.` stops at CR or NEL and `$` also matches before a
    /// final one.
    pub fn status_text(&self) -> String {
        let s = self.start_line();
        let Some((_, rest)) = status_parts(&s) else {
            return String::new();
        };
        let rest = rest.trim_start_matches(|c: char| c.is_ascii() && regex_space(c as u8));
        match rest.find(['\r', '\u{85}']) {
            None => rest.to_string(),
            Some(p) if rest[p..].chars().count() == 1 => rest[..p].to_string(),
            Some(_) => String::new(),
        }
    }

    pub fn content_type(&self) -> String {
        let Some(ct) = self.header("Content-Type") else {
            return String::new();
        };
        let head = ct.find(';').map_or(ct.as_str(), |i| &ct[..i]);
        Bytes::trim(head).to_lowercase()
    }

    /// The charset the Content-Type names, or "", whether or not the bytes are valid in it.
    pub fn charset_name(&self) -> String {
        let Some(ct) = self.header("Content-Type") else {
            return String::new();
        };
        for part in ct.split(';') {
            let p = Bytes::trim(part);
            if p.len() >= 8 && p.as_bytes()[..8].eq_ignore_ascii_case(b"charset=") {
                let mut v = Bytes::trim(&p[8..]);
                if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                    v = &v[1..v.len() - 1];
                }
                return v.to_string();
            }
        }
        String::new()
    }

    pub fn mime_type(&self) -> &'static str {
        let ct = self.content_type();
        if ct.is_empty() {
            let b = self.body();
            if b.is_empty() {
                return "";
            }
            return if Bytes::is_printable_text(b, 256) { "other text" } else { "other binary" };
        }
        if ct.contains("html") {
            return "HTML";
        }
        if ct.contains("javascript") || ct.contains("ecmascript") {
            return "script";
        }
        if ct.contains("json") {
            return "JSON";
        }
        if ct.contains("xml") {
            return "XML";
        }
        if ct.starts_with("image/") {
            return "images";
        }
        if ct.starts_with("audio/") || ct.starts_with("video/") {
            return "sound";
        }
        if ct.contains("css") {
            return "CSS";
        }
        if ct.starts_with("text/") {
            return "other text";
        }
        "other binary"
    }

    pub fn html_title(&self) -> String {
        if self.mime_type() != "HTML" {
            return String::new();
        }
        // A scan of the raw bytes, so only the title itself is decoded.
        let r = &self.raw;
        let Some(open) = Bytes::index_of_ignore_case(r, b"<title", self.body_offset()) else {
            return String::new();
        };
        let Some(gt) = r[open..].iter().position(|&b| b == b'>').map(|k| open + k) else {
            return String::new();
        };
        match Bytes::index_of_ignore_case(r, b"</title", gt + 1) {
            Some(close) if close > gt + 1 => collapse_whitespace(&r[gt + 1..close]),
            _ => String::new(),
        }
    }

    pub fn parameters(&self) -> Vec<Param> {
        let mut out = Vec::new();
        if !self.is_request() {
            return out;
        }

        if let Some((a, b)) = self.target_span()
            && let Some(q) = self.raw[a..b].iter().position(|&c| c == b'?')
        {
            parse_pairs(&self.raw[a + q + 1..b], a + q + 1, ParamType::Url, &mut out, b'&');
        }

        if let Some(cookie) = self.header("Cookie")
            && let Some(base) = Bytes::index_of_ignore_case(&self.raw, b"\nCookie:", 0)
        {
            let mut vstart = base + "\nCookie:".len();
            while vstart < self.raw.len() && (self.raw[vstart] == b' ' || self.raw[vstart] == b'\t') {
                vstart += 1;
            }
            parse_pairs(&Bytes::bytes(&cookie), vstart, ParamType::Cookie, &mut out, b';');
        }

        let ct = self.content_type();
        let body = self.body();
        let base = self.body_offset();
        if ct.contains("x-www-form-urlencoded") {
            parse_pairs(body, base, ParamType::Body, &mut out, b'&');
        } else if ct.contains("json") || (ct.is_empty() && looks_like_json(body)) {
            parse_json_params(body, base, &mut out);
        } else if ct.contains("xml") {
            parse_xml_params(body, base, &mut out);
        } else if ct.contains("multipart/") {
            self.parse_multipart_params(&mut out);
        } else if ct.is_empty() && !body.is_empty() && body.contains(&b'=') {
            parse_pairs(body, base, ParamType::Body, &mut out, b'&');
        }
        out
    }

    fn parse_multipart_params(&self, out: &mut Vec<Param>) {
        let Some(boundary) = BodyEncoding::boundary_of(self.header("Content-Type").as_deref()) else { return };
        let body = self.body();
        let base = self.body_offset();
        let delim = [b"--".as_slice(), &Bytes::bytes(&boundary)].concat();
        let mut at = Bytes::index_of(body, &delim);
        while let Some(i) = at {
            let part_start = i + delim.len();
            let next = Bytes::index_of_from(body, &delim, part_start);
            let part_end = next.unwrap_or(body.len());
            let mut sep = 4;
            let mut hdr_end = Bytes::index_of_from(body, b"\r\n\r\n", part_start);
            if hdr_end.is_none_or(|h| h >= part_end) {
                hdr_end = Bytes::index_of_from(body, b"\n\n", part_start);
                sep = 2;
            }
            if let Some(h) = hdr_end.filter(|&h| h < part_end) {
                let name = Bytes::str(&body[part_start..h])
                    .lines()
                    .find(|l| strip_prefix_lower(l, "content-disposition:").is_some())
                    .and_then(|l| attribute(l, "name"))
                    .unwrap_or_default();
                let vs = h + sep;
                let mut ve = part_end;
                while ve > vs && matches!(body[ve - 1], b'\n' | b'\r') {
                    ve -= 1;
                }
                if !name.is_empty() && ve >= vs {
                    out.push(Param::new(name, Bytes::str(&body[vs..ve]), ParamType::Multipart, base + vs, base + vs, base + vs, base + ve));
                }
            }
            at = next;
        }
    }

    pub fn has_parameters(&self) -> bool {
        !self.parameters().is_empty()
    }

    pub fn copy(&self) -> HttpMessage {
        self.clone()
    }
}

/// What follows `want` (lower case) at the start of `l`, in any case.
fn strip_prefix_lower<'a>(l: &'a str, want: &str) -> Option<&'a str> {
    let mut rest = l.chars();
    for w in want.chars() {
        if rest.next()?.to_lowercase().ne(std::iter::once(w)) {
            return None;
        }
    }
    Some(rest.as_str())
}

fn regex_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// ASCII white space and the separators 0x1C to 0x1F.
fn white_space(b: u8) -> bool {
    matches!(b, 0x09..=0x0d | 0x1c..=0x20)
}

/// Strips every byte at or below 0x20.
fn trim_bytes(s: &[u8]) -> &[u8] {
    let a = s.iter().position(|&b| b > b' ').unwrap_or(s.len());
    let b = s.iter().rposition(|&b| b > b' ').map_or(a, |k| k + 1);
    &s[a..b]
}

fn collapse_whitespace(s: &[u8]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for &b in s {
        if regex_space(b) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(b as char);
            in_ws = false;
        }
    }
    Bytes::trim(&out).to_string()
}

fn status_parts(s: &str) -> Option<(&str, &str)> {
    let rest = s.strip_prefix("HTTP/")?;
    let n = rest.bytes().take_while(|&b| b.is_ascii_digit() || b == b'.').count();
    let w = rest[n..].bytes().take_while(|&b| regex_space(b)).count();
    if n == 0 || w == 0 {
        return None;
    }
    let rest = &rest[n + w..];
    if rest.len() < 3 || !rest.as_bytes()[..3].iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some((&rest[..3], &rest[3..]))
}

fn looks_like_json(body: &[u8]) -> bool {
    matches!(body.iter().find(|&&b| b > b' '), Some(b'{' | b'['))
}

fn parse_pairs(s: &[u8], base: usize, kind: ParamType, out: &mut Vec<Param>, sep: u8) {
    let mut i = 0;
    loop {
        let end = s[i..].iter().position(|&b| b == sep).map_or(s.len(), |k| i + k);
        let pair = &s[i..end];
        if !pair.iter().all(|&b| white_space(b)) {
            let lead = pair.iter().take_while(|&&b| b == b' ').count();
            let pair_start = base + i + lead;
            match pair.iter().position(|&b| b == b'=') {
                None => {
                    let t = trim_bytes(pair);
                    let e = pair_start + t.len();
                    out.push(Param::new(Bytes::str(t), "", kind, pair_start, e, e, e));
                }
                Some(eq) => {
                    let (n, v) = (&pair[lead..eq], &pair[eq + 1..]);
                    let ne = pair_start + n.len();
                    let vs = ne + 1;
                    out.push(Param::new(Bytes::str(n), Bytes::str(v), kind, pair_start, ne, vs, vs + v.len()));
                }
            }
        }
        if end >= s.len() {
            break;
        }
        i = end + 1;
    }
}

// JSON: one parameter per scalar leaf, named by its object key (array elements share the array's
// key). Malformed input ends the scan with what was found.

fn parse_json_params(s: &[u8], base: usize, out: &mut Vec<Param>) {
    JsonScan { s, p: 0, base, out }.value("", 0);
}

struct JsonScan<'a> {
    s: &'a [u8],
    p: usize,
    base: usize,
    out: &'a mut Vec<Param>,
}

impl JsonScan<'_> {
    fn skip_ws(&mut self) {
        while self.p < self.s.len() && matches!(self.s[self.p], b' ' | b'\t' | b'\n' | b'\r') {
            self.p += 1;
        }
    }

    fn at(&self, c: u8) -> bool {
        self.s.get(self.p) == Some(&c)
    }

    fn leaf(&mut self, name: &str, start: usize, end: usize) {
        let (a, b) = (self.base + start, self.base + end);
        self.out.push(Param::new(name, Bytes::str(&self.s[start..end]), ParamType::Json, a, a, a, b));
    }

    fn value(&mut self, name: &str, depth: usize) {
        if depth > MAX_JSON_DEPTH {
            return;
        }
        self.skip_ws();
        match self.s.get(self.p) {
            None => {}
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(name, depth),
            Some(b'"') => {
                let (start, end) = self.string();
                self.leaf(name, start, end);
            }
            Some(_) => {
                let start = self.p;
                while self.p < self.s.len() && b"-+.eE0123456789truefalsn".contains(&self.s[self.p]) {
                    self.p += 1;
                }
                if self.p > start {
                    self.leaf(name, start, self.p);
                } else {
                    self.p += 1; // unknown byte: advance so the scan always terminates
                }
            }
        }
    }

    fn object(&mut self, depth: usize) {
        self.p += 1;
        while self.p < self.s.len() {
            self.skip_ws();
            if self.at(b'}') {
                self.p += 1;
                return;
            }
            if !self.at(b'"') {
                return;
            }
            let (ks, ke) = self.string();
            let key = Bytes::str(&self.s[ks..ke]);
            self.skip_ws();
            if self.at(b':') {
                self.p += 1;
            }
            self.value(&key, depth + 1);
            self.skip_ws();
            if self.at(b',') {
                self.p += 1;
                continue;
            }
            if self.at(b'}') {
                self.p += 1;
            }
            return;
        }
    }

    fn array(&mut self, name: &str, depth: usize) {
        self.p += 1;
        while self.p < self.s.len() {
            self.skip_ws();
            if self.at(b']') {
                self.p += 1;
                return;
            }
            self.value(name, depth + 1);
            self.skip_ws();
            if self.at(b',') {
                self.p += 1;
                continue;
            }
            if self.at(b']') {
                self.p += 1;
            }
            return;
        }
    }

    /// Reads a JSON string at `p` == '"'; the span is of the raw content, escapes included.
    fn string(&mut self) -> (usize, usize) {
        self.p += 1;
        let start = self.p;
        while self.p < self.s.len() {
            let c = self.s[self.p];
            if c == b'\\' && self.p + 1 < self.s.len() {
                self.p += 2;
                continue;
            }
            if c == b'"' {
                break;
            }
            self.p += 1;
        }
        let end = self.p;
        if self.p < self.s.len() {
            self.p += 1;
        }
        (start, end)
    }
}

// XML: element text and attribute values. Comments, CDATA and declarations are skipped.

fn parse_xml_params(s: &[u8], base: usize, out: &mut Vec<Param>) {
    let n = s.len();
    let find = |pat: &[u8], from: usize| Bytes::index_of_from(s, pat, from);
    let mut i = 0;
    while i < n {
        if s[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &s[i..];
        if rest.starts_with(b"<!--") {
            i = find(b"-->", i).map_or(n, |e| e + 3);
            continue;
        }
        if rest.starts_with(b"<![CDATA[") {
            i = find(b"]]>", i).map_or(n, |e| e + 3);
            continue;
        }
        if rest.starts_with(b"<?") {
            i = find(b"?>", i).map_or(n, |e| e + 2);
            continue;
        }
        if rest.starts_with(b"<!") {
            i = find(b">", i).map_or(n, |e| e + 1);
            continue;
        }
        let closing = rest.starts_with(b"</");
        let Some(gt) = find(b">", i) else { break };
        let mut inner = trim_bytes(&s[if closing { i + 2 } else { i + 1 }..gt]);
        let self_close = inner.ends_with(b"/");
        if self_close {
            inner = trim_bytes(&inner[..inner.len() - 1]);
        }
        let ename = inner.iter().position(|&b| white_space(b)).map_or(inner, |sp| &inner[..sp]);
        if !closing {
            parse_xml_attrs(s, i, gt, base, out);
        }
        i = gt + 1;
        if !closing && !self_close {
            let te = s[i..].iter().position(|&b| b == b'<').map_or(n, |k| i + k);
            let mut ts = i;
            while ts < te && white_space(s[ts]) {
                ts += 1;
            }
            let mut tend = te;
            while tend > ts && white_space(s[tend - 1]) {
                tend -= 1;
            }
            if tend > ts {
                out.push(Param::new(Bytes::str(ename), Bytes::str(&s[ts..tend]), ParamType::Xml, base + ts, base + ts, base + ts, base + tend));
            }
            i = te;
        }
    }
}

fn parse_xml_attrs(s: &[u8], from: usize, to: usize, base: usize, out: &mut Vec<Param>) {
    let mut i = from;
    while i < to && !white_space(s[i]) {
        i += 1; // skip the element name
    }
    while i < to {
        let Some(eq) = Bytes::index_of_from(s, b"=", i).filter(|&e| e < to) else {
            break;
        };
        let mut ne = eq;
        while ne > from && white_space(s[ne - 1]) {
            ne -= 1;
        }
        let mut ns = ne;
        while ns > from {
            let c = s[ns - 1];
            if white_space(c) || matches!(c, b'<' | b'/' | b'"' | b'\'') {
                break;
            }
            ns -= 1;
        }
        let aname = &s[ns..ne];
        let mut q = eq + 1;
        while q < to && white_space(s[q]) {
            q += 1;
        }
        if q >= to {
            break;
        }
        let quote = s[q];
        if quote != b'"' && quote != b'\'' {
            i = eq + 1;
            continue;
        }
        let vs = q + 1;
        let Some(ve) = Bytes::index_of_from(s, &[quote], vs).filter(|&v| v <= to) else {
            break;
        };
        if !aname.is_empty() {
            out.push(Param::new(Bytes::str(aname), Bytes::str(&s[vs..ve]), ParamType::Xml, base + vs, base + vs, base + vs, base + ve));
        }
        i = ve + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(s: &str) -> HttpMessage {
        HttpMessage::new(Bytes::bytes(s))
    }

    #[test]
    fn offsets_are_byte_offsets_with_non_ascii_bytes() {
        // "Ã©" is a UTF-8 é read as Latin-1, two bytes.
        let bodies = [
            ("application/json", "{\"é\":\"Ã©x\",\"n\":[1,\"ü\"]}"),
            ("text/xml", "<a é=\"Ã©\"><b>ü ö</b></a>"),
            ("multipart/form-data; boundary=Bé", "--Bé\r\nContent-Disposition: form-data; name=\"ä\"\r\n\r\nÃ©\r\n--Bé--\r\n"),
            ("application/x-www-form-urlencoded", "é=Ã©& x=ü&flag"),
        ];
        for (ct, body) in bodies {
            let m = msg(&format!("POST /é?q=Ã©&r=ü HTTP/1.1\r\nHost: h\r\nCookie: c=é; d=Ã©\r\nContent-Type: {ct}\r\n\r\n{body}"));
            let ps = m.parameters();
            assert!(ps.len() >= 5, "{ct}: {ps:?}");
            for p in &ps {
                assert_eq!(Bytes::str(&m.raw()[p.value_start()..p.value_end()]), p.value(), "{ct}: {p:?}");
                if p.name_end() > p.name_start() {
                    assert_eq!(Bytes::str(&m.raw()[p.name_start()..p.name_end()]), p.name(), "{ct}: {p:?}");
                }
            }
        }
    }

    #[test]
    fn headers_and_start_line_edits() {
        let mut m = msg("GET /a/b.JSON?x=1 HTTP/1.1\r\nHost: h\r\nX-A: 1\r\nx-a: 2\r\n\r\nbody");
        assert_eq!(m.header("x-A").as_deref(), Some("1"));
        assert_eq!(m.headers("X-A"), vec!["1", "2"]);
        let bare = msg("GET / HTTP/1.1\nA:  1 \r\nb: 2\nA:3\r\n\r\nA: body");
        assert_eq!(bare.headers("a"), vec!["1", "3"]);
        assert_eq!((bare.header("B"), bare.header("A:")), (Some("2".into()), None));
        assert_eq!(msg("GET / HTTP/1.1\r\nÉ: x\r\n\r\n").header("é").as_deref(), Some("x"));
        assert_eq!((m.path(), m.query(), m.file_extension()), ("/a/b.JSON".into(), "x=1".into(), "json".into()));
        m.set_header("X-A", "9");
        assert_eq!(m.raw(), b"GET /a/b.JSON?x=1 HTTP/1.1\r\nHost: h\r\nX-A: 9\r\n\r\nbody");
        m.update_content_length();
        m.remove_header("host");
        assert_eq!(m.raw(), b"GET /a/b.JSON?x=1 HTTP/1.1\r\nX-A: 9\r\nContent-Length: 4\r\n\r\nbody");
        m.set_request_target("http://h/z?q");
        m.set_method("PUT");
        assert_eq!(m.to_string(), "PUT http://h/z?q");
        assert_eq!(m.path(), "/z");
        assert_eq!((msg("GET http://h?x=/a HTTP/1.1").path(), msg("GET http://h\\a HTTP/1.1").path()), ("/".into(), "/\\a".into()), "the host ends there");
        let mut chunked = msg("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n");
        chunked.update_content_length();
        assert_eq!(chunked.header("Content-Length"), None);
        assert!(m.raw().starts_with(b"PUT http://h/z?q HTTP/1.1\r\nX-A: 9\r\n"));

        let r = msg("HTTP/1.1 404 Not Found\r\nContent-Type: text/html; charset=\"x\"\r\n\r\n");
        assert_eq!((r.is_request(), r.status_code(), r.status_text(), r.charset_name()), (false, 404, "Not Found".into(), "x".into()));
        assert_eq!(msg("HTTP/1.1 200 O\rK\r\n\r\n").status_text(), "");
        assert_eq!(msg("HTTP/1.1 200 OK\r\r\n\r\n").status_text(), "OK");
        assert_eq!(msg("HTTP/1.1  2000 x").status_code(), 200);
        assert_eq!(msg("HTTPS/1.1 200 OK").status_code(), 0);
        assert_eq!(msg("A\n\nB").body_offset(), 3);
        assert_eq!(msg("").to_string(), " ");
    }
}
