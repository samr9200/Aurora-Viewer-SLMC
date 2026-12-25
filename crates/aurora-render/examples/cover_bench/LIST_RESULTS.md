# Overlapping avatar sample benchmark

The new per-cell sample list preserves each valid probe and its avatar/ordinal
identity. The head of each of 1,024 screen-atlas cells points into the same
GPU ray buffer. A compact append assigns each probe its own index; an atomic
exchange links its cell's previous head. Raster fragments traverse that cell's
list and perform the existing exact intersection for each probe. Resident RT
dispatches over the same rays. The bounded buffer holds 4,096 probes. Capacity
overflow is explicitly counted and the HUD omits results for saturated frames.

## Results

The controlled runs in `.scratch/cover-lists-stable` used the same offline
plaza and crowd demo, camera, graphics settings, capture frame 1,500 and
50 measured updates after frame 750 as the [optimized benchmark](OPTIMIZED_RESULTS.md).
All timings are GPU P50/P95 milliseconds per update including preparation and
the relevant backend. `list-check` measures every valid probe, including
samples that overlap other avatars in the coarse atlas.

| Adapter and scene | Previous selected samples | List selected samples | Prep P50/P95 | Raster update P50/P95 | RT update P50/P95 |
|---|---:|---:|---:|---:|---:|
| RTX 3050 paired, plaza | 30 | 45 | 0.029 / 0.030 | 0.306 / 0.312 | 0.112 / 0.116 |
| RTX 3050 paired, crowd | 68 | 165 | 0.026 / 0.027 | 0.292 / 0.298 | 0.147 / 0.157 |
| RTX 3050 RT disabled, crowd | 68 | 165 | 0.037 / 0.039 | 0.454 / 0.461 | — |
| Radeon 680M RT disabled, plaza | — | 45 | 0.024 / 0.027 | 0.174 / 0.183 | — |
| Radeon 680M RT disabled, crowd | 68 | 165 | 0.027 / 0.029 | 0.344 / 0.363 | — |

All valid probes were preserved, with no duplicate avatar/ordinal identifiers
or sample-list allocations exceeding capacity. The median plaza update had
45 valid probes from nine targets distributed over 30 cells, with a maximum
of four in one cell. The crowd had 165 probes from 33 targets in 68 cells,
with a maximum of eight in one cell. The compact candidate stage saw ten and
34 avatar bounds respectively. Off-screen or out-of-range projections never
become probes. The new workload tests 2.43 times as many crowd rays as
the prior nearest-winner atlas. The corresponding Radeon raster time rose
from 0.304 ms to 0.344 ms, and resident RT from 0.106 ms to 0.147 ms.

### Accuracy and depth shortcut

| Paired workload | Samples | Distinct count differences | Crossing differences | Reliability flag differences | Thickness MAE | Maximum disagreement |
|---|---:|---:|---:|---:|---:|---:|
| Plaza | 2,250 | 0 | 0 | 0 | 0 mm | 0 mm |
| Crowd | 8,250 | 52 | 49 | 3 | 0.123 mm | 22 mm |

The new samples expose a minor remaining disagreement, often a pair of
crossings around a 21–22 mm interval. The crowded scene had 8,014 of 8,250
pairs marked reliable by both resolvers; the maximum disagreement was 22 mm.
No crossing-buffer overflow occurred. This compares agreement in live scene
geometry; the resolver's separate fixtures check known interval lengths.

The earlier moving-camera run (`.scratch/cover-lists`) had 6,622 paired rays
and ten false-clear depth classifications from newly retained probes after
frame 750. Its final capture was outside mouselook. The controlled repeat
had no false-clear classifications; the movement result prevents treating
screen depth as an authoritative substitute for geometry traversal. HUD mode
uses `list-check` and retains uncertainty on incomplete intervals.

## Reproduction

```powershell
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-rt -TargetMode list-check -CaptureFrame 1500 -OutputFolder cover-lists-stable
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-raster -TargetMode list-check -CaptureFrame 1500 -Gpu 1 -OutputFolder cover-lists-stable
python crates/aurora-render/examples/cover_bench/summarize_live.py .scratch/cover-lists-stable --first-frame 750
```

## HUD prototype validation

The focused HUD was captured in mouselook on the RTX 3050 with resident ray
queries and on the Radeon 680M with RT disabled. Both show the rez grid on
foreground world surfaces, the posed target outline when geometry is present,
and target brackets. The reticle-nearest target gets the stronger effect.
Other targets remain visible as subdued indicators. Targets and their cover
summaries stay on the GPU, and visible obstacle surfaces use existing depth.

The focused HUD timing runs in `.scratch/cover-hud-focused` captured frame
1,050, with 20 stable measurements from frame 750. GPU milliseconds per
update include the selected geometry backend and the measured HUD passes.

| Adapter and scene | HUD work P50/P95 | Cover + HUD P50/P95 |
|---|---:|---:|
| RTX 3050 resident RT, plaza | 0.129 / 1.365 | 0.224 / 1.716 |
| Radeon 680M conventional raster, crowd | 0.443 / 0.493 | 0.833 / 0.948 |

The RTX measurements alternate paired benchmark frames with single-backend HUD
frames and exhibit substantial GPU scheduling variance at P95. The table sums
the selected backend and HUD stages per frame; actual benchmark frames also
perform the comparison backend. Both captures completed, with no list or
crossing overflow. The paired plaza HUD run had exact agreement across 900
measured rays. The independent 16 crossing and two contended list fixture
cases passed on the Radeon, and strict Clippy completed successfully.

The HUD is currently opted in for the offline demo, with mouselook gating.
The overlay is a lower-density visualization of the sampled cover, and uses
the loaded pose geometry available to the normal selection pass. It degrades
to a bounds indicator for impostors. The per-cell list capacity and the
existing opaque rigid geometry domain remain explicit limitations.
