# TEMPORARY (#271): launches the release app, asks the window under the maximize button what it is (WM_NCHITTEST,
# HTMAXBUTTON = 9), then moves the real mouse there and screenshots the desktop. Removed before the final head.
$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text; using System.Collections.Generic;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct PT { public int X, Y; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref PT p);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(PT p);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  public static IntPtr MainOf(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { RECT r; GetWindowRect(h, out r); if (r.R - r.L > 300) { found = h; return false; } } return true; }, IntPtr.Zero);
    return found;
  }
  public static List<string> Visible() {
    var l = new List<string>();
    EnumWindows((h, x) => { if (IsWindowVisible(h)) { uint p; GetWindowThreadProcessId(h, out p); RECT r; GetWindowRect(h, out r); l.Add(Class(h) + " pid=" + p + " " + r.L + "," + r.T + " " + (r.R - r.L) + "x" + (r.B - r.T)); } return true; }, IntPtr.Zero);
    return l;
  }
}
"@
[void][W]::SetProcessDPIAware()
function Hit($h, $x, $y) { [int64][W]::SendMessage($h, 0x84, [IntPtr]::Zero, [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))) }
function Say($m) { Write-Host "SNAP-PROBE: $m" }

Say "OS $([Environment]::OSVersion.VersionString) ($((Get-CimInstance Win32_OperatingSystem).Caption))"
$wv = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv
Say "WebView2 runtime $wv"
Add-Type -AssemblyName System.Windows.Forms
$scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
Say "screen $($scr.Width)x$($scr.Height)"

$exe = Join-Path $PWD 'target/release/atlas-desktop.exe'
$p = Start-Process $exe -PassThru
Say "started pid $($p.Id)"
$hwnd = [IntPtr]::Zero
for ($i = 0; $i -lt 60 -and $hwnd -eq [IntPtr]::Zero; $i++) {
  Start-Sleep 1
  if ($p.HasExited) { Say "app exited early, code $($p.ExitCode)"; exit 1 }
  $hwnd = [W]::MainOf($p.Id)
}
if ($hwnd -eq [IntPtr]::Zero) { Say "no visible main window after 60 s"; exit 1 }
Say "main window $hwnd class $([W]::Class($hwnd)) zoomed=$([W]::IsZoomed($hwnd))"

$matched = $false
for ($i = 0; $i -lt 30 -and -not $matched; $i++) {
  Start-Sleep 3
  $cr = New-Object W+RECT; [void][W]::GetClientRect($hwnd, [ref]$cr)
  $o = New-Object W+PT; [void][W]::ClientToScreen($hwnd, [ref]$o)
  $dpi = [W]::GetDpiForWindow($hwnd); $s = $dpi / 96.0
  # WindowControls.svelte: three 46 CSS px buttons end at the right edge, 48 CSS px tall; maximize is the middle one.
  $mx = [int]($o.X + $cr.R - 69 * $s); $my = [int]($o.Y + 24 * $s)
  $nx = [int]($o.X + $cr.R - 115 * $s)   # minimize, the control point
  $pt = New-Object W+PT; $pt.X = $mx; $pt.Y = $my
  $under = [W]::WindowFromPoint($pt)
  $cls = [W]::Class($under)
  $ans = Hit $under $mx $my
  $top = Hit $hwnd $mx $my
  $pt2 = New-Object W+PT; $pt2.X = $nx; $pt2.Y = $my
  $under2 = [W]::WindowFromPoint($pt2)
  $ans2 = Hit $under2 $nx $my
  Say "try $i dpi=$dpi client=$($cr.R)x$($cr.B) maximize@($mx,$my): window under = '$cls', WM_NCHITTEST = $ans (HTMAXBUTTON=9); top-level answers $top; minimize@($nx,$my): window under = '$([W]::Class($under2))', answers $ans2"
  if ($ans -eq 9) { $matched = $true }
}
Say "RESULT maximize answered HTMAXBUTTON: $matched"

$before = [W]::Visible()
[W]::SetCursorPos($mx - 30, $my + 20) | Out-Null; Start-Sleep -Milliseconds 300
[W]::SetCursorPos($mx, $my) | Out-Null
foreach ($d in 1, -1, 2, -2) { [W]::mouse_event(1, $d, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 120 }
Start-Sleep 4
$after = [W]::Visible()
Say "visible top-level windows that appeared after hovering the button:"
Compare-Object $before $after | Where-Object { $_.SideIndicator -eq '=>' } | ForEach-Object { Say "  + $($_.InputObject)" }
$bmp = New-Object System.Drawing.Bitmap $scr.Width, $scr.Height
$g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
New-Item -ItemType Directory -Force snap-probe | Out-Null
$bmp.Save((Join-Path $PWD 'snap-probe/hover.png'))
Say "screenshot saved (cursor at $mx,$my)"
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
exit 0
