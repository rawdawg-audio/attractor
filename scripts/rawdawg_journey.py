#!/usr/bin/env python3
"""The Attractor user journey in an unmodified rawDAWg, with machine-checked results (AT-14).

A verification aid, not part of the plugin and not run by CI: it needs a built
rawDAWg, an X display and the two Attractor bundles. Everything rawDAWg reads or
writes is redirected into a scratch directory (home, configuration, data, cache,
catalogue, plugin folders, project copies); the rawDAWg checkout is only read.

    python3 scripts/rawdawg_journey.py --rawdawg-bin /path/to/rawdawg --rawdawg-src /path/to/rawDAWg \\
        --package dist/attractor-0.1.0-linux-x86_64 --scratch /path/to/empty/scratch \\
        --out docs/verification/screenshots [--event-horizon "/path/to/Event Horizon.clap"] \\
        | tee docs/verification/logs/rawdawg-journey.txt

`--package` is a directory with the package layout: `Attractor.clap` and
`Attractor.vst3/Contents/x86_64-linux/Attractor.so`. `--rawdawg-src` is only read
(`fixtures/demo.rawdawg`, the commit).

What it does, for the CLAP and then the VST3 build:

 1. copies the bundles into the scratch plugin folders and scans them;
 2. renders the demo project offline with rawDAWg's own synth and with Attractor (a host finding, reported);
 3. opens a project whose instrument is Attractor with a saved, non-default state (Lorenz, Orbit); opens the
    editor; drags Dynamics in the editor; plays a three-note chord; stops; saves; checks the saved state;
 4. reopens the saved project; checks the editor shows the saved patch; drags Dynamics in the host's parameter
    list; checks the editor follows; plays and stops again; saves; checks the saved state;
 5. with --event-horizon: plays Attractor through Event Horizon as an insert effect.

The pixel positions are those of rawDAWg at 15e35b3 in its default 1440x900 window and of Attractor's
editor at 1040x660. A layout change in either shows up as a failed check, not as a pass.
There is no sound card on the machine this was written on: every "plays" below is a meter reading.
rawDAWg's only device there is ALSA's `null`, which takes samples as fast as they are made, so the host
renders faster than real time: nothing below depends on how long a note lasts in wall-clock time.
"""
import argparse
import base64
import json
import os
import shutil
import struct
import subprocess
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)

# rawDAWg's main window (1440x900).
PLAY, STOP, FILE_MENU, FILE_SAVE, OPEN_PLUGIN = "126,43", "173,43", "26,14", "53,101", "447,506"
HOST_DYNAMICS_DRAG = "392,590,340,590"  # the Dynamics slider of the host's own parameter list, 0.8 -> about 0.2
HOST_LIST = (228, 520, 520, 870)  # the host's parameter list (x0, x1, y0, y1)
STATUS_METER = (250, 720, 878, 894)  # master meter in the status bar (its place moves with the status text)
MIXER_MASTER, MIXER_INSERT = (262, 290, 370, 525), (412, 440, 370, 525)
# Attractor's editor (1040x660).
EDITOR_DYNAMICS_DRAG = "742,129,790,129"  # the Dynamics slider, 0.4 -> about 0.8
EDITOR_PORTRAIT = (12, 568, 84, 455)
EDITOR_DYNAMICS_VALUE = (822, 880, 120, 140)  # the number next to the Dynamics slider
EDITOR_METERS = (755, 1032, 586, 600)
EDITOR_WINDOW, EDITOR_CHILD, MAIN = "Attractor — Synth", "^Attractor$", "^rawDAWg"

# Lorenz, Orbit, Dynamics 0.4 (the default patch is Rössler, Tuned, Dynamics 0.914).
STATE = {
    "kind": "attractor-state",
    "version": 1,
    "params": {
        "model": 0, "mode": 0, "dynamics": 0.4, "rate": 1.0, "projection": 0.0, "influence": 0.65, "width": 1.0,
        "attack_ms": 20.0, "decay_ms": 250.0, "sustain": 0.75, "release_ms": 300.0, "velocity": 0.8, "output_db": 0.0, "seed": 7,
    },
}  # fmt: skip
CLAP_ID = "com.leo-aa88.attractor"
VST3_CLASS = "1CD9111E93BB470FB82722B8B3ABC044"

