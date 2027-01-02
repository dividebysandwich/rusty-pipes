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

* GrandOrgue Sample Set support, including sets with WavPack compressed samples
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
* Graphical console: the organ's own console as its sample set draws it, in the main window or in a window of its own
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
* Stops, couplers, combinations and the other buttons of a console can be bound to MIDI events (MIDI learn): right-click them in the desktop UI, long-press them in the web UI, or press Shift+Tab on them in the terminal UI. A stop or coupler with only an "on" event is toggled by it, which suits a single piston.
* The consoles of Hauptwerk sets work the way their definitions wire them: fixed and free combinations, a crescendo pedal, "reeds off" and the like act on the stops as on the real console, and their lamps show what is on. The buttons of the main page are listed next to "Cancel", and the crescendo pedal is listed with the swell boxes. A stop that such a device has turned on sounds without its knob being drawn, as on the organ itself.
* Hauptwerk sets also have a registration stepper with frames 0 to 999: "Stepper next" and "Stepper previous" (the buttons of the console for it, or two buttons in the lists if it has none) move from frame to frame and recall the registration stored there. With "Set" armed, they store the current registration in the frame they move to instead. The number of the current frame is shown on the "next" button.
* Hauptwerk sets that describe their wind are played with it: the blower fills the bellows and chests, every sounding pipe takes its share, and large chords make the pipes of a chest a little softer, lower and duller. Turning the blower off lets the organ run out of wind. Ranks that were recorded with a tremulant fade in and out under held keys when the tremulant is switched, and what a definition lets follow the keys does so, for example pipes that waver in pitch as they are played. Where a definition says so, the wind of each pipe and the speed and depth of a tremulant waver a little at random, and a key that goes down slowly lets the wind into its pipes more slowly, so that they speak more softly at first.
* With "original tuning" off, the pipes of a Hauptwerk set whose definition gives the pitch of its samples are tuned to a temperament while they sound, each with the small random tuning error that the definition asks for. It is the same every time the organ is loaded. With "original tuning" on, the pipes keep the tuning that they were recorded with. The temperament is chosen in the configuration next to "original tuning" (or with `--temperament`): equal, Werckmeister III, Kirnberger III, Vallotti, Young, Kellner, 1/6 and 1/4 comma meantone, or Pythagorean. The A keeps its pitch in all of them, and a pipe that sounds an overtone of its key (a quint or a tierce) is tuned pure to that key.
* The F1-F12 presets also remember the organ-mode registration.

Organ mode is available when the definition describes the console. GrandOrgue definitions and Hauptwerk version 4 and later definitions do.

### Graphical console

Most sample sets come with pictures of their console: the stop jambs, the keyboards, the swell pedals. In organ mode the desktop UI can show them. Choose with the "View" selector at the top of the window:

* **Controls** shows the stops and couplers as lists per manual.
* **Console** shows the graphical console in place of the lists.
* **Two windows** keeps the lists in the main window and opens the graphical console in a window of its own, for example on a second (touch) screen. Closing that window returns to "Controls".

The choice is remembered per organ. A sample set's panels (for example "Console", "Left Jamb", "Right Jamb") appear as tabs above the picture, and the picture is scaled to fit the window.

On the console, click a stop, coupler, tremulant or piston to operate it. Click a key to play it, and slide over the keys while holding the mouse button to play them one after the other. Drag a swell pedal up or down, or turn the mouse wheel over it. Right-click a stop, coupler or combination to bind a MIDI event to it. Hovering over a control shows its name.

Both GrandOrgue and Hauptwerk sets are supported:

* GrandOrgue: all panels, in the old and the new panel format. Elements without images of their own, which GrandOrgue draws with its built-in artwork, are placed by the same layout rules and drawn as plain knobs, pistons and keys.
* Hauptwerk (uncompacted definitions of version 4 and later): all display pages, with all of their switches and sliders. That includes pages on which free combinations or the stages of a crescendo are programmed, and pages with settings: sliders for the levels of perspectives, divisions or noises change the volume of their ranks, sliders for detuning change the pitch of their pipes, and sliders for the overtones their tone. Switches that follow others after a delay do so, and pipes speak as late after their keys as the definition says (some sets have a switch for that on a settings page).

The web UI shows the graphical console too: on its Organ tab, choose "Console" next to "View". It works the same way, with a tap for a click and a long press for the MIDI-learn menu, and several keys can be held at once on a touch screen. The sound still comes from the computer running Rusty Pipes. The choice is remembered per browser.

The terminal UI shows organ mode as lists only.

### Perspectives

Some sample sets contain the same pipes recorded from several positions (for example close, front and rear). They are listed under "Perspectives" in organ mode. Tick the ones to load and reload the organ; their levels can then be mixed while playing, in both modes. Only ticked perspectives use memory. By default the perspective that previous versions played is loaded alone.

## Missing features / Limitations / Known Issues

* The graphical console is not shown by the terminal UI
* On the graphical consoles of GrandOrgue sets, setter functions other than Set and general cancel (sequencer, crescendo, transposer) are shown but do nothing
* The swell boxes of GrandOrgue sets change volume only, they do not filter the sound
* Only Hauptwerk sets whose definition gives the pitch of each sample can be tuned to a temperament; other sets keep the tuning of their recordings or are tuned to equal temperament when they are converted
* Does not work as a plugin in DAWs

*Contributions to add the above or other features are welcome!*

## Download

Downloads are available here: [https://github.com/dividebysandwich/rusty-pipes/releases](https://github.com/dividebysandwich/rusty-pipes/releases)

On Linux there is a Debian package, a Flatpak, a plain archive and an AppImage. The AppImage is a single file for any distribution: make it executable and start it. The Windows program runs without the Visual C++ redistributable.

On Arch linux, just run ```yay -S rusty-pipes``` or ```paru -S rusty-pipes``` to install from the AUR.

## Manual and Documentation

Please visit https://rusty-pipes.com for a complete user guide, installation instructions and FAQ.

