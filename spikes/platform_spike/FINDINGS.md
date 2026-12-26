# M0 platform spike — FINDINGS

Verified: 2026-12-25 on the reference host (Windows 11 Home 26H2, build 26300, Ryzen 5 5600H,
16 GB, AMD Radeon iGPU + NVIDIA RTX 3050 Ti Laptop, 2 monitors, Realtek audio), rustc/cargo
1.101.0 (GNU host toolchain), FFmpeg/FFprobe 9.0.2 (gyan.dev full build).

**Result: all five checks (A–E) passed** on the first run. Binary runtime: **8.3–8.8 s release**
across runs, 15.2 s debug (debug is dominated by unoptimized `png` + `flate2`; use `--release` for
timings). Numbers below are from one representative release run; per-run jitter is a few ms for
A/B/E and ~50–100 ms for the real-time audio/pipe sections.
Logs and outputs are under `spikes/platform_spike/target/` (throwaway, ignored by the local
`.gitignore`; never commit captures).

| Section | What | Release time | Debug time |
|---|---|---|---|
| A | DXGI monitor enumeration (2 outputs, 3 adapters) | 22 ms | 32 ms |
| B | GDI 1920x1080 + 4480x1440 captures + RGBA PNG (Fast & Fastest each) | 125 ms | 7 328 ms |
| C | WASAPI enumerate + 2.0 s mic + 1.0 s idle loopback + 1.8 s loopback with 440 Hz tone | 5 596 ms | 5 630 ms |
| D | interprocess named pipe PCM → FFmpeg MKV → ffprobe | 2 155 ms | 2 205 ms |
| E | Job Object kill-on-close reaping a running FFmpeg child | 418 ms | 17 ms (ping child) |
| | **Total** | **8 316 ms** | **15 214 ms** |

## 0. Build & run

```powershell
. .\scripts\dev-env.ps1            # REQUIRED on the GNU host: puts Scoop MinGW dlltool.exe on PATH
cd spikes\platform_spike
cargo run --release                # or: cargo run (debug)
```

* **GNU host pitfall:** without `dev-env.ps1`, building `windows-*`/`windows-sys` fails with
  `error calling dlltool 'dlltool.exe': program not found`. Not a crate problem.
* `spikes/platform_spike/Cargo.toml` has an empty `[workspace]` table so cargo does not treat it as
  a member of the Rustycorder workspace. It has its own `Cargo.lock`.
* `spikes/platform_spike/.gitignore` contains `/target/` (the root `.gitignore` only anchors
  `/target/`, so it would **not** ignore `spikes/platform_spike/target/`). Do not commit
  `Cargo.lock`-adjacent captures or `target/`; root ignore rules may want a `spikes/**/target/`
  entry when this lands.
* Dependencies (all resolve to single versions; `wasapi 0.28.0` itself depends on `windows 0.62.2`
  + `windows-core 0.62.2`, `interprocess 2.4.11` on `windows-sys 0.61.2` — no duplicate `windows`):

```toml
[dependencies]
wasapi = "0.28.0"
png = "0.18.1"
interprocess = "2.4.11"

[dependencies.windows]
version = "0.62.2"
features = [
    "Win32_Foundation",            # HANDLE, CloseHandle, RECT
    "Win32_Security",              # REQUIRED for CreateJobObjectW (cfg-gated even with None attrs)
    "Win32_Graphics_Dxgi",         # CreateDXGIFactory1, IDXGIFactory1, IDXGIAdapter1, IDXGIOutput
    "Win32_Graphics_Dxgi_Common",  # DXGI_MODE_ROTATION* constants
    "Win32_Graphics_Gdi",          # GetDC/BitBlt/GetDIBits/... (also DXGI_OUTPUT_DESC.Monitor: HMONITOR)
    "Win32_UI_HiDpi",              # SetProcessDpiAwarenessContext
    "Win32_UI_WindowsAndMessaging",# GetSystemMetrics (SM_* virtual screen / primary size)
    "Win32_System_Threading",      # CREATE_NO_WINDOW
    "Win32_System_JobObjects",     # CreateJobObjectW, SetInformationJobObject, AssignProcessToJobObject
]
```

