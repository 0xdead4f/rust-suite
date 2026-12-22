//! At the smallest font every measurement is as it was taken, and a larger one makes room for itself.

use rustsuite_ui::theme::flat_table;
use rustsuite_ui::{theme, ui};

#[test]
fn at_the_smallest_size_every_measurement_is_as_it_was_taken() {
    // The font size is read once, so set it first.
    let settings = std::env::temp_dir().join("rustsuite-ui-font-sizing-test.json");
    // SAFETY: this is the binary's only test, and nothing else has started reading the environment
    // yet.
    unsafe {
        std::env::set_var("RUSTSUITE_FONT_SIZE", "11");
        std::env::set_var("RUSTSUITE_SCALE", "1");
        std::env::set_var("RUSTSUITE_SETTINGS", &settings);
    }
    assert_eq!(theme::font_size(), theme::DEFAULT_FONT_SIZE, "the tests run at the smallest size");
    assert_eq!(ui::font_growth(), 0, "no growth");
    assert_eq!(ui::tall(22.0), 22.0, "a row");
    assert_eq!(ui::roomy(25.0), 25.0, "a heading row");
    assert_eq!(ui::wide(420.0), 420.0, "a table");
    assert_eq!(ui::em(314.0), 314.0, "a field");
    assert_eq!(ui::button_block(1), (87.0, 22.0), "a button's width and height");
    assert_eq!((flat_table::row_height(), flat_table::header_height()), (18.0, 25.0), "a table's row and heading");
    for size in [11, 12, 13, 16, 22, 33] {
        let line = size as f32 * 1.618;
        assert!(flat_table::row_height_at(size) >= line, "a table row at {size}px holds its line of {line}");
    }
}
