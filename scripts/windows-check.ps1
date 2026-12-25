# Takes a capture with real keys on a real Windows desktop and opens it in the
# editor. Pictures of the screen and both logs go to .tmp/windows.
# It sends keys, replaces the clipboard and adds to the capture library, so run
# it only on a machine that is thrown away, such as a CI runner.
param([Parameter(Mandatory)][switch]$Isolated)
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'target/debug/capta.exe'
$data = Join-Path $env:LOCALAPPDATA 'capta'
$out = Join-Path $root '.tmp/windows'
New-Item -ItemType Directory -Force $out | Out-Null
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -Namespace Win32 -Name User -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
'@

function Keys([string]$keys) { [Windows.Forms.SendKeys]::SendWait($keys) }

# The overlay and the preview are not in it, because capta keeps them out of
# copies of the screen.
function Picture([string]$name) {
  $screen = [Windows.Forms.SystemInformation]::VirtualScreen
  $picture = [Drawing.Bitmap]::new($screen.Width, $screen.Height)
  $graphics = [Drawing.Graphics]::FromImage($picture)
  $graphics.CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
  $picture.Save((Join-Path $out "$name.png"))
  $graphics.Dispose()
  $picture.Dispose()
}

# .NET's MainWindowHandle can be a helper window that nobody sees.
function InFront([int]$process) {
  $owner = [uint32]0
  [void][Win32.User]::GetWindowThreadProcessId([Win32.User]::GetForegroundWindow(), [ref]$owner)
  $owner -eq $process
}

function Until([string]$what, [scriptblock]$check, [int]$seconds = 30) {
  $end = [DateTime]::UtcNow.AddSeconds($seconds)
  while (-not (& $check)) {
    if ([DateTime]::UtcNow -gt $end) { throw "Not after $seconds s: $what" }
    Start-Sleep -Milliseconds 100
  }
  Write-Host "ok  $what"
}

# Wait for a line in one of capta's logs, and stop at an error in it.
function Logged([string]$log, [string]$pattern) {
  Until "$log.log: $pattern" {
    $lines = Get-Content (Join-Path $data "$log.log") -ErrorAction Ignore
    if ($lines -match ' ERROR ') { throw "$log.log has an error" }
    $lines -match $pattern
  }
}

$tray = Start-Process $exe -PassThru
try {
  Logged 'capta' 'capta \S+ started'
  Picture '1-tray'

  Keys '^%{F12}'
  Logged 'capta' 'capture started'
  Start-Sleep 1 # to find what is under the pointer
  Keys '{ENTER}'
  Logged 'capta' 'copied \d+ x \d+'
  Logged 'capta' 'saved to the library'

  Keys '^%{F10}'
  Logged 'editor' 'editor started'
  $editor = Get-Process capta | Where-Object Id -ne $tray.Id
  Until 'the editor is in front' { InFront $editor.Id }
  Start-Sleep 5
  Picture '2-editor'

  Keys '%{F4}'
  Logged 'editor' 'editor closed'
  Logged 'capta' 'capta \S+ started' # no error up to here
} finally {
  Picture '3-end'
  Copy-Item (Join-Path $data '*.log') $out
  Get-ChildItem $out -Filter *.log | ForEach-Object { Write-Host "--- $($_.Name)"; Get-Content $_ | Write-Host }
  Get-Process capta -ErrorAction Ignore | Stop-Process -Force
}
