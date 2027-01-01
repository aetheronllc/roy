//! Squeezes a torrent's piece bitmap into a fixed number of cells for drawing.

/// The cell holds no wanted pieces (files the user left out).
pub const SKIPPED: u8 = 255;
/// Every wanted piece in the cell is here.
pub const FULL: u8 = 254;

/// One byte per cell: 0..=254 is the share of wanted pieces we have, 255 is skipped.
/// A cell is only `FULL` when complete, and only 0 when empty.
pub fn cells(have: &[bool], wanted: &[bool], max: usize) -> Vec<u8> {
    let n = have.len();
    let count = n.min(max);
    (0..count)
        .map(|c| {
            let (from, to) = (c * n / count, (c + 1) * n / count);
            let (mut got, mut want) = (0usize, 0usize);
            for p in from..to {
                if wanted[p] {
                    want += 1;
                    got += have[p] as usize;
                }
            }
            match (got, want) {
                (_, 0) => SKIPPED,
                (0, _) => 0,
                (g, w) if g == w => FULL,
                (g, w) => (g * FULL as usize / w).clamp(1, FULL as usize - 1) as u8,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_cell_per_piece_when_it_fits() {
        assert_eq!(
            cells(&[true, false, true], &[true, true, false], 10),
            [FULL, 0, SKIPPED]
        );
    }

    #[test]
    fn squeezes_without_losing_pieces() {
        let have: Vec<bool> = (0..1000).map(|i| i < 500).collect();
        let c = cells(&have, &[true; 1000], 7);
        assert_eq!(c.len(), 7);
        assert_eq!(&c[..3], [FULL; 3]);
        assert!(c[3] > 0 && c[3] < FULL);
        assert_eq!(&c[4..], [0; 3]);
    }

    #[test]
    fn nearly_full_is_not_full() {
        let mut have = vec![true; 100_000];
        have[5] = false;
        assert_eq!(cells(&have, &vec![true; 100_000], 1), [FULL - 1]);
    }

    #[test]
    fn empty_torrent() {
        assert!(cells(&[], &[], 10).is_empty());
    }
}
