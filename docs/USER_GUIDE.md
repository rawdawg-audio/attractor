# Attractor — user guide

> **Written while the plugin is being finished.** Everything described here is implemented and tested, but the
> plugin is not released and **nobody has auditioned it**: statements about sound are design intent or measurements
> until the owner's listening gate (AT-15) is done. Status: [PROGRESS.md](../PROGRESS.md).

Attractor is an instrument: put it on an instrument track and play it with MIDI. Each of its eight voices runs one of
three systems of differential equations (Lorenz, Rössler, Thomas) and makes sound from the path the system traces.

## The two modes

**Orbit.** What you hear is the system itself: the coordinates of its trajectory, read as a waveform. The key (and
Rate) set how *fast* the system runs, not a pitch.

- Higher keys run the system faster, so the sound rises, but it is not tuned: a periodic setting has the period the
  system happens to have, and a chaotic setting has no single pitch at all.
- Some Dynamics settings spiral into a resting point. The note is still held, but there is almost nothing to hear.
  That is what the system does there; it is not a fault. Move Dynamics, or play the note again.
- Very high keys with a high Rate reach a **speed limit** (the solver may only advance so far per sample). The
  plugin shows a "rate limited" indicator and the actual speed; above the limit, higher keys do not run any faster.
- Influence does nothing in Orbit.

**Tuned.** A sine at the key's pitch, steady and in tune, is the starting point. The same running system then bends
its phase and adds a moving second harmonic. **Influence** sets how much: at 0 you get the pure sine, higher values
let more of the system through. Melodies, chords and pitch bend work as on any instrument. In Tuned the system runs
at one sixteenth of its Orbit speed, so its motion is slow colour rather than roughness unless Rate is high. Strong
settings add sidebands around the note; a single clean pitch is not promised at every setting.

## What changes immediately and what waits for the next note

**Attractor (the model), Mode and Seed apply to the next note.** A note that is sounding keeps the model, the mode
and the starting point it began with; there is no crossfade between models. This is on purpose and the editor
labels these three controls "next note". Every other control moves sounding notes smoothly.

## Controls

All 14 parameters are automatable in both plugin formats. Ranges and defaults are exact.

### System

| Control | Range | Default | What it does |
|---|---|---|---|
| **Attractor** | Lorenz, Rössler, Thomas | Rössler | The system the next note integrates |
| **Mode** | Orbit, Tuned | Tuned | How the next note turns the trajectory into sound (above) |
| **Seed** | whole numbers 0 … 65535 | 2026 | Chooses where on the attractor each note starts. The same seed and the same sequence of notes give the same performance; playing the same key twice generally gives two different starts (there are 64 of them per model). Applies to the next note |

### Flow

