<div align="center">

<img src="public/app-icon.png" alt="" width="96" height="96" />

# Piano Practice Tracker

**Record your piano practice over USB-MIDI, slice it into fragments, compare takes and arrange them into compositions.**

[![CI](https://img.shields.io/github/actions/workflow/status/KeoH/piano-practice-tracker/release.yml?branch=main&label=CI&logo=github)](https://github.com/KeoH/piano-practice-tracker/actions/workflows/release.yml)
[![Release](https://img.shields.io/github/v/release/KeoH/piano-practice-tracker?logo=github)](https://github.com/KeoH/piano-practice-tracker/releases/latest)
[![License: MIT](https://img.shields.io/github/license/KeoH/piano-practice-tracker)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20Android-informational)
<br />
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Angular](https://img.shields.io/badge/Angular-22-DD0031?logo=angular&logoColor=white)](https://angular.dev)
[![Rust](https://img.shields.io/badge/Rust-stable-B7410E?logo=rust&logoColor=white)](https://www.rust-lang.org)

[Download](https://github.com/KeoH/piano-practice-tracker/releases/latest) · [Features](#features) · [Installation](#installation) · [Development](#development)

<img src="docs/screenshots/session.png" alt="A practice session: the raw MIDI take on a piano roll, ready to slice into fragments" width="900" />

</div>

A desktop app for Linux, macOS and Windows, built with **Tauri v2** (Rust) and **Angular 22**. It works fully offline, and all your data lives in a folder you choose. It also builds for Android tablets and phones with a USB-MIDI keyboard (an APK in each release; see [Android](#android)).

## Features

### Record and trim
- **Record over USB-MIDI** from any MIDI port, with a built-in metronome and optional live monitoring through the synthesizer (off by default, so you hear your own digital piano with no latency). Recording again in a session appends the new take to the end of the existing one.
- **Slice the raw take** on a piano roll (or note-density bars). Select a range to extract it as a standalone **fragment**, or discard it (silences, mistakes). Either way the range is removed from the raw take and the gap is closed. Open notes and the sustain pedal are handled at the cut points.
- **Suggested cuts** split the take into passages separated by silence, and every trim can be **undone**.
- **Read the durations on the piano roll:** a beat grid from the session's BPM (heavier every 4 beats, assuming 4/4), a tooltip on each note with its value (quarter, eighth...), length and velocity, a labelled **sustain-pedal lane**, and a faint tail on notes the pedal keeps sounding. **Zoom** (buttons or Ctrl + wheel) on the raw take to see short notes.

### Listen and annotate
- **Playback** through a SoundFont synthesizer (`rustysynth`), with seek, an **A-B loop** and **slower speeds** that keep the pitch.
- **Timeline comments** anchored to an exact moment of a fragment, and **Markdown notes** per session, with images you can paste or drop in.
- **Export** any take or fragment as WAV.

### Repertoire
- File fragments under a **piece** and a **passage** (for example "Bars 13-16"), and see every take of a passage in chronological order to hear your progress.
- **Compare two takes** on the same time scale.

### Scores
- **Write a fragment on a staff:** treble clef for the right hand and bass clef for the left, in 4/4, 3/4, 2/4, 6/8, 9/8 or 12/8, with a key signature of up to five sharps or flats. The bars continue on new lines like a printed score. Drag note values (whole to sixteenth, dotted, sharps and flats) onto the bars, move them, and listen while you write.
- **Chords, ties, pickups and repeats:** put a note on the beat of another to make a chord, tie notes (also over bar lines), start with a shorter pickup bar (the score closes with the bar that completes it) and end with a repeat sign to play it twice.
- **Two voices per hand and expression:** give a staff a second line with its own rhythm, and add dynamics, crescendo and diminuendo hairpins and arpeggios, which you also hear.
- **A tools panel that stays in view** while a long score scrolls: transport, note values and the score's settings. The app's side menu can also be folded to icons to make room.
- A score is saved as a **fragment** you can place in the composer or turn into a challenge.
- **Download a score as a PDF** that looks like printed sheet music: A4 pages with the title and tempo, the grand staff in systems with a brace, beamed eighths and sixteenths, two voices, ties, slurs, dynamics, repeat signs, bar numbers and page numbers.

### Composer
- Arrange fragments on up to 15 **tracks**, each with its own General MIDI instrument, volume, mute and solo.
- Trim, split, repeat and transpose **clips**, with undo and redo.
- Give the composition a **tempo**: the scores you add follow it, and recorded clips can be played faster or slower (the pitch does not change) to keep time with it.
- Export the result as **WAV** or as a **multitrack MIDI** file.

### Challenges
- Play a melody (a fragment, an imported `.mid` or one of the five built-in starter tunes) at 40-150 % of its tempo and get scored live on every note, with a record to beat and a "ghost" of your best attempt.
- Every attempt is saved with its accuracy, mistakes and timing; the Statistics view charts your progress per melody.
- A challenge made from a **score** is shown as **notation** on the staff, with the notes coloured as you play them.

### Statistics
- Time practised today and this week against a **weekly goal**, current and best **streaks**, a **year heatmap** and the last 30 days.

### Your data, your folder
- **Vaults:** all your data lives in a folder you choose, Obsidian-style. The app syncs nothing itself: put the vault in Dropbox, Syncthing or similar and that service copies it. A lock warns you before you open a vault that is already in use on another computer.
- **English and Spanish.** The app follows the system language and can be switched in Settings.
- **Simulator port** that generates notes, for trying the app without a keyboard.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/fragments.png" alt="Fragments of a session, with comments pinned to the timeline" /></td>
    <td width="50%"><img src="docs/screenshots/composer.png" alt="The composer: fragments arranged as clips on four instrument tracks" /></td>
  </tr>
  <tr>
    <td align="center"><b>Fragments</b> with comments at the exact second</td>
    <td align="center"><b>Composer</b> with General MIDI tracks</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/pieces.png" alt="A piece of the repertoire with its takes grouped by passage" /></td>
    <td width="50%"><img src="docs/screenshots/stats.png" alt="Practice statistics: streaks, weekly goal, year heatmap and last 30 days" /></td>
  </tr>
  <tr>
    <td align="center"><b>Repertoire</b>: takes grouped by passage</td>
    <td align="center"><b>Statistics</b>: streaks, goal and heatmap</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/score.png" alt="The score editor: a waltz on a grand staff with a pickup bar, chords, a tie and a repeat sign, and the tools panel at the left" /></td>
    <td width="50%"><img src="docs/screenshots/challenge.png" alt="A challenge made from a score, shown as notation with the notes coloured as they were played, and the result of the attempt" /></td>
  </tr>
  <tr>
    <td align="center"><b>Scores</b>: write fragments on a staff</td>
    <td align="center"><b>Challenges</b> from a score, as notation</td>
  </tr>
</table>

## Installation

Download the latest `.deb` or `.AppImage` (Linux), `.dmg` (macOS), `.exe` (Windows) or `.apk` (Android) from [Releases](https://github.com/KeoH/piano-practice-tracker/releases). Each release includes a `SHA256SUMS.txt`:

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
```

Install the `.deb`:

```bash
sudo apt install ./Piano*Practice*Tracker*_amd64.deb
```

You can also open the `.deb` with Ubuntu's App Center. It shows a "Potentially unsafe" warning because the package doesn't come from the store; that is expected for any downloaded `.deb`, so check it against `SHA256SUMS.txt` first.

Or run the AppImage directly:

```bash
chmod +x Piano*Practice*Tracker*.AppImage
./Piano*Practice*Tracker*.AppImage
```

### macOS

Download the `.dmg` (a universal build for Apple Silicon and Intel, macOS 11 or later), open it and drag the app to *Applications*. The app is not notarized by Apple, so the first launch is blocked: open **System Settings → Privacy & Security** and click **Open Anyway**, or run:

```bash
xattr -dr com.apple.quarantine "/Applications/Piano Practice Tracker.app"
```

macOS has no system SoundFont, so the app starts with its synthetic piano and most instruments are unavailable in the composer. Download a General MIDI SoundFont such as [GeneralUser GS](https://github.com/mrbumpy409/GeneralUser-GS) (**Settings → Sound** has a button for it) and either choose the `.sf2` there or copy it to `~/Library/Audio/Sounds/Banks`, where the app finds it on its own.

### Windows

Download the `.exe` installer and run it; it installs for your user, with no administrator rights. The app is not code-signed, so Windows SmartScreen warns on the first launch: click **More info → Run anyway** (check the file against `SHA256SUMS.txt` first).

Windows has no system SoundFont either, so the app starts with its synthetic piano: download a General MIDI SoundFont such as [GeneralUser GS](https://github.com/mrbumpy409/GeneralUser-GS) and choose the `.sf2` in **Settings → Sound**.

### Android

Each release includes a signed `.apk` (arm64 and 32-bit ARM) that you install by hand: copy it to the device and open it, or `adb install -r`. Android is only built on release, not on every PR, and it has only been tried with a debug build, on a Samsung Galaxy Tab A (SM-T510, Android 11, 32-bit ARM) with a USB-MIDI keyboard.

- The app keeps a **single vault** in the app's external files directory (`Android/data/dev.fmanzano.pianotracker/files/Documents/vault`), which a computer can read over USB (MTP) with no permissions. There is no folder picker and no "reveal vault".
- MIDI input comes from the Android `MidiManager` (a Kotlin plugin), so a class-compliant USB keyboard needs an OTG adapter.

To build it yourself, the requirements are JDK 17, the Android SDK (platform 37, build-tools 36) and NDK 27, with `JAVA_HOME`, `ANDROID_HOME` and `NDK_HOME` set, plus the Rust targets:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
```

Build one ABI at a time (cargo is memory hungry) and install over `adb`. `armv7` is the one that was tested; use `aarch64` for a 64-bit device:

```bash
npx tauri android build --debug --apk --target armv7
adb install -r src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
```

### Better piano sound

The app picks a SoundFont in this order:

1. the one you choose in **Settings** (only `.sf2`; `.sf3` is not supported);
2. a General MIDI SoundFont installed on the system, such as FluidR3;
3. a synthetic piano generated by the app as a last resort, which doesn't sound very realistic.

To get a decent sound out of the box, install FluidR3:

```bash
sudo apt install fluid-soundfont-gm
```

## Getting started

1. On first launch, **create a vault** in a new or empty folder, or **open** an existing one.
2. Create a **session**, pick your MIDI port and BPM, and record in the *Record & trim* tab.
3. Select ranges on the timeline to extract fragments or discard parts of the take.
4. Play fragments back and add comments in the *Fragments* tab; write notes in the *Notes* tab.

### Where your data lives

| Location | Contents |
| --- | --- |
| `<vault>/piano_tracker.sqlite` | Sessions, fragments, comments and notes |
| `<vault>/midi/raw/`, `<vault>/midi/fragments/` | MIDI files (SMF format 0) |
| `<vault>/media/` | Images in the notes |
| `<vault>/.piano-tracker/` | Vault marker and lock |
| `<vault>/midi/history/`, `<vault>/midi/melodies/`, `<vault>/midi/attempts/` | Undo snapshots, challenge melodies and your challenge attempts |
| `~/.config/piano-tracker/config.json` | Per-machine settings: current and recent vaults, SoundFont, language (on Android, in the app's private storage) |

Paths inside the database are relative to the vault, so you can move it or sync it between computers. Avoid having the same vault open on two computers at once: the sync service would end up creating conflicting copies of the database.

## Development

### Requirements

- Ubuntu 22.04 or later
- [Rust](https://rustup.rs/) (stable)
- Node.js 22 and npm
- System packages:

  ```bash
  sudo apt install build-essential curl wget file patchelf pkg-config \
    libwebkit2gtk-4.1-dev libxdo-dev libssl-dev \
    libayatana-appindicator3-dev librsvg2-dev libasound2-dev
  ```

### Commands

```bash
npm install
npm run tauri dev       # run the full app (Angular dev server on :4200 + Rust backend)
npm run tauri build     # build the .deb and .AppImage packages
npm run build           # build the frontend only

npm test                # frontend tests (Vitest, watch mode)
npm run test:ci         # frontend tests once, with coverage in coverage/piano-tracker/

cd src-tauri
cargo test --lib                     # backend tests
cargo llvm-cov --lib --summary-only  # backend coverage (needs `cargo install cargo-llvm-cov`)
```

Running `npm start` in a regular browser works for UI work, but calls to the backend fail gracefully because Tauri isn't there.

### Screenshots

The images in this README are generated from the dev server with invented demo data, so they can be refreshed after a UI change. With `npm start` running, in another terminal:

```bash
node scripts/screenshots/capture.mjs   # writes docs/screenshots/*.png (needs Google Chrome)
```

`scripts/screenshots/demo-ipc.js` stands in for the Tauri backend and holds the demo vault; `CHROME=/path/to/chromium` picks another browser.

### Project layout

```
src/                 Angular frontend (standalone, zoneless, signals, Tailwind v4)
  app/core/          stores, IPC service (TauriApiService), i18n
  app/components/    UI components (timeline, slicer, player, editor…)
  locales/           translations shared by frontend and backend
src-tauri/src/       Rust backend
  commands.rs        Tauri commands (the IPC surface)
  midi_recorder.rs   MIDI capture (midir; a native backend on Android)
  android_midi.rs    adapts the Android MIDI plugin to the recorder (Android only)
  midi_slicer.rs     activity analysis, extraction and trimming (midly)
  audio_engine.rs    synthesizer, sequencer and metronome (cpal + rustysynth)
  score.rs           scores: validation and the MIDI they make
  vault.rs, db.rs    vaults, locking and SQLite storage
src-tauri/plugins/android-midi/   Tauri plugin (Rust + Kotlin) over Android's MidiManager
src-tauri/gen/android/            generated Android project (Gradle)
```

More detail:

- [`SPECIFICATIONS.md`](SPECIFICATIONS.md): functional and technical specification.
- [`TASKS.md`](TASKS.md): implementation plan.
- [`CLAUDE.md`](CLAUDE.md): architecture notes and conventions for contributors.

### Translations

English (`src/locales/en.json`) is the reference and Spanish is a translation. To add a language, copy `en.json` to `src/locales/<code>.json`, translate it, and register it in `src/app/core/i18n/languages.ts` and `src-tauri/src/i18n.rs`. `cargo test` fails if a translation is missing keys or placeholders.

## Contributing

Pull requests run the CI (frontend build and tests, backend tests and coverage). PR titles follow [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `feat!:`…), because they become the commit on `main` after the squash merge. [release-please](https://github.com/googleapis/release-please) uses them to work out the next version, update `CHANGELOG.md` and publish the release packages. Don't edit version numbers by hand.

## License

[MIT](LICENSE) © 2026 Francisco Manzano
