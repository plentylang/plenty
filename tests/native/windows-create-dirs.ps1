param([Parameter(Mandatory)][string]$Compiler)
$ErrorActionPreference = 'Stop'
$compilerPath = (Resolve-Path -LiteralPath $Compiler).Path
$scratch = Join-Path $env:RUNNER_TEMP ([guid]::NewGuid().ToString())
$original = $env:PLENTY_TEST_CREATE_DIRS
New-Item -ItemType Directory -Path $scratch | Out-Null
Push-Location $scratch
try {
    $source = Join-Path $PSScriptRoot 'windows-create-dirs.plenty'
    & $compilerPath --compile $source -o tree.exe
    if ($LASTEXITCODE -ne 0) { throw 'Directory test compilation failed' }
    $env:PLENTY_TEST_CREATE_DIRS = Join-Path $scratch 'manager 🪟\nested'
    $before = (Get-Acl -LiteralPath $scratch).Sddl
    Set-Content -LiteralPath file -Value retained -NoNewline
    & .\tree.exe
    if ($LASTEXITCODE -ne 0) { throw 'Directory test program failed' }
    foreach ($name in @('manager 🪟', 'manager 🪟\nested', 'relative', 'relative\child')) {
        $acl = Get-Acl -LiteralPath $name
        $rules = @($acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier]))
        if (!$acl.AreAccessRulesProtected -or $rules.Count -ne 1 -or
            $rules[0].IdentityReference.Value -ne 'S-1-3-4' -or
            $rules[0].AccessControlType -ne 'Allow' -or
            $rules[0].FileSystemRights -ne 'FullControl') {
            throw "Unexpected directory ACL for $name ($($acl.Sddl))"
        }
    }
    if ((Get-Acl -LiteralPath $scratch).Sddl -ne $before -or
        (Test-Path -LiteralPath uncreated) -or (Get-Content -LiteralPath file -Raw) -ne 'retained') {
        throw 'Creation modified existing entries or created a directory with an unsupported mode'
    }
} finally {
    $env:PLENTY_TEST_CREATE_DIRS = $original
    Pop-Location
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
