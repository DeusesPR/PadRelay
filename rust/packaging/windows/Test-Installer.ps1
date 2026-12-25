# Offline verification for the PadRelay Windows x64 installer.
# Checks isolation and the explicit usbip-win2 offer, compiles a no-launch probe,
# and when -OutDir is provided compiles the installer there and checks PE metadata.
# Never runs PadRelay-Next-Setup, downloads a driver, or changes the machine.
param(
    [string]$Iscc,
    [string]$InputDir,
    [string]$OutDir,
    [switch]$VerifyFiles,
    [string]$Version = '2.3.0'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$packagingDir = $PSScriptRoot
$issPath = Join-Path $packagingDir 'PadRelay-Next.iss'
$buildScript = Join-Path $packagingDir 'build.ps1'

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) {
        throw "Verification failed: $Message"
    }
}

function Assert-NotMatch([string]$Text, [string]$Pattern, [string]$Message) {
    if ($Text -match $Pattern) {
        throw "Verification failed: $Message"
    }
}

function Assert-Match([string]$Text, [string]$Pattern, [string]$Message) {
    if ($Text -notmatch $Pattern) {
        throw "Verification failed: $Message"
    }
}

function Get-IssAssign([string]$Text, [string]$Name) {
    $pattern = "(?m)^\s*$([regex]::Escape($Name)) = (.+);\s*$"
    if ($Text -notmatch $pattern) {
        throw "Verification failed: Missing assignment $Name."
    }
    return $Matches[1].Trim()
}

$repoRoot = (Resolve-Path -LiteralPath (Join-Path $packagingDir '..\..\..')).Path

# 1. Static checks on PadRelay-Next.iss
$iss = Get-Content -LiteralPath $issPath -Raw

# Distinct identity from PadRelay Legacy
Assert-NotMatch $iss '9D3AF7D3-1AC5-4942-81B8-57FB06A5772C' 'AppId must be distinct from PadRelay Legacy.'
Assert-Match $iss '(?m)^AppId=\{\{5A7E9C4B-2D8F-4E31-B6A4-8C1F3E72D905\}\r?$' 'AppId must be a valid escaped GUID.'
Assert-Match $iss '#include "LegacyUpgrade\.iss"' 'Installer must include LegacyUpgrade.iss.'
Assert-Match $iss '(?m)^AppName=PadRelay\r?$' 'AppName must be PadRelay.'
Assert-Match $iss '(?m)^DefaultDirName=\{localappdata\}\\PadRelay-Next\r?$' 'Install path must be {localappdata}\PadRelay-Next.'
Assert-Match $iss '(?m)^DefaultGroupName=PadRelay\r?$' 'Start menu name must be PadRelay.'
Assert-Match $iss '(?m)^Name: "\{userprograms\}\\PadRelay\\PadRelay";' 'Keep the Start shortcut separate from Legacy.'
Assert-Match $iss "(?m)^Name: .*userdesktop.*PadRelay.*Check: ShortcutAvailable" 'Check the desktop link before replacing it.'
Assert-Match $iss 'Check: NeedSeparateDesktopIcon;' 'Keep an existing Legacy desktop shortcut.'
Assert-Match $iss '(?m)^OutputBaseFilename=PadRelay-Next-Setup-x64\r?$' 'OutputBaseFilename must be PadRelay-Next-Setup-x64.'

# Per-user x64 only
Assert-Match $iss '(?m)^PrivilegesRequired=lowest\r?$' 'Installer must be per-user (PrivilegesRequired=lowest).'
Assert-Match $iss '(?m)^ArchitecturesAllowed=x64os\r?$' 'Installer must target x64os.'
Assert-Match $iss '(?m)^ArchitecturesInstallIn64BitMode=x64os\r?$' 'Installer must install in 64-bit mode.'

