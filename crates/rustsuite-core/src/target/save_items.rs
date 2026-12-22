//! The "Save items" export of site-map entries as an item XML file.

use crate::core::{Bytes, LogEntry, VERSION, utc};
use crate::ui::io_message;
use crate::ui::text::esc_html;
use base64::Engine;
use chrono::{DateTime, Utc};
use std::fmt::Write;
use std::path::Path;
use std::sync::Arc;

pub struct SaveItems;

impl SaveItems {
    pub const NO_ITEMS: &'static str = "There are no items to save.";
    pub const SAVE_ITEMS_TITLE: &'static str = "Save items";
    pub const SAVE_ITEMS_CHOOSER: &'static str = "save items";
    pub const ITEMS_FILE: &'static str = "items.xml";
    pub const BASE64_CHECK: &'static str = "Base64-encode requests and responses";

    pub fn items_xml(entries: &[Arc<LogEntry>], base64: bool) -> String {
        Self::items_xml_at(entries, base64, Utc::now())
    }

    pub fn items_xml_at(entries: &[Arc<LogEntry>], base64: bool, now: DateTime<Utc>) -> String {
        let fmt = |t: DateTime<Utc>| t.format("%a %b %d %H:%M:%S UTC %Y").to_string();
        let mut b = String::new();
        b.push_str("<?xml version=\"1.1\"?>\n");
        b.push_str("<!-- NOTE: Any NULL bytes in requests and responses are preserved within this output, even though this strictly breaks the XML syntax. If your XML parser rejects the NULL bytes then you will need to remove or replace these bytes before parsing. Alternatively, you can use the option to base64-encode requests and responses. -->\n");
        b.push_str(ITEMS_DOCTYPE);
        let _ = writeln!(b, "<items exportTool=\"RustSuite\" exportVersion=\"{}\" exportTime=\"{}\">", esc_html(VERSION), fmt(now));
        for e in entries {
            let svc = e.service();
            let req = e.request();
            let resp = e.response();
            let ext = e.file_extension();
            b.push_str("  <item>\n");
            plain(&mut b, "time", &fmt(utc(e.time())));
            cdata(&mut b, "url", &e.url());
            let _ = writeln!(b, "    <host ip=\"{}\">{}</host>", esc_html(&e.remote_ip()), esc_html(svc.host()));
            plain(&mut b, "port", &svc.port().to_string());
            plain(&mut b, "protocol", if svc.secure() { "https" } else { "http" });
            cdata(&mut b, "method", &e.method());
            cdata(&mut b, "path", &e.request_path());
            plain(&mut b, "extension", if ext.is_empty() { "null" } else { &ext });
            body_el(&mut b, "request", req.as_ref().map_or(&[][..], |m| m.raw()), base64);
            let status = e.status();
            plain(&mut b, "status", &if status == 0 { String::new() } else { status.to_string() });
            plain(&mut b, "responselength", &e.response_len().to_string());
            plain(&mut b, "mimetype", &e.mime_type());
            body_el(&mut b, "response", resp.as_ref().map_or(&[][..], |m| m.raw()), base64);
            cdata(&mut b, "comment", &e.notes());
            b.push_str("  </item>\n");
        }
        b.push_str("</items>\n");
        b
    }

    /// The success message, or the failure one.
    pub fn save_items(file: &Path, entries: &[Arc<LogEntry>], base64: bool) -> Result<String, String> {
        std::fs::write(file, Self::items_xml(entries, base64)).map_err(|e| format!("Save failed: {}", io_message(&e, file)))?;
        Ok(format!("Save successful: {}", std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf()).display()))
    }
}

const ITEMS_DOCTYPE: &str = "<!DOCTYPE items [\n\
<!ELEMENT items (item*)>\n\
<!ATTLIST items exportTool CDATA \"\">\n\
<!ATTLIST items exportVersion CDATA \"\">\n\
<!ATTLIST items exportTime CDATA \"\">\n\
<!ELEMENT item (time, url, host, port, protocol, method, path, extension, request, status, responselength, mimetype, response, comment)>\n\
<!ELEMENT time (#PCDATA)>\n\
<!ELEMENT url (#PCDATA)>\n\
<!ELEMENT host (#PCDATA)>\n\
<!ATTLIST host ip CDATA \"\">\n\
<!ELEMENT port (#PCDATA)>\n\
<!ELEMENT protocol (#PCDATA)>\n\
<!ELEMENT method (#PCDATA)>\n\
<!ELEMENT path (#PCDATA)>\n\
<!ELEMENT extension (#PCDATA)>\n\
<!ELEMENT request (#PCDATA)>\n\
<!ATTLIST request base64 (true|false) \"false\">\n\
<!ELEMENT status (#PCDATA)>\n\
<!ELEMENT responselength (#PCDATA)>\n\
<!ELEMENT mimetype (#PCDATA)>\n\
<!ELEMENT response (#PCDATA)>\n\
<!ATTLIST response base64 (true|false) \"false\">\n\
<!ELEMENT comment (#PCDATA)>\n\
]>\n";

fn plain(b: &mut String, tag: &str, v: &str) {
    let _ = writeln!(b, "    <{tag}>{}</{tag}>", esc_html(v));
}

fn cdata(b: &mut String, tag: &str, v: &str) {
    let _ = writeln!(b, "    <{tag}><![CDATA[{}]]></{tag}>", cdata_safe(v));
}

fn body_el(b: &mut String, tag: &str, raw: &[u8], base64: bool) {
    let text = if base64 { base64::engine::general_purpose::STANDARD.encode(raw) } else { cdata_safe(&Bytes::str(raw)) };
    let _ = writeln!(b, "    <{tag} base64=\"{base64}\"><![CDATA[{text}]]></{tag}>");
}

/// Splits any "]]>".
fn cdata_safe(s: &str) -> String {
    s.replace("]]>", "]]]]><![CDATA[>")
}
