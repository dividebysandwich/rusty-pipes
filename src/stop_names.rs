//! What only the name of a stop says, because organ files have no field for it.

/// Stops that beat against the others, as whole words
const BEATING: &[&str] = &[
    "celeste",
    "celestes",
    "celestis",
    "coelestis",
    "coeleste",
    "piffaro",
    "fiffaro",
    "biffara",
    "bifara",
    "unda",
    "schwebung",
];

/// Starts of words of what isn't made of pipes that play a melody
const EFFECTS: &[&str] = &[
    "tremul",
    "tremol",
    "glockensp",
    "glockchen",
    "zimbelst",
    "zymbelst",
    "cymbelst",
    "cimbelst",
    "cymbalst",
    "chimes",
    "nachtigal",
    "rossignol",
    "vogelges",
    "vogelsch",
    "vogelstimm",
    "donner",
    "pauke",
    "timpan",
    "tympan",
    "drum",
    "blower",
    "noise",
    "gerausch",
    "ambient",
    "kalkant",
];

const MIXTURES: &[&str] = &[
    "mixtur",
    "mikstur",
    "mistura",
    "scharf",
    "scharp",
    "scherp",
    "sharp",
    "zimbel",
    "zymbel",
    "cymbal",
    "cimbal",
    "cymbel",
    "cimbel",
    "plein jeu",
    "fourniture",
    "furniture",
    "ripieno",
    "sesquialt",
    "cornet",
    "kornet",
    "rausch",
    "tertian",
    "terzian",
    "acuta",
    "akuta",
    "progress",
    "aliquot",
    "fach",
    "rks",
    "ranks",
];

/// The number of ranks. "Principal II" may also be the second one.
const RANKS: &[&str] = &[
    "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii",
];

const FOOT_MARKS: &[char] = &['\'', '′', '’', '´', '`'];

const FRACTIONS: &[(char, &str)] = &[
    ('⅓', " 1/3"),
    ('⅔', " 2/3"),
    ('⅕', " 1/5"),
    ('⅗', " 3/5"),
    ('⅐', " 1/7"),
    ('½', " 1/2"),
];

/// Lower case, without the accents that the words above would have.
fn simplify(name: &str) -> String {
    let to_plain = |c| match c {
        'ä' | 'à' | 'á' | 'â' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ö' | 'ò' | 'ó' | 'ô' => 'o',
        'ü' | 'ù' | 'ú' | 'û' => 'u',
        other => other,
    };
    name.to_lowercase().chars().map(to_plain).collect()
}

/// "4f." or "4-5f." is the number of pipes for each key.
fn has_several_ranks(name: &str) -> bool {
    let is_count = |word: &str| {
        let count = word.trim_end_matches('.').strip_suffix('f');
        count.is_some_and(|count| {
            !count.is_empty() && count.chars().all(|c| c.is_ascii_digit() || c == '-')
        })
    };
    // The first word can be the number of the keyboard
    let is_roman = |word: &str| RANKS.contains(&word.trim_end_matches('.'));
    name.split_whitespace().any(is_count) || name.split_whitespace().skip(1).any(is_roman)
}

/// Whether a crescendo should leave the stop to the player.
pub fn is_special(name: &str) -> bool {
    let name = simplify(name);
    let mut words = name.split(|c: char| !c.is_alphanumeric());
    words.any(|word| BEATING.contains(&word) || EFFECTS.iter().any(|e| word.starts_with(e)))
        || name.contains("voce umana")
}

pub fn is_mixture(name: &str) -> bool {
    let name = simplify(name);
    MIXTURES.iter().any(|word| name.contains(word)) || has_several_ranks(&name)
}

/// The number at the end of a text, such as "2", "2/3" or "2 2/3".
fn parse_last_number(text: &str) -> Option<f32> {
    let is_part = |c: char| c.is_ascii_digit() || c == '/' || c.is_whitespace();
    let text = &text[text.trim_end_matches(is_part).len()..];
    let mut words = text.split_whitespace().rev();
    let last = words.next()?;
    let number = match last.split_once('/') {
        Some((above, below)) => {
            let (above, below): (f32, f32) = (above.parse().ok()?, below.parse().ok()?);
            let whole = words.next().and_then(|word| word.parse::<f32>().ok());
            whole.unwrap_or(0.0) + above / below
        }
        None => last.parse().ok()?,
    };
    (number.is_finite() && number > 0.0).then_some(number)
}

/// The length of the lowest pipe in feet, such as 2.67 in "Quinte 2 2/3'". The first one counts
/// if there are several.
pub fn find_length(name: &str) -> Option<f32> {
    let mut name = name.to_lowercase();
    for (fraction, digits) in FRACTIONS {
        name = name.replace(*fraction, digits);
    }
    let mut marks = name.match_indices(FOOT_MARKS);
    marks
        .find_map(|(end, _)| parse_last_number(&name[..end]))
        .or_else(|| {
            let units = ["feet", "foot", "ft.", "ft", "fuß", "fuss"];
            let name = name.trim_end();
            let text = units.iter().find_map(|unit| name.strip_suffix(unit));
            parse_last_number(text.unwrap_or(name)).filter(|length| *length <= 64.0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_mixtures() {
        for name in [
            "Mixtur major 4-5f. 2 2/3'",
            "Cornett 2-4 fach",
            "Scharff 4f. 1'",
            "Plein Jeu 2'",
            "Rauschquinte 2 2/3' u. 2'",
            "Solo Cornet V 8′",
            "Furniture IV 2'",
            "Cimbel III 1'",
            "Harmonia aetheria IV 2 2/3′",
        ] {
            assert!(is_mixture(name) && !is_special(name), "{}", name);
        }
        for name in [
            "Flûte harmonique 8'",
            "III Principal 8'",
            "Principal II 8'",
            "Quinte 2 2/3'",
        ] {
            assert!(!is_mixture(name), "{}", name);
        }
    }

    #[test]
    fn knows_stops_that_beat_and_effects() {
        for name in [
            "SW  Vox celeste 8'",
            "Voix céleste 8'",
            "Vox coelestis 8'",
            "Unda maris 8′",
            "Piffaro 8'",
            "Zimbelstern",
            "Cymbalstern",
            "Glockenspiel",
            "Tremulant",
        ] {
            assert!(is_special(name), "{}", name);
        }
        for name in [
            "Celestina 4'",
            "Glockengamba 8'",
            "Glockenflöte 4'",
            "Corno dolce 8'",
            "Vox humana 8'",
        ] {
            assert!(!is_special(name), "{}", name);
        }
    }

    #[test]
    fn reads_the_length() {
        let quint = Some(2.0 + 2.0 / 3.0);
        for (name, length) in [
            ("P  Untersatz 32'", Some(32.0)),
            ("Quinte 2 2/3′", quint),
            ("Nasart 2\u{2009}2/3′", quint),
            ("Quinte 2⅔'", quint),
            ("Quinte 2 2/3", quint),
            ("Rauschquinte 2 2/3' u. 2'", quint),
            ("Cornet a pavilon 1-8f. 8'", Some(8.0)),
            ("Hautbois d'amour 8'", Some(8.0)),
            ("Octave 4", Some(4.0)),
            ("Octave 4 ft", Some(4.0)),
            ("Octave 4ft.", Some(4.0)),
            ("Mixtur 5 fach", None),
            ("Principal", None),
        ] {
            assert_eq!(find_length(name), length, "{}", name);
        }
    }
}