# No startup writes, no personal-data deletion, no driver removal on uninstall.
Assert-NotMatch $iss '(?m)^\[Registry\]' 'Installer must not have a [Registry] section (auto-start is app-only; never overwrite Run entries).'
Assert-NotMatch $iss '(?m)^\[UninstallDelete\]' 'Installer must not have an [UninstallDelete] section (must preserve all personal data).'
Assert-NotMatch $iss '(?m)^\[UninstallRun\]' 'Installer must not have an [UninstallRun] section (must not remove the driver).'
Assert-Match $iss 'if Step <> usPostUninstall' 'Sign-in cleanup is limited to uninstall.'
Assert-Match $iss 'CompareText\(Command, Expected\) = 0\) then\s+RegDeleteValue\(HKCU, Key, ''PadRelay Next''\)' 'Uninstall must check this exact command.'
Assert-Match $iss 'RegDeleteValue\(HKCU, Key, ''PadRelay Next''\);\s+RegDeleteValue\(HKCU, ''Software\\PadRelay Next\\Couch'', ExpandConstant\(''\{app\}\\PadRelay-Next\.exe''\)\);\s+end;' 'Uninstall must forget only the startup app for this installation.'
Assert-True ([regex]::Matches($iss, '(?i)RegDelete').Count -eq 5) 'Only PadRelay Next cleanup and Legacy usbip-win2 preservation may delete registry values.'
Assert-Match $iss '(?s)procedure PreserveUsbipBeforeLegacyUninstall\(\);\s*begin\s*(?://[^\n]*\n\s*)*RegDeleteValue\(HKCU, LegacyAppKey, ''DriverVersion''\);\s*RegDeleteValue\(HKCU, LegacyAppKey, ''DriverUninstaller''\);\s*RegDeleteKeyIfEmpty\(HKCU, LegacyAppKey\);\s*end;' 'PreserveUsbipBeforeLegacyUninstall must only clear Legacy driver ownership.'
Assert-NotMatch $iss 'SetupSettings\.ps1|RemoveOwnedDriver|UninstallString|RegWrite' 'Installer must not write settings or remove a driver.'
Assert-NotMatch $iss 'PrivilegesRequiredOverridesAllowed|PrivilegesRequired=admin' 'PadRelay Setup must stay per-user.'
Assert-NotMatch $iss 'ParamStr|urldownloadtofile|Invoke-WebRequest|bitsadmin|powershell' 'Installer must not take a hidden driver switch or download outside the wizard page.'
Assert-NotMatch $iss '\{userappdata\}\\PadRelay[^-]' 'Installer must not write PadRelay Legacy config.'
Assert-NotMatch $iss '\{localappdata\}\\PadRelay[^-]' 'Installer must not install over PadRelay Legacy.'
Assert-NotMatch $iss 'Software\\PadRelay\\' 'Installer must not write the PadRelay Legacy setup key directly.'
Assert-True (([regex]::Matches($iss, '\bExec\s*\(')).Count -eq 2) 'Exec may start only the validated Legacy uninstaller and the installed PadRelay (reopened after an unfinished update or a Check setup change).'
Assert-True (([regex]::Matches($iss, "Exec\(AddBackslash\(UpgradeDir\) \+ 'PadRelay-Next\.exe', '--after-update', UpgradeDir, SW_SHOWNORMAL, ewNoWait, Code\)")).Count -eq 1) 'After an unfinished update, Exec may only reopen the installed PadRelay-Next.exe.'
Assert-True (([regex]::Matches($iss, "Exec\(UninsNow, LegacyUninstallOptions, '', SW_HIDE, ewWaitUntilTerminated, Status\)")).Count -eq 1) 'Exec must launch only the validated Legacy uninstaller per-user.'
Assert-True (([regex]::Matches($iss, 'ShellExec\s*\(')).Count -eq 1) 'Only the verified driver installer may be started.'
Assert-True (([regex]::Matches($iss, "ShellExec\('runas', DriverTempPath\(\), DriverOptions,")).Count -eq 1) 'The only launch must be the verified driver installer with runas.'
Assert-True (([regex]::Matches($iss, 'DeleteFile\s*\(')).Count -eq 1) 'Setup may delete only its temporary driver copy.'
Assert-Match $iss 'DeleteFile\(DriverTempPath\(\)\)' 'Temporary driver cleanup must use DriverTempPath().'
Assert-Match $iss "(?s)PrepareLegacyAction\(WizardSilent, LegacyPresentAtStart, UserChoseLegacyRemove\(\)\);.*?if Action <> 'remove' then.*?DetectLegacyInstall\(VersionNow, UninsNow, DirNow\).*?CanOpenPathForWrite\(AddBackslash\(DirNow\) \+ 'PadRelay\.exe', Reason\).*?PreserveUsbipBeforeLegacyUninstall\(\);.*?Exec\(UninsNow, LegacyUninstallOptions, '', SW_HIDE, ewWaitUntilTerminated, Status\)" 'Legacy removal must be guarded by policy, path validation, busy check, and driver preservation.'
Assert-Match $iss "(?s)PrepareDriverChange\(WizardSilent, DriverPresentAtStart, UserChoseDriverInstall\(\)\);.*?if Action <> 'install' then.*?AcquireDriver\(Verified\).*?UsbipDriverPresent\(VersionNow\).*?ShellExec\('runas', DriverTempPath\(\), DriverOptions," 'Driver install must follow a silent/existing-driver guard, verification, and a second presence check.'
Assert-True (([regex]::Matches($iss, 'DriverChoicePage\.SelectedValueIndex := (\d)') | ForEach-Object { $_.Groups[1].Value }) -join '' -eq '0') 'Install must be the default, so games can use the controller.'
Assert-Match $iss 'Not now\. I can still set up and test my controls' 'The choice page must offer to go on without the driver.'
Assert-NotMatch $iss '(?m)^LicenseFile=' 'The GPL needs no agreement to use PadRelay. Setup installs the licence text instead.'
Assert-Match $iss 'procedure OfferDriverInstall\(\);' 'Driver setup must be a procedure so it cannot abort PrepareToInstall by returning an error.'
Assert-Match $iss '(?s)Result := CheckInstallFiles\(\);\s+if \(Result <> ''''\) and WizardSilent and \(not UpdateMode\) then\s+Result := CloseRunningPadRelay\(\)\s+else if Result <> '''' then\s+begin\s+if RetryFileCheck\(Result\) then\s+Result := CheckInstallFiles\(\)\s+else\s+(?://[^\r\n]*\s+)*Result := ''Setup was canceled\. PadRelay was not changed\.'';\s+end;\s+if Result <> '''' then\s+Exit;.*?RemoveLegacyIfChosen\(\);\s+OfferDriverInstall\(\);' 'PrepareToInstall may block only on files in use, not on a skipped or failed driver or Legacy removal.'
$closeRunning = Get-Content -LiteralPath (Join-Path $packagingDir 'CloseRunning.iss') -Raw
$instanceRs = Get-Content -LiteralPath (Join-Path $repoRoot 'rust\src\instance\windows.rs') -Raw
Assert-Match $iss '#include "CloseRunning\.iss"' 'Installer must include CloseRunning.iss.'
Assert-Match $instanceRs 'const LIVE: &str = r"Local\\PadRelay\.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C";' 'The editor lock key must match the quit event Setup signals.'
Assert-Match $closeRunning "PadRelayQuitEvent = 'Local\\PadRelay\.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C\.Quit'" 'Setup must signal the editor''s clean-quit event before replacing files.'
Assert-Match $iss '(?s)function RetryFileCheck.*?Problem := CloseRunningPadRelay\(\);.*?TaskDialogMsgBox' 'Setup must close PadRelay automatically before asking the player anything.'
Assert-Match $iss "(?s)function CloseRunningPadRelay\(\): String;.*?if TerminalPadRelayRunningIn\(ExpandConstant\('\{app\}'\)\) then\s+Exit;\s+if AskPadRelayToQuit\(\) then" 'Setup must never signal quit or close anything while a terminal PadRelay session (game launch, configure, run) is running.'
Assert-Match $iss 'Parameters: "--after-update"; WorkingDir: "\{app\}"; Flags: nowait skipifnotsilent; Check: RelaunchAfterUpdate' 'An in-app update must reopen PadRelay when it finishes.'
$upgradeSkip = [regex]::Match($iss, '(?s)if UpgradeAtStart and \(\(PageID = wpSelectDir\).*?\bthen\b').Value
Assert-True ($upgradeSkip -and $upgradeSkip -notmatch 'LegacyChoicePage|DriverChoicePage') 'Updates must still ask about PadRelay Legacy and a missing driver.'
Assert-Match $closeRunning 'StartsWith\(\$d, \[StringComparison\]::OrdinalIgnoreCase\)' 'Setup may only close PadRelay processes started from its own install folder.'

$offerPath = Join-Path $packagingDir 'DriverOffer.iss'
$offer = Get-Content -LiteralPath $offerPath -Raw
$stableDriver = Get-Content -LiteralPath (Join-Path $repoRoot 'installer\Driver.iss') -Raw
$stableSetup = Get-Content -LiteralPath (Join-Path $repoRoot 'installer\PadRelay.iss') -Raw
foreach ($pin in @('USBIPVersion', 'USBIPFile', 'USBIPURL', 'USBIPSHA256', 'USBIPBytes')) {
    $stablePin = Get-IssAssign $stableDriver $pin
    $nextPin = Get-IssAssign $offer $pin
    Assert-True ($stablePin -eq $nextPin) "Pinned $pin must match stable Driver.iss. Stable: $stablePin Next: $nextPin"
}
Assert-True ((Get-IssAssign $stableSetup 'DriverOptions') -eq (Get-IssAssign $offer 'DriverOptions')) 'Driver installer options must match PadRelay Legacy.'
Assert-True ((Get-IssAssign $stableSetup 'DriverKey') -eq (Get-IssAssign $offer 'UsbipUninstallKey')) 'Driver detection key must match PadRelay Legacy.'
Assert-NotMatch $offer 'ShellExec\s*\(|\bExec\s*\(|\brunas\b|RegWrite|RegDelete|UninstallString|SetupSettings' 'Verification code must not elevate, write, or start the driver.'
Assert-Match $offer 'DriverDownload\.Add\(USBIPURL, USBIPFile, USBIPSHA256\)' 'Download must pin the upstream URL and SHA-256.'
Assert-Match $offer 'ShowBaseNameInsteadOfUrl := False' 'The download page must show the upstream URL.'
Assert-Match $offer 'if Silent then\s+Result := ''skip-silent''' 'Silent setup must skip driver changes before any other branch.'
Assert-Match $offer 'if Done or WizardSilent then\s+Exit' 'A silent acquire attempt must leave before the retry prompt.'
Assert-True (([regex]::Matches($offer, 'https://')).Count -eq 1) 'DriverOffer.iss must name only the pinned upstream URL.'

