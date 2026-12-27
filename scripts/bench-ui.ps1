#requires -Version 5.1
<#
.SYNOPSIS
    Reusable UI performance benchmark for the RustyCorder desktop app (live mode, isolated profile).

.DESCRIPTION
    Measures a RustyCorder release executable without touching the real user profile
    (%LOCALAPPDATA%\RustyCorder, Videos\RustyCorder). Every launch gets a fresh RUSTYCORDER_DATA_DIR
    under <OutDir>\ui-data\<label>-<stamp>\... that is deleted afterwards.

    Metrics (all live mode: no RUSTYCORDER_DEMO, RUSTYCORDER_DEMO is forced to 0 for the child):
      1. Startup latency (Runs launches, fresh profile each): startup_window_ms = time from immediately
         before Start-Process -PassThru until a visible top-level window titled "RustyCorder" exists;
         startup_paint_ms = time until a PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT=2) capture is
         non-blank (>5% pixels with max(R,G,B) > 8 AND PNG encoding > 20000 bytes). One unrecorded
         warm-up launch runs first when Runs > 1 (cold first launch is recorded separately).
      2. Idle footprint (separate launch): settle for -SettleMs after first paint, then sample
         WorkingSet64, PrivateMemorySize64, PeakWorkingSet64, thread and handle counts at 1 Hz over
         -IdleSeconds; CPU from TotalProcessorTime deltas (single-core % and % of all logical cores);
         GPU from Windows perf counters (GPU Engine Utilization Percentage summed over the process's
         instances, GPU Process Memory Dedicated/Shared Usage) sampled concurrently by a background job.
      3. Navigation burst (same launch, after idle sampling): focuses the window, sends Ctrl+2/3/4/1
         via SendKeys at a fixed 120 ms cadence x -NavCycles, measures wall + process CPU delta,
         responsiveness, and verifies with PrintWindow captures that the screens differ and Home returns.
      4. Headless extras: --headless probe x3, --headless library x3 (fresh profile each), and the
         5 s lavfi record smoke directly via the CLI (scripts\bench.ps1 cannot wait for / capture stdout
         of the GUI-subsystem exe, so it is not invoked and results.csv is left untouched).

    Outputs:
      <OutDir>\<label>-bench.json          structured results (re-written for the same label)
      <OutDir>\ui-bench-<label>.json       history: appends this run to a JSON array (other labels never touched)
      <OutDir>\<label>-startup.png         first-paint capture of the first successful timed startup run
      <OutDir>\<label>-idle-home.png       settled Home capture at the start of the idle window
      <OutDir>\<label>-nav-<screen>.png    verification captures (home, library, projects, settings)
      <OutDir>\<label>-bench.log           transcript of this run

.PARAMETER Exe
    Path to the RustyCorder executable to measure (absolute, or relative to the repo root / current dir).

.PARAMETER Label
    Result label used in file names, e.g. "baseline" or "optimized". [A-Za-z0-9._-]+ only.

.PARAMETER Runs
    Timed startup launches (default 5). With Runs > 1 one unrecorded warm-up launch runs first;
    with Runs = 1 the single run is a first (cold) launch and no warm-up is done.

.PARAMETER IdleSeconds
    Length of the idle sampling window in seconds (default 10; samples at t = 0..IdleSeconds every 1 s).

.PARAMETER NavCycles
    Number of Ctrl+2, Ctrl+3, Ctrl+4, Ctrl+1 navigation cycles (default 10; 4 keys per cycle).

.PARAMETER OutDir
    Output directory (default target\bench, relative to the repo root).

.PARAMETER SettleMs
    Wait after first paint before the idle window starts (default 4000 ms).

.PARAMETER SkipNav
    Skip the navigation burst (idle launch still runs).

.PARAMETER SkipHeadless
    Skip the headless CLI extras (probe / library / lavfi).

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\bench-ui.ps1 -Exe target\bench\baseline\rustycorder-baseline.exe -Label baseline -Runs 5 -IdleSeconds 10 -NavCycles 10
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Label,
    [int]$Runs = 5,
    [int]$IdleSeconds = 10,
    [int]$NavCycles = 10,
    [string]$OutDir = 'target\bench',
    [int]$SettleMs = 4000,
    [switch]$SkipNav,
    [switch]$SkipHeadless
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$script:Schema = 'rustycorder-ui-bench/1'
$script:WindowTitle = 'RustyCorder'
$script:StartupTimeoutMs = 15000
$script:NavGapMs = 120
$script:PngBytesThreshold = 20000
$script:NonBlackThreshold = 0.05
$script:NonBlackChannelFloor = 8
$script:Root = Split-Path -Parent $PSScriptRoot
$script:LogicalCores = [Environment]::ProcessorCount
$script:OrigDataDir = [Environment]::GetEnvironmentVariable('RUSTYCORDER_DATA_DIR', 'Process')
$script:OrigDemo = [Environment]::GetEnvironmentVariable('RUSTYCORDER_DEMO', 'Process')
$script:ActiveProcess = $null
$script:StartedPids = New-Object System.Collections.Generic.List[int]
$script:UiDataBase = $null
$script:OutDirAbs = $null
$script:ExePath = $null
$script:Label = $Label
$script:Runs = $Runs
$script:IdleSeconds = $IdleSeconds
$script:NavCycles = $NavCycles
$script:SettleMs = $SettleMs
$script:SkipNav = [bool]$SkipNav
$script:SkipHeadless = [bool]$SkipHeadless
$script:LogPath = $null
$script:LogLines = New-Object System.Collections.Generic.List[string]

# ---------------------------------------------------------------------------------------------
# Generic helpers
# ---------------------------------------------------------------------------------------------

function Write-Log {
    param([string]$Message)
    $line = ('[{0}] {1}' -f (Get-Date).ToString('HH:mm:ss.fff'), $Message)
    $script:LogLines.Add($line)
    Write-Host $line
}

function Round1 { param($v) if ($null -eq $v) { return $null } return [math]::Round([double]$v, 1) }
function Round2 { param($v) if ($null -eq $v) { return $null } return [math]::Round([double]$v, 2) }
function Round3 { param($v) if ($null -eq $v) { return $null } return [math]::Round([double]$v, 3) }

function Get-Median {
    param([double[]]$Values)
    if ($null -eq $Values -or $Values.Count -eq 0) { return $null }
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    if (($n % 2) -eq 1) { return [double]$sorted[[int](($n - 1) / 2)] }
    return ([double]$sorted[$n / 2 - 1] + [double]$sorted[$n / 2]) / 2.0
}

function Get-BasicStats {
    param([double[]]$Values)
    if ($null -eq $Values -or $Values.Count -eq 0) { return $null }
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    $sum = 0.0
    foreach ($v in $Values) { $sum += [double]$v }
    return [ordered]@{
        n      = $n
        median = Round2 (Get-Median $Values)
        mean   = Round2 ($sum / $n)
        min    = Round2 $sorted[0]
        max    = Round2 $sorted[$n - 1]
    }
}

function ConvertTo-ArgToken {
    param([string]$Token)
    if ($Token -match '^[A-Za-z0-9_./:\\=+-]+$') { return $Token }
    return '"' + ($Token -replace '"', '\"') + '"'
}

function Write-Utf8NoBom {
    param([string]$Path, [string]$Text)
    $enc = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Text, $enc)
}

function Format-Duration {
    param([double]$Ms)
    if ($Ms -ge 1000) { return ('{0:F2} s' -f ($Ms / 1000.0)) }
    return ('{0:F1} ms' -f $Ms)
}

function Set-ProcessEnv {
    param([string]$Name, $Value)
    if ($null -eq $Value) {
        Remove-Item -LiteralPath ('Env:' + $Name) -ErrorAction SilentlyContinue
    } else {
        Set-Item -LiteralPath ('Env:' + $Name) -Value $Value
    }
}

# Precise wait: coarse 1 ms sleeps until <= 17 ms remain, then short spin (default timer
# resolution on Windows is 15.6 ms, so Thread.Sleep(1) alone overshoots 120 ms cadences).
function Wait-UntilMs {
    param([System.Diagnostics.Stopwatch]$Sw, [double]$TargetMs)
    while ($true) {
        $rem = $TargetMs - $Sw.Elapsed.TotalMilliseconds
        if ($rem -le 0) { break }
        if ($rem -gt 17) { [System.Threading.Thread]::Sleep(1) }
        else { [System.Threading.Thread]::SpinWait(200) }
    }
}

function Ensure-FreshDir {
    param([string]$Dir)
    if (Test-Path -LiteralPath $Dir) { Remove-Item -LiteralPath $Dir -Recurse -Force -ErrorAction SilentlyContinue }
    New-Item -ItemType Directory -Force -Path $Dir | Out-Null
}

function Remove-BenchDataDir {
    param([string]$Dir)
    if (-not (Test-Path -LiteralPath $Dir)) { return $true }
    for ($attempt = 0; $attempt -lt 6; $attempt++) {
        try {
            Remove-Item -LiteralPath $Dir -Recurse -Force -ErrorAction Stop
            if (-not (Test-Path -LiteralPath $Dir)) { return $true }
        } catch { }
        [System.Threading.Thread]::Sleep(200)
    }
    return (-not (Test-Path -LiteralPath $Dir))
}

# ---------------------------------------------------------------------------------------------
# Native helper (Add-Type): window discovery, PrintWindow capture, foreground activation, screens.
# C# 5 syntax only so Windows PowerShell 5.1 (CodeDom) and PowerShell 7 (Roslyn) both compile it.
# ---------------------------------------------------------------------------------------------

