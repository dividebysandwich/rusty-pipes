<img width="847" height="398" alt="image" src="https://github.com/user-attachments/assets/0ee17867-191f-403b-8c14-ea8402e4931f" />

# Rusty Pipes

[![ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/W7J0271P9Q) [![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/) 

Rusty Pipes is a digital organ instrument compatible with GrandOrgue sample sets. It features both graphical and text-based user interface, can be controlled via MIDI and play back MIDI files. Rusty Pipes can stream samples from disk instead of load them into RAM, though a RAM precache mode similar to GrandOrgue and Hauptwerk is available too. 

Music samples:

Bach - Praeludium in E Minor BWV 548 - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Bach-Praeludium-in-e-minor-BWV548.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Bach-Praeludium-in-e-minor-BWV548.ogg)]

Bach - Klavier Uebung BWV 669 - Strassburg organ: [[FLAC](https://playspoon.com/files/RustyPipes-Bach-Klavier_Uebung_BWV-669-Strassburg.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Bach-Klavier_Uebung_BWV-669-Strassburg.ogg)]

Vierne - Organ Symphony No.2 - Allegro - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Allegro.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Allegro.ogg)]

Vierne - Organ Symphony No.2 - Scherzo - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Scherzo.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Scherzo.ogg)]

Vierne - Organ Symphony No.2 - Cantabile - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Cantabile.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Cantabile.ogg)]

Vierne - Organ Symphony No.2 - Finale  - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Finale.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Finale.ogg)]

Cesar Franck - Chorale No. 3 - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-CesarFrank-ChoraleNo3.flac)] [[OGG](https://playspoon.com/files/RustyPipes-CesarFrank-ChoraleNo3.ogg)]


<img width="1694" height="1384" alt="image" src="https://github.com/user-attachments/assets/cdacf422-df26-4975-bc3f-78dc1695e75e" />


[![Watch the video](https://img.youtube.com/vi/Ewm-s5aoeLc/0.jpg)](https://www.youtube.com/watch?v=Ewm-s5aoeLc)

(Click to play video)

## Features

* GrandOrgue Sample Set support
* Hauptwerk Sample Set support (Experimental)
* Streaming-based sample playback
* RAM based sample playback (optional)
* Tremulant (synthesized)
* Extremely low memory requirements (in streaming mode)
* Polyphony limited only by CPU power
* MIDI controlled
* Multiple MIDI input device support with flexible channel mapping
* On-the-fly configurable MIDI channel mapping
* MIDI mappings can be quickly saved into one of 10 slots and recalled
* MIDI mappings are saved to disk for each organ (by name)
* MIDI file playback
* MIDI and Audio recording of performances
* MIDI-learning for control of stops, saved to file for each organ
* Graphical and text mode (TUI) user interface
* REST API for remote control and physical organ consoles
* Web UI for desktop, tablet and phone
* Organ mode: play the organ through the manuals, stops, couplers, swell boxes and combinations of its definition
* Perspective mixer for sample sets recorded from several positions

## Direct mode and organ mode

Rusty Pipes can be played in two ways. Organ mode is the default whenever the organ definition describes its console. Switch with the Organ/Direct selector at the top of the desktop window, the Home key on the Organ tab of the terminal UI, or the Organ tab of the web UI. The choice is remembered per organ.

**Direct mode** is how Rusty Pipes has always worked: every stop is mapped to one or more MIDI channels, and whatever arrives on a channel sounds on the stops mapped to it. The organ's manuals and couplers play no part.

**Organ mode** uses the console described in the organ definition file:

* Each manual (and the pedal) listens to one MIDI channel. The channels suggested by the definition are used at first and can be changed per manual.
* Stops are drawn per manual. A key sounds the drawn stops of its own manual.
* Couplers add another manual's stops, including octave couplers.
* Swell boxes are controlled with a slider, or with an expression or volume pedal (MIDI CC 11 or CC 7) on the channel of the enclosed manual.
* Combinations defined in the organ file (generals and divisionals) recall their registration. With "Set" armed, the next combination you choose stores the current registration instead.
* "Cancel" switches everything off.
* Stops, couplers and combinations can be bound to MIDI events (MIDI learn): right-click them in the desktop UI, long-press them in the web UI, or press Shift+Tab on them in the terminal UI. A stop or coupler with only an "on" event is toggled by it, which suits a single piston.
* The F1-F12 presets also remember the organ-mode registration.

Organ mode is available when the definition describes the console. GrandOrgue definitions and Hauptwerk version 4 and later definitions do. The organ's graphical console is not shown yet.

### Perspectives

Some sample sets contain the same pipes recorded from several positions (for example close, front and rear). They are listed under "Perspectives" in organ mode. Tick the ones to load and reload the organ; their levels can then be mixed while playing, in both modes. Only ticked perspectives use memory. By default the perspective that previous versions played is loaded alone.

## Missing features / Limitations / Known Issues

* The organ's graphical console is not displayed
* Swell boxes change volume only, they do not filter the sound
* In Hauptwerk sets only the common console objects are used, not the full switch logic
* Does not work as a plugin in DAWs

*Contributions to add the above or other features are welcome!*

## Download

Downloads are available here: [https://github.com/dividebysandwich/rusty-pipes/releases](https://github.com/dividebysandwich/rusty-pipes/releases)

On Arch linux, just run ```yay -S rusty-pipes``` or ```paru -S rusty-pipes``` to install from the AUR.

## Manual and Documentation

Please visit https://rusty-pipes.com for a complete user guide, installation instructions and FAQ.

