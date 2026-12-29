# Uses capta with real keys and clicks on a real Windows desktop: captures of a
# button in a window of its own, the tray menu, the preview and the editor with
# Korean typed into it. The Korean keyboard has to be installed.
# Pictures of the screen and both logs go to .tmp/windows.
# It replaces the clipboard and capta's settings and adds to the capture
# library, so run it only on a machine that is thrown away, such as a CI runner.
param([Parameter(Mandatory)][switch]$Isolated)
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'target/debug/capta.exe'
$data = Join-Path $env:LOCALAPPDATA 'capta'
$out = Join-Path $root '.tmp/windows'
New-Item -ItemType Directory -Force $out, $data | Out-Null
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Threading;
public static class Win {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string name, IntPtr title);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr owner);
  [DllImport("user32.dll")] public static extern bool CloseClipboard();
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint message, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint process);
  [DllImport("user32.dll")] static extern IntPtr GetKeyboardLayout(uint thread);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint message, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);
  [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
  // Ask a window to use the Korean keyboard, as the language bar does.
  public static void UseKorean(IntPtr h) { PostMessage(h, 0x50, IntPtr.Zero, (IntPtr)0x04120412); }
  public static bool IsKorean(IntPtr h) {
    uint p; return (GetKeyboardLayout(GetWindowThreadProcessId(h, out p)).ToInt64() & 0xffff) == 0x412;
  }
  // A key with its place on the keyboard, which the input method needs.
  // SendKeys would send finished characters.
  static void Key(byte key, uint up) { keybd_event(key, (byte)MapVirtualKey(key, 0), up, UIntPtr.Zero); Thread.Sleep(30); }
  public static void Press(byte key, byte held) {
    if (held != 0) Key(held, 0);
    Key(key, 0); Key(key, 2);
    if (held != 0) Key(held, 2);
    Thread.Sleep(50);
  }
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int what, out RECT r, int size);
  public static uint InFront() { uint p; GetWindowThreadProcessId(GetForegroundWindow(), out p); return p; }
  public static bool Shown(string name) { return IsWindowVisible(FindWindow(name, IntPtr.Zero)); }
  // What can be seen of a window, without its wide invisible borders.
  public static RECT Frame(IntPtr h) { RECT r; DwmGetWindowAttribute(h, 9, out r, 16); return r; }
  static uint Scaled(int at, int size) { return (uint)((at * 65536L + size - 1) / size); }
  // Movements that the mouse hook sees, unlike those of SetCursorPos.
  public static void Move(int x, int y) {
    mouse_event(0x8001, Scaled(x, GetSystemMetrics(0)), Scaled(y, GetSystemMetrics(1)), 0, UIntPtr.Zero); Thread.Sleep(40);
  }
  static void Button(uint flags) { mouse_event(flags, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(40); }
  public static void WheelDown() { mouse_event(0x0800, 0, 0, unchecked((uint)-120), UIntPtr.Zero); }
  public static void Click(int x, int y) { Move(x, y); Button(2); Button(4); }
  public static void RightClick(int x, int y) { Move(x, y); Button(8); Button(16); }
  public static void Drag(int x, int y, int toX, int toY) {
    Move(x, y); Button(2); Move((x + toX) / 2, (y + toY) / 2); Move(toX, toY); Button(4);
  }
}
'@

function Keys([string]$keys) { [Windows.Forms.SendKeys]::SendWait($keys) }

# The overlay, the countdown and the preview are not in it, because capta keeps
# them out of copies of the screen.
function Picture([string]$name) {
  $screen = [Windows.Forms.SystemInformation]::VirtualScreen
  $picture = [Drawing.Bitmap]::new($screen.Width, $screen.Height)
  $graphics = [Drawing.Graphics]::FromImage($picture)
  $graphics.CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
  $picture.Save((Join-Path $out "$name.png"))
  $graphics.Dispose()
  $picture.Dispose()
}

function Until([string]$what, [scriptblock]$check, [int]$seconds = 15) {
  $end = [DateTime]::UtcNow.AddSeconds($seconds)
  while (-not (& $check)) {
    if ([DateTime]::UtcNow -gt $end) { throw "Not after $seconds s: $what" }
    Start-Sleep -Milliseconds 50
  }
  Write-Host "ok  $what"
}