$guide = Get-Content -LiteralPath (Join-Path $packagingDir 'FIRST-USE-GUIDE.txt') -Raw
$notices = Get-Content -LiteralPath (Join-Path $packagingDir 'THIRD-PARTY-NOTICES.txt') -Raw
$usbipVersion = (Get-IssAssign $offer 'USBIPVersion').Trim("'")
$usbipHash = (Get-IssAssign $offer 'USBIPSHA256').Trim("'")
$usbipBytes = Get-IssAssign $offer 'USBIPBytes'
$url = "https://github.com/vadimgrn/usbip-win2/releases/download/v.$usbipVersion/USBip-$usbipVersion-x64.exe"
Assert-Match $guide ([regex]::Escape($url)) 'First-use guide must name the pinned upstream installer URL.'
Assert-Match $guide ([regex]::Escape($usbipHash)) 'First-use guide must publish the pinned SHA-256.'
Assert-Match $guide ([regex]::Escape($usbipBytes)) 'First-use guide must publish the pinned size.'
Assert-Match $notices ([regex]::Escape($usbipHash)) 'Third-party notices must publish the pinned SHA-256.'
Assert-Match $guide 'Silent Setup does not download the driver' 'First-use guide must say silent setup does not download the driver.'
Assert-Match $guide 'Uninstall does not remove the driver' 'First-use guide must say uninstall does not remove the driver.'
Assert-Match $notices 'does not bundle usbip-win2' 'Notices must say the driver is not bundled.'
Assert-NotMatch $guide 'NEVER downloads' 'First-use guide must not claim Setup never downloads the driver.'
Assert-NotMatch $notices 'does NOT bundle, download, install, or start' 'Notices must describe the explicit install choice.'

