# rawDAWg host findings (to report upstream; nothing was changed in rawDAWg)

Reference host: rawDAWg, `rawdawg-audio/rawDAWg`, at `15e35b3aca40d8b90afda003742735de00720123` (2026-12-22 01:31
-03:00, branch `feat/piano-roll-note-pointers`; the checkout was clean at that commit when it was cloned). When this
work started the checkout stood at `ff30669` with uncommitted owner edits; the owner committed during the work. The
owner's checkout was only read: the host was built from a `git clone` of it in a scratch directory
(`cargo build --release --locked -p rawdawg`, Rust 1.99.0, `rawdawg 0.1.0`), so nothing was written into the
checkout, not even a build directory.

Mandelbrot recorded the same host at `ef18f64` (its `docs/verification/rawdawg-host-findings.md`). The host has
changed a great deal since; every item below was looked at again on the current revision. Each says how the fact
was established: **read from source** (not exercised) or **confirmed by running** (the runs are in
[rawdawg.md](rawdawg.md) and [logs/rawdawg-journey.txt](logs/rawdawg-journey.txt)). Nothing here is specific to
Attractor, and Attractor contains no code path that depends on rawDAWg. Line numbers are those of `15e35b3`.

## Summary against Mandelbrot's historical findings

| # | Historical finding (rawDAWg `ef18f64`) | Now (`15e35b3`) | How established |
|---|---|---|---|
| 1 | Offline export and `--headless-render` leave third-party instruments out | **Still true**: silent, exit 0, no warning | confirmed by running, and read from source |
| 2 | No VST3 `IMidiMapping`: no pitch bend, sustain or channel-mode messages for a VST3 instrument | **Still true** in the adapter (no controller or bend is translated for VST3) | read from source; a run could not decide it (section 2) |
| 3 | Controllers reach a CLAP plugin only as MIDI, and only if note port 0 lists the MIDI dialect | **Still true**; notes still go as CLAP note events when the CLAP dialect is listed | read from source |
| 4 | Plugin output events (`NOTE_END`, gestures) are not read | **Still true**, now by an explicit sink that accepts and discards every event | read from source |
| 5 | (new for Attractor) Is an instrument's reported latency read and compensated? | **Yes** in the live engine: the mixer shows "output latency 16 frames" with Attractor as the instrument, in both formats. The offline path cannot be checked (finding 1) | confirmed by running (screenshot), and read from source |

Changed since `ef18f64` (read from source, relevant to an instrument): the host now sends `NOTE_CHOKE` to a plugin
that takes CLAP notes (`clap.rs:940-966`); a panic resets the plugin (CLAP `reset()`, `clap.rs:857-862`; VST3
`setProcessing(false)` then `(true)` on the processing thread, `vst3.rs:1936-1952`) after sending a note-off for
every sounding note; the host reads the instrument's latency (finding 5).

## 1. Offline export and `--headless-render` do not run third-party plugins

Status: **confirmed by running** and read from source.

```text
rawdawg --headless-render base.rawdawg         --output base.wav --mode pattern --tail 2   → peak 0.340   (rawDAWg's own synth)
rawdawg --headless-render offline-clap.rawdawg --output clap.wav --mode pattern --tail 2   → peak 0.000   (Attractor, CLAP)
rawdawg --headless-render offline-vst3.rawdawg --output vst3.wav --mode pattern --tail 2   → peak 0.000   (Attractor, VST3)
```

All three exit 0 and print no warning. The same instrument in the GUI engine drives the host's master meter
([rawdawg.md](rawdawg.md)), so the plugin and the projects are sound: the offline path leaves the instrument out.

* `crates/audio-engine/src/offline.rs:143` compiles the project with `compile(…)`;
  `crates/audio-engine/src/plan.rs:516` makes that `compile_with(…, &mut crate::externals::NoExternals)`;
  `NoExternals` (`crates/audio-engine/src/externals.rs:23-30`) returns `Ok(None)` for every instance, which the plan
  turns into a stand-in: silent for an instrument.
* `--headless-render` (`crates/app/src/cli.rs:169-209`) and File › Export (`crates/app/src/ui/export.rs`, which calls
  the same `export_project`) take this path. Neither prints or shows a warning about left-out plugins, although
  rawDAWg's own `docs/PLUGIN_API.md` §3 says an export with a placeholder "requires explicit confirmation".

Consequence for Attractor: **offline export of a channel played by Attractor is silence**, and the 16-frame latency
cannot be checked against an exported file.

**Minimal reproduction (any third-party instrument):** copy `fixtures/demo.rawdawg`, replace `channels[0].instrument`
with a third-party instrument instance (shape in section 6), run
`rawdawg --headless-render <copy> --output a.wav --mode pattern --tail 2`. Expected: the instrument is in `a.wav`, or
the export refuses or warns. Actual: silence for that channel, exit 0.

