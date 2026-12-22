//! The saved-attack file: length-prefixed, big-endian.

use super::result::{CellValue, ColumnClass, Result};
use crate::core::{HttpMessage, HttpService};
use std::io::{self, Read, Write};

pub const EXTENSION: &str = "otattack";
const MAGIC: &str = "OTATTACK1";

/// Refuse absurd counts and sizes, so a damaged or hostile file cannot exhaust memory.
const MAX_COLUMNS: i32 = 512;
const MAX_ROWS: i32 = 5_000_000;
const MAX_BLOB: i32 = 256 * 1024 * 1024;
const MAX_TEXT: i32 = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Saved {
    pub title: Option<String>,
    pub extra_columns: Vec<String>,
    pub extra_classes: Vec<ColumnClass>,
    pub results: Vec<Result>,
}

pub struct AttackFile;

impl AttackFile {
    pub fn write(out: &mut impl Write, title: Option<&str>, extra_columns: &[String], extra_classes: &[ColumnClass], results: &[Result]) -> io::Result<()> {
        text(out, Some(MAGIC.as_bytes()))?;
        text(out, title.map(str::as_bytes))?;
        write_int(out, extra_columns.len() as i32)?;
        for (i, name) in extra_columns.iter().enumerate() {
            text(out, Some(name.as_bytes()))?;
            let class = extra_classes.get(i).copied().unwrap_or(ColumnClass::String);
            out.write_all(&[class.tag()])?;
        }
        write_int(out, results.len() as i32)?;
        for r in results {
            write_int(out, r.number)?;
            text(out, r.payload.as_deref().map(str::as_bytes))?;
            match &r.svc {
                Some(s) => {
                    out.write_all(&[1])?;
                    text(out, Some(s.host().as_bytes()))?;
                    write_int(out, s.port())?;
                    out.write_all(&[u8::from(s.secure())])?;
                }
                None => out.write_all(&[0])?,
            }
            blob(out, r.request.as_ref().map(HttpMessage::raw))?;
            blob(out, r.response.as_ref().map(HttpMessage::raw))?;
            write_int(out, r.status)?;
            write_int(out, r.length)?;
            write_long(out, r.millis)?;
            text(out, r.error.as_deref().map(str::as_bytes))?;
            write_int(out, r.extra.len() as i32)?;
            for v in &r.extra {
                value(out, v)?;
            }
        }
        out.flush()
    }

    pub fn read(stream: &mut impl Read) -> io::Result<Saved> {
        let mut data = Vec::new();
        stream.read_to_end(&mut data)?;
        let mut in_ = io::Cursor::new(data);
        if read_text(&mut in_, MAX_TEXT)?.as_deref() != Some(MAGIC) {
            return Err(err("not a saved attack file"));
        }
        let title = read_text(&mut in_, MAX_TEXT)?;
        let columns = count(&mut in_, MAX_COLUMNS, "columns")?;
        let mut names = Vec::with_capacity(columns as usize);
        let mut classes = Vec::with_capacity(columns as usize);
        for _ in 0..columns {
            names.push(read_text(&mut in_, MAX_TEXT)?.unwrap_or_default());
            classes.push(ColumnClass::from_tag(read_byte(&mut in_)?));
        }
        let rows = count(&mut in_, MAX_ROWS, "results")?;
        let mut results = Vec::with_capacity((rows as usize).min(10_000));
        for _ in 0..rows {
            let number = read_int(&mut in_)?;
            let payload = read_text(&mut in_, MAX_TEXT)?;
            let svc = if read_bool(&mut in_)? {
                let host = read_text(&mut in_, MAX_TEXT)?.unwrap_or_default();
                let port = read_int(&mut in_)?;
                let secure = read_bool(&mut in_)?;
                Some(HttpService::new(host, port, secure))
            } else {
                None
            };
            let req = read_blob(&mut in_, MAX_BLOB)?;
            let resp = read_blob(&mut in_, MAX_BLOB)?;
            let status = read_int(&mut in_)?;
            let length = read_int(&mut in_)?;
            let millis = read_long(&mut in_)?;
            let error = read_text(&mut in_, MAX_TEXT)?;
            let extra_len = count(&mut in_, MAX_COLUMNS, "values")?;
            let mut extra = Vec::with_capacity(extra_len as usize);
            for _ in 0..extra_len {
                extra.push(read_value(&mut in_)?);
            }
            results.push(Result::new(number, payload, svc, req.map(HttpMessage::new), resp.map(HttpMessage::new), status, length, millis, error, extra));
        }
        Ok(Saved { title, extra_columns: names, extra_classes: classes, results })
    }
}

