//! How things are worded. Translated texts are passed in, so that nothing
//! here needs a browser.

use crate::shared::api::{MidiDevice, MidiFile, Recording, RecordingKind, Stop};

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

/// The title of a recording, or the name of the file without its extension.
pub fn file_title(file: &MidiFile, recordings: &[Recording], untitled: &str) -> String {
    match recordings.iter().find(|r| r.name == file.name) {
        Some(recording) => recording_title(recording, untitled),
        None => split_extension(&file.name).0.to_string(),
    }
}

/// 1:05, or 1:02:05 from an hour on.
pub fn duration(seconds: u32) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn split_extension(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or((name, ""))
}

/// The organ of a recording, if its file has a name that Rusty Pipes gives.
fn recorded_organ(name: &str) -> Option<&str> {
    let stem = split_extension(name).0;
    let stem = stem.strip_suffix("_virtual").unwrap_or(stem);
    let time = "_0000-00-00_00-00-00";
    let (organ, end) = stem.split_at_checked(stem.len().checked_sub(time.len())?)?;
    let fits = |(c, t): (char, char)| if t == '0' { c.is_ascii_digit() } else { c == t };
    end.chars().zip(time.chars()).all(fits).then_some(organ)
}

/// The title that the user gave, or else the name of a file that Rusty Pipes didn't name.
pub fn recording_title(recording: &Recording, untitled: &str) -> String {
    let Recording { name, title, .. } = recording;
    match (title, recorded_organ(name)) {
        (Some(title), _) => title.clone(),
        (None, Some(_)) => untitled.to_string(),
        (None, None) => split_extension(name).0.to_string(),
    }
}

/// The name for a downloaded recording: its title, if it has one.
pub fn download_name(recording: &Recording) -> String {
    let Recording { name, title, .. } = recording;
    match title {
        Some(title) => format!("{title}.{}", split_extension(name).1),
        None => name.clone(),
    }
}

/// Kind, size, length and organ.
pub fn recording_details(recording: &Recording) -> String {
    let kind = match recording.kind {
        RecordingKind::Midi => "MIDI".to_string(),
        RecordingKind::Audio => split_extension(&recording.name).1.to_uppercase(),
    };
    let organ = recorded_organ(&recording.name).map(str::to_string);
    let parts = [
        Some(kind),
        Some(file_size(recording.size)),
        recording.duration.map(duration),
        organ,
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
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
    fn recordings_are_described_by_their_title_and_their_file() {
        let mut recording = Recording {
            name: "St. Anna_2027-01-02_11-52-39.flac".to_string(),
            title: None,
            kind: RecordingKind::Audio,
            size: 2048,
            modified: 0.0,
            duration: Some(3725),
        };
        let title = |recording: &Recording| recording_title(recording, "Untitled");
        assert_eq!(title(&recording), "Untitled");
        assert_eq!(download_name(&recording), recording.name);
        let details = recording_details(&recording);
        assert_eq!(details, "FLAC · 2.0 KB · 1:02:05 · St. Anna");

        recording.title = Some("Präludium".to_string());
        assert_eq!(title(&recording), "Präludium");
        assert_eq!(download_name(&recording), "Präludium.flac");

        recording = Recording {
            name: "Ä-Orgel_2027-01-02_11-52-39_virtual.mid".to_string(),
            title: None,
            kind: RecordingKind::Midi,
            duration: Some(65),
            ..recording
        };
        assert_eq!(title(&recording), "Untitled");
        let details = recording_details(&recording);
        assert_eq!(details, "MIDI · 2.0 KB · 1:05 · Ä-Orgel");

        recording.name = "Übung ä.mid".to_string();
        recording.duration = None;
        assert_eq!(title(&recording), "Übung ä");
        assert_eq!(recording_details(&recording), "MIDI · 2.0 KB");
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
    fn file_names_are_found_in_paths_of_any_system() {
        assert_eq!(file_name("/srv/reverb/church.wav"), "church.wav");
        assert_eq!(file_name(r"C:\Reverb\church.wav"), "church.wav");
        assert_eq!(file_name("church.wav"), "church.wav");
    }
}
