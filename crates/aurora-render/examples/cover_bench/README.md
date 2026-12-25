# Cover measurement microbenchmark

Run from the worktree root, without connecting to a grid:

```powershell
cargo run -p aurora-render --example cover_bench --locked
cargo run -p aurora-render --example cover_bench --locked -- --no-rt
cargo run -p aurora-render --example cover_bench --locked -- --validate-only
```

The benchmark requests a high-performance GPU and reports its backend, driver,
timestamp support and ray-query support. The second command disables hardware
ray queries even when the adapter supports them. The third validates both WGSL
modules without opening a GPU.

## Workloads

Deterministically generated rectangular and triangular prisms, including some
objects with two separated pieces, are sampled by 64, 256 or 1024 parallel
rays on an orthographic grid. The object counts are 64, 512 and 4096. Depths
range from 0 to 100 metres. All rays start in air and extend beyond the scene.

The independent CPU reference tests each sample against the convex footprint
of each object and sums the lengths of its solid intervals. Overlap between
different objects contributes to each object's thickness. The results therefore
measure **summed object thickness**, not the union of occupied intervals.
Millimetre quantization is used on all GPU paths.

## Compared implementations

- **Bounds:** per-sample scan of object AABBs. A second variant traverses the
  object hierarchy before scanning each leaf. Both are approximate on
  nonrectangular footprints and objects with gaps.
- **Raster:** one depth-disabled raster pass in a small target. Fragment
  atomics accumulate signed surface depths and a per-sample object-ID bitset
  prevents duplicate object counts. Closed meshes with consistent winding have
  a useful algebraic property: exit depths minus entry depths equal the sum of
  occupied intervals. This avoids multiple depth-peeling passes. The 5x
  variant increases raster resolution while preserving the original sample
  locations. The exact variant rasterizes padded triangle bounds and evaluates
  the actual triangle/sample intersection in the fragment shader. This makes
  rasterization a conservative broad phase and avoids fixed-point coverage
  misses near triangle edges. The indexed exact variant reads the same
  24-byte Aurora Vertex layout and packed u16 index format used by production
  geometry, plus a primitive-to-object identity table.
- **Software BVH:** CPU-built median-split binary object hierarchy; GPU
  traverses it, then intersects leaf triangles. This uses the same object-ID
  bitset and signed crossing accumulation as raster.
- **Hardware RT:** a fixture BLAS and TLAS, using wgpu's ray query support.
  Candidate intersections are accumulated without confirming a closest hit.
  GPU object counts are deduplicated. BLAS/TLAS build wall time is reported
  separately.

Each approach has one warm-up and 40 timed repetitions. GPU P50/P95 are from
timestamp queries. On adapters with encoder timestamps, these include result
and bitset clears. Otherwise pass timestamps exclude explicit clears. CPU
encoding/submission and batched wall time are amortized over all repetitions.
The buffers are reused; allocation, uploads and CPU BVH construction are
outside the per-query timing. Exact triangle methods assert distinct-count
accuracy and a thickness tolerance proportional to the reference count. Result readback is only for the benchmark.

This is a standalone workload using Aurora's pinned wgpu dependency, with
synthetic triangle data and production-format indexed fixture buffers. It does
not yet use the viewer's live geometry arena,
camera projection or shared RT scene. It intentionally isolates the query
algorithms. A later renderer integration measurement needs real target rays,
terrain, animation, alpha masks, open or non-manifold meshes, depth clipping,
GPU culling, object identity mapping and live scene updates. Flat per-sample
object bitsets also need a memory budget or compact candidate indexing in
large regions. No general performance claim should be made from this test
alone.

## First measurement

Vulkan, GeForce RTX 3050 6GB Laptop GPU, driver 617.71. Encoder timestamps
include clears. All conventional methods below were measured on the run with
ray queries disabled. Hardware RT is from a separate run on the same adapter.

GPU median milliseconds per batch of sample rays (40 timed repetitions):

