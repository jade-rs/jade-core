//! Keep the first drawing of overprinted text without scanning distant rows.

use std::collections::BTreeMap;

const BAND_HEIGHT: f64 = 8.0;
const INDEX_AT: usize = 32;

#[derive(Clone, Copy)]
pub(super) struct Position {
    x: f64,
    y: f64,
    size: f64,
}

impl Position {
    fn matches(self, earlier: Self, near: f64) -> bool {
        (earlier.size - self.size).abs() < 0.5
            && (earlier.x - self.x).abs() < near
            && (earlier.y - self.y).abs() < near
    }
}

pub(super) enum Locations {
    Few(Vec<Position>),
    ByBand(BTreeMap<i64, Vec<Position>>),
}

impl Default for Locations {
    fn default() -> Self {
        Self::Few(Vec::new())
    }
}

impl Locations {
    /// Returns whether this location survives and records just the surviving draws.
    pub(super) fn retain(&mut self, x: f64, y: f64, size: f64) -> bool {
        let position = Position { x, y, size };
        let near = size.max(1.0) * 0.2;
        let matches = |old: &Position| position.matches(*old, near);
        match self {
            Self::Few(draws) => {
                if draws.iter().any(matches) {
                    return false;
                }
                draws.push(position);
                if draws.len() == INDEX_AT {
                    let mut indexed = BTreeMap::<_, Vec<_>>::new();
                    for draw in draws.drain(..) {
                        indexed.entry(band(draw.y)).or_default().push(draw);
                    }
                    *self = Self::ByBand(indexed);
                }
            }
            Self::ByBand(draws) => {
                // Enumerate occupied bands only. Large text may span many rows.
                if draws
                    .range(band(y - near)..=band(y + near))
                    .any(|(_, positions)| positions.iter().any(matches))
                {
                    return false;
                }
                draws.entry(band(y)).or_default().push(position);
            }
        }
        true
    }
}

fn band(y: f64) -> i64 {
    (y / BAND_HEIGHT).floor() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_locations_match_linear_deduplication_in_drawing_order() {
        let mut indexed = Locations::default();
        let mut earlier = Vec::new();
        // Mix nearby baseline bands, overprints within tolerance, and
        // distinct text at the same coordinates in several sizes.
        let positions = (0..400).flat_map(|n| {
            let x = (n % 29) as f64 * 5.0 - 12.0;
            let y = ((97 * n) % 173) as f64 * BAND_HEIGHT - 0.25;
            [
                Position { x, y, size: 9.0 },
                Position {
                    x: x + 0.4,
                    y: y + 0.5,
                    size: 9.25,
                },
                Position {
                    x,
                    y: y + 0.4,
                    size: 9.5,
                },
                Position {
                    x,
                    y: y + 44.0,
                    size: 240.0,
                },
            ]
        });
        for position in positions {
            let near = position.size.max(1.0) * 0.2;
            let fresh = !earlier.iter().any(|&first| position.matches(first, near));
            assert_eq!(indexed.retain(position.x, position.y, position.size), fresh);
            if fresh {
                earlier.push(position);
            }
        }
        assert!(matches!(indexed, Locations::ByBand(_)));
    }
}
