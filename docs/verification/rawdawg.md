# The rawDAWg journey (AT-14)

Attractor run inside an **unmodified** rawDAWg, the reference host, in both formats. rawDAWg was not patched or
configured for this, and its checkout was only read.

| | |
|---|---|
| Host source | `rawdawg-audio/rawDAWg` at `15e35b3aca40d8b90afda003742735de00720123` (branch `feat/piano-roll-note-pointers`, committed 2026-12-22 01:31 -03:00). When the work began the owner's checkout stood at `ff30669` with uncommitted edits; the owner committed them meanwhile, and the checkout was clean at `15e35b3` when it was cloned |
| Host build | built for this run from a `git clone` of that checkout **in a scratch directory**, with its own target directory: `cargo build --release --locked -p rawdawg` (Rust 1.99.0), 3 min 31 s; `rawdawg --version` → `rawdawg 0.1.0`; SHA-256 of the binary `86c72688…be18b2`. The owner's own `target/release/rawdawg` (built 2026-12-21 16:56, older than that commit) was not used |
| Plugin build | Attractor at commit `31660c5`, exported with `git archive` and built with `cargo build --release --locked -p attractor-clap -p attractor-vst3`; the two libraries were placed in the package layout by hand (`Attractor.clap`; `Attractor.vst3/Contents/x86_64-linux/Attractor.so`). SHA-256 `68e85da2…a779cb` (CLAP), `3c102593…1997dc` (VST3). **Not** the output of `cargo xtask package`, which did not exist yet |
| Machine | WSL2 (Ubuntu 22.04) on Windows 11, i7-12650H, X11 through WSLg, software OpenGL (`LIBGL_ALWAYS_SOFTWARE=1`), **no sound card** |

**Nothing here was heard.** Levels were read from the host's and the plugin's own meters in screenshots. And the
host's only audio device on this machine, ALSA's `null`, takes samples as fast as they are made: the host renders
**faster than real time** ([host finding 7](rawdawg-host-findings.md)). That limits what this journey can show; see
"What the editor showed while playing" and "What was not exercised".

## Isolation

Everything rawDAWg reads or writes was redirected into an empty scratch directory: `HOME`, `XDG_CONFIG_HOME`,
`XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, the catalogue (`--catalog`), the plugin folders
(`$HOME/.clap`, `$HOME/.vst3`) and the projects (copies of rawDAWg's own `fixtures/demo.rawdawg`); `CLAP_PATH` was
removed from the environment. These are the variables the host honours (read from its source: `scan.rs:30-67`,
`plugins.rs:21-26`, `prefs.rs:74`, `ui/mod.rs:506`).

Verified after the runs: a listing with sizes and modification times of the owner's `~/.config/rawdawg` and
`~/.local/share/rawdawg`, and the SHA-256 of `~/.config/rawdawg/preferences.json`, taken before the first run and
after the last, are **identical**; `~/.clap` and `~/.vst3` did not exist before and do not exist after; `git status`
of the rawDAWg, Event Horizon and Mandelbrot checkouts shows no change. In the scratch home the host created
`.config/rawdawg`, `.config/pulse` (ALSA's PulseAudio plug-in) and `.cache/mesa_shader_cache`.

## How it was driven

`--scan-plugins`, `--headless-render` and `--open` are rawDAWg's own command line. The interactive part (open the
plugin window, drag a control, Play, Stop, File › Save) was done with **real X11 pointer input** (the XTEST
extension) by [`scripts/rawdawg_drive.py`](../../scripts/rawdawg_drive.py), and window contents were saved with
`XGetImage`. [`scripts/rawdawg_journey.py`](../../scripts/rawdawg_journey.py) runs the whole journey and **checks
the results itself**: saved project files are parsed, meters are counted in the screenshots, regions of the
editor are compared pixel for pixel. What a check cannot read (text in a picture) is marked "read from the
screenshot" below: a person looked at the PNG.

```bash
python3 scripts/rawdawg_journey.py --rawdawg-bin <rawDAWg build>/rawdawg --rawdawg-src <rawDAWg checkout> \
    --package <dir with Attractor.clap and Attractor.vst3/> --scratch <empty scratch dir> --out <screenshot dir> \
    --event-horizon "<Event Horizon package>/Event Horizon.clap" | tee docs/verification/logs/rawdawg-journey.txt