| Objects | Samples | Bounds scan | Bounds BVH | Raster | Raster 5x | Exact raster | Indexed exact | Triangle BVH | Hardware RT |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 64 | 64 | 0.0195 | 0.0143 | 0.0225 | 0.0082 | 0.0102 | 0.0113 | 0.0727 | 0.0256 |
| 64 | 256 | 0.0195 | 0.0164 | 0.0082 | 0.0082 | 0.0113 | 0.0113 | 0.0952 | 0.0307 |
| 64 | 1,024 | 0.0195 | 0.0164 | 0.0113 | 0.0113 | 0.0123 | 0.0123 | 0.0788 | 0.0348 |
| 512 | 64 | 0.1075 | 0.0348 | 0.0102 | 0.0113 | 0.0215 | 0.0215 | 0.3512 | 0.0748 |
| 512 | 256 | 0.1085 | 0.0348 | 0.0143 | 0.0143 | 0.0236 | 0.0236 | 0.3000 | 0.0717 |
| 512 | 1,024 | 0.1075 | 0.0307 | 0.0133 | 0.0164 | 0.0225 | 0.0225 | 0.2570 | 0.0430 |
| 4,096 | 64 | 0.8151 | 0.1004 | 0.0338 | 0.0348 | 0.1116 | 0.1126 | 2.8467 | 0.2806 |
| 4,096 | 256 | 0.8141 | 0.0891 | 0.0358 | 0.0358 | 0.1126 | 0.1137 | 2.2989 | 0.2724 |
| 4,096 | 1,024 | 0.8120 | 0.0829 | 0.0369 | 0.0532 | 0.1075 | 0.1075 | 2.1340 | 0.2621 |


For the 4096-object, 1024-sample workload:

| Method | Incorrect distinct counts (of 1024) | Thickness MAE (mm) | GPU P95 (ms) |
|---|---:|---:|---:|
| Bounds scan | 940 | 11555.566 | 0.8161 |
| Bounds BVH | 940 | 11555.566 | 0.0870 |
| Raster | 68 | 162.349 | 0.0379 |
| Raster 5x | 9 | 21.017 | 0.0553 |
| Exact raster | 0 | 0.026 | 1.4275 |
| Indexed exact | 0 | 0.026 | 0.3789 |
| Triangle BVH | 0 | 0.026 | 3.4447 |
| Hardware RT | 0 | 0.026 | 1.8002 |


Both exact raster variants had zero count mismatches across all nine workloads
in both runs. Software BVH and hardware queries also passed the exact count
and thickness checks. The approximate bounds methods dramatically overcount
in the dense scene. Increasing raster resolution reduces but does not eliminate
coverage errors. Exact triangle tests in the raster fragment shader eliminate
them on these fixtures.

Indexed exact raster is the most promising conventional GPU candidate. It
uses production-format vertex and index buffers, and needs neither a software
BVH nor a hardware acceleration structure. The median timing was lower than
the hardware ray-query reference in these orthographic workloads. This result
does not imply it is faster for arbitrary rays or a live scene. Some P95
timings exhibited roughly 1 to 3 ms spikes even in the tiny workloads;
sustained frame timing needs validation in the renderer.

The next integration experiment should use the GPU culling table to select
candidate draws, indexed scene geometry directly, conservative projected
bounds in perspective, and target-specific depth limits. The signed integration
must also have a defined policy for open meshes and rays starting/ending inside
an obstacle. Reuse the existing RT TLAS when it is already resident and compare
both approaches inside the same render frame before choosing the final path.

## Live renderer experiment

See the [overlapping sample-list results](LIST_RESULTS.md), the
[optimized results and implementation decision](OPTIMIZED_RESULTS.md)
and the [baseline live-scene results](LIVE_RESULTS.md).

The offline demo now has an opt-in comparison that runs every 15 rendered
frames after warm-up. The main renderer lends the experiment its current
`SceneGpu` buffers, reverse-Z depth texture, camera projection, and, after
normal ray-traced shadow scene preparation, the existing static and dynamic
top-level acceleration structures. It never builds an additional RT scene.

The raster path performs GPU face candidate selection using the actual object
bounds, camera frustum and current 40 m probe limit, writes a bounded list of
record/triangle pairs and emits a single indirect raster draw. The small raster
grid uses conservative projected triangle rectangles with exact perspective
ray intersections in the fragment stage. Both methods record bounded surface
crossings and use the same GPU resolver to collapse duplicate hits, count
distinct objects and sum confirmed solid intervals. Open shells, inconsistent
winding, coincident opposing surfaces, unmatched crossings and buffer overflow
are flagged as ambiguous. Unmatched crossings contribute no unconfirmed thickness.

