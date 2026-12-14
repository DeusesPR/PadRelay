param([string]$Distribution = "", [string]$LinuxBinary = "")
$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot/.."
$previous = $env:PADRELAY_EXCHANGE_DIR
$previousRead = $env:PADRELAY_EXCHANGE_READ
try {
    $id = [guid]::NewGuid().ToString('N')
    $dir = (New-Item -ItemType Directory -Force "dist/exchange-$id").FullName
    $env:PADRELAY_EXCHANGE_DIR = $dir
    $env:PADRELAY_EXCHANGE_READ = "0"
    go test -count=1 -run '^TestPortableExchange$' ./standalone
    if ($LASTEXITCODE) { throw "Windows export failed" }
    $flags = @()
    if ($Distribution) { $flags = @('-d', $Distribution) }
    $extra = @()
    if ($LinuxBinary) { $extra += $LinuxBinary }
    wsl.exe @flags --exec python3 -B tools/exchange.py "dist/exchange-$id" @extra
    if ($LASTEXITCODE) { throw "Linux import / export failed" }
    $env:PADRELAY_EXCHANGE_READ = "1"
    go test -count=1 -run '^TestPortableExchange$' ./standalone
    if ($LASTEXITCODE) { throw "Windows import failed" }
} finally {
    $env:PADRELAY_EXCHANGE_DIR = $previous
    $env:PADRELAY_EXCHANGE_READ = $previousRead
    Pop-Location
}
