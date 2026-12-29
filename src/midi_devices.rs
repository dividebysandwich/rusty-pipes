use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Result;
use midir::{MidiInput, MidiInputConnection, MidiInputPort};
use rust_i18n::t;

use crate::app::TuiMessage;
use crate::app_state::{AppState, connect_to_midi};
use crate::config::{MidiDeviceConfig, MidiMappingMode, sync_midi_devices};
use crate::midi;
use crate::midi_recorder::MidiRecorder;

/// How often we look for devices that were switched on or off.
pub const MIDI_SCAN_INTERVAL: Duration = Duration::from_secs(2);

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
        let mut connections = DeviceConnections {
            devices,
            inputs: HashMap::new(),
            failed: HashSet::new(),
            tui_tx,
            app_state,
            midi_recorder,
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

struct DeviceConnections {
    devices: Vec<MidiDeviceConfig>,
    /// Open connections and the channels they play on, keyed by port name
    inputs: HashMap<String, (MidiInputConnection<()>, Vec<u8>)>,
    /// Devices we couldn't connect to, so that the error is only reported once
    failed: HashSet<String>,
    tui_tx: Sender<TuiMessage>,
    app_state: Arc<Mutex<AppState>>,
    midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
}

impl DeviceConnections {
    fn update(&mut self, ports: Vec<(MidiInputPort, String)>) {
        let names: Vec<String> = ports.iter().map(|(_, name)| name.clone()).collect();

        let gone: Vec<String> = self
            .inputs
            .keys()
            .filter(|name| !names.contains(name))
            .cloned()
            .collect();
        for name in gone {
            self.disconnect(&name);
        }
        self.failed.retain(|name| names.contains(name));

        sync_midi_devices(&mut self.devices, &names);
        for (port, name) in &ports {
            if self.inputs.contains_key(name) {
                continue;
            }
            let device = self.devices.iter().find(|d| d.enabled && d.name == *name);
            if let Some(device) = device.cloned() {
                self.connect(port, device);
            }
        }
    }

    fn connect(&mut self, port: &MidiInputPort, device: MidiDeviceConfig) {
        let name = device.name.clone();
        let channels = match device.mapping_mode {
            MidiMappingMode::Simple => vec![device.simple_target_channel],
            MidiMappingMode::Complex => device.complex_mapping.to_vec(),
        };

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
                )
            });

        match result {
            Ok(input) => {
                log::info!("Connected to MIDI Device: {}", name);
                self.failed.remove(&name);
                self.inputs.insert(name.clone(), (input, channels));

                // It's normal for some devices to be input-only
                let output = midi::connect_midi_out(&name);
                let mut state = self.app_state.lock().unwrap();
                match output {
                    Ok(output) => {
                        log::info!("Auto-connected to MIDI Output: {}", name);
                        state.midi_out.push((name.clone(), output));
                    }
                    Err(e) => log::debug!("No MIDI Output for {}: {}", name, e),
                }
                state.add_midi_log(format!("Connected: {}", name));
            }
            Err(e) => {
                if self.failed.insert(name.clone()) {
                    log::error!("Failed to connect to {}: {}", name, e);
                    self.app_state.lock().unwrap().add_midi_log(
                        t!("errors.midi_connect_fail", name = name, err = e).to_string(),
                    );
                }
            }
        }
    }

    fn disconnect(&mut self, name: &str) {
        let Some((_, channels)) = self.inputs.remove(name) else {
            return;
        };
        log::info!("MIDI Device disconnected: {}", name);

        // Keys held while the device went away never send their note off
        for channel in channels.into_iter().collect::<HashSet<u8>>() {
            let _ = self.tui_tx.send(TuiMessage::MidiChannelNotesOff(channel));
        }
        let _ = self.tui_tx.send(TuiMessage::TuiAllNotesOff);

        let mut state = self.app_state.lock().unwrap();
        state
            .midi_out
            .retain(|(output_name, _)| output_name != name);
        state.add_midi_log(format!("Disconnected: {}", name));
    }
}