The experiment deliberately compares a common domain of opaque rigid world
faces, including moving rigid objects. Terrain, alpha masks, translucent
faces, posed bodies, attachments and portal-clipped geometry are outside this
first comparison. Avatar bounds choose sample endpoints when a ray intersects
them. Grid mode also measures rays ending 40 m away; avatar mode measures only
rays that intersect an avatar bound. All modes use a GPU-compacted avatar list.
The sparse `direct-check` mode emits up to five samples per eligible avatar into
a 32 by 32 atlas and checks all resolved samples against geometry. `direct`
also skips samples classified as clear by scene depth. Collisions select a
single nearest sample in each atlas cell. Both direct modes restrict the
raster broad phase to cells with active rays.

`list-check` keeps all valid avatar probes in a compact per-cell linked list
and measures each independently. `list` applies the experimental depth-skip
shortcut to this list. HUD mode uses `list-check` because depth can incorrectly
classify an occluded sample as clear during camera movement.

The viewer must be built with its ordinary development profile. From this
worktree root:

```powershell
cargo build -p aurora-viewer --locked --offline
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario plaza-rt
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-raster
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-rt -TargetMode direct-check
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-rt -TargetMode list-check
cargo run -p aurora-render --example cover_bench --locked --offline -- --test-live-crossings
```

The launcher uses only local demo scenes and launch-local settings. It
captures a frame and closes each viewer. Results and captures are in
`.scratch/cover-lists` by default. Earlier optimized logs are in
`.scratch/cover-optimized` and original baseline logs in `.scratch/cover-live`.
Timings distinguish sample preparation, GPU candidate
gathering, indexed rasterization and reconciliation, RT queries and
reconciliation, and CPU command encoding. Aurora's existing `rt shadows: pose`
profile line measures the original RT scene build, which is shared with
lighting. Cross-backend comparisons report distinct-count and crossing
mismatches, uncertainty flags and thickness disagreement in millimetres; they are
agreement measurements and do not imply independent ground truth for the
demo's open or partially loaded meshes.

## Cover visualization prototype

The Combat preference **Active targeting** enables the HUD in the normal
viewer, with mouselook-only or external-camera use and adjustable intensity,
range and obstruction depth. `AURORA_COVER_HUD=1` still opts in for the
offline demo while in mouselook. It uses
the full overlapping-probe list, selects RT only when the lighting scene is
resident, and otherwise uses indexed rasterization. It aggregates counts,
confirmed thickness and uncertainty per avatar on the GPU. Aurora's existing
posed selection-ID pipeline resolves the target silhouettes in a private depth
image and reduces their screen bounds for tight corner brackets. A separate
ID and depth mask contains just the focused target's nearest solid obstacle,
including its visually transparent portions. The post-process composites
through-cover outlines and the same world-space grid used by the rez effect.
The reticle-nearest target gets the strongest grid, bracket
and outline, while other avatars retain quieter indicators. Impostors receive
bounds indicators. The color responds to the measured obstacles, and uncertain
samples shift towards amber. Adapters without multi-draw indirect count use the
same GPU-generated draw list with empty commands in its unused tail.

Capture an offline demonstration with benchmark logging:

```powershell
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario plaza-rt -TargetMode list-check -Hud -CaptureFrame 900 -OutputFolder cover-hud
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-raster -TargetMode list-check -Hud -Gpu 1 -CaptureFrame 900 -OutputFolder cover-hud
```

For an interactive offline demo, launch with `AURORA_DEMO=1` and
`AURORA_COVER_HUD=1` using launch-local environment variables. Leaving
mouselook disables the visualization. With only the HUD flag set there is
no benchmark readback or paired-backend measurement. Phantom prims are filtered
from cover queries in both backends. Resident RT handles opaque and masked
faces; indexed raster fills in invisible and blended faces. The geometry domain
remains locally loaded rigid world prims, independent of visual alpha.

During benchmark captures the HUD preparation (GPU summary and command list)
and the draw (posed mask and compositing) have independent GPU timestamps.