# Wait for a line in one of capta's logs after those already waited for, and
# stop at an error in it.
$read = @{ capta = 0; editor = 0 }
function Logged([string]$log, [string]$pattern) {
  Until "$log.log: $pattern" {
    $lines = @(Get-Content (Join-Path $data "$log.log") -ErrorAction Ignore)
    if ($lines -cmatch ' ERROR ' -notmatch 'copying to the clipboard') { throw "$log.log has an error" }
    for ($i = $read[$log]; $i -lt $lines.Count; $i++) {
      if ($lines[$i] -match $pattern) { $read[$log] = $i + 1; return $true }
    }
    $false
  }
}

# Keep the desktop run independent of live GitHub releases and notifications.
function Settings([string]$text) {
  Set-Content (Join-Path $data 'settings.toml') "automatic_updates = false`n$text"
}

# A control of another program by its name, as a screen reader finds it.
function Control([IntPtr]$window, [string]$name) {
  $by = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name)
  try { [Windows.Automation.AutomationElement]::FromHandle($window).FindFirst('Descendants', $by) } catch {}
}
function Press([IntPtr]$window, [string]$name, [switch]$Right) {
  Until "'$name' is there" { Control $window $name }
  $r = (Control $window $name).Current.BoundingRectangle
  $x, $y = [int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2)
  if ($Right) { [Win]::RightClick($x, $y) } else { [Win]::Click($x, $y) }
}

# The window to capture. It counts the clicks that reach its button.
$target = [hashtable]::Synchronized(@{ clicks = 0; at = $null })
$space = [RunspaceFactory]::CreateRunspace()
$space.ApartmentState = 'STA'
$space.Open()
$window = [PowerShell]::Create()
$window.Runspace = $space
[void]$window.AddScript({
    param($target)
    $form = [Windows.Forms.Form]@{ Text = 'Target'; StartPosition = 'Manual'; Location = '100, 60'; Size = '420, 300' }
    $target.form = $form
    $button = [Windows.Forms.Button]@{ Text = 'Click'; Location = '60, 50'; Size = '200, 100' }
    $button.Add_Click({ $target.clicks++ })
    # A distinctive patch inside a real right-click menu, away from its edges.
    $popup = [Windows.Forms.ContextMenuStrip]::new()
    # A menu sizes an empty panel down to zero unless it has a minimum.
    $patch = [Windows.Forms.Panel]@{ MinimumSize = '80, 40'; BackColor = 'DeepPink' }
    $item = [Windows.Forms.ToolStripControlHost]::new($patch)
    $item.AutoSize = $false
    $item.Size = $patch.MinimumSize
    [void]$popup.Items.Add($item)
    $patch.Add_Paint({
        $middle = [Drawing.Point]::new($patch.ClientSize.Width / 2, $patch.ClientSize.Height / 2)
        $target.patch = $patch.PointToScreen($middle)
      })
    $popup.Add_Closed({ $target.patch = $null })
    $target.popup = $popup
    $button.ContextMenuStrip = $popup
    # Each row encodes its document position. One wheel notch moves 32 rows.
    $strip = [Windows.Forms.Panel]@{ Location = '60, 160'; Size = '200, 80' }
    $target.offset = 0
    $strip.Add_MouseWheel({
        if ($_.Delta -lt 0) {
          $target.offset = 32
          $strip.Refresh()
        }
      })
    $strip.Add_Paint({
        $g = $_.Graphics
        for ($row = 0; $row -lt 80; $row++) {
          $brush = [Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(24, ($row + $target.offset), 230))
          $g.FillRectangle($brush, 0, $row, 200, 1)
          $brush.Dispose()
        }
        $target.strip = $strip.RectangleToScreen($strip.ClientRectangle)
        $target.painted = $target.offset
      })
    $form.Controls.Add($strip)
    $form.Controls.Add($button)
    $form.Add_Shown({ $target.at = $button.RectangleToScreen($button.ClientRectangle); $form.Activate() })
    [void]$form.ShowDialog()
  }).AddArgument($target)
[void]$window.BeginInvoke()
Until 'the window to capture' { $target.at }
$at = $target.at
$x, $y = ($at.X + 100), ($at.Y + 50)
# What the log says about a copy.
function Copy-Of([int]$left, [int]$top, [int]$width, [int]$height) {
  "copied Rect { left: $left, top: $top, right: $($left + $width), bottom: $($top + $height) } "
}
$button = Copy-Of $at.X $at.Y 200 100

