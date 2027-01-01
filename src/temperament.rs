//! Temperaments: how far each of the twelve notes is from where equal
//! temperament puts it.
//!
//! A temperament is given by its twelve fifths. Going up from C by pure
//! fifths ends a little above the C seven octaves higher (by the Pythagorean
//! comma), so some of the fifths have to be narrower than pure. Which ones,
//! and by how much, is what the temperaments differ in.

/// Cents of a pure fifth
const PURE_FIFTH: f64 = 701.955_000_865;
/// What twelve pure fifths overshoot seven octaves by
const PYTHAGOREAN_COMMA: f64 = 23.460_010_38;
/// What four pure fifths overshoot a pure major third (and two octaves) by
const SYNTONIC_COMMA: f64 = 21.506_289_6;

/// The notes in the order of the fifths, as semitones above C: each is a
/// fifth above the one before it, and C follows the last one (F).
const CIRCLE: [usize; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];

/// The place in the circle of the fifth from G sharp to E flat. In a
/// temperament whose other fifths don't add up, this one takes the rest.
const WOLF: usize = 8;

pub const EQUAL: &str = "equal";

/// The names that a temperament is chosen by, and what they are shown as.
pub const TEMPERAMENTS: [(&str, &str); 9] = [
    (EQUAL, "Equal"),
    ("werckmeister3", "Werckmeister III"),
    ("kirnberger3", "Kirnberger III"),
    ("vallotti", "Vallotti"),
    ("young", "Young"),
    ("kellner", "Kellner"),
    ("meantone6", "1/6 comma meantone"),
    ("meantone4", "1/4 comma meantone"),
    ("pythagorean", "Pythagorean"),
];

/// What a temperament is shown as.
pub fn title(name: &str) -> &'static str {
    let found = TEMPERAMENTS.iter().find(|(known, _)| *known == name);
    found.map_or("Equal", |(_, title)| title)
}

/// The name of the temperament after this one, and the first after the last.
pub fn next(name: &str) -> &'static str {
    let place = TEMPERAMENTS.iter().position(|(known, _)| *known == name);
    let next = place.map_or(0, |place| (place + 1) % TEMPERAMENTS.len());
    TEMPERAMENTS[next].0
}

/// How much narrower than pure each fifth of the circle is, in cents.
/// `None` for a temperament that isn't known.
fn narrowed_fifths(name: &str) -> Option<[f64; 12]> {
    let p = PYTHAGOREAN_COMMA;
    let s = SYNTONIC_COMMA;
    // The fifths at these places of the circle are narrowed by this much
    let narrow = |places: &[usize], by: f64| {
        let mut fifths = [0.0; 12];
        for place in places {
            fifths[*place] = by;
        }
        fifths
    };
    // All fifths but the wolf are narrowed by this much, and the wolf is
    // what is left
    let with_wolf = |by: f64| {
        let mut fifths = [by; 12];
        fifths[WOLF] = p - 11.0 * by;
        fifths
    };
    Some(match name {
        EQUAL => [p / 12.0; 12],
        // C-G, G-D, D-A and B-F sharp
        "werckmeister3" => narrow(&[0, 1, 2, 5], p / 4.0),
        // C-G, G-D, D-A and A-E give a pure third C-E; F sharp-C sharp takes the rest
        "kirnberger3" => {
            let mut fifths = narrow(&[0, 1, 2, 3], s / 4.0);
            fifths[6] = p - s;
            fifths
        }
        // The six fifths from F to B
        "vallotti" => narrow(&[11, 0, 1, 2, 3, 4], p / 6.0),
        // The six fifths from C to F sharp
        "young" => narrow(&[0, 1, 2, 3, 4, 5], p / 6.0),
        // C-G, G-D, D-A, A-E and B-F sharp
        "kellner" => narrow(&[0, 1, 2, 3, 5], p / 5.0),
        "meantone6" => with_wolf(s / 6.0),
        "meantone4" => with_wolf(s / 4.0),
        "pythagorean" => with_wolf(0.0),
        _ => return None,
    })
}

