# Optimized live renderer cover benchmark

## Experiment

The second experiment repeats the [baseline](LIVE_RESULTS.md) in Aurora's
offline plaza and busy-crowd demo scenes, with the same mouselook camera,
graphics settings, 40 m range and 16 by 16 perspective grid. The plaza has
514 scene objects and the crowd has 3,130, including moving rigid geometry.
Each run captures frame 1,500. The tables use 50 query updates from frame
750 onwards per run, measured once per 15 rendered frames. Hardware RT uses
the lighting renderer's resident static and dynamic acceleration structures.
The conventional path reads the renderer's existing indexed geometry arena
and object/face culling buffers. The report includes no additional RT build
or HUD rendering cost.

The revised preparation stage visits scene objects once, compacts eligible
avatar bounds into a GPU list, and caches candidate flags for rigid geometry.
Grid rays then search the compact list. Both backends output a bounded record
of surface crossings. A common GPU resolver sorts them by object and depth,
reconciles same-facing duplicate hits within 2 mm, and sums confirmed closed
intervals. The resolver flags coincident opposing faces, unmatched crossings
and capacity overflow; incomplete intervals contribute no unconfirmed width.
The raster path uses exact ray/triangle intersections, and RT canonicalizes
candidate depths through the same triangle calculation where possible.

## Matched workload performance

GPU milliseconds per query update, including preparation and one geometry
backend. Percentiles are calculated after summing GPU stages for each frame.
Baseline and optimized runs use the same workload and adapter. RT and raster
are timed separately in paired runs; the renderer executes both only for
comparison. The GPU resolver is included in the optimized backend times.

| Adapter and scenario | Baseline prep P50 | Optimized prep P50/P95 | Baseline raster update P50/P95 | Optimized raster update P50/P95 | Baseline RT update P50/P95 | Optimized RT update P50/P95 |
|---|---:|---:|---:|---:|---:|---:|
| RTX 3050 paired, plaza grid | 0.247 | 0.028 / 0.030 | 0.505 / 0.516 | 0.296 / 0.301 | 0.312 / 0.320 | 0.100 / 0.105 |
| RTX 3050 paired, crowd grid | 1.222 | 0.030 / 0.031 | 1.474 / 1.486 | 0.321 / 0.329 | 1.444 / 1.456 | 0.244 / 0.251 |
| RTX 3050 paired, crowd avatar grid | 1.188 | 0.030 / 0.032 | 1.433 / 1.454 | 0.272 / 0.279 | 1.250 / 1.268 | 0.081 / 0.086 |
| RTX 3050 RT disabled, plaza grid | 0.345 | 0.038 / 0.039 | 0.752 / 0.766 | 0.450 / 0.464 | — | — |
| RTX 3050 RT disabled, crowd grid | 1.718 | 0.043 / 0.045 | 2.103 / 2.163 | 0.512 / 0.526 | — | — |
| Radeon 680M RT disabled, plaza grid | 0.099 | 0.023 / 0.025 | 0.359 / 0.654 | 0.185 / 0.253 | — | — |
| Radeon 680M RT disabled, crowd grid | 0.494 | 0.030 / 0.035 | 0.885 / 1.266 | 0.422 / 0.682 | — | — |

The RTX crowded full-grid preparation stage is 41 times faster. The paired
RT and raster updates are 5.9 and 4.6 times faster respectively. With RT off,
the crowded grid update is 4.1 times faster on the RTX and 2.1 times faster
on the Radeon. Different GPU clock/load states can affect the timings of
paired and RT-disabled runs. Median CPU command encoding across the optimized
runs ranged from 0.061 to 0.076 ms.

## Thickness reconciliation

| Paired live workload | Baseline disagreement (mean absolute mm) | Optimized paired samples | Count disagreements | Crossing disagreements | Maximum thickness disagreement (mm) |
|---|---:|---:|---:|---:|---:|
| Plaza grid | 114.090 | 12,800 | 0 | 0 | 0 |
| Crowd grid | 256.402 | 12,800 | 0 | 0 | 0 |
| Crowd avatar grid | 0.005 | 1,873 | 0 | 0 | 0 |
| Plaza direct-check | — | 1,500 | 0 | 0 | 0 |
| Crowd direct-check | — | 3,400 | 0 | 0 | 0 |
| Plaza direct | — | 1,150 | 0 | 0 | 0 |
| Crowd direct | — | 2,538 | 0 | 0 | 0 |
| Total | — | 36,061 | 0 | 0 | 0 |

Every paired sample had matching reliability flags and zero millimetre
thickness disagreement. No sample exceeded the crossing capacity (128 hits)
or candidate triangle capacity in the measured updates. The 16 independent
GPU fixtures cover known intervals, edge duplicates, interleaved objects,
separated pieces, overlapping shell intervals, unmatched surfaces, coincident
faces, overflow and large object slots. The live test establishes agreement
between backends in these scenes. The independent fixtures establish known
resolver outputs. General world geometry still requires additional validation
for open or non-manifold surfaces and rays ending inside obstacles.