# After every way out of a capture, clicks reach the programs again.
function Free {
  Until 'the overlay is gone' { -not [Win]::Shown('capta.overlay') }
  $before = $target.clicks
  [Win]::Click($x, $y)
  Until 'a click reaches the button' { $target.clicks -eq $before + 1 }
}
function Start-Capture([switch]$Delayed) {
  if (-not $Delayed) { [Win]::Press(0x2C, 0) } # VK_SNAPSHOT (Print Screen)
  Logged 'capta' 'capture started'
  Until 'the overlay is there' { [Win]::Shown('capta.overlay') }
  Start-Sleep -Milliseconds 600 # to find what is under the pointer
}
# The rest of a capture: `act` finishes it, and `wanted` is in the log then.
function Finish([string]$what, [scriptblock]$act, [string]$wanted, [switch]$Covered) {
  Write-Host "--  $what"
  $before = $target.clicks
  & $act
  Logged 'capta' $wanted
  if ($target.clicks -ne $before) { throw 'a click of the capture reached the button' }
  if (-not $Covered) { Free }
  if ($wanted -like 'copied*') { Logged 'capta' 'saved to the library' }
}
# The icon is new, so Windows keeps it behind the arrow.
function Menu {
  $hidden = 'TopLevelWindowForOverflowXamlIsland'
  # Windows can leave this panel open after Check for updates.
  if (-not [Win]::Shown($hidden)) {
    Press ([Win]::FindWindow('Shell_TrayWnd', 0)) 'Show Hidden Icons'
  }
  Until 'the hidden icons' { [Win]::Shown($hidden) }
  Press ([Win]::FindWindow($hidden, 0)) 'capta: Print Screen to capture' -Right
  Until 'the tray menu' { [Win]::Shown('#32768') }
}
function Preview { Until 'the preview is there' { [Win]::Shown('capta.preview') } }
function Open-Preview {
  Preview
  $r = [Win]::Frame([Win]::FindWindow('capta.preview', 0))
  [Win]::Click(($r.l + $r.r) / 2, ($r.t + $r.b) / 2)
}
function Editor {
  Logged 'editor' 'editor started'
  $script:editor = Get-Process capta | Where-Object Id -ne $tray.Id
  Until 'the editor is in front' { [Win]::InFront() -eq $editor.Id }
  Start-Sleep 2
}

