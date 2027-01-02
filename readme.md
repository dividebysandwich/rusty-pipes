<img width="847" height="398" alt="image" src="https://github.com/user-attachments/assets/0ee17867-191f-403b-8c14-ea8402e4931f" />

# Rusty Pipes

[![ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/W7J0271P9Q) [![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/) 

Rusty Pipes is a digital organ instrument compatible with GrandOrgue and Hauptwerk sample sets. You play each organ through its own manuals, stops, couplers and swell boxes, in a desktop window, in a web browser or in a terminal. It is controlled via MIDI, and plays and records MIDI files. Rusty Pipes can stream samples from disk instead of loading them into RAM, though a RAM precache mode similar to GrandOrgue and Hauptwerk is available too.

Music samples:

Bach - Praeludium in E Minor BWV 548 - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Bach-Praeludium-in-e-minor-BWV548.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Bach-Praeludium-in-e-minor-BWV548.ogg)]

Bach - Klavier Uebung BWV 669 - Strassburg organ: [[FLAC](https://playspoon.com/files/RustyPipes-Bach-Klavier_Uebung_BWV-669-Strassburg.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Bach-Klavier_Uebung_BWV-669-Strassburg.ogg)]

Vierne - Organ Symphony No.2 - Allegro - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Allegro.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Allegro.ogg)]

Vierne - Organ Symphony No.2 - Scherzo - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Scherzo.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Scherzo.ogg)]

Vierne - Organ Symphony No.2 - Cantabile - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Cantabile.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Cantabile.ogg)]

