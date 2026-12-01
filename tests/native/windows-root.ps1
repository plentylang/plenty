param([Parameter(Mandatory)][string]$Compiler)
$ErrorActionPreference = 'Stop'
$compilerPath = (Resolve-Path -LiteralPath $Compiler).Path
$scratch = Join-Path $env:RUNNER_TEMP ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $scratch | Out-Null
Push-Location $scratch
try {
    & $compilerPath --compile (Join-Path $PSScriptRoot 'windows-root.plenty') -o probe.exe
    if ($LASTEXITCODE -ne 0) { throw 'Root probe compilation failed' }
    New-Item -ItemType Directory home | Out-Null
    New-Item -ItemType Junction -Path junction -Target (Join-Path $scratch home) | Out-Null
    New-Item -ItemType Directory outside | Out-Null
    New-Item -ItemType Junction -Path 'home/escape' -Target (Join-Path $scratch outside) | Out-Null
    Set-Content -LiteralPath 'home/entry 🪟' -Value retained
    Set-Content -LiteralPath file -Value retained
    $info = [Diagnostics.ProcessStartInfo]::new((Join-Path $scratch 'probe.exe'))
    $info.WorkingDirectory = $scratch
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $child = [Diagnostics.Process]::Start($info)
    try {
        $ready = $child.StandardOutput.ReadLineAsync()
        if (!$ready.Wait(30000) -or $ready.Result -ne 'ready') { throw 'Root or canonicalization check failed' }
        Rename-Item -LiteralPath home -NewName moved
        New-Item -ItemType Directory home | Out-Null
        $original = (Get-Acl -LiteralPath home).Sddl
        Set-Content -LiteralPath renamed -Value continue
        if (!$child.WaitForExit(30000) -or $child.ExitCode -ne 0) { throw 'Held-root ACL update failed' }
        if (!(Test-Path -LiteralPath 'moved/locks/nested' -PathType Container) -or
            (Test-Path -LiteralPath 'home/locks') -or (Test-Path -LiteralPath 'outside/child') -or
            (Test-Path -LiteralPath 'moved/partial')) {
            throw 'Child directory operations failed confinement or path prevalidation'
        }
        if (!(Test-Path -LiteralPath 'moved/published' -PathType Leaf) -or
            (Test-Path -LiteralPath 'home/published') -or (Test-Path -LiteralPath 'moved/stage')) {
            throw 'File publication escaped its held root or left a staged file'
        }
        foreach ($name in @('moved/locks', 'moved/locks/nested', 'moved/published')) {
            $childAcl = Get-Acl -LiteralPath $name
            $childRules = @($childAcl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
            if (!$childAcl.AreAccessRulesProtected -or $childRules.Count -ne 1 -or
                $childRules[0].IdentityReference.Value -ne 'S-1-3-4' -or
                $childRules[0].AccessControlType -ne 'Allow' -or $childRules[0].FileSystemRights -ne 'FullControl') {
                throw "Unexpected child directory ACL for $name"
            }
        }
        $acl = Get-Acl -LiteralPath moved
        $rules = @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
        if (!$acl.AreAccessRulesProtected -or $rules.Count -ne 1 -or
            $rules[0].IdentityReference.Value -ne 'S-1-3-4' -or
            $rules[0].AccessControlType -ne 'Allow' -or $rules[0].FileSystemRights -ne 'FullControl' -or
            (Get-Acl -LiteralPath home).Sddl -ne $original) {
            throw 'ACL update did not apply to the held directory alone'
        }
    } finally {
        if (!$child.HasExited) { $child.Kill(); $child.WaitForExit() }
        $child.Dispose()
    }
} finally {
    Pop-Location
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
