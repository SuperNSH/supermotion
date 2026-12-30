#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any


@dataclass(frozen=True)
class SceneSpec:
    name: str
    composition: str
    entry: Path
    width: int
    height: int
    fps: int
    frames: int
    frame_span: str | None = None


BUILTIN_SCENES: tuple[tuple[str, str, str, int, int, int, int], ...] = (
    ("simple", "simple", "simple.tsx", 1920, 1080, 30, 150),
    ("kinetic", "kinetic", "kinetic.tsx", 1920, 1080, 30, 150),
    ("hold", "hold", "hold.tsx", 1920, 1080, 30, 150),
    ("blur16", "blur16", "blur16.tsx", 1920, 1080, 30, 90),
    ("4k", "fourk", "4k.tsx", 3840, 2160, 30, 60),
    ("webgpu", "webgpu", "webgpu.tsx", 1920, 1080, 30, 150),
    ("three3d", "three3d", "three3d.tsx", 1920, 1080, 30, 120),
    ("stress", "stress", "stress.tsx", 1920, 1080, 30, 90),
)

SHOWCASE_SCENES: tuple[tuple[str, str, str, int, int, int, int], ...] = (
    ("ripples", "ripples", "ripples.tsx", 1920, 1080, 30, 90),
    ("sakura", "sakura", "sakura.tsx", 1920, 1080, 30, 90),
    ("mecha", "mecha", "mecha.tsx", 1920, 1080, 30, 90),
    ("oil-painting", "oil-painting", "oil-painting.tsx", 1920, 1080, 30, 90),
)

RENDERERS: tuple[str, ...] = ("cpu", "auto", "gpu")
HARDWARE_CHOICES: tuple[str, ...] = ("auto", "software", "videotoolbox", "nvenc")
ENCODER_CHOICES: tuple[str, ...] = ("auto", "native", "ffmpeg")
PARITY_PSNR_DB = 40.0
PARITY_SSIM = 0.995
PARITY_SAMPLES = 8

SOFTWARE_GPU_MARKERS: tuple[str, ...] = (
    "llvmpipe",
    "swiftshader",
    "lavapipe",
    "microsoft basic render",
    "vmware svga",
    "softpipe",
)

FALLBACK_WARNING_MARKERS: tuple[str, ...] = (
    "falling back",
    "fallback",
    "skipped cpu software gpu",
    "repeating whole frame",
    "direct nvenc skipped",
    "direct nvenc probe failed",
    "direct nvenc init failed",
    "gpu path tracing fallback",
)

COMPETITORS: tuple[str, ...] = ("remotion", "fframes", "hyperframes", "mos")


def command_output(cmd: list[str], require_zero: bool = True) -> str | None:
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, check=False, timeout=15)
    except (OSError, subprocess.SubprocessError):
        return None
    if require_zero and proc.returncode != 0:
        return None
    text = (proc.stdout or ("" if require_zero else proc.stderr) or "").strip()
    return text if text else None


def resolve_binary(explicit: str | None, repo_root: Path) -> Path:
    candidates: list[Path] = []
    if explicit:
        candidates.append(Path(explicit).expanduser())
    elif os.environ.get("SUPERMOTION_BIN"):
        candidates.append(Path(os.environ["SUPERMOTION_BIN"]).expanduser())
    else:
        candidates.append(repo_root / "target" / "release" / "supermotion")
        which = shutil.which("supermotion")
        if which:
            candidates.append(Path(which))

    for candidate in candidates:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate.resolve()

    raise FileNotFoundError(
        "could not find executable supermotion binary; build it with "
        "`cargo build --release -p supermotion` or pass `--bin PATH`"
    )


def resolve_sm_qa(repo_root: Path) -> Path | None:
    candidates: list[Path] = []
    for name in ("sm-qa", "sm_qa"):
        which = shutil.which(name)
        if which:
            candidates.append(Path(which))
    candidates.extend(
        [
            repo_root / "tools" / "sm-qa" / "sm_qa",
            repo_root / "tools" / "sm-qa" / "sm-qa",
            repo_root / "tools" / "sm-qa" / "target" / "release" / "sm_qa",
            repo_root / "tools" / "sm-qa" / "target" / "release" / "sm-qa",
            repo_root / "tools" / "sm-qa" / "target" / "debug" / "sm_qa",
            repo_root / "tools" / "sm-qa" / "target" / "debug" / "sm-qa",
        ]
    )
    for candidate in candidates:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate.resolve()
    return None


def detect_capabilities(binary: Path) -> dict[str, bool]:
    help_text = command_output([str(binary), "render", "--help"]) or ""
    encoder_match = re.search(r"--encoder\b.*?(?=\n\s+--|\Z)", help_text, re.DOTALL)
    encoder_block = encoder_match.group(0) if encoder_match else help_text
    null_probe = command_output([str(binary), "render", "--encoder", "null"], require_zero=False) or ""
    null_supported = bool(re.search(r"\bnull\b", encoder_block)) or (
        "invalid value 'null'" not in null_probe and "the following required arguments" in null_probe
    )
    return {
        "timings": "--timings" in help_text,
        "null_encoder": null_supported,
        "cache": "--cache" in help_text,
        "allow_software_gpu": "--allow-software-gpu" in help_text,
    }


def collect_machine_info(binary: Path) -> dict[str, Any]:
    system = platform.system()
    cpu_model = platform.processor() or platform.machine()
    ram_bytes: int | None = None

    if system == "Darwin":
        brand = command_output(["sysctl", "-n", "machdep.cpu.brand_name"])
        if not brand:
            prof = command_output(["system_profiler", "SPHardwareDataType"])
            if prof:
                match = re.search(r"Chip:\s*(.+)", prof)
                if match:
                    brand = match.group(1).strip()
        if not brand:
            brand = command_output(["sysctl", "-n", "hw.model"])
        cpu_model = brand or cpu_model
        mem = command_output(["sysctl", "-n", "hw.memsize"])
        if mem and mem.isdigit():
            ram_bytes = int(mem)
    elif system == "Linux":
        cpuinfo = Path("/proc/cpuinfo")
        if cpuinfo.is_file():
            for line in cpuinfo.read_text(encoding="utf-8", errors="ignore").splitlines():
                if line.lower().startswith("model name"):
                    cpu_model = line.split(":", 1)[1].strip()
                    break
        meminfo = Path("/proc/meminfo")
        if meminfo.is_file():
            for line in meminfo.read_text(encoding="utf-8", errors="ignore").splitlines():
                if line.startswith("MemTotal:"):
                    parts = line.split()
                    if len(parts) >= 2 and parts[1].isdigit():
                        ram_bytes = int(parts[1]) * 1024
                    break

    ffmpeg_ver = command_output(["ffmpeg", "-version"])
    ffprobe_ver = command_output(["ffprobe", "-version"])
    motion_ver = command_output([str(binary), "--version"])
    return {
        "os": system,
        "release": platform.release(),
        "arch": platform.machine(),
        "cpu": cpu_model,
        "cores": os.cpu_count() or 1,
        "ram_gb": round(ram_bytes / (1024**3), 1) if ram_bytes else None,
        "python": platform.python_version(),
        "binary": str(binary),
        "supermotion_version": motion_ver.splitlines()[0] if motion_ver else None,
        "ffmpeg_version": ffmpeg_ver.splitlines()[0] if ffmpeg_ver else None,
        "ffprobe_version": ffprobe_ver.splitlines()[0] if ffprobe_ver else None,
    }


