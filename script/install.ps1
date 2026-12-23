# Install QStar on Windows 10 or 11 from PowerShell:
#
#   irm https://raw.githubusercontent.com/sathwik-e/qstar/main/script/install.ps1 | iex
#
# It downloads the latest release's installer, checks it against its
# published SHA-256, and installs QStar for this user (no administrator):
# Start menu entry, "Open with QStar" and the `qstar` command. Run it again
# to update.
& {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

  $release = Invoke-RestMethod 'https://api.github.com/repos/sathwik-e/qstar/releases/latest' -Headers @{ 'User-Agent' = 'qstar-install' } -UseBasicParsing
  $asset = $release.assets | Where-Object { $_.name -like 'QStar-*-windows-x64-setup.exe' } | Select-Object -First 1
  if (-not $asset) { throw "qstar install: the latest release ($($release.tag_name)) has no Windows installer" }
  $sum = $release.assets | Where-Object { $_.name -eq "$($asset.name).sha256" } | Select-Object -First 1
  if (-not $sum) { throw "qstar install: $($asset.name) has no published SHA-256" }

  $dir = Join-Path ([IO.Path]::GetTempPath()) ('qstar-' + [guid]::NewGuid())
  New-Item -ItemType Directory -Path $dir | Out-Null
  try {
    $setup = Join-Path $dir $asset.name
    Write-Host "Downloading QStar $($release.tag_name.TrimStart('v'))..."
    Invoke-WebRequest $asset.browser_download_url -OutFile $setup -UseBasicParsing
    Invoke-WebRequest $sum.browser_download_url -OutFile "$setup.sha256" -UseBasicParsing
    $expected = ((Get-Content "$setup.sha256" -Raw).Trim() -split '\s+')[0].ToLower()
    $actual = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
    if ($actual -ne $expected) { throw "qstar install: the download's SHA-256 doesn't match ($actual, expected $expected)" }

    Write-Host 'Installing...'
    try {
      $p = Start-Process -FilePath $setup -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CLOSEAPPLICATIONS' -PassThru -Wait
    } catch {
      # ERROR_SYSTEM_INTEGRITY_POLICY_VIOLATION: Smart App Control (or a
      # company's App Control policy) only lets signed apps run.
      $code = $_.Exception.InnerException.NativeErrorCode
      if ($code -eq 4551 -or "$($_.Exception.Message)" -like '*Application Control*') {
        Write-Host ''
        Write-Host "Windows' Smart App Control is on for this PC, and it only runs signed apps." -ForegroundColor Yellow
        Write-Host 'Install QStar from the Microsoft Store instead, where it is signed by Microsoft:' -ForegroundColor Yellow
        Write-Host '  https://apps.microsoft.com/detail/9NV2RSB2K545'
        Write-Host '  or: winget install --id 9NV2RSB2K545 --source msstore'
        return
      }
      throw
    }
    if ($p.ExitCode -ne 0) { throw "qstar install: the installer exited with code $($p.ExitCode)" }
  } finally {
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
  }

  $exe = Join-Path $env:LOCALAPPDATA 'Programs\QStar\QStar.exe'
  if (-not (Test-Path $exe)) { throw "qstar install: QStar.exe isn't at $exe after installing" }
  if ([Environment]::UserInteractive -and -not $env:CI -and -not [Console]::IsInputRedirected) {
    Start-Process -FilePath $exe -ArgumentList '--review-tools'
  }
  Write-Host "QStar $($release.tag_name.TrimStart('v')) is installed. Open it from the Start menu, or type qstar in a new terminal."
}
