use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Result;
use midir::{MidiInput, MidiInputConnection, MidiInputPort};
use rust_i18n::t;

use crate::app::TuiMessage;
use crate::app_state::{AppState, connect_to_midi};
use crate::config::{MidiDeviceConfig, sync_midi_devices};
use crate::midi;
use crate::midi_keyboards::{KeyboardInput, MidiSource, SharedAssignedInputs};
use crate::midi_recorder::MidiRecorder;

/// How often we look for devices that were switched on or off. Has to be shorter
/// than it takes to reconnect a device, or we would keep the dead connection.
pub const MIDI_SCAN_INTERVAL: Duration = Duration::from_millis(500);

/// The output of a device can show up a bit later than its input.
const MAX_OUTPUT_ATTEMPTS: u8 = 10;

/// Returns the connected MIDI input ports with their names.
pub fn list_midi_ports(midi_in: &MidiInput) -> Vec<(MidiInputPort, String)> {
    midi_in
        .ports()
        .into_iter()
        .filter_map(|port| midi_in.port_name(&port).ok().map(|name| (port, name)))
        .collect()
}

/// Keeps the enabled MIDI devices connected in the background, also when they
/// are switched on later or reconnected. Dropping it closes all connections.
pub struct MidiDeviceWatcher {
    stop_tx: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl MidiDeviceWatcher {
    pub fn start(
        devices: Vec<MidiDeviceConfig>,
        tui_tx: Sender<TuiMessage>,
        app_state: Arc<Mutex<AppState>>,
        midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    ) -> Result<Self> {
        let scanner = MidiInput::new("Rusty Pipes - Device Scan")?;
        let (stop_tx, stop_rx) = mpsc::channel();
        let assigned_inputs = Arc::clone(&app_state.lock().unwrap().assigned_inputs);
        let mut connections = DeviceConnections {
            devices,
            connections: HashMap::new(),
            known_ports: HashSet::new(),
            failed: HashSet::new(),
            tui_tx,
            app_state,
            midi_recorder,
            assigned_inputs,
        };

        let thread = thread::spawn(move || {
            loop {
                connections.update(list_midi_ports(&scanner));
                match stop_rx.recv_timeout(MIDI_SCAN_INTERVAL) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => break,
                }
            }
        });

        Ok(Self {
            stop_tx: Some(stop_tx),
            thread: Some(thread),
        })
    }
}