def time_wrapper_prefix() -> tuple[str, list[str]] | None:
    time_bin = Path("/usr/bin/time")
    if not (time_bin.is_file() and os.access(time_bin, os.X_OK)):
        return None
    system = platform.system()
    if system == "Darwin":
        return ("darwin", [str(time_bin), "-l"])
    if system == "Linux":
        probe = command_output([str(time_bin), "-v", "true"], require_zero=False)
        if probe and "Maximum resident set size" in probe:
            return ("linux", [str(time_bin), "-v"])
    return None


def parse_time_metrics(kind: str | None, stderr_text: str) -> tuple[float | None, int | None]:
    if kind == "darwin":
        rss_match = re.search(r"(\d+)\s+maximum resident set size", stderr_text)
        cpu_match = re.search(r"([\d.]+)\s+user\s+([\d.]+)\s+sys", stderr_text)
        rss = int(rss_match.group(1)) if rss_match else None
        cpu = (float(cpu_match.group(1)) + float(cpu_match.group(2))) if cpu_match else None
        return cpu, rss
    if kind == "linux":
        rss_match = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", stderr_text)
        user_match = re.search(r"User time \(seconds\):\s*([\d.]+)", stderr_text)
        sys_match = re.search(r"System time \(seconds\):\s*([\d.]+)", stderr_text)
        rss = int(rss_match.group(1)) * 1024 if rss_match else None
        cpu = (
            float(user_match.group(1)) + float(sys_match.group(1))
            if (user_match and sys_match)
            else None
        )
        return cpu, rss
    return None, None


def parse_ndjson_result(stdout_text: str) -> dict[str, Any] | None:
    last_result: dict[str, Any] | None = None
    for line in stdout_text.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(obj, dict) and obj.get("type") == "result":
            last_result = obj
    return last_result


