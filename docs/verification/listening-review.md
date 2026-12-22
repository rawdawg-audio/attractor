# Listening review (AT-15)

The owner's feedback on the dry renders, in the owner's words, with what it covers. Only the owner's statements
go here; measurements are in [listening-manifest.md](listening-manifest.md) and [acceptance.md](acceptance.md).

| Date | What was pointed to | Owner's words | Covers |
|---|---|---|---|
| 2026-12-22 | The listening set in `artifacts/listening/` (64 dry files of commit `1146f5d`'s engine, before the level fix below; the suggested order started with the Tuned renders, then Orbit, drones, sweeps, bend and steal) | "they seem fine" | A first overall impression. Which files were played was not stated |
| 2026-12-22 | "Edge of Order" | "edge of order is unadible" | A defect report. Confirmed by measurement: its energy was almost all below hearing (2 % above 40 Hz on C2; 16 dB under the Tuned patches A-weighted on A3) although its RMS matched the others. "Labyrinth" had the same problem. Both were redesigned and every level re-set by A-weighted level; the listening set was regenerated (`edge-of-order--middrone.wav` replaces `…--drone.wav`). Re-auditioned: see the next row |
| 2026-12-22 | The regenerated files of the redesigned "Edge of Order" and "Labyrinth" (listening set of commit `180efde`) | "Both audible" | The inaudibility defect is confirmed fixed by ear for these two patches. Which files and keys were played was not stated |

## Status

**Not signed off.** The remark is recorded as a first impression, not as the gate: AT-15 asks for explicit,
signed-off feedback on expressive dynamics, three discernible engines, Tuned in melody and chords, Orbit at low
rates, stereo, articulation, predictable gain, useful controls and an accurate visualization (the checklist at the
end of the listening manifest), and that has not been gone through. Nothing was heard in a host (the development
machine has no sound card), so the editor against the sound, and the plugin with Event Horizon, are unjudged.

Still for the owner to say:

1. Tuned as specified (phase index 1.5), or deeper (ADR 0003 has the measured options)?
2. Orbit's pitch offsets per model: accepted as they are?
3. The checklist items, one by one, or an explicit "signed off for 0.1".
