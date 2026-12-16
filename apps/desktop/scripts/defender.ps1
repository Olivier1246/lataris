<#
.SYNOPSIS
What Microsoft Defender does with the published Windows files on a PC with its protection on
(.github/workflows/windows-live.yml).

.DESCRIPTION
GitHub's Windows images come with Defender mostly off and drives excluded from it. This sets it as a home PC has
it: real-time and behaviour protection, the cloud check, potentially unwanted apps blocked, no exclusion, and
today's signatures. The EICAR test file then proves that it is awake; when it is not, the script fails rather
than report that nothing was found. (With the cloud check on, Defender may send Microsoft a sample of a program it
does not know, as on any PC; the files here are published ones.)

Then each file is treated as a person treats it: downloaded (marked as coming from the internet), installed or
unpacked, started, and scanned. Every program must still be there afterwards, byte for byte.

A detection of the app's own programs fails the script. One of ltr-miner.exe is reported: antivirus programs may
flag any CPU miner, which is why it is a download of its own (docs/RELEASE.md).

.PARAMETER Files
The folder with the release's Windows files. Without it, only the protection is turned on and checked.

.PARAMETER Work
An empty folder to work in.
#>
param(
  [string]$Files,
  [Parameter(Mandatory)][string]$Work
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force $Work | Out-Null

# Defender's service restarts when its settings or its engine change, and answers nothing meanwhile: ask again, for up
# to five minutes.
function Invoke-Patiently($what, [scriptblock]$do) {
  $end = (Get-Date).AddMinutes(5)
  while ($true) {
    try { return (& $do) } catch {
      if ((Get-Date) -gt $end) { throw "${what}: $($_.Exception.Message) (Defender's service: $((Get-Service WinDefend -ErrorAction SilentlyContinue).Status))" }
      Start-Sleep -Seconds 5
    }
  }
}

function Show-Status($when) {
  $s = Invoke-Patiently "Defender's status" { Get-MpComputerStatus -ErrorAction Stop }
  "Defender ${when}: real-time $($s.RealTimeProtectionEnabled), behaviour $($s.BehaviorMonitorEnabled), downloads $($s.IoavProtectionEnabled), mode $($s.AMRunningMode), tamper protection $($s.IsTamperProtected), signatures $($s.AntivirusSignatureVersion) of $($s.AntivirusSignatureLastUpdated), engine $($s.AMEngineVersion)"
}

# --- the protection of a home PC
Show-Status "as the image has it"
$p = Invoke-Patiently "Defender's settings" { Get-MpPreference -ErrorAction Stop }
"exclusions of the image: paths [$($p.ExclusionPath -join ', ')], processes [$($p.ExclusionProcess -join ', ')], extensions [$($p.ExclusionExtension -join ', ')]"
if ($p.ExclusionPath) { Remove-MpPreference -ExclusionPath $p.ExclusionPath }
if ($p.ExclusionProcess) { Remove-MpPreference -ExclusionProcess $p.ExclusionProcess }
if ($p.ExclusionExtension) { Remove-MpPreference -ExclusionExtension $p.ExclusionExtension }
Invoke-Patiently "turning the protection on" {
  Set-MpPreference -ErrorAction Stop -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring $false -DisableIOAVProtection $false `
    -DisableBlockAtFirstSeen $false -DisableScriptScanning $false -DisableArchiveScanning $false `
    -MAPSReporting Advanced -SubmitSamplesConsent SendSafeSamples -PUAProtection Enabled
}
Invoke-Patiently "real-time protection" { if (-not (Get-MpComputerStatus -ErrorAction Stop).RealTimeProtectionEnabled) { throw "still off" } }
# The update may end with "The remote procedure call failed" although it worked: the service restarts with the new
# engine. The status below says which signatures are in use.
try { Update-MpSignature -ErrorAction Stop } catch { "updating the signatures: $($_.Exception.Message)" }
Start-Sleep -Seconds 10
Invoke-Patiently "real-time protection after the update" { if (-not (Get-MpComputerStatus -ErrorAction Stop).RealTimeProtectionEnabled) { throw "still off" } }
Show-Status "now"
$p = Invoke-Patiently "Defender's settings" { Get-MpPreference -ErrorAction Stop }
"exclusions now: paths [$($p.ExclusionPath -join ', ')]; cloud check $($p.MAPSReporting), unwanted apps $($p.PUAProtection)"

# The EICAR test file, put together here so that this script is not itself taken for one.
$eicar = Join-Path $Work "eicar.txt"
$text = 'X5O!P%@AP[4\PZX54(P^)7CC)7}' + '$EICAR-' + 'STANDARD-ANTIVIRUS-TEST-FILE!$H+H*'
try { [IO.File]::WriteAllText($eicar, $text) } catch { "writing the test file: $($_.Exception.Message)" }
$awake = $false
for ($i = 0; $i -lt 45 -and -not $awake; $i++) {
  Start-Sleep -Seconds 2
  try { [void][IO.File]::ReadAllText($eicar) } catch { }
  $awake = [bool](Invoke-Patiently "Defender's list" { Get-MpThreat -ErrorAction Stop } | Where-Object { $_.ThreatName -match "EICAR" })
}
if (-not $awake) {
  "::error::Defender did not report the EICAR test file: its protection is not on here, so nothing below would mean anything"
  exit 1
}
"Defender is awake: it reported the EICAR test file"
if (-not $Files) { exit 0 }

# --- the files, as a person gets them
$problems = [Collections.Generic.List[string]]::new()
$notes = [Collections.Generic.List[string]]::new()
$down = Join-Path $Work "Downloads"
New-Item -ItemType Directory -Force $down | Out-Null
function Set-FromInternet($path) {
  Set-Content -LiteralPath $path -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://github.com/lataris-network/lataris/releases"
}
$setup = $programs = $minerZip = $null
foreach ($f in Get-ChildItem $Files -File | Where-Object { $_.Extension -in ".exe", ".zip" }) {
  $to = Join-Path $down $f.Name
  Copy-Item -LiteralPath $f.FullName -Destination $to
  Set-FromInternet $to
  switch -Wildcard ($f.Name) {
    "*_x64-setup.exe" { $setup = $to }
    "lataris-miner-*.zip" { $minerZip = $to }
    "lataris-[0-9]*.zip" { $programs = $to }
  }
}
if (-not ($setup -and $programs -and $minerZip)) { throw "missing a file in ${Files}: installer '$setup', programs '$programs', miner '$minerZip'" }

# What each program's bytes must be, read from the zip without writing it out.
Add-Type -AssemblyName System.IO.Compression.FileSystem
function Get-ZipHashes($zip) {
  $h = @{}
  $z = [IO.Compression.ZipFile]::OpenRead($zip)
  try {
    foreach ($e in $z.Entries | Where-Object { $_.Name -like "*.exe" }) {
      $s = $e.Open()
      try { $h[$e.Name] = [Convert]::ToHexString([Security.Cryptography.SHA256]::Create().ComputeHash($s)) } finally { $s.Dispose() }
    }
  } finally { $z.Dispose() }
  $h
}
$want = Get-ZipHashes $programs
$wantMiner = Get-ZipHashes $minerZip

# Started without the shell: for a file marked as coming from the internet File Explorer (and Start-Process) first asks
# "Do you want to run this file?", which nobody answers here. Defender looks at the start either way.
function Start-Directly($exe, $arguments) {
  $i = [Diagnostics.ProcessStartInfo]::new($exe, $arguments)
  $i.UseShellExecute = $false
  [Diagnostics.Process]::Start($i)
}

"`n== install $(Split-Path $setup -Leaf)"
$inst = Join-Path $env:LOCALAPPDATA "Programs\Lataris"
try {
  $r = Start-Directly $setup "/S"
  if (-not $r.WaitForExit(300000)) { $problems.Add("the installer did not end within 5 minutes"); $r.Kill($true) }
  else {
    "the installer ended with $($r.ExitCode)"
    if ($r.ExitCode -ne 0) { $problems.Add("the installer ended with $($r.ExitCode)") }
  }
} catch { $problems.Add("the installer did not start: $($_.Exception.Message)") }

"`n== unpack the zips"
$unpacked = Join-Path $Work "programs"
$minerDir = Join-Path $Work "miner"
try { Expand-Archive -LiteralPath $programs -DestinationPath $unpacked -Force } catch { $problems.Add("the programs zip: $($_.Exception.Message)") }
try { Expand-Archive -LiteralPath $minerZip -DestinationPath $minerDir -Force } catch { $notes.Add("the miner zip: $($_.Exception.Message)") }
# File Explorer passes the mark on to what it extracts; Expand-Archive does not.
foreach ($e in Get-ChildItem $unpacked, $minerDir -Recurse -Filter *.exe -ErrorAction SilentlyContinue) { Set-FromInternet $e.FullName }

"`n== start each program"
function Test-Start($exe, $arguments, $list) {
  if (-not (Test-Path -LiteralPath $exe)) { return }
  try {
    $o = (& $exe @arguments 2>&1 | Out-String).Trim()
    "$(Split-Path $exe -Leaf) $($arguments -join ' '): exit $LASTEXITCODE; $(($o -split "`n")[0])"
    if ($LASTEXITCODE -ne 0) { $list.Add("$(Split-Path $exe -Leaf) $($arguments -join ' ') ended with $LASTEXITCODE") }
  } catch { $list.Add("$(Split-Path $exe -Leaf) did not start: $($_.Exception.Message)") }
}
foreach ($dir in (Join-Path $inst "bin"), $unpacked) {
  foreach ($e in Get-ChildItem $dir -Recurse -Filter *.exe -ErrorAction SilentlyContinue) { Test-Start $e.FullName @("--version") $problems }
}
$miner = Get-ChildItem $minerDir -Recurse -Filter ltr-miner.exe -ErrorAction SilentlyContinue | Select-Object -First 1
if ($miner) { Test-Start $miner.FullName @("--bench", "20", "--mode", "light", "--threads", "2") $notes }
$app = Join-Path $inst "lataris-desktop.exe"
if (Test-Path $app) {
  try {
    $a = Start-Directly $app ""
    Start-Sleep -Seconds 20
    if ($a.HasExited) { $problems.Add("lataris-desktop.exe ended by itself within 20 s (exit $($a.ExitCode))") } else { "lataris-desktop.exe runs"; Stop-Process -Id $a.Id -Force }
  } catch { $problems.Add("lataris-desktop.exe did not start: $($_.Exception.Message)") }
}

"`n== scan"
foreach ($dir in $inst, $down, $unpacked, $minerDir) {
  if (Test-Path $dir) {
    try { Invoke-Patiently "scan" { Start-MpScan -ScanType CustomScan -ScanPath $dir -ErrorAction Stop }; "scanned $dir" } catch { $problems.Add("the scan of ${dir}: $($_.Exception.Message)") }
  }
}
# What the cloud check decides comes a little later.
Start-Sleep -Seconds 60

"`n== what is left"
function Test-Left($path, $hash, $list) {
  $n = $path.Replace("$Work\", "").Replace("$env:LOCALAPPDATA\", "")
  if (-not (Test-Path -LiteralPath $path)) { $list.Add("$n is GONE"); return }
  try {
    $got = (Get-FileHash -LiteralPath $path).Hash
    if ($hash -and $got -ne $hash) { $list.Add("$n has changed") } else { "$n is there ($($got.Substring(0, 12).ToLower()))" }
  } catch { $list.Add("$n cannot be read: $($_.Exception.Message)") }
}
Test-Left $setup $null $problems
Test-Left $programs $null $problems
Test-Left $minerZip $null $notes
foreach ($n in "lataris-desktop.exe", "WebView2Loader.dll") { Test-Left (Join-Path $inst $n) $null $problems }
foreach ($n in "latarisd.exe", "ltr-walletd.exe", "ltr-wallet-cli.exe") { Test-Left (Join-Path $inst "bin\$n") $want[$n] $problems }
$top = (Get-ChildItem $unpacked -Directory | Select-Object -First 1).FullName
foreach ($n in $want.Keys | Sort-Object) {
  $at = Get-ChildItem $top -Recurse -Filter $n -ErrorAction SilentlyContinue | Select-Object -First 1
  Test-Left $(if ($at) { $at.FullName } else { Join-Path $top $n }) $want[$n] $problems
}
Test-Left $(if ($miner) { $miner.FullName } else { Join-Path $minerDir "ltr-miner.exe" }) $wantMiner["ltr-miner.exe"] $notes

"`n== what Defender reported"
$names = @{}
Invoke-Patiently "Defender's list" { Get-MpThreat -ErrorAction Stop } | ForEach-Object { $names["$($_.ThreatID)"] = $_.ThreatName }
$seen = 0
foreach ($d in Invoke-Patiently "Defender's detections" { Get-MpThreatDetection -ErrorAction Stop } | Sort-Object InitialDetectionTime) {
  $name = $names["$($d.ThreatID)"]
  if ($name -match "EICAR") { continue }
  $seen++
  $what = "$name (id $($d.ThreatID), action ok $($d.ActionSuccess)): $($d.Resources -join '; ')"
  # The miner alone, when every resource names it.
  $others = $d.Resources | Where-Object { $_ -notmatch "ltr-miner|lataris-miner" }
  if ($others) { $problems.Add("detected: $what") } else { $notes.Add("detected: $what") }
}
if ($seen -eq 0) { "nothing but the test file" }

$out = @("## Microsoft Defender and the published Windows files", "", (Show-Status "here"), "")
$out += if ($problems.Count) { "**The app's programs: $($problems.Count) problem(s)**"; $problems | ForEach-Object { "- $_" } } else { "The app's programs: nothing flagged, all there byte for byte, all start." }
$out += if ($notes.Count) { "", "**ltr-miner.exe**"; $notes | ForEach-Object { "- $_" } } else { "", "ltr-miner.exe: nothing flagged." }
$out -join "`n"
if ($env:GITHUB_STEP_SUMMARY) { $out -join "`n" | Add-Content $env:GITHUB_STEP_SUMMARY }
foreach ($n in $notes) { "::warning::ltr-miner.exe: $n" }
foreach ($n in $problems) { "::error::$n" }
exit ([int]($problems.Count -gt 0))
