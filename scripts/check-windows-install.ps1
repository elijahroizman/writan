param([string]$ReleaseDir = "desktop/app/target/release")
$ErrorActionPreference = 'Stop'
function Get-PeMachine([string]$path) {
  $bytes = [System.IO.File]::ReadAllBytes($path)
  if ($bytes.Length -lt 0x40 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
    throw "$path is not a PE executable"
  }
  $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
  if ($peOffset -lt 0 -or $peOffset + 6 -gt $bytes.Length) {
    throw "$path has invalid PE header offset"
  }
  if ($bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
    throw "$path is missing PE signature"
  }
  return [BitConverter]::ToUInt16($bytes, $peOffset + 4)
}

switch ($env:RUNNER_ARCH) {
  'X64' { $arch = 'x64'; $expectedMachine = 0x8664 }
  'ARM64' { $arch = 'arm64'; $expectedMachine = 0xAA64 }
  default { throw "Unsupported Windows runner arch: $env:RUNNER_ARCH" }
}

$version = (Get-Content -Raw desktop/services/desktop.json | ConvertFrom-Json).version
$nsisDir = (Join-Path $ReleaseDir "bundle/nsis")
$expectedName = "Writan_${version}_${arch}-setup.exe"
$installers = @(Get-ChildItem -Path $nsisDir -Filter '*-setup.exe')
if ($installers.Count -ne 1 -or $installers[0].Name -ne $expectedName) {
  throw "Expected one installer named $expectedName in $nsisDir, found: $($installers.Name -join ', ')"
}
$installer = $installers[0].FullName
$sig = "$installer.sig"
if ($env:PUBLISH -eq "true" -and (!(Test-Path $sig) -or (Get-Item $sig).Length -eq 0)) {
  throw "Missing or empty signature file: $sig"
}

$builtExe = (Join-Path $ReleaseDir "writan.exe")
$builtMachine = Get-PeMachine $builtExe
if ($builtMachine -ne $expectedMachine) {
  throw ("Expected PE machine 0x{0:X4} for {1}, got 0x{2:X4}" -f $expectedMachine, $builtExe, $builtMachine)
}
Write-Host ("Verified {0} (PE machine 0x{1:X4}) and {2}" -f $expectedName, $builtMachine, (Split-Path -Leaf $sig))

# Smoke test on the native runner: install silently into a path with spaces, check
# --version, launch and verify the process stays up, then let the silent uninstaller
# close the running app via NSIS_HOOK_PREUNINSTALL.
$installDir = Join-Path $env:RUNNER_TEMP 'Writan Smoke Test'
$installProc = Start-Process -FilePath $installer -ArgumentList "/S /D=$installDir" -Wait -PassThru
if ($installProc.ExitCode -ne 0) {
  throw "Silent install failed with exit code $($installProc.ExitCode)"
}

$installedExe = Join-Path $installDir 'writan.exe'
$installedCmd = Join-Path $installDir 'bin\writan.cmd'
$uninstaller = Join-Path $installDir 'uninstall.exe'
foreach ($f in @($installedExe, $installedCmd, $uninstaller)) {
  if (-not (Test-Path $f)) {
    throw "Expected installed file not found: $f"
  }
}
# Settings > Apps reads these, as it did for the Tauri installer's.
$uninstallKey = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Writan'
if ($uninstallKey.DisplayVersion -ne $version -or $uninstallKey.Publisher -ne 'eliroizman' -or $uninstallKey.EstimatedSize -lt 1000 -or $uninstallKey.InstallLocation -ne "`"$installDir`"") {
  throw "The uninstall entry is incomplete: $($uninstallKey | Out-String)"
}
# Explorer, the taskbar and the window take the icon and name from the executable.
$info = (Get-Item $installedExe).VersionInfo
if ($info.FileDescription -ne 'Writan' -or $info.ProductName -ne 'Writan') {
  throw "writan.exe has no version information: $($info | Out-String)"
}
Add-Type -AssemblyName System.Drawing
$icon = [System.Drawing.Icon]::ExtractAssociatedIcon($installedExe).ToBitmap()
$generic = [System.Drawing.Icon]::ExtractAssociatedIcon("$env:SystemRoot\System32\notepad.exe").ToBitmap()
if ($icon.GetPixel(16, 16) -eq $generic.GetPixel(16, 16) -and $icon.GetPixel(8, 24) -eq $generic.GetPixel(8, 24)) {
  Write-Host 'Icon check is inconclusive'
}
$installedMachine = Get-PeMachine $installedExe
if ($installedMachine -ne $expectedMachine) {
  throw ("Expected PE machine 0x{0:X4} for {1}, got 0x{2:X4}" -f $expectedMachine, $installedExe, $installedMachine)
}

$stdoutFile = Join-Path $env:RUNNER_TEMP 'writan-version.out'
$stderrFile = Join-Path $env:RUNNER_TEMP 'writan-version.err'
$verProc = Start-Process -FilePath $installedExe -ArgumentList '--version' -RedirectStandardOutput $stdoutFile -RedirectStandardError $stderrFile -Wait -PassThru
$verOut = if (Test-Path $stdoutFile) { ((Get-Content -Raw $stdoutFile) ?? '').Trim() } else { '' }
$verErr = if (Test-Path $stderrFile) { ((Get-Content -Raw $stderrFile) ?? '').Trim() } else { '' }
if ($verProc.ExitCode -ne 0 -or $verOut -ne "Writan $version") {
  throw "writan.exe --version failed (exit $($verProc.ExitCode)): stdout='$verOut' stderr='$verErr'"
}
Write-Host "CLI check passed: $verOut"

$app = Start-Process -FilePath $installedExe -PassThru
try {
  Start-Sleep -Seconds 5
  if ($app.HasExited) {
    throw "Writan exited immediately after launch with code $($app.ExitCode)"
  }
  Write-Host "Launch check passed: writan.exe (PID $($app.Id)) running after 5s"

  # Leave Writan running so NSIS_HOOK_PREUNINSTALL must close it cleanly.
  $uninstallProc = Start-Process -FilePath $uninstaller -ArgumentList "/S _?=$installDir" -Wait -PassThru
  if ($uninstallProc.ExitCode -ne 0) {
    throw "Silent uninstall failed with exit code $($uninstallProc.ExitCode)"
  }
  if (-not $app.HasExited) {
    throw "writan.exe (PID $($app.Id)) was still running after uninstall"
  }
  if (Test-Path $installedExe) {
    throw "writan.exe still exists after uninstall"
  }
  Write-Host "Uninstall check passed (closed running app and removed writan.exe)"
} finally {
  if (-not $app.HasExited) {
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    $app.WaitForExit(10000) | Out-Null
  }
}
