use std::cmp::{Ordering, Reverse};

// Excel compares these ASCII symbols before digits and letters.
// Apostrophes and hyphens break ties after the main comparison.
const PRIMARY_ORDER: &[u8] = b" !\"#$%&()*,./:;?@[]^_`{|}~+<=>0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

const PRIMARY_WEIGHTS: [u8; 128] = {
    let mut weights = [0; 128];
    let mut index = 0;
    while index < PRIMARY_ORDER.len() {
        let byte = PRIMARY_ORDER[index];
        let weight = (index + 1) as u8;
        weights[byte as usize] = weight;
        if byte >= b'A' && byte <= b'Z' {
            weights[byte.to_ascii_lowercase() as usize] = weight;
        }
        index += 1;
    }
    weights
};

pub(super) fn supports(text: &str) -> bool {
    // Backslash has a different position in Japanese and English collation.
    text.bytes()
        .all(|byte| matches!(byte, b' '..=b'[' | b']'..=b'~'))
}

fn primary_weights(text: &str) -> impl Iterator<Item = u8> + '_ {
    text.bytes().filter_map(|byte| {
        let weight = PRIMARY_WEIGHTS[usize::from(byte)];
        (weight != 0).then_some(weight)
    })
}

fn deferred_marks(text: &str) -> impl Iterator<Item = (Reverse<usize>, u8)> + '_ {
    text.bytes()
        .scan(0, |offset, byte| {
            if matches!(byte, b'\'' | b'-') {
                Some(Some((Reverse(*offset), byte)))
            } else {
                *offset += 1;
                Some(None)
            }
        })
        .flatten()
}

pub(super) fn compare(left: &str, right: &str) -> Ordering {
    primary_weights(left)
        .cmp(primary_weights(right))
        .then_with(|| deferred_marks(left).cmp(deferred_marks(right)))
}
