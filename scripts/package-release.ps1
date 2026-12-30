# Package the Windows release with the executable at the ZIP root for the npm
# launcher. The adjacent SHA-256 file covers the archive, not the executable.
param(
  [Parameter(Mandatory = $true)][string]$Target,
  [Parameter(Mandatory = $true)][string]$Version,
  [string]$BinName = 'frigg',
  [string]$OutDir = 'dist'
)

$ErrorActionPreference = 'Stop'

if ($env:CARGO_TARGET_DIR) {
  $targetDir = $env:CARGO_TARGET_DIR
} else {
  $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
  $targetDir = $metadata.target_directory
}

if (-not $targetDir) {
  $targetDir = 'target'
}

$binPath = Join-Path $targetDir "$Target/release/$BinName.exe"
if (-not (Test-Path $binPath)) {
  throw "Binary not found: $binPath"
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$outDirFull = (Resolve-Path $OutDir).Path

$archiveName = "$BinName-v$Version-$Target.zip"
$archivePath = Join-Path $outDirFull $archiveName

$tempDir = Join-Path $env:TEMP ("frigg-" + [Guid]::NewGuid().ToString())
New-Item -ItemType Directory -Force -Path $tempDir | Out-Null
try {
  Copy-Item -Path $binPath -Destination (Join-Path $tempDir "$BinName.exe") -Force
  Push-Location $tempDir
  Compress-Archive -Path "$BinName.exe" -DestinationPath $archivePath -Force
} finally {
  Pop-Location
  Remove-Item -Recurse -Force $tempDir
}

$hashPath = "$archivePath.sha256"
$hash = Get-FileHash -Algorithm SHA256 -Path $archivePath
"$($hash.Hash)  $archiveName" | Out-File -FilePath $hashPath -Encoding ascii
