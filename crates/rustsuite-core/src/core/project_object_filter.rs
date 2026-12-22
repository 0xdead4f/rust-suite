use serde::de::{DeserializeOwned, IgnoredAny};
use std::fmt;
use std::io;

/// Reads project records as JSON and refuses those the Java build wrote.
pub struct ProjectObjectFilter;

/// A record refused, as opposed to a corrupt one. Travels inside an [`io::Error`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidClass {
    pub reason: String,
}

impl InvalidClass {
    pub fn of(e: &io::Error) -> Option<&InvalidClass> {
        e.get_ref()?.downcast_ref::<InvalidClass>()
    }
}

impl fmt::Display for InvalidClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for InvalidClass {}

impl ProjectObjectFilter {
    pub const JAVA_RECORD: &'static str = "This project file was saved by the Java version, which RustSuite cannot open.";

    pub fn for_index<T: DeserializeOwned>(data: &[u8]) -> io::Result<T> {
        refuse_java(data)?;
        serde_json::from_slice(data).map_err(io::Error::from)
    }

    /// Fails if anything in the first `objects` values is refused or malformed.
    pub fn check_snapshot(block: &[u8], objects: usize) -> io::Result<()> {
        refuse_java(block)?;
        let mut values = serde_json::Deserializer::from_slice(block).into_iter::<IgnoredAny>();
        for _ in 0..objects {
            match values.next() {
                Some(v) => {
                    v.map_err(io::Error::from)?;
                }
                None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the snapshot ends early")),
            }
        }
        Ok(())
    }
}

fn refuse_java(data: &[u8]) -> io::Result<()> {
    // The magic of a Java serialization stream.
    if data.starts_with(&[0xAC, 0xED]) {
        let refused = InvalidClass { reason: ProjectObjectFilter::JAVA_RECORD.to_string() };
        return Err(io::Error::new(io::ErrorKind::InvalidData, refused));
    }
    Ok(())
}