$runFiles = @([regex]::Matches($iss, '(?m)^Filename:.*$') | ForEach-Object { $_.Value })
Assert-True ($runFiles.Count -eq 3) 'Setup may launch only PadRelay: the optional post-install launch and the reopen after an in-app update.'
Assert-Match $runFiles[0] 'PadRelay-Next\.exe' 'The post-install launch must be PadRelay.'
Assert-Match $runFiles[0] 'skipifsilent; Check: OfferLaunch$' 'The post-install launch must be skipped for silent setup and when Setup reopens PadRelay itself.'
Assert-Match $iss "(?s)function OfferLaunch\(\): Boolean;\s+begin\s+Result := \(not OldUpdater\) and \(ChangeMode = ''\);" 'Only a plain install offers Launch PadRelay; updates and Check setup changes reopen it.'
Assert-Match $runFiles[1] '^Filename: "\{app\}\\PadRelay-Next\.exe"; Parameters: "--after-update"; WorkingDir: "\{app\}"; Flags: nowait skipifsilent; Check: ReopenForOldUpdater$' 'An update opened by an older in-app updater must reopen PadRelay.'
Assert-Match $runFiles[2] '^Filename: "\{app\}\\PadRelay-Next\.exe"; Parameters: "--after-update"; WorkingDir: "\{app\}"; Flags: nowait skipifnotsilent; Check: RelaunchAfterUpdate$' 'The only other launch must reopen PadRelay after an in-app update.'
Assert-Match $iss "(?s)OldUpdater := UpgradeAtStart and \(not UpdateMode\) and \(not WizardSilent\) and \(ChangeMode = ''\) and\s+\(Pos\(Lowercase\(AddBackslash\(ExpandConstant\('\{localappdata\}'\)\) \+ 'PadRelay-Next\\updates\\v-'\)," 'Only Setup started from PadRelay''s own update folder counts as an older in-app update.'
Assert-Match $iss 'if OldUpdater and \(PageID = wpFinished\) and \(not RestartRequired\) then' 'The Finished page may be skipped only when no restart is needed.'
foreach ($run in $runFiles) { Assert-NotMatch $run 'USBip|usbip|runas' 'A post-install launch must not be the driver installer.' }

