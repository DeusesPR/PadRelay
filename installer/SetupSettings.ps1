param(
    [switch]$Install,
    [switch]$Uninstall,
    [switch]$Steam,
    [switch]$Power
)

$ErrorActionPreference = 'Stop'
$setupKey = 'HKCU:\Software\PadRelay\Setup'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$powerKey = Join-Path $setupKey Power
$logFile = Join-Path ([IO.Path]::GetTempPath()) 'PadRelay-SetupSettings.log'

function Update-SteamStartup {
    $current = (Get-ItemProperty -LiteralPath $runKey -ErrorAction SilentlyContinue).Steam
    $saved = Get-ItemProperty -LiteralPath $setupKey -ErrorAction SilentlyContinue
    $applied = $saved.SteamApplied
    if ($Uninstall) {
        if ($applied -and $current -ceq $applied) {
            Set-ItemProperty $runKey Steam $saved.SteamOriginal
        }
        if ($saved.SteamApplied) { Remove-ItemProperty $setupKey SteamApplied }
        if ($saved.SteamOriginal) { Remove-ItemProperty $setupKey SteamOriginal }
        return
    }
    if (!$current) { throw 'Steam has no Windows startup entry to tune.' }
    if ($applied) { return }
    $updated = $current
    foreach ($flag in '-cef-disable-gpu', '-cef-disable-gpu-compositing', '-cef-enable-debugging') {
        if (($current -split '\s+') -notcontains $flag) { $updated += " $flag" }
    }
    if ($updated -ceq $current) { return }
    if (!(Test-Path $setupKey)) { New-Item $setupKey -Force | Out-Null }
    Set-ItemProperty $setupKey SteamOriginal $current
    Set-ItemProperty $setupKey SteamApplied $updated
    Set-ItemProperty $runKey Steam $updated
}

function Update-UsbPower {
    if ($Uninstall -and !(Test-Path $powerKey)) { return }
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class PadRelayPower {
    [DllImport("PowrProf.dll")]
    public static extern uint PowerGetActiveScheme(IntPtr root, out IntPtr scheme);
    [DllImport("PowrProf.dll")]
    public static extern uint PowerReadACValueIndex(IntPtr root, ref Guid scheme, ref Guid group, ref Guid setting, out uint value);
    [DllImport("PowrProf.dll")]
    public static extern uint PowerReadDCValueIndex(IntPtr root, ref Guid scheme, ref Guid group, ref Guid setting, out uint value);
    [DllImport("kernel32.dll")]
    public static extern IntPtr LocalFree(IntPtr memory);
}
'@
    [IntPtr]$ptr = [IntPtr]::Zero
    $status = [PadRelayPower]::PowerGetActiveScheme([IntPtr]::Zero, [ref]$ptr)
    if ($status) { throw "Reading the active power plan failed with error $status." }
    try {
        $guidBytes = [byte[]]::new(16)
        [Runtime.InteropServices.Marshal]::Copy($ptr, $guidBytes, 0, $guidBytes.Length)
        $active = [Guid]::new($guidBytes)
    }
    finally { [void][PadRelayPower]::LocalFree($ptr) }

    [Guid]$group = '2a737441-1930-4402-8d77-b2bebba308a3'
    [Guid]$setting = '48e6b7a6-50f5-4782-a5d4-53bb8f07e226'
    $plans = if ($Uninstall) { Get-ChildItem $powerKey | Select-Object -ExpandProperty PSChildName } else { $active.ToString() }
    $refresh = $false
    foreach ($plan in $plans) {
        [Guid]$scheme = $plan
        $key = Join-Path $powerKey $plan
        [uint32]$ac = 0
        [uint32]$dc = 0
        $acStatus = [PadRelayPower]::PowerReadACValueIndex([IntPtr]::Zero, [ref]$scheme, [ref]$group, [ref]$setting, [ref]$ac)
        $dcStatus = [PadRelayPower]::PowerReadDCValueIndex([IntPtr]::Zero, [ref]$scheme, [ref]$group, [ref]$setting, [ref]$dc)
        if ($Uninstall -and $acStatus -eq 2 -and $dcStatus -eq 2) {
            Remove-Item -LiteralPath $key
            continue
        }
        if ($acStatus -or $dcStatus) { throw "Reading USB selective suspend failed with errors $acStatus and $dcStatus." }

        if ($Uninstall) {
            $original = Get-ItemProperty $key
            if ($ac -eq 0 -and $original.AC -ne 0) { Set-UsbPower '/setacvalueindex' $scheme $group $setting $original.AC }
            if ($dc -eq 0 -and $original.DC -ne 0) { Set-UsbPower '/setdcvalueindex' $scheme $group $setting $original.DC }
            Remove-Item -LiteralPath $key
        } else {
            if ($ac -eq 0 -and $dc -eq 0) { continue }
            if (!(Test-Path $key)) {
                New-Item $key -Force | Out-Null
                Set-ItemProperty $key AC $ac -Type DWord
                Set-ItemProperty $key DC $dc -Type DWord
            }
            if ($ac -ne 0) { Set-UsbPower '/setacvalueindex' $scheme $group $setting 0 }
            if ($dc -ne 0) { Set-UsbPower '/setdcvalueindex' $scheme $group $setting 0 }
        }
        $refresh = $refresh -or ($scheme -eq $active)
    }
    if ($refresh) {
        $result = & "$env:SystemRoot\System32\powercfg.exe" /setactive $active.ToString() 2>&1
        if ($LASTEXITCODE) { throw "Activating the power plan failed. $result" }
    }
    if ($Uninstall -and !(Get-ChildItem $powerKey)) { Remove-Item -LiteralPath $powerKey }
}

function Set-UsbPower($mode, $scheme, $group, $setting, $value) {
    $result = & "$env:SystemRoot\System32\powercfg.exe" $mode $scheme $group $setting $value 2>&1
    if ($LASTEXITCODE) { throw "Changing USB selective suspend failed. $result" }
}

$failed = $false
if ($Steam -or $Uninstall) {
    try { Update-SteamStartup }
    catch { Add-Content $logFile "$(Get-Date -Format o) Steam startup. $_"; $failed = $true }
}
if ($Power -or $Uninstall) {
    try { Update-UsbPower }
    catch { Add-Content $logFile "$(Get-Date -Format o) USB selective suspend. $_"; $failed = $true }
}
if ($failed) { exit 1 }