failures = []
disturbances = []
tally = {}


def check(what, ok, detail=""):
    print(f"  {'ok  ' if ok else 'FAIL'} {what}{' (' + detail + ')' if detail else ''}")
    if not ok:
        failures.append(what)
    section = tally.setdefault(check.section, [0, 0])
    section[0 if ok else 1] += 1


check.section = "setup"


def read_png(path):
    if not os.path.exists(path):
        # The step that should have taken it failed (and was reported): compare against nothing.
        return []
    data = open(path, "rb").read()
    pos, idat, width, height = 8, b"", 0, 0
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos : pos + 8])
        body = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height = struct.unpack(">II", body[:8])
        elif kind == b"IDAT":
            idat += body
    raw = zlib.decompress(idat)
    stride = 3 * width + 1
    return [raw[y * stride + 1 : (y + 1) * stride] for y in range(height)]


def meter_pixels(path, box):
    """Counts the lit (green or amber) pixels of a level meter inside `box` (x0, x1, y0, y1); -1 without a picture."""
    rows = read_png(path)
    if not rows:
        return -1
    x0, x1, y0, y1 = box
    count = 0
    for y in range(y0, y1):
        row = rows[y]
        for x in range(x0, x1):
            r, g, b = row[3 * x], row[3 * x + 1], row[3 * x + 2]
            green = g > 170 and r < 160 and b < 180 and g - r > 50
            amber = r > 200 and 140 < g < 215 and b < 150
            if green or amber:
                count += 1
    return count


def bright_pixels(path, box):
    """Counts the pixels inside `box` that are clearly lighter than the editor's background."""
    rows = read_png(path)
    if not rows:
        return -1
    x0, x1, y0, y1 = box
    return sum(1 for y in range(y0, y1) for x in range(x0, x1) if max(rows[y][3 * x : 3 * x + 3]) > 120)


def region(path, box):
    rows = read_png(path)
    if not rows:
        return None
    x0, x1, y0, y1 = box
    return b"".join(rows[y][3 * x0 : 3 * x1] for y in range(y0, y1))


def same(a, b, box):
    """The region is pixel-identical in two screenshots (both must exist)."""
    return os.path.exists(a) and os.path.exists(b) and region(a, box) == region(b, box)


