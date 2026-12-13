param([string]$Iscc = 'ISCC.exe')

# Compile only the file check. No registry, driver, settings or actual app install.
$ErrorActionPreference = 'Stop'
$output = (New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot '..\dist') -Force).FullName
$root = Join-Path $output ("file-check-" + [guid]::NewGuid())
$app = Join-Path $root 'Test App'
$probe = Join-Path $root 'Probe.exe'
$exe = Join-Path $app 'PadRelay.exe'
$dll = Join-Path $app 'SDL3.dll'
$instance = "Local\PadRelay.Test.$([guid]::NewGuid())"

function Invoke-FileCheck([string]$Case, [int]$Expected, [switch]$Update, [scriptblock]$AfterStart) {
    $log = Join-Path $root "$Case.log"
    $options = '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="{0}" /LOG="{1}"' -f $app, $log
    if ($Update) { $options += ' /UPDATE' }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $probe -ArgumentList $options -WindowStyle Hidden -PassThru
    if ($AfterStart) { & $AfterStart $log }
    if (!$process.WaitForExit(15000)) { throw "$Case timed out" }
    if ($process.ExitCode -ne $Expected) {
        Get-Content -LiteralPath $log -Tail 20
        throw "$Case exited with $($process.ExitCode), expected $Expected"
    }
    Write-Host "$Case passed in $($watch.ElapsedMilliseconds) ms"
}

New-Item -ItemType Directory -Path $app | Out-Null
try {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'CheckFiles.iss') -Destination $root
    $script = Join-Path $root 'Probe.iss'
    Set-Content -LiteralPath $script -Encoding UTF8 -Value ('#define AppInstanceName "' + $instance + '"')
    Add-Content -LiteralPath $script -Encoding UTF8 -Value @'
[Setup]
AppName=PadRelay file check
AppVersion=1
DefaultDirName={tmp}\Test App
UsePreviousAppDir=no
PrivilegesRequired=lowest
Uninstallable=no
CloseApplications=no
OutputDir=.
OutputBaseFilename=Probe
[Code]
#include "CheckFiles.iss"
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := CheckInstallFiles(IsUpdate());
  if FileExists(ExpandConstant('{app}\request-quit')) and not RequestPadRelayQuit() then
    Result := 'Could not signal the test instance';
  if HasModeSettings(ExpandConstant('{app}')) then
    Log('Mode settings found')
  else
    Log('No previous mode');
end;
'@
    & $Iscc /Q $script
    if ($LASTEXITCODE) { throw 'Could not compile file check' }
    Invoke-FileCheck 'clean' 0
    # Signal only a disposable per-test event. The real tray is never touched.
    $marker = Join-Path $app 'request-quit'
    $quit = [Threading.EventWaitHandle]::new($false, [Threading.EventResetMode]::AutoReset, "$instance.QuitForSetup")
    try {
        New-Item -ItemType File -Path $marker | Out-Null
        Invoke-FileCheck 'request-quit' 0
        if (!$quit.WaitOne(0) -or $quit.WaitOne(0)) { throw 'Expected one normal Quit request.' }
    } finally {
        $quit.Dispose()
        Remove-Item -LiteralPath $marker -Force
    }
    $profiles = Join-Path $app 'standalone-profiles.json'
    Set-Content -LiteralPath $profiles -Value 'preserved'
    Invoke-FileCheck 'reinstall' 0
    $messages = Get-Content -LiteralPath (Join-Path $root 'reinstall.log')
    if (!($messages -match 'No previous mode')) {
        throw 'A retained profile should not hide mode selection.'
    }
    Set-Content -LiteralPath (Join-Path $app 'padrelay.json') -Value 'configured'
    Invoke-FileCheck 'configured' 0
    $messages = Get-Content -LiteralPath (Join-Path $root 'configured.log')
    if (!($messages -match 'Mode settings found') -or
        (Get-Content -LiteralPath $profiles) -ne 'preserved') {
        throw 'Existing settings were not respected.'
    }
    # A real mapped executable can behave differently from a locked file stream.
    Add-Type -OutputAssembly $exe -OutputType ConsoleApplication -TypeDefinition @'
public static class RunningApp {
    public static void Main() {
        for (int n = 0; n < 300 && !System.IO.File.Exists("quit"); n++)
            System.Threading.Thread.Sleep(50);
    }
}
'@
    $hash = (Get-FileHash -LiteralPath $exe).Hash
    $running = Start-Process -FilePath $exe -WorkingDirectory $app -WindowStyle Hidden -PassThru
    try {
        Invoke-FileCheck 'running' 7
        if ($running.HasExited) { throw 'Setup closed the running app' }
        Invoke-FileCheck 'exiting' 0 -Update -AfterStart {
            param($path)
            $limit = [Diagnostics.Stopwatch]::StartNew()
            while (!(Select-String -LiteralPath $path -SimpleMatch 'Waiting for PadRelay' -Quiet -ErrorAction SilentlyContinue)) {
                if ($limit.ElapsedMilliseconds -gt 8000) { throw 'Update never waited for the running app' }
                Start-Sleep -Milliseconds 50
            }
            New-Item -ItemType File -Path (Join-Path $app 'quit') | Out-Null
        }
    } finally {
        if (!$running.HasExited) { New-Item -ItemType File -Path (Join-Path $app 'quit') -Force | Out-Null }
        if (!$running.WaitForExit(16000)) { throw 'Test app did not exit' }
    }
    Set-Content -LiteralPath $dll -Value 'test runtime'
    $lock = [IO.File]::OpenRead($dll)
    try {
        Invoke-FileCheck 'locked-dll' 7
        Invoke-FileCheck 'update-timeout' 7 -Update
    } finally { $lock.Dispose() }
    $file = Get-Item -LiteralPath $exe
    $file.IsReadOnly = $true
    try {
        Invoke-FileCheck 'read-only' 7
        if (!(Select-String -LiteralPath (Join-Path $root 'read-only.log') -SimpleMatch 'Cannot replace PadRelay.exe.' -Quiet)) {
            throw 'Setup did not identify the read-only executable'
        }
    } finally { $file.IsReadOnly = $false }
    Invoke-FileCheck 'unlocked' 0
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $hash -or (Get-Content -LiteralPath $dll) -ne 'test runtime') {
        throw 'The check changed a file'
    }
} finally {
    $actual = (Resolve-Path -LiteralPath $root).Path
    if ($actual -ne $root -or (Split-Path $actual) -ne $output) { throw "Unexpected test folder $actual" }
    Remove-Item -LiteralPath $actual -Force -Recurse
}
