# Attractor — user guide

> **First version, written while the plugin is being built.** The engine behaviour described here is implemented
> in `crates/core`; the plugin formats, the editor and the installable packages are not built yet, and nobody has
> auditioned the instrument. Sections that describe parts still to come say so. Statements about sound are
> intentions or measurements until the owner's listening gate (AT-15) is done. Status:
> [PROGRESS.md](../PROGRESS.md).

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
  runs. Measured numbers will be in [docs/verification/bench.md](verification/bench.md) once the benchmark has been
  run; none are claimed here.

## What the plugin tells you (editor, planned)

The editor is not built yet. It is specified to show, from real data only:

- the **phase portrait**: the actual trajectory of the most recent sounding voice, in XY, XZ or YZ. When no note
  sounds it may show a *preview* of the current settings, and labels it as a preview;
- a **scope** of the actual output and left/right level meters;
- the actual coefficient (ρ, c or b), the active model and mode, the number of voices;
- a **rate limited** indicator with the effective speed, a **protection** indicator for the output ceiling, and a
  **solver fault** counter (which should stay at zero);
- "next note" labels on Attractor, Mode and Seed, and Influence greyed out with an explanation in Orbit.

Without the editor (or on a machine without a working OpenGL driver, where it will refuse to open) the plugin is
fully playable through the host's own parameter view.

## Factory patches

> **Draft.** Fifteen patches exist in the code (`crates/core/src/presets.rs`), five per model. Their values are
> still being tuned by measurement and **nobody has auditioned them**. The descriptions below are the design intent
> of each patch as written in the code, not a report of how it sounds; they will be corrected against measurements
> and the owner's listening before a release. Names may change with them.

| Patch | Model, mode | Intent |
|---|---|---|
| Butterfly Engine | Lorenz, Orbit | The classical butterfly heard along X. A rough, lobe-switching growl whose speed follows the key. Play low and mid keys. |
| Edge of Order | Lorenz, Orbit | Slow: ρ near the low end of the range, heard along Z. Long irregular pulses; hold a low note and wait. |
| Double Scroll Choir | Lorenz, Tuned | A stable sine at the key, phase-bent by the butterfly. Slow attack, wide; chords shimmer without drifting off pitch. |
| Magnetic Growl | Lorenz, Tuned | Full Influence at a high rate: a pitched bass with a restless, buzzing edge. Play below middle C. |
| Event Disturbance | Lorenz, Orbit | Fast and short: a percussive burst of the attractor that decays to nothing. Each strike starts somewhere else. |
| Spiral Bass | Rössler, Tuned | The classical spiral gently wobbling a sine. A round bass with slow internal motion; the default kind of sound. |
| Folded Signal | Rössler, Orbit | The spiral itself along X with the fold along Z on the sides. A reedy, almost-periodic tone near the key's pitch. |
| Period Doubling | Rössler, Orbit | c lowered into the period-doubling range: a steady tone with a clear sub-octave. Move Dynamics to hear the orbit split. (The name stays only if the measured spectrum shows the sub-octave.) |
| Tidal Lead | Rössler, Tuned | Fast flow and strong Influence: a singing lead whose brightness surges with the spiral. Play melodies above middle C. |
| Slow Collapse | Rössler, Tuned | Very slow flow along Z: mostly a pure tone, with the fold arriving now and then as a swell of colour. Long release. |
| Cyclic Glass | Thomas, Tuned | A clear bell-like tone with slow, symmetric colour changes. Short attack, long decay; play single notes high up. |
| Labyrinth | Thomas, Orbit | The wandering walk between the system's cells. A hollow, unstable tone that never quite repeats. |
| Symmetry Break | Thomas, Orbit | b lowered: wider excursions and rougher motion. The three coordinates are spread across the stereo field. |
| Alien Reed | Thomas, Tuned | Fast flow and full Influence: a nasal, vocal reed with a restless second harmonic. Play short phrases. |
| Pendular Veil | Thomas, Tuned | Slow and wide: a soft pad whose stereo image swings as the system turns. Hold chords. |

A new instance starts with the default patch of the table above (Rössler, Tuned, the classical coefficient), which
is not one of the fifteen.

Hear one without a host (the production engine writes a WAV; no audio device is opened, nothing is normalized):

```bash
cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out artifacts/spiral.wav
```

Other inputs: `c2`, `note` (A3), `a4`, `high`, `repeat`, `drone`, `sweep`, `octaves`, `velocity`, `bend`, `pedal`,
`steal`, `silence`. Add `--param key=value` (plain units, keys as in the state format) or `--seed N` to change the
patch, `--rate` for the sample rate.

## Patches, sessions and preset files

- The host saves the patch (the 14 values) with your session, in both formats, as the same small text document
  (`attractor-state`, version 1). It does **not** save the notes that were sounding or where each system was: a
  reopened session plays the same patch, not the same instant of a chaotic trajectory.
- Preset files end in `.attractorpreset`: the same patch with a name and an optional description. They contain no
  code, samples or paths, and CLAP and VST3, Windows and Ubuntu read the same files. (Loading and saving from the
  editor is planned.)
- A damaged or foreign file is rejected as a whole and the current patch stays as it was. Nothing is "repaired" by
  guessing.
- Loading a patch while notes sound does not cut them: held notes keep their model and mode, the other controls
  glide to the new values.

## Using it with other plugins

Attractor is an ordinary instrument with a stereo output and no audio input. Effects go after it like after any
instrument: for example, put [Event Horizon](https://github.com/rawdawg-audio/event-horizon) on the same track as an
insert, or on a bus and send to it. Neither plugin needs the other.

## Installing (planned)

Packages do not exist yet. They will be `attractor-<version>-linux-x86_64` and `attractor-<version>-windows-x86_64`,
each with `Attractor.clap`, the `Attractor.vst3` bundle, the licence, the third-party notices, `INSTALL.txt` and
checksums, installed without administrator rights:

| | CLAP | VST3 |
|---|---|---|
| Ubuntu | `~/.clap/` | `~/.vst3/` |
| Windows | `%LOCALAPPDATA%\Programs\Common\CLAP\` | `%LOCALAPPDATA%\Programs\Common\VST3\` |

Then rescan plugins in the host and add Attractor **as an instrument**. Packages will be unsigned until the owner
decides on signing.

## Limits worth knowing

- Orbit is not tuned, can go nearly silent on an equilibrium, and has a speed limit. Tuned is tuned at its carrier.
- The same session can sound slightly different on another computer or operating system when a patch is chaotic:
  the tiniest arithmetic difference grows over time. On one machine and one build, a render repeats exactly.
- 8 voices; ±2 semitones of bend; no built-in effects or filters; no MPE; Windows x64 and Ubuntu x86_64 only.
- Aliasing is reduced by the 2× processing, not eliminated; very bright, fast settings on high keys can still
  produce some.