## Sparse sampling and depth

The second workload emits up to five avatar-bound probes per visible avatar,
snapped to the depth texel centre and assigned to a 32 by 32 atlas. A nearest
sample wins each atlas cell. Active cells further restrict raster candidate
gathering using conservative projected object bounds. `direct-check` queries
all selected rays to detect false-clear depth classifications. `direct` omits
selected samples with known depth more than 5 cm beyond the endpoint.

| Adapter and scenario | Mode | Attempted / selected / queried samples (median) | Candidate triangles (median) | Raster update P50/P95 (ms) | RT update P50/P95 (ms) |
|---|---|---:|---:|---:|---:|
| RTX 3050 paired, plaza | direct-check | 45 / 30 / 30 | 2,394 | 0.297 / 0.304 | 0.091 / 0.096 |
| RTX 3050 paired, plaza | direct | 45 / 30 / 23 | 2,394 | 0.298 / 0.303 | 0.091 / 0.095 |
| RTX 3050 paired, crowd | direct-check | 165 / 68 / 68 | 7,962 | 0.261 / 0.268 | 0.106 / 0.111 |
| RTX 3050 paired, crowd | direct | 165 / 68 / 51 | 7,962 | 0.265 / 0.273 | 0.108 / 0.113 |
| RTX 3050 RT disabled, crowd | direct | 165 / 68 / 51 | 7,962 | 0.413 / 0.421 | — |
| Radeon 680M RT disabled, crowd | direct-check | 165 / 68 / 68 | 7,962 | 0.304 / 0.339 | — |
| Radeon 680M RT disabled, crowd | direct | 165 / 68 / 51 | 7,962 | 0.299 / 0.335 | — |

The checked sparse mode reduced crowd candidate triangles by 48.2% (from
15,360 to 7,962), and reduced the Radeon update from 0.422 to 0.304 ms. On
the RTX plaza the extra projected-bounds culling work roughly offset the
smaller candidate set, so sparse raster updates cost about the same as the
optimized grid. On the RTX crowd the avatar grid has the fastest measured RT
update at 0.081 ms, with a smaller and different ray workload.

No false-clear hits occurred among the 8,300 selected samples in the three
checked runs. The separate direct runs skipped 350 of 1,500 selected probes
in the paired plaza, 862 of 3,400 in the paired RTX crowd, 862 in the
RT-disabled RTX crowd and 860 in the Radeon crowd. This reduced traversal
work with little measurable end-to-end improvement. Screen-depth coverage
needs verification against other camera positions, geometry and rendering
settings before relying on the shortcut.

The atlas selected only 30 of 45 attempted plaza samples and 68 of 165
attempted crowd samples. Multiple samples from different or overlapping
avatars can occupy the same cell. Performance comparisons with grid modes
therefore use different sample sets. The current sparse atlas is an
experiment; final per-avatar sampling needs to preserve target identity and
multiple samples in overlapping cells.

## Implementation decision

- Retain GPU avatar compaction and the per-object crossing resolver for both
  geometry backends. All existing-geometry results can remain GPU-resident.
- Use resident RT when Aurora already has its acceleration structures for
  lighting. Use conservative indexed raster when those structures are
  unavailable. The measured conventional workload fits below 1 ms even at
  P95 in the crowded Radeon grid run.
- Keep projected object culling for sparse sampling where it reduces candidate
  work. Preserve all target samples in a subsequent per-cell list or layered
  atlas before using the sparse results for per-avatar effects.
- Keep the depth-clear skip experimental. It saved little time in these
  scenes, and the existing depth texture remains valuable for visibility and
  compositing decisions.
- Preserve the uncertainty result for incomplete intervals and overflow.
  The compared geometry domain remains opaque rigid world objects. Terrain,
  transparency and alpha masks, posed bodies and attachments, and portal
  geometry require separate coverage checks.

## Reproduction

The original baseline remains in `.scratch/cover-live`; revised scene logs,
screenshots and `summary.txt` are in `.scratch/cover-optimized`. Use the
`run_live.ps1` launcher with `-CaptureFrame 1500`, `-Gpu auto` for the RTX or
`-Gpu 1` for the Radeon on this machine, and `-TargetMode grid`, `avatars`,
`direct-check`, or `direct`. The launcher uses only the offline demo.

```powershell
cargo run -p aurora-render --example cover_bench --locked --offline -- --test-live-crossings
python crates/aurora-render/examples/cover_bench/summarize_live.py --first-frame 750
cargo clippy -p aurora-render --example cover_bench --locked --offline -- -D warnings
```
