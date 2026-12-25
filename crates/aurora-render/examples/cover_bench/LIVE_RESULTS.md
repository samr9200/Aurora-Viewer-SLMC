# Live renderer cover benchmark

## Results

All timings below are measured on Aurora's actual GPU scene in the offline
demo, using persistent mouselook from the `ml-zoom-alt` camera scenario.
The first 750 frame indices are excluded. Each row is a separate run, with
both backends measured on the same frames in the paired RT runs. No candidate
buffer overflow occurred.

- GPU: NVIDIA GeForce RTX 3050 6GB Laptop (Vulkan driver 617.71) and Radeon
  680M integrated (Vulkan AMD proprietary driver 25.10.45.30).
- Viewer: development profile, 960 by 540 window, medium graphics, shadows
  quality 3, 100% render scale, texture budget 1536 MB, 60 FPS cap.
- Plaza: eight extra demo avatars. Busy crowd: 32 extra avatars with the busy
  scene's moving rigid spinners and 750 texture-stress objects, including 92
  movers in the live scene profile.
- Each query uses a 16 by 16 grid of perspective rays, 40 m cap; avatar rays
  stop at the near side of a target sphere. The avatar-only run discards
  grid rays that miss an avatar bound. GPU timestamps include buffer clears.
  Results are read back asynchronously solely for benchmark comparison.

GPU P50 / P95 milliseconds per query update. Indexed raster includes candidate
gathering and rasterization; RT includes candidate ray traversal only, reusing
the lighting renderer's existing acceleration structures. Preparation is shared.

| Adapter / scene | Samples | Objects | Candidate triangles | Ray prep | Indexed raster | Resident RT |
|---|---:|---:|---:|---:|---:|---:|
| RTX 3050, RT enabled / Plaza | 256 | 514 | 3,948 | 0.247 / 0.252 | 0.258 / 0.264 | 0.066 / 0.069 |
| RTX 3050, RT enabled / Crowd | 256 | 3,130 | 15,360 | 1.222 / 1.230 | 0.251 / 0.256 | 0.221 / 0.225 |
| RTX 3050, RT enabled / Crowd, avatar rays only | 37 | 3,130 | 15,360 | 1.188 / 1.203 | 0.244 / 0.252 | 0.062 / 0.066 |
| RTX 3050, RT disabled / Plaza | 256 | 514 | 3,948 | 0.345 / 0.348 | 0.407 / 0.418 | — |
| RTX 3050, RT disabled / Crowd | 256 | 3,130 | 15,360 | 1.718 / 1.766 | 0.385 / 0.397 | — |
| Radeon 680M, RT disabled / Plaza | 256 | 514 | 3,948 | 0.099 / 0.119 | 0.258 / 0.552 | — |
| Radeon 680M, RT disabled / Crowd | 256 | 3,130 | 15,360 | 0.494 / 0.644 | 0.387 / 0.791 | — |


End-to-end measurement GPU milliseconds per update (preparation + one backend,
excluding HUD drawing and existing lighting). These are directly summed
per measured frame before calculating percentile statistics:

| Adapter / scene | Raster total P50/P95 | Resident RT total P50/P95 |
|---|---:|---:|
| RTX 3050, RT enabled / Plaza | 0.505 / 0.516 | 0.312 / 0.320 |
| RTX 3050, RT enabled / Crowd | 1.474 / 1.486 | 1.444 / 1.456 |
| RTX 3050, RT enabled / Crowd, avatar rays only | 1.433 / 1.454 | 1.250 / 1.268 |
| RTX 3050, RT disabled / Plaza | 0.752 / 0.766 | — |
| RTX 3050, RT disabled / Crowd | 2.103 / 2.163 | — |
| Radeon 680M, RT disabled / Plaza | 0.359 / 0.654 | — |
| Radeon 680M, RT disabled / Crowd | 0.885 / 1.266 | — |


## Cross-backend agreement

| Paired live scene | Measurements | Total tested rays | Distinct count mismatch | Surface crossing mismatch | Thickness mean absolute disagreement |
|---|---:|---:|---:|---:|---:|
| Plaza | 50 | 12,800 | 0 | 50 | 114.090 mm |
| Crowd | 50 | 12,800 | 0 | 150 | 256.402 mm |
| Crowd, avatar rays only | 50 | 1,875 | 0 | 0 | 0.005 mm |


