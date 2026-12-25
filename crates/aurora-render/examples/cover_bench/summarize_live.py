"""Summarize completed local renderer cover experiment logs."""
import argparse
import re
import statistics
from pathlib import Path


def percentile(values, p):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(len(ordered) * p))]


def records(path, first_frame):
    for line in path.read_text(encoding="utf-8-sig", errors="replace").splitlines():
        if "cover bench frame=" not in line:
            continue
        tail = line.split("cover bench frame=", 1)[1]
        fields = dict(re.findall(r"(\w+)=([^\s]+)", "frame=" + tail))
        if int(fields["frame"]) < first_frame or int(fields["overflow"]) != 0:
            continue
        yield fields


def summarize(name, rows):
    if not rows:
        print(f"{name}: no qualifying measurements")
        return
    rt = [r for r in rows if r["rt"] == "true"]
    # If RT was requested, only compare frames with both resident levels.
    if "-rt" in name and not rt:
        print(f"{name}: no paired ray-tracing measurements; excluding")
        return
    paired = rt if rt else rows
    print(f"{name}: {len(paired)} measurements, {len(rt)} paired")
    for key in ("records", "objects", "candidates", "rays", "queried", "avatars", "avatar_candidates",
                "direct_attempts", "selected_targets", "sample_overflow", "sample_duplicates", "sample_cells", "max_cell_load",
                "depth_blocked", "depth_skipped", "clear_hits", "raster_hits",
                "ambiguous", "rt_ambiguous", "hit_overflow"):
        if key in paired[0]:
            print(f"  {key}: median {statistics.median(int(r[key]) for r in paired):.1f}")
    for key in ("hit_overflow", "sample_overflow", "sample_duplicates", "clear_hits", "depth_skipped"):
        if key in paired[0]:
            print(f"  {key}: sum {sum(int(r[key]) for r in paired)}")
    for key in ("prep_ms", "gather_ms", "raster_ms", "cpu_ms"):
        values = [float(r[key]) for r in paired]
        print(f"  {key}: p50 {statistics.median(values):.4f}, p95 {percentile(values, 0.95):.4f}")
    hud = [r for r in paired if r.get("hud") == "true"]
    if hud:
        for key in ("hud_prepare_ms", "hud_draw_ms"):
            values = [float(r[key]) for r in hud]
            print(f"  {key}: p50 {statistics.median(values):.4f}, p95 {percentile(values, 0.95):.4f}")
        hud_total = [float(r["hud_prepare_ms"]) + float(r["hud_draw_ms"]) for r in hud]
        print(f"  hud_total_ms: p50 {statistics.median(hud_total):.4f}, p95 {percentile(hud_total, 0.95):.4f}")
        hud_updates = [float(r["prep_ms"]) + elapsed + (float(r["rt_ms"]) if r["rt"] == "true" else
                       float(r["gather_ms"]) + float(r["raster_ms"])) for r, elapsed in zip(hud, hud_total)]
        print(f"  hud_update_ms: p50 {statistics.median(hud_updates):.4f}, p95 {percentile(hud_updates, 0.95):.4f}")
    raster = [float(r["gather_ms"]) + float(r["raster_ms"]) for r in paired]
    print(f"  raster_total_ms: p50 {statistics.median(raster):.4f}, p95 {percentile(raster, 0.95):.4f}")
    raster_update = [float(r["prep_ms"]) + elapsed for r, elapsed in zip(paired, raster)]
    print(f"  raster_update_ms: p50 {statistics.median(raster_update):.4f}, p95 {percentile(raster_update, 0.95):.4f}")
    if rt:
        values = [float(r["rt_ms"]) for r in paired]
        ray_count = sum(int(r.get("queried", r["rays"])) for r in paired)
        print(f"  rt_ms: p50 {statistics.median(values):.4f}, p95 {percentile(values, 0.95):.4f}")
        rt_update = [float(r["prep_ms"]) + elapsed for r, elapsed in zip(paired, values)]
        print(f"  rt_update_ms: p50 {statistics.median(rt_update):.4f}, p95 {percentile(rt_update, 0.95):.4f}")
        print(f"  distinct count mismatch: {sum(int(r['count_diff']) for r in paired)}/{ray_count}")
        print(f"  crossing mismatch: {sum(int(r['crossing_diff']) for r in paired)}/{ray_count}")
        if ray_count:
            mae = sum(float(r["thickness_mae_mm"]) * int(r.get("queried", r["rays"])) for r in paired) / ray_count
            print(f"  weighted thickness disagreement: {mae:.3f} mm")
        if "reliable_pairs" in paired[0]:
            reliable = sum(int(r["reliable_pairs"]) for r in paired)
            flags = sum(int(r["flags_diff"]) for r in paired)
            print(f"  reliability flag mismatch: {flags}/{ray_count}")
            print(f"  reliable pairs: {reliable}/{ray_count}")
            if reliable:
                mae = sum(float(r["reliable_mae_mm"]) * int(r["reliable_pairs"]) for r in paired) / reliable
                print(f"  reliable thickness disagreement: {mae:.3f} mm")
            print(f"  maximum thickness disagreement: {max(int(r['worst_diff_mm']) for r in paired)} mm")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=Path(".scratch/cover-lists"))
    parser.add_argument("--first-frame", type=int, default=620)
    args = parser.parse_args()
    for path in sorted(args.directory.glob("*-timing.txt")):
        summarize(path.stem, list(records(path, args.first_frame)))


if __name__ == "__main__":
    main()
