# NEXRAD Level II Velocity & Storm-Relative Velocity (Wayfinder)

**Proposed, not approved.** Wayfinder decision map for [#376](https://github.com/mitchross/radar-ng/issues/376)
(north-star step 5). **No code until these decision tickets are settled and approved.**

This builds on the settled reflectivity architecture in [level2-close-up.md](level2-close-up.md)
(anonymous `unidata-nexrad-level2-chunks`, bounded `nexrad-data` / `nexrad-decode`, immutable polar
sweeps in RustFS, on-demand XYZ rendering, and the `radar-ng-level2` worker pool).

---

## Product Boundary

- **Separately labelled expert product** in the layer picker (never silently blended into the
  default MRMS/Level II reflectivity layer).
- **Web + App parity:** both `web/` and `frontend/` expose the same Base Velocity (`VEL`) and
  Storm-Relative Velocity (`SRV`) layers, colour-vision-safe palettes, range/beam-height provenance,
  and radar-site radial direction cues.
- **No multi-station velocity mosaics:** radial velocity is defined strictly relative to a single
  radar antenna; stitching two radars with different viewing angles is physically meaningless.

---

## Wayfinder Decision Tickets (Settle Before Code)

| Decision Ticket | Question to Settle | Constraints & Tradeoffs | Acceptance Evidence |
|---|---|---|---|
| **V1 — Sweep & Moment Selection** | Which tilts and moments do we decode (`VEL` on lowest split-cut 0.5° only, or selectable tilts up to 1.5°)? How do we handle SAILS/MESO-SAILS repeated low velocity cuts and dual-PRF / Super-Res (`0.5° × 250 m`)? | Lowest split-cut velocity arrives slightly after the reflectivity cut in many VCPs. Decoding only the selected station's lowest velocity cut keeps memory and RustFS size bounded. | Real KGRR / KTLX Archive II samples across VCP 212, 215, 35 showing chunk timing, byte size, and gate geometry. |
| **V2 — Dealiasing & Range Folding** | Do we ship raw radial velocity with explicit range-folded (`RF`, purple) masking first, or run single-sweep dealiasing (e.g. region-based / VAD-assisted) on the worker? | Incorrect dealiasing creates false couplets; raw velocity with honest `Nyquist velocity` provenance and `RF` purple gates is safer for v1. Dealiasing can be a separate opt-in or v2 ticket. | Side-by-side comparison on a real aliased supercell sweep (e.g. Greenfield 2024 / Rolling Fork 2023) showing Nyquist bounds and `RF` gate preservation. |
| **V3 — Storm-Relative Velocity (SRV) Motion Vector** | How is the storm-motion vector `(u_s, v_s)` computed and presented for SRV (`v_srv = v_r - (u_s sin θ + v_s cos θ)`)? | Options: (a) local storm-cell track from `radar-storms` / optical flow, (b) Bunkers right-mover from HRRR/GFS 0–6 km shear, or (c) user-adjustable storm motion with an automatic default. Must display the exact motion vector used (`"Storm motion: 245° @ 32 kt"`). | Verified math + unit tests against known SRV reference outputs; clear fallback to Base Velocity if no motion vector is available. |
| **V4 — Palette, Colour-Vision Safety & Legend** | What diverging green/red (`inbound` / `outbound`) and colourblind-safe (`blue/orange` or `purple/cyan`) palettes, velocity range (`±64 kt` vs `±100 kt`), and `RF` colour do we standardize in `radar-tiler` and `/api/palettes`? | Standard meteorology uses green toward radar / red away from radar, which fails red-green colour-vision deficiency. Must ship a muted/colourblind-safe diverging table alongside classic, with zero-isodop neutral band and distinct `RF` purple. | Palette coverage test (`palette_coverage.rs`) + WCAG contrast check on light, dark, and satellite basemaps. |
| **V5 — Polar Sampling & Aliasing** | How do we sample radial velocity into XYZ tiles without smearing tight tornado couplets or interpolating across `RF` / Nyquist fold boundaries? | Bilinear interpolation across a `+55 kt / -55 kt` fold produces `0 kt` (erasing a tornado signature!). Velocity tiles MUST use nearest-gate sampling (or fold-aware circular interpolation) and preserve `RF` sentinel bits in packed tiles. | Synthetic couplet + real supercell tile tests confirming peak inbound/outbound gate values survive down to z10–z13 without zero-crossing artifacts. |
| **V6 — Capacity, Storage & Shadow Gate** | What additional CPU, RAM, and RustFS budget does decoding `VEL` alongside `REF` add to the 8-station `radar-ng-level2` pool? | Must stay within the existing pool's QC p95 ≤ 25 ms/sweep and 1 GiB hot-sweep / 512 MiB hot-tile budgets, or define explicit incremental headroom before enabling. | Recorded benchmark on real VCP 212 volume with `REF + VEL + RHO + ZDR`, plus shadow-pilot pass after #293 completes. |

---

## Sequencing

1. Complete and merge regional Level II reflectivity launch gate ([#293](https://github.com/mitchross/radar-ng/issues/293)).
2. Resolve decision tickets **V1–V6** above (recording evidence on research branches or in linked issues).
3. Author the implementation spec (Rust decoder/sampler/palettes + Web + App parity) and obtain explicit approval before writing velocity code.
