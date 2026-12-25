# shot.ps1 <process id> <output folder> <scene>: captures QStar's window, and
# only that window, as Windows draws it. `qstar --screenshots` asks for one per
# scene (see .github/workflows/store-screenshots.yml). Also notes how many console
# windows there are; with 0 for the process, only that.
param([int]$Id, [string]$Out, [string]$Scene)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -Namespace QStarShot -Name Win -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int w, int h, uint flags);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string kind, IntPtr title);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out Rect value, int size);
'@
[void][QStarShot.Win]::SetProcessDPIAware()
$consoles = 0
foreach ($kind in 'ConsoleWindowClass', 'CASCADIA_HOSTING_WINDOW_CLASS') {
  $found = [IntPtr]::Zero
  while (($found = [QStarShot.Win]::FindWindowEx([IntPtr]::Zero, $found, $kind, [IntPtr]::Zero)) -ne [IntPtr]::Zero) {
    if ([QStarShot.Win]::IsWindowVisible($found)) { $consoles++ }
  }
}
Add-Content (Join-Path $Out 'log.txt') "$Scene console windows: $consoles"
if ($Id -eq 0) { return }
$window = (Get-Process -Id $Id).MainWindowHandle
if ($window -eq [IntPtr]::Zero) { throw 'QStar has no window' }
# In front, wholly on the screen, at the size it has (SWP_NOSIZE).
[void][QStarShot.Win]::SetWindowPos($window, [IntPtr]::Zero, 40, 40, 0, 0, 0x0001)
[void][QStarShot.Win]::SetForegroundWindow($window)
Start-Sleep -Milliseconds 700
# 9 = DWMWA_EXTENDED_FRAME_BOUNDS: the window without its shadow.
$r = New-Object QStarShot.Win+Rect
$failed = [QStarShot.Win]::DwmGetWindowAttribute($window, 9, [ref]$r, 16)
if ($failed) { throw "No window bounds ($failed)" }
# Its thin border lets the desktop behind it through.
$edge = 2
$w = $r.Right - $r.Left - 2 * $edge; $h = $r.Bottom - $r.Top - 2 * $edge
$image = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($image)
$g.CopyFromScreen($r.Left + $edge, $r.Top + $edge, 0, 0, $image.Size)
$image.Save((Join-Path $Out "$Scene.png"), [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $image.Dispose()
Add-Content (Join-Path $Out 'log.txt') "$Scene ${w}x$h"
