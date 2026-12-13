# Use a code-signing key already enrolled in the maintainer's Windows store.
# Never read a key or password from the source tree.
function Get-ReleaseSigner([string]$Thumbprint) {
    if ($Thumbprint -notmatch '^[a-fA-F0-9]{40}$') {
        throw 'Supply a 40-digit code-signing certificate thumbprint.'
    }
    $params = @('sign', '/fd', 'SHA256', '/sha1', $Thumbprint,
                '/tr', 'http://timestamp.digicert.com', '/td', 'SHA256')
    $cert = Get-Item -LiteralPath "Cert:\CurrentUser\My\$Thumbprint" -ErrorAction SilentlyContinue
    if (!$cert) {
        $cert = Get-Item -LiteralPath "Cert:\LocalMachine\My\$Thumbprint" -ErrorAction SilentlyContinue
        $params += '/sm'
    }
    if (!$cert -or !$cert.HasPrivateKey -or !$cert.Verify() -or
        $cert.EnhancedKeyUsageList.ObjectId -notcontains '1.3.6.1.5.5.7.3.3') {
        throw 'A trusted code-signing certificate with a private key is required.'
    }

    $signtool = Get-Command signtool.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (!$signtool) {
        $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
        $signtool = Get-ChildItem -Path "$sdk\*\x64\signtool.exe" -File -ErrorAction SilentlyContinue |
            Sort-Object FullName -Descending | Select-Object -First 1
        if (!$signtool) { throw 'Add the Windows SDK signtool.exe to PATH.' }
        $tool = $signtool.FullName
    } else {
        $tool = $signtool.Source
    }
    return [PSCustomObject]@{
        Tool = $tool
        Arguments = $params
        Thumbprint = $Thumbprint
        # Inno substitutes quotes and a quoted path to each file being signed.
        Inno = '/Spadrelay=$q{0}$q {1} $f' -f $tool, ($params -join ' ')
    }
}

function Test-ReleaseSignature($Signer, [string]$File) {
    Invoke-Checked $Signer.Tool @('verify', '/pa', $File)
    $signature = Get-AuthenticodeSignature -LiteralPath $File
    if ($signature.Status -ne 'Valid' -or !$signature.TimeStamperCertificate -or
        $signature.SignerCertificate.Thumbprint -ne $Signer.Thumbprint) {
        throw "A valid signature and timestamp are required for $File."
    }
}
