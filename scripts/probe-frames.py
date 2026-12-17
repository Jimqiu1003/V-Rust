# Count effective picture updates in a recording.
#
# A loop that restarts its decoder shows up here as a dip: adjacent frames stay
# identical for a few hundred milliseconds at every wrap point. Reported as
# updates per second against the source frame rate.
#
#   python scripts/probe-frames.py target/x/check.mp4
import subprocess as sp
import sys

path = sys.argv[1] if len(sys.argv) > 1 else "check.mp4"
W, H = 96, 54
raw = sp.check_output(
    ["ffmpeg", "-v", "error", "-i", path,
     "-vf", f"scale={W}:{H},fps=30", "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"]
)
frame = W * H
frames = [raw[i:i + frame] for i in range(0, len(raw), frame)]
if len(frames) < 2:
    print("not enough frames")
    raise SystemExit(1)

diffs = [sum(abs(a - b) for a, b in zip(x, y)) / frame for x, y in zip(frames, frames[1:])]
moving = sum(d > 0.6 for d in diffs)
seconds = len(diffs) / 30
print(f"frames {len(frames)}  duration {seconds:.2f}s")
print(f"changed {moving}/{len(diffs)}  -> {moving / seconds:.1f} updates/s")
print(f"identical pairs {diffs.count(0)}")
for start in range(0, len(diffs), 90):
    seg = diffs[start:start + 90]
    if len(seg) > 10:
        print(f"  {start / 30:5.1f}s  changed {sum(d > 0.6 for d in seg):2d}/{len(seg)}"
              f"  mean {sum(seg) / len(seg):.2f}")