# Check setup in PadRelay reruns Setup for one question (/CHANGE=driver|legacy).
Assert-Match $iss "ChangeMode := Lowercase\(ExpandConstant\('\{param:CHANGE\|\}'\)\);" 'Setup must read the Check setup change.'
Assert-Match $iss "(?s)if \(\(ChangeMode <> 'driver'\) and \(ChangeMode <> 'legacy'\)\) or UpdateMode or\s+\(not UpgradeAtStart\) or WizardSilent then\s+ChangeMode := '';" 'Only an installed PadRelay with a visible wizard may run a Check setup change.'
Assert-Match $iss "(?s)function UserChoseDriverInstall\(\): Boolean;\s+begin\s+if WizardSilent or \(DriverChoicePage = nil\) or \(ChangeMode = 'legacy'\) then\s+Result := False" 'Removing Legacy must never install the driver.'
Assert-Match $iss "(?s)function UserChoseLegacyRemove\(\): Boolean;\s+begin\s+if WizardSilent or \(not LegacyPresentAtStart\) or \(LegacyChoicePage = nil\) or \(ChangeMode = 'driver'\) then\s+Result := False" 'Installing the driver must never remove Legacy, even though Remove is that page''s default.'
Assert-Match $iss "(?s)else if \(ChangeMode <> ''\) and \(DriverChoicePage <> nil\) and \(PageID = DriverChoicePage\.ID\) then\s+Result := \(ChangeMode <> 'driver'\) or DriverPresentAtStart\s+else if \(ChangeMode <> ''\) and \(LegacyChoicePage <> nil\) and \(PageID = LegacyChoicePage\.ID\) then\s+Result := \(ChangeMode <> 'legacy'\) or \(not LegacyPresentAtStart\)" 'A Check setup change must show only its own question.'
Assert-Match $iss "(?s)procedure DeinitializeSetup\(\);\s+begin\s+if Reopened then\s+Exit;\s+if \(UpdateMode and UpgradeAtStart and \(not InstallFinished\)\) or\s+\(\(ChangeMode <> ''\) and \(not RestartNow\)\) then\s+ReopenPadRelay\(\);" 'A Check setup change must always reopen PadRelay unless Windows restarts now.'
Assert-Match $iss "RestartNow := RestartRequired and WizardForm\.YesRadio\.Checked;" 'Only a restart the player accepted may keep PadRelay closed.'
Assert-Match $iss "(?s)procedure CancelButtonClick\(CurPageID: Integer; var Cancel, Confirm: Boolean\);\s+begin\s+if \(ChangeMode <> ''\) and \(CurPageID <> wpInstalling\) then\s+Confirm := False;" 'Cancelling a Check setup change must not warn that PadRelay will not be installed.'
Assert-Match $iss "(?s)Nothing := NothingToChange\(\);\s+if Nothing <> '' then\s+begin.*?ReopenPadRelay\(\);\s+Result := False;" 'A change with nothing left to do must reopen PadRelay instead of reinstalling.'
Assert-Match $iss "(?s)if \(LegacyChoicePage <> nil\) and \(CurPageID = LegacyChoicePage\.ID\) then\s+LegacyKeptByChoice := LegacyChoicePage\.SelectedValueIndex = 1;" 'Only an explicit Keep on the Legacy page may stop PadRelay from asking again.'
Assert-Match $iss "(?s)if LegacyKeptByChoice and \(LegacyOutcome = 'keep'\) then\s+RememberLegacyKept\(\);" 'Setup must remember Keep only once Legacy was actually kept.'
Assert-Match $iss "ExpandConstant\('\{userappdata\}\\PadRelay-Next\\legacy-question\.seen'\)" 'The Keep marker must sit beside the PadRelay profiles.'
$filesSection = [regex]::Match($iss, '(?s)\[Files\](.*?)(\r?\n\[)').Groups[1].Value
Assert-NotMatch $filesSection 'PadRelayBridge' 'The native transport needs no Go bridge.'
Assert-NotMatch $filesSection 'USBip-' 'The driver installer must not be bundled.'