```

The projects are the host's demo project with `channels[0].instrument` replaced by Attractor carrying a saved,
non-default state (Lorenz, Orbit, Dynamics 0.4, Width 1, Release 300 ms, Output 0 dB, Seed 7), and the pattern
replaced by a three-note chord (C3 G3 E4) held for 3.5 s of a 4 s loop at 60 BPM.

Recorded log: [logs/rawdawg-journey.txt](logs/rawdawg-journey.txt). It holds two runs: run A, both formats, in
which the VST3 half passed 20 of 20 checks and the CLAP half was disturbed (see "Reliability of the driver"); and
run B, the CLAP half repeated, 20 of 20. Screenshots: `screenshots/rawdawg-clap-*.png` from run B,
`screenshots/rawdawg-vst3-*.png` from run A.

## What was exercised, per format

PASS means the script's own check passed in the recorded run, unless the row says the screenshot was read.

| Step | How it was checked | CLAP | VST3 |
|---|---|---|---|
| Bundles in a per-user plugin folder | copied into `<scratch>/home/.clap` and `.vst3` in the package layout | PASS | PASS |
| Scan | `--scan-plugins`: found, `quarantined: 0`, `instrument: true`, `effect: false`, `gui: true`; name `Attractor`, vendor `leo-aa88`, version `0.1.0`; ID `com.leo-aa88.attractor` / class `1CD9111E93BB470FB82722B8B3ABC044` | PASS | PASS |
| Load as the instrument of a channel, with a saved state | the project names the plugin and carries the state; read from the screenshot: the host's parameter list shows `Lorenz`, `Orbit`, `0.400`, `1.00x` (the default patch would show `Rössler`, `Tuned`, `0.914`); the saved state later still holds model 0 and mode 0 (checked) | PASS | PASS |
| Parameters listed with the plugin's own text | read from the screenshot: model names in a drop-down, Mode as a check box with `Orbit` beside it, `1.00x` | PASS | PASS |
| Open the editor embedded in the host's window | "Open plugin window" clicked; a window `Attractor — Synth` appears with a 1040×660 child (checked); read from the screenshot: header, portrait, controls, envelope, scope and meters drawn, Lorenz and Orbit selected | PASS | PASS |
| Edit in the editor reaches the host | Dynamics dragged in the editor 0.4 → 0.8 with the pointer; the editor's value changes, the host's parameter list changes (regions compared); the host's status line reads "Recorded plugin window edit (Attractor)" (screenshot) | PASS | PASS |
| Play notes from the host's sequencer | Play; the host's master meter goes from 0 lit pixels to more than 1000 | PASS | PASS |
| The plugin's own meters while playing | the editor's meter row gains about 950 bright pixels (checked); read from the screenshot: `Voices 3/8`, L/R peaks around −11 dB, `Protection 0`, `Solver faults 0`, `Ceiling idle` | PASS | PASS |
| Polyphony | the three-note chord: `Voices 3/8` (read from the screenshot, not machine-read) | PASS | PASS |
| **Live trajectory and scope in the editor** | see the next section: the portrait is labelled live but is empty (CLAP capture) or shows unconnected points with a gap counter (VST3 capture); the scope reads "newest 0 frames" | **BLOCKED** | **BLOCKED** |
| Stop: note-offs end the notes | 2.5 s after Stop the master meter has 0 lit pixels; two editor grabs half a second apart are identical; read from the screenshot: the portrait is the labelled "Preview (not audio) … no note is sounding" again | PASS | PASS |
| Save | File › Save; `project.json` revision 1; the plugin state inside holds model 0, mode 0, Dynamics 0.8 (CLAP: exactly 0.8; VST3: controller 0.8, component 0.800000011920929, [host finding 8](rawdawg-host-findings.md)) | PASS | PASS |
| Reopen | the editor's Dynamics value is pixel-identical to the one before the save | PASS | PASS |
| Edit in the host reaches the plugin and its editor | Dynamics dragged in the host's parameter list; the editor's value changes (compared); read from the screenshot: `0.200`, "Lorenz ρ = 24.0000"; saved state holds 0.20000000298023224, revision 2 | PASS | PASS |
| Plays again after reopening, Stop ends it again | master meter above 1000 lit pixels, then 0 | PASS | PASS |
| Reported latency | read from the screenshot of the mixer view: "output latency 16 frames (0.3 ms)" (the same project with rawDAWg's own synth: "0 frames") | PASS | PASS |
| Route into Event Horizon | project with Event Horizon (CLAP 0.1.0, the owner's existing local package, copied into the scratch folder; SHA-256 `620c8506…14e2c2`) as insert 1 of the channel's strip: strip and master meters 0 lit pixels when idle, about 1900 while playing | PASS (run B) | PASS (run A) |

Per format: 16 PASS, 1 BLOCKED, 0 FAIL in the recorded runs.

Screenshots kept (all looked at):

* `rawdawg-clap-1-host-opened.png`, `rawdawg-vst3-1-host-opened.png`: the host with "Attractor — Synth" and its
  parameter list showing the saved patch.
* `rawdawg-clap-4-editor-playing.png`, `rawdawg-vst3-4-editor-playing.png`: the editor while the chord plays
  (described in the next section).
* `rawdawg-clap-5-host-playing.png`, `rawdawg-vst3-5-host-playing.png`: the host while it plays: both bars of the
  status-bar meter lit, the status line "Recorded plugin window edit (Attractor)".
* `rawdawg-clap-7-editor-after-host-edit.png`, `rawdawg-vst3-7-editor-after-host-edit.png`: the editor after the
  drag in the host's list: Dynamics `0.200`, "Lorenz ρ = 24.0000".
* `rawdawg-clap-10-mixer-latency.png`, `rawdawg-vst3-10-mixer-latency.png`: the mixer view, "output latency 16
  frames (0.3 ms)".
* `rawdawg-clap-13-insert-playing.png`: the mixer while Attractor plays through Event Horizon: the "Insert 1" strip
  (marked "1 fx") and the master strip both show level.

## What the editor showed while playing

In both formats the editor's meters, voice count and counters were live while the host played. Its two pictures of
the sound were not:

* CLAP capture: the portrait's caption reads "Lorenz · live · waiting for the first record · ρ = 36.0000 · 0 records
  (shown as points: too far apart to join)", the plot is empty, the scope says "newest 0 frames", and the footer
  says "34 gap(s) in the live trajectory (the picture was restarted, the sound is unaffected)".
* VST3 capture: "Lorenz · live · voice 17 · ρ = 36.0000 · 1824 records (shown as points…)": a cloud of unconnected
  points along the butterfly's diagonal; scope "newest 0 frames"; "20 gap(s)…".

Cause, as far as this run can tell: the host renders much faster than real time here (voice 17 about a second and a
half after Play means the three-note pattern had already started at least five times; the audio thread uses a whole
processor). The audio thread then publishes far more trajectory records and scope frames per editor frame than the
bounded rings hold, records are dropped (by design: telemetry is lossy and never blocks audio), and the editor, which
never joins samples across a gap, restarts its picture every frame. The caption and the gap counter say so on
screen; nothing false is drawn. Whether the picture is right at real-time pace **cannot be verified in this host on
this machine** (no paced audio device); it is verified outside a host by `at08_editor` (the plotted points equal the
engine's recorded states) and by the editor screenshots taken with a real-time engine
(`screenshots/editor-1040x660-lorenz-orbit-live.png`).

For the owner, with a sound card: open `live-clap.rawdawg` / `live-vst3.rawdawg` from a run's scratch `projects/`
folder (or any project with Attractor), open the plugin window, press Play, and look at the portrait and the scope.

Reported to the plugin's maintainers as an observation, not worked around here: under sustained telemetry loss the
editor shows no trajectory and no scope at all, although the records it did receive before each gap are contiguous.

## What was not exercised

| Step | Status | Why, and how to do it |
|---|---|---|
| Hearing it | NOT RUN | No sound card. Open one of the projects with a real device and listen. |
| The live trajectory and scope at real-time pace, in the host | BLOCKED | See above: the only audio device here is not paced. |
| Adding the instrument through the host's own browser | NOT RUN | The plugin was put on the channel by the project file, as in Mandelbrot's journey. In the host: Browser › Plugins. |
| Live MIDI keyboard, typing keyboard, recording notes | NOT RUN | No MIDI device; synthetic key events do not reach a window under WSLg. Notes came from the host's pattern. |
| Pitch bend and sustain from the host | NOT RUN (a run was tried and proved nothing) | CLAP: the host sends them as MIDI (read from source). VST3: the host does not send them ([finding 2](rawdawg-host-findings.md)). A pedal test by meter is meaningless when the pattern loops many times a second. Both paths are covered at the ABI by `at09_clap_abi` and `at10_vst3_abi`. With a sound card: a pattern with one short note and CC64 held. |
| Host Panic / reset | NOT RUN by observation | Read from source: a panic sends a note-off for every sounding note and then resets the plugin (CLAP `reset()`, which Attractor answers with `Engine::reset`; VST3 `setProcessing(false/true)`). Pressing Panic during a looping pattern here shows a lit meter a moment later either way. |
| Host automation clips | NOT RUN | The journey found no route to automate a third-party parameter and did not look further. The path automation uses (host value → plugin) was exercised by the drag in the host's parameter list. |
| Offline export | RUN: it is silent | A host limitation: [finding 1](rawdawg-host-findings.md). `--headless-render` with Attractor as the instrument: peak 0.000, exit 0, in both formats; with the host's own synth 0.340. |
| Latency against an exported file | NOT RUN | Not possible while the export leaves the instrument out. |
| Installing with `cargo xtask install` from a package | NOT RUN | That command was being written when this ran. Repeat with `--package dist/attractor-0.1.0-linux-x86_64`. |
| rawDAWg on Windows | NOT RUN | Would use the owner's live settings (Mandelbrot's finding about the configuration folder); needs the owner or a disposable account. |
| Other hosts (REAPER, Bitwig, …), validators | NOT RUN | None is installed; installing one needs the owner's approval. |

## Reliability of the driver

The journey uses the desktop's one pointer, which it shares with whoever is at the machine and with WSLg (which
moves the X pointer to the real mouse when a window maps). The driver compares the pointer with where it put it
before and after every click and drag, presses only when the window it aims at is under the pointer, and ends a
run in which this did not hold as **DISTURBED** (exit status 3): neither a pass nor a finding about the plugin.

Five runs were made while the script was being written and then recorded:

| Run | Script | Result |
|---|---|---|
| 1 | first version (with a pedal step and a Panic step, a meter box that was too narrow and green-only) | disturbed in the VST3 half; showed that the host free-runs, that the status-bar meter moves and turns amber, and that the pedal and Panic observations prove nothing |
| 2 | revised, VST3 only | 19 of 20: the one failure was a check that compared the idle preview before and after a save pixel for pixel, which the host's 32-bit parameter values make invalid for VST3 (now an observation, not a check) |
| 3 = recorded run A | final | VST3 20 of 20; CLAP DISTURBED (pointer moved before the drag in the editor: no edit, so the four checks that depend on it failed) |
| 4 | final | DISTURBED: a Stop click was not delivered in the CLAP half (19 of 20), and the VST3 half began with the host's meter already lit (2 of 20 failed); not reproduced |
| 5 = recorded run B | final, CLAP only | CLAP 20 of 20, exit 0 |

A failed check is never turned into a pass. No failure was a plugin result that came out wrong after the input had
demonstrably arrived. Run 4's VST3 start with a lit meter was not explained; it did not occur in runs 2 and 3.