`Win32_System_Pipes` + `Win32_Storage_FileSystem` are only needed for a raw `CreateNamedPipeW`
fallback (not needed; see D). `Win32_System_LibraryLoader`/`Win32_System_IO` were not needed.

---

## A. Monitors via DXGI — PASS

DPI awareness must be set once, before any window/DC exists (the spike does it in `main`):

```rust
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }?; // Ok(())
```

Enumeration (note: outputs are enumerated **per adapter**, so the index is a pair `(adapter, output)`):

```rust
let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
let mut adapter_idx = 0u32;
loop {
    let adapter = match unsafe { factory.EnumAdapters1(adapter_idx) } {
        Ok(a) => a,
        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break, // 0x887A0002 ends the loop
        Err(e) => return Err(e.into()),
    };
    let adesc = unsafe { adapter.GetDesc1()? }; // DXGI_ADAPTER_DESC1: Description [u16;128], VendorId, DeviceId, DedicatedVideoMemory
    let mut output_idx = 0u32;
    loop {
        let output = match unsafe { adapter.EnumOutputs(output_idx) } {
            Ok(o) => o,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(e.into()),
        };
        let desc: DXGI_OUTPUT_DESC = unsafe { output.GetDesc()? };
        // desc.DeviceName: [u16;32] (NUL-terminated), desc.AttachedToDesktop: BOOL,
        // desc.DesktopCoordinates: RECT (physical px), desc.Rotation: DXGI_MODE_ROTATION,
        // desc.Monitor: HMONITOR
        output_idx += 1;
    }
    adapter_idx += 1;
}
```

Observed on this host (`target\spike-run-release.log`):

| adapter | name | vendor/device | output | DeviceName | attached | rotation | DesktopCoordinates | size |
|---|---|---|---|---|---|---|---|---|
| 0 | AMD Radeon(TM) Graphics (iGPU) | 0x1002/0x1638, 2031 MiB | 0/0 | `\\.\DISPLAY1` | true | IDENTITY | (0, 0, 1920, 1080) | 1920x1080 |
| 1 | NVIDIA GeForce RTX 3050 Ti Laptop GPU | 0x10DE/0x25E0, 3962 MiB | 1/0 | `\\.\DISPLAY3` | true | IDENTITY | (1920, 0, 4480, 1440) | 2560x1440 |
| 2 | Microsoft Basic Render Driver | 0x1414/0x008C, 0 MiB | — (none) | | | | | |

* **2 outputs exist, on 2 different adapters**; union of attached outputs = `(0,0)-(4480,1440)` =
  **4480x1440**. `GetSystemMetrics(SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN,
  SM_CYVIRTUALSCREEN, SM_CMONITORS, SM_CXSCREEN, SM_CYSCREEN)` under PerMonitorV2 returned
  `origin=(0,0) 4480x1440, 2 monitors, primary 1920x1080` — exact match.
* **Physical-pixel proof:** a DPI-unaware PowerShell `[Windows.Forms.Screen]::AllScreens` reported
  DISPLAY1 as 1536x864 at 125 % scaling (and put DISPLAY3 at x=1920), while DXGI reports
  1920x1080 and x=1920/right=4480. The DXGI rect is the physical-pixel source of truth.
* **Pitfalls:** `IDXGIAdapter1` enumeration includes software adapters (adapter[2], no outputs).
  Which adapter index a monitor lands on depends on the hybrid-GPU layout — here the *primary*
  display is on the AMD iGPU (adapter 0) and the second display on NVIDIA (adapter 1). Mapping
  this `(adapter, output)` pair to FFmpeg `ddagrab`/`gfxcapture` `output_idx` belongs to M0-S1; do
  not assume `output_idx` equals a flat DXGI counter without checking S1's enumeration order.
