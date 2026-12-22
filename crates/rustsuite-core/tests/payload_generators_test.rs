use rustsuite_core::intruder::{BitFlipperGenerator, CharacterBlocksGenerator, CharacterFrobberGenerator, CustomIteratorGenerator};

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn custom_iterator_pairs_every_item_with_its_separators_fastest_on_the_right() {
    let out = CustomIteratorGenerator::combine(&[v(&["a", "b"]), v(&[]), v(&["1", "2"])], &v(&["@", ".", ""]), 100);
    assert_eq!(out, v(&["a@1", "a@2", "b@1", "b@2"]), "empty position skipped with its separator");
    assert!(CustomIteratorGenerator::combine(&[v(&[]), v(&[])], &v(&["", ""]), 100).is_empty(), "nothing to iterate");
    assert_eq!(CustomIteratorGenerator::combine(&[v(&["x", "y", "z"])], &v(&[","]), 2).len(), 2, "capped");
}

#[test]
fn character_blocks_repeat_the_base_string_across_a_length_range() {
    let out = CharacterBlocksGenerator::blocks("AB", 2, 6, 2, 100, false);
    assert_eq!(out, v(&["AB", "ABAB", "ABABAB"]), "lengths 2, 4, 6");
    assert_eq!(out[2].chars().count(), 6, "exact length even when not a multiple of the base");
    assert_eq!(CharacterBlocksGenerator::blocks("A", 0, 0, 1, 100, false), v(&[""]), "zero length");
    assert!(CharacterBlocksGenerator::blocks("", 1, 9, 1, 100, false).is_empty(), "no base, no blocks");
    assert!(CharacterBlocksGenerator::blocks("A", 9, 1, 1, 100, false).is_empty(), "max below min");
}

#[test]
fn character_frobber_raises_one_characters_code_per_variant() {
    assert_eq!(CharacterFrobberGenerator::frob("Abz"), v(&["Bbz", "Acz", "Ab{"]), "each position in turn");
    assert_eq!(CharacterFrobberGenerator::frob("ÿ")[0], "\u{0000}", "wraps within a byte");
    assert!(CharacterFrobberGenerator::frob("").is_empty(), "empty value");
}

#[test]
fn bit_flipper_flips_each_selected_bit_of_every_byte() {
    let all = BitFlipperGenerator::flip("A", false, 0xff);
    assert_eq!(all.len(), 8, "eight bits of one byte");
    assert_eq!(all[0], "@", "'A' 0x41 flip bit 0 -> 0x40");
    assert_eq!(BitFlipperGenerator::flip("A", false, 0x01), v(&["@"]), "only the chosen bit");
    assert_eq!(BitFlipperGenerator::flip("41", true, 0x01), v(&["40"]), "hex in, hex out");
    assert!(BitFlipperGenerator::flip("xyz", true, 0xff).is_empty(), "invalid hex gives nothing");
}
