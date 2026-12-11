# Installs or updates Deskscreen on this PC from GitHub Releases. In PowerShell:
#
#   irm https://github.com/hiepcs/esp32-deskscreen/releases/latest/download/install.ps1 | iex
#
# Runs Deskscreen-Setup.exe quietly: Deskscreen goes into your user folder
# (no admin rights), the Start menu, and starts at login.
$ErrorActionPreference = 'Stop'
$repo = 'hiepcs/esp32-deskscreen'
$version = $env:DESKSCREEN_VERSION
$url = if ($version) { "https://github.com/$repo/releases/download/v$version/Deskscreen-Setup.exe" }
       else { "https://github.com/$repo/releases/latest/download/Deskscreen-Setup.exe" }
$setup = Join-Path $env:TEMP 'Deskscreen-Setup.exe'
Write-Host 'Downloading Deskscreen...'
$ProgressPreference = 'SilentlyContinue'
Invoke-WebRequest -Uri $url -OutFile $setup -UseBasicParsing
Write-Host 'Installing...'
$process = Start-Process -FilePath $setup -ArgumentList '/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CLOSEAPPLICATIONS' -Wait -PassThru
Remove-Item $setup -ErrorAction SilentlyContinue
if ($process.ExitCode -ne 0) { throw "Setup failed (exit code $($process.ExitCode))" }
Write-Host 'Deskscreen is installed and running: look for its icon in the system tray.'
Write-Host 'Plug in the screen with a data USB cable. If Windows does not find it, install the WCH CH341SER driver.'
