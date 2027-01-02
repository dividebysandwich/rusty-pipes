//! How things are worded. Translated texts are passed in, so that nothing
//! here needs a browser.

use crate::api::{Language, MidiDevice, Stop};

// Keep in sync with organ_grandorgue.rs::infer_division_from_name and
// organ_hauptwerk.rs::get_division_prefix.
const DIVISION_NAMES: &[(&str, &str)] = &[
    ("HW", "Hauptwerk"),
    ("SW", "Swell"),
    ("Pos", "Positiv"),
    ("BW", "Brustwerk"),
    ("OW", "Oberwerk"),
    ("So", "Solo"),
    ("P", "Pedal"),
    ("Ped", "Pedal"),
    ("GO", "Grand'Organo"),
    ("PT", "Positivo Tergale"),
    ("Gt", "Great"),
    ("Ch", "Choir"),
];

/// The heading of a division. `default` is the one for stops without a division.
pub fn division_name(id: &str, default: &str) -> String {
    if id.is_empty() {
        return default.to_string();
    }
    match DIVISION_NAMES.iter().find(|(short, _)| *short == id) {
        Some((_, name)) => format!("{name} ({id})"),
        None => id.to_string(),
    }
}

/// The name of a stop without the division in front of it.
pub fn stop_name(stop: &Stop) -> &str {
    let name = stop.name.as_str();
    if stop.division.is_empty() {
        return name;
    }
    let Some(rest) = name.trim_start().strip_prefix(stop.division.as_str()) else {
        return name;
    };
    let is_separator = |c: char| c.is_whitespace() || c == '.' || c == ':';
    if rest.starts_with(is_separator) {
        rest.trim_start_matches(is_separator)
    } else {
        name
    }
}

/// The divisions in the order of the organ, with the places of their stops in `stops`.
pub fn group_stops(stops: &[Stop]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (place, stop) in stops.iter().enumerate() {
        match groups
            .iter_mut()
            .find(|(division, _)| *division == stop.division)
        {
            Some((_, places)) => places.push(place),
            None => groups.push((stop.division.clone(), vec![place])),
        }
    }
    groups
}

pub fn file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    if size < KB {
        format!("{bytes} B")
    } else if size < KB * KB {
        format!("{:.1} KB", size / KB)
    } else if size < KB * KB * KB {
        format!("{:.1} MB", size / (KB * KB))
    } else {
        format!("{:.2} GB", size / (KB * KB * KB))
    }
}

/// The channels that a device maps to another one, counted from 1, e.g.
/// "1→4, 3→1". Empty when every channel stays what it is.
pub fn mapping_changes(device: &MidiDevice) -> String {
    let changes: Vec<String> = device
        .complex_mapping
        .iter()
        .enumerate()
        .filter(|(channel, target)| *channel != **target as usize)
        .map(|(channel, target)| format!("{}→{}", channel + 1, target + 1))
        .collect();
    changes.join(", ")
}

/// The language of a locale: system locales like "de-DE" find "de".
pub fn find_language<'a>(locale: &str, languages: &'a [Language]) -> Option<&'a str> {
    let code = locale.to_lowercase();
    let prefix = code.split('-').next().unwrap_or_default();
    let find = |wanted: &str| {
        languages
            .iter()
            .find(|l| l.code.to_lowercase() == wanted)
            .map(|l| l.code.as_str())
    };
    find(&code).or_else(|| find(prefix))
}

/// The last part of a path, whichever way its separators lean.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(name: &str, division: &str) -> Stop {
        Stop {
            index: 0,
            name: name.to_string(),
            division: division.to_string(),
            active_channels: Vec::new(),
        }
    }

    #[test]
    fn the_division_is_removed_from_the_name() {
        assert_eq!(stop_name(&stop("HW Principal 8'", "HW")), "Principal 8'");
        assert_eq!(stop_name(&stop("P. Subbass 16'", "P")), "Subbass 16'");
        assert_eq!(stop_name(&stop("Principal 8'", "P")), "Principal 8'");
        assert_eq!(stop_name(&stop("Gedackt 8'", "")), "Gedackt 8'");
        assert_eq!(stop_name(&stop("HW", "HW")), "HW");
    }

    #[test]
    fn stops_are_grouped_by_division_in_the_order_of_the_organ() {
        let stops = [
            stop("Principal", "HW"),
            stop("Gedackt", ""),
            stop("Octave", "HW"),
        ];
        let groups = group_stops(&stops);
        assert_eq!(
            groups,
            vec![("HW".to_string(), vec![0, 2]), (String::new(), vec![1])]
        );
        assert_eq!(division_name("HW", "Stops"), "Hauptwerk (HW)");
        assert_eq!(division_name("", "Stops"), "Stops");
        assert_eq!(division_name("Echo", "Stops"), "Echo");
    }

    #[test]
    fn the_mapping_of_a_device_counts_channels_from_1() {
        let mut device = MidiDevice {
            name: "Piano".to_string(),
            enabled: true,
            mapping_mode: "Complex".to_string(),
            simple_target_channel: 1,
            complex_mapping: vec![0, 1, 2],
        };
        assert_eq!(mapping_changes(&device), "");
        device.complex_mapping = vec![3, 1, 0];
        assert_eq!(mapping_changes(&device), "1→4, 3→1");
    }

    #[test]
    fn file_sizes_are_readable() {
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(1536), "1.5 KB");
        assert_eq!(file_size(3 * 1024 * 1024 * 1024), "3.00 GB");
    }

    #[test]
    fn a_system_locale_finds_its_language() {
        let languages: Vec<Language> = ["en", "de", "pt-BR"]
            .iter()
            .map(|code| Language {
                code: code.to_string(),
                native_name: code.to_string(),
                flag: String::new(),
            })
            .collect();
        assert_eq!(find_language("de-DE", &languages), Some("de"));
        assert_eq!(find_language("pt-br", &languages), Some("pt-BR"));
        assert_eq!(find_language("xx", &languages), None);
    }

    #[test]
    fn file_names_are_found_in_paths_of_any_system() {
        assert_eq!(file_name("/srv/reverb/church.wav"), "church.wav");
        assert_eq!(file_name(r"C:\Reverb\church.wav"), "church.wav");
        assert_eq!(file_name("church.wav"), "church.wav");
    }
}
