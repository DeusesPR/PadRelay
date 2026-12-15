"""Export the editor's illustrated Steam lesson for viewers outside the app.

    cargo build --locked --release --example steam_tutorial
    python qa/steam_video.py target/release/examples/steam_tutorial ../dist/guides

The app has no video codec or FFmpeg dependency. Only this optional, offline
export needs FFmpeg with libx264. No desktop, Steam account or input device is
opened. Captions are drawn into the picture and also supplied as WebVTT.
"""

import argparse
import subprocess
import tempfile
from pathlib import Path


def export(renderer, output, ffmpeg, compact):
    renderer = renderer.resolve(strict=True)
    output.mkdir(exist_ok=True, parents=True)
    width, height, fps = (960, 540, 10) if compact else (1920, 1080, 30)
    options = [str(width), str(height), str(fps)]
    expected = int(subprocess.check_output([renderer, "frames", *options]))
    captions = subprocess.check_output([renderer, "captions"])
    if not captions.startswith(b"WEBVTT\n") or not captions.count(b" --> "):
        raise ValueError("The lesson has no timed captions")
    ff = [ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-xerror"]
    name = "PadRelay-Next-Steam-setup"
    with tempfile.TemporaryDirectory(dir=output) as directory:
        video = Path(directory, name + ".mp4")
        subtitles = video.with_suffix(".vtt")
        subtitles.write_bytes(captions)
        encode = [
            *ff,
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            f"{width}x{height}",
            "-framerate",
            str(fps),
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "libx264",
            "-crf",
            "16",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-metadata",
            "title=PadRelay Next – Steam setup",
            str(video),
        ]
        with subprocess.Popen(
            [renderer, "rgb", *options], stdout=subprocess.PIPE
        ) as job:
            try:
                subprocess.run(encode, stdin=job.stdout, check=True)
            finally:
                job.stdout.close()
            if job.wait():
                raise RuntimeError("The tutorial renderer could not complete")
        progress = subprocess.check_output(
            [
                *ff,
                "-i",
                video,
                "-progress",
                "pipe:1",
                "-f",
                "null",
                "-",
            ]
        ).decode()
        counts = [
            int(row[6:]) for row in progress.splitlines() if row.startswith("frame=")
        ]
        if not counts or counts[-1] != expected:
            raise RuntimeError(f"Expected {expected} frames, decoded {counts[-1:]}")
        for source in (subtitles, video):
            source.replace(output / source.name)
    print(f"Verified {expected} frames at {width}×{height}, {fps} fps")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("renderer", type=Path, help="Compiled steam_tutorial example")
    parser.add_argument(
        "output", type=Path, help="Output directory for the MP4 and WebVTT"
    )
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument(
        "--compact", action="store_true", help="Smaller copy for previews"
    )
    args = parser.parse_args()
    export(args.renderer, args.output, args.ffmpeg, args.compact)


if __name__ == "__main__":
    main()