# Mandatory files, shortcuts, postinstall launch, and driver guidance
foreach ($requiredFile in @(
    'PadRelay-Next.exe',
    'PadRelay-Next-CLI.exe',
    'SDL3.dll',
    'LICENSE.txt',
    'NOTICE.md',
    'THIRD-PARTY-NOTICES.txt',
    'FIRST-USE-GUIDE.txt',
    'licenses\\\*'
)) {
    Assert-Match $filesSection $requiredFile "Installer [Files] must package $requiredFile."
}
Assert-Match $iss '(?m)^Name:\s*desktopicon;' 'Installer must offer an optional desktop shortcut task.'
Assert-Match $iss '(?m)^Filename:\s*"\{app\}\\PadRelay-Next\.exe".*postinstall' 'Installer must offer optional postinstall launch.'
Assert-Match $iss 'usbip-win2' 'Installer must include clear usbip-win2 first-use guidance.'
Assert-Match $guide '%APPDATA%\\PadRelay-Next' 'The guide must say where profiles are kept.'

Write-Host 'Static .iss checks passed.'

# 2. Probe success, cancel, failure, and the no-network silent path.
# The probe never starts the driver installer and never downloads.
$probeScript = Join-Path $packagingDir 'Test-DriverOffer.ps1'
if ($Iscc) {
    & $probeScript -Iscc $Iscc
} else {
    & $probeScript
}

# 2b. Probe Legacy upgrade detection, path validation, and policy.
$legacyProbeScript = Join-Path $packagingDir 'Test-LegacyUpgrade.ps1'
if ($Iscc) {
    & $legacyProbeScript -Iscc $Iscc
} else {
    & $legacyProbeScript
}

# 2c. Probe that Setup closes a running PadRelay from its own folder only.
$closeProbeScript = Join-Path $packagingDir 'Test-CloseRunning.ps1'
if ($Iscc) {
    & $closeProbeScript -Iscc $Iscc
} else {
    & $closeProbeScript
}

