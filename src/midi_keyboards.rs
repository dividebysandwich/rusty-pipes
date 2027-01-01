//! Real keyboards, which are told apart to play the manuals they are assigned to.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use crate::config::stable_midi_name;

/// A real keyboard. The channel is the one the device sends, because several
/// keyboards of a console often share one device and only differ in their channel.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct KeyboardInput {
    /// The name of the MIDI port, which can tell equal devices apart.
    pub port: String,
    pub channel: u8,
}

impl KeyboardInput {
    pub fn new(port: &str, channel: u8) -> Self {
        Self {
            port: port.to_string(),
            channel,
        }
    }

    /// The name without the number of the port.
    pub fn device_name(&self) -> &str {
        stable_midi_name(&self.port)
    }
}

/// Where a MIDI message comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiSource {
    /// The channel after the mapping of the device, or that of a MIDI file.
    pub channel: u8,
    /// `None` for a MIDI file.
    pub keyboard: Option<KeyboardInput>,
    /// Whether its notes can switch learned controls.
    pub has_controls: bool,
}

impl From<u8> for MidiSource {
    fn from(channel: u8) -> Self {
        Self {
            channel,
            keyboard: None,
            has_controls: true,
        }
    }
}

/// The channel that the notes of assigned keyboards are recorded on, which is the one
/// of their manual. Shared with the MIDI inputs.
pub type RecordingChannels = Arc<Mutex<Vec<(KeyboardInput, u8)>>>;

/// Finds devices again that got another port number. `ports` are all connected ones,
/// `new_ports` those that were connected just now. Returns whether anything changed.
pub fn sync_keyboards(
    keyboards: &mut [Option<KeyboardInput>],
    ports: &[String],
    new_ports: &[String],
) -> bool {
    let assigned: BTreeSet<&String> = keyboards.iter().flatten().map(|k| &k.port).collect();
    let is_gone = |port: &&&String| !ports.contains(port);
    let mut gone: Vec<&String> = assigned.iter().filter(is_gone).copied().collect();
    let mut found: Vec<&String> = new_ports.iter().filter(|p| !assigned.contains(p)).collect();
    // Equal devices usually keep their order
    gone.sort_by_key(|port| port_number(port));
    found.sort_by_key(|port| port_number(port));
    let mut renamed: HashMap<String, String> = HashMap::new();
    for port in found {
        let is_same = |old: &&String| stable_midi_name(old) == stable_midi_name(port);
        if let Some(index) = gone.iter().position(is_same) {
            renamed.insert(gone.remove(index).clone(), port.clone());
        }
    }
    for keyboard in keyboards.iter_mut().flatten() {
        if let Some(port) = renamed.get(&keyboard.port) {
            keyboard.port = port.clone();
        }
    }
    !renamed.is_empty()
}

/// The numbers that ALSA appends to the name of a port ("Piano MIDI 1 16:0").
fn port_number(port: &str) -> Option<(u32, u32)> {
    let (client, port) = port.rsplit_once(' ')?.1.split_once(':')?;
    Some((client.parse().ok()?, port.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_reconnected_keyboards_again() {
        let keyboard = |port: &str, channel| Some(KeyboardInput::new(port, channel));
        let mut keyboards = [
            keyboard("Keys MIDI 1 24:0", 0),
            keyboard("Keys MIDI 1 28:0", 0),
            keyboard("Console 20:0", 0),
            None,
            keyboard("Console 20:0", 1),
        ];
        let ports = ["Keys MIDI 1 32:0", "Keys MIDI 1 28:0", "Console 36:0"];
        let ports = ports.map(String::from);
        assert!(sync_keyboards(&mut keyboards, &ports, &ports));
        let expected = [
            keyboard("Keys MIDI 1 32:0", 0),
            keyboard("Keys MIDI 1 28:0", 0),
            keyboard("Console 36:0", 0),
            None,
            keyboard("Console 36:0", 1),
        ];
        assert_eq!(keyboards, expected);
        // Nothing to find for devices that are switched off or not assigned
        let ports = ["Piano 40:0".to_string(), "Keys MIDI 1 28:0".to_string()];
        assert!(!sync_keyboards(&mut keyboards, &ports, &ports[..1]));
        // An equal device that was there before is another keyboard
        let ports = ["Keys MIDI 1 28:0", "Keys MIDI 1 36:0"].map(String::from);
        assert!(!sync_keyboards(&mut keyboards, &ports, &[]));
        assert_eq!(keyboards, expected);
    }

    #[test]
    fn equal_keyboards_keep_their_order() {
        let keyboard = |port: &str| Some(KeyboardInput::new(port, 0));
        let mut keyboards = [keyboard("Keys 128:0"), keyboard("Keys 24:0")];
        let ports = ["Keys 130:0", "Keys 32:0"].map(String::from);
        assert!(sync_keyboards(&mut keyboards, &ports, &ports));
        assert_eq!(keyboards, [keyboard("Keys 130:0"), keyboard("Keys 32:0")]);
    }
}
