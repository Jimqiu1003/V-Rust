"""Decode local test artifacts. Requires FFmpeg, FFprobe and Python 3."""
import array
import json
import math
from pathlib import Path
import subprocess
import sys

if not __debug__:
    raise RuntimeError("Do not disable verification with python -O")
home = Path(sys.argv[1])


def call(exe, *args):
    return subprocess.check_output(
        [exe, "-hide_banner", "-v", "error", *args],
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )


for name in ("FHD", "program_swap", "panic_key", "recovery_key", "missing_endpoint"):
    path = str(home / (name + ".mp4"))
    streams = json.loads(call(
        "ffprobe", "-count_frames", "-show_entries",
        "stream=codec_type,codec_name,width,height,duration,nb_read_frames,channels",
        "-of", "json", path,
    ))["streams"]
    video = next(s for s in streams if s["codec_type"] == "video")
    channels = next(s for s in streams if s["codec_type"] == "audio")["channels"]
    pixels = call(
        "ffmpeg", "-xerror", "-i", path, "-map", "0:v:0", "-vf", "scale=64:36:flags=area",
        "-pix_fmt", "rgb24", "-fps_mode", "passthrough", "-f", "rawvideo", "pipe:1",
    )
    size = 64 * 36 * 3
    assert len(pixels) == size * int(video["nb_read_frames"])
    levels = [sum(pixels[i:i+size]) / (size * 255.) for i in range(0, len(pixels), size)]
    samples = array.array("f", call(
        "ffmpeg", "-xerror", "-i", path, "-map", "0:a:0", "-ar", "48000", "-f", "f32le", "pipe:1",
    ))
    rms = math.sqrt(sum(v*v for v in samples) / len(samples))
    peak = max(abs(v) for v in samples)
    changes = [i for i, (a, b) in enumerate(zip(levels, levels[1:]), 1) if abs(a-b) > .20]
    print(f"{name}  {video['width']}x{video['height']}  {len(levels)} frames  "
          f"first={levels[0]:.5f} last={levels[-1]:.5f} changes={changes}  "
          f"audio_frames={len(samples)//channels} @48kHz {channels}ch, peak={peak:.7f} RMS={rms:.7f}")
    if name in ("program_swap", "recovery_key"):
        assert len(levels) >= 30 and min(levels) > 0.2 and not changes, name
        assert peak < 0.0001, name
    if name == "panic_key":
        # Key is delivered at ~600 ms. Reject a blackout delayed until the
        # second key on the root at ~1200 ms, or any return from black.
        assert len(levels) >= 46 and len(changes) == 1, changes
        start = changes[0]
        assert 10 <= start <= 27 and min(levels[:start]) > 0.2, start
        assert max(levels[start:]) <= 0.005, levels[-1]
        # Full-size verification one frame at a time, independent of egui state.
        with subprocess.Popen(
            ["ffmpeg", "-v", "error", "-xerror", "-i", path, "-map", "0:v:0",
             "-vf", f"trim=start_frame={start}", "-pix_fmt", "rgb24", "-fps_mode",
             "passthrough", "-f", "rawvideo", "pipe:1"], stdout=subprocess.PIPE,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        ) as process:
            count = 0
            while data := process.stdout.read(1024 * 1024):
                if data.count(0) != len(data):
                    raise ValueError("Visible RGB data after emergency")
                count += len(data)
            assert process.wait() == 0
            assert count == (len(levels) - start) * video["width"] * video["height"] * 3
            print(f"  RGB from frame {start} through {len(levels)-1} is black")
    if name == "missing_endpoint":
        assert len(levels) >= 58 and rms > 0.01 and peak > 0.03
        # Compare the actual signal with a 440 Hz sine in 100 ms windows.
        # AAC padding and low-level ringing create spurious zero crossings.
        mono = samples[::channels]
        window = 4800
        tone = [complex(math.cos(i * math.tau * 440 / 48000),
                        math.sin(i * math.tau * 440 / 48000)) for i in range(window)]
        strengths = []
        for start in range(0, 20 * window, window):
            block = mono[start:start + window]
            amplitude = 2 * abs(sum(s * t for s, t in zip(block, tone))) / window
            strengths.append(amplitude)
        assert len(strengths) == 20 and min(strengths) > 0.02, strengths
        # Check the full interior at finer resolution, including catch-up.
        levels10 = [max(map(abs, mono[i:i+480])) for i in range(1440, 92640, 480)]
        assert min(levels10) > 0.01, levels10
        status = json.loads((home / "missing_endpoint.json").read_text(encoding="utf-8"))
        assert status["encoder_ok"] and not status["grade"].startswith("A")
        assert status["recording"]["written_frames"] == len(levels)
        audio = status["recording"]["audio"]
        assert audio["expected_samples"] == audio["decoded_samples"] > 0, audio
        assert not audio["capture_gap_samples"] and not audio["decoder_gap_samples"], audio
        print(f"  440 Hz in every 100 ms block, min amplitude={min(strengths):.4f}, "
              f'{audio["decoded_samples"]} source samples, no missing samples')