# 3. Optional build + metadata verification (never executes installer)
if ($OutDir) {
    $effectiveInput = if ($InputDir) { $InputDir } else { Join-Path $repoRoot 'dist\rust-next' }
    if (-not (Test-Path -LiteralPath $effectiveInput)) {
        throw "Verification failed: Input directory does not exist: $effectiveInput"
    }
    $inputFull = [IO.Path]::GetFullPath((Resolve-Path -LiteralPath $effectiveInput).Path).TrimEnd('\')
    $outputFull = [IO.Path]::GetFullPath($OutDir).TrimEnd('\')
    if ($outputFull.Equals($inputFull, [StringComparison]::OrdinalIgnoreCase) -or
        $outputFull.StartsWith($inputFull + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Verification failed: OutDir must be a different directory from the read-only build input.'
    }

    function Get-DirectoryManifest([string]$Path) {
        $full = (Resolve-Path -LiteralPath $Path).Path
        $files = @(Get-ChildItem -LiteralPath $full -Recurse -File -Force | Sort-Object FullName)
        $lines = foreach ($file in $files) {
            $rel = $file.FullName.Substring($full.Length).TrimStart('\')
            $fileHash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
            '{0}  {1}' -f $fileHash, $rel
        }
        return ($lines -join "`n")
    }

    $inputBefore = Get-DirectoryManifest $inputFull
    $buildParams = @{
        VerifyFiles = $VerifyFiles
        OutDir  = $OutDir
        Version = $Version
    }
    if ($Iscc) { $buildParams.Iscc = $Iscc }
    if ($InputDir) { $buildParams.InputDir = $InputDir }

    & $buildScript @buildParams
    $inputAfter = Get-DirectoryManifest $inputFull
    Assert-True ($inputBefore -eq $inputAfter) 'Build input was modified. dist/rust-next must stay read-only.'

    $installerName = 'PadRelay-Next-Setup-x64.exe'
    $installerPath = Join-Path $OutDir $installerName
    $shaPath = Join-Path $OutDir "$installerName.sha256"

    Assert-True (Test-Path -LiteralPath $installerPath -PathType Leaf) "Missing compiled installer: $installerPath"
    Assert-True (Test-Path -LiteralPath $shaPath -PathType Leaf) "Missing SHA-256 file: $shaPath"

    $fileItem = Get-Item -LiteralPath $installerPath
    Assert-True ($fileItem.Length -gt 1024 * 1024) "Installer size unexpectedly small ($($fileItem.Length) bytes)."

    # Verify SHA-256 checksum file format and value
    $shaContent = (Get-Content -LiteralPath $shaPath -Raw).Trim()
    Assert-True ($shaContent -match "^([0-9a-f]{64})  $([regex]::Escape($installerName))$") 'SHA-256 file format mismatch.'
    $recordedHash = $Matches[1]
    $actualHash = (Get-FileHash -LiteralPath $installerPath -Algorithm SHA256).Hash.ToLowerInvariant()
    Assert-True ($recordedHash -eq $actualHash) "SHA-256 mismatch: recorded=$recordedHash actual=$actualHash"

    # Verify PE VersionInfo metadata without executing the installer
    # (Inno Setup pads fixed-width VS_VERSION_INFO strings with trailing spaces.)
    $vi = $fileItem.VersionInfo
    $productName = $vi.ProductName.Trim()
    $productVersion = $vi.ProductVersion.Trim()
    $fileDescription = $vi.FileDescription.Trim()
    $companyName = $vi.CompanyName.Trim()
    $fileVersion = $vi.FileVersion.Trim()

    Assert-True ($productName -eq 'PadRelay') "Unexpected ProductName: '$productName'"
    Assert-True ($productVersion -eq $Version) "Unexpected ProductVersion: '$productVersion' (expected '$Version')"
    Assert-True ($fileDescription -like 'PadRelay * Setup*' -and $fileDescription -like '*x64*') "Unexpected FileDescription: '$fileDescription'"
    Assert-True ($companyName -eq 'PadRelay contributors') "Unexpected CompanyName: '$companyName'"
    Assert-True ($fileVersion -eq $Version) "Unexpected FileVersion: '$fileVersion'"

    # Verify no leftover staging directories in OutDir
    $leftoverStage = @(Get-ChildItem -LiteralPath $OutDir -Directory -Force -Filter '.s-*')
    Assert-True ($leftoverStage.Count -eq 0) 'Temporary staging directory was not cleaned up.'

    Write-Host "Build & metadata verification passed:"
    Write-Host "  Artifact:        $installerPath"
    Write-Host "  Size:            $($fileItem.Length) bytes"
    Write-Host "  SHA-256:         $actualHash"
    Write-Host "  ProductName:     $productName"
    Write-Host "  ProductVersion:  $productVersion"
    Write-Host "  FileVersion:     $fileVersion"
    Write-Host "  FileDescription: $fileDescription"
    Write-Host "  CompanyName:     $companyName"
}
