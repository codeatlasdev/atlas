# TEMPORARY (#271): drives the release app with real input and logs what the window does. Removed before the final head.
# Launch A: the desktop exe alone in a temp dir (no atlas.exe beside it): why "Terminal host not reachable" shows on a bare runner.
# Launch B: target/release, atlas.exe beside atlas-desktop.exe (the installer's layout): every check below.
$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text; using System.Collections.Generic;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct PT { public int X, Y; }
  [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public UIntPtr extra; }
  [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT { public ushort vk, scan; public uint dwFlags, time; public UIntPtr extra; }
  [StructLayout(LayoutKind.Explicit)] public struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public MOUSEINPUT mi; [FieldOffset(8)] public KEYBDINPUT ki; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern uint SendInput(uint n, INPUT[] i, int size);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref PT p);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(PT p);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string cls, string name);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint flags);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out PT p);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint type);
  [DllImport("user32.dll")] public static extern bool GetClipCursor(out RECT r);
  [DllImport("user32.dll")] public static extern bool ClipCursor(IntPtr r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int k);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  public static IntPtr MainOf(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { RECT r; GetWindowRect(h, out r); if (r.R - r.L > 300) { found = h; return false; } } return true; }, IntPtr.Zero);
    return found;
  }
  static void Send(MOUSEINPUT m) { var i = new INPUT[1]; i[0].type = 0; i[0].mi = m; SendInput(1, i, Marshal.SizeOf(typeof(INPUT))); }
  public static void MoveAbs(int x, int y) {
    int w = GetSystemMetrics(0), h = GetSystemMetrics(1);
    Send(new MOUSEINPUT { dx = (int)Math.Ceiling(x * 65535.0 / (w - 1)), dy = (int)Math.Ceiling(y * 65535.0 / (h - 1)), dwFlags = 0x0001 | 0x8000 });
  }
  public static void Button(bool down) { Send(new MOUSEINPUT { dwFlags = down ? 0x0002u : 0x0004u }); }
  public static void Key(ushort vk, bool down) {
    var i = new INPUT[1]; i[0].type = 1; i[0].ki = new KEYBDINPUT { vk = vk, scan = (ushort)MapVirtualKey(vk, 0), dwFlags = down ? 0u : 2u };
    SendInput(1, i, Marshal.SizeOf(typeof(INPUT)));
  }
}
"@
[void][W]::SetProcessDPIAware()
$script:fails = @()
function Say($m) { Write-Host "SNAP-PROBE: $m" }
function Check($name, $ok, $detail) {
  if ($ok) { Say "CHECK $name PASS: $detail" } else { Say "CHECK $name FAIL: $detail"; $script:fails += $name }
}
New-Item -ItemType Directory -Force snap-probe | Out-Null
$scr = [System.Windows.Forms.Screen]::PrimaryScreen
function Shot($name) {
  $b = $scr.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $PWD "snap-probe/$name.png")); $g.Dispose(); $bmp.Dispose()
  Say "screenshot $name.png"
}
function Hit($h, $x, $y) { [int64][W]::SendMessage($h, 0x84, [IntPtr]::Zero, [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))) }
function Under($x, $y) { $p = New-Object W+PT; $p.X = $x; $p.Y = $y; [W]::WindowFromPoint($p) }
function WRect($h) { $r = New-Object W+RECT; [void][W]::GetWindowRect($h, [ref]$r); $r }
function RS($r) { "($($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T))" }
function Close2($a, $b, $tol) { [Math]::Abs($a - $b) -le $tol }
function SameRect($a, $b, $tol) { (Close2 $a.L $b.L $tol) -and (Close2 $a.T $b.T $tol) -and (Close2 $a.R $b.R $tol) -and (Close2 $a.B $b.B $tol) }
function WaitFor($what, [scriptblock]$cond, $secs = 10) {
  for ($i = 0; $i -lt $secs * 5; $i++) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 200 }
  Say "timed out waiting for: $what"; return $false
}
function MoveTo($x, $y) { [W]::MoveAbs($x, $y); Start-Sleep -Milliseconds 150 }
function Click($x, $y) {
  MoveTo ($x - 25) ($y + 10); MoveTo $x $y; MoveTo ($x + 1) $y; Start-Sleep -Milliseconds 300
  [W]::Button($true); Start-Sleep -Milliseconds 120; [W]::Button($false); Start-Sleep -Milliseconds 700
}
function BringTop($h) {
  [void][W]::ShowWindow($h, 9)
  [void][W]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x0003)   # TOPMOST, NOSIZE | NOMOVE
  [void][W]::SetWindowPos($h, [IntPtr](-2), 0, 0, 0, 0, 0x0003)   # back to NOTOPMOST, still on top
  Start-Sleep -Milliseconds 500
}
function Drag($h, $x, $y, $dx, $dy, $how = 'abs', $from = 'below') {
  [void][W]::ClipCursor([IntPtr]::Zero)
  if ($from -eq 'above') { MoveTo $x ($y - 3) } else { MoveTo ($x) ($y + 15) }
  MoveTo $x $y; Start-Sleep -Milliseconds 300
  $pc = New-Object W+PT; [void][W]::GetCursorPos([ref]$pc)
  Say "before the press (from $from): cursor($($pc.X),$($pc.Y)); $(Answers $h $pc.X $pc.Y)"
  [W]::Button($true); Start-Sleep -Milliseconds 300
  $steps = @()
  for ($i = 1; $i -le 10; $i++) {
    $tx = $x + [int]($dx * $i / 10); $ty = $y + [int]($dy * $i / 10)
    if ($how -eq 'set') { [void][W]::SetCursorPos($tx, $ty); Start-Sleep -Milliseconds 150 } else { MoveTo $tx $ty }
    $c = New-Object W+PT; [void][W]::GetCursorPos([ref]$c)
    $k = New-Object W+RECT; [void][W]::GetClipCursor([ref]$k)
    $steps += "to($tx,$ty) cursor($($c.X),$($c.Y)) clip$(RS $k) lbutton=$(([W]::GetAsyncKeyState(1) -band 0x8000) -ne 0) window $(RS (WRect $h))"
  }
  Start-Sleep -Milliseconds 300; [W]::Button($false); Start-Sleep -Milliseconds 800
  [void][W]::ClipCursor([IntPtr]::Zero)
  Say "drag ($how) steps:`nSNAP-PROBE:   $($steps -join "`nSNAP-PROBE:   ")"
}
function Answers($h, $x, $y) {
  $u = Under $x $y
  "point ($x,$y): top-level answers $(Hit $h $x $y); window under '$([W]::Class($u))' answers $(Hit $u $x $y)"
}
function Geo($h) {
  $cr = New-Object W+RECT; [void][W]::GetClientRect($h, [ref]$cr)
  $o = New-Object W+PT; [void][W]::ClientToScreen($h, [ref]$o)
  $s = [W]::GetDpiForWindow($h) / 96.0
  # WindowControls.svelte: close, maximize, minimize are 46 CSS px each from the right edge, 48 CSS px tall.
  @{ s = $s; cw = $cr.R; ch = $cr.B
     max = @([int]($o.X + $cr.R - 69 * $s), [int]($o.Y + 24 * $s))
     min = @([int]($o.X + $cr.R - 115 * $s), [int]($o.Y + 24 * $s))
     close = @([int]($o.X + $cr.R - 23 * $s), [int]($o.Y + 24 * $s))
     mid = @([int]($o.X + $cr.R / 2), [int]($o.Y + $cr.B / 2)) }
}
function Launch($exe, $logs) {
  $p = Start-Process $exe -PassThru
  Say "started $exe pid $($p.Id)"
  $h = [IntPtr]::Zero
  for ($i = 0; $i -lt 90 -and $h -eq [IntPtr]::Zero; $i++) {
    Start-Sleep 1
    if ($p.HasExited) { Say "app exited early, code $($p.ExitCode)"; return $null }
    $h = [W]::MainOf($p.Id)
  }
  if ($h -eq [IntPtr]::Zero) { Say "no visible main window after 90 s"; return $null }
  @{ p = $p; h = $h }
}
function Collect($tag) {
  foreach ($f in 'desktop/app.log', 'hostd.log') {
    $src = Join-Path $HOME ".atlas/$f"
    if (Test-Path $src) {
      $dst = "snap-probe/$tag-" + ($f -replace '/', '-')
      Copy-Item $src $dst
      Say "---- $tag $f (last 25 lines) ----"
      Get-Content $src -Tail 25 | ForEach-Object { Write-Host "SNAP-PROBE-LOG[$tag $f]: $_" }
    } else { Say "${tag}: no $src" }
  }
}

Say "OS $([Environment]::OSVersion.VersionString) ($((Get-CimInstance Win32_OperatingSystem).Caption))"
Say "WebView2 runtime $((Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv)"
Say "screen $($scr.Bounds.Width)x$($scr.Bounds.Height), work area $($scr.WorkingArea)"

# ---- Launch A: no atlas.exe beside the app -------------------------------------------------------------------------
$bare = Join-Path $env:RUNNER_TEMP 'atlas-bare'
New-Item -ItemType Directory -Force $bare | Out-Null
Copy-Item (Join-Path $PWD 'target/release/atlas-desktop.exe') $bare
Say "launch A: $(Get-ChildItem $bare | ForEach-Object Name) only; atlas.exe beside it: $(Test-Path (Join-Path $bare 'atlas.exe')); ~/.atlas/bin/atlas.exe: $(Test-Path (Join-Path $HOME '.atlas/bin/atlas.exe'))"
$a = Launch (Join-Path $bare 'atlas-desktop.exe')
if ($a) {
  Start-Sleep 25
  Shot 'A-no-cli'
  Collect 'A'
  Stop-Process -Id $a.p.Id -Force -ErrorAction SilentlyContinue
  Get-Process atlas, atlas-desktop -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep 3
}
Remove-Item (Join-Path $HOME '.atlas/desktop/app.log') -ErrorAction SilentlyContinue

# ---- Launch B: the installer's layout ------------------------------------------------------------------------------
$exe = Join-Path $PWD 'target/release/atlas-desktop.exe'
Say "launch B: atlas.exe beside the app: $(Test-Path (Join-Path $PWD 'target/release/atlas.exe'))"
$b = Launch $exe
if (-not $b) { Say "FAIL cannot test without a window"; exit 1 }
$h = $b.h; $p = $b.p
Say "main window $h class $([W]::Class($h)) zoomed=$([W]::IsZoomed($h))"
Start-Sleep 20
Shot 'B-start'
Collect 'B'

# A known restored geometry that fits the 1024x768 screen (the first launch maximizes because 1280x820 does not fit).
BringTop $h
[void][W]::SetWindowPos($h, [IntPtr]::Zero, 6, 4, 1010, 700, 0x0014)   # NOZORDER | NOACTIVATE
Start-Sleep 2
$R0 = WRect $h
$g0 = Geo $h
$child = [W]::FindWindowEx($h, [IntPtr]::Zero, 'AtlasMaximizeButton', $null)
Check '0 setup' (($child -ne [IntPtr]::Zero) -and -not [W]::IsZoomed($h)) "restored window $(RS $R0), child window found=$($child -ne [IntPtr]::Zero), dpi scale $($g0.s)"
$cr0 = WRect $child
Say "child rect restored $(RS $cr0); expected button centre ($($g0.max -join ',')), child centre ($([int](($cr0.L + $cr0.R) / 2)),$([int](($cr0.T + $cr0.B) / 2)))"
Check '0 child over the button' ((Close2 (($cr0.L + $cr0.R) / 2) $g0.max[0] 2) -and (Close2 (($cr0.T + $cr0.B) / 2) $g0.max[1] 2)) "WM_NCHITTEST at the button centre = $(Hit (Under $g0.max[0] $g0.max[1]) $g0.max[0] $g0.max[1]) (9 = HTMAXBUTTON)"
Shot '0-restored'

# (1) a real click maximizes, a second restores
Click $g0.max[0] $g0.max[1]
$z = WaitFor 'IsZoomed' { [W]::IsZoomed($h) } 5
$R1 = WRect $h; $wa = $scr.WorkingArea
Say "after click 1: IsZoomed=$z window $(RS $R1), work area ($($wa.Left),$($wa.Top) $($wa.Width)x$($wa.Height))"
Check '1a click maximizes' ($z -and (Close2 $R1.L $wa.Left 16) -and (Close2 $R1.T $wa.Top 16) -and (Close2 ($R1.R - $R1.L) $wa.Width 32) -and (Close2 ($R1.B - $R1.T) $wa.Height 32)) "IsZoomed=$z, rect $(RS $R1) vs work area ($($wa.Width)x$($wa.Height)) within the frame's invisible border"
Start-Sleep 1.5
Shot '1a-maximized'
# (2) the child followed the page's button
$g1 = Geo $h
$cr1 = WRect $child
$c1 = @([int](($cr1.L + $cr1.R) / 2), [int](($cr1.T + $cr1.B) / 2))
Say "button centre moved from ($($g0.max -join ',')) to ($($g1.max -join ',')); child window $(RS $cr1), visible=$([W]::IsWindowVisible($child))"
Check '2a child follows the button' ([W]::IsWindowVisible($child) -and (Close2 $c1[0] $g1.max[0] 2) -and (Close2 $c1[1] $g1.max[1] 2)) "child centre ($($c1 -join ',')) = expected ($($g1.max -join ','))"
$uNew = [W]::Class((Under $g1.max[0] $g1.max[1])); $hNew = Hit (Under $g1.max[0] $g1.max[1]) $g1.max[0] $g1.max[1]
Check '2b hit test at the new centre' (($uNew -eq 'AtlasMaximizeButton') -and ($hNew -eq 9)) "window under '$uNew' answers $hNew"
# The old and the new rectangle overlap (the buttons moved 16 px): the old rectangle's own left edge is outside the new one.
$oldEdge = @(($cr0.L + 3), $g0.max[1])
$uOld = [W]::Class((Under $oldEdge[0] $oldEdge[1]))
Check '2c old spot is the page again' ($uOld -ne 'AtlasMaximizeButton') "window under the old rectangle's left edge ($($oldEdge -join ',')), outside the new one (child now $(RS $cr1)), is '$uOld'"
Click $g1.max[0] $g1.max[1]
$z2 = WaitFor 'restored' { -not [W]::IsZoomed($h) } 5
Start-Sleep 1.5
$R2 = WRect $h
Say "after click 2: IsZoomed=$([W]::IsZoomed($h)) window $(RS $R2) (before: $(RS $R0))"
Check '1b second click restores' ($z2 -and (SameRect $R2 $R0 2)) "rect $(RS $R2) = previous $(RS $R0)"
$g2 = Geo $h; $cr2 = WRect $child
Check '2d child back over the restored button' ((Close2 (($cr2.L + $cr2.R) / 2) $g2.max[0] 2) -and (Close2 (($cr2.T + $cr2.B) / 2) $g2.max[1] 2)) "child $(RS $cr2), expected centre ($($g2.max -join ','))"
Shot '1b-restored'

# (3) F11: click in the page for focus, then F11
Click $g2.mid[0] $g2.mid[1]
Say "foreground window is the app: $([W]::GetForegroundWindow() -eq $h)"
[W]::Key(0x7A, $true); Start-Sleep -Milliseconds 80; [W]::Key(0x7A, $false)
$mon = $scr.Bounds
$fs = WaitFor 'fullscreen' { $r = WRect $h; ($r.R - $r.L) -ge $mon.Width -and ($r.B - $r.T) -ge $mon.Height } 8
Start-Sleep 1.5
$RF = WRect $h
Say "after F11: window $(RS $RF), screen $($mon.Width)x$($mon.Height)"
Check '3a F11 went fullscreen' $fs "window $(RS $RF)"
$visF = [W]::IsWindowVisible($child); $uF = [W]::Class((Under $g2.max[0] $g2.max[1]))
Check '3b child hidden in fullscreen' ((-not $visF) -and ($uF -ne 'AtlasMaximizeButton')) "child visible=$visF, window under the old point is '$uF'"
Shot '3-fullscreen'
[W]::Key(0x7A, $true); Start-Sleep -Milliseconds 80; [W]::Key(0x7A, $false)
$back = WaitFor 'leave fullscreen' { $r = WRect $h; ($r.R - $r.L) -lt $mon.Width } 8
Start-Sleep 2
$g3 = Geo $h; $cr3 = WRect $child
$uB = [W]::Class((Under $g3.max[0] $g3.max[1]))
Check '3c child back after fullscreen' ($back -and [W]::IsWindowVisible($child) -and ($uB -eq 'AtlasMaximizeButton') -and (Close2 (($cr3.L + $cr3.R) / 2) $g3.max[0] 2)) "left fullscreen=$back, window $(RS (WRect $h)), child visible=$([W]::IsWindowVisible($child)) $(RS $cr3), window under the button '$uB'"
Shot '3c-after-fullscreen'

# (4) resize from the top edge. The window is 1010x730 (the minimum outer size is about 1008x696, so a drag that shrinks
# the height by 25 has room). Without the button's window the WebView covers client rows 0..: only the 1 px non-client border
# above the client area (screen row T) and the corners are the window's, so the controls are measured at row T and at T+2.
function Reset() { BringTop $h; [void][W]::SetWindowPos($h, [IntPtr]::Zero, 6, 4, 1010, 730, 0x0014); Start-Sleep 2 }
function Height() { $r = WRect $h; $r.B - $r.T }
Reset
$R4 = WRect $h; $g4 = Geo $h
$ctrlX = [int](($R4.L + $R4.R) / 2)
Say "child window rect $(RS (WRect $child)) (its top is client row 0, screen row $((WRect $child).T))"
foreach ($dy in 0, 2) {
  Say "control row T+$($dy): $(Answers $h $ctrlX ($R4.T + $dy))"
  Say "over the button, row T+$($dy): $(Answers $h $g4.max[0] ($R4.T + $dy))"
}
Say "corner, row T+2: $(Answers $h ($R4.R - 2) ($R4.T + 2))"
$res = @{}
function TryTop($name, $x) {
  Reset
  $Ra = WRect $h; $h0 = Height
  Drag $h $x $Ra.T 0 25 'abs' 'below'
  $res[$name] = $h0 - (Height)
  Say "$($name): x=$x height $h0 -> $(Height) (shrank $($res[$name]))"
}
TryTop 'control T' $ctrlX
foreach ($x in 700, 800, 860, 871, 873, 880, 900, 939, 980) { TryTop "x$x" $x }
# the same with the button's window hidden by the driver (the page re-shows it only when it reports again)
[void][W]::ShowWindow($child, 0)
foreach ($x in 880, 939) { TryTop "x$x child hidden" $x }
[void][W]::ShowWindow($child, 5)
# Baseline in the same process: destroy the button's window altogether (WM_CLOSE reaches DestroyWindow through its default
# procedure; the page reports again only on a change, and nothing changes while this runs).
[void][W]::SendMessage($child, 0x10, [IntPtr]::Zero, [IntPtr]::Zero); Start-Sleep -Milliseconds 800
$gone = [W]::FindWindowEx($h, [IntPtr]::Zero, 'AtlasMaximizeButton', $null) -eq [IntPtr]::Zero
Say "button window destroyed: $gone; window under the old button centre: '$([W]::Class((Under $g4.max[0] ($R4.T + 20))))'"
foreach ($x in 880, 939, 980) { TryTop "x$x no child window" $x }
Check '4a top border away from the button resizes (control, row T)' ($res['control T'] -ge 15) "shrank $($res['control T']) px"
Check '4b top border over the maximize button resizes (row T)' ($res['x939'] -ge 15) "x=939 (the button) shrank $($res['x939']) px; with its window hidden $($res['x939 child hidden']) px; x=880 $($res['x880']) px, hidden $($res['x880 child hidden']) px; with NO child window at all: x=880 $($res['x880 no child window']) px, x=939 $($res['x939 no child window']) px, x=980 $($res['x980 no child window']) px; x=700 $($res['x700']) px, 800 $($res['x800']) px, 860 $($res['x860']) px, 871 $($res['x871']) px, 873 $($res['x873']) px, 900 $($res['x900']) px, 980 $($res['x980']) px"

Shot '4b-after-top-edge-drag'
Reset
$R6 = WRect $h
Drag $h ($R6.R - 2) ($R6.T + 2) 0 25
$R7 = WRect $h
Check '4d top-right corner drag resizes' (($R6.B - $R6.T) - ($R7.B - $R7.T) -ge 15) "size $(RS $R6) -> $(RS $R7)"
Shot '4d-after-corner-drag'
Reset

# the flyout once more, with the real cursor on the button
$g8 = Geo $h
MoveTo ($g8.max[0] - 30) ($g8.max[1] + 20); MoveTo $g8.max[0] $g8.max[1]; MoveTo ($g8.max[0] + 1) $g8.max[1]; Start-Sleep 4
Shot '6-flyout'
MoveTo ($g8.mid[0]) ($g8.mid[1]); Start-Sleep 1

# (5) minimize and close are still page buttons
Click $g8.min[0] $g8.min[1]
$ic = WaitFor 'IsIconic' { [W]::IsIconic($h) } 5
Check '5a minimize button' $ic "IsIconic=$([W]::IsIconic($h))"
Shot '5a-minimized'
BringTop $h; Start-Sleep 1.5
Check '5b restored from minimize' (-not [W]::IsIconic($h)) "IsIconic=$([W]::IsIconic($h)), window $(RS (WRect $h)), under the close button: '$([W]::Class((Under (Geo $h).close[0] (Geo $h).close[1])))'"
$g9 = Geo $h
Click $g9.close[0] $g9.close[1]
[void](WaitFor 'window hidden or process gone' { (-not [W]::IsWindowVisible($h)) -or $p.HasExited } 8)
$vis = [W]::IsWindowVisible($h); $alive = -not $p.HasExited
Check '5c close button' ((-not $vis) -or (-not $alive)) "window visible=$vis, process alive=$alive (close hides to the tray while a tray exists, else quits)"
Shot '5c-closed'

Collect 'B-end'
Get-Process atlas, atlas-desktop -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
# Always 0: the job must go on to save its cache and upload the screenshots; the verdict is in the log.
if ($script:fails.Count) { Say "FAILED: $($script:fails -join '; ')" } else { Say "ALL CHECKS PASSED" }
exit 0