Settings "delay_seconds = 1"
try {
  # As at a sign-in, capta is there before the taskbar.
  Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon' AutoRestartShell 0
  Stop-Process -Name explorer -Force
  Until 'the taskbar is gone' { [Win]::FindWindow('Shell_TrayWnd', 0) -eq 0 }
  $tray = Start-Process $exe -PassThru
  Logged 'capta' 'capta \S+ started'
  Start-Process explorer
  Until 'the taskbar is there' { [Win]::Shown('Shell_TrayWnd') }
  [Win]::Move($x, $y)

  Start-Capture
  Finish 'a click' { [Win]::Click($x, $y) } $button
  Preview
  Start-Capture
  Finish 'Enter, with the preview still there' { Keys '{ENTER}' } $button
  Preview
  Start-Capture
  Finish 'a drag' { [Win]::Drag(150, 120, 349, 269) } (Copy-Of 150 120 200 150)
  Start-Capture
  Finish 'Esc' { Keys '{ESC}' } 'capture ended: Cancelled'
  Start-Capture
  Finish 'a right click' { [Win]::RightClick($x, $y) } 'capture ended: Cancelled'
  foreach ($n in 1, 2) {
    Start-Capture
    Keys 'd'
    Until 'the countdown is there' { [Win]::Shown('capta.countdown') }
    Start-Capture -Delayed
    if ([Win]::Shown('capta.countdown')) { throw 'the countdown is still there' }
    Finish "a delayed capture, $n" { Keys '{ENTER}' } $button
  }

  Write-Host '--  a capture while another program holds the clipboard'
  Start-Capture
  if (-not [Win]::OpenClipboard(0)) { throw 'the clipboard is in use' }
  [Win]::Click($x, $y)
  Logged 'capta' 'copying to the clipboard'
  [void][Win]::CloseClipboard()
  Logged 'capta' 'saved to the library'
  Free

  # Print Screen should freeze the menu with the default settings. Close it
  # before dragging so a fresh desktop copy at the end would fail this test.
  [Win]::RightClick($x, $y)
  Until 'the context menu is open' { $target.patch }
  Start-Sleep -Milliseconds 500
  $point = $target.patch
  # Compare against the menu as actually painted on the desktop. Check that
  # this pixel belongs to the patch before using it as the reference.
  Picture 'menu-open'
  $screen = [Drawing.Bitmap]::new((Join-Path $out 'menu-open.png'))
  $origin = [Windows.Forms.SystemInformation]::VirtualScreen
  $expected = $screen.GetPixel(($point.X - $origin.X), ($point.Y - $origin.Y))
  $screen.Dispose()
  if ($expected.R -lt 200 -or $expected.G -gt 80 -or $expected.B -lt 100) {
    throw "menu patch not visible at $point before Print Screen, saw $expected"
  }
  Start-Capture
  [void]$target.form.BeginInvoke([Action]$target.popup.Hide)
  Until 'the context menu has closed' { $null -eq $target.patch }
  $left, $top = ($point.X - 10), ($point.Y - 10)
  Finish 'a menu frozen before selection' {
    [Win]::Drag($left, $top, $left + 19, $top + 19)
  } (Copy-Of $left $top 20 20)
  Until 'the menu selection is on the clipboard' {
    $script:shot = try { [Windows.Forms.Clipboard]::GetImage() } catch {}
    $null -ne $shot
  }
  try {
    $shot.Save((Join-Path $out 'menu-copy.png'), [Drawing.Imaging.ImageFormat]::Png)
    if ($shot.Width -ne 20 -or $shot.Height -ne 20) { throw "unexpected clipboard size $($shot.Size)" }
    $actual = $shot.GetPixel(10, 10)
    if (($actual.ToArgb() -band 0xffffff) -ne ($expected.ToArgb() -band 0xffffff)) {
      throw "menu pixel at $point was $expected before Print Screen and $actual in the copy"
    }
    Write-Host 'ok  the copied image contains the menu patch'
  } finally { $shot.Dispose() }

  Settings "capture = `"live`"`nadjust_region = true"
  Until 'the scrolling test strip is painted' { $target.strip }
  $stripRect = $target.strip
  foreach ($cancel in $true, $false) {
    Start-Capture
    [Win]::Drag($stripRect.Left, $stripRect.Top, $stripRect.Right - 1, $stripRect.Bottom - 1)
    [Win]::Press(0x53, 0) # S
    Until 'scrolling replaces the selection overlay' {
      [Win]::Shown('capta.scroll') -and [Win]::Shown('capta.scroll.frame') -and -not [Win]::Shown('capta.overlay')
    }
    if ($cancel) {
      [Win]::Press(0x1B, 0)
      Until 'Esc removes the scrolling panel and frame' {
        -not [Win]::Shown('capta.scroll') -and -not [Win]::Shown('capta.scroll.frame')
      }
      Free
      continue
    }
    [Win]::Move($stripRect.Left + 100, $stripRect.Top + 40)
    [Win]::WheelDown()
    Until 'the wheel reaches the source' { $target.painted -eq 32 }
    if (-not [Win]::Shown('capta.scroll.frame')) { throw 'the frame vanished during scrolling' }
    Start-Sleep -Milliseconds 400
    Finish 'a manual scrolling capture' { [Win]::Press(0x0D, 0) } (Copy-Of $stripRect.Left $stripRect.Top 200 80)
    Until 'Enter removes the scrolling panel and frame' {
      -not [Win]::Shown('capta.scroll') -and -not [Win]::Shown('capta.scroll.frame')
    }
    $stitched = [Windows.Forms.Clipboard]::GetImage()
    try {
      if ($stitched.Width -ne 200 -or $stitched.Height -ne 112) { throw "wrong scrolling size $($stitched.Size)" }
      for ($row = 0; $row -lt 112; $row++) {
        foreach ($column in 0, 100, 199) {
          if ($stitched.GetPixel($column, $row).G -ne $row) { throw "wrong scrolling pixel at $column, $row" }
        }
      }
    } finally { $stitched.Dispose() }
  }

  Start-Capture
  [Win]::Drag(150, 120, 349, 269)
  Finish 'a typed size, live' { Keys '{TAB}300{TAB}210{ENTER}{ENTER}' } (Copy-Of 150 120 300 210)
  Picture '1-tray'

  Menu
  Picture '2-menu'
  Finish 'the last region again, from the menu' { Keys 'r' } (Copy-Of 150 120 300 210)

  Write-Host '--  the preview opens the editor'
  Open-Preview
  Editor
  Picture '3-editor'
  $r = [Win]::Frame([Win]::GetForegroundWindow())
  $free = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  if ($r.l -lt $free.Left -or $r.t -lt $free.Top -or $r.r -gt $free.Right -or $r.b -gt $free.Bottom) {
    throw "the editor is at $($r.l), $($r.t) to $($r.r), $($r.b), and the screen has room for $free"
  }

  function Copied([int]$width, [int]$height) {
    [Windows.Forms.Clipboard]::SetText('before')
    Press ([Win]::GetForegroundWindow()) 'Copy'
    Until "an image of $width x $height is on the clipboard" {
      # It fails while the editor is still copying.
      $script:image = try { [Windows.Forms.Clipboard]::GetImage() } catch {}
      $image -and $image.Width -eq $width -and $image.Height -eq $height
    }
  }
  Copied 300 210

  Write-Host '--  switch language without closing the capture'
  $h = [Win]::GetForegroundWindow()
  Press $h '한국어'
  Until 'the tools are in Korean' { Control $h '선택' }
  Picture '3-korean'
  Press $h 'English'
  Until 'the tools are in English again' { Control $h 'Select' }

  Write-Host '--  the preview restores the same minimised editor'
  [void][Win]::ShowWindow($h, 6)
  Until 'the editor is minimised' { [Win]::InFront() -ne $editor.Id }
  Start-Capture
  [Win]::Drag(150, 120, 349, 269)
  Finish 'a new region while minimised' { Keys '{ENTER}' } (Copy-Of 150 120 200 150)
  Open-Preview
  Until 'the same editor shows the new capture' {
    [Win]::InFront() -eq $editor.Id -and [Win]::GetForegroundWindow() -eq $h -and (Control $h '200 × 150 px')
  }
  Copied 200 150

  # The toolbar is in the middle under the region, and the pencil is its second
  # button.
  Start-Capture
  [Win]::Drag(200, 300, 599, 499)
  Finish 'the pencil, while the editor is open' { [Win]::Click(400 - 186 + 88, 500 + 40) } `
    (Copy-Of 200 300 400 200) -Covered
  Until 'the editor is in front again' { [Win]::InFront() -eq $editor.Id }
  Start-Sleep 2
  Picture '4-other'
  Copied 400 200

  Write-Host '--  back from the taskbar'
  $h = [Win]::GetForegroundWindow()
  [void][Win]::ShowWindow($h, 6)
  Until 'the editor is minimised' { [Win]::InFront() -ne $editor.Id }
  Keys '^%{F10}'
  Until 'it is in front again' { [Win]::InFront() -eq $editor.Id }

  Write-Host '--  an edit just before Windows shuts down'
  $r = [Win]::Frame($h)
  Press $h 'Box'
  Until 'the box tool is active' { Control $h 'Line width 3' }
  [Win]::Drag(($r.l + $r.r) / 2 - 50, ($r.t + $r.b) / 2 - 50, ($r.l + $r.r) / 2 + 50, ($r.t + $r.b) / 2 + 50)
  # The shutdown message goes to a separate thread and can overtake the
  # mouse release. Wait for a selected mark, without waiting for autosave.
  Until 'the editor accepted the box' { Control $h 'Delete (Del)' }
  [void][Win]::SendMessage([Win]::FindWindow('capta.editor', 0), 0x16, 1, 0) # WM_ENDSESSION
  Logged 'editor' 'editor closed'
  Keys '^%{F10}'
  Editor
  Picture '5-again'
  Copied 400 200
  $red = 0..199 | ForEach-Object { $image.GetPixel(200, $_) } | Where-Object { $_.R -gt 200 -and $_.G -lt 100 }
  if (-not $red) { throw 'the box is gone' }

  Write-Host '--  Korean in a balloon'
  $h = [Win]::GetForegroundWindow()
  [Win]::UseKorean($h)
  Until 'the Korean keyboard is on' { [Win]::IsKorean($h) }
  # Letters are keys of the two-set keyboard. Capitals are typed with Shift.
  function Letters([string]$letters) {
    foreach ($c in $letters.ToCharArray()) {
      if ([Win]::InFront() -ne $editor.Id) { throw 'the editor is no longer in front' }
      [Win]::Press([byte][char]::ToUpper($c), $(if ([char]::IsUpper($c)) { 0x10 } else { 0 }))
    }
  }
  # The whole text of the balloon that is open, read with Ctrl+A and Ctrl+C.
  function Typed([string]$what, [string]$wanted) {
    Start-Sleep -Milliseconds 300
    [Windows.Forms.Clipboard]::SetText('before')
    [Win]::Press(0x41, 0x11)
    [Win]::Press(0x43, 0x11)
    $script:got = ''
    try {
      Until "$what`: $wanted" {
        $script:got = try { [Windows.Forms.Clipboard]::GetText() } catch {}
        $got -ceq $wanted
      } 5
    } catch { Picture 'wrong-text'; throw "$what is '$got' and not '$wanted'" }
    [Win]::Press(0x23, 0x11) # Ctrl+End, so that nothing is selected
  }
  $r = [Win]::Frame($h)
  $cx, $cy = [int](($r.l + $r.r) / 2), [int](($r.t + $r.b) / 2)
  $tx, $ty = ($cx - 150), ($cy + 20)
  Press $h 'Text'
  [Win]::Click($tx, $ty)
  Start-Sleep -Milliseconds 500
  [Win]::Press(0x15, 0) # the key between Korean and English
  Letters 'gk'
  Start-Sleep -Milliseconds 500
  Picture '6-composing'
  Letters 'srmf dlTek'
  Typed 'two words, with a double consonant' '한글 있다'
  Letters ' gks'
  [Win]::Press(8, 0) # Backspace takes one letter off the syllable
  Typed 'Backspace inside a syllable' '한글 있다 하'
  Letters ' rk'
  [Win]::Click($cx + 170, $cy + 80) # away, with the syllable still open
  Start-Sleep 1
  Picture '7-typed'
  # Outside a balloon the letters choose tools, with the keyboard still Korean.
  Letters 'v'
  1..2 | ForEach-Object { [Win]::Click($tx + 20, $ty + 18) }
  Typed 'after a click away in a syllable' '한글 있다 하 가'
  [Win]::Press(0x1B, 0)

  Start-Sleep -Milliseconds 500
  Letters 't'
  [Win]::Click($cx + 60, $cy + 60)
  Start-Sleep -Milliseconds 500
  Letters 'gksrmf'
  Typed 'a balloon from the T key' '한글'
  [Win]::Press(0x1B, 0)

  Write-Host '--  floating tools'
  Press $h 'Display'
  Press $h 'Floating tools'
  [Win]::Press(0x1B, 0)
  Start-Sleep 1
  Press $h 'Select'
  [Win]::Click($cx + 88, $cy + 44) # the image is 38 higher in this layout
  Until 'the settings of the text' { Control $h 'Text size 36' }
  Start-Sleep 1
  $was = (Control $h 'Text size 36').Current.BoundingRectangle
  Press $h 'Text size 36'
  Start-Sleep 1
  $now = (Control $h 'Text size 36').Current.BoundingRectangle
  Picture '8-floating'
  if ($was -ne $now) { throw "the settings moved from $was to $now" }

  Keys '%{F4}'
  Logged 'editor' 'editor closed'
  Until 'the closed editor exits' { $editor.HasExited }
  Free

  # Check the tray command without depending on the network or Windows showing a notification.
  $historyPath = Join-Path $data 'updates.json'
  if (Test-Path $historyPath) { throw 'automatic update check ran while disabled' }
  Menu
  Keys 'u'
  Until 'a manual update check was recorded with automatic checks off' {
    (Test-Path $historyPath) -and (Get-Content -Raw $historyPath | ConvertFrom-Json).attempted -gt 0
  }

  Write-Host '--  a second start, whose message stays open while the first one ends'
  $second = Start-Process $exe -PassThru
  Until 'a message says that capta is running' { (Get-Process -Id $second.Id).MainWindowTitle -eq 'capta' }
  Menu
  Keys 'x'
  Logged 'capta' 'capta stopped'
  Until 'capta has ended' { $tray.HasExited }
  if ($tray.ExitCode) { throw "capta ended with $($tray.ExitCode)" }
  Start-Process $exe
  Logged 'capta' 'capta \S+ started'
} finally {
  Picture '9-end'
  Get-Process capta -ErrorAction Ignore | Stop-Process -Force
  # An open window would keep this process alive.
  [void]$target.form.BeginInvoke([Action]$target.form.Close)
  Copy-Item (Join-Path $data '*.log') $out
  Get-ChildItem $out -Filter *.log | ForEach-Object { Write-Host "--- $($_.Name)"; Get-Content $_ | Write-Host }
}
