use office_wasm::{byte_offset, utf16_offset};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn utf16_offset_never_panics_and_inverts_byte_offset_on_boundaries(
        text in "\\PC{0,64}",
        offsets in prop::collection::vec(any::<u32>(), 1..=16),
    ) {
        let total_utf16 = text.encode_utf16().count() as u32;
        for offset in offsets {
            let u16_pos = utf16_offset(&text, offset);
            prop_assert!(u16_pos <= total_utf16);
        }
        // Monotonicity across every byte position 0..=text.len().
        let mut prev = 0u32;
        for b in 0..=text.len() {
            let cur = utf16_offset(&text, b as u32);
            prop_assert!(cur >= prev);
            prev = cur;
        }
        prop_assert_eq!(prev, total_utf16);

        // Exact round-trip on every valid char boundary.
        for (i, _) in text.char_indices() {
            let u = utf16_offset(&text, i as u32);
            prop_assert_eq!(byte_offset(&text, u), i as u32);
        }
        prop_assert_eq!(byte_offset(&text, total_utf16), text.len() as u32);
    }
}
