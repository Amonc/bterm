# Real Windows Terminal screenshots of the same text, without and with bTerm.
# Run on a Windows machine with a desktop (GitHub's Windows runners have one):
#   tests/windows/screenshot.ps1 -Bterm target\release\bterm.exe -Wt <folder with WindowsTerminal.exe>
param([string]$Bterm, [string]$Wt, [string]$Out = "screenshots")

$ErrorActionPreference = "Stop"
$Bterm = (Resolve-Path $Bterm).Path
$poem = (Resolve-Path "$PSScriptRoot\poem.txt").Path
New-Item -ItemType Directory -Force $Out | Out-Null

# Portable Windows Terminal keeps its settings next to the program.
New-Item -ItemType File -Force "$Wt\.portable" | Out-Null
New-Item -ItemType Directory -Force "$Wt\settings" | Out-Null
@'
{
  "$schema": "https://aka.ms/terminal-profiles-schema",
  "defaultProfile": "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}",
  "initialCols": 72,
  "initialRows": 16,
  "confirmCloseAllTabs": false,
  "profiles": {
    "defaults": {
      "font": { "face": "Cascadia Mono, Bangla Terminal Mono", "size": 15 },
      "colorScheme": "One Half Dark",
      "padding": "12"
    },
    "list": [
      { "guid": "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}", "name": "Command Prompt", "commandline": "cmd.exe" }
    ]
  }
}
'@ | Set-Content -Encoding utf8 "$Wt\settings\settings.json"

Add-Type -AssemblyName System.Windows.Forms, System.Drawing

# Only the copy started from $Wt: other Windows Terminal windows (on Windows
# 11 and Server 2025 the console of whatever runs this script) stay alone.
function Stop-OurTerminal {
    Get-Process WindowsTerminal -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($Wt, [StringComparison]::OrdinalIgnoreCase) } |
        Stop-Process -Force
}

function Shot($name, $command) {
    Write-Host "[$name] starting: $command"
    Stop-OurTerminal
    Start-Sleep 1
    try {
        Start-Process "$Wt\WindowsTerminal.exe" -ArgumentList "new-tab --title $name -- $command"
    } catch {
        Write-Host "[$name] could not start Windows Terminal: $_"
        return
    }
    Start-Sleep 14
    Write-Host "[$name] our terminal running: $((Get-Process WindowsTerminal -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($Wt, [StringComparison]::OrdinalIgnoreCase) } | Measure-Object).Count)"
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save("$Out\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Host "saved $Out\$name.png"
}

# PowerShell writes Unicode to the console whatever the code page is.
$show = "pwsh.exe -NoLogo -NoProfile -NoExit -Command Get-Content -Encoding utf8 '$poem'"
Shot "without-bterm" $show
Shot "with-bterm" "`"$Bterm`" -- $show"
Shot "bterm-demo" "cmd.exe /k `"`"$Bterm`" demo`""
Stop-OurTerminal