Vierne - Organ Symphony No.2 - Finale  - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Finale.flac)] [[OGG](https://playspoon.com/files/RustyPipes-Vierne-Symphony-No2-Finale.ogg)]

Cesar Franck - Chorale No. 3 - Friesach organ: [[FLAC](https://playspoon.com/files/RustyPipes-CesarFrank-ChoraleNo3.flac)] [[OGG](https://playspoon.com/files/RustyPipes-CesarFrank-ChoraleNo3.ogg)]


<img width="1600" height="1000" alt="image" src="https://github.com/user-attachments/assets/bf9f1b99-79ce-4ecb-9e99-b6cfd03d2b22" />

<img width="1400" height="790" alt="image" src="https://github.com/user-attachments/assets/31a87d52-4ece-47b6-a889-f6bbd39ee2fc" />

<img width="1360" height="820" alt="image" src="https://github.com/user-attachments/assets/a73c5187-be62-400f-bc1e-01651bd3ebfc" />

[![Watch the video](https://img.youtube.com/vi/Ewm-s5aoeLc/0.jpg)](https://www.youtube.com/watch?v=Ewm-s5aoeLc)

(Click to play video)

## Features

**Sample sets**

* GrandOrgue sample sets, including `.orgue` packages and sets with WavPack compressed samples
* Hauptwerk sample sets (experimental), including the switches and wind supply of their definitions
* Perspective mixer for sample sets recorded from several positions
* Choice of nine temperaments for Hauptwerk sets that give the pitch of their samples

**Playing**

* Play the organ through the manuals, stops, couplers, tremulants, swell boxes and combinations of its definition
* Graphical console: the organ's own console as its sample set draws it, in the main window or in a window of its own
* Assign real keyboards and pedals by pressing a key or moving the pedal
* Save registrations under numbers from 0 to 999 and recall them
* Bind stops, couplers, combinations and other buttons to MIDI events or computer keys, saved for each organ
* Several MIDI input devices at once, which are found again when they are reconnected
* MIDI file playback, with a choice of the manual that plays each channel
* Recording of performances as MIDI, WAV, FLAC or OGG

**Sound**

* Samples streamed from disk, with extremely low memory requirements
* RAM based sample playback (optional), with lossless compression to save memory
* Synthesized tremulants, and recorded ones where a Hauptwerk set has them
* Polyphony limited only by CPU power
* Convolution reverb with your own impulse responses (WAV, FLAC or MP3)

**User interfaces**

* Graphical and text mode (TUI) user interface
* Web UI for desktop, tablet and phone
* REST API for remote control and physical organ consoles
* Light and dark theme, and 29 languages

## Upgrading from version 1

* Stops are no longer mapped to MIDI channels. Every organ is now played through its manuals: assign a keyboard or a MIDI channel to each manual, and draw the stops you want to hear.
* The presets on F1 to F12 become the combinations with the numbers 1 to 12. They bring back the stops that were mapped to any channel.

## Playing the organ

Rusty Pipes uses the console described in the organ definition file. An organ whose definition has no manuals gets one for each division that its stops name.

* Each manual (and the pedal) is played by the keyboard that you assign to it: choose "Assign keyboard" and press one of its keys. A manual without a keyboard listens to a MIDI channel, which suits sequencers.
* Stops are drawn per manual. A key sounds the drawn stops of its own manual.
* Couplers add another manual's stops, including octave couplers.
* Swell boxes are controlled with a slider or with a real pedal: choose "Assign pedal" and move it. Without an assigned pedal, an expression or volume pedal (MIDI CC 11 or CC 7) moves the box of the manual that its keyboard or channel plays.
* Combinations defined in the organ file (generals and divisionals) recall their registration. With "Set" armed, the next combination you choose stores the current registration instead.
* "Cancel" switches everything off.
* The computer keyboard plays notes too, on the manual chosen next to "Computer keyboard plays". E and R shift the octave, and P silences all notes.
* The consoles of Hauptwerk sets work the way their definitions wire them: fixed and free combinations, a crescendo pedal, "reeds off" and the like act on the stops as on the real console, and their lamps show what is on. The buttons of the main page are listed next to "Cancel", and the crescendo pedal is listed with the swell boxes. A stop that such a device has turned on sounds without its knob being drawn, as on the organ itself.
* Hauptwerk sets that describe their wind are played with it: the blower fills the bellows and chests, every sounding pipe takes its share, and large chords make the pipes of a chest a little softer, lower and duller. Turning the blower off lets the organ run out of wind. Ranks that were recorded with a tremulant fade in and out under held keys when the tremulant is switched, and what a definition lets follow the keys does so, for example pipes that waver in pitch as they are played. Where a definition says so, the wind of each pipe and the speed and depth of a tremulant waver a little at random, and a key that goes down slowly lets the wind into its pipes more slowly, so that they speak more softly at first.
* With "original tuning" off, the pipes of a Hauptwerk set whose definition gives the pitch of its samples are tuned to a temperament while they sound, each with the small random tuning error that the definition asks for. It is the same every time the organ is loaded. With "original tuning" on, the pipes keep the tuning that they were recorded with. The temperament is chosen in the configuration next to "original tuning" (or with `--temperament`): equal, Werckmeister III, Kirnberger III, Vallotti, Young, Kellner, 1/6 and 1/4 comma meantone, or Pythagorean. The A keeps its pitch in all of them, and a pipe that sounds an overtone of its key (a quint or a tierce) is tuned pure to that key.

### Numbered combinations

Besides the combinations of the organ itself, you can save up to 1000 registrations for each organ, under the numbers 0 to 999.

* F1 to F12 recall the numbers 1 to 12, and Shift+F1 to Shift+F12 save them under a name.
* In the desktop and web UI, the "Previous" and "Next" buttons step through the saved numbers. In the web UI you can also type any number with three digits, for example 042.
* "Set" makes the next button save the registration instead of recalling one: a number saves there, "Next" saves under the next free number, and "Previous" replaces the combination before the current one.
* The registration stepper of Hauptwerk sets ("Stepper next" and "Stepper previous") steps through the same numbers.
* In the web UI, click the name below the number to rename or delete a combination. Long-press a button of the number pad to bind a MIDI event or a key to it, which lets the pistons of a real console do all of this.

### MIDI learn

Stops, couplers, tremulants, combinations and the other buttons of a console can be bound to a MIDI event: a note, a control change, a program change or a SysEx message. The bindings are saved for each organ.

* **Desktop UI**: right-click the control and choose "Learn", then press the MIDI button or a key on the computer keyboard. The tremulants and F-key buttons in the side panel take MIDI events only.
* **Web UI**: long-press the control, then choose "Learn".
* **Terminal UI**: press Shift+Tab on the control, then the MIDI button. Press I instead in the lists of tremulants and presets.

One button switches a stop or coupler on and off in turn, which suits a single piston. In the desktop and terminal UI you can also learn separate events for on and off. Computer keys can be used if they don't already play a note or have a fixed function. If an event or key already belongs to another control, "Learn" asks before it is moved.

### MIDI files and recordings

When you open a MIDI file in the desktop or web UI, each of its channels is listed with the manual that plays it. Choose another manual or switch the channel off; the choice is remembered for the file.

Performances can be recorded as MIDI, or as audio in WAV (32-bit float), FLAC (24-bit) or OGG format. The web UI lists the recordings, where you can play, rename, download and delete them.

### Graphical console

Most sample sets come with pictures of their console: the stop jambs, the keyboards, the swell pedals. The desktop UI can show them. Choose with the "View" selector at the top of the window:

* **Controls** shows the stops and couplers as lists per manual.
* **Console** shows the graphical console in place of the lists.
* **Two windows** keeps the lists in the main window and opens the graphical console in a window of its own, for example on a second (touch) screen. Closing that window returns to "Controls".

The choice is remembered per organ. A sample set's panels (for example "Console", "Left Jamb", "Right Jamb") appear as tabs above the picture, and the picture is scaled to fit the window.

On the console, click a stop, coupler, tremulant or piston to operate it. Click a key to play it, and slide over the keys while holding the mouse button to play them one after the other. Drag a swell pedal up or down, or turn the mouse wheel over it. Right-click a stop, coupler or combination to bind a MIDI event or a key to it. Hovering over a control shows its name.

Both GrandOrgue and Hauptwerk sets are supported:

* GrandOrgue: all panels, in the old and the new panel format. Elements without images of their own, which GrandOrgue draws with its built-in artwork, are placed by the same layout rules and drawn as plain knobs, pistons and keys.
* Hauptwerk (uncompacted definitions of version 4 and later): all display pages, with all of their switches and sliders. That includes pages on which free combinations or the stages of a crescendo are programmed, and pages with settings: sliders for the levels of perspectives, divisions or noises change the volume of their ranks, sliders for detuning change the pitch of their pipes, and sliders for the overtones their tone. Switches that follow others after a delay do so, and pipes speak as late after their keys as the definition says (some sets have a switch for that on a settings page).

The web UI shows the graphical console too: on its "Organ" tab, choose "Console" next to "View". It works the same way, with a tap for a click and a long press for the MIDI-learn menu, and several keys can be held at once on a touch screen. The choice is remembered per browser.

The terminal UI shows the console as lists only.

### Perspectives

Some Hauptwerk sets contain the same pipes recorded from several positions (for example close, front and rear), each with a volume slider of its own on the console. They are listed under "Perspectives", and all of them are loaded by default. Untick those you don't want and reload the organ to save memory. Their volumes are set with the sliders of the organ, which the web UI shows in its "Audio" tab.

With a sound card that has more than two outputs, choose 4, 6 or 8 outputs in the configuration. Each perspective then plays on its own pair of outputs, which can be changed while playing. Recordings stay in stereo, with all pairs mixed.

The files of GrandOrgue sets don't tell which ranks were recorded from the same position, so everything in them is loaded.

## Web UI and REST API

While Rusty Pipes runs, open `http://<address of the computer>:8080/` in a browser on the same network. The sound still comes from the computer running Rusty Pipes. Use `--api-server-port` to choose another port.

There is no login, so anyone who can reach the port can control the organ. Only use it in a network that you trust.

Before an organ is loaded, the web UI shows the configuration: organ, audio, MIDI and advanced settings. With an organ loaded, it has these tabs:

* **Stops & couplers**: the stops, couplers, tremulants and swell boxes of each manual
* **Keyboards**: the manuals and pedals, which can be played on the screen and assigned to real ones
* **Concert**: pieces and concerts that walk through the numbered combinations
* **Organ**: the whole console, as lists or as the graphical console, with the combinations of the organ and the perspectives
* **Audio**: gain, polyphony, reverb, and the settings and outputs of the organ
* **Player & recording**: MIDI files and recordings
* **Organs**: switch to another organ of your library

The web UI is built on a REST API that you can use for your own remote control or organ console. Its documentation is at `http://<address of the computer>:8080/swagger-ui/`.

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

