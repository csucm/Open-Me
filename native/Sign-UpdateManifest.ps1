param(
    [Parameter(Mandatory)][string]$Catalog,
    [Parameter(Mandatory)][string]$Output,
    [string]$KeyStore = (Join-Path (Split-Path $PSScriptRoot -Parent) '.build/update-signing/publisher-key.dpapi')
)
$ErrorActionPreference = 'Stop'
# Run locally as the publisher; no account token and no plaintext private key is written.
$release = Get-Content -LiteralPath $Catalog -Raw | ConvertFrom-Json
if ($release -is [array]) { throw 'Pass the single GitHub release to publish.' }
if ($release.draft -or $release.tag_name -cnotmatch '^native-v\d+\.\d+\.\d+(?:\.0)?$') { throw 'Not a public native release.' }
$version = [version]$release.tag_name.Substring(8)
$name = 'Open-Revo-' + $version.ToString(3) + '-Setup-x64.exe'
$assets = @($release.assets | Where-Object name -CEQ $name)
if ($assets.Count -ne 1 -or $assets[0].digest -cnotmatch '^sha256:[0-9a-fA-F]{64}$' -or
    $assets[0].size -le 0 -or $assets[0].size -gt 512MB) { throw 'Invalid installer metadata.' }
$expected = 'https://github.com/csucm/open-revo-winUI3/releases/download/' + $release.tag_name + '/' + $name
if ($assets[0].browser_download_url -ine $expected) { throw 'Unexpected repository or installer URL.' }
$payload = [Text.Encoding]::UTF8.GetBytes('[' + (Get-Content -LiteralPath $Catalog -Raw) + ']')
if ($payload.Length -gt 1MB) { throw 'Catalog exceeds size limit.' }
$secret = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $KeyStore)),
    $null, [Security.Cryptography.DataProtectionScope]::CurrentUser)
$signer = [Security.Cryptography.RSA]::Create()
try {
    $read = 0
    $signer.ImportPkcs8PrivateKey($secret, [ref]$read)
    $source = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'src/OpenRevo.Core/SignedUpdateCatalog.cs') -Raw
    $publicPem = [regex]::Match($source, '-----BEGIN PUBLIC KEY-----[\s\S]*?-----END PUBLIC KEY-----').Value
    $verifier = [Security.Cryptography.RSA]::Create()
    try {
        $verifier.ImportFromPem($publicPem)
        $signature = $signer.SignData($payload, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pss)
        if (!$verifier.VerifyData($payload, $signature, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pss)) {
            throw 'Publisher key does not match the key pinned in source.'
        }
    } finally { $verifier.Dispose() }
    $manifest = [ordered]@{ Schema = 1; Payload = [Convert]::ToBase64String($payload); Signature = [Convert]::ToBase64String($signature) }
    [IO.File]::WriteAllText([IO.Path]::GetFullPath($Output), ($manifest | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
} finally {
    [Security.Cryptography.CryptographicOperations]::ZeroMemory($secret)
    $signer.Dispose()
}
Get-FileHash -LiteralPath $Output -Algorithm SHA256 | Select-Object Path, Hash
