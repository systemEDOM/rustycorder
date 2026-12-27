#!/usr/bin/env python3
"""Build the English voiceover lines for the RustyCorder promo (film `rustycorder_promo`).

Voice: Microsoft Edge TTS `en-US-GuyNeural` (energetic American male) at rate +10 % and pitch
-12 Hz (line-median F0 lands around 150-152 Hz, near the ~148 Hz energetic-male reference).
Each line is synthesized with `edge-tts`, decoded with FFmpeg to 48 kHz stereo 16-bit PCM,
trimmed to its speech bounds (20 ms lead-in, 70 ms tail-out) and written as
`<out>/vo_N_<beat>.wav` (e.g. `vo_1_open.wav`). A `vo_manifest.json` records the exact copy,
voice, rate, measured speech duration, median F0 and the film cue time used by the `.blood`.

The generated WAVs are checked into `branding/video/source/assets/voice/` and copied to
<bloodshot>/repo/assets/rustycorder/voice/ for rendering, so re-rendering does not need edge-tts
or network access. Re-run this script only when changing the narration.

Naming: the script text uses the brand spelling `RustyCorder` (capital C). The stored WAVs were
voiced from the same letters just before the rename refresh and are kept byte-identical because
the pronunciation is unchanged (same 2.53 s speech, same F0 and level).

Usage:
  python make_vo.py --out <dir> [--mp3-dir <dir>] [--voice en-US-GuyNeural] [--rate +10%] [--pitch -12Hz]
Needs: edge-tts 7.x on PATH (network to the Edge TTS service), FFmpeg on PATH, Python 3 + NumPy.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import wave

import numpy as np

SR = 48000
LEAD_PAD = 0.020   # s kept before speech onset (MixGraph adds its own 12 ms fade-in)
TAIL_PAD = 0.070   # s kept after speech end (MixGraph adds a 50 ms fade-out)

# Narration script: (file stem, cue time in the film in seconds, text).
# Cue times keep each line inside its beat and leave the downbeat hit and the next swell clear.
LINES = [
    ("vo_1_open",        0.42,  "RustyCorder: local-first capture for Windows."),
    ("vo_2_tagline",     3.55,  "Capture it. Keep it yours."),
    ("vo_3_record",      6.80,  "Record screen or region, pause and resume, with mic and system audio."),
    ("vo_4_screenshots", 11.05, "Pick a region. It's copied and saved, ready to paste."),
    ("vo_5_editor",      15.35, "Trim, crop, place the camera, and export whenever you're ready."),
    ("vo_6_bundles",     19.65, "Bundle a project into one file, and preview every import first."),
    ("vo_7_close",       23.92, "Open source and local-first. Keep it yours."),
]


def decode_48k_stereo(mp3_path, wav_path):
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", mp3_path, "-ac", "2", "-ar", str(SR),
                    "-c:a", "pcm_s16le", wav_path], check=True)


def read_pcm16(wav_path):
    w = wave.open(wav_path, "rb")
    assert w.getframerate() == SR and w.getnchannels() == 2 and w.getsampwidth() == 2, \
        "expected 48 kHz stereo 16-bit WAV"
    data = np.frombuffer(w.readframes(w.getnframes()), dtype="<i2").reshape(-1, 2).astype(np.float64) / 32768.0
    w.close()
    return data


def speech_bounds(mono, thr_db=-42.0, hop_s=0.005, win_s=0.020, rel_db=-34.0):
    hop = int(SR * hop_s); win = int(SR * win_s)
    n = max((len(mono) - win) // hop, 0)
    env = np.sqrt(np.array([np.mean(mono[i * hop:i * hop + win] ** 2) for i in range(n)]) + 1e-12)
    db = 20.0 * np.log10(env + 1e-9)
    peak = float(db.max())
    idx = np.where(db > max(thr_db, peak + rel_db))[0]
    if len(idx) == 0:
        return 0, len(mono)
    a = max(0, int(idx[0]) * hop - int(LEAD_PAD * SR))
    b = min(len(mono), int(idx[-1]) * hop + win + int(TAIL_PAD * SR))
    return a, b


def median_f0(mono, fmin=70.0, fmax=260.0):
    win = int(0.04 * SR); hop = int(0.01 * SR)
    lo = int(SR / fmax); hi = int(SR / fmin)
    f0s = []
    for st in range(0, len(mono) - win, hop):
        x = mono[st:st + win]
        if np.sqrt(np.mean(x * x)) < 0.02:
            continue
        x = x - x.mean()
        ac = np.correlate(x, x, mode="full")[win - 1:]
        ac /= (ac[0] + 1e-12)
        k = int(np.argmax(ac[lo:hi])) + lo
        if ac[k] > 0.45:
            if 0 < k < len(ac) - 1:
                a, b, c = ac[k - 1], ac[k], ac[k + 1]
                den = a - 2.0 * b + c
                if abs(den) > 1e-9:
                    k = k + 0.5 * (a - c) / den
            f0s.append(SR / k)
    return (float(np.median(f0s)) if f0s else 0.0), len(f0s)


def synth(text, voice, rate, pitch, mp3_path):
    for attempt in range(3):
        p = subprocess.run(["edge-tts", "--voice", voice, f"--rate={rate}", f"--pitch={pitch}", "--text", text,
                            "--write-media", mp3_path], capture_output=True, text=True,
                           encoding="utf-8", errors="replace")
        if p.returncode == 0 and os.path.isfile(mp3_path) and os.path.getsize(mp3_path) > 1000:
            return
    raise RuntimeError("edge-tts failed: " + (p.stderr or "")[-400:])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", required=True, help="output folder for vo_*.wav + vo_manifest.json")
    ap.add_argument("--mp3-dir", default=None, help="optional folder to keep the raw edge-tts MP3s")
    ap.add_argument("--voice", default="en-US-GuyNeural")
    ap.add_argument("--rate", default="+10%")
    ap.add_argument("--pitch", default="-12Hz")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    if args.mp3_dir:
        os.makedirs(args.mp3_dir, exist_ok=True)
    work = tempfile.mkdtemp(prefix="rc_vo_")
    manifest = {"voice": args.voice, "rate": args.rate, "pitch": args.pitch, "engine": "edge-tts 7.4.2",
                "sample_rate": SR, "lines": []}
    try:
        for stem, cue_s, text in LINES:
            mp3 = os.path.join(args.mp3_dir or work, stem + ".mp3")
            synth(text, args.voice, args.rate, args.pitch, mp3)
            raw_wav = os.path.join(work, stem + "_raw.wav")
            decode_48k_stereo(mp3, raw_wav)
            pcm = read_pcm16(raw_wav)
            mono = pcm.mean(axis=1)
            a, b = speech_bounds(mono)
            clip = pcm[a:b].copy()
            # 5 ms raised-cosine fade at the clip edges so the trimmed ends are click-free.
            f = int(0.005 * SR)
            ramp = 0.5 - 0.5 * np.cos(np.pi * np.arange(f) / f)
            clip[:f] *= ramp[:, None]
            clip[-f:] *= ramp[::-1, None]
            out_pcm = np.clip(np.rint(clip * 32767.0), -32768, 32767).astype("<i2")
            out_wav = os.path.join(args.out, stem + ".wav")
            w = wave.open(out_wav, "wb")
            w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
            w.writeframes(out_pcm.tobytes()); w.close()
            dur_s = len(clip) / SR
            f0_med, f0_n = median_f0(clip.mean(axis=1))
            rms = float(np.sqrt(np.mean(clip ** 2)))
            peak = float(np.max(np.abs(clip)))
            entry = {
                "file": stem + ".wav", "text": text, "cue_s": cue_s, "cue_ns": int(round(cue_s * 1e9)),
                "duration_s": round(dur_s, 3), "end_s": round(cue_s + dur_s, 3),
                "median_f0_hz": round(f0_med, 1), "voiced_frames": f0_n,
                "rms_dbfs": round(20.0 * np.log10(rms + 1e-12), 2),
                "peak_dbfs": round(20.0 * np.log10(peak + 1e-12), 2),
            }
            manifest["lines"].append(entry)
            print("%-18s cue %5.2f s  dur %5.2f s  end %5.2f s  F0 %5.1f Hz  rms %6.1f dBFS  peak %5.1f dBFS  | %s" % (
                stem, cue_s, dur_s, cue_s + dur_s, f0_med, entry["rms_dbfs"], entry["peak_dbfs"], text))
        medians = sorted(l["median_f0_hz"] for l in manifest["lines"])
        manifest["median_of_line_medians_f0_hz"] = round(medians[len(medians) // 2], 1)
        manifest["total_speech_s"] = round(sum(l["duration_s"] for l in manifest["lines"]), 2)
        with open(os.path.join(args.out, "vo_manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
            json.dump(manifest, fh, indent=2)
            fh.write("\n")
        print("median of line-median F0: %.1f Hz | total speech %.2f s" % (
            manifest["median_of_line_medians_f0_hz"], manifest["total_speech_s"]))
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print("manifest written:", os.path.join(args.out, "vo_manifest.json"))


if __name__ == "__main__":
    main()
