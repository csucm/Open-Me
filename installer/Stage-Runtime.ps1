param([Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{32}$')][string]$BuildId)
$ErrorActionPreference='Stop'
$out=Join-Path (Split-Path -Parent $PSScriptRoot) "build-out/$BuildId"
$src="$out/candidate"
$dest="$out/Runtime"
$manifest=Get-Content "$src/single-ui.json" -Raw | ConvertFrom-Json
if($manifest.frontend -ne 72 -or $manifest.build -cne $BuildId -or ($manifest.files.path -join ',') -cne 'openme-ui.exe,RevoCore.exe,openme-pair.sha256'){throw 'Unknown candidate'}
New-Item -ItemType Directory -Path $dest | Out-Null
$names='OpenMe.UI.exe','OpenMe.Core.exe','pair.sha256'
$lines=foreach($i in 0,1){
    $item=$manifest.files[$i]
    Copy-Item -LiteralPath "$src/$($item.path)" -Destination "$dest/$($names[$i])"
    if((Get-FileHash -LiteralPath "$dest/$($names[$i])").Hash -cne $item.sha256){throw 'Changed candidate'}
    $item.path=$names[$i]
    "$($item.sha256)  $($item.path)"
}
[IO.File]::WriteAllLines("$dest/pair.sha256",[string[]]$lines,[Text.Encoding]::ASCII)
$manifest.files[2].path=$names[2]
$manifest.files[2].bytes=(Get-Item "$dest/pair.sha256").Length
$manifest.files[2].sha256=(Get-FileHash "$dest/pair.sha256").Hash
$manifest|ConvertTo-Json -Depth 5|Set-Content "$dest/manifest.json" -Encoding ascii