## 2. VST3: no `IMidiMapping`, so no pitch bend, sustain or channel-mode messages

Status: **read from source**. `grep -ci midimapping crates/plugin-host/src/*.rs` finds nothing. The VST3 adapter's
event translation (`crates/plugin-host/src/vst3.rs:1663-1776`) has arms for note on, note off and choke (sent as a
note-off), panic (note-offs for every sounding note), note pressure and note expression, and parameter values. There
is no arm for `EventKind::Control`, `EventKind::PitchBend` or `EventKind::ChannelPressure`: those events are not
turned into parameter changes through the plugin's `IMidiMapping`, and are dropped for a VST3 instrument.

Attractor implements the standard mapping (bend, CC64, CC120, CC121, CC123 on 16 channels); it is exercised through
the real ABI by `at10_vst3_abi`, not by this host.

A run to confirm it (one short note with CC64 held, then the host's meter long after the key-up) was tried and
**proved nothing** on this machine: the only audio device is ALSA's `null`, which the host feeds as fast as it can
render (section 7), so "long after the key-up" in wall-clock time is many passes of the looped pattern later, and
the meter is lit in either case. With a real device: play that pattern and listen for the note being held.

**Minimal reproduction (any VST3 instrument that implements `IMidiMapping`):** a pattern with a pitch-bend or CC64
event; the instrument's controller is never asked `getMidiControllerAssignment`, and no parameter change arrives.

## 3. CLAP: controllers only as MIDI, and only if note port 0 lists the MIDI dialect

Status: **read from source** (`crates/plugin-host/src/clap.rs`).

* Only note port 0 is examined; `supported_dialects` decides (`clap.rs:296-303`).
* Notes go as `CLAP_EVENT_NOTE_ON/OFF/CHOKE` with a real note ID when the port lists the CLAP dialect
  (`clap.rs:930-966`); as MIDI otherwise.
* Control changes, pitch bend and channel pressure are sent **only as `CLAP_EVENT_MIDI`, and only if the port also
  lists the MIDI dialect** (`clap.rs:982-992`). Attractor's note port lists both, so in this host its notes arrive
  as native note events and its bend and pedal as MIDI events on the same port. Attractor's rule that a key-up only
  ends a note of its own dialect does not get in the way here: the host sends each note's on and off in the same
  dialect.
* Note pressure and note expression events are sent to any plugin that takes CLAP notes (`clap.rs:993-1005`);
  Attractor ignores them (well-formed, unsupported).

Not confirmed by running, for the reason given in section 2 (the same test, the same device).

## 4. Plugin output events are not read

Status: **read from source**. Every `process` call is given `OutputEvents::void()` (`clap.rs:868-870`, used at
`clap.rs:1072-1073`), whose `try_push` accepts every event and discards it. So `NOTE_END`, and parameter gestures or
values sent from the audio thread, never reach the host; parameter values are polled on the main thread. For
Attractor this means its note-end queue always drains (the sink never refuses), and nothing depends on the host
acting on `NOTE_END`. The process status (`CONTINUE` / `SLEEP`) is ignored too: the plugin is processed in every
block.

## 5. Latency of an instrument is read and compensated (live engine)

Status: **confirmed by running** for the reading, read from source for the compensation.

* CLAP: `clap_plugin_latency.get` is read at instantiation and again after `activate`
  (`clap.rs:302`, `clap.rs:615-635`); VST3: `getLatencySamples` likewise (`vst3.rs:991`, `vst3.rs:1266-1271`).
* The plan takes each channel's instrument latency (`crates/audio-engine/src/plan.rs:716`), delays every shorter
  path feeding the same mixer node to match (`plan.rs:718-764`) and publishes the result as the output latency.
* By running: with Attractor as the only instrument and no insert, the mixer view prints **"output latency 16 frames
  (0.3 ms)"** in both formats (screenshots `rawdawg-clap-10-mixer-latency.png`, `rawdawg-vst3-10-mixer-latency.png`;
  with rawDAWg's own synth the fixture shows 0). 16 is `at_core::LATENCY_FRAMES`.

Not established: whether the host moves the *notes* earlier by that latency (so that an instrument with latency
sounds on the beat) or only aligns channels with each other; the code read aligns channels. And nothing about export
(finding 1). 16 frames is a third of a millisecond at 48 kHz.

## 6. Project files, command line and isolation (confirmed by running)

A third-party instrument replaces `channels[i].instrument`:

```json
{
  "id": "<uuid>", "format": "clap", "type_id": "com.leo-aa88.attractor",
  "display_name": "Attractor", "vendor": "leo-aa88", "version": "0.1.0", "state_version": 1,
  "state": { "format": "clap", "plugin_id": "com.leo-aa88.attractor", "clap_state_b64": "<base64 of the state>" },
  "bypass": false, "mix": 1.0
}
```

VST3: `"format": "vst3"`, `"type_id"` = `1CD9111E93BB470FB82722B8B3ABC044`, and
`"state": {"format":"vst3","plugin_id":"<same>","vst3_component_b64":"…","vst3_controller_b64":"…"}`.
`"state": null` means plugin defaults.

* Used: `--scan-plugins`, `--catalog FILE`, `--open PATH`, `--headless-render PROJECT --output FILE --mode pattern
  --tail S`, `--device alsa:null`, `--ui-preset advanced|mixer`, `--list-audio-devices`, `--version`.
* Linux search paths (`crates/plugin-host/src/scan.rs:30-67`): `$HOME/.clap`, `/usr/lib/clap`,
  `/usr/local/lib/clap`, `CLAP_PATH`; `$HOME/.vst3`, `/usr/lib/vst3`, `/usr/local/lib/vst3`. The four system folders
  do not exist on this machine; `CLAP_PATH` was removed from the environment.
* Configuration, catalogue and unsaved-project recovery go through `directories::ProjectDirs`
  (`crates/app/src/plugins.rs:21-26`, `prefs.rs:74`, `ui/mod.rs:506`): `$XDG_CONFIG_HOME/rawdawg`,
  `$XDG_DATA_HOME/rawdawg`, falling back to `$HOME`. With `HOME` and the XDG variables pointed at a scratch
  directory the host wrote only there (verified: [rawdawg.md](rawdawg.md), "Isolation"). Windows was not looked at
  again (Mandelbrot found that the configuration folder cannot be redirected there).

## 7. The `null` audio device is not paced

Status: **confirmed by running**. `rawdawg --list-audio-devices` offers one device on this machine, `alsa:null`
("Discard all samples (playback)…"). ALSA's `null` takes samples as fast as they are written, and the host's audio
thread does not pace itself: while a project plays, the thread `cpal_alsa_out` uses 99.9 % of a processor
(`top -H`), the status bar counts xruns, and the transport position read from eight screenshots half a second apart
is not a steady count (1:3, 1:2, 1:2, 1:2, 1:3, 1:4, 1:4, 1:2 at 60 BPM). So on a machine without a sound card the
host renders **faster than real time**. Not a hosting defect, but it decides what can be verified here:

* anything timed in wall-clock seconds against the music (a pedal, a release, a panic) cannot be observed;
* a plugin editor that shows a real-time picture of the audio receives far more audio per frame than a sound card
  would give it. Attractor's editor then reports gaps in its telemetry on every frame and, by its own rule of never
  joining samples across a gap, draws no trajectory and no scope while the notes play
  ([rawdawg.md](rawdawg.md), "What the editor showed while playing"). Its level meters and voice count are not
  affected.

## 8. Parameter values are carried as 32-bit floats

Status: **confirmed by running**, as Mandelbrot found (`set_param(&mut self, id, normalized: f32)` at
`clap.rs:747, 1207`, `vst3.rs:1413, 1969`).

* Dragging Dynamics in the host's parameter list to 0.2 stores **0.20000000298023224** in the plugin, in both formats.
* VST3 only: an edit made in the plugin's editor (`performEdit`, Dynamics 0.8) reaches the processor through the host
  as `f32`: the saved component state holds 0.800000011920929, the controller state 0.8. With CLAP the editor's edit
  does not pass through the host and the saved value is exactly 0.8.

The difference is 1.5e-8 of the range. For Attractor it has one visible consequence that is not a defect: the
editor's idle *preview* of a chaotic system is a different picture for a coefficient that differs in its eighth
digit, so after a save and reopen the VST3 preview is not pixel-identical to the one before (the CLAP one is).

## 9. What the journey confirmed about hosting (by running)

* The scanner classifies both builds as an instrument with an editor, reads name, vendor and version, and
  quarantines nothing.
* A project that names the plugin and carries its state restores that state on load, in both formats; the host's
  list shows the plugin's own text ("Lorenz", "Orbit", `0.400`, `20.0 ms`). Model is offered as a drop-down and Mode
  as a check box (from the stepped and enumerated flags).
* The editor is embedded in a host-owned X11 window (`Attractor — Synth`) at 1040×660 in both formats; pointer
  input reaches it.
* An edit in the editor is noticed by the host in both formats: the list follows and the project can be saved with
  it. A drag in the host's list reaches the plugin and its open editor in both formats.
* Pattern notes reach the instrument while the transport runs, and its output reaches the channel's mixer strip, an
  insert effect on that strip (Event Horizon), and the master. After Stop the meters are dark again.
* File › Save writes the plugin's state into `project.json`; reopening restores it.
