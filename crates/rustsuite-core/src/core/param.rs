use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ParamType {
    Url,
    Body,
    Cookie,
    Multipart,
    Xml,
    Json,
    Header,
}

impl fmt::Display for ParamType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ParamType::Url => "URL",
            ParamType::Body => "BODY",
            ParamType::Cookie => "COOKIE",
            ParamType::Multipart => "MULTIPART",
            ParamType::Xml => "XML",
            ParamType::Json => "JSON",
            ParamType::Header => "HEADER",
        })
    }
}

/// A request parameter, with byte offsets in the message.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Param {
    name: String,
    value: String,
    kind: ParamType,
    name_start: usize,
    name_end: usize,
    value_start: usize,
    value_end: usize,
}

impl Param {
    pub fn new(name: impl Into<String>, value: impl Into<String>, kind: ParamType, name_start: usize, name_end: usize, value_start: usize, value_end: usize) -> Self {
        Param { name: name.into(), value: value.into(), kind, name_start, name_end, value_start, value_end }
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn value(&self) -> &str {
        &self.value
    }
    pub fn kind(&self) -> ParamType {
        self.kind
    }
    pub fn name_start(&self) -> usize {
        self.name_start
    }
    pub fn name_end(&self) -> usize {
        self.name_end
    }
    pub fn value_start(&self) -> usize {
        self.value_start
    }
    pub fn value_end(&self) -> usize {
        self.value_end
    }

    pub fn type_label(&self) -> &'static str {
        match self.kind {
            ParamType::Url => "URL param",
            ParamType::Body => "body param",
            ParamType::Cookie => "cookie",
            ParamType::Multipart => "multipart param",
            ParamType::Xml => "XML parameter",
            ParamType::Json => "JSON parameter",
            ParamType::Header => "HTTP header",
        }
    }
}

impl fmt::Display for Param {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.type_label(), self.name)
    }
}