impl Drop for MidiDeviceWatcher {
    fn drop(&mut self) {
        self.stop_tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Connection {
    name: String,
    held_notes: midi::HeldNotes,
    has_output: bool,
    output_attempts: u8,
    // Closes the port when dropped
    _input: MidiInputConnection<()>,
}

struct DeviceConnections {
    devices: Vec<MidiDeviceConfig>,
    /// Keyed by port ID, because equal devices can have the same name
    connections: HashMap<String, Connection>,
    /// The names of all ports at the last scan
    known_ports: HashSet<String>,
    /// Ports we couldn't connect to, so that the error is only reported once
    failed: HashSet<String>,
    tui_tx: Sender<TuiMessage>,
    app_state: Arc<Mutex<AppState>>,
    midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    assigned_inputs: SharedAssignedInputs,
}

impl DeviceConnections {
    fn update(&mut self, ports: Vec<(MidiInputPort, String)>) {
        // The name is checked as well, because ALSA reuses the IDs
        let current: HashMap<String, &String> =
            ports.iter().map(|(port, name)| (port.id(), name)).collect();
        let gone: Vec<String> = self
            .connections
            .iter()
            .filter(|(id, connection)| current.get(*id) != Some(&&connection.name))
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            self.disconnect(&id);
        }
        self.failed.retain(|id| current.contains_key(id));

        let names: Vec<String> = ports.iter().map(|(_, name)| name.clone()).collect();
        sync_midi_devices(&mut self.devices, &names);
        let is_new = |name: &&String| {
            let is_enabled = self.devices.iter().any(|d| d.enabled && d.name == **name);
            is_enabled && !self.known_ports.contains(*name)
        };
        let new_ports: Vec<String> = names.iter().filter(is_new).cloned().collect();
        self.known_ports = names.iter().cloned().collect();
        if !new_ports.is_empty() {
            // In the same queue as the notes, so that those of the old port come first
            let _ = self
                .tui_tx
                .send(TuiMessage::MidiPortsChanged(names, new_ports));
        }
        for (port, name) in &ports {
            if self.connections.contains_key(&port.id()) {
                continue;
            }
            let device = self.devices.iter().find(|d| d.enabled && d.name == *name);
            if let Some(device) = device.cloned() {
                self.connect(port, device);
            }
        }
        self.connect_outputs();
    }

    fn connect(&mut self, port: &MidiInputPort, device: MidiDeviceConfig) {
        let name = device.name.clone();
        let held_notes = midi::HeldNotes::default();

        // midir consumes the client on connect, so each connection needs its own
        let result = MidiInput::new(&format!("Rusty Pipes - {}", name))
            .map_err(anyhow::Error::from)
            .and_then(|client| {
                connect_to_midi(
                    client,
                    port,
                    &name,
                    &self.tui_tx,
                    device,
                    Arc::clone(&self.midi_recorder),
                    Arc::clone(&held_notes),
                    Arc::clone(&self.assigned_inputs),
                )
            });

        match result {
            Ok(input) => {
                log::info!("Connected to MIDI Device: {}", name);
                self.failed.remove(&port.id());
                self.app_state
                    .lock()
                    .unwrap()
                    .add_midi_log(format!("Connected: {}", name));
                self.connections.insert(
                    port.id(),
                    Connection {
                        name,
                        held_notes,
                        has_output: false,
                        output_attempts: 0,
                        _input: input,
                    },
                );
            }
            Err(e) => {
                if self.failed.insert(port.id()) {
                    log::error!("Failed to connect to {}: {}", name, e);
                    self.app_state.lock().unwrap().add_midi_log(
                        t!("errors.midi_connect_fail", name = name, err = e).to_string(),
                    );
                }
            }
        }
    }

    /// Connects the MIDI outputs of the connected devices, used for LCD displays.
    fn connect_outputs(&mut self) {
        for connection in self.connections.values_mut() {
            if connection.has_output || connection.output_attempts >= MAX_OUTPUT_ATTEMPTS {
                continue;
            }
            connection.output_attempts += 1;
            match midi::connect_midi_out(&connection.name) {
                Ok(output) => {
                    log::info!("Auto-connected to MIDI Output: {}", connection.name);
                    connection.has_output = true;
                    let mut state = self.app_state.lock().unwrap();
                    state.midi_out.push((connection.name.clone(), output));
                    state.refresh_lcds();
                }
                // It's normal for some devices to be input-only
                Err(e) => log::debug!("No MIDI Output for {}: {}", connection.name, e),
            }
        }
    }

    fn disconnect(&mut self, id: &str) {
        let Some(connection) = self.connections.remove(id) else {
            return;
        };
        let Connection {
            name,
            held_notes,
            has_output,
            _input: input,
            ..
        } = connection;
        // Close the input first, so that no more notes can arrive
        drop(input);
        log::info!("MIDI Device disconnected: {}", name);

        // Keys held while the device went away never send their note off
        let now = Instant::now();
        for ((raw_channel, note), pressed) in held_notes.lock().unwrap().drain() {
            let channel = pressed.recording.channel;
            let source = MidiSource {
                channel: pressed.channel,
                keyboard: Some(KeyboardInput::new(&name, raw_channel)),
                has_controls: true,
                enclosure: None,
            };
            let _ = self.tui_tx.send(TuiMessage::MidiNoteOff(note, source));
            let _ = self.tui_tx.send(TuiMessage::TuiNoteOff(note, channel, now));
        }

        let mut state = self.app_state.lock().unwrap();
        if has_output {
            if let Some(index) = state.midi_out.iter().position(|(n, _)| *n == name) {
                state.midi_out.remove(index);
            }
        }
        state.add_midi_log(format!("Disconnected: {}", name));
    }
}
