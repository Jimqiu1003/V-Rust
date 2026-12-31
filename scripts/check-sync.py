"""Generate and verify a local 1080p program with a clocked square and stereo pulses.
Python 3.10+, FFmpeg/FFprobe on PATH. No device, playback or network access.
Check the source first, then the program. Only use with this synthetic fixture.
"""
import argparse
import array
import hashlib
import json
import math
from pathlib import Path
import statistics
import subprocess


RATE = 48000
TONES = (440, 997)
FFMPEG = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-xerror"]


def generate(filename, fps, seconds):
    # Integer frame/sample boundaries. The 192 px patch protects the inner
    # 96 px measurement area from the changing test pattern and codec edges.
    gate = f"between(mod(n,{fps}),{fps//5},{2*fps//5-1})"
    patch = "drawbox=x=864:y=444:w=192:h=192:t=fill:color="
    video = (f"testsrc2=size=1920x1080:rate={fps},{patch}black,"
             f"{patch}white:enable='{gate}'")
    audio = "|".join(
        f"0.28*sin(2*PI*{f}*t)*between(mod(n,{RATE}),9600,19199)"
        for f in TONES
    )
    subprocess.run([*FFMPEG, "-n", "-f", "lavfi", "-i", video, "-f", "lavfi", "-i",
                    f"aevalsrc='{audio}':s={RATE}:c=stereo", "-t", str(seconds),
                    "-c:v", "libx264", "-threads:v", "3", "-preset", "veryfast",
                    "-crf", "20", "-g", str(fps * 2), "-pix_fmt", "yuv420p",
                    "-colorspace", "bt709", "-color_range", "tv", "-color_primaries", "bt709",
                    "-color_trc", "bt709", "-c:a", "aac", "-b:a", "192k", filename],
                   timeout=480, check=True)


def peaks(levels, times):
    edges = []
    active = False
    for high, at in zip(levels, times, strict=True):
        if high != active:
            edges.append(at)
        active = high
    return edges


def inspect(path, fps, seconds):
    def read(*args):
        return subprocess.check_output(args, timeout=240)

    streams = json.loads(read("ffprobe", "-v", "error", "-show_entries",
                             "stream=codec_type,width,height,channels,sample_rate,start_time",
                             "-of", "json", path))["streams"]
    video, = (s for s in streams if s["codec_type"] == "video")
    audio, = (s for s in streams if s["codec_type"] == "audio")
    if (video["width"], video["height"], audio["channels"], int(audio["sample_rate"])) != (1920, 1080, 2, RATE):
        raise ValueError("Expected 1080p video and 48 kHz stereo")
    stamps = read("ffprobe", "-v", "error", "-select_streams", "v:0",
                  "-show_entries", "packet=pts_time", "-of", "csv=p=0", path).decode("ascii")
    pts = sorted(1000 * float(s.split(",")[0]) for s in stamps.splitlines() if s.strip())
    head = [*FFMPEG, "-threads", "2", "-filter_threads", "1",
            "-protocol_whitelist", "file,pipe", "-i", path]
    plane = read(*head, "-map", "0:v:0", "-vf", "crop=96:96,scale=4:4:flags=area,format=gray",
                 "-fps_mode", "passthrough", "-threads:v", "1", "-f", "rawvideo", "pipe:1")
    if len(pts) != fps * seconds or len(plane) != len(pts) * 16:
        raise ValueError(f"Unexpected packet or frame count: {len(pts)} packets, {len(plane)//16} frames")
    light = peaks([sum(plane[i:i+16]) > 128*16 for i in range(0, len(plane), 16)], pts)
    pcm = array.array("h", read(*head, "-map", "0:a:0", "-f", "s16le", "pipe:1"))
    expected = [1000*t+edge for t in range(seconds) for edge in (200, 400)]
    if len(light) != len(expected):
        raise ValueError(f"Unexpected flash transitions: {len(light)}, expected {len(expected)}")
    errors = []
    sides = []
    for side, frequency in enumerate(TONES):
        samples = pcm[side::2]
        start = float(audio["start_time"]) * 1000
        levels = [max(map(abs, samples[i:i+48])) > 500 for i in range(0, len(samples)-47, 48)]
        sound = peaks(levels, [start+i for i in range(len(levels))])
        if len(sound) != len(expected):
            raise ValueError(f"Channel {side+1}: {len(sound)} transitions, expected {len(expected)}")
        # Detect swapped channels, an incorrect tone or a silent interior.
        weights = [complex(math.cos(i*math.tau*frequency/RATE), math.sin(i*math.tau*frequency/RATE))
                   for i in range(RATE//10)]
        energy = []
        for at in sound[::2]:
            offset = round((at-start+50) * RATE / 1000)
            signal = samples[offset:offset+len(weights)]
            strength = abs(sum(v*w for v,w in zip(signal, weights))) * 2 / (32768 * len(weights))
            energy.append(strength)
        diffs = [round(a-v, 4) for a,v in zip(sound, light)]
        errors.extend(diffs)
        sides.append(dict(tone=frequency, min_amplitude=round(min(energy), 6),
                          audio_edges_ms=sound, audio_minus_video_ms=diffs))
    offset = [x-y for x,y in zip(light, expected)]
    good = (max(map(abs, errors)) <= 1000/fps+2
            and max(map(abs, offset)) < 1000/fps+25
            and all(s["min_amplitude"] > 0.015 for s in sides))
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for data in iter(lambda: f.read(1 << 20), b""):
            digest.update(data)
    return dict(name=path.name, sha256=digest.hexdigest(), frames=len(pts), fps=fps,
                sample_rate=RATE, passed=good, video_edges_ms=light, channels=sides,
                median_ms=round(statistics.median(errors), 3),
                max_abs_ms=round(max(map(abs, errors)), 3))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("path", type=Path)
    ap.add_argument("--generate", action="store_true", help="Create a new synthetic source before testing it")
    ap.add_argument("--seconds", type=int, required=True)
    ap.add_argument("--fps", type=int, required=True, choices=(30, 60))
    ap.add_argument("--report", type=Path)
    args = ap.parse_args()
    if not 2 <= args.seconds <= 120:
        ap.error("Expected 2 to 120 seconds")
    path = args.path.resolve()
    if args.generate:
        if path.exists():
            ap.error("Choose a new file")
        generate(path, args.fps, args.seconds)
    result = inspect(path, args.fps, args.seconds)
    if args.report:
        with args.report.open("x", encoding="utf-8") as out:
            json.dump(result, out, indent=2)
    print(result["name"], result["frames"], "frames", len(result["video_edges_ms"]),
          "edges, audio-minus-video ms (median / absolute maximum)",
          result["median_ms"], result["max_abs_ms"], "pass", result["passed"])
    if not result["passed"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