$script:NativeSource = @'
using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace RustyBench
{
    public sealed class SnapInfo
    {
        public bool PrintOk;
        public int W;
        public int H;
        public double PrintMs;
        public double ScanMs;
        public double EncodeMs;
        public int PngBytes;
        public double NonBlack;
        public double MeanLuma;
        public int MaxLuma;
    }

    public static class BenchNative
    {
        [StructLayout(LayoutKind.Sequential)]
        public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        public struct MONITORINFOEX
        {
            public int cbSize;
            public RECT rcMonitor;
            public RECT rcWork;
            public uint dwFlags;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
            public string szDevice;
        }

        public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
        public delegate bool MonitorEnumProc(IntPtr hMonitor, IntPtr hdc, ref RECT rect, IntPtr data);

        [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
        [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
        [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
        [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
        [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
        [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
        [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr hWnd, uint uCmd);
        [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
        [DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder sb, int max);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hWnd, StringBuilder sb, int max);
        [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        public struct DISPLAY_DEVICE
        {
            public int cb;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string DeviceName;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceString;
            public uint StateFlags;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceID;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceKey;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        public struct DEVMODE
        {
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
            public ushort dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra;
            public uint dmFields;
            public int dmPositionX, dmPositionY;
            public uint dmDisplayOrientation, dmDisplayFixedOutput;
            public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
            public ushort dmLogPixels;
            public uint dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency;
            public uint dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2, dmPanningWidth, dmPanningHeight;
        }

        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool EnumDisplayDevices(string device, uint devNum, ref DISPLAY_DEVICE dd, uint flags);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool EnumDisplaySettings(string deviceName, int modeNum, ref DEVMODE dm);
        [DllImport("user32.dll")] public static extern bool EnumDisplayMonitors(IntPtr hdc, IntPtr clip, MonitorEnumProc cb, IntPtr data);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool GetMonitorInfo(IntPtr hMonitor, ref MONITORINFOEX info);
        [DllImport("shcore.dll")] public static extern int GetDpiForMonitor(IntPtr hMonitor, int dpiType, out uint dpiX, out uint dpiY);
        [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
        [DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow();
        [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint idThread);

        private const uint GW_OWNER = 4;

        // Visible, unowned top-level window of <pid> whose title equals <title>.
        // Equivalent to Process.MainWindowHandle != 0 && MainWindowTitle == title, without the .NET
        // Process handle cache (which only refreshes on Process.Refresh()).
        public static IntPtr FindMainWindow(int pid, string title)
        {
            IntPtr found = IntPtr.Zero;
            EnumWindows(delegate(IntPtr h, IntPtr l)
            {
                uint wp;
                GetWindowThreadProcessId(h, out wp);
                if (wp != (uint)pid) return true;
                if (!IsWindowVisible(h)) return true;
                if (GetWindow(h, GW_OWNER) != IntPtr.Zero) return true;
                StringBuilder sb = new StringBuilder(256);
                GetWindowText(h, sb, 256);
                if (sb.ToString() == title) { found = h; return false; }
                return true;
            }, IntPtr.Zero);
            return found;
        }

        public static string[] ListWindows(int pid)
        {
            string[] found = new string[128];
            int count = 0;
            EnumWindows(delegate(IntPtr h, IntPtr l)
            {
                uint wp;
                GetWindowThreadProcessId(h, out wp);
                if (wp != (uint)pid) return true;
                if (count >= found.Length) return true;
                StringBuilder sb = new StringBuilder(256);
                GetWindowText(h, sb, 256);
                StringBuilder cb = new StringBuilder(256);
                GetClassName(h, cb, 256);
                RECT r;
                GetWindowRect(h, out r);
                found[count++] = string.Format("hwnd=0x{0:X} visible={1} owner={2} title='{3}' class='{4}' rect={5},{6},{7},{8}",
                    h.ToInt64(), IsWindowVisible(h), GetWindow(h, GW_OWNER).ToInt64(), sb.ToString(), cb.ToString(),
                    r.Left, r.Top, r.Right - r.Left, r.Bottom - r.Top);
                return true;
            }, IntPtr.Zero);
            string[] result = new string[count];
            Array.Copy(found, result, count);
            return result;
        }

        public static int ForegroundPid()
        {
            uint pid;
            GetWindowThreadProcessId(GetForegroundWindow(), out pid);
            return (int)pid;
        }

        public static bool IsForeground(IntPtr hwnd)
        {
            return hwnd != IntPtr.Zero && GetForegroundWindow() == hwnd;
        }

        // AttachThreadInput-based activation: works when the calling process does not own the
        // foreground (WScript.Shell.AppActivate may report success without changing GetForegroundWindow).
        public static bool ForceForeground(IntPtr hwnd)
        {
            uint fgPid;
            uint fgThread = GetWindowThreadProcessId(GetForegroundWindow(), out fgPid);
            uint tPid;
            uint tThread = GetWindowThreadProcessId(hwnd, out tPid);
            uint cur = GetCurrentThreadId();
            bool a1 = AttachThreadInput(cur, fgThread, true);
            bool a2 = AttachThreadInput(cur, tThread, true);
            bool ok = SetForegroundWindow(hwnd);
            BringWindowToTop(hwnd);
            if (a2) AttachThreadInput(cur, tThread, false);
            if (a1) AttachThreadInput(cur, fgThread, false);
            return ok;
        }

        public static void TapAlt()
        {
            keybd_event(0x12, 0, 0, UIntPtr.Zero);
            keybd_event(0x12, 0, 2, UIntPtr.Zero);
        }

        public static void RestoreWindow(IntPtr hwnd) { ShowWindow(hwnd, 9); }

        public static string GetKeyboardLayoutHex()
        {
            try { return string.Format("0x{0:X8}", GetKeyboardLayout(0).ToInt64() & 0xFFFFFFFFL); }
            catch { return ""; }
        }

        // Active displays with their physical desktop mode (EnumDisplaySettings is not DPI-virtualized;
        // EnumDisplayMonitors in a system-DPI-aware process over-reports mixed-DPI secondary monitors).
        public static string[] GetScreens()
        {
            string[] found = new string[16];
            int count = 0;
            try
            {
                for (uint i = 0; i < 16; i++)
                {
                    DISPLAY_DEVICE dd = new DISPLAY_DEVICE();
                    dd.cb = Marshal.SizeOf(typeof(DISPLAY_DEVICE));
                    if (!EnumDisplayDevices(null, i, ref dd, 0)) break;
                    if ((dd.StateFlags & 1) == 0) continue;
                    DEVMODE dm = new DEVMODE();
                    dm.dmSize = (ushort)Marshal.SizeOf(typeof(DEVMODE));
                    bool ok = EnumDisplaySettings(dd.DeviceName, -1, ref dm);
                    if (ok)
                    {
                        found[count++] = string.Format("{0} {1}x{2} at ({3},{4}) {5}Hz {6}bpp primary={7}",
                            dd.DeviceName, dm.dmPelsWidth, dm.dmPelsHeight, dm.dmPositionX, dm.dmPositionY,
                            dm.dmDisplayFrequency, dm.dmBitsPerPel, (dd.StateFlags & 4) != 0);
                    }
                    else
                    {
                        found[count++] = string.Format("{0} (mode unavailable) primary={1}", dd.DeviceName, (dd.StateFlags & 4) != 0);
                    }
                }
            }
            catch { }
            string[] result = new string[count];
            Array.Copy(found, result, count);
            return result;
        }

        private static void Analyze(Bitmap bmp, out double nonBlack, out double meanLuma, out int maxLuma)
        {
            int w = bmp.Width, h = bmp.Height;
            BitmapData data = bmp.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            try
            {
                int stride = data.Stride;
                byte[] buf = new byte[stride * h];
                Marshal.Copy(data.Scan0, buf, 0, buf.Length);
                long countNonBlack = 0;
                double sum = 0;
                int mxLuma = 0;
                for (int y = 0; y < h; y++)
                {
                    int row = y * stride;
                    for (int x = 0; x < w; x++)
                    {
                        int b = buf[row + x * 4];
                        int g = buf[row + x * 4 + 1];
                        int r = buf[row + x * 4 + 2];
                        int mx = Math.Max(r, Math.Max(g, b));
                        if (mx > 8) countNonBlack++;
                        int l = (r * 299 + g * 587 + b * 114) / 1000;
                        sum += l;
                        if (l > mxLuma) mxLuma = l;
                    }
                }
                nonBlack = (double)countNonBlack / ((double)w * h);
                meanLuma = sum / ((double)w * h);
                maxLuma = mxLuma;
            }
            finally { bmp.UnlockBits(data); }
        }

        private static SnapInfo CaptureCore(IntPtr hwnd, bool encode, string savePath)
        {
            SnapInfo s = new SnapInfo();
            RECT r;
            if (hwnd == IntPtr.Zero || !GetWindowRect(hwnd, out r)) return s;
            int w = r.Right - r.Left;
            int h = r.Bottom - r.Top;
            s.W = w; s.H = h;
            if (w <= 0 || h <= 0 || w > 8000 || h > 8000) return s;
            Stopwatch sw = Stopwatch.StartNew();
            using (Bitmap bmp = new Bitmap(w, h, PixelFormat.Format32bppArgb))
            {
                bool ok;
                using (Graphics g = Graphics.FromImage(bmp))
                {
                    IntPtr hdc = g.GetHdc();
                    try { ok = PrintWindow(hwnd, hdc, 2); }
                    finally { g.ReleaseHdc(hdc); }
                }
                s.PrintOk = ok;
                s.PrintMs = sw.Elapsed.TotalMilliseconds;
                sw.Restart();
                double nb, mean; int maxL;
                Analyze(bmp, out nb, out mean, out maxL);
                s.NonBlack = nb; s.MeanLuma = mean; s.MaxLuma = maxL;
                s.ScanMs = sw.Elapsed.TotalMilliseconds;
                sw.Restart();
                if (encode)
                {
                    using (MemoryStream ms = new MemoryStream())
                    {
                        bmp.Save(ms, ImageFormat.Png);
                        s.PngBytes = (int)ms.Length;
                        if (savePath != null && savePath.Length > 0) File.WriteAllBytes(savePath, ms.ToArray());
                    }
                    s.EncodeMs = sw.Elapsed.TotalMilliseconds;
                }
            }
            return s;
        }

        // PrintWindow + pixel scan only (~20-25 ms): used for ~20 ms paint polling.
        public static SnapInfo CaptureFast(IntPtr hwnd) { return CaptureCore(hwnd, false, null); }
        // PrintWindow + scan + PNG encode in memory (adds ~25-40 ms): used to confirm/validate paint.
        public static SnapInfo CapturePng(IntPtr hwnd) { return CaptureCore(hwnd, true, null); }
        public static SnapInfo CapturePngTo(IntPtr hwnd, string path) { return CaptureCore(hwnd, true, path); }

        // JIT/GDI+ warm-up for the measuring process (never touches the app) plus a blank-frame self-test.
        public static string SelfTestAndWarmup()
        {
            string result;
            using (Bitmap black = new Bitmap(320, 180, PixelFormat.Format32bppArgb))
            using (Bitmap themed = new Bitmap(320, 180, PixelFormat.Format32bppArgb))
            {
                using (Graphics g = Graphics.FromImage(themed))
                {
                    g.Clear(Color.FromArgb(255, 14, 16, 20));
                    g.FillRectangle(Brushes.White, 10, 10, 60, 24);
                }
                double nb1, mean1; int max1; int png1;
                Analyze(black, out nb1, out mean1, out max1);
                using (MemoryStream ms = new MemoryStream()) { black.Save(ms, ImageFormat.Png); png1 = (int)ms.Length; }
                double nb2, mean2; int max2; int png2;
                Analyze(themed, out nb2, out mean2, out max2);
                using (MemoryStream ms = new MemoryStream()) { themed.Save(ms, ImageFormat.Png); png2 = (int)ms.Length; }
                bool blank1 = !(png1 > 20000 && nb1 > 0.05);
                bool blank2 = !(png2 > 20000 && nb2 > 0.05);
                result = string.Format("black: png={0} nonBlack={1:F4} detectedBlank={2}; themed: png={3} nonBlack={4:F4} detectedBlank={5}",
                    png1, nb1, blank1, png2, nb2, blank2);
            }
            // Warm the real PrintWindow path on the console window if there is one.
            try
            {
                IntPtr c = GetConsoleWindow();
                if (c != IntPtr.Zero) CaptureFast(c);
            }
            catch { }
            return result;
        }
    }
}
'@

function Initialize-NativeHelper {
    Add-Type -AssemblyName System.Drawing
    Add-Type -AssemblyName System.Windows.Forms
    $already = $null
    try { $already = [RustyBench.BenchNative] } catch { $already = $null }
    if ($null -ne $already) { return }
    if ($PSVersionTable.PSEdition -eq 'Core') {
        $refs = New-Object System.Collections.Generic.List[string]
        $bmpAsm = [System.Drawing.Bitmap].Assembly
        $refs.Add($bmpAsm.Location)
        foreach ($an in $bmpAsm.GetReferencedAssemblies()) {
            try {
                $loaded = [Reflection.Assembly]::Load($an)
                if ($loaded.Location) { $refs.Add($loaded.Location) }
            } catch { }
        }
        $refs = @($refs | Select-Object -Unique)
        Add-Type -TypeDefinition $script:NativeSource -ReferencedAssemblies $refs -ErrorAction Stop
    } else {
        Add-Type -TypeDefinition $script:NativeSource -ReferencedAssemblies 'System.Drawing' -ErrorAction Stop
    }
    [void][RustyBench.BenchNative]::SetProcessDPIAware()
}

# ---------------------------------------------------------------------------------------------
# Process / launch helpers
# ---------------------------------------------------------------------------------------------

function Start-BenchApp {
    param([string]$DataDir)
    Set-ProcessEnv 'RUSTYCORDER_DATA_DIR' $DataDir
    Set-ProcessEnv 'RUSTYCORDER_DEMO' '0'
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        $p = Start-Process -FilePath $script:ExePath -WorkingDirectory $script:Root -PassThru
    } finally {
        Set-ProcessEnv 'RUSTYCORDER_DATA_DIR' $script:OrigDataDir
        Set-ProcessEnv 'RUSTYCORDER_DEMO' $script:OrigDemo
    }
    $script:ActiveProcess = $p
    $script:StartedPids.Add([int]$p.Id)
    return [pscustomobject]@{ Process = $p; Sw = $sw }
}

function Stop-BenchProcess {
    param($Process)
    if ($null -eq $Process) { return @{ method = 'none'; exited = $true } }
    try {
        $Process.Refresh()
        if ($Process.HasExited) { return @{ method = 'already-exited'; exited = $true } }
        $closed = $false
        try { $closed = $Process.CloseMainWindow() } catch { $closed = $false }
        if ($closed) {
            if ($Process.WaitForExit(4000)) { return @{ method = 'CloseMainWindow'; exited = $true } }
        } else {
            if ($Process.WaitForExit(200)) { return @{ method = 'exited-on-its-own'; exited = $true } }
        }
        try { $Process.Kill() } catch { }
        [void]$Process.WaitForExit(3000)
        $Process.Refresh()
        return @{ method = 'Kill'; exited = [bool]$Process.HasExited }
    } catch {
        try {
            if (-not $Process.HasExited) { $Process.Kill(); [void]$Process.WaitForExit(3000) }
            $Process.Refresh()
            return @{ method = 'Kill(fallback)'; exited = [bool]$Process.HasExited }
        } catch {
            return @{ method = 'failed'; exited = $false }
        }
    }
}

# Wait for the app window. Returns @{ Hwnd; WindowMs; Polls; Exited }.
function Wait-MainWindow {
    param($Process, [System.Diagnostics.Stopwatch]$Sw)
    $hwnd = [IntPtr]::Zero
    $polls = 0
    $exited = $false
    while ($Sw.Elapsed.TotalMilliseconds -lt $script:StartupTimeoutMs) {
        try { if ($Process.HasExited) { $exited = $true; break } } catch { }
        $polls++
        $hwnd = [RustyBench.BenchNative]::FindMainWindow($Process.Id, $script:WindowTitle)
        if ($hwnd -ne [IntPtr]::Zero) { break }
        if (($polls % 16) -eq 0) { [System.Threading.Thread]::Sleep(0) } else { [System.Threading.Thread]::SpinWait(256) }
    }
    return @{
        Hwnd     = $hwnd
        WindowMs = $(if ($hwnd -ne [IntPtr]::Zero) { $Sw.Elapsed.TotalMilliseconds } else { $null })
        Polls    = $polls
        Exited   = $exited
    }
}

# Poll PrintWindow captures until non-blank. Returns $null on timeout.
# Paint time is stamped at the completion of the raw capture that first passes the non-black test;
# the PNG encode of that same frame then confirms the > 20000 byte criterion.
function Wait-FirstPaint {
    param($Process, [IntPtr]$Hwnd, [System.Diagnostics.Stopwatch]$Sw, [string]$PngPath)
    $polls = 0
    $lastNonBlack = 0.0
    while ($Sw.Elapsed.TotalMilliseconds -lt $script:StartupTimeoutMs) {
        try { if ($Process.HasExited) { break } } catch { }
        $polls++
        $fast = [RustyBench.BenchNative]::CaptureFast($Hwnd)
        $now = $Sw.Elapsed.TotalMilliseconds
        if ($fast.W -le 0) { [System.Threading.Thread]::Sleep(5); continue }
        $lastNonBlack = $fast.NonBlack
        if ($fast.NonBlack -gt $script:NonBlackThreshold) {
            if ($PngPath) { $png = [RustyBench.BenchNative]::CapturePngTo($Hwnd, $PngPath) }
            else { $png = [RustyBench.BenchNative]::CapturePng($Hwnd) }
            if ($png.PngBytes -gt $script:PngBytesThreshold) {
                return @{ PaintMs = $now; Polls = $polls; Snap = $png }
            }
        }
    }
    return $null
}

# ---------------------------------------------------------------------------------------------
# Startup latency runs
# ---------------------------------------------------------------------------------------------

function Invoke-StartupRun {
    param([string]$Tag, [int]$RunIndex, [bool]$SavePng, [int]$HoldMs = 0)
    $dataDir = Join-Path $script:UiDataBase $Tag
    Ensure-FreshDir $dataDir
    $record = [ordered]@{
        tag = $Tag; run = $RunIndex; ok = $false; error = $null
        startup_window_ms = $null; startup_paint_ms = $null; launch_return_ms = $null
        window_polls = 0; paint_polls = 0; window_w = $null; window_h = $null
        first_nonblank = $null; png_target = $null; png_saved = $false
        close_method = $null; exit_ok = $false; data_dir_removed = $false
        hold_ws_mb = $null; hold_private_mb = $null; hold_cpu_ms = $null
    }
    $launch = $null
    try {
        $launch = Start-BenchApp -DataDir $dataDir
        $p = $launch.Process
        $sw = $launch.Sw
        $record.launch_return_ms = Round2 $sw.Elapsed.TotalMilliseconds
        $win = Wait-MainWindow -Process $p -Sw $sw
        $record.window_polls = $win.Polls
        if ($win.Hwnd -eq [IntPtr]::Zero) {
            if ($win.Exited) {
                $code = 'unknown'
                try { $p.Refresh(); $code = $p.ExitCode } catch { }
                $record.error = "process exited before creating window (exit code $code)"
            } else {
                $record.error = "timeout waiting for visible window titled '$($script:WindowTitle)'"
            }
            return $record
        }
        $record.startup_window_ms = Round2 $win.WindowMs
        $pngPath = $null
        if ($SavePng) { $pngPath = Join-Path $script:OutDirAbs ("{0}-startup.png" -f $script:Label) }
        $paint = Wait-FirstPaint -Process $p -Hwnd $win.Hwnd -Sw $sw -PngPath $pngPath
        if ($null -eq $paint) {
            if ($p.HasExited) { $record.error = 'process exited before first paint' }
            else { $record.error = 'timeout waiting for a non-blank PrintWindow capture' }
            return $record
        }
        $snap = $paint.Snap
        $record.startup_paint_ms = Round2 $paint.PaintMs
        $record.paint_polls = $paint.Polls
        $record.window_w = $snap.W
        $record.window_h = $snap.H
        $record.first_nonblank = [ordered]@{
            print_ok = [bool]$snap.PrintOk
            non_black_fraction = Round3 $snap.NonBlack
            mean_luma = Round2 $snap.MeanLuma
            max_luma = [int]$snap.MaxLuma
            png_bytes = [int]$snap.PngBytes
            print_ms = Round2 $snap.PrintMs
            scan_ms = Round2 $snap.ScanMs
            encode_ms = Round2 $snap.EncodeMs
        }
        if ($pngPath) {
            $record.png_target = $pngPath
            $record.png_saved = (Test-Path -LiteralPath $pngPath)
        }
        $record.ok = $true
        if ($HoldMs -gt 0) {
            [System.Threading.Thread]::Sleep($HoldMs)
            $p.Refresh()
            $record.hold_ws_mb = Round2 ($p.WorkingSet64 / 1MB)
            $record.hold_private_mb = Round2 ($p.PrivateMemorySize64 / 1MB)
            $record.hold_cpu_ms = Round2 $p.TotalProcessorTime.TotalMilliseconds
        }
        return $record
    } catch {
        $record.error = $_.Exception.Message
        return $record
    } finally {
        if ($launch -and $launch.Process) {
            $close = Stop-BenchProcess $launch.Process
            $record.close_method = $close.method
            $record.exit_ok = [bool]$close.exited
            $script:ActiveProcess = $null
        }
        $record.data_dir_removed = Remove-BenchDataDir $dataDir
    }
}

# ---------------------------------------------------------------------------------------------
# GPU counters (two bounded background jobs: utilization and process memory)
# ---------------------------------------------------------------------------------------------

$script:GpuJobScript = {
    param([int]$ProcId, [int]$WindowSeconds, [string]$GoEventName, [string]$Mode)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $res = [ordered]@{
        mode = $Mode; ok = $false; reason = ''; util_paths = 0; mem_paths = 0
        util_samples = @(); mem_samples = @(); elapsed_ms = 0; go_waited_ms = $null
        started_at = (Get-Date).ToString('HH:mm:ss.fff')
    }
    $evt = $null
    try {
        $pattern = 'pid_' + $ProcId + '_'
        if ($Mode -eq 'util') {
            if ($GoEventName) {
                try { $evt = [System.Threading.EventWaitHandle]::OpenExisting($GoEventName) } catch { $evt = $null }
            }
            $paths = @()
            try {
                $set = Get-Counter -ListSet 'GPU Engine' -ErrorAction Stop
                $paths = @($set.PathsWithInstances | Where-Object { $_ -like "*$pattern*" -and $_ -like '*Utilization Percentage*' })
                $res.util_paths = $paths.Count
            } catch {
                $res.reason = 'GPU Engine list: ' + $_.Exception.Message
            }
            # Block until the main script signals the idle-window start so the 1 s samples line up with it.
            if ($null -ne $evt) {
                $w0 = $sw.Elapsed.TotalMilliseconds
                [void]$evt.WaitOne(30000)
                $res.go_waited_ms = [int][math]::Round($sw.Elapsed.TotalMilliseconds - $w0)
                try { $evt.Dispose() } catch { }
                $evt = $null
            }
            $goLocal = Get-Date
            if ($paths.Count -gt 0) {
                try {
                    $samples = @(Get-Counter -Counter $paths -SampleInterval 1 -MaxSamples $WindowSeconds -ErrorAction Stop)
                    $list = @()
                    foreach ($s in $samples) {
                        $sum = 0.0
                        $n = 0
                        foreach ($cs in @($s.CounterSamples)) {
                            if ($cs.Status -eq 0) { $sum += [double]$cs.CookedValue; $n++ }
                        }
                        $list += [ordered]@{
                            t_ms = [int][math]::Round(($s.Timestamp - $goLocal).TotalMilliseconds)
                            at = $s.Timestamp.ToString('HH:mm:ss.fff')
                            sum_pct = [math]::Round($sum, 4)
                            n = $n
                        }
                    }
                    $res.util_samples = $list
                } catch {
                    if (-not $res.reason) { $res.reason = 'GPU Engine sample: ' + $_.Exception.Message }
                }
            } elseif (-not $res.reason) {
                $res.reason = 'no GPU Engine instances for the process'
            }
            $res.ok = (@($res.util_samples).Count -gt 0)
        } else {
            try {
                $set2 = Get-Counter -ListSet 'GPU Process Memory' -ErrorAction Stop
                $all = @($set2.PathsWithInstances | Where-Object { $_ -like "*$pattern*" })
                $ded = @($all | Where-Object { $_ -like '*Dedicated Usage*' })
                $sha = @($all | Where-Object { $_ -like '*Shared Usage*' })
                $res.mem_paths = $ded.Count + $sha.Count
                if (($ded.Count + $sha.Count) -gt 0) {
                    $both = @($ded + $sha)
                    $memStart = Get-Date
                    $samples2 = @(Get-Counter -Counter $both -SampleInterval 1 -MaxSamples 2 -ErrorAction Stop)
                    $mems = @()
                    foreach ($s in $samples2) {
                        $d = 0.0; $sh = 0.0; $dn = 0; $sn = 0
                        foreach ($cs in @($s.CounterSamples)) {
                            if ($cs.Status -ne 0) { continue }
                            if ($cs.Path -like '*dedicated usage*') { $d += [double]$cs.CookedValue; $dn++ }
                            else { $sh += [double]$cs.CookedValue; $sn++ }
                        }
                        $mems += [ordered]@{
                            t_ms = [int][math]::Round(($s.Timestamp - $memStart).TotalMilliseconds)
                            at = $s.Timestamp.ToString('HH:mm:ss.fff')
                            dedicated_mb = [math]::Round($d / 1MB, 3)
                            shared_mb = [math]::Round($sh / 1MB, 3)
                            dedicated_n = $dn
                            shared_n = $sn
                        }
                    }
                    $res.mem_samples = $mems
                } else {
                    $res.reason = 'no GPU Process Memory instances for the process'
                }
            } catch {
                $res.reason = 'GPU Process Memory: ' + $_.Exception.Message
            }
            $res.ok = (@($res.mem_samples).Count -gt 0)
        }
        if ($res.ok) { $res.reason = '' }
        elseif (-not $res.reason) { $res.reason = 'no samples' }
    } catch {
        $res.reason = $_.Exception.Message
    } finally {
        if ($null -ne $evt) { try { $evt.Dispose() } catch { } }
    }
    $res.elapsed_ms = [int][math]::Round($sw.Elapsed.TotalMilliseconds)
    return ($res | ConvertTo-Json -Depth 6 -Compress)
}

function Start-GpuJob {
    param([int]$ProcId, [int]$WindowSeconds, [string]$GoEventName, [string]$Mode)
    try {
        $name = ''
        if ($GoEventName) { $name = $GoEventName }
        return Start-Job -ScriptBlock $script:GpuJobScript -ArgumentList @($ProcId, $WindowSeconds, $name, $Mode)
    } catch {
        Write-Log ("GPU background job ({0}) could not start: {1}" -f $Mode, $_.Exception.Message)
        return $null
    }
}

function Receive-GpuJob {
    param($Job, [int]$TimeoutSec)
    if ($null -eq $Job) { return $null }
    $raw = $null
    try {
        [void](Wait-Job -Job $Job -Timeout $TimeoutSec)
        if ($Job.State -eq 'Completed') {
            $outs = @(Receive-Job -Job $Job -ErrorAction SilentlyContinue)
            $raw = @($outs | Where-Object { $_ -is [string] } | Select-Object -Last 1)
            if ($raw.Count -gt 0) { $raw = [string]$raw[0] } else { $raw = $null }
        } else {
            try { Stop-Job -Job $Job -ErrorAction SilentlyContinue } catch { }
            $raw = $null
        }
    } catch {
        $raw = $null
    } finally {
        try { Remove-Job -Job $Job -Force -ErrorAction SilentlyContinue } catch { }
    }
    return $raw
}

function Convert-GpuResult {
    param($UtilRawJson, $MemRawJson, [double]$IdleWindowMs)
    $detail = [ordered]@{
        available = $false
        status = 'unavailable (no result)'
        reason = 'no result'
        util_pct_avg = $null
        util_pct_max = $null
        util_samples_in_window = 0
        util_sample_count = 0
        util_pct_avg_all = $null
        util_pct_max_all = $null
        util_paths = 0
        mem_paths = 0
        dedicated_mb = $null
        dedicated_mb_max = $null
        shared_mb = $null
        shared_mb_max = $null
        util_samples = @()
        mem_samples = @()
        util_job_elapsed_ms = $null
        mem_job_elapsed_ms = $null
        go_signal_used = $false
        go_waited_ms = $null
        timing = 'util t_ms is relative to the idle-window start (go event), so samples land at ~1..IdleSeconds s; memory samples are taken during the settle wait (before the idle window, no navigation yet) and their t_ms is relative to the memory job start'
    }
    $uj = $null
    if ($UtilRawJson) { try { $uj = $UtilRawJson | ConvertFrom-Json } catch { $uj = $null } }
    $mj = $null
    if ($MemRawJson) { try { $mj = $MemRawJson | ConvertFrom-Json } catch { $mj = $null } }

    if ($null -ne $mj) {
        $detail.mem_paths = [int]$mj.mem_paths
        $detail.mem_job_elapsed_ms = [int]$mj.elapsed_ms
        $mem = @($mj.mem_samples | Where-Object { $null -ne $_ })
        $memRel = @()
        foreach ($m in $mem) {
            $memRel += [ordered]@{
                t_ms = [int]$m.t_ms
                at = [string]$m.at
                dedicated_mb = [double]$m.dedicated_mb
                shared_mb = [double]$m.shared_mb
                dedicated_n = [int]$m.dedicated_n
                shared_n = [int]$m.shared_n
            }
        }
        $detail.mem_samples = $memRel
        if ($memRel.Count -gt 0) {
            $ded = @($memRel | ForEach-Object { [double]$_.dedicated_mb })
            $sha = @($memRel | ForEach-Object { [double]$_.shared_mb })
            $detail.dedicated_mb = Round2 (Get-Median $ded)
            $detail.dedicated_mb_max = Round2 (($ded | Measure-Object -Maximum).Maximum)
            $detail.shared_mb = Round2 (Get-Median $sha)
            $detail.shared_mb_max = Round2 (($sha | Measure-Object -Maximum).Maximum)
        }
    }

    if ($null -eq $uj) {
        $detail.reason = 'GPU utilization job produced no output (timeout, job failure or unavailable counters)'
        if ($null -ne $mj -and $mj.reason -and -not $mj.ok) { $detail.reason += '; memory: ' + [string]$mj.reason }
        $detail.status = 'unavailable (' + (($detail.reason -replace '\s+', ' ').Trim()) + ')'
        return $detail
    }
    $detail.util_paths = [int]$uj.util_paths
    $detail.util_job_elapsed_ms = [int]$uj.elapsed_ms
    if ($null -ne $uj.go_waited_ms) {
        $detail.go_waited_ms = [int]$uj.go_waited_ms
        $detail.go_signal_used = $true
    }
    $util = @($uj.util_samples | Where-Object { $null -ne $_ })
    $utilRel = @()
    foreach ($u in $util) {
        $utilRel += [ordered]@{
            t_ms = [int]$u.t_ms
            at = [string]$u.at
            sum_pct = [double]$u.sum_pct
            n = [int]$u.n
            in_idle_window = ([double]$u.t_ms -le ($IdleWindowMs + 5.0))
        }
    }
    $detail.util_samples = $utilRel
    $detail.util_sample_count = $utilRel.Count
    if ($utilRel.Count -gt 0) {
        $detail.available = $true
        $allSums = @($utilRel | ForEach-Object { [double]$_.sum_pct })
        $detail.util_pct_avg_all = Round3 (($allSums | Measure-Object -Average).Average)
        $detail.util_pct_max_all = Round3 (($allSums | Measure-Object -Maximum).Maximum)
        $inWin = @($utilRel | Where-Object { $_.in_idle_window })
        $detail.util_samples_in_window = $inWin.Count
        if ($inWin.Count -gt 0) {
            $sums = @($inWin | ForEach-Object { [double]$_.sum_pct })
            $detail.util_pct_avg = Round3 (($sums | Measure-Object -Average).Average)
            $detail.util_pct_max = Round3 (($sums | Measure-Object -Maximum).Maximum)
        } else {
            $detail.util_pct_avg = $detail.util_pct_avg_all
            $detail.util_pct_max = $detail.util_pct_max_all
        }
        $detail.status = 'available'
        $detail.reason = ''
    } else {
        $reason = ''
        if ($uj.reason) { $reason = [string]$uj.reason }
        if (-not $reason) { $reason = 'no matching GPU Engine instances' }
        $reason = (($reason -replace '\s+', ' ').Trim())
        if ($reason.Length -gt 160) { $reason = $reason.Substring(0, 160) + '...' }
        $detail.reason = $reason
        $detail.status = 'unavailable (' + $reason + ')'
    }
    return $detail
}

# ---------------------------------------------------------------------------------------------
# ---------------------------------------------------------------------------------------------
# Focus + navigation burst
# ---------------------------------------------------------------------------------------------

function Get-AppFocus {
    param($Process, [IntPtr]$Hwnd)
    $attempts = New-Object System.Collections.Generic.List[string]
    $shell = $null
    try { $shell = New-Object -ComObject WScript.Shell } catch { $shell = $null }
    if ($null -ne $shell) {
        $activated = $false
        try { $activated = [bool]$shell.AppActivate([int]$Process.Id) } catch { $activated = $false }
        [System.Threading.Thread]::Sleep(160)
        $attempts.Add("AppActivate(pid)=$activated")
        if ([RustyBench.BenchNative]::IsForeground($Hwnd)) {
            return @{ focused = $true; method = 'AppActivate(pid)'; attempts = $attempts.ToArray(); foreground_pid = [RustyBench.BenchNative]::ForegroundPid() }
        }
    }
    try { [void][RustyBench.BenchNative]::ForceForeground($Hwnd) } catch { }
    [System.Threading.Thread]::Sleep(160)
    $attempts.Add('SetForegroundWindow+AttachThreadInput')
    if ([RustyBench.BenchNative]::IsForeground($Hwnd)) {
        return @{ focused = $true; method = 'SetForegroundWindow+AttachThreadInput'; attempts = $attempts.ToArray(); foreground_pid = [RustyBench.BenchNative]::ForegroundPid() }
    }
    try {
        [RustyBench.BenchNative]::TapAlt()
        [System.Threading.Thread]::Sleep(60)
        [void][RustyBench.BenchNative]::SetForegroundWindow($Hwnd)
    } catch { }
    [System.Threading.Thread]::Sleep(160)
    $attempts.Add('AltTap+SetForegroundWindow')
    if ([RustyBench.BenchNative]::IsForeground($Hwnd)) {
        return @{ focused = $true; method = 'AltTap+SetForegroundWindow'; attempts = $attempts.ToArray(); foreground_pid = [RustyBench.BenchNative]::ForegroundPid() }
    }
    try {
        [RustyBench.BenchNative]::RestoreWindow($Hwnd)
        [void][RustyBench.BenchNative]::ForceForeground($Hwnd)
    } catch { }
    [System.Threading.Thread]::Sleep(160)
    $attempts.Add('ShowWindow(SW_RESTORE)+ForceForeground')
    if ([RustyBench.BenchNative]::IsForeground($Hwnd)) {
        return @{ focused = $true; method = 'ShowWindow(SW_RESTORE)+ForceForeground'; attempts = $attempts.ToArray(); foreground_pid = [RustyBench.BenchNative]::ForegroundPid() }
    }
    return @{ focused = $false; method = $null; attempts = $attempts.ToArray(); foreground_pid = [RustyBench.BenchNative]::ForegroundPid() }
}

function Get-FileMd5 {
    param([string]$Path)
    return (Get-FileHash -Algorithm MD5 -LiteralPath $Path).Hash
}

function Invoke-NavBurst {
    param($Process, [IntPtr]$Hwnd, $Focus)
    $gap = [double]$script:NavGapMs
    $cycles = $script:NavCycles
    $keys = @('2', '3', '4', '1')
    $nav = [ordered]@{
        status = 'ok'
        focus_method = $Focus.method
        focus_attempts = $Focus.attempts
        keys = 'Ctrl+2, Ctrl+3, Ctrl+4, Ctrl+1'
        gap_ms = $script:NavGapMs
        cycles = $cycles
        keys_sent = $cycles * 4
        burst_attempts = 0
        refocus_count = 0
        wall_ms = $null
        wall_ms_per_cycle = $null
        cpu_ms = $null
        cpu_ms_per_cycle = $null
        responding = $null
        title_after = $null
        foreground_ok_after = $null
        idle_home_md5 = $null
        after_burst_md5 = $null
        verification_refocus_count = 0
        verification = [ordered]@{
            method = 'walk ^1 (home ref), ^2, ^3, ^4, ^1 (home final) with 400 ms settle + PrintWindow capture each; separate from the timed burst'
            screens_distinct = $null
            returns_home = $null
            foreground_ok = $null
            md5 = [ordered]@{}
            png = [ordered]@{}
        }
        error = $null
    }
    $p = $Process
    $tmpBefore = Join-Path $script:UiDataBase 'nav-idle-home.png'
    $tmpAfter = Join-Path $script:UiDataBase 'nav-after-burst.png'
    $tmpFinalHome = Join-Path $script:UiDataBase 'nav-home-final.png'
    # External windows can steal the foreground mid-run (observed: the OpenCode host window).
    # Re-activate the app and report whether it is foreground again.
    $refocus = {
        try { [void][RustyBench.BenchNative]::ForceForeground($Hwnd) } catch { }
        [System.Threading.Thread]::Sleep(80)
        return [RustyBench.BenchNative]::IsForeground($Hwnd)
    }
    try {
        # --- timed burst (retried once if the foreground could not be held for a whole burst)
        $accepted = $false
        for ($attempt = 1; $attempt -le 2 -and -not $accepted; $attempt++) {
            $nav.burst_attempts = $attempt
            $nav.refocus_count = 0
            if (-not [RustyBench.BenchNative]::IsForeground($Hwnd)) { [void](& $refocus) }
            if (-not [RustyBench.BenchNative]::IsForeground($Hwnd)) { continue }
            if ($attempt -eq 1) {
                $pre = [RustyBench.BenchNative]::CapturePngTo($Hwnd, $tmpBefore)
                if ($pre.W -gt 0) { $nav.idle_home_md5 = Get-FileMd5 $tmpBefore }
            }
            $p.Refresh()
            $cpu0 = $p.TotalProcessorTime.TotalMilliseconds
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            $due = 0.0
            $aborted = $false
            for ($c = 0; $c -lt $cycles -and -not $aborted; $c++) {
                foreach ($k in $keys) {
                    if (-not [RustyBench.BenchNative]::IsForeground($Hwnd)) {
                        if (& $refocus) { $nav.refocus_count = [int]$nav.refocus_count + 1 }
                        else { $aborted = $true; break }
                    }
                    [System.Windows.Forms.SendKeys]::SendWait("^$k")
                    $due += $gap
                    Wait-UntilMs -Sw $sw -TargetMs $due
                }
            }
            $sw.Stop()
            $p.Refresh()
            $cpu1 = $p.TotalProcessorTime.TotalMilliseconds
            if (-not $aborted -and -not [RustyBench.BenchNative]::IsForeground($Hwnd)) {
                if (& $refocus) { $nav.refocus_count = [int]$nav.refocus_count + 1 } else { $aborted = $true }
            }
            if ($aborted -or -not [RustyBench.BenchNative]::IsForeground($Hwnd)) {
                $nav.error = 'foreground was lost during the burst'
                [System.Threading.Thread]::Sleep(300)
                continue
            }
            $nav.error = $null
            $nav.wall_ms = Round2 $sw.Elapsed.TotalMilliseconds
            $nav.wall_ms_per_cycle = Round2 ($nav.wall_ms / $cycles)
            $nav.cpu_ms = Round2 ($cpu1 - $cpu0)
            $nav.cpu_ms_per_cycle = Round2 ($nav.cpu_ms / $cycles)
            $accepted = $true
        }
        if (-not $accepted) {
            $nav.status = 'skipped (focus unavailable during burst)'
            return $nav
        }

        try { $nav.responding = [bool]$p.Responding } catch { $nav.responding = $null }
        try { $p.Refresh(); $nav.title_after = [string]$p.MainWindowTitle } catch { }
        $nav.foreground_ok_after = [RustyBench.BenchNative]::IsForeground($Hwnd)
        $post = [RustyBench.BenchNative]::CapturePngTo($Hwnd, $tmpAfter)
        if ($post.W -gt 0) { $nav.after_burst_md5 = Get-FileMd5 $tmpAfter }

        # --- verification pass (not timed; retried once if focus theft made the screens indistinguishable)
        $shots = @(
            @{ key = '1'; name = 'home'; file = 'nav-home.png' },
            @{ key = '2'; name = 'library'; file = 'nav-library.png' },
            @{ key = '3'; name = 'projects'; file = 'nav-projects.png' },
            @{ key = '4'; name = 'settings'; file = 'nav-settings.png' }
        )
        $verOk = $false
        for ($vAttempt = 1; $vAttempt -le 2 -and -not $verOk; $vAttempt++) {
            $hashes = @{}
            foreach ($shot in $shots) {
                if (-not [RustyBench.BenchNative]::IsForeground($Hwnd)) {
                    if (& $refocus) { $nav.verification_refocus_count = [int]$nav.verification_refocus_count + 1 }
                }
                [System.Windows.Forms.SendKeys]::SendWait('^' + $shot.key)
                [System.Threading.Thread]::Sleep(400)
                $outPath = Join-Path $script:OutDirAbs ("{0}-{1}" -f $script:Label, $shot.file)
                $snap = [RustyBench.BenchNative]::CapturePngTo($Hwnd, $outPath)
                if ($snap.W -le 0) { throw ("verification capture failed for screen '{0}'" -f $shot.name) }
                $h = Get-FileMd5 $outPath
                $hashes[$shot.name] = $h
                $nav.verification.md5[$shot.name] = $h
                $nav.verification.png[$shot.name] = $outPath
            }
            if (-not [RustyBench.BenchNative]::IsForeground($Hwnd)) {
                if (& $refocus) { $nav.verification_refocus_count = [int]$nav.verification_refocus_count + 1 }
            }
            [System.Windows.Forms.SendKeys]::SendWait('^1')
            [System.Threading.Thread]::Sleep(400)
            [void][RustyBench.BenchNative]::CapturePngTo($Hwnd, $tmpFinalHome)
            $finalHash = Get-FileMd5 $tmpFinalHome
            $nav.verification.md5['home_final'] = $finalHash
            $nav.verification.returns_home = ($finalHash -eq $hashes['home'])
            $distinct = @($hashes['home'], $hashes['library'], $hashes['projects'], $hashes['settings'] | Sort-Object -Unique)
            $nav.verification.screens_distinct = ($distinct.Count -eq 4)
            $nav.verification.foreground_ok = [RustyBench.BenchNative]::IsForeground($Hwnd)
            $verOk = ($nav.verification.screens_distinct -and $nav.verification.returns_home)
            if (-not $verOk -and $vAttempt -lt 2) { [System.Threading.Thread]::Sleep(250) }
        }
        return $nav
    } catch {
        $nav.status = 'failed'
        $nav.error = $_.Exception.Message
        return $nav
    }
}

# ---------------------------------------------------------------------------------------------
# Idle footprint + navigation (one launch)
# ---------------------------------------------------------------------------------------------

function Invoke-IdleAndNav {
    $dataDir = Join-Path $script:UiDataBase 'idle'
    Ensure-FreshDir $dataDir
    $result = [ordered]@{
        ok = $false
        error = $null
        launch = [ordered]@{}
        idle = [ordered]@{}
        nav = [ordered]@{ status = 'not-run' }
        data_dir_removed = $false
    }
    $launch = $null
    $gpuUtilJob = $null
    $gpuMemJob = $null
    $utilRaw = $null
    $memRaw = $null
    $goEvent = $null
    try {
        $launch = Start-BenchApp -DataDir $dataDir
        $p = $launch.Process
        $sw = $launch.Sw
        $result.launch.launch_return_ms = Round2 $sw.Elapsed.TotalMilliseconds

        $win = Wait-MainWindow -Process $p -Sw $sw
        if ($win.Hwnd -eq [IntPtr]::Zero) {
            $result.error = $(if ($win.Exited) { 'process exited before creating window' } else { 'timeout waiting for window' })
            return $result
        }
        $hwnd = $win.Hwnd
        $result.launch.startup_window_ms = Round2 $win.WindowMs

        $paint = Wait-FirstPaint -Process $p -Hwnd $hwnd -Sw $sw -PngPath $null
        if ($null -eq $paint) {
            $result.error = 'timeout waiting for first paint'
            return $result
        }
        $result.launch.startup_paint_ms = Round2 $paint.PaintMs
        $result.launch.window_w = $paint.Snap.W
        $result.launch.window_h = $paint.Snap.H
        $result.launch.first_paint_png_bytes = [int]$paint.Snap.PngBytes
        $result.launch.first_paint_non_black = Round3 $paint.Snap.NonBlack

        # Start the GPU counter jobs now, during the settle wait: the utilization job blocks on a
        # named go event that is signaled exactly when the idle window starts; the memory job takes
        # its 2 samples during settle (idle state, before any navigation) and exits on its own.
        $goEventName = $null
        try {
            $goEventName = 'Local\RustyBenchGpuGo-' + $PID + '-' + ([guid]::NewGuid().ToString('N'))
            $goEvent = New-Object System.Threading.EventWaitHandle($false, [System.Threading.EventResetMode]::ManualReset, $goEventName)
        } catch {
            $goEvent = $null
            $goEventName = $null
        }
        $gpuUtilJob = Start-GpuJob -ProcId $p.Id -WindowSeconds $script:IdleSeconds -GoEventName $goEventName -Mode 'util'
        $gpuUtilJobStartSw = $sw.Elapsed.TotalMilliseconds
        $gpuMemJob = Start-GpuJob -ProcId $p.Id -WindowSeconds $script:IdleSeconds -GoEventName '' -Mode 'mem'

        # Settle after first paint.
        $settleTarget = $paint.PaintMs + [double]$script:SettleMs
        Wait-UntilMs -Sw $sw -TargetMs $settleTarget
        $settleActual = $sw.Elapsed.TotalMilliseconds - $paint.PaintMs
        $p.Refresh()
        $startupCpuMs = $p.TotalProcessorTime.TotalMilliseconds
        $result.launch.settle_ms_actual = Round2 $settleActual
        $result.launch.startup_cpu_ms = Round2 $startupCpuMs
        $result.launch.settle_ws_mb = Round2 ($p.WorkingSet64 / 1MB)
        $result.launch.settle_private_mb = Round2 ($p.PrivateMemorySize64 / 1MB)

        # --- idle window start (no PrintWindow capture between here and the end of the window)
        $p.Refresh()
        $cpu0 = $p.TotalProcessorTime.TotalMilliseconds
        $idleSw = [System.Diagnostics.Stopwatch]::StartNew()
        $result.launch.gpu_job_lead_ms = Round2 ($sw.Elapsed.TotalMilliseconds - $gpuUtilJobStartSw)
        if ($goEvent) { try { [void]$goEvent.Set() } catch { } }

        # Idle sampling: t = 0, 1, ..., IdleSeconds.
        $samples = @()
        for ($i = 0; $i -le $script:IdleSeconds; $i++) {
            Wait-UntilMs -Sw $idleSw -TargetMs ($i * 1000.0)
            $p.Refresh()
            $samples += [ordered]@{
                t_ms = [int][math]::Round($idleSw.Elapsed.TotalMilliseconds)
                ws_mb = Round2 ($p.WorkingSet64 / 1MB)
                private_mb = Round2 ($p.PrivateMemorySize64 / 1MB)
                peak_ws_mb = Round2 ($p.PeakWorkingSet64 / 1MB)
                threads = [int]$p.Threads.Count
                handles = [int]$p.HandleCount
            }
        }
        $idleWindowMs = $idleSw.Elapsed.TotalMilliseconds
        $p.Refresh()
        $cpu1 = $p.TotalProcessorTime.TotalMilliseconds
        $idleSw.Stop()

        $idleCpuMs = $cpu1 - $cpu0
        $singlePct = 0.0
        if ($idleWindowMs -gt 0) { $singlePct = ($idleCpuMs / $idleWindowMs) * 100.0 }
        $totalPct = $singlePct / [double]$script:LogicalCores

        $ws = @($samples | ForEach-Object { [double]$_.ws_mb })
        $priv = @($samples | ForEach-Object { [double]$_.private_mb })
        $peak = @($samples | ForEach-Object { [double]$_.peak_ws_mb })
        $thr = @($samples | ForEach-Object { [double]$_.threads })
        $hnd = @($samples | ForEach-Object { [double]$_.handles })

        $idle = [ordered]@{
            settle_ms_requested = $script:SettleMs
            settle_ms_actual = Round2 $settleActual
            idle_seconds_requested = $script:IdleSeconds
            idle_window_ms = Round2 $idleWindowMs
            sample_count = $samples.Count
            samples = $samples
            ws_mb_median = Round2 (Get-Median $ws)
            ws_mb_end = Round2 $ws[$ws.Count - 1]
            ws_mb_max = Round2 (($ws | Measure-Object -Maximum).Maximum)
            private_mb_median = Round2 (Get-Median $priv)
            private_mb_end = Round2 $priv[$priv.Count - 1]
            private_mb_max = Round2 (($priv | Measure-Object -Maximum).Maximum)
            peak_ws_mb = Round2 (($peak | Measure-Object -Maximum).Maximum)
            threads_median = Round1 (Get-Median $thr)
            threads_max = [int](($thr | Measure-Object -Maximum).Maximum)
            handles_median = Round1 (Get-Median $hnd)
            handles_max = [int](($hnd | Measure-Object -Maximum).Maximum)
            startup_cpu_ms = Round2 $startupCpuMs
            idle_cpu_ms = Round2 $idleCpuMs
            idle_cpu_pct_single_core = Round3 $singlePct
            idle_cpu_pct_total = Round3 $totalPct
            logical_cores = $script:LogicalCores
            gpu = 'pending'
            gpu_detail = $null
        }
        $result.idle = $idle

        # Evidence capture of settled Home (after the idle window, before the nav burst).
        $idleHomePath = Join-Path $script:OutDirAbs ("{0}-idle-home.png" -f $script:Label)
        $settleSnap = [RustyBench.BenchNative]::CapturePngTo($hwnd, $idleHomePath)
        $result.launch.settled_home_png = [ordered]@{
            path = $idleHomePath
            ok = ($settleSnap.W -gt 0 -and $settleSnap.PngBytes -gt $script:PngBytesThreshold)
            png_bytes = [int]$settleSnap.PngBytes
            non_black_fraction = Round3 $settleSnap.NonBlack
        }

        # Navigation burst (only after idle sampling so CPU/GPU idle numbers are not polluted).
        if ($script:SkipNav) {
            $result.nav = [ordered]@{ status = 'skipped (-SkipNav)' }
        } else {
            $focus = Get-AppFocus -Process $p -Hwnd $hwnd
            if (-not $focus.focused) {
                $result.nav = [ordered]@{
                    status = 'skipped (focus unavailable)'
                    attempts = $focus.attempts
                    foreground_pid = $focus.foreground_pid
                }
            } else {
                $result.nav = Invoke-NavBurst -Process $p -Hwnd $hwnd -Focus $focus
            }
        }

        # Collect GPU sampling (was running concurrently with idle + nav).
        $utilRaw = Receive-GpuJob -Job $gpuUtilJob -TimeoutSec ($script:IdleSeconds + 30)
        $gpuUtilJob = $null
        $memRaw = Receive-GpuJob -Job $gpuMemJob -TimeoutSec 15
        $gpuMemJob = $null
        $gpuDetail = Convert-GpuResult -UtilRawJson $utilRaw -MemRawJson $memRaw -IdleWindowMs $idleWindowMs
        $idle.gpu = $gpuDetail.status
        $idle.gpu_detail = $gpuDetail

        $result.ok = $true
        return $result
    } catch {
        $result.error = $_.Exception.Message
        if ($result.idle -and $result.idle.gpu -eq 'pending') {
            $result.idle.gpu = 'unavailable (benchmark error before GPU collection)'
        }
        return $result
    } finally {
        if ($goEvent) { try { $goEvent.Dispose() } catch { } }
        foreach ($job in @($gpuUtilJob, $gpuMemJob)) {
            if ($job) {
                try { Stop-Job -Job $job -ErrorAction SilentlyContinue } catch { }
                try { Remove-Job -Job $job -Force -ErrorAction SilentlyContinue } catch { }
            }
        }
        if ($launch -and $launch.Process) {
            $close = Stop-BenchProcess $launch.Process
            $result.launch.close_method = $close.method
            $result.launch.exit_ok = [bool]$close.exited
            $script:ActiveProcess = $null
        }
        $result.data_dir_removed = Remove-BenchDataDir $dataDir
    }
}

# ---------------------------------------------------------------------------------------------
# Headless CLI extras
# ---------------------------------------------------------------------------------------------

function Invoke-NativeCli {
    param([string[]]$CliArguments, [string]$DataDir, [int]$TimeoutMs = 120000)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $script:ExePath
    $tokens = @()
    foreach ($a in $CliArguments) { $tokens += (ConvertTo-ArgToken $a) }
    if ($DataDir) {
        $tokens += '--data-dir'
        $tokens += (ConvertTo-ArgToken $DataDir)
    }
    $psi.Arguments = ($tokens -join ' ')
    $psi.WorkingDirectory = $script:Root
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = [System.Diagnostics.Process]::Start($psi)
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    $exited = $p.WaitForExit($TimeoutMs)
    $sw.Stop()
    if (-not $exited) {
        try { $p.Kill() } catch { }
        [void]$p.WaitForExit(3000)
    }
    $stdout = ''
    $stderr = ''
    try { if ($outTask.Wait(3000)) { $stdout = $outTask.Result } } catch { }
    try { if ($errTask.Wait(3000)) { $stderr = $errTask.Result } } catch { }
    $exitCode = $null
    if ($exited) { try { $exitCode = [int]$p.ExitCode } catch { $exitCode = $null } }
    $json = $null
    if ($stdout) {
        $lines = @($stdout.Trim() -split "`r?`n")
        $last = $lines[$lines.Count - 1]
        try { $json = $last | ConvertFrom-Json } catch { $json = $null }
    }
    return [pscustomobject]@{
        ExitCode = $exitCode
        TimedOut = (-not $exited)
        WallMs   = Round2 $sw.Elapsed.TotalMilliseconds
        StdOut   = $stdout
        StdErr   = $stderr
        Json     = $json
    }
}

function Get-ShortText {
    param([string]$Text, [int]$Max = 240)
    if (-not $Text) { return '' }
    $t = (($Text -replace '\s+', ' ').Trim())
    if ($t.Length -gt $Max) { $t = $t.Substring(0, $Max) + '...' }
    return $t
}

function Invoke-HeadlessExtras {
    $headless = [ordered]@{ probe = $null; library = $null; lavfi = $null }

    # --- probe x3 (no profile is created by probe; each run still gets its own isolated dir)
    $probeRuns = @()
    for ($i = 1; $i -le 3; $i++) {
        $dir = Join-Path $script:UiDataBase ("probe{0}" -f $i)
        Ensure-FreshDir $dir
        try {
            $r = Invoke-NativeCli -CliArguments @('--headless', 'probe') -DataDir $dir -TimeoutMs 90000
            $ffVer = $null
            $encElapsed = $null
            if ($r.Json -and $r.Json.ffmpeg) {
                try { $ffVer = [string]$r.Json.ffmpeg.version } catch { $ffVer = $null }
            }
            if ($r.Json -and $r.Json.encoders) {
                try { $encElapsed = $r.Json.encoders.elapsed_ms } catch { $encElapsed = $null }
            }
            $probeRuns += [ordered]@{
                run = $i
                ok = ($r.ExitCode -eq 0 -and $null -ne $r.Json)
                wall_ms = $r.WallMs
                exit_code = $r.ExitCode
                timed_out = $r.TimedOut
                json_ok = ($null -ne $r.Json)
                ffmpeg_version = $ffVer
                encoders_elapsed_ms = $encElapsed
                stdout_bytes = $r.StdOut.Length
                stderr = Get-ShortText $r.StdErr 200
            }
        } finally {
            [void](Remove-BenchDataDir $dir)
        }
    }
    $probeOk = @($probeRuns | Where-Object { $_.ok } | ForEach-Object { [double]$_.wall_ms })
    $headless.probe = [ordered]@{
        scenario = '--headless probe'
        runs = $probeRuns
        ok_runs = $probeOk.Count
        median_ms = $(if ($probeOk.Count -gt 0) { Round2 (Get-Median $probeOk) } else { $null })
        min_ms = $(if ($probeOk.Count -gt 0) { Round2 (($probeOk | Measure-Object -Minimum).Minimum) } else { $null })
        max_ms = $(if ($probeOk.Count -gt 0) { Round2 (($probeOk | Measure-Object -Maximum).Maximum) } else { $null })
    }

    # --- library x3, fresh profile each time
    $libRuns = @()
    for ($i = 1; $i -le 3; $i++) {
        $dir = Join-Path $script:UiDataBase ("library{0}" -f $i)
        Ensure-FreshDir $dir
        try {
            $r = Invoke-NativeCli -CliArguments @('--headless', 'library') -DataDir $dir -TimeoutMs 60000
            $count = $null
            if ($r.Json) { try { $count = $r.Json.count } catch { $count = $null } }
            $libRuns += [ordered]@{
                run = $i
                ok = ($r.ExitCode -eq 0 -and $null -ne $r.Json)
                wall_ms = $r.WallMs
                exit_code = $r.ExitCode
                timed_out = $r.TimedOut
                json_ok = ($null -ne $r.Json)
                asset_count = $count
                stdout_bytes = $r.StdOut.Length
                stderr = Get-ShortText $r.StdErr 200
            }
        } finally {
            [void](Remove-BenchDataDir $dir)
        }
    }
    $libOk = @($libRuns | Where-Object { $_.ok } | ForEach-Object { [double]$_.wall_ms })
    $headless.library = [ordered]@{
        scenario = '--headless library (fresh empty profile)'
        runs = $libRuns
        ok_runs = $libOk.Count
        median_ms = $(if ($libOk.Count -gt 0) { Round2 (Get-Median $libOk) } else { $null })
        min_ms = $(if ($libOk.Count -gt 0) { Round2 (($libOk | Measure-Object -Minimum).Minimum) } else { $null })
        max_ms = $(if ($libOk.Count -gt 0) { Round2 (($libOk | Measure-Object -Maximum).Maximum) } else { $null })
    }

    # --- 5 s lavfi recording smoke (same scenario as scripts\bench.ps1, run directly because
    #     bench.ps1's `& $Exe --headless ...` neither waits for nor captures stdout of a GUI-subsystem exe)
    $dir = Join-Path $script:UiDataBase 'lavfi'
    Ensure-FreshDir $dir
    try {
        $r = Invoke-NativeCli -CliArguments @('--headless', 'record', '--lavfi', '--lavfi-audio', '--seconds', '5') -DataDir $dir -TimeoutMs 180000
        $lavfi = [ordered]@{
            scenario = 'lavfi-640x360-30fps-aac (record --lavfi --lavfi-audio --seconds 5)'
            source = 'direct CLI via ProcessStartInfo (scripts\bench.ps1 is not used: it cannot wait for or capture stdout of the GUI-subsystem exe)'
            ok = ($r.ExitCode -eq 0 -and $null -ne $r.Json)
            wall_ms = $r.WallMs
            exit_code = $r.ExitCode
            timed_out = $r.TimedOut
            requested_seconds = $null; duration_ms = $null; width = $null; height = $null; fps = $null
            vcodec = $null; acodec = $null; bytes = $null; cli_wall_ms = $null
            stdout_bytes = $r.StdOut.Length
            stderr = Get-ShortText $r.StdErr 240
        }
        if ($r.Json) {
            try {
                $lavfi.requested_seconds = $r.Json.requested_seconds
                $lavfi.duration_ms = $r.Json.duration_ms
                $lavfi.width = $r.Json.width
                $lavfi.height = $r.Json.height
                $lavfi.fps = $(if ($null -ne $r.Json.fps) { Round2 $r.Json.fps } else { $null })
                $lavfi.vcodec = $r.Json.vcodec
                $lavfi.acodec = $r.Json.acodec
                $lavfi.bytes = $r.Json.bytes
                $lavfi.cli_wall_ms = $r.Json.wall_ms
            } catch { }
        }
        $headless.lavfi = $lavfi
    } finally {
        [void](Remove-BenchDataDir $dir)
    }
    return $headless
}

# ---------------------------------------------------------------------------------------------
# Metadata
# ---------------------------------------------------------------------------------------------

function Get-Metadata {
    $fi = Get-Item -LiteralPath $script:ExePath
    $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $script:ExePath).Hash.ToLowerInvariant()
    $vi = $fi.VersionInfo
    $os = $null; $cpu = $null; $cs = $null; $gpus = @()
    try { $os = Get-CimInstance -ClassName Win32_OperatingSystem } catch { }
    try { $cpu = Get-CimInstance -ClassName Win32_Processor | Select-Object -First 1 } catch { }
    try { $cs = Get-CimInstance -ClassName Win32_ComputerSystem } catch { }
    try {
        $gpus = @(Get-CimInstance -ClassName Win32_VideoController | ForEach-Object { ('{0} [driver {1}]' -f $_.Name, $_.DriverVersion) })
    } catch { $gpus = @() }

    $ffmpegVersion = $null
    $ffmpegCmd = Get-Command 'ffmpeg' -ErrorAction SilentlyContinue
    if ($ffmpegCmd) { $ffmpegVersion = $null }

    $m = [ordered]@{
        label = $script:Label
        command_line = [Environment]::CommandLine
        timestamp_local = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
        timestamp_utc = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        host_name = $env:COMPUTERNAME
        user = $env:USERNAME
        user_interactive = [Environment]::UserInteractive
        ps_version = $PSVersionTable.PSVersion.ToString()
        ps_edition = [string]$PSVersionTable.PSEdition
        os = $(if ($os) { [string]$os.Caption } else { [Environment]::OSVersion.VersionString })
        os_version = $(if ($os) { [string]$os.Version } else { [Environment]::OSVersion.Version.ToString() })
        os_build = $(if ($os) { [string]$os.BuildNumber } else { $null })
        os_arch = $env:PROCESSOR_ARCHITECTURE
        cpu = $(if ($cpu) { (([string]$cpu.Name) -replace '\s+', ' ').Trim() } else { $null })
        physical_cores = $(if ($cpu) { [int]$cpu.NumberOfCores } else { $null })
        logical_cores = $script:LogicalCores
        memory_gb = $(if ($cs) { Round1 ($cs.TotalPhysicalMemory / 1GB) } else { $null })
        gpus = $gpus
        screens = @([RustyBench.BenchNative]::GetScreens())
        dpi_aware = $true
        keyboard_layout_hex = [RustyBench.BenchNative]::GetKeyboardLayoutHex()
        culture = (Get-Culture).Name
        ffmpeg_on_path = ($null -ne $ffmpegCmd)
        path_refreshed = $false
        exe = [ordered]@{
            path = $script:ExePath
            bytes = [long]$fi.Length
            mb = Round2 ($fi.Length / 1MB)
            mb_decimal = Round2 ($fi.Length / 1e6)
            sha256 = $sha
            file_version = [string]$vi.FileVersion
            product_version = [string]$vi.ProductVersion
            last_write_time = $fi.LastWriteTime.ToString('yyyy-MM-ddTHH:mm:ss')
        }
    }
    return $m
}

# ---------------------------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------------------------

$exitCode = 1
$finalResult = $null
$startedAt = Get-Date
try {
    # --- validate inputs
    if ($Label -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$') { throw "Invalid -Label '$Label' (allowed: letters, digits, '.', '_', '-')" }
    if ($Runs -lt 1 -or $Runs -gt 50) { throw "-Runs must be between 1 and 50" }
    if ($IdleSeconds -lt 1 -or $IdleSeconds -gt 600) { throw "-IdleSeconds must be between 1 and 600" }
    if ($NavCycles -lt 1 -or $NavCycles -gt 500) { throw "-NavCycles must be between 1 and 500" }
    if ($SettleMs -lt 0 -or $SettleMs -gt 300000) { throw "-SettleMs must be between 0 and 300000" }

    $candidate = $Exe
    if (-not [System.IO.Path]::IsPathRooted($candidate)) {
        if (Test-Path -LiteralPath (Join-Path $script:Root $candidate)) { $candidate = Join-Path $script:Root $candidate }
    }
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { throw "Executable not found: $Exe" }
    $script:ExePath = (Resolve-Path -LiteralPath $candidate).Path

    if ([System.IO.Path]::IsPathRooted($OutDir)) { $script:OutDirAbs = [System.IO.Path]::GetFullPath($OutDir) }
    else { $script:OutDirAbs = [System.IO.Path]::GetFullPath((Join-Path $script:Root $OutDir)) }
    New-Item -ItemType Directory -Force -Path $script:OutDirAbs | Out-Null

    $stampText = $startedAt.ToString('yyyyMMdd-HHmmss')
    $script:LogPath = Join-Path $script:OutDirAbs ("{0}-bench.log" -f $Label)
    $script:UiDataBase = Join-Path (Join-Path $script:OutDirAbs 'ui-data') ("{0}-{1}" -f $Label, $stampText)

    # --- dev-env PATH refresh when ffmpeg is not visible yet (mirrors scripts\dev-env.ps1)
    $pathRefreshed = $false
    if (-not (Get-Command 'ffmpeg' -ErrorAction SilentlyContinue)) {
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
        if ($userPath -or $machinePath) {
            $env:Path = "$userPath;$machinePath"
            $pathRefreshed = $true
        }
    }

    Write-Log ("RustyCorder UI bench '{0}' | exe={1}" -f $Label, $script:ExePath)
    Write-Log ("PS {0} ({1}), {2} logical cores, interactive={3}" -f $PSVersionTable.PSVersion, $PSVersionTable.PSEdition, $script:LogicalCores, [Environment]::UserInteractive)

    # --- safety snapshot of real profile paths (never touched by this script)
    $localAppDataDir = Join-Path $env:LOCALAPPDATA 'RustyCorder'
    $videosDir = Join-Path (Join-Path $env:USERPROFILE 'Videos') 'RustyCorder'
    $safety = [ordered]@{
        localappdata_profile_path = $localAppDataDir
        localappdata_profile_exists_before = (Test-Path -LiteralPath $localAppDataDir)
        localappdata_profile_exists_after = $null
        videos_profile_path = $videosDir
        videos_profile_exists_before = (Test-Path -LiteralPath $videosDir)
        videos_profile_exists_after = $null
        preexisting_target_processes = @()
        spawned_pids = @()
        leftover_spawned_pids = @()
        target_processes_after = @()
        ui_data_dir = $script:UiDataBase
        ui_data_removed = $false
        ui_data_parent_removed = $false
    }
    try {
        $existing = @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
                try { $_.Path -and ([System.IO.Path]::GetFullPath($_.Path) -ieq $script:ExePath) } catch { $false }
            })
        $safety.preexisting_target_processes = @($existing | ForEach-Object { [int]$_.Id })
    } catch { }

    # --- native helper
    Initialize-NativeHelper
    $selfTest = [RustyBench.BenchNative]::SelfTestAndWarmup()
    Write-Log ("capture self-test: {0}" -f $selfTest)

    $meta = Get-Metadata
    $meta.path_refreshed = $pathRefreshed

    # --- run directories
    $uiDataParent = Join-Path $script:OutDirAbs 'ui-data'
    New-Item -ItemType Directory -Force -Path $uiDataParent | Out-Null
    Ensure-FreshDir $script:UiDataBase

    # --- 1) startup runs
    $warmup = $null
    $timedRuns = @()
    $firstLaunchTimed = $false
    $startupPngSaved = $false
    if ($Runs -gt 1) {
        Write-Log ("warm-up launch (unrecorded, fresh profile)")
        $warmup = Invoke-StartupRun -Tag 'warmup' -RunIndex 0 -SavePng $false -HoldMs 600
        if ($warmup.ok) {
            Write-Log ("  warm-up: window={0} ms paint={1} ms" -f $warmup.startup_window_ms, $warmup.startup_paint_ms)
        } else {
            Write-Log ("  warm-up FAILED: {0}" -f $warmup.error)
        }
        [System.Threading.Thread]::Sleep(250)
    } else {
        $firstLaunchTimed = $true
    }
    for ($run = 1; $run -le $Runs; $run++) {
        $savePng = (-not $startupPngSaved)
        $r = Invoke-StartupRun -Tag ("run{0}" -f $run) -RunIndex $run -SavePng $savePng -HoldMs 0
        if ($savePng -and $r.png_saved) { $startupPngSaved = $true }
        $timedRuns += $r
        if ($r.ok) {
            Write-Log ("  run {0}: window={1} ms paint={2} ms (polls {3}/{4}, capture {5}x{6}, close={7})" -f $run, $r.startup_window_ms, $r.startup_paint_ms, $r.window_polls, $r.paint_polls, $r.window_w, $r.window_h, $r.close_method)
        } else {
            Write-Log ("  run {0} FAILED: {1}" -f $run, $r.error)
        }
        [System.Threading.Thread]::Sleep(250)
    }
    $okRuns = @($timedRuns | Where-Object { $_.ok })
    $winVals = @($okRuns | ForEach-Object { [double]$_.startup_window_ms })
    $paintVals = @($okRuns | ForEach-Object { [double]$_.startup_paint_ms })
    $startup = [ordered]@{
        first_launch_timed = $firstLaunchTimed
        warmup = $warmup
        runs = $timedRuns
        stats = [ordered]@{
            ok_runs = $okRuns.Count
            failed_runs = ($timedRuns.Count - $okRuns.Count)
            window_ms = Get-BasicStats $winVals
            paint_ms = Get-BasicStats $paintVals
        }
        capture_selftest = $selfTest
        startup_png = $(if ($startupPngSaved) { Join-Path $script:OutDirAbs ("{0}-startup.png" -f $Label) } else { $null })
    }

    # --- 2) + 3) idle footprint and navigation burst
    Write-Log ("idle launch: settle={0} ms, window={1} s, nav cycles={2}{3}" -f $SettleMs, $IdleSeconds, $NavCycles, $(if ($SkipNav) { ' (skipped)' } else { '' }))
    $idleRes = Invoke-IdleAndNav
    if ($idleRes.ok) {
        $idl = $idleRes.idle
        Write-Log ("  idle: ws median={0} MB end={1} MB | private median={2} MB | peak ws={3} MB | cpu={4} ms ({5}% single / {6}% total) | gpu={7}" -f $idl.ws_mb_median, $idl.ws_mb_end, $idl.private_mb_median, $idl.peak_ws_mb, $idl.idle_cpu_ms, $idl.idle_cpu_pct_single_core, $idl.idle_cpu_pct_total, $idl.gpu)
        if ($idleRes.nav.status -eq 'ok') {
            Write-Log ("  nav: wall={0} ms ({1} ms/cycle) cpu={2} ms ({3} ms/cycle) responding={4} distinct={5} returns_home={6}" -f $idleRes.nav.wall_ms, $idleRes.nav.wall_ms_per_cycle, $idleRes.nav.cpu_ms, $idleRes.nav.cpu_ms_per_cycle, $idleRes.nav.responding, $idleRes.nav.verification.screens_distinct, $idleRes.nav.verification.returns_home)
        } else {
            Write-Log ("  nav: {0}" -f $idleRes.nav.status)
        }
    } else {
        Write-Log ("  idle launch FAILED: {0}" -f $idleRes.error)
    }

    # --- 4) headless extras
    $headless = $null
    if (-not $SkipHeadless) {
        Write-Log ("headless CLI extras (probe x3, library x3, lavfi 5 s)")
        $headless = Invoke-HeadlessExtras
        Write-Log ("  probe median={0} ms (ok {1}/3) | library median={2} ms (ok {3}/3) | lavfi ok={4} wall={5} ms" -f $headless.probe.median_ms, $headless.probe.ok_runs, $headless.library.median_ms, $headless.library.ok_runs, $headless.lavfi.ok, $headless.lavfi.wall_ms)
    } else {
        Write-Log ("headless CLI extras skipped (-SkipHeadless)")
    }

    # --- finalize safety / cleanup
    $safety.localappdata_profile_exists_after = (Test-Path -LiteralPath $localAppDataDir)
    $safety.videos_profile_exists_after = (Test-Path -LiteralPath $videosDir)
    # Ensure every process we launched is gone.
    foreach ($procId in $script:StartedPids) {
        try {
            $still = Get-Process -Id $procId -ErrorAction SilentlyContinue
            if ($still) { try { $still.Kill() } catch { } }
        } catch { }
    }
    [System.Threading.Thread]::Sleep(200)
    $safety.spawned_pids = @($script:StartedPids)
    $leftover = @()
    foreach ($procId in $script:StartedPids) {
        if (Get-Process -Id $procId -ErrorAction SilentlyContinue) { $leftover += [int]$procId }
    }
    $safety.leftover_spawned_pids = $leftover
    try {
        $after = @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
                try { $_.Path -and ([System.IO.Path]::GetFullPath($_.Path) -ieq $script:ExePath) } catch { $false }
            })
        $safety.target_processes_after = @($after | ForEach-Object { [int]$_.Id })
    } catch { }

    # Remove the per-run data dirs (each already removed per launch) and the label base dir.
    $safety.ui_data_removed = Remove-BenchDataDir $script:UiDataBase
    try {
        if ((Test-Path -LiteralPath $uiDataParent) -and (@(Get-ChildItem -LiteralPath $uiDataParent -Force).Count -eq 0)) {
            Remove-Item -LiteralPath $uiDataParent -Force -ErrorAction Stop
            $safety.ui_data_parent_removed = (-not (Test-Path -LiteralPath $uiDataParent))
        }
    } catch { }

    # --- assemble result
    $result = [ordered]@{
        schema = $script:Schema
        label = $Label
        duration_s = Round1 ((Get-Date) - $startedAt).TotalSeconds
        environment = $meta
        parameters = [ordered]@{
            runs = $Runs
            idle_seconds = $IdleSeconds
            nav_cycles = $NavCycles
            settle_ms = $SettleMs
            skip_nav = [bool]$SkipNav
            skip_headless = [bool]$SkipHeadless
            nav_gap_ms = $script:NavGapMs
            startup_timeout_ms = $script:StartupTimeoutMs
            non_black_threshold = $script:NonBlackThreshold
            non_black_channel_floor = $script:NonBlackChannelFloor
            png_bytes_threshold = $script:PngBytesThreshold
        }
        startup = $startup
        idle_launch = $idleRes.launch
        idle = $idleRes.idle
        nav = $idleRes.nav
        idle_error = $idleRes.error
        headless = $headless
        safety = $safety
        outputs = [ordered]@{
            bench_json = (Join-Path $script:OutDirAbs ("{0}-bench.json" -f $Label))
            history_json = (Join-Path $script:OutDirAbs ("ui-bench-{0}.json" -f $Label))
            startup_png = $(if ($startupPngSaved) { Join-Path $script:OutDirAbs ("{0}-startup.png" -f $Label) } else { $null })
            idle_home_png = $(if ($idleRes.ok) { Join-Path $script:OutDirAbs ("{0}-idle-home.png" -f $Label) } else { $null })
            nav_pngs = $(if ($idleRes.ok -and $idleRes.nav.status -eq 'ok') { @($idleRes.nav.verification.png.Values) } else { @() })
            log = $script:LogPath
        }
        methodology = [ordered]@{
            mode = 'live (RUSTYCORDER_DEMO forced to 0), empty isolated RUSTYCORDER_DATA_DIR per launch'
            startup_window_ms = 'Stopwatch started immediately before Start-Process -PassThru until a visible, unowned top-level window of the process titled "RustyCorder" exists (EnumWindows poll with spin-wait; no Process.MainWindowHandle cache).'
            startup_paint_ms = 'Same stopwatch origin until a PrintWindow(hwnd, hdc, 2) capture has >5% pixels with max(R,G,B) > 8; the same frame is PNG-encoded to confirm >20000 bytes. Poll cadence is the raw PrintWindow+scan cost (~20-25 ms).'
            warmup = 'When Runs > 1 one extra unrecorded launch runs first (fresh profile, held 600 ms after paint); its timings are stored under startup.warmup and excluded from stats. Runs = 1 measures a first launch.'
            idle = 'Separate launch; settle = SettleMs after first paint; samples at t = 0..IdleSeconds every 1 s. MB = MiB (1048576 bytes). WorkingSet64/PrivateMemorySize64/PeakWorkingSet64/Threads.Count/HandleCount from the process. CPU = process TotalProcessorTime delta / window wall time (single-core %; can exceed 100 on multi-threaded bursts), total % = single / logical cores.'
            gpu = 'Two bounded background PowerShell jobs started during the settle wait. Util job: Get-Counter GPU Engine Utilization Percentage for the pid instances, 1 s interval x IdleSeconds, summed across the process instances per sample, gated by a named go event signaled at idle-window start. Memory job: Get-Counter GPU Process Memory Dedicated/Shared Usage, 2 x 1 s samples during settle (before any navigation), median. Util sample t_ms is relative to the idle-window start (sample timestamps); avg/max use samples inside the idle window, *_all includes any spill-over.'
            nav = 'Same launch after idle sampling: window forced to foreground (verified with GetForegroundWindow), SendKeys ^2 ^3 ^4 ^1 x NavCycles at a fixed 120 ms cadence; wall includes the final 120 ms gap; CPU = process TotalProcessorTime delta over the burst. Focus is re-checked before every key (external focus theft is counted in refocus_count; the burst is retried once if focus cannot be held). Separate untimed verification pass walks ^1, ^2, ^3, ^4, ^1 with 400 ms + PrintWindow captures and MD5 comparisons.'
            headless = '--headless probe x3 and --headless library x3 on fresh profiles, 5 s lavfi record; stdout/stderr redirected via ProcessStartInfo (works with the GUI-subsystem exe). scripts\bench.ps1 is not invoked.'
        }
    }

    # --- write JSON outputs
    $benchJsonPath = $result.outputs.bench_json
    $historyPath = $result.outputs.history_json
    $resultJson = $result | ConvertTo-Json -Depth 16

    # History: append this run as an element of a JSON array without touching earlier entries.
    $historyText = $null
    if (Test-Path -LiteralPath $historyPath) {
        $raw = [System.IO.File]::ReadAllText($historyPath)
        $trim = $raw.Trim()
        $valid = $false
        if ($trim.StartsWith('[') -and $trim.EndsWith(']')) {
            try { [void]($trim | ConvertFrom-Json); $valid = $true } catch { $valid = $false }
        }
        if ($valid) {
            $inner = $trim.Substring(1, $trim.Length - 2).Trim()
            if ($inner.Length -gt 0) { $historyText = "[`n" + $inner + ",`n" + $resultJson + "`n]`n" }
            else { $historyText = "[`n" + $resultJson + "`n]`n" }
        } else {
            $backup = $historyPath + '.bak-' + $stampText
            Move-Item -LiteralPath $historyPath -Destination $backup -Force
            $historyText = "[`n" + $resultJson + "`n]`n"
        }
    } else {
        $historyText = "[`n" + $resultJson + "`n]`n"
    }
    Write-Utf8NoBom -Path $benchJsonPath -Text ($resultJson + "`n")
    Write-Utf8NoBom -Path $historyPath -Text $historyText

    $finalResult = $result
    if ($okRuns.Count -gt 0 -and $idleRes.ok) { $exitCode = 0 } else { $exitCode = 1 }
} catch {
    Write-Host ("[bench-ui] FATAL: {0}" -f $_.Exception.Message) -ForegroundColor Red
    if ($_.ScriptStackTrace) { Write-Host $_.ScriptStackTrace }
    $exitCode = 1
} finally {
    # Always restore caller environment, kill any surviving child and remove the run data dir.
    Set-ProcessEnv 'RUSTYCORDER_DATA_DIR' $script:OrigDataDir
    Set-ProcessEnv 'RUSTYCORDER_DEMO' $script:OrigDemo
    if ($script:ActiveProcess) {
        try { [void](Stop-BenchProcess $script:ActiveProcess) } catch { }
        $script:ActiveProcess = $null
    }
    if ($script:UiDataBase -and (Test-Path -LiteralPath $script:UiDataBase)) {
        try { [void](Remove-BenchDataDir $script:UiDataBase) } catch { }
        try {
            $parent = Split-Path -Parent $script:UiDataBase
            if ((Test-Path -LiteralPath $parent) -and (@(Get-ChildItem -LiteralPath $parent -Force).Count -eq 0)) {
                Remove-Item -LiteralPath $parent -Force -ErrorAction SilentlyContinue
            }
        } catch { }
    }
    if ($script:LogPath) {
        try { Write-Utf8NoBom -Path $script:LogPath -Text (($script:LogLines -join "`r`n") + "`r`n") } catch { }
    }
}

# ---------------------------------------------------------------------------------------------
# Compact human-readable summary
# ---------------------------------------------------------------------------------------------

if ($finalResult) {
    $r = $finalResult
    $envInfo = $r.environment
    $s = $r.startup
    $idl = $r.idle
    $nav = $r.nav
    $w = [System.Globalization.CultureInfo]::InvariantCulture

    Write-Host ''
    Write-Host ("================ RustyCorder UI benchmark: {0} ================" -f $r.label)
    Write-Host ("exe        : {0}" -f $envInfo.exe.path)
    Write-Host ("             {0} MB ({1} bytes), sha256 {2}" -f $envInfo.exe.mb, $envInfo.exe.bytes, $envInfo.exe.sha256)
    Write-Host ("host       : {0} | {1}C/{2}T | {3} GB | {4} (build {5})" -f $envInfo.cpu, $envInfo.physical_cores, $envInfo.logical_cores, $envInfo.memory_gb, $envInfo.os, $envInfo.os_build)
    Write-Host ("screens    : {0}" -f (@($envInfo.screens) -join ' ; '))
    Write-Host ("when       : {0} | PS {1} ({2}) | ffmpeg on PATH: {3}" -f $envInfo.timestamp_local, $envInfo.ps_version, $envInfo.ps_edition, $envInfo.ffmpeg_on_path)
    Write-Host ("mode       : live, isolated empty profile per launch; runs={0}, idle={1}s (settle {2} ms), nav cycles={3}" -f $r.parameters.runs, $r.parameters.idle_seconds, $r.parameters.settle_ms, $r.parameters.nav_cycles)
    Write-Host ''
    Write-Host 'Startup latency (ms, from immediately before Start-Process to detection)'
    if ($s.warmup) {
        if ($s.warmup.ok) {
            Write-Host ("  warm-up (not counted): window {0,8:F1}  paint {1,8:F1}" -f $s.warmup.startup_window_ms, $s.warmup.startup_paint_ms)
        } else {
            Write-Host ("  warm-up (not counted): FAILED - {0}" -f $s.warmup.error)
        }
    } else {
        Write-Host '  warm-up: none (Runs = 1: single first-launch measurement)'
    }
    Write-Host ("  {0,-5} {1,12} {2,12} {3}" -f 'run', 'window_ms', 'paint_ms', 'note')
    foreach ($run in $s.runs) {
        if ($run.ok) {
            $note = ''
            if ($run.first_nonblank) {
                $note = ("png={0}B nonBlack={1:P1} print={2}ms" -f $run.first_nonblank.png_bytes, $run.first_nonblank.non_black_fraction, $run.first_nonblank.print_ms)
            }
            Write-Host ("  {0,-5} {1,12:F1} {2,12:F1} {3}" -f $run.run, $run.startup_window_ms, $run.startup_paint_ms, $note)
        } else {
            Write-Host ("  {0,-5} {1,12} {2,12} FAILED: {3}" -f $run.run, '-', '-', $run.error)
        }
    }
    if ($s.stats.window_ms) {
        Write-Host ("  window_ms: median {0:F1} | mean {1:F1} | min {2:F1} | max {3:F1}  (n={4})" -f $s.stats.window_ms.median, $s.stats.window_ms.mean, $s.stats.window_ms.min, $s.stats.window_ms.max, $s.stats.window_ms.n)
        Write-Host ("  paint_ms : median {0:F1} | mean {1:F1} | min {2:F1} | max {3:F1}  (n={4})" -f $s.stats.paint_ms.median, $s.stats.paint_ms.mean, $s.stats.paint_ms.min, $s.stats.paint_ms.max, $s.stats.paint_ms.n)
    }
    Write-Host ("  startup capture: {0}" -f $(if ($s.startup_png) { $s.startup_png } else { '(none saved)' }))
    Write-Host ''
    if ($r.idle_launch -and $idl -and $idl.Count -gt 0 -and $r.idle_launch.Count -gt 0 -and $null -ne $idl.ws_mb_median) {
        Write-Host ("Idle footprint ({0:F2} s window after {1:F0} ms settle; {2} samples)" -f ($idl.idle_window_ms / 1000.0), $idl.settle_ms_actual, $idl.sample_count)
        Write-Host ("  working set  : median {0:F1} MB | end {1:F1} MB | max {2:F1} MB | lifetime peak {3:F1} MB" -f $idl.ws_mb_median, $idl.ws_mb_end, $idl.ws_mb_max, $idl.peak_ws_mb)
        Write-Host ("  private bytes: median {0:F1} MB | end {1:F1} MB | max {2:F1} MB" -f $idl.private_mb_median, $idl.private_mb_end, $idl.private_mb_max)
        Write-Host ("  threads      : median {0} | max {1}" -f $idl.threads_median, $idl.threads_max)
        Write-Host ("  handles      : median {0} | max {1}" -f $idl.handles_median, $idl.handles_max)
        Write-Host ("  CPU idle     : {0:F2} ms over {1:F0} ms = {2:F3}% single-core | {3:F3}% of machine ({4} logical cores)" -f $idl.idle_cpu_ms, $idl.idle_window_ms, $idl.idle_cpu_pct_single_core, $idl.idle_cpu_pct_total, $idl.logical_cores)
        Write-Host ("  CPU startup  : {0:F1} ms process CPU at settle" -f $idl.startup_cpu_ms)
        if ($idl.gpu_detail -and $idl.gpu_detail.available) {
            $gd = $idl.gpu_detail
            Write-Host ("  GPU          : available | util avg {0:F3}% / max {1:F3}% ({2} samples inside idle window of {3}; {4} engine instances) | dedicated {5} MB | shared {6} MB" -f $gd.util_pct_avg, $gd.util_pct_max, $gd.util_samples_in_window, $gd.util_sample_count, $gd.util_paths, $gd.dedicated_mb, $gd.shared_mb)
        } else {
            Write-Host ("  GPU          : {0}" -f $idl.gpu)
        }
    } else {
        Write-Host ("Idle footprint: FAILED - {0}" -f $r.idle_error)
    }
    Write-Host ''
    if ($nav -and $nav.status -eq 'ok') {
        Write-Host ("Navigation burst ({0} cycles x Ctrl+2,3,4,1 at {1} ms cadence; focus via {2})" -f $nav.cycles, $nav.gap_ms, $nav.focus_method)
        Write-Host ("  wall         : {0:F1} ms total | {1:F1} ms/cycle" -f $nav.wall_ms, $nav.wall_ms_per_cycle)
        Write-Host ("  process CPU  : {0:F1} ms total | {1:F1} ms/cycle" -f $nav.cpu_ms, $nav.cpu_ms_per_cycle)
        Write-Host ("  stability    : burst attempts={0}, refocus during burst={1}, refocus during verification={2}" -f $nav.burst_attempts, $nav.refocus_count, $nav.verification_refocus_count)
        Write-Host ("  responsive   : Responding={0}, title='{1}', foreground_after={2}" -f $nav.responding, $nav.title_after, $nav.foreground_ok_after)
        Write-Host ("  screens      : distinct={0}, returns_home={1}" -f $nav.verification.screens_distinct, $nav.verification.returns_home)
        if ($nav.verification.md5) {
            foreach ($name in @('home', 'library', 'projects', 'settings', 'home_final')) {
                if ($nav.verification.md5.Contains($name)) {
                    Write-Host ("    {0,-10} {1}" -f $name, ([string]$nav.verification.md5[$name]).Substring(0, 12))
                }
            }
        }
    } elseif ($nav) {
        Write-Host ("Navigation burst: {0}" -f $nav.status)
    }
    if ($r.headless) {
        $h = $r.headless
        Write-Host ''
        Write-Host 'Headless CLI (same exe, isolated profiles)'
        $probeRunsText = (@($h.probe.runs | ForEach-Object { '{0:F0}' -f $_.wall_ms }) -join ', ')
        Write-Host ("  probe        : median {0:F1} ms (runs: {1}; ok {2}/3)" -f $h.probe.median_ms, $probeRunsText, $h.probe.ok_runs)
        $libRunsText = (@($h.library.runs | ForEach-Object { '{0:F0}' -f $_.wall_ms }) -join ', ')
        Write-Host ("  library      : median {0:F1} ms (runs: {1}; ok {2}/3)" -f $h.library.median_ms, $libRunsText, $h.library.ok_runs)
        if ($null -ne $h.lavfi) {
            Write-Host ("  lavfi 5 s    : ok={0} wall {1:F1} ms | {2}x{3} {4} fps {5}/{6} {7} ms {8} bytes" -f $h.lavfi.ok, $h.lavfi.wall_ms, $h.lavfi.width, $h.lavfi.height, $h.lavfi.fps, $h.lavfi.vcodec, $h.lavfi.acodec, $h.lavfi.duration_ms, $h.lavfi.bytes)
        }
    }
    Write-Host ''
    Write-Host ("safety       : LOCALAPPDATA profile before/after = {0}/{1}; Videos profile = {2}/{3}; leftover spawned pids = [{4}]; ui-data removed = {5}" -f $r.safety.localappdata_profile_exists_before, $r.safety.localappdata_profile_exists_after, $r.safety.videos_profile_exists_before, $r.safety.videos_profile_exists_after, (@($r.safety.leftover_spawned_pids) -join ','), $r.safety.ui_data_removed)
    Write-Host ("outputs      : {0}" -f $r.outputs.bench_json)
    Write-Host ("               {0}" -f $r.outputs.history_json)
    Write-Host ("               {0}" -f $r.outputs.startup_png)
    Write-Host ''
}

exit $exitCode
