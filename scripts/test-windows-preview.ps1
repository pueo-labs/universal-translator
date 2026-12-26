# Backward-compatible shim; use scripts/test-windows-release.ps1.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Archive,
    [Parameter(Mandatory)][string] $Checksums,
    [string] $Backend,
    [switch] $Office
)
& (Join-Path $PSScriptRoot 'test-windows-release.ps1') @PSBoundParameters