* `DXGI_OUTPUT_DESC.DeviceName` is a fixed `[u16; 32]`; truncate at the first NUL. `Rotation` is a
  newtype `DXGI_MODE_ROTATION(i32)`; compare against `DXGI_MODE_ROTATION_IDENTITY` (1),
  `_ROTATE90` (2), `_ROTATE180` (3), `_ROTATE270` (4), `_UNSPECIFIED` (0).

---

## B. GDI screenshot → RGBA → PNG — PASS

One capture = `GetDC(NULL)` → `CreateCompatibleDC(Some(screen))` → `CreateCompatibleBitmap(screen, w, h)`
→ `SelectObject` → `BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT)` →
**deselect** → `GetDIBits(mem, hbmp, 0, h, ptr, &mut bmi, DIB_RGB_COLORS)` → cleanup. Sizes:
primary = `SM_CXSCREEN x SM_CYSCREEN` at (0, 0); virtual desktop = `SM_X/Y/CXV/CYVIRTUALSCREEN`.

```rust
let hdc_screen = GetDC(None);
let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
let hbmp = CreateCompatibleBitmap(hdc_screen, w, h);
let old = SelectObject(hdc_mem, hbmp.into());                     // HBITMAP -> HGDIOBJ via .into()
let blt = BitBlt(hdc_mem, 0, 0, w, h, Some(hdc_screen), x, y, SRCCOPY | CAPTUREBLT);
SelectObject(hdc_mem, old);                                       // MUST deselect before GetDIBits
let mut bmi = BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,                       // negative = top-down rows
        biPlanes: 1, biBitCount: 32,
        biCompression: BI_RGB.0,            // field is u32 in windows 0.62 (BI_RGB is BI_COMPRESSION)
        biSizeImage: 0, biXPelsPerMeter: 0, biYPelsPerMeter: 0, biClrUsed: 0, biClrImportant: 0,
    },
    bmiColors: [RGBQUAD::default()],
};
let mut buf = vec![0u8; w as usize * h as usize * 4];
let lines = GetDIBits(hdc_mem, hbmp, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut bmi, DIB_RGB_COLORS);
// lines == h; then: DeleteObject(hbmp.into()); DeleteDC(hdc_mem); ReleaseDC(None, hdc_screen);
// 32bpp BI_RGB = BGRA with undefined alpha (usually 0): swap R/B and force alpha 255.
for px in buf.chunks_exact_mut(4) { px.swap(0, 2); px[3] = 255; }
```

PNG encode (`png 0.18.1`):

```rust
let mut enc = png::Encoder::new(BufWriter::new(File::create(path)?), width, height);
enc.set_color(png::ColorType::Rgba);
enc.set_depth(png::BitDepth::Eight);
enc.set_compression(png::Compression::Fast); // or ::Fastest, ::NoCompression, ::Balanced, ::High
let mut w = enc.write_header()?;
w.write_image_data(&rgba)?;
w.finish()?;
```

Measured (one representative release run; file is written via `BufWriter`, so timings are CPU
encode + buffered writes; a second run measured 32.5 ms / 66.5 ms GDI, PNG `Fast` 3.7 ms / 20.0 ms,
`Fastest` 2.5 ms / 9.0 ms):

| capture | GDI BitBlt+GetDIBits+RGBA | PNG `Fast` | PNG `Fastest` |
|---|---|---|---|
| primary 1920x1080 | 24.5 ms | 213 881 B in 3.7 ms | 482 148 B in 3.1 ms |
| virtual desktop 4480x1440 | 54.3 ms | 1 206 367 B in 15.2 ms | 1 661 580 B in 10.2 ms |