def inspect_entry_compositions(binary: Path, entry: Path) -> list[dict[str, Any]]:
    proc = subprocess.run(
        [str(binary), "compositions", str(entry), "--json"],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        tail = "\n".join(part.strip() for part in (proc.stderr, proc.stdout) if part and part.strip())[-1500:]
        raise RuntimeError(f"could not inspect compositions for {entry}: {tail}")
    result = parse_ndjson_result(proc.stdout or "")
    if not result or not isinstance(result.get("compositions"), list):
        raise RuntimeError(f"unexpected compositions JSON for {entry}")
    return result["compositions"]


def parse_frame_span_count(span: str | None, total_frames: int) -> int:
    if not span:
        return total_frames
    match = re.fullmatch(r"(\d+)-(\d+)", span.strip())
    if match:
        start = int(match.group(1))
        end = int(match.group(2))
        if end >= start:
            return end - start + 1
    return total_frames


def resolve_entry_scenes(
    binary: Path,
    entries: list[Path],
    compositions: list[str],
    frame_span: str | None,
) -> list[SceneSpec]:
    specs: list[SceneSpec] = []
    for entry in entries:
        resolved = entry.expanduser().resolve()
        if not resolved.exists():
            raise FileNotFoundError(f"entry path not found: {resolved}")
        comps = inspect_entry_compositions(binary, resolved)
        if not comps:
            raise RuntimeError(f"no compositions registered in {resolved}")
        if compositions:
            by_id = {str(c["id"]): c for c in comps}
            for comp_id in compositions:
                if comp_id not in by_id:
                    available = ", ".join(by_id.keys())
                    raise RuntimeError(f"composition {comp_id!r} not found in {resolved} (available: {available})")
                c = by_id[comp_id]
                total = int(c["durationInFrames"])
                specs.append(
                    SceneSpec(
                        name=f"{resolved.stem}:{comp_id}" if len(entries) > 1 else comp_id,
                        composition=comp_id,
                        entry=resolved,
                        width=int(c["width"]),
                        height=int(c["height"]),
                        fps=round(float(c["fps"])),
                        frames=parse_frame_span_count(frame_span, total),
                        frame_span=frame_span,
                    )
                )
        else:
            c = comps[0]
            comp_id = str(c["id"])
            total = int(c["durationInFrames"])
            specs.append(
                SceneSpec(
                    name=resolved.stem if len(entries) > 1 else comp_id,
                    composition=comp_id,
                    entry=resolved,
                    width=int(c["width"]),
                    height=int(c["height"]),
                    fps=round(float(c["fps"])),
                    frames=parse_frame_span_count(frame_span, total),
                    frame_span=frame_span,
                )
            )
    return specs


def measure_command(cmd: list[str], use_time_wrapper: bool = True) -> dict[str, Any]:
    wrapper = time_wrapper_prefix() if use_time_wrapper else None
    full_cmd = (wrapper[1] + cmd) if wrapper else cmd
    started = time.perf_counter()
    proc = subprocess.run(full_cmd, capture_output=True, text=True, check=False)
    wall = time.perf_counter() - started
    if proc.returncode != 0:
        tail = "\n".join(part.strip() for part in (proc.stderr, proc.stdout) if part and part.strip())[-1500:]
        raise RuntimeError(f"command exited {proc.returncode}: {' '.join(cmd)}\n{tail}")
    cpu_seconds, max_rss_bytes = parse_time_metrics(wrapper[0] if wrapper else None, proc.stderr or "")
    result = parse_ndjson_result(proc.stdout or "")
    return {
        "wall_seconds": wall,
        "cpu_seconds": cpu_seconds,
        "max_rss_bytes": max_rss_bytes,
        "result": result,
    }


def is_gpu_required_error(error: Exception) -> bool:
    msg = str(error).lower()
    return (
        "requires the gpu renderer" in msg
        or "requires gpu" in msg
        or "surfacematerial requires" in msg
    )


def validate_mp4_ffprobe(
    mp4_path: Path,
    expected_width: int,
    expected_height: int,
    expected_frames: int,
) -> dict[str, Any]:
    ffprobe_bin = os.environ.get("FFPROBE") or shutil.which("ffprobe") or "ffprobe"
    proc = subprocess.run(
        [
            ffprobe_bin,
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
            str(mp4_path),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"ffprobe failed on {mp4_path}: {(proc.stderr or proc.stdout).strip()}")
    try:
        payload = json.loads(proc.stdout)
    except json.JSONDecodeError as err:
        raise RuntimeError(f"ffprobe returned invalid JSON for {mp4_path}: {err}") from err

    streams = payload.get("streams") or []
    fmt = payload.get("format") or {}
    video = next((s for s in streams if s.get("codec_type") == "video"), None)
    audio = next((s for s in streams if s.get("codec_type") == "audio"), None)
    if not video:
        raise RuntimeError(f"ffprobe found no video stream in {mp4_path}")

    width = int(video.get("width") or 0)
    height = int(video.get("height") or 0)
    codec = str(video.get("codec_name") or "")
    pix_fmt = str(video.get("pix_fmt") or "")
    nb_frames_raw = video.get("nb_frames")
    nb_frames = int(nb_frames_raw) if nb_frames_raw is not None and str(nb_frames_raw).isdigit() else None
    duration = float(video.get("duration") or fmt.get("duration") or 0.0)
    bit_rate_raw = video.get("bit_rate") or fmt.get("bit_rate") or 0
    bit_rate = int(float(bit_rate_raw)) if bit_rate_raw else 0
    size_bytes = int(fmt.get("size") or mp4_path.stat().st_size)

    problems: list[str] = []
    if width != expected_width or height != expected_height:
        problems.append(f"dimensions {width}x{height} != expected {expected_width}x{expected_height}")
    if not codec:
        problems.append("missing codec_name")
    if not pix_fmt:
        problems.append("missing pix_fmt")
    if nb_frames is not None and nb_frames != expected_frames:
        problems.append(f"nb_frames {nb_frames} != expected {expected_frames}")
    if duration <= 0.0:
        problems.append(f"non-positive duration {duration}")
    if bit_rate <= 0:
        problems.append(f"non-positive bit_rate {bit_rate}")
    if size_bytes <= 0:
        problems.append(f"non-positive size_bytes {size_bytes}")
    if problems:
        raise RuntimeError(f"ffprobe validation failed for {mp4_path.name}: {'; '.join(problems)}")

    return {
        "passed": True,
        "width": width,
        "height": height,
        "codec": codec,
        "pix_fmt": pix_fmt,
        "nb_frames": nb_frames if nb_frames is not None else expected_frames,
        "duration": round(duration, 6),
        "bit_rate": bit_rate,
        "size_bytes": size_bytes,
        "audio_codec": audio.get("codec_name") if audio else None,
    }


def render_args(
    binary: Path,
    scene: SceneSpec,
    out_path: Path,
    scale: float,
    hardware: str,
    renderer: str,
    encoder: str | None = None,
    concurrency: int | None = None,
    frame_hashes: Path | None = None,
    timings_path: Path | None = None,
    allow_software_gpu: bool = False,
    caps: dict[str, bool] | None = None,
    json_output: bool = True,
) -> list[str]:
    cmd = [
        str(binary),
        "render",
        str(scene.entry),
        "--composition",
        scene.composition,
        "-o",
        str(out_path),
        "--scale",
        f"{scale:g}",
        "--hardware",
        hardware,
        "--renderer",
        renderer,
    ]
    if scene.frame_span:
        cmd.extend(["--frames", scene.frame_span])
    if concurrency is not None:
        cmd.extend(["--concurrency", str(concurrency)])
    if encoder is not None:
        cmd.extend(["--encoder", encoder])
    if frame_hashes is not None:
        cmd.extend(["--frame-hashes", str(frame_hashes)])
    if timings_path is not None:
        cmd.extend(["--timings", str(timings_path)])
    if allow_software_gpu and caps and caps.get("allow_software_gpu"):
        cmd.append("--allow-software-gpu")
    if json_output:
        cmd.append("--json")
    return cmd


def normalize_timings(
    timings_data: dict[str, Any] | None,
    sample: dict[str, Any],
    scene: SceneSpec,
    renderer: str,
    file_size_bytes: int | None,
) -> dict[str, Any]:
    raw = dict(timings_data or {})
    res = sample.get("result") or {}
    audio_ms = raw.get("audio_ms")
    if audio_ms is None:
        audio_ms = raw.get("audio_prepass_ms", 0.0)
    total_ms = raw.get("total_ms")
    if total_ms is None:
        total_ms = round(sample["wall_seconds"] * 1000.0, 3)
    fps_val = raw.get("fps")
    if fps_val is None:
        fps_val = res.get("fps") or (scene.frames / sample["wall_seconds"])
    warnings = raw.get("warnings")
    if warnings is None:
        warnings = res.get("warnings") or []
    size_bytes = raw.get("size_bytes")
    if size_bytes is None:
        size_bytes = res.get("size_bytes") or file_size_bytes or 0
    vram_bytes = raw.get("vram_bytes")
    if vram_bytes is None:
        vram_bytes = res.get("vram_bytes") or 0
    renderer_used = raw.get("renderer_used") or res.get("renderer_used") or renderer
    gpu_adapter = raw.get("gpu_adapter")
    if gpu_adapter is None:
        gpu_adapter = res.get("gpu_adapter")
    encoder_used = raw.get("encoder_used")
    if encoder_used is None:
        encoder_used = res.get("encoder_used")

    return {
        "bundle_ms": float(raw.get("bundle_ms", 0.0)),
        "audio_ms": float(audio_ms),
        "audio_prepass_ms": float(raw.get("audio_prepass_ms", audio_ms)),
        "step_ms": float(raw.get("step_ms", 0.0)),
        "paint_ms": float(raw.get("paint_ms", 0.0)),
        "encode_ms": float(raw.get("encode_ms", 0.0)),
        "total_ms": float(total_ms),
        "fps": float(fps_val),
        "frames": int(raw.get("frames", res.get("frames", scene.frames))),
        "held_frames": int(raw.get("held_frames", res.get("held", 0) or 0)),
        "cache_hits": int(raw.get("cache_hits", 0)),
        "zero_copy_frames": int(raw.get("zero_copy_frames", 0)),
        "vram_bytes": int(vram_bytes),
        "size_bytes": int(size_bytes),
        "renderer_used": renderer_used,
        "gpu_adapter": gpu_adapter,
        "gpu_device_type": raw.get("gpu_device_type"),
        "gpu_backend": raw.get("gpu_backend"),
        "encoder_used": encoder_used,
        "warnings": list(warnings),
    }


def check_silent_fallbacks(
    scene_name: str,
    requested_renderer: str,
    requested_hardware: str,
    requested_encoder: str,
    timings: dict[str, Any],
    allow_software_gpu: bool,
    allow_fallback_warnings: bool,
) -> list[str]:
    failures: list[str] = []
    renderer_used = timings.get("renderer_used")
    gpu_device_type = str(timings.get("gpu_device_type") or "").lower()
    gpu_adapter = str(timings.get("gpu_adapter") or "").lower()
    encoder_used = str(timings.get("encoder_used") or "").lower()

    if requested_renderer == "gpu":
        if renderer_used != "gpu":
            failures.append(f"{scene_name}: --renderer gpu fell back to renderer_used={renderer_used!r}")
        if not allow_software_gpu:
            if gpu_device_type == "cpu" or any(marker in gpu_adapter for marker in SOFTWARE_GPU_MARKERS):
                failures.append(
                    f"{scene_name}: --renderer gpu selected software GPU adapter {timings.get('gpu_adapter')!r} without --allow-software-gpu"
                )

    if requested_encoder != "null" and requested_hardware in ("videotoolbox", "nvenc"):
        if requested_hardware not in encoder_used:
            failures.append(
                f"{scene_name}: --hardware {requested_hardware} produced encoder_used={timings.get('encoder_used')!r}"
            )

    if not allow_fallback_warnings:
        for warning in timings.get("warnings") or []:
            lowered = str(warning).lower()
            if any(marker in lowered for marker in FALLBACK_WARNING_MARKERS):
                failures.append(f"{scene_name} ({requested_renderer}): fallback warning emitted: {warning}")

    return failures


def summarize_samples(samples: list[dict[str, Any]], expected_frames: int) -> dict[str, Any]:
    walls = [s["wall_seconds"] for s in samples]
    wall_med = statistics.median(walls)
    fps_values = [expected_frames / s["wall_seconds"] for s in samples]
    cpus = [s["cpu_seconds"] for s in samples if s["cpu_seconds"] is not None]
    rss_vals = [s["max_rss_bytes"] for s in samples if s["max_rss_bytes"] is not None]
    last_res = next((s["result"] for s in reversed(samples) if s["result"]), None) or {}
    return {
        "runs": len(samples),
        "wall_median_s": wall_med,
        "wall_min_s": min(walls),
        "wall_max_s": max(walls),
        "fps_median": statistics.median(fps_values),
        "cpu_median_s": statistics.median(cpus) if cpus else None,
        "max_rss_mb": round(max(rss_vals) / (1024 * 1024), 1) if rss_vals else None,
        "frames": last_res.get("frames", expected_frames),
        "painted": last_res.get("painted"),
        "held": last_res.get("held"),
        "report_fps": last_res.get("fps"),
    }


def benchmark_scene(
    binary: Path,
    scene: SceneSpec,
    caps: dict[str, bool],
    args: argparse.Namespace,
    work_dir: Path,
    renderer: str,
) -> dict[str, Any]:
    if not scene.entry.exists():
        raise FileNotFoundError(f"scene entry not found: {scene.entry}")

    expected_w = round(scene.width * args.scale)
    expected_h = round(scene.height * args.scale)
    scene_work = work_dir / scene.name.replace(":", "_") / renderer
    scene_work.mkdir(parents=True, exist_ok=True)
    use_wrapper = not args.no_time_wrapper
    timings_raw: dict[str, Any] | None = None
    first_mp4_size: int | None = None
    ffprobe_report: dict[str, Any] | None = None
    encoder_arg = None if args.encoder == "auto" else args.encoder

    try:
        for w in range(args.warmup):
            out_w = scene_work / f"warmup-{w}.mp4"
            cmd = render_args(
                binary,
                scene,
                out_w,
                args.scale,
                args.hardware,
                renderer,
                encoder=encoder_arg,
                allow_software_gpu=args.allow_software_gpu,
                caps=caps,
            )
            measure_command(cmd, use_time_wrapper=False)
            validate_mp4_ffprobe(out_w, expected_w, expected_h, scene.frames)
            out_w.unlink(missing_ok=True)

        default_samples: list[dict[str, Any]] = []
        for r in range(args.runs):
            out_r = scene_work / f"default-{r}.mp4"
            timings_file = (scene_work / f"timings-{r}.json") if (caps["timings"] and r == 0) else None
            cmd = render_args(
                binary,
                scene,
                out_r,
                args.scale,
                args.hardware,
                renderer,
                encoder=encoder_arg,
                timings_path=timings_file,
                allow_software_gpu=args.allow_software_gpu,
                caps=caps,
            )
            sample = measure_command(cmd, use_time_wrapper=use_wrapper)
            default_samples.append(sample)
            probe = validate_mp4_ffprobe(out_r, expected_w, expected_h, scene.frames)
            if r == 0:
                ffprobe_report = probe
                first_mp4_size = probe["size_bytes"]
            if timings_file and timings_file.is_file():
                try:
                    timings_raw = json.loads(timings_file.read_text(encoding="utf-8"))
                except json.JSONDecodeError:
                    timings_raw = None
            out_r.unlink(missing_ok=True)
    except RuntimeError as err:
        if renderer == "cpu" and is_gpu_required_error(err):
            return {
                "scene": scene.name,
                "renderer": renderer,
                "status": "skipped_gpu_only",
                "composition": scene.composition,
                "file": str(scene.entry),
                "width": expected_w,
                "height": expected_h,
                "fps": scene.fps,
                "frames": scene.frames,
                "reason": str(err).splitlines()[-1],
                "determinism": {"checked": False, "passed": None, "reason": "gpu_only"},
            }
        raise

    timings = normalize_timings(timings_raw, default_samples[0], scene, renderer, first_mp4_size)
    fallback_failures = check_silent_fallbacks(
        scene.name,
        renderer,
        args.hardware,
        args.encoder,
        timings,
        args.allow_software_gpu,
        args.allow_fallback_warnings,
    )

    c1_samples: list[dict[str, Any]] = []
    for r in range(args.c1_runs):
        out_c1 = scene_work / f"c1-{r}.mp4"
        cmd = render_args(
            binary,
            scene,
            out_c1,
            args.scale,
            args.hardware,
            renderer,
            encoder=encoder_arg,
            concurrency=1,
            allow_software_gpu=args.allow_software_gpu,
            caps=caps,
        )
        c1_samples.append(measure_command(cmd, use_time_wrapper=use_wrapper))
        validate_mp4_ffprobe(out_c1, expected_w, expected_h, scene.frames)
        out_c1.unlink(missing_ok=True)

    null_summary: dict[str, Any] | None = None
    if caps["null_encoder"] and not args.skip_null:
        null_samples: list[dict[str, Any]] = []
        for r in range(args.runs):
            out_null = scene_work / f"null-{r}.mp4"
            cmd = render_args(
                binary,
                scene,
                out_null,
                args.scale,
                args.hardware,
                renderer,
                encoder="null",
                allow_software_gpu=args.allow_software_gpu,
                caps=caps,
            )
            null_samples.append(measure_command(cmd, use_time_wrapper=use_wrapper))
            out_null.unlink(missing_ok=True)
        null_summary = summarize_samples(null_samples, scene.frames)

    determinism: dict[str, Any]
    if args.skip_determinism:
        determinism = {"checked": False, "passed": None, "reason": "skipped"}
    else:
        hashes: dict[str, list[str]] = {}
        for label, concurrency in (("c1", 1), ("c4", 4), ("default", None)):
            hash_file = scene_work / f"hashes-{label}.txt"
            mp4 = scene_work / f"det-{label}.mp4"
            measure_command(
                render_args(
                    binary,
                    scene,
                    mp4,
                    args.scale,
                    args.hardware,
                    renderer,
                    encoder=encoder_arg,
                    concurrency=concurrency,
                    frame_hashes=hash_file,
                    allow_software_gpu=args.allow_software_gpu,
                    caps=caps,
                ),
                use_time_wrapper=False,
            )
            validate_mp4_ffprobe(mp4, expected_w, expected_h, scene.frames)
            hashes[label] = hash_file.read_text(encoding="utf-8").splitlines()
            mp4.unlink(missing_ok=True)
        passed = hashes["c1"] == hashes["c4"] == hashes["default"] and len(hashes["c1"]) == scene.frames
        determinism = {
            "checked": True,
            "passed": passed,
            "frames_c1": len(hashes["c1"]),
            "frames_c4": len(hashes["c4"]),
            "frames_default": len(hashes["default"]),
            "expected_frames": scene.frames,
        }

    default_summary = summarize_samples(default_samples, scene.frames)
    c1_summary = summarize_samples(c1_samples, scene.frames)
    speedup = round(c1_summary["wall_median_s"] / default_summary["wall_median_s"], 2)

    return {
        "scene": scene.name,
        "renderer": renderer,
        "status": "ok",
        "composition": scene.composition,
        "file": str(scene.entry),
        "width": expected_w,
        "height": expected_h,
        "fps": scene.fps,
        "frames": scene.frames,
        "default": default_summary,
        "concurrency_1": c1_summary,
        "speedup_vs_1t": speedup,
        "null_encoder": null_summary,
        "timings": timings,
        "ffprobe": ffprobe_report,
        "fallback_check": {
            "passed": len(fallback_failures) == 0,
            "failures": fallback_failures,
        },
        "determinism": determinism,
        "bundle_ms": timings["bundle_ms"],
        "audio_ms": timings["audio_ms"],
        "step_ms": timings["step_ms"],
        "paint_ms": timings["paint_ms"],
        "encode_ms": timings["encode_ms"],
        "total_ms": timings["total_ms"],
        "zero_copy_frames": timings["zero_copy_frames"],
        "vram_bytes": timings["vram_bytes"],
        "size_bytes": timings["size_bytes"],
        "renderer_used": timings["renderer_used"],
        "gpu_adapter": timings["gpu_adapter"],
        "encoder_used": timings["encoder_used"],
        "warnings": timings["warnings"],
        "psnr": None,
        "ssim": None,
    }


def parity_frames(
    binary: Path,
    scene: SceneSpec,
    args: argparse.Namespace,
    renderer: str,
    out_dir: Path,
    caps: dict[str, bool],
) -> dict[str, Path]:
    every = max(1, scene.frames // PARITY_SAMPLES)
    cmd = [
        str(binary),
        "frames",
        str(scene.entry),
        "--composition",
        scene.composition,
        "-o",
        str(out_dir),
        "--scale",
        f"{args.scale:g}",
        "--renderer",
        renderer,
        "--every",
        str(every),
        "--quiet",
    ]
    if scene.frame_span:
        cmd.extend(["--frames", scene.frame_span])
    if args.allow_software_gpu and caps.get("allow_software_gpu"):
        cmd.append("--allow-software-gpu")
    measure_command(cmd, use_time_wrapper=False)
    return {path.name: path for path in sorted(out_dir.glob("*.png"))}


def compare_images(a: Path, b: Path) -> tuple[float, float]:
    graph = "[0:v]split[a0][a1];[1:v]split[b0][b1];[a0][b0]psnr;[a1][b1]ssim"
    cmd = ["ffmpeg", "-hide_banner", "-nostats", "-i", str(a), "-i", str(b), "-lavfi", graph, "-f", "null", "-"]
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    psnr_match = re.search(r"average:(inf|[\d.]+)", proc.stderr)
    ssim_match = re.search(r"All:([\d.]+)", proc.stderr)
    if proc.returncode != 0 or not psnr_match or not ssim_match:
        raise RuntimeError(f"ffmpeg could not compare {a.name}: {(proc.stderr or '').strip()[-400:]}")
    return float(psnr_match.group(1)), float(ssim_match.group(1))


def parity_check(
    binary: Path,
    scene: SceneSpec,
    args: argparse.Namespace,
    work_dir: Path,
    caps: dict[str, bool],
) -> dict[str, Any]:
    base = work_dir / scene.name.replace(":", "_") / "parity"
    cpu = parity_frames(binary, scene, args, "cpu", base / "cpu", caps)
    gpu = parity_frames(binary, scene, args, "gpu", base / "gpu", caps)
    names = sorted(set(cpu) & set(gpu))
    if not names or len(names) != len(cpu) or len(names) != len(gpu):
        raise RuntimeError(f"{scene.name}: the CPU and GPU passes wrote different frames")
    scores = [compare_images(cpu[name], gpu[name]) for name in names]
    psnr_min = min(score[0] for score in scores)
    ssim_min = min(score[1] for score in scores)
    shutil.rmtree(base, ignore_errors=True)
    return {
        "scene": scene.name,
        "frames": len(names),
        "psnr_min_db": None if psnr_min == float("inf") else round(psnr_min, 2),
        "ssim_min": round(ssim_min, 6),
        "passed": psnr_min >= PARITY_PSNR_DB and ssim_min >= PARITY_SSIM,
    }


def run_bloodshot_qa_for_scene(
    bloodshot_bin: str,
    binary: Path,
    scene: SceneSpec,
    args: argparse.Namespace,
    work_dir: Path,
    caps: dict[str, bool],
) -> dict[str, Any]:
    frames_dir = work_dir / "qa_frames" / scene.name.replace(":", "_")
    shutil.rmtree(frames_dir, ignore_errors=True)
    renderer = "gpu" if "gpu" in args.renderer else args.renderer[0]
    every = max(1, scene.frames // 16)
    cmd = [
        str(binary),
        "frames",
        str(scene.entry),
        "--composition",
        scene.composition,
        "-o",
        str(frames_dir),
        "--scale",
        f"{args.scale:g}",
        "--renderer",
        renderer,
        "--every",
        str(every),
        "--quiet",
    ]
    if scene.frame_span:
        cmd.extend(["--frames", scene.frame_span])
    if args.allow_software_gpu and caps.get("allow_software_gpu"):
        cmd.append("--allow-software-gpu")
    measure_command(cmd, use_time_wrapper=False)

    effective_fps = max(1.0, float(scene.fps) / float(every))
    proc = subprocess.run(
        [bloodshot_bin, "qa", "--frames", str(frames_dir), "--fps", f"{effective_fps:g}", "--json"],
        capture_output=True,
        text=True,
        check=False,
    )
    shutil.rmtree(frames_dir, ignore_errors=True)
    parsed: Any = None
    for candidate in (proc.stdout, proc.stderr):
        text = (candidate or "").strip()
        if text.startswith("{"):
            try:
                parsed = json.loads(text)
                break
            except json.JSONDecodeError:
                pass
    passed = proc.returncode == 0
    if isinstance(parsed, dict) and "passed" in parsed:
        passed = bool(parsed["passed"]) and proc.returncode == 0
    return {
        "scene": scene.name,
        "returncode": proc.returncode,
        "passed": passed,
        "result": parsed,
    }


def run_qa_checks(
    repo_root: Path,
    binary: Path,
    selected_scenes: list[SceneSpec],
    report: dict[str, Any],
    args: argparse.Namespace,
    work_dir: Path,
    caps: dict[str, bool],
) -> tuple[dict[str, Any], bool]:
    qa_ok = True
    bloodshot_bin = shutil.which("bloodshot")
    bloodshot_report: dict[str, Any]
    if not bloodshot_bin:
        bloodshot_report = {"installed": False, "status": "not_installed", "scenes": []}
    else:
        scene_qa = []
        for scene in selected_scenes:
            entry_qa = run_bloodshot_qa_for_scene(bloodshot_bin, binary, scene, args, work_dir, caps)
            scene_qa.append(entry_qa)
            if not entry_qa["passed"]:
                qa_ok = False
        bloodshot_report = {
            "installed": True,
            "path": bloodshot_bin,
            "status": "ok" if all(row["passed"] for row in scene_qa) else "failed",
            "scenes": scene_qa,
        }

    sm_qa_bin = resolve_sm_qa(repo_root)
    sm_qa_report: dict[str, Any]
    if not sm_qa_bin:
        sm_qa_report = {"installed": False, "status": "not_installed", "result": None}
    else:
        report_file = work_dir / "qa-bench-report.json"
        report_file.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        proc = subprocess.run(
            [str(sm_qa_bin), "--bench-report", str(report_file), "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        parsed: Any = None
        stdout = (proc.stdout or "").strip()
        if stdout.startswith("{"):
            try:
                parsed = json.loads(stdout)
            except json.JSONDecodeError:
                parsed = None
        passed = proc.returncode == 0
        if isinstance(parsed, dict) and "passed" in parsed:
            passed = bool(parsed["passed"]) and proc.returncode == 0
        if not passed:
            qa_ok = False
        sm_qa_report = {
            "installed": True,
            "path": str(sm_qa_bin),
            "returncode": proc.returncode,
            "passed": passed,
            "status": "ok" if passed else "failed",
            "result": parsed,
            "stderr": (proc.stderr or "").strip() or None,
        }

    return {"bloodshot": bloodshot_report, "sm_qa": sm_qa_report}, qa_ok


def detect_competitors(compare_dir: Path | None, selected_scenes: list[SceneSpec], runs: int) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    for tool in COMPETITORS:
        exe = shutil.which(tool)
        if not exe:
            rows.append({"tool": tool, "installed": False, "status": "not_installed", "scenes": []})
            continue
        version = command_output([exe, "--version"])
        tool_dir = (compare_dir / tool) if compare_dir else None
        if not tool_dir or not tool_dir.is_dir():
            rows.append(
                {
                    "tool": tool,
                    "installed": True,
                    "path": exe,
                    "version": version.splitlines()[0] if version else None,
                    "status": "no_fixture",
                    "scenes": [],
                }
            )
            continue
        scene_results: list[dict[str, Any]] = []
        with tempfile.TemporaryDirectory(prefix=f"supermotion-cmp-{tool}-") as tmp:
            tmp_path = Path(tmp)
            for scene in selected_scenes:
                cmd = build_competitor_command(tool, exe, tool_dir, scene, tmp_path / f"{scene.name}.mp4")
                if cmd is None:
                    scene_results.append({"scene": scene.name, "status": "no_scene_fixture"})
                    continue
                samples: list[float] = []
                failed_reason: str | None = None
                for i in range(runs + 1):
                    started = time.perf_counter()
                    proc = subprocess.run(cmd, cwd=tool_dir, capture_output=True, text=True, check=False)
                    elapsed = time.perf_counter() - started
                    if proc.returncode != 0:
                        failed_reason = (proc.stderr or proc.stdout or "").strip()[-400:]
                        break
                    if i > 0:
                        samples.append(elapsed)
                if failed_reason is not None:
                    scene_results.append({"scene": scene.name, "status": "failed", "error": failed_reason})
                else:
                    med = statistics.median(samples)
                    scene_results.append(
                        {
                            "scene": scene.name,
                            "status": "ok",
                            "wall_median_s": med,
                            "fps_median": scene.frames / med,
                        }
                    )
        rows.append(
            {
                "tool": tool,
                "installed": True,
                "path": exe,
                "version": version.splitlines()[0] if version else None,
                "status": "ok",
                "scenes": scene_results,
            }
        )
    return rows


def build_competitor_command(
    tool: str,
    exe: str,
    tool_dir: Path,
    scene: SceneSpec,
    out_file: Path,
) -> list[str] | None:
    if tool == "remotion":
        entry = tool_dir / "src" / "index.ts"
        if not entry.is_file():
            entry = tool_dir / "src" / "index.tsx"
        if not entry.is_file():
            return None
        return [exe, "render", str(entry), scene.name, str(out_file), "--codec", "h264"]
    if tool == "fframes":
        manifest = tool_dir / f"{scene.name}.json"
        if not manifest.is_file():
            return None
        return [exe, "render", str(manifest), "-o", str(out_file)]
    if tool == "hyperframes":
        html = tool_dir / f"{scene.name}.html"
        if not html.is_file():
            return None
        return [exe, "render", str(html), "-o", str(out_file)]
    if tool == "mos":
        mos_file = tool_dir / f"{scene.name}.tsx"
        if not mos_file.is_file():
            return None
        return [exe, "render", str(mos_file), "-o", str(out_file)]
    return None


def fmt_mb(num_bytes: int | None) -> str:
    if not num_bytes:
        return "0.0"
    return f"{num_bytes / (1024 * 1024):.1f}"


def format_markdown(report: dict[str, Any]) -> str:
    m = report["machine"]
    caps = report["capabilities"]
    lines: list[str] = [
        "# supermotion benchmark report",
        "",
        f"- Machine: `{m['os']} {m['arch']}`, `{m['cpu']}`, `{m['cores']}` cores"
        + (f", `{m['ram_gb']} GB` RAM" if m["ram_gb"] is not None else ""),
        f"- Binary: `{m['supermotion_version'] or m['binary']}`",
        f"- FFmpeg: `{m['ffmpeg_version'] or 'not found'}`",
        f"- FFprobe: `{m['ffprobe_version'] or 'not found'}`",
        f"- Capabilities: timings=`{caps['timings']}`, null_encoder=`{caps['null_encoder']}`, cache=`{caps['cache']}`",
        f"- Config: schema=`{report['schema']}`, warmup=`{report['config']['warmup']}`, runs=`{report['config']['runs']}`, "
        f"c1_runs=`{report['config']['c1_runs']}`, hardware=`{report['config']['hardware']}`, encoder=`{report['config']['encoder']}`, "
        f"scale=`{report['config']['scale']}`, renderers=`{','.join(report['config']['renderers'])}`",
        "",
        "| Scene | Renderer | Size | Frames | Wall (s) | FPS | 1T (s) | Speedup | Max RSS (MB) | Encoder | Adapter | Zero-Copy | VRAM (MB) | File (MB) | 1T = 4T = default |",
        "|---|---|---|---:|---:|---:|---:|---:|---:|---|---|---:|---:|---:|---|",
    ]
    all_rows = list(report["scenes"]) + list(report.get("skipped_scenes") or [])
    for row in all_rows:
        if row.get("status") != "ok":
            lines.append(
                f"| `{row['scene']}` | {row['renderer']} | {row['width']}x{row['height']} | {row['frames']} | "
                f"- | - | - | - | - | - | - | - | - | - | {row.get('status', 'SKIP')} |"
            )
            continue
        d = row["default"]
        c1 = row["concurrency_1"]
        t = row["timings"]
        rss = f"{d['max_rss_mb']:.1f}" if d["max_rss_mb"] is not None else "-"
        det = row["determinism"]
        det_str = "SKIP" if not det["checked"] else ("PASS" if det["passed"] else "FAIL")
        adapter = t.get("gpu_adapter") or "-"
        encoder = t.get("encoder_used") or "-"
        lines.append(
            f"| `{row['scene']}` | {t.get('renderer_used', row['renderer'])} | {row['width']}x{row['height']} | {row['frames']} | "
            f"{d['wall_median_s']:.2f} | {d['fps_median']:.1f} | {c1['wall_median_s']:.2f} | {row['speedup_vs_1t']:.2f}x | "
            f"{rss} | `{encoder}` | `{adapter}` | {t['zero_copy_frames']} | {fmt_mb(t['vram_bytes'])} | "
            f"{fmt_mb(t['size_bytes'])} | {det_str} |"
        )

    renderers = report["config"]["renderers"]
    if len(renderers) > 1:
        by_scene: dict[str, dict[str, dict[str, Any]]] = {}
        for row in all_rows:
            by_scene.setdefault(row["scene"], {})[row["renderer"]] = row
        header = " | ".join(f"{name.upper()} (s) | {name.upper()} FPS" for name in renderers)
        compare = "cpu" in renderers and "gpu" in renderers
        lines.extend(["", "## Renderers side by side", ""])
        lines.append(f"| Scene | {header} |" + (" GPU vs CPU |" if compare else ""))
        lines.append("|---|" + "---:|---:|" * len(renderers) + ("---:|" if compare else ""))
        for scene_name, rows in by_scene.items():
            cells = []
            for name in renderers:
                r = rows.get(name)
                if not r or r.get("status") != "ok":
                    cells.append("- | -")
                else:
                    default = r["default"]
                    cells.append(f"{default['wall_median_s']:.2f} | {default['fps_median']:.1f}")
            line = f"| `{scene_name}` | " + " | ".join(cells) + " |"
            if compare:
                cpu_r = rows.get("cpu")
                gpu_r = rows.get("gpu")
                if cpu_r and gpu_r and cpu_r.get("status") == "ok" and gpu_r.get("status") == "ok":
                    ratio = cpu_r["default"]["wall_median_s"] / gpu_r["default"]["wall_median_s"]
                    line += f" {ratio:.2f}x |"
                else:
                    line += " - |"
            lines.append(line)

    parity = report.get("parity") or []
    if parity:
        lines.extend(["", "## GPU vs CPU parity", ""])
        lines.append(f"Thresholds: PSNR >= {PARITY_PSNR_DB:g} dB and SSIM >= {PARITY_SSIM:g} on every compared frame.")
        lines.append("")
        lines.append("| Scene | Frames | Min PSNR (dB) | Min SSIM | Result |")
        lines.append("|---|---:|---:|---:|---|")
        for row in parity:
            psnr = "inf" if row["psnr_min_db"] is None else f"{row['psnr_min_db']:.2f}"
            lines.append(
                f"| `{row['scene']}` | {row['frames']} | {psnr} | {row['ssim_min']:.5f} | "
                f"{'PASS' if row['passed'] else 'FAIL'} |"
            )

    ok_rows = [row for row in report["scenes"] if row.get("status") == "ok"]
    if ok_rows:
        lines.extend(["", "## Stage timings & validation", ""])
        lines.append(
            "| Scene | Renderer | bundle_ms | audio_ms | step_ms | paint_ms | encode_ms | total_ms | ffprobe | Fallback check | Warnings |"
        )
        lines.append("|---|---|---:|---:|---:|---:|---:|---:|---|---|---:|")
        for row in ok_rows:
            t = row["timings"]
            probe = row.get("ffprobe") or {}
            probe_str = (
                f"{probe.get('codec')}/{probe.get('pix_fmt')} {probe.get('nb_frames')}f"
                if probe.get("passed")
                else "FAIL"
            )
            fb_ok = row.get("fallback_check", {}).get("passed", True)
            lines.append(
                f"| `{row['scene']}` | {row['renderer']} | {t['bundle_ms']:.1f} | {t['audio_ms']:.1f} | "
                f"{t['step_ms']:.1f} | {t['paint_ms']:.1f} | {t['encode_ms']:.1f} | {t['total_ms']:.1f} | "
                f"`{probe_str}` | {'PASS' if fb_ok else 'FAIL'} | {len(t.get('warnings') or [])} |"
            )

    qa = report.get("qa")
    if qa:
        lines.extend(["", "## QA", ""])
        bs = qa.get("bloodshot") or {}
        sq = qa.get("sm_qa") or {}
        lines.append(f"- `bloodshot`: `{bs.get('status')}`")
        for sc in bs.get("scenes") or []:
            lines.append(f"  - `{sc['scene']}`: `{'PASS' if sc['passed'] else 'FAIL'}` (rc={sc['returncode']})")
        lines.append(f"- `sm-qa`: `{sq.get('status')}`")

    competitors = report.get("competitors") or []
    if competitors:
        lines.extend(["", "## Competitors", ""])
        lines.append("| Tool | Installed | Version | Status | Results |")
        lines.append("|---|---|---|---|---|")
        for comp in competitors:
            summary = "-"
            if comp["scenes"]:
                parts = []
                for sc in comp["scenes"]:
                    if sc["status"] == "ok":
                        parts.append(f"{sc['scene']}: {sc['wall_median_s']:.2f}s ({sc['fps_median']:.1f} fps)")
                    else:
                        parts.append(f"{sc['scene']}: {sc['status']}")
                summary = ", ".join(parts)
            lines.append(
                f"| `{comp['tool']}` | {'yes' if comp['installed'] else 'no'} | "
                f"{comp.get('version') or '-'} | {comp['status']} | {summary} |"
            )

    return "\n".join(lines) + "\n"


def renderer_list(text: str) -> list[str]:
    names = [name.strip() for name in text.split(",") if name.strip()]
    unknown = [name for name in names if name not in RENDERERS]
    if not names or unknown:
        raise argparse.ArgumentTypeError(f"expected auto, cpu, gpu or a comma-separated list of them, got {text!r}")
    return list(dict.fromkeys(names))


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Run reproducible supermotion benchmarks.")
    parser.add_argument("--bin", help="Path to supermotion release binary.")
    parser.add_argument(
        "--entry",
        action="append",
        type=Path,
        default=[],
        help="Arbitrary TSX/app entry path to benchmark (repeatable). Uses `supermotion compositions --json` to read metadata.",
    )
    parser.add_argument(
        "--composition",
        action="append",
        default=[],
        help="Composition id to select when --entry is specified (repeatable).",
    )
    parser.add_argument(
        "--frames",
        help="Optional frame range override passed to `supermotion render --frames` (e.g. 0-29).",
    )
    parser.add_argument(
        "--scenes",
        help=f"Comma-separated built-in scenes to run (available: {', '.join(s[0] for s in BUILTIN_SCENES)}).",
    )
    parser.add_argument(
        "--include-showcase",
        action="store_true",
        help="Also benchmark examples/showcase/{ripples,sakura,mecha,oil-painting}.tsx when present.",
    )
    parser.add_argument("--warmup", type=int, default=1, help="Warmup runs per scene (default: 1).")
    parser.add_argument("--runs", type=int, default=3, help="Measured runs per scene at default concurrency (default: 3).")
    parser.add_argument("--c1-runs", type=int, default=None, help="Measured runs per scene at --concurrency 1 (default: same as --runs).")
    parser.add_argument("--quick", action="store_true", help="Run 0 warmup and 1 measured run per configuration.")
    parser.add_argument("--hardware", default="auto", choices=HARDWARE_CHOICES, help="Hardware encoder flag.")
    parser.add_argument("--encoder", default="auto", choices=ENCODER_CHOICES, help="Encoder backend flag.")
    parser.add_argument("--scale", type=float, default=1.0, help="Render scale multiplier (default: 1.0).")
    parser.add_argument(
        "--renderer",
        type=renderer_list,
        default=["auto"],
        help="Painter: auto, cpu or gpu, or a comma-separated list such as cpu,auto,gpu to run each side by side (default: auto).",
    )
    parser.add_argument(
        "--allow-software-gpu",
        action="store_true",
        help="Allow --renderer gpu to run on a CPU/software GPU adapter (CI/VM opt-in).",
    )
    parser.add_argument(
        "--allow-fallback-warnings",
        action="store_true",
        help="Do not fail on fallback warnings emitted during render.",
    )
    parser.add_argument("--qa", action="store_true", help="Run optional sm-qa and bloodshot qa --json checks when installed on PATH.")
    parser.add_argument("--skip-parity", action="store_true", help="Skip the GPU vs CPU PSNR/SSIM check when both renderers run.")
    parser.add_argument("--skip-null", action="store_true", help="Skip --encoder null pass even when supported.")
    parser.add_argument("--skip-determinism", action="store_true", help="Skip the 1T vs 4T vs default frame-hashes verification.")
    parser.add_argument("--skip-competitors", action="store_true", help="Skip scanning PATH for competitor CLIs.")
    parser.add_argument("--competitor-dir", type=Path, help="Optional directory containing competitor fixtures per tool.")
    parser.add_argument("--no-time-wrapper", action="store_true", help="Do not wrap runs with /usr/bin/time for RSS/CPU.")
    parser.add_argument("--out-json", type=Path, help="Write full JSON benchmark report to PATH.")
    parser.add_argument("--out-md", type=Path, help="Write Markdown table report to PATH.")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.quick:
        args.warmup = 0
        args.runs = 1
        args.c1_runs = 1
    if args.runs < 1:
        print("bench/run.py: --runs must be at least 1", file=sys.stderr)
        return 2
    if args.warmup < 0:
        print("bench/run.py: --warmup must be 0 or more", file=sys.stderr)
        return 2
    if args.c1_runs is None:
        args.c1_runs = args.runs
    if args.c1_runs < 1:
        print("bench/run.py: --c1-runs must be at least 1", file=sys.stderr)
        return 2
    if args.composition and not args.entry:
        print("bench/run.py: --composition requires --entry", file=sys.stderr)
        return 2

    bench_dir = Path(__file__).resolve().parent
    repo_root = bench_dir.parent
    scenes_dir = bench_dir / "scenes"
    showcase_dir = repo_root / "examples" / "showcase"

    try:
        binary = resolve_binary(args.bin, repo_root)
    except FileNotFoundError as error:
        print(f"bench/run.py: {error}", file=sys.stderr)
        return 1

    builtin_specs = [
        SceneSpec(
            name=name,
            composition=comp,
            entry=scenes_dir / filename,
            width=w,
            height=h,
            fps=fps,
            frames=parse_frame_span_count(args.frames, frames),
            frame_span=args.frames,
        )
        for name, comp, filename, w, h, fps, frames in BUILTIN_SCENES
    ]

    selected_scenes: list[SceneSpec] = []
    if args.entry:
        try:
            selected_scenes.extend(resolve_entry_scenes(binary, args.entry, args.composition, args.frames))
        except Exception as error:
            print(f"bench/run.py: {error}", file=sys.stderr)
            return 1
        if args.scenes:
            requested = [name.strip() for name in args.scenes.split(",") if name.strip()]
            by_name = {s.name: s for s in builtin_specs}
            unknown = [name for name in requested if name not in by_name]
            if unknown:
                print(f"bench/run.py: unknown scene(s): {', '.join(unknown)}", file=sys.stderr)
                return 2
            selected_scenes.extend(by_name[name] for name in requested)
    elif args.scenes:
        requested = [name.strip() for name in args.scenes.split(",") if name.strip()]
        by_name = {s.name: s for s in builtin_specs}
        unknown = [name for name in requested if name not in by_name]
        if unknown:
            print(f"bench/run.py: unknown scene(s): {', '.join(unknown)}", file=sys.stderr)
            return 2
        selected_scenes = [by_name[name] for name in requested]
    else:
        selected_scenes = list(builtin_specs)

    if args.include_showcase:
        for name, comp, filename, w, h, fps, frames in SHOWCASE_SCENES:
            entry = showcase_dir / filename
            if entry.is_file():
                selected_scenes.append(
                    SceneSpec(
                        name=name,
                        composition=comp,
                        entry=entry,
                        width=w,
                        height=h,
                        fps=fps,
                        frames=parse_frame_span_count(args.frames, frames),
                        frame_span=args.frames,
                    )
                )

    caps = detect_capabilities(binary)
    machine = collect_machine_info(binary)
    compare_dir = args.competitor_dir or (bench_dir / "compare")

    scene_reports: list[dict[str, Any]] = []
    skipped_scenes: list[dict[str, Any]] = []
    parity_reports: list[dict[str, Any]] = []
    checks_ok = True
    run_parity = not args.skip_parity and "cpu" in args.renderer and "gpu" in args.renderer
    qa_report: dict[str, Any] | None = None

    try:
        with tempfile.TemporaryDirectory(prefix="supermotion-bench-") as tmp:
            tmp_path = Path(tmp)
            for scene in selected_scenes:
                cpu_skipped_gpu_only = False
                for renderer in args.renderer:
                    print(
                        f"running {scene.name} ({scene.width}x{scene.height}, {scene.frames} frames, {renderer})...",
                        file=sys.stderr,
                        flush=True,
                    )
                    row = benchmark_scene(binary, scene, caps, args, tmp_path, renderer)
                    if row.get("status") == "skipped_gpu_only":
                        skipped_scenes.append(row)
                        cpu_skipped_gpu_only = True
                        continue
                    scene_reports.append(row)
                    if row["determinism"]["checked"] and not row["determinism"]["passed"]:
                        checks_ok = False
                    if not row["fallback_check"]["passed"]:
                        checks_ok = False
                        for failure in row["fallback_check"]["failures"]:
                            print(f"bench/run.py: fallback check failed: {failure}", file=sys.stderr)
                if run_parity and not cpu_skipped_gpu_only:
                    print(f"comparing {scene.name} on the GPU and the CPU...", file=sys.stderr, flush=True)
                    parity = parity_check(binary, scene, args, tmp_path, caps)
                    parity_reports.append(parity)
                    for row in scene_reports:
                        if row["scene"] == scene.name and row.get("status") == "ok":
                            row["psnr"] = parity["psnr_min_db"]
                            row["ssim"] = parity["ssim_min"]
                    checks_ok = checks_ok and parity["passed"]

            competitors = (
                []
                if args.skip_competitors
                else detect_competitors(compare_dir if compare_dir.is_dir() else None, selected_scenes, args.runs)
            )

            report: dict[str, Any] = {
                "schema": 3,
                "machine": machine,
                "capabilities": caps,
                "config": {
                    "warmup": args.warmup,
                    "runs": args.runs,
                    "c1_runs": args.c1_runs,
                    "hardware": args.hardware,
                    "encoder": args.encoder,
                    "scale": args.scale,
                    "renderers": args.renderer,
                    "allow_software_gpu": args.allow_software_gpu,
                    "include_showcase": args.include_showcase,
                },
                "scenes": scene_reports,
                "skipped_scenes": skipped_scenes,
                "parity": parity_reports,
                "competitors": competitors,
            }

            if args.qa:
                qa_report, qa_ok = run_qa_checks(repo_root, binary, selected_scenes, report, args, tmp_path, caps)
                report["qa"] = qa_report
                checks_ok = checks_ok and qa_ok
    except Exception as error:
        print(f"bench/run.py: {error}", file=sys.stderr)
        return 1

    markdown = format_markdown(report)
    print(markdown, end="")

    if args.out_md:
        args.out_md.parent.mkdir(parents=True, exist_ok=True)
        args.out_md.write_text(markdown, encoding="utf-8")
    if args.out_json:
        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    return 0 if checks_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
