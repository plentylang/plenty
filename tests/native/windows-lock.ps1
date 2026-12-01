param([Parameter(Mandatory)][string]$Compiler)
$ErrorActionPreference = 'Stop'
$compilerPath = (Resolve-Path $Compiler).Path
$work = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
try {
    $probe = Join-Path $work.FullName 'lock probe.exe'
    & $compilerPath --compile (Join-Path $PSScriptRoot 'darwin-lock.plenty') -o $probe
    if ($LASTEXITCODE -ne 0) { throw 'Lock probe compilation failed' }
    Push-Location $work.FullName
    try {
        & $probe
        if ($LASTEXITCODE -ne 0) { throw 'Shared/exclusive acquisition or release failed' }
        $file = Join-Path $work.FullName 'toolchain.lock'
        $acl = Get-Acl -LiteralPath $file
        if (-not $acl.AreAccessRulesProtected) { throw 'Created lockfile inherited its ACL' }
        [IO.File]::WriteAllText($file, 'preserve')
        $held = [IO.File]::Open($file, 'Open', 'ReadWrite', 'ReadWrite')
        try {
            $held.Lock(0, 1)
            & $probe
            if ($LASTEXITCODE -eq 0) { throw 'Conflicting cross-process lock succeeded' }
        } finally { $held.Dispose() }
        & $probe
        if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($file) -ne 'preserve') {
            throw 'Reopening the lock failed or changed its contents'
        }
        Remove-Item -LiteralPath $file
        New-Item -ItemType SymbolicLink -Path $file -Target $probe | Out-Null
        & $probe
        if ($LASTEXITCODE -eq 0) { throw 'Lock acquisition followed a file symlink' }
    } finally { Pop-Location }
} finally { Remove-Item -LiteralPath $work.FullName -Recurse -Force }
exit 0