Debug build for comparison: 1080p `Fast` = 947 ms / 214 391 B, `Fastest` = 273 ms / 482 604 B;
4480x1440 `Fast` = 4 089 ms / 1 206 381 B, `Fastest` = 706 ms / 1 666 153 B.

* **Recommendation:** `png::Compression::Fast`. Release speed is within ~2–5 ms of `Fastest` and
  the file is ~2.3x smaller. Never benchmark the `png` crate in a debug build.
* Sanity stats printed by the spike: primary non-black=100 % avg RGB=(23.0, 25.9, 30.5);
  virtual desktop non-black=38.8 % (second monitor mostly black/off).
* Outputs (in `target/`, verified with `ffprobe`: `png,rgba,1920,1080` and `png,rgba,4480,1440`):
  `spike-shot-primary-fast.png`, `spike-shot-primary-fastest.png`,
  `spike-shot-virtualdesktop-fast.png`, `spike-shot-virtualdesktop-fastest.png`.
* **Pitfalls:** if the bitmap is still selected into a DC, `GetDIBits` returns 0 scan lines
  (classic GDI trap). `CreateCompatibleDC` takes `Option<HDC>` (`Some(screen)`), `GetDC` takes
  `Option<HWND>` (`None`). `BitBlt` returns `windows_core::Result<()>`; `DeleteObject` takes
  `HGDIOBJ` (`hbmp.into()`), `SelectObject` returns the previous `HGDIOBJ` (restore it). Clean up
  GDI objects on every error path (`RAII` guard in production).
* Not verified here (S4 manual checks): cursor (BitBlt does not draw it), layered windows,
  HDR/protected content, GPU-composited fullscreen games.

---

## C. WASAPI devices + mic + loopback — PASS