The count agreement across the three sustained-mouselook RT runs was exact
for all 27,475 paired samples. The avatar-only run agreed on the number of
crossings as well and had effectively zero thickness disagreement at
millimetre quantization. The full-grid runs exposed a small fraction of
surface-crossing disagreements with disproportionately large thickness errors.
The reference is the other backend, not independently labeled world geometry.
Signed remaining-length integration amplifies a missed or repeated crossing
on a long segment. Closed objects, open surfaces, coincident triangle edges,
camera-inside cases and stale RT geometry need targeted interval validation
before using thickness as a reliable cover metric.

## Ray tracing scene update cost

The existing ray-traced shadow profiler reported representative stable 240-frame
averages of 0.027-0.040 ms pose and 0.162-0.170 ms acceleration-structure build
in the plaza. In the busy crowd it reported 0.032-0.040 ms pose and
0.217-0.221 ms build, including 192 moving faces in the ray-tracing scene.
Those costs already support lighting while the structures are resident.
The cover experiment did not allocate or build a second acceleration structure.
When a user has lighting RT disabled, turning it on solely for sporadic HUD
queries would introduce scene preparation costs that the conventional path
needs no equivalent of.

## Implementation recommendation

1. Use a shared GPU target/visibility stage, the existing scene depth and
   target silhouettes. Compact avatar candidates once, then emit only
   relevant target-specific sample rays. The current experiment scans every
   object for each grid ray; its preparation is the dominant cost at 3,130
   objects and is not a production target-selection implementation.
2. If Aurora's static and dynamic RT levels are already resident, query them.
   The target-only busy-crowd ray path took 0.062 ms P50, compared with
   0.244 ms for the raster backend in those same frames.
3. Otherwise use exact indexed rasterization on existing arena and culling
   buffers. Restrict candidates to the samples/target regions that need work,
   reuse earlier culling where safe for hidden geometry, and compact object
   identity storage. Disable or reduce query frequency under GPU pressure.
   The same path ran on the RTX with ray queries disabled and on the 680M.
4. Develop a shared per-object crossing reconciliation pass. Deduplicate
   coincident hits, pair entry and exit intervals consistently, clip to the
   target depth, and expose uncertainty when a mesh is open or the camera
   starts inside it. Define summed versus union thickness deliberately.
5. Feed verified cover data into the existing grid, outline and HUD composite
   system. Render the visual masks every frame, with cover queries at an
   adaptive lower cadence.

## Reproduce

Run from the isolated worktree root after building the viewer:

```powershell
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario all -CameraMode ml-zoom-alt -CaptureFrame 1500
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-rt -TargetMode avatars -CaptureFrame 1500
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario plaza-raster -Gpu 1 -CaptureFrame 1200
./crates/aurora-render/examples/cover_bench/run_live.ps1 -Scenario crowd-raster -Gpu 1 -CaptureFrame 1200
python ./crates/aurora-render/examples/cover_bench/summarize_live.py --first-frame 750
```

GPU index 1 refers to the Radeon adapter on this machine. Adapter ordering
may differ elsewhere. The first viewer build needed the supported
`AWS_LC_SYS_CMAKE=1` and `AWS_LC_SYS_PREBUILT_NASM=1` native dependency
configuration on this system. Use these launch-local build variables if the
normal build encounters the same native assembler error.

Raw timing logs, console logs and captures are in `.scratch/cover-live`.
The development build measures actual GPU execution; its CPU and whole-frame
results are not release-performance claims. Both shaders also passed the
standalone Naga validator with Aurora's pinned wgpu/naga version.

Scope: the comparison is deliberately limited to opaque rigid world faces
(including moving rigid objects). Terrain, alpha masks/blends, skinned or
anchored meshes and portal cuts are outside this first comparison. GPU
sample positions are a regular perspective grid, with actual avatar bounds
used as target endpoints, not the final arbitrary set of per-avatar joint
samples. No HUD rendering or aiming changes are enabled outside the
opt-in offline demo experiment.
