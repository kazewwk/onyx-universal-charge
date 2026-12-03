[CmdletBinding()]
param(
    [string]$Adb = (Join-Path $env:LOCALAPPDATA 'Android\platform-tools\adb.exe'),
    [string]$RepoRoot = (Join-Path $PSScriptRoot '..\..')
)

$ErrorActionPreference = 'Stop'

$adbExe = (Get-Command -Name $Adb -CommandType Application -ErrorAction Stop).Source
$tarExe = (Get-Command -Name 'tar.exe' -CommandType Application -ErrorAction Stop).Source
$repo = (Resolve-Path -LiteralPath $RepoRoot).ProviderPath
$collector = Join-Path $repo 'tools\recon\phase0_collect.sh'
if (-not (Test-Path -LiteralPath $collector -PathType Leaf)) {
    throw "Collector script is missing at $collector"
}

$deviceLines = @(& $adbExe devices)
$deviceExitCode = $LASTEXITCODE
if ($deviceExitCode -ne 0) {
    throw "adb devices exited with code $deviceExitCode"
}

$readyDevices = @(
    foreach ($line in $deviceLines) {
        if ($line -cmatch '^\s*(?<serial>\S+)\s+device\s*$') {
            $Matches['serial']
        }
    }
)
if ($readyDevices.Count -ne 1) {
    throw "Expected exactly one ADB device in state device. Found $($readyDevices.Count)."
}
$serial = $readyDevices[0]

$timestamp = [DateTime]::UtcNow.ToString("yyyyMMdd'T'HHmmss'Z'", [Globalization.CultureInfo]::InvariantCulture)
$rawRoot = Join-Path $repo 'recon\raw'
$null = New-Item -ItemType Directory -Path $rawRoot -Force
$runDir = (New-Item -ItemType Directory -Path (Join-Path $rawRoot $timestamp)).FullName
$stdoutPath = Join-Path $runDir 'collector_stdout.txt'
$utf8 = [Text.UTF8Encoding]::new($false)

& $adbExe -s $serial shell mkdir -p /data/local/tmp/ouc
$mkdirExitCode = $LASTEXITCODE
if ($mkdirExitCode -ne 0) {
    throw "Remote output directory creation exited with code $mkdirExitCode"
}

& $adbExe -s $serial push $collector /data/local/tmp/ouc/
$pushExitCode = $LASTEXITCODE
if ($pushExitCode -ne 0) {
    throw "Collector push exited with code $pushExitCode"
}

# The single quotes must reach Android's shell around the su -c argument.
$collectCommand = "su -c 'sh /data/local/tmp/ouc/phase0_collect.sh'"
$collectorOutput = @(& $adbExe -s $serial shell $collectCommand)
$collectorExitCode = $LASTEXITCODE
[IO.File]::WriteAllLines($stdoutPath, [string[]]$collectorOutput, $utf8)
if ($collectorExitCode -ne 0) {
    throw "Collector exited with code $collectorExitCode. Output saved in $stdoutPath"
}

$lastLine = $collectorOutput | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Select-Object -Last 1
if ($lastLine -cnotmatch '^OUC_ARCHIVE=(?<path>/data/local/tmp/ouc/recon/\d{8}T\d{6}Z\.tar(?:\.gz)?)$') {
    throw "Expected a valid OUC_ARCHIVE marker on the last output line. See $stdoutPath"
}
$remoteArchive = $Matches['path']
$archiveName = [IO.Path]::GetFileName($remoteArchive)
$archivePath = Join-Path $runDir $archiveName

& $adbExe -s $serial pull $remoteArchive $archivePath
$pullExitCode = $LASTEXITCODE
if ($pullExitCode -ne 0) {
    throw "Archive pull exited with code $pullExitCode"
}

& $tarExe -xf $archivePath -C $runDir
$tarExitCode = $LASTEXITCODE
if ($tarExitCode -ne 0) {
    throw "Archive extraction exited with code $tarExitCode"
}

# Windows PowerShell 5.1 needs the extended prefix to enumerate deep archive paths.
$enumerationRoot = if ($runDir.StartsWith('\\?\')) {
    $runDir
} elseif ($runDir.StartsWith('\\')) {
    '\\?\UNC\' + $runDir.Substring(2)
} else {
    '\\?\' + $runDir
}
$relativeOffset = $enumerationRoot.Length + 1
$files = @(
    Get-ChildItem -LiteralPath $enumerationRoot -File -Force -Recurse |
        Where-Object {
            $relativePath = $_.FullName.Substring($relativeOffset)
            $relativePath -ne $archiveName -and $relativePath -ne 'collector_stdout.txt'
        } |
        Sort-Object FullName
)
if ($files.Count -eq 0) {
    throw "Archive extraction yielded no files in $runDir"
}

[long]$totalBytes = 0
$manifestLines = foreach ($file in $files) {
    $relativePath = $file.FullName.Substring($relativeOffset).Replace('\', '/')
    $sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $file.FullName).Hash.ToLowerInvariant()
    $totalBytes += $file.Length
    '{0}  {1}' -f $sha256, $relativePath
}
[IO.File]::WriteAllText("$enumerationRoot\MANIFEST.sha256", ($manifestLines -join [char]10) + [char]10, $utf8)

Write-Host ('Collected {0} files ({1} bytes) in {2}' -f $files.Count, $totalBytes, $runDir)