fn err(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn count(in_: &mut impl Read, max: i32, what: &str) -> io::Result<i32> {
    let n = read_int(in_)?;
    if n < 0 || n > max {
        return Err(err(&format!("corrupt attack file: invalid number of {what}")));
    }
    Ok(n)
}

fn value(out: &mut impl Write, v: &CellValue) -> io::Result<()> {
    out.write_all(&[v.tag()])?;
    match v {
        CellValue::Null => Ok(()),
        CellValue::Int(i) => write_int(out, *i),
        CellValue::Long(l) => write_long(out, *l),
        CellValue::Bool(b) => out.write_all(&[u8::from(*b)]),
        CellValue::Str(s) => text(out, Some(s.as_bytes())),
    }
}

fn read_value(in_: &mut impl Read) -> io::Result<CellValue> {
    Ok(match read_byte(in_)? {
        b'N' => CellValue::Null,
        b'I' => CellValue::Int(read_int(in_)?),
        b'L' => CellValue::Long(read_long(in_)?),
        b'B' => CellValue::Bool(read_bool(in_)?),
        b'S' => CellValue::Str(read_text(in_, MAX_TEXT)?.unwrap_or_default()),
        _ => return Err(err("corrupt attack file: unknown value type")),
    })
}

fn text(out: &mut impl Write, s: Option<&[u8]>) -> io::Result<()> {
    blob(out, s)
}

fn read_text(in_: &mut impl Read, max: i32) -> io::Result<Option<String>> {
    Ok(read_blob(in_, max)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
}

fn blob(out: &mut impl Write, b: Option<&[u8]>) -> io::Result<()> {
    match b {
        None => write_int(out, -1),
        Some(b) => {
            write_int(out, b.len() as i32)?;
            out.write_all(b)
        }
    }
}

fn read_blob(in_: &mut impl Read, max: i32) -> io::Result<Option<Vec<u8>>> {
    let n = read_int(in_)?;
    if n == -1 {
        return Ok(None);
    }
    if n < 0 || n > max {
        return Err(err("corrupt attack file: invalid length"));
    }
    let mut b = vec![0u8; n as usize];
    in_.read_exact(&mut b)?;
    Ok(Some(b))
}

fn write_int(out: &mut impl Write, v: i32) -> io::Result<()> {
    out.write_all(&v.to_be_bytes())
}

fn write_long(out: &mut impl Write, v: i64) -> io::Result<()> {
    out.write_all(&v.to_be_bytes())
}

fn read_byte(in_: &mut impl Read) -> io::Result<u8> {
    let mut b = [0u8; 1];
    in_.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_bool(in_: &mut impl Read) -> io::Result<bool> {
    Ok(read_byte(in_)? != 0)
}

fn read_int(in_: &mut impl Read) -> io::Result<i32> {
    let mut b = [0u8; 4];
    in_.read_exact(&mut b)?;
    Ok(i32::from_be_bytes(b))
}

fn read_long(in_: &mut impl Read) -> io::Result<i64> {
    let mut b = [0u8; 8];
    in_.read_exact(&mut b)?;
    Ok(i64::from_be_bytes(b))
}