| Control | Range | Default | What it does |
|---|---|---|---|
| **Dynamics** | 0 … 1 | 0.914 (Rössler's classical value) | Moves the system's own coefficient: Lorenz ρ from 20 to 40, Rössler c from 2.5 to 6, Thomas b from 0.30 down to 0.18. The editor shows the coefficient. It is not a "chaos amount": along the way there are periodic stretches, sudden changes and settings that come to rest. After a change the system takes a moment to settle into its new behaviour. The value stays the same when you switch models; each factory patch carries a value chosen for its model (the classical ones are 0.400 for Lorenz, 0.914 for Rössler, 0.765 for Thomas) |
| **Rate** | 0.125× … 4× | 1× | How fast the system runs relative to the key. In Orbit it moves the whole sound up and down; in Tuned it sets how quickly the colour moves |
| **Projection** | 0 … 1 | 0 | Which coordinate you hear: X at 0, Y at one third, Z at two thirds, X again at 1, blending smoothly in between. The three coordinates of a system can sound very different |
| **Influence** | 0 … 1 | 0.65 | Tuned only: how far the trajectory reshapes the sine. 0 is a pure sine. No effect in Orbit |
| **Stereo Width** | 0 … 1 | 0.35 | Left and right read the same trajectory along two other coordinates. 0 is exact mono (both channels identical); there is no random panning |

### Envelope

| Control | Range | Default | What it does |
|---|---|---|---|
| **Attack** | 2 ms … 10 s | 20 ms | Time to rise from silence to full level. Read when the note starts |
| **Decay** | 2 ms … 10 s | 250 ms | Time to fall from full level to the sustain level. Read when the decay starts |
| **Sustain** | 0 … 1 | 0.75 | Level held while the key (or the pedal) is down. Moves sounding notes, even in the middle of a decay |
| **Release** | 2 ms … 20 s | 800 ms | Time to fade to silence after the key and the pedal are up. Read when the release starts |
| **Velocity** | 0 … 1 | 0.8 | How much key velocity changes loudness. 0 plays every note at full level |

The three times are **latched when their stage begins**: turning Release while a note is already fading does not
change that fade; it applies to the next release. Sustain is the exception and always follows the knob. The stages
are straight lines; a release always ends, at exact silence.

### Output

| Control | Range | Default | What it does |
|---|---|---|---|
| **Output** | −60 dB … +6 dB | −6 dB | Output level |

Each voice has a fixed 12 dB of headroom that does not change with the number of notes, so one note is quieter than
a chord and adding notes never turns the others down. Orbit sounds are quieter than Tuned sounds at the same Output
setting (in development measurements by roughly 10 dB for a single note); patches compensate with Output. The output
passes through a protective ceiling that is completely transparent below 0.85 of full scale and never lets the signal
past 0.99. It is a safety net, not an effect: the plugin counts and shows when it is active, and if it is active
often, turn Output down.

Typing values: names for Attractor and Mode (`Rossler` works as well as `Rössler`), times as `250 ms` or `1.5 s`,
`-6 dB`, `2x`.

## Playing

- **Polyphony:** 8 voices. A ninth note takes over the quietest releasing voice, or else the oldest one, with a
  very short fade. Extreme note floods can click.
- **Velocity** scales loudness by the Velocity control.
- **Pitch bend:** ±2 semitones, per MIDI channel, fixed (no RPN). In Tuned it bends the pitch; in Orbit it changes
  the speed of the flow.
- **Sustain pedal (CC64)**, per channel.
- **CC123 (All Notes Off)** releases every note of the channel, including notes held by the pedal, and lifts the
  pedal. **CC120 (All Sound Off)** silences the channel at once. **CC121 (Reset Controllers)** centres the bend and
  lifts the pedal.
- Not supported: aftertouch, mod wheel, program change, MPE, per-note expression, microtonal tuning. All 16 MIDI
  channels play the same patch.
- **Repeating a note is not a copy:** each key press starts the system from another point on the attractor, so
  chaotic patches vary from strike to strike, in a way that is fixed by the Seed and the order of the notes.

## Latency, silence and CPU

- Attractor computes at twice the host's sample rate and filters down. That filter gives the plugin a fixed
  **latency of 16 samples**, reported to the host, which compensates for it. It does not depend on the patch.
- When nothing sounds the output is exactly silent, at the latest 33 samples after the last sound.
- Processing cost depends on the model (Thomas is the heaviest), on how many voices sound, and on how fast the flow
  runs. What was measured, on which machine, is in [docs/verification/bench.md](verification/bench.md).

## The editor

The editor shows real data only, and says so when it has none:

- **Header:** the factory patch picker with previous/next, *Save / Load* for your own preset files, a reminder of
  what the next note will be (model and mode), and **Panic**, which silences every note at once. The arrows always
  go to the preset before or after the one loaded last, also when you changed a control since (the picker then says
  "Custom patch"); the change is dropped, so save a sound you want to keep first. To get the same preset back
  unchanged, choose it in the picker.
- **Phase portrait** (left): the actual trajectory of the most recent sounding voice, in the raw coordinates of the
  system, as XY, XZ or YZ. The axes are fixed per model and never rescaled to fit. The label says `live`, which
  voice, and the actual coefficient (ρ, c or b). The picture starts over when another note becomes the most recent
  one, when the model changes, or when records were lost, and it never joins points across a gap. When no note
  sounds it shows a **"Preview (not audio)"**: the same equations run from a fixed start with the current Dynamics,
  for a stated stretch of model time. A preview is never presented as live.
- **Right:** the three Attractor buttons and the Orbit/Tuned switch (both apply to the next note), Dynamics with
  the coefficient it maps to, Rate with the flow speed and a cap indicator, Projection, Influence (dimmed and
  explained in Orbit), Stereo Width.
- **Bottom:** the envelope with a picture of its shape, Velocity, Output, Seed, a **scope** of the actual output
  (at a labelled zoom), left/right level meters, the number of voices, and the protection and solver-fault counters.
  If audio is not running the meters and the scope say so instead of showing old data.

Every control can be dragged, turned with the mouse wheel, stepped with the arrow keys when focused, typed into
(click the value; units such as `ms`, `s`, `dB`, `x` are understood) and reset to its default with a double click on
its name. Edits reach the host as ordinary automation gestures, so they can be recorded and undone there.
A button acts when you release it with the pointer still on it, however long you held it; move off it before
releasing, or press Escape, to change your mind.

The window can be resized; below about 900 pixels of width the scope and meters move to their own row and the
content scrolls. Without the editor (or on a machine without a working OpenGL driver, where it refuses to open) the
plugin is fully playable through the host's own parameter view.

## Factory patches

Fifteen patches, five per model, seven in Orbit and eight in Tuned. The descriptions say what each patch is built to
do and what was measured on its renders (pitch relations, periodic or not, level), not how it sounds; the owner's
listening has only begun (`docs/verification/listening-review.md`), and names and values may change with it. Levels
are balanced by measurement on a single A3, **weighted the way hearing is** (A-weighting), so that the very low
frequencies some Orbit patches produce do not count as loudness; all fifteen sit within about 5 dB of each other.
"Edge of Order" and "Labyrinth" put their energy an octave or more below the key: play them from middle C up.

| Patch | Model, mode | What it is (design intent and measured behaviour; not auditioned) |
|---|---|---|
| Butterfly Engine | Lorenz, Orbit | Heard along Z with X and Y on the sides: the butterfly's wing-beat as a rough, breathing growl near the key. Not a tuned pitch. Play low and mid keys; move Dynamics to speed the beat. |
| Edge of Order | Lorenz, Orbit | At three quarters speed, just above the ρ where the system would come to rest, heard between Y and Z: a low, rough tone that surges irregularly. Its energy sits well below the key, so play from middle C up; on low keys most of it is below hearing. Below Dynamics 0.24 it eventually falls silent. |
| Double Scroll Choir | Lorenz, Tuned | A sine at the key whose phase drifts with the butterfly, slowly and differently left and right. Slow attack; chords beat gently without leaving their pitch. |
| Magnetic Growl | Lorenz, Tuned | Full Influence, the flow at four times the usual speed along Z, exact mono: a punchy pitched bass with a rough, unsteady edge. Play below middle C. |
| Event Disturbance | Lorenz, Orbit | Fast and short: a burst of the attractor that dies away by itself. Percussive; every strike starts somewhere else on the butterfly, so no two are alike. |
| Spiral Bass | Rössler, Tuned | Nearly mono: a sine at the key, bent by the spiral at twice the usual flow speed, with a plucked envelope. A round bass with a slow internal wobble. Play below middle C. |
| Folded Signal | Rössler, Orbit | The chaotic spiral itself along X, with Y and the folding Z on the sides. A reedy, never quite repeating tone about half a semitone above the key. |
| Period Doubling | Rössler, Orbit | C lowered to 3.55 where the orbit closes after two turns: a steady periodic tone with a real octave below. Sweep Dynamics up to hear it split again and dissolve. |
| Tidal Lead | Rössler, Tuned | The flow at four times the usual speed and strong Influence, wide: a sustained lead at the key's pitch with a quick, irregular shimmer. Play melodies above middle C. |
| Slow Collapse | Rössler, Tuned | The slowest flow, heard along Z: almost a pure tone, with the fold arriving now and then as a brief change of colour. Long attack and release. |
| Cyclic Glass | Thomas, Tuned | A struck tone at the key with a long decay, its colour turning slowly as the system walks. Play single notes high up. |
| Labyrinth | Thomas, Orbit | B lowered to 0.18 where the walk between the system's cells is chaotic: a hollow, wandering murmur an octave or more below the key. Play above middle C; on low keys most of it is below hearing. |
| Symmetry Break | Thomas, Orbit | On a closed orbit (b = 0.216): a steady, hollow periodic tone about a fifth below the key. Left and right are the same wave a third of a period apart. |
| Alien Reed | Thomas, Tuned | The flow at four times the usual speed, full Influence, wide: a nasal tone at the key whose second harmonic and stereo image never sit still. Play sustained phrases. |
| Pendular Veil | Thomas, Tuned | Slow and wide: a soft pad at the key whose stereo image swings as the system turns. Hold chords. |

What the measurements say about pitch in **Orbit** (on A3, 220 Hz): Rössler's strongest tone sits about two thirds
of a semitone above the key at every Dynamics setting; Thomas on its closed orbits (Dynamics up to about 0.6) is a
steady tone a major third to an octave **below** the key, lower as Dynamics rises, and chaotic above about 0.85;
Lorenz has no steady tone along X or Y and a rough one near the key along Z, and **falls silent below Dynamics
≈ 0.24**. The interval to the key stays the same across the keyboard until the speed limit, so melodies keep their
shape but are transposed. **Tuned** is always at the key.

A new instance starts with the default patch (Rössler, Tuned, the classical coefficient, the default of every
control in the tables above), which is not one of the fifteen.

Hear one without a host (the production engine writes a WAV; no audio device is opened, nothing is normalized):

```bash
cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out artifacts/spiral.wav
```

Other inputs: `c2`, `note` (A3), `a4`, `high`, `repeat`, `tour`, `drone`, `sweep`, `octaves`, `velocity`, `bend`,
`pedal`, `steal`, `silence`. `cargo xtask listen --out artifacts/listening` renders the whole listening set (64 dry
files with a manifest of what each contains and measures). Add `--param key=value` (plain units, keys as in the state format) or `--seed N` to change the
patch, `--rate` for the sample rate.

## Patches, sessions and preset files

- The host saves the patch (the 14 values) with your session, in both formats, as the same small text document
  (`attractor-state`, version 1). It does **not** save the notes that were sounding or where each system was: a
  reopened session plays the same patch, not the same instant of a chaotic trajectory.
- Preset files end in `.attractorpreset`: the same patch with a name and an optional description. They contain no
  code, samples or paths, and CLAP and VST3, Windows and Ubuntu read the same files. *Save / Load* in the editor
  keeps them in your user folder (`~/.local/share/attractor/presets` on Ubuntu, `%APPDATA%\\Attractor\\Presets` on
  Windows) and never overwrites a file without asking: if the name is taken, *Save* becomes *Overwrite*, which can be
  pressed after half a second, so that a double-click on *Save* only asks.
- A damaged or foreign file is rejected as a whole and the current patch stays as it was. Nothing is "repaired" by
  guessing.
- Loading a patch while notes sound does not cut them: held notes keep their model and mode, the other controls
  glide to the new values.

## Using it with other plugins

Attractor is an ordinary instrument with a stereo output and no audio input. Effects go after it like after any
instrument: for example, put [Event Horizon](https://github.com/rawdawg-audio/event-horizon) on the same track as an
insert, or on a bus and send to it. Neither plugin needs the other.

## Installing

There is no release yet. A package can be built from the source with `cargo xtask package` (it lands in
`dist/attractor-<version>-linux-x86_64`, or `…-windows-x86_64` when cross-built) and holds `Attractor.clap`, the
`Attractor.vst3` bundle, the licence, the third-party notices, `INSTALL.txt` and `SHA256SUMS`. Nothing needs
administrator rights:

| | CLAP | VST3 |
|---|---|---|
| Ubuntu | `~/.clap/` | `~/.vst3/` |
| Windows | `%LOCALAPPDATA%\Programs\Common\CLAP\` | `%LOCALAPPDATA%\Programs\Common\VST3\` |

Copy the two items there, or let the tool do it; it checks the package first and refuses to overwrite an installed
copy unless told to:

```bash
cargo xtask install --from dist/attractor-0.1.0-linux-x86_64
```

With `--force` it replaces an installed copy. If that fails, the plugins that were installed are kept; close any host
that has Attractor loaded and try again.

Then rescan plugins in the host and add Attractor **as an instrument**. The files are not code-signed.

## Limits worth knowing

- Orbit is not tuned, can go nearly silent on an equilibrium, and has a speed limit. Tuned is tuned at its carrier.
- The same session can sound slightly different on another computer or operating system when a patch is chaotic:
  the tiniest arithmetic difference grows over time. On one machine and one build, a render repeats exactly.
- 8 voices; ±2 semitones of bend; no built-in effects or filters; no MPE; Windows x64 and Ubuntu x86_64 only.
- Aliasing is reduced by the 2× processing, not eliminated; very bright, fast settings on high keys can still
  produce some.