def differ(a, b, box):
    """The region differs between two screenshots (both must exist)."""
    return os.path.exists(a) and os.path.exists(b) and region(a, box) != region(b, box)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rawdawg-bin", required=True, help="the rawdawg executable to run (never written to)")
    ap.add_argument("--rawdawg-src", required=True, help="the checkout that binary was built from (read only): fixtures/demo.rawdawg, the commit")
    ap.add_argument("--package", required=True, help="a directory holding Attractor.clap and Attractor.vst3/ (the package layout)")
    ap.add_argument("--scratch", required=True, help="an empty or absent directory; everything rawDAWg touches goes here")
    ap.add_argument("--out", required=True, help="directory for the screenshots")
    ap.add_argument("--event-horizon", help="path to an Event Horizon.clap to use as an insert effect")
    ap.add_argument("--formats", default="clap,vst3", help="which builds to take through steps 3 to 5 (default: clap,vst3)")
    args = ap.parse_args()

    binary = os.path.abspath(os.path.expanduser(args.rawdawg_bin))
    source = os.path.abspath(os.path.expanduser(args.rawdawg_src))
    demo = os.path.join(source, "fixtures", "demo.rawdawg")
    scratch, out, package = (os.path.abspath(p) for p in (args.scratch, args.out, args.package))
    if os.path.exists(scratch) and os.listdir(scratch):
        sys.exit(f"{scratch} is not empty: give an empty scratch directory")
    home = os.path.join(scratch, "home")
    for d in (home, os.path.join(scratch, "projects"), out):
        os.makedirs(d, exist_ok=True)
    # Screenshots of an earlier run must not stand in for a step that fails now.
    for old in os.listdir(out):
        if old.startswith("rawdawg-") and old.endswith(".png"):
            os.remove(os.path.join(out, old))
    env = dict(
        os.environ,
        HOME=home,
        XDG_CONFIG_HOME=f"{home}/.config",
        XDG_DATA_HOME=f"{home}/.local/share",
        XDG_CACHE_HOME=f"{home}/.cache",
        XDG_STATE_HOME=f"{home}/.local/state",
    )
    env.pop("CLAP_PATH", None)
    catalog = os.path.join(scratch, "catalog.json")

    def show(text):
        return text.replace(scratch, "<scratch>").replace(source, "<rawDAWg>").replace(os.path.dirname(binary), "<rawDAWg build>").replace(ROOT, "<attractor>")

    def run(command, **kw):
        print("$", show(" ".join(command)))
        return subprocess.run(command, capture_output=True, encoding="utf-8", errors="replace", check=False, **kw)

    def drive(project, preset, *steps):
        denv = dict(os.environ, RAWDAWG_BIN=binary, RAWDAWG_SCRATCH=scratch)
        done = subprocess.run(
            [sys.executable, os.path.join(HERE, "rawdawg_drive.py"), project, preset, *steps], env=denv, capture_output=True, encoding="utf-8", errors="replace", check=False
        )
        problems = [line for line in done.stdout.splitlines() if "no window" in line or "exited early" in line or "unknown" in line]
        for line in done.stdout.splitlines():
            if line.startswith("movewin:"):
                print("  " + line)
            if line.startswith("disturbed:"):
                print("  " + line)
                disturbances.append(line)
        check(f"rawDAWg driven through {os.path.basename(project)} ({preset})", done.returncode in (0, 3) and not problems, "; ".join(problems))

    def shot(name):
        return os.path.join(out, f"rawdawg-{name}.png")

    version = run([binary, "--version"]).stdout.strip()
    sha = run(["git", "-C", source, "rev-parse", "HEAD"]).stdout.strip()
    dirty = run(["git", "-C", source, "status", "--porcelain"]).stdout.strip()
    print(f"host: {version}, built from {sha}{' with uncommitted changes' if dirty else ' (clean checkout)'}")

    print("\n== 1. copy the bundles into the scratch plugin folders and scan")
    os.makedirs(f"{home}/.clap", exist_ok=True)
    os.makedirs(f"{home}/.vst3", exist_ok=True)
    shutil.copy(os.path.join(package, "Attractor.clap"), f"{home}/.clap/Attractor.clap")
    shutil.copytree(os.path.join(package, "Attractor.vst3"), f"{home}/.vst3/Attractor.vst3")
    if args.event_horizon:
        shutil.copy(args.event_horizon, f"{home}/.clap/")
    done = run([binary, "--scan-plugins", "--catalog", catalog], env=env)
    report = json.loads(done.stdout) if done.returncode == 0 else {"plugins": [], "quarantined": -1}
    found = {(p["format"], p["id"]): p for p in report["plugins"]}
    for p in report["plugins"]:
        print(f"  scanned {p['format']} {p['id']} '{p['name']}' {p['version']} vendor {p['vendor']} instrument={p['instrument']} effect={p['effect']} gui={p['gui']}")
    check("nothing quarantined", report["quarantined"] == 0)
    for key in (("clap", CLAP_ID), ("vst3", VST3_CLASS)):
        p = found.get(key)
        check(f"{key[0]} Attractor is listed as an instrument with an editor, not an effect", bool(p) and p["instrument"] and not p["effect"] and p["gui"])
        check(f"{key[0]} name, vendor and version are the declared ones", bool(p) and (p["name"], p["vendor"], p["version"]) == ("Attractor", "leo-aa88", "0.1.0"))
    effect = next((p for p in report["plugins"] if p["effect"]), None)
    if args.event_horizon:
        check("Event Horizon scanned as an effect", effect is not None)

    print("\n== projects: rawDAWg's demo with Attractor as the instrument, state Lorenz / Orbit / Dynamics 0.4")
    blob = base64.b64encode(json.dumps(STATE, indent=2).encode()).decode()
    instruments = {
        "clap": (CLAP_ID, {"format": "clap", "plugin_id": CLAP_ID, "clap_state_b64": blob}),
        "vst3": (VST3_CLASS, {"format": "vst3", "plugin_id": VST3_CLASS, "vst3_component_b64": blob, "vst3_controller_b64": blob}),
    }

    def note(n, tick, length, pitch):
        return {"id": f"00000000-0000-0000-0000-0000000a{n:04d}", "tick": tick, "duration_ticks": length, "pitch": pitch, "velocity": 0.9, "channel": 0}

    def project(name, fmt=None, insert=False, pattern=None):
        """A copy of the demo project. `pattern="chord"`: three notes held for 3.5 s of a 4 s loop
        at 60 BPM, no controllers (otherwise the demo's own motif, which has bends and controllers)."""
        path = os.path.join(scratch, "projects", f"{name}.rawdawg")
        shutil.copytree(demo, path)
        doc = json.load(open(os.path.join(path, "project.json"), encoding="utf-8"))
        doc["name"] = name
        if fmt:
            type_id, state = instruments[fmt]
            old = doc["channels"][0]["instrument"]
            doc["channels"][0]["instrument"] = {
                "id": old["id"], "format": fmt, "type_id": type_id, "display_name": "Attractor", "vendor": "leo-aa88",
                "version": found.get((fmt, type_id), {}).get("version", ""), "state_version": 1, "state": state, "bypass": False, "mix": 1.0,
            }  # fmt: skip
        if pattern:
            doc["tempo"] = [{"tick": 0, "us_per_quarter": 1000000}]
            lane = doc["patterns"][0]["lanes"][0]
            lane["notes"] = [note(1, 0, 3360, 48), note(2, 0, 3360, 55), note(3, 0, 3360, 64)]
            lane["controllers"] = []
        if insert:
            doc["mixer"]["channels"][1]["inserts"] = [{
                "id": "00000000-0000-0000-0000-0000e4000001", "format": effect["format"], "type_id": effect["id"],
                "display_name": effect["name"], "vendor": effect["vendor"], "version": effect["version"], "state_version": 1,
                "state": None, "bypass": False, "mix": 1.0,
            }]  # fmt: skip
        json.dump(doc, open(os.path.join(path, "project.json"), "w", encoding="utf-8"), indent=1)
        return path

    def saved(path):
        """Revision and, per state blob of the instrument, the saved (model, mode, dynamics)."""
        doc = json.load(open(os.path.join(path, "project.json"), encoding="utf-8"))
        state = doc["channels"][0]["instrument"]["state"] or {}
        out_ = {}
        for k, v in state.items():
            if k.endswith("_b64"):
                p = json.loads(base64.b64decode(v))["params"]
                out_[k] = (p["model"], p["mode"], p["dynamics"])
        return doc["revision"], out_

    print("\n== 2. offline render (host finding: are third-party instruments in it?)")
    check.section = "offline"
    peaks = {}
    for name, fmt in (("base", None), ("offline-clap", "clap"), ("offline-vst3", "vst3")):
        wav = os.path.join(scratch, f"{name}.wav")
        done = run([binary, "--headless-render", project(name, fmt), "--output", wav, "--mode", "pattern", "--tail", "2"], env=env)
        print("  " + show((done.stdout.strip() + " " + done.stderr.strip()).strip()))
        peaks[name] = float(done.stdout.split("peak ")[1].split(",")[0]) if "peak " in done.stdout else None
        check(f"headless render of {name} exits 0", done.returncode == 0)
    check("the native synth is in the offline render", (peaks["base"] or 0) > 0.05, f"peak {peaks['base']}")
    silent = peaks["offline-clap"] == 0.0 and peaks["offline-vst3"] == 0.0
    print(f"  FINDING: offline render with Attractor as the instrument is {'silent, exit 0' if silent else 'NOT silent'} (clap peak {peaks['offline-clap']}, vst3 peak {peaks['offline-vst3']})")

    for fmt in [f for f in args.formats.split(",") if f in ("clap", "vst3")]:
        check.section = fmt
        print(f"\n== 3. {fmt}: open with saved state, open the editor, edit in the editor, play a chord, stop, save")
        live = project(f"live-{fmt}", fmt, pattern="chord")
        s = lambda n: shot(f"{fmt}-{n}")  # noqa: E731
        drive(
            live, "advanced", "wait:5", f"origin:{MAIN}", f"grab:{MAIN}={s('1-host-opened')}", f"open:{OPEN_PLUGIN}={EDITOR_WINDOW}", "wait:1.5",
            f"movewin:{EDITOR_WINDOW}=860,250", f"origin:{EDITOR_CHILD}", "wait:1", f"grab:{EDITOR_CHILD}={s('2-editor-opened')}",
            f"drag:{EDITOR_DYNAMICS_DRAG}", "wait:1", f"grab:{EDITOR_CHILD}={s('3-editor-edited')}", f"grab:{MAIN}={s('3-host-after-editor-edit')}",
            f"origin:{MAIN}", f"click:{PLAY}", "wait:1.0", f"grab:{EDITOR_CHILD}={s('4-editor-playing')}", "wait:0.4",
            f"grab:{EDITOR_CHILD}={s('4b-editor-playing-later')}", f"grab:{MAIN}={s('5-host-playing')}",
            f"click:{STOP}", "wait:2.5", f"grab:{MAIN}={s('5b-host-stopped')}", f"grab:{EDITOR_CHILD}={s('5c-editor-stopped')}", "wait:0.5",
            f"grab:{EDITOR_CHILD}={s('5d-editor-stopped-later')}",
            f"click:{FILE_MENU}", "wait:1", f"click:{FILE_SAVE}", "wait:2", f"grab:{MAIN}={s('5e-host-saved')}", "kill",
        )  # fmt: skip
        idle, playing, stopped = (meter_pixels(s(n), STATUS_METER) for n in ("1-host-opened", "5-host-playing", "5b-host-stopped"))
        check("the editor opened as a 1040x660 child of the host's window", len(read_png(s("2-editor-opened"))) == 660)
        check("master meter is dark before playback", idle == 0, f"{idle} lit pixels")
        check("master meter shows level while the pattern plays Attractor", playing > 40, f"{playing} lit pixels")
        check("the editor's Dynamics value changed with the drag", differ(s("2-editor-opened"), s("3-editor-edited"), EDITOR_DYNAMICS_VALUE))
        check("the host's parameter list followed the editor's edit", differ(s("1-host-opened"), s("3-host-after-editor-edit"), HOST_LIST))
        lit = (bright_pixels(s("2-editor-opened"), EDITOR_METERS), bright_pixels(s("4-editor-playing"), EDITOR_METERS))
        check("while playing, the editor's own level meters are lit", lit[1] > lit[0] + 300, f"meter-row bright pixels {lit[0]} idle, {lit[1]} playing")
        moving = differ(s("4-editor-playing"), s("4b-editor-playing-later"), EDITOR_PORTRAIT)
        print(f"  observed: the editor's phase portrait {'changes' if moving else 'does not change'} between two grabs 0.4 s apart while playing (read the screenshots for what it shows)")
        check("2.5 s after Stop the master meter is dark again (the notes ended with the host's note-offs)", stopped == 0, f"{stopped} lit pixels")
        check("after Stop the editor's portrait is still (two grabs 0.5 s apart are identical)", same(s("5c-editor-stopped"), s("5d-editor-stopped-later"), EDITOR_PORTRAIT))
        revision, states = saved(live)
        check("the project was saved by the host", revision >= 1, f"revision {revision}")
        check(
            "the saved plugin state holds the editor's edit and the rest of the patch",
            bool(states) and all(m == 0 and o == 0 and 0.7 < d < 0.9 for m, o, d in states.values()),
            f"(model, mode, dynamics) {states}",
        )
        first = states

        print(f"\n== 4. {fmt}: reopen, check the editor, edit in the host's parameter list, play, stop, save")
        drive(
            live, "advanced", "wait:5", f"origin:{MAIN}", f"open:{OPEN_PLUGIN}={EDITOR_WINDOW}", "wait:1.5", f"movewin:{EDITOR_WINDOW}=860,250", "wait:1",
            f"grab:{EDITOR_CHILD}={s('6-editor-reopened')}", f"origin:{MAIN}", f"drag:{HOST_DYNAMICS_DRAG}", "wait:1.2",
            f"grab:{EDITOR_CHILD}={s('7-editor-after-host-edit')}", f"grab:{MAIN}={s('8-host-after-host-edit')}",
            f"click:{PLAY}", "wait:0.8", f"grab:{MAIN}={s('9-host-playing-again')}", f"click:{STOP}", "wait:2.5", f"grab:{MAIN}={s('9b-host-stopped-again')}", f"click:{FILE_MENU}", "wait:1", f"click:{FILE_SAVE}", "wait:2", f"grab:{MAIN}={s('9c-host-saved')}", "kill",
        )  # fmt: skip
        check("after reopening, the editor's Dynamics value is the one saved (pixel-identical to before the save)", same(s("6-editor-reopened"), s("3-editor-edited"), EDITOR_DYNAMICS_VALUE))
        # Not a check: the preview of a chaotic system differs visibly for a Dynamics value that differs in
        # its eighth digit, and rawDAWg carries VST3 parameter values as 32-bit floats (host finding 6).
        print(f"  observed: the reopened editor's preview portrait is {'pixel-identical to' if same(s('6-editor-reopened'), s('5d-editor-stopped-later'), EDITOR_PORTRAIT) else 'not pixel-identical to'} the one before the save")
        check("the editor's Dynamics value follows the host's parameter change", differ(s("7-editor-after-host-edit"), s("6-editor-reopened"), EDITOR_DYNAMICS_VALUE))
        again, after = meter_pixels(s("9-host-playing-again"), STATUS_METER), meter_pixels(s("9b-host-stopped-again"), STATUS_METER)
        check("the reopened project plays again, and Stop ends it again", again > 40 and after == 0, f"{again} lit pixels playing, {after} after Stop")
        revision, states = saved(live)
        check(
            "the saved plugin state holds the host's edit",
            revision >= 2 and bool(states) and all(m == 0 and o == 0 and 0.1 < d < 0.3 for m, o, d in states.values()),
            f"revision {revision}, (model, mode, dynamics) {states}",
        )
        print(f"  saved (model, mode, dynamics) after the editor edit: {first}; after the host edit: {states}")
        # The mixer view prints the latency the host compensates ("output latency N frames"): kept as a
        # screenshot to be read, since nothing here reads text.
        drive(live, "mixer", "wait:5", f"origin:{MAIN}", f"grab:{MAIN}={s('10-mixer-latency')}", "kill")

        if args.event_horizon and effect:
            print(f"\n== 5. {fmt}: Attractor through Event Horizon as an insert")
            routed = project(f"routed-{fmt}", fmt, insert=True, pattern="chord")
            drive(
                routed, "mixer", "wait:5", f"origin:{MAIN}", f"grab:{MAIN}={s('12-insert-idle')}", f"click:{PLAY}", "wait:1.6",
                f"grab:{MAIN}={s('13-insert-playing')}", f"click:{STOP}", "wait:0.3", "kill",
            )  # fmt: skip
            for label, box in (("insert strip (after Event Horizon)", MIXER_INSERT), ("master strip", MIXER_MASTER)):
                idle, playing = meter_pixels(s("12-insert-idle"), box), meter_pixels(s("13-insert-playing"), box)
                check(f"{label}: dark when idle, level while playing", idle == 0 and playing > 40, f"{idle} -> {playing} lit pixels")

    print("\ntally (ok / failed): " + ", ".join(f"{k} {v[0]}/{v[1]}" for k, v in tally.items()))
    if disturbances:
        # The desktop has one pointer, and someone else moved it while this ran: clicks may have
        # landed anywhere. Neither a pass nor a finding about the plugin.
        print(f"\nDISTURBED: the pointer was moved by another source {len(disturbances)} time(s); {len(failures)} failed checks. Repeat the run.")
        return 3
    print(f"\n{'PASSED' if not failures else 'FAILED'}: {len(failures)} failed checks")
    for f in failures:
        print("  failed:", f)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
