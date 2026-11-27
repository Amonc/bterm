# bTerm installer for Windows.
#
#   irm https://raw.githubusercontent.com/Amonc/bterm/main/install.ps1 | iex
#
# Downloads the latest release for this machine, checks its checksum, installs
# bterm.exe for the current user (no administrator rights needed), adds it to
# PATH and installs the Bangla Terminal Mono font.
#
#   $env:BTERM_INSTALL_DIR = 'D:\tools'   install there instead
#   $env:BTERM_VERSION = 'v0.2.0'          install a specific release
#   $env:BTERM_AUTOSTART = '1' (or '0')    start bTerm in every new terminal, without asking
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'Amonc/bterm'

    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') { 'aarch64' } else { 'x86_64' }
    $target = "$arch-pc-windows-msvc"
    $version = $env:BTERM_VERSION
    if (-not $version) {
        $version = (Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest").tag_name
    }
    $name = "bterm-$($version.TrimStart('v'))-$target"
    $url = "https://github.com/$repo/releases/download/$version/$name.zip"

    $tmp = Join-Path ([IO.Path]::GetTempPath()) "bterm-install-$([guid]::NewGuid())"
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "Downloading bTerm $version for $target ..."
        Invoke-WebRequest $url -OutFile "$tmp\$name.zip" -UseBasicParsing
        Invoke-WebRequest "$url.sha256" -OutFile "$tmp\$name.zip.sha256" -UseBasicParsing
        $want = ((Get-Content "$tmp\$name.zip.sha256" -Raw).Trim() -split '\s+')[0].ToLower()
        $got = (Get-FileHash "$tmp\$name.zip" -Algorithm SHA256).Hash.ToLower()
        if ($want -ne $got) { throw "checksum mismatch: the download is damaged" }
        Expand-Archive "$tmp\$name.zip" -DestinationPath $tmp

        $dir = if ($env:BTERM_INSTALL_DIR) { $env:BTERM_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\bterm' }
        New-Item -ItemType Directory -Force $dir | Out-Null
        $exe = Join-Path $dir 'bterm.exe'
        # A running bterm.exe cannot be overwritten, but it can be renamed.
        if (Test-Path $exe) {
            Remove-Item "$exe.old" -Force -ErrorAction SilentlyContinue
            Rename-Item $exe "bterm.exe.old" -ErrorAction SilentlyContinue
        }
        Copy-Item "$tmp\$name\bterm.exe" $exe -Force
        Write-Host "Installed $exe"

        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not (($userPath -split ';') -contains $dir)) {
            [Environment]::SetEnvironmentVariable('Path', (($userPath, $dir) -ne '' -join ';'), 'User')
            Write-Host "Added $dir to your PATH (new terminals will see it)"
        }
        $env:Path = "$env:Path;$dir"

        & $exe font install | Out-Null
        Write-Host "Installed the Bangla Terminal Mono font"

        $auto = $env:BTERM_AUTOSTART
        if (-not $auto -and [Environment]::UserInteractive) {
            $answer = Read-Host "Start bTerm automatically in every new terminal? [Y/n]"
            $auto = if ($answer -match '^[nN]') { '0' } else { '1' }
        }
        $started = $false
        if ($auto -match '^(1|y|yes|on|true)$') {
            & $exe autostart on | Out-Null
            $started = $LASTEXITCODE -eq 0
        }

        Write-Host ""
        Write-Host "One setting in Windows Terminal (1.21 or newer):"
        Write-Host "  Settings > Profiles > Defaults > Appearance > Font face:  Cascadia Mono, Bangla Terminal Mono"
        Write-Host ""
        if ($started) {
            Write-Host "Done. Open a new tab: bTerm now starts in every new terminal."
            Write-Host "  bterm demo            check that the font is in use"
            Write-Host "  bterm autostart off   stop starting it automatically"
        } else {
            Write-Host "Done. Open a new tab, then run:"
            Write-Host "  bterm demo            check that the font is in use"
            Write-Host "  bterm                 start your shell with Bangla rendering"
            Write-Host "  bterm autostart on    start it in every new terminal from now on"
        }
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}