COM is per thread and the crate never initializes it: call `wasapi::initialize_mta().ok()?`
(`CoInitializeEx(None, COINIT_MULTITHREADED)` returning `HRESULT`) once on every thread that
touches WASAPI objects (the spike's tone-render thread calls it too). Do not call
`wasapi::deinitialize()` until all crate objects are dropped.

### Enumeration (wasapi 0.28.0)

```rust
let enumerator = DeviceEnumerator::new()?;
let coll = enumerator.get_device_collection(Direction::Capture)?; // or Direction::Render
let n = coll.get_nbr_devices()?;
for i in 0..n {
    let dev = coll.get_device_at_index(i)?;
    let name = dev.get_friendlyname()?;
    let id = dev.get_id()?;                       // "{0.0.1.00000000}.{d47eb25a-...}"
    let state = dev.get_state()?;                 // DeviceState::Active
    let fmt = dev.get_device_format()?;           // PKEY_AudioEngine_DeviceFormat (see pitfall!)
}
let def = enumerator.get_default_device(Direction::Capture)?; // Console role; != Render
let id = def.get_id()?;                            // pass back to enumerator.get_device(&id)
```

Host devices (all `state=Active`):

| direction | index | friendly name | id |
|---|---|---|---|
| Capture | 0 (default) | `Microphone (Realtek(R) Audio)` | `{0.0.1.00000000}.{d47eb25a-9588-4dc3-9842-932c867874ec}` |
| Render | 0 (default) | `Speakers (Realtek(R) Audio)` | `{0.0.0.00000000}.{3276870e-13d2-487b-8325-b76994978e21}` |
| Render | 1 | `Mi Monitor (NVIDIA High Definition Audio)` | `{0.0.0.00000000}.{648eafe4-052a-4409-9997-b2f964e3690e}` |

* **Pitfall:** `device.get_device_format()` (PKEY_AudioEngine_DeviceFormat) reported
  `Int 16/16 bit, 2 channels, 48000 Hz, mask 0x3` for every endpoint, while
  `AudioClient::get_mixformat()` reported `Float 32/32 bit, 2 channels, 48000 Hz, mask 0x3`.
  Use `client.get_mixformat()` / the format passed to `initialize_client`; do not infer the
  stream format from `get_device_format()`.
* Neither default endpoint (`get_default_device(Direction::Render/Capture)`, Console role) is the
  NVIDIA HDMI output; `get_default_device_for_role(dir, Role::Multimedia|Communications)` exists
  for the other roles.

### Shared-mode event-driven 48 kHz stereo f32 capture (mic **and** loopback)

```rust
let mut client = device.get_iaudioclient()?;
let mix = client.get_mixformat()?;                       // print/log; true engine format
let desired = WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None);
let (def_period, min_period) = client.get_device_period()?; // (100000, 30000) hns mic; (106667, 30000) render
let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: def_period };
client.initialize_client(&desired, Direction::Capture, mode, None)?; // <- Direction::Capture for BOTH
let event = client.set_get_eventhandle()?;                // wasapi::Handle; wait_for_event(ms)
let buffer_frames = client.get_buffer_size()?;            // 1056 mic / 1126 render (loopback)
let capture = client.get_audiocaptureclient()?;
let block = desired.get_blockalign() as usize;            // 8 bytes/frame
let mut buf = vec![0u8; buffer_frames as usize * 2 * block];
client.start_stream()?;
// loop until deadline:
//   event.wait_for_event(timeout_ms)  -> Err(WasapiError::EventTimeout) on timeout; count and continue
//   then ALWAYS drain (even after a timeout, so a missed event cannot lose packets):
//     loop { match capture.get_next_packet_size()? { Some(0) | None => break, Some(_) => {} }
//            let (frames, info) = capture.read_from_device(&mut buf)?; if frames == 0 { break; }
//            info.flags = BufferFlags { data_discontinuity, silent, timestamp_error } }
client.stop_stream()?;
```

**Loopback recipe (wasapi 0.28.0):** take the **render** device (`Direction::Render` default or a
chosen render endpoint), call `device.get_iaudioclient()`, then call
`initialize_client(&desired, Direction::Capture, StreamMode::EventsShared { .. }, None)`
— `Direction::Capture` as the *client* direction is what makes wasapi add
`AUDCLNT_STREAMFLAGS_LOOPBACK` (it compares client direction with the device direction; see
`api.rs` `initialize_client`). After init `client.get_direction() == Direction::Capture` and
`get_audiocaptureclient()` returns the capture client. There is **no** `initialize_loopback`
helper and no separate loopback type in 0.28.0. Exclusive + loopback returns
`WasapiError::LoopbackWithExclusiveMode`.

Measured results (release run):

| phase | packets | packets with data | silent-flag packets | discontinuity packets | frames (48k) | bytes f32stereo | non-zero ratio | peak / rms | wait timeouts |
|---|---|---|---|---|---|---|---|---|---|
| mic, 2.0 s, default `Microphone (Realtek(R) Audio)` | 201 | 201 | 0 | 1 (first) | 96 480 (2010 ms) | 771 840 | 1.0000 (tiny noise: peak 0.0002) | 0.0002 / 0.0000 | 0 |
| loopback idle, 1.0 s, nothing playing | 93 | 0 | 0 | 1 (first) | 47 616 (992 ms) | 380 928 | 0.0000 | 0.0 / 0.0 | 1 (at loop end) |
| loopback + tone, 1.8 s (440 Hz sine, 2.3 s render, amplitude 0.3) | 170 | 162 | 0 | 1 (first) | 87 040 (1813 ms) | 696 320 | 0.9446 | 0.1135 / 0.0764 | 1 (at loop end) |

* **Default mic works headlessly, no permission prompt.** The mic is open and delivering real
  packets (200 packets ≈ 10 ms each, 2.000 s of audio in 2.00 s wall time). Its signal was only
  room noise (peak 2–4e-4) but *non-zero* float samples — do not use "all samples zero" as the
  only "mic muted/denied" detector; also check peak/RMS thresholds.
* **Loopback with nothing playing still delivers packets on this host:** the event fires every
  ~10.6 ms and returns **all-zero float samples**, with `AUDCLNT_BUFFERFLAGS_SILENT` *not* set.
  So event-driven loopback does not hang when idle. Keep both defences anyway: (1) use a finite
  `wait_for_event(timeout_ms)` — a timeout is reported as `WasapiError::EventTimeout`, never an
  infinite wait; (2) inject/keep zeros when a timeout produces no packet, because other
  drivers/hosts may not signal at all (unverified here).
* **Tone render:** the spike plays the tone itself with WASAPI (`AudioRenderClient::write_to_device`
  in `EventsShared { autoconvert: true, buffer_duration_hns: def_period }` on the default render
  device, pre-fill `get_available_space_in_frames()` frames **before** `start_stream()`, then
  write `get_available_space_in_frames()` frames after each event; stop after an 80 ms drain).
  Captured peak was 0.1135 for a 0.3-amplitude sine: endpoint volume/APOs scale the signal, so
  do not expect amplitude round-trip in loopback.
* The first packet of every stream has `data_discontinuity = true` — normal, ignore it.
* **Resampling is NOT verified:** this host's mix format is already 48 kHz stereo f32, so
  `autoconvert: true` was accepted but did no conversion. A 44.1 kHz / different-channel device
  still needs the `rubato` path (and `autoconvert: false` + our format, or `true`? decide in
  M1-05; both were not exercised).
* `read_from_device(&mut buf)` needs the slice to hold at least one full packet (`>= buffer_frames *
  blockalign`; the spike uses 2x for slack) and zeroes packets flagged silent. `get_buffer_size`
  returns frames. The section takes 5.6 s because it captures 2.0 + 1.0 + 1.8 s in real time.

---

## D. Named pipe → FFmpeg raw PCM input — PASS (interprocess works; no Win32 fallback needed)

`interprocess 2.4.11` creates a pipe that FFmpeg opens fine as a client (`-i \\.\pipe\<name>`).
The Win32 `CreateNamedPipeW` fallback was **not** needed and is not implemented in the spike
(remains unverified).

Working recipe (exact):

```rust
use interprocess::os::windows::named_pipe::{pipe_mode, PipeListenerOptions, PipeMode};

let pipe_path = format!(r"\\.\pipe\rustycorder-spike-{}", std::process::id()); // MUST include \\.\pipe\
let listener = PipeListenerOptions::new()
    .path(pipe_path.as_str())          // &str / String / Path all implement ToWtf16
    .mode(PipeMode::Bytes)
    .create_send_only::<pipe_mode::Bytes>()?;   // server = send only -> PIPE_ACCESS_OUTBOUND, byte mode

// Spawn ffmpeg first (it opens the pipe as a client), then accept:
let mut child = Command::new("ffmpeg")
    .args([
        "-hide_banner", "-nostdin", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=30",
        "-f", "f32le", "-ar", "48000", "-ac", "2", "-i", &pipe_path,
        "-t", "2", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac",
        "-f", "matroska", out_mkv_path,
    ])
    .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
    .creation_flags(CREATE_NO_WINDOW.0)
    .spawn()?;

// listener.accept() blocks until ffmpeg connects. Run it on a thread + mpsc channel and poll
// child.try_wait() so an ffmpeg that dies before connecting does not hang the spike forever.
let mut stream = listener.accept()?;   // PipeStream<pipe_mode::None, pipe_mode::Bytes>: impl Write
// write 2.0 s of 440 Hz stereo f32le @ 48 kHz in 20 ms chunks (960 frames = 7 680 bytes), paced
// with thread::sleep(20 ms) per chunk: 96 000 frames = 768 000 bytes total.
stream.write_all(&chunk)?;             // synchronous; blocks under pipe backpressure
stream.flush()?;
drop(stream);                          // closes the server handle -> ffmpeg sees EOF on the PCM input
```

Observed:

* FFmpeg connected as pipe client **38.6 ms** after spawn (38–88 ms across runs). Accept thread
  finished immediately after handing out the stream.
* Wrote 768 000 bytes (96 000 frames = 2.0 s) in 2 036 ms; FFmpeg exit 0 at 2 095 ms after spawn,
  **stderr empty**, output `target\spike-pipe.mkv` = 229 771 bytes.
* `ffprobe -v error -show_entries format=duration:stream=codec_type,codec_name,channels,sample_rate,width,height -of json target\spike-pipe.mkv`:

```json
{
  "streams": [
    { "codec_name": "h264", "codec_type": "video", "width": 320, "height": 240 },
    { "codec_name": "aac", "codec_type": "audio", "sample_rate": "48000", "channels": 2 }
  ],
  "format": { "duration": "2.021000" }
}
```

Notes / pitfalls:

* `interprocess` creates the listening instance with `FILE_FLAG_OVERLAPPED |
  FILE_FLAG_FIRST_PIPE_INSTANCE | PIPE_ACCESS_OUTBOUND | PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS`;
  `accept()` handles the overlapped `ConnectNamedPipe` internally and returns a stream whose
  `Write` blocks synchronously — FFmpeg's `CreateFile`-style client open works with it.
* Leave `instance_limit` at its default (`None` → 255). The docs warn that `instance_limit = 1`
  breaks `accept()` because `accept()` creates the next instance before handing out the connected
  one (not tested).
* `listener.accept()` blocks forever if FFmpeg exits before connecting (e.g. bad args). Either run
  `accept()` on a thread with a timeout and watch `child.try_wait()`, or accept that the writer
  thread dies with the process (the spike uses the thread+channel variant).
* Dropping the stream (or the listener) closes the pipe; no explicit `DisconnectNamedPipe` needed.
  FFmpeg gets EOF and finalizes the MKV. Closing the pipe while the sink still expects data
  (`-t` not reached) yields a short audio track — in the real supervisor the writer owns EOF on
  Stop.
* Not verified: writing without real-time pacing (bulk write of all 2 s at once) and multiple
  concurrent instances; per the pipe's design both should work, but only the paced single-writer
  case was measured.
* Pipe names are per-process unique here (`rustycorder-spike-<pid>`); production uses
  `rustycorder-<session>-<src>` as specified in `docs/architecture.md`.

---

## E. Job Object with `KILL_ON_JOB_CLOSE` — PASS

> Ownership note (AGENTS.md, 2026-12-25): the Job Object wrapper belongs in `rustycorder-media`
> (`src/win/`, unsafe allowed there), while DXGI/GDI/WASAPI/pipes (A–D) belong in
> `rustycorder-capture` (`src/win/`). The primitive is identical either way.

```rust
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;

let job = unsafe { CreateJobObjectW(None, PCWSTR::null())? }; // needs Win32_Security feature!
let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() }; // no Default impl
info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
unsafe {
    SetInformationJobObject(
        job, JobObjectExtendedLimitInformation,
        &info as *const _ as *const c_void,
        size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
    )?;
}

let mut child = Command::new("ffmpeg")
    .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-re",
           "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=15",
           "-c:v", "libx264", "-preset", "ultrafast", "-f", "null", "-"])
    .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
    .creation_flags(CREATE_NO_WINDOW.0)          // 0x08000000, PROCESS_CREATION_FLAGS newtype
    .spawn()?;
let pid = child.id();
unsafe { AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()))?; } // HANDLE(RawHandle)

// Optional proof the child is in the job:
let mut list = JOBOBJECT_BASIC_PROCESS_ID_LIST::default(); // this one HAS Default
unsafe {
    QueryInformationJobObject(Some(job), JobObjectBasicProcessIdList,
        &mut list as *mut _ as *mut c_void,
        size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() as u32, None)?;
} // assigned_processes = 1, pids_in_list = 1, pid[0] = pid

unsafe { CloseHandle(job)?; }  // dropping the last job handle triggers kill-on-close
// then poll child.try_wait() every 10 ms until Some(status)
```

Observed (release run): job handle created; FFmpeg spawned (`pid=28660`, `-re` testsrc2 → null
muxer), `AssignProcessToJobObject` OK, `QueryInformationJobObject` reports
`assigned_processes=1 pids_in_list=1 pid[0]=28660`; after 400 ms the child is still alive
(`try_wait() == None`); `CloseHandle(job)` → child reaped in **10.6 ms**, `ExitStatus` is
`success=true exit_code=Some(0)`. (Earlier debug run with `ping -n 30 127.0.0.1`: same, reaped in
10.1 ms.) `Get-CimInstance Win32_Process` after the run showed no FFmpeg/`ping` child left.

Notes / pitfalls:

* **Killed children report exit code 0 / `success() == true`.** The supervisor must not treat
  "exit code 0" as "FFmpeg finished cleanly"; track the intended state (Stop/Pause requested) in
  the supervisor and only treat unexpected exits + output validity as errors. (`status.code()`
  is `Some(0)` after kill-on-close on this host.)
* `CreateJobObjectW` is `#[cfg(feature = "Win32_Security")]` gated in `windows 0.62.2` even though
  the attributes argument is `None`.
* `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` has no `Default` impl in 0.62.2 → `std::mem::zeroed()`.
* `child.as_raw_handle()` is a `RawHandle` (`*mut c_void`); wrap it as `HANDLE(raw)` for
  `AssignProcessToJobObject`. Assign after `spawn()` (FFmpeg never spawns grandchildren, so the
  tiny window before assignment is harmless; use `CREATE_SUSPENDED` only if that ever changes).
* `CloseHandle(job)` and `child.try_wait()` are both needed: closing the job kills the child;
  `try_wait()`/`wait()` releases the process handle and observes termination. In production wrap
  the job handle in a RAII type whose `Drop` closes it (kills the child on panic/early return).
* Nested jobs (the parent itself inside a job, e.g. some CI/agent hosts) worked implicitly here;
  no `JOB_OBJECT_LIMIT_BREAKAWAY_OK` was needed.

---

## F. What remains unverified / follow-ups

1. **Resampling path:** `autoconvert: true` with a device whose mix format is not 48 kHz stereo
   f32 was not exercised (this host is 48 kHz stereo f32 on both endpoints). M1-05 must still
   decide between `autoconvert` and `rubato`, and test a 44.1 kHz device.
2. **Loopback "no packets at all" behaviour:** this host delivers zero-filled packets when idle;
   the silence-injection-on-timeout path is implemented (`wait_for_event` timeout) but never
   needed to produce data here.
3. **Win32 `CreateNamedPipeW` fallback:** not needed, not implemented.
4. **Unpaced pipe writes / concurrent pipes:** only paced single-writer was measured.
5. **DXGI `(adapter, output)` → `ddagrab`/`gfxcapture` `output_idx` mapping:** not determined here
   (S1 owns it). Record the pair in the monitor model so S1's mapping stays testable.
6. **Screenshot edge cases:** cursor, layered windows, HDR/protected content, rotated displays
   (both outputs reported `IDENTITY`), negative-origin layouts (this host's virtual desktop starts
   at (0,0); the virtual-desktop capture code passes `SM_X/YVIRTUALSCREEN` as source offsets, so
   negative origins are handled by the same call but were not observed live).
7. **Mic permission / muted policy:** Windows mic privacy settings allowed capture here; a denied
   or muted endpoint returns no error in this spike's path — production should surface silent
   streams via peak/RMS.

Artifacts from the last release run (throwaway, under `target/`):
`spike-run-release.log`, `spike-run-1.log` (debug), `spike-pipe.mkv`,
`spike-shot-primary-{fast,fastest}.png`, `spike-shot-virtualdesktop-{fast,fastest}.png`.
