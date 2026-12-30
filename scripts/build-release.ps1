# Build the Windows release from Cargo.lock for the target used by package-release.ps1.
param(
  [Parameter(Mandatory = $true)][string]$Target,
  [string]$PackageName = 'frigg'
)

$ErrorActionPreference = 'Stop'

cargo build --locked --release -p $PackageName --target $Target
