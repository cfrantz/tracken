//! Fixed GM percussion map: key -> name, staff row, head shape, default voice.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadShape {
    Normal,
    X,
    CircleX,
    Diamond,
}

#[derive(Clone, Copy, Debug)]
pub struct DrumDef {
    pub key: u8,               // GM MIDI key (channel 9)
    pub name: &'static str,
    pub y: f32,                // staff-space y, pitch_y units (0.0 = top line)
    pub head: HeadShape,
    pub voice: u8,             // 0 = hands (up-stem), 1 = feet (down-stem)
}

pub const GM_DRUMS: [DrumDef; 47] = [
    DrumDef { key: 35, name: "Acoustic Bass Drum", y: 3.5, head: HeadShape::Normal, voice: 1 },
    DrumDef { key: 36, name: "Bass Drum 1", y: 3.5, head: HeadShape::Normal, voice: 1 },
    DrumDef { key: 37, name: "Side Stick", y: 1.5, head: HeadShape::X, voice: 0 },
    DrumDef { key: 38, name: "Acoustic Snare", y: 1.5, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 39, name: "Hand Clap", y: -2.5, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 40, name: "Electric Snare", y: 1.5, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 41, name: "Low Floor Tom", y: 3.0, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 42, name: "Closed Hi-Hat", y: -0.5, head: HeadShape::X, voice: 0 },
    DrumDef { key: 43, name: "High Floor Tom", y: 2.5, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 44, name: "Pedal Hi-Hat", y: 4.5, head: HeadShape::X, voice: 1 },
    DrumDef { key: 45, name: "Low Tom", y: 2.0, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 46, name: "Open Hi-Hat", y: -0.5, head: HeadShape::CircleX, voice: 0 },
    DrumDef { key: 47, name: "Low-Mid Tom", y: 1.0, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 48, name: "Hi-Mid Tom", y: 0.5, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 49, name: "Crash Cymbal 1", y: -1.0, head: HeadShape::X, voice: 0 },
    DrumDef { key: 50, name: "High Tom", y: 0.0, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 51, name: "Ride Cymbal 1", y: 0.0, head: HeadShape::X, voice: 0 },
    DrumDef { key: 52, name: "Chinese Cymbal", y: -2.5, head: HeadShape::X, voice: 0 },
    DrumDef { key: 53, name: "Ride Bell", y: 0.0, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 54, name: "Tambourine", y: -1.5, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 55, name: "Splash Cymbal", y: -2.0, head: HeadShape::X, voice: 0 },
    DrumDef { key: 56, name: "Cowbell", y: -1.0, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 57, name: "Crash Cymbal 2", y: -1.5, head: HeadShape::X, voice: 0 },
    DrumDef { key: 58, name: "Vibraslap", y: -2.0, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 59, name: "Ride Cymbal 2", y: 0.0, head: HeadShape::X, voice: 0 },
    DrumDef { key: 60, name: "Hi Bongo", y: 5.0, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 61, name: "Low Bongo", y: 5.5, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 62, name: "Mute Hi Conga", y: 6.0, head: HeadShape::X, voice: 0 },
    DrumDef { key: 63, name: "Open Hi Conga", y: 6.0, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 64, name: "Low Conga", y: 6.5, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 65, name: "High Timbale", y: 7.0, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 66, name: "Low Timbale", y: 7.5, head: HeadShape::Normal, voice: 0 },
    DrumDef { key: 67, name: "High Agogo", y: -3.0, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 68, name: "Low Agogo", y: -3.0, head: HeadShape::X, voice: 0 },
    DrumDef { key: 69, name: "Cabasa", y: -3.5, head: HeadShape::X, voice: 0 },
    DrumDef { key: 70, name: "Maracas", y: -3.5, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 71, name: "Short Whistle", y: -4.0, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 72, name: "Long Whistle", y: -4.0, head: HeadShape::CircleX, voice: 0 },
    DrumDef { key: 73, name: "Short Guiro", y: -4.5, head: HeadShape::X, voice: 0 },
    DrumDef { key: 74, name: "Long Guiro", y: -4.5, head: HeadShape::CircleX, voice: 0 },
    DrumDef { key: 75, name: "Claves", y: -5.0, head: HeadShape::X, voice: 0 },
    DrumDef { key: 76, name: "Hi Wood Block", y: -5.0, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 77, name: "Low Wood Block", y: -5.5, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 78, name: "Mute Cuica", y: -5.5, head: HeadShape::X, voice: 0 },
    DrumDef { key: 79, name: "Open Cuica", y: -5.5, head: HeadShape::CircleX, voice: 0 },
    DrumDef { key: 80, name: "Mute Triangle", y: -6.0, head: HeadShape::Diamond, voice: 0 },
    DrumDef { key: 81, name: "Open Triangle", y: -6.0, head: HeadShape::CircleX, voice: 0 },
];

