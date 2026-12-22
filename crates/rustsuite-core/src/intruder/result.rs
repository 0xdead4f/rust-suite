//! One attack exchange, and the cells of its extra (grep) columns.

use crate::core::{HttpMessage, HttpService};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellValue {
    Null,
    Int(i32),
    Long(i64),
    Bool(bool),
    Str(String),
}

impl CellValue {
    /// As a saved attack writes it.
    pub fn tag(&self) -> u8 {
        match self {
            CellValue::Null => b'N',
            CellValue::Int(_) => b'I',
            CellValue::Long(_) => b'L',
            CellValue::Bool(_) => b'B',
            CellValue::Str(_) => b'S',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnClass {
    Integer,
    Long,
    Boolean,
    String,
}

impl ColumnClass {
    pub fn tag(self) -> u8 {
        match self {
            ColumnClass::Integer => b'I',
            ColumnClass::Long => b'L',
            ColumnClass::Boolean => b'B',
            ColumnClass::String => b'S',
        }
    }

    /// An unknown tag is text.
    pub fn from_tag(tag: u8) -> ColumnClass {
        match tag {
            b'I' => ColumnClass::Integer,
            b'L' => ColumnClass::Long,
            b'B' => ColumnClass::Boolean,
            _ => ColumnClass::String,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Result {
    pub number: i32,
    pub payload: Option<String>,
    pub svc: Option<HttpService>,
    pub request: Option<HttpMessage>,
    pub response: Option<HttpMessage>,
    pub status: i32,
    pub length: i32,
    pub millis: i64,
    pub error: Option<String>,
    pub extra: Vec<CellValue>,
    pub sent_at: i64,
    pub first_byte: i64,
}

impl Result {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        number: i32,
        payload: Option<String>,
        svc: Option<HttpService>,
        request: Option<HttpMessage>,
        response: Option<HttpMessage>,
        status: i32,
        length: i32,
        millis: i64,
        error: Option<String>,
        extra: Vec<CellValue>,
    ) -> Result {
        Result { number, payload, svc, request, response, status, length, millis, error, extra, sent_at: 0, first_byte: -1 }
    }
}
