//! A hex grid: an offset column, sixteen byte columns and an ASCII column.

use crate::core::Bytes;

pub struct HexView;

impl HexView {
    pub const COLUMNS: usize = 18;

    pub fn row_count(len: usize) -> usize {
        len.div_ceil(16)
    }

    /// Blank over the offsets and the ASCII, `0`..`f` over the bytes.
    pub fn column_name(col: usize) -> String {
        if col == 0 || col == 17 { " ".to_string() } else { format!("{:x}", col - 1) }
    }

    /// "" past the end.
    pub fn value_at(data: &[u8], row: usize, col: usize) -> String {
        let base = row * 16;
        match col {
            0 => format!("{base:08x}"),
            17 => data.iter().skip(base).take(16).map(|&v| if (32..=126).contains(&v) { v as char } else { '.' }).collect(),
            _ => data.get(base + col - 1).map_or_else(String::new, |b| format!("{b:02x}")),
        }
    }

    pub fn is_cell_editable(editable: bool, len: usize, row: usize, col: usize) -> bool {
        editable && col != 0 && col != 17 && row * 16 + col - 1 < len
    }

    /// The low 8 bits of the number typed in hex. False, with nothing changed, when the cell holds no
    /// byte or the text is not hex.
    pub fn set_value_at(data: &mut [u8], row: usize, col: usize, text: &str) -> bool {
        let Some(idx) = (row * 16 + col).checked_sub(1).filter(|&i| i < data.len()) else { return false };
        match i32::from_str_radix(Bytes::trim(text), 16).ok() {
            Some(v) => {
                data[idx] = v as u8;
                true
            }
            None => false,
        }
    }
}