pub fn drum(key: i32) -> Option<&'static DrumDef> {
    if (35..=81).contains(&key) {
        Some(&GM_DRUMS[(key - 35) as usize])
    } else {
        None
    }
}

pub fn drum_y(key: i32) -> f32 {
    drum(key).map(|d| d.y).unwrap_or(2.0)
}

pub fn drum_head(key: i32) -> HeadShape {
    drum(key).map(|d| d.head).unwrap_or(HeadShape::X)
}

pub fn step(key: i32, delta: i32) -> i32 {
    let mut ordering = GM_DRUMS.to_vec();
    ordering.sort_by(|a, b| {
        b.y.partial_cmp(&a.y)
            .unwrap()
            .then_with(|| a.key.cmp(&b.key))
    });

    let start_idx = if let Some(idx) = ordering.iter().position(|d| d.key as i32 == key) {
        idx
    } else {
        let target_y = drum_y(key);
        let mut best_idx = 0;
        let mut min_diff = f32::MAX;
        for (i, d) in ordering.iter().enumerate() {
            let diff = (d.y - target_y).abs();
            if diff < min_diff {
                min_diff = diff;
                best_idx = i;
            }
        }
        best_idx
    };

    let target_idx = (start_idx as i32 + delta).max(0).min(ordering.len() as i32 - 1);
    ordering[target_idx as usize].key as i32
}

pub const CURATED: [u8; 16] = [
    36, 38, 37, 42, 44, 46, 45, 48, 50, 49, 51, 53, 52, 56, 39, 54,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gm_drums_table_invariants() {
        // Table covers 35..=81 exactly once, ascending
        assert_eq!(GM_DRUMS.len(), 47);
        for i in 0..47 {
            let expected_key = (35 + i) as u8;
            assert_eq!(GM_DRUMS[i].key, expected_key);
            assert!(GM_DRUMS[i].voice == 0 || GM_DRUMS[i].voice == 1);
        }

        // Every CURATED key resolves
        for &key in &CURATED {
            assert!(drum(key as i32).is_some());
        }

        // drum_y and drum_head fall back correctly for keys 0 and 127
        assert_eq!(drum_y(0), 2.0);
        assert_eq!(drum_y(127), 2.0);
        assert_eq!(drum_head(0), HeadShape::X);
        assert_eq!(drum_head(127), HeadShape::X);
    }

    #[test]
    fn step_tests() {
        // step(38, 1) moves snare toward higher rows
        let next_key = step(38, 1);
        let start_y = drum_y(38);
        let next_y = drum_y(next_key);
        // Snare is at y=1.5. Higher row means y <= 1.5.
        // Let's verify that stepping forward moves towards a higher row (smaller or equal y, or if equal, next key).
        // Since we sort by y descending, smaller y comes later. Index of 38 increases by 1, so the new element's y should be <= 1.5.
        assert!(next_y <= start_y);

        // Repeated stepping never leaves 35..=81
        let mut k = 38;
        for _ in 0..100 {
            k = step(k, 1);
            assert!((35..=81).contains(&k));
        }
        for _ in 0..100 {
            k = step(k, -1);
            assert!((35..=81).contains(&k));
        }

        // Stepping from an unmapped key lands on a mapped key
        let landed_key = step(30, 0);
        assert!((35..=81).contains(&landed_key));

        // Stepping past both ends clamps
        let mut ordering = GM_DRUMS.to_vec();
        ordering.sort_by(|a, b| {
            b.y.partial_cmp(&a.y)
                .unwrap()
                .then_with(|| a.key.cmp(&b.key))
        });
        let bottom_key = ordering.first().unwrap().key as i32;
        let top_key = ordering.last().unwrap().key as i32;

        // Step past bottom clamps
        assert_eq!(step(bottom_key, -1), bottom_key);
        assert_eq!(step(bottom_key, -100), bottom_key);

        // Step past top clamps
        assert_eq!(step(top_key, 1), top_key);
        assert_eq!(step(top_key, 100), top_key);
    }
}
