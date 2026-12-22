//! Project records the Java build wrote are refused, and told from corrupt ones.

use rustsuite_core::core::{InvalidClass, ProjectObjectFilter};
use serde_json::Value;

#[test]
fn a_record_the_java_build_wrote_does_not_get_past_the_filter() {
    // A Java serialization stream: magic, version 5, then an object.
    let java = [0xAC, 0xED, 0x00, 0x05, 0x73, 0x72, 0x00, 0x01, b'X'];
    for e in [ProjectObjectFilter::for_index::<Value>(&java).unwrap_err(), ProjectObjectFilter::check_snapshot(&java, 7).unwrap_err()] {
        let refused = InvalidClass::of(&e).expect("refused, not merely corrupt");
        assert_eq!(refused.reason, ProjectObjectFilter::JAVA_RECORD);
    }
    let e = ProjectObjectFilter::check_snapshot(b"{\"not json", 1).unwrap_err();
    assert!(InvalidClass::of(&e).is_none(), "corrupt, not refused");
}