/// The cents that each note from C to B is above where equal temperament
/// puts it. The A is where it is in equal temperament, as that is the note
/// an organ is tuned from. `None` for a temperament that isn't known.
pub fn offsets(name: &str) -> Option<[f32; 12]> {
    let fifths = narrowed_fifths(name)?;
    let mut cents = [0.0f64; 12];
    let mut height = 0.0;
    for (place, note) in CIRCLE.iter().enumerate() {
        // Within the octave above C, and against its place in equal temperament
        cents[*note] = (height % 1200.0) - 100.0 * *note as f64;
        height += PURE_FIFTH - fifths[place];
    }
    let a = cents[9];
    Some(cents.map(|c| (c - a) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cents between two notes of a temperament, `semitones` apart.
    fn interval(name: &str, from: usize, semitones: usize) -> f32 {
        let offsets = offsets(name).unwrap();
        offsets[(from + semitones) % 12] - offsets[from] + 100.0 * semitones as f32
    }

    const PURE_THIRD: f32 = 386.314;

    #[test]
    fn equal_temperament_moves_nothing() {
        let offsets = offsets(EQUAL).unwrap();
        assert!(offsets.iter().all(|cents| cents.abs() < 0.001), "{:?}", offsets);
    }

    #[test]
    fn every_temperament_closes_and_keeps_its_a() {
        for (name, _) in TEMPERAMENTS {
            let fifths = narrowed_fifths(name).unwrap();
            let sum: f64 = fifths.iter().sum();
            assert!((sum - PYTHAGOREAN_COMMA).abs() < 1e-6, "{} {}", name, sum);
            let offsets = offsets(name).unwrap();
            assert_eq!(offsets[9], 0.0, "{}", name);
            assert!(offsets.iter().all(|cents| cents.abs() < 40.0), "{} {:?}", name, offsets);
        }
        assert_eq!(offsets("unknown"), None);
    }

    #[test]
    fn meantone_has_pure_thirds_and_a_wolf() {
        assert!((interval("meantone4", 0, 4) - PURE_THIRD).abs() < 0.01);
        assert!((interval("meantone4", 2, 4) - PURE_THIRD).abs() < 0.01);
        // The fifth from G sharp to E flat is far too wide
        assert!(interval("meantone4", 8, 7) > 735.0);
        assert!((interval("meantone4", 0, 7) - 696.58).abs() < 0.01);
    }

    #[test]
    fn pythagorean_has_pure_fifths() {
        for from in [0, 7, 2, 9, 4, 11, 6, 1, 3, 10, 5] {
            assert!((interval("pythagorean", from, 7) - 701.955).abs() < 0.01, "{}", from);
        }
        assert!((interval("pythagorean", 8, 7) - 678.495).abs() < 0.01);
    }

    #[test]
    fn well_temperaments_are_the_ones_in_the_books() {
        // Werckmeister III: C sharp 90.2, D 192.2, E 390.2, G 696.1 cents above C
        let above_c = |name: &str, note: usize| interval(name, 0, note);
        for (note, cents) in [(1, 90.225), (2, 192.18), (4, 390.225), (7, 696.09), (9, 888.27)] {
            assert!((above_c("werckmeister3", note) - cents).abs() < 0.01, "{}", note);
        }
        // Kirnberger III has a pure third on C
        assert!((above_c("kirnberger3", 4) - PURE_THIRD).abs() < 0.01);
        // Vallotti: thirds get wider from C (about 392) to F sharp (about 408)
        assert!((above_c("vallotti", 4) - 392.18).abs() < 0.01);
        assert!((interval("vallotti", 6, 4) - 407.82).abs() < 0.01);
        // Young is Vallotti a fifth higher
        assert!((interval("young", 7, 4) - above_c("vallotti", 4)).abs() < 0.01);
    }

    #[test]
    fn an_organ_is_retuned_pipe_by_pipe() {
        use crate::organ::{Organ, Pipe, Rank};
        let mut rank = Rank::default();
        // A C that is tuned to a temperament (and a little off), an A, and a
        // C that keeps the tuning of its recording
        for (note, tempered, detune) in [(60, true, 0.001), (69, true, 0.0), (72, false, 0.002)] {
            let mut pipe = Pipe::default();
            pipe.voicing.tempered_note = tempered.then_some(note);
            pipe.voicing.detune = detune;
            rank.pipes.insert(note, pipe);
        }
        let mut organ = Organ {
            ranks: [("1".to_string(), rank)].into(),
            ..Default::default()
        };
        let cents = |organ: &Organ, note: u8| {
            1200.0 * (1.0 + organ.ranks["1"].pipes[&note].voicing.detune).log2()
        };
        let before = cents(&organ, 60);
        organ.apply_temperament(EQUAL);
        organ.apply_temperament("unknown");
        assert_eq!(cents(&organ, 60), before);
        // In meantone the C is 10.3 cents higher against the A than in equal temperament
        organ.apply_temperament("meantone4");
        assert!((cents(&organ, 60) - before - 10.265).abs() < 0.01, "{}", cents(&organ, 60));
        assert_eq!(cents(&organ, 69), 0.0);
        assert_eq!(organ.ranks["1"].pipes[&72].voicing.detune, 0.002);
    }

    #[test]
    fn temperaments_follow_each_other() {
        assert_eq!(next(EQUAL), "werckmeister3");
        assert_eq!(next("pythagorean"), EQUAL);
        assert_eq!(next("unknown"), EQUAL);
        assert_eq!(title("meantone4"), "1/4 comma meantone");
    }
}
