# Compiled into the resident. No path, script, registry name or service name
# is accepted from the panel. Exit 10 = no applicable package, 11 = OEM error.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$system = [Environment]::SystemDirectory
$env:PSModulePath = [IO.Path]::Combine($system, 'WindowsPowerShell\v1.0\Modules')
$windows = [IO.Directory]::GetParent($system).FullName
$env:Path = "$system;$windows"
$schemes = @('381b4222-f694-41f0-9685-ff5bb260df2e','8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c','a1841308-3541-4fab-bc81-f71556f20b4a','e9a42b02-d5df-448d-aa00-03f14749eb61')
$machine = [Microsoft.Win32.Registry]::LocalMachine
$clean = $true
foreach ($id in $schemes) {
    $group = $null
    try {
        $group = $machine.OpenSubKey("SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\$id\54533251-82be-4824-96c1-47b60b740d00", $true)
        if ($null -eq $group) { continue }
        foreach ($suffix in '100','101','102') {
            $key = "75b0ae3f-bce0-45a7-8c89-c9611c25e$suffix"
            $group.DeleteSubKeyTree($key,$false)
            if ($group.GetSubKeyNames() -contains $key) { $clean = $false }
        }
    } catch { $clean = $false }
    finally { if ($group) { $group.Dispose() } }
}
if (!$clean) { exit 12 }

function Test-TrustedItem([IO.FileSystemInfo]$item) {
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { return $false }
    $acl = Get-Acl -LiteralPath $item.FullName
    $trusted = @('S-1-5-18','S-1-5-32-544','S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
    if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin $trusted) { return $false }
    foreach ($ace in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])) {
        if ($ace.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) { continue }
        if ($ace.AccessControlType -eq 'Allow' -and $ace.IdentityReference.Value -notin $trusted -and
            ([int64]$ace.FileSystemRights -band 0x500d0156)) { return $false }
    }
    return $true
}
function Test-Applicable([string]$name, [bool]$amd, [string]$processor) {
    if ($amd) { return $name -in @($processor,'AMD.Power.NVMe.ppkg') }
    return $name -match '^(?:ppm-[a-z0-9._-]+|AistonePowerManagement|(?=[a-z0-9._-]*intel)(?=[a-z0-9._-]*(?:power|ppm))[a-z0-9._-]+)\.ppkg$'
}
$cpu = [Microsoft.Win32.Registry]::GetValue('HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\CentralProcessor\0','VendorIdentifier','')
$amd = $env:OPENME_BLD -eq '1' -or $cpu -eq 'AuthenticAMD'
if (!$amd -and $cpu -ne 'GenuineIntel') { exit 10 }
$failed = $false
if ($amd -and ($null -ne $machine.OpenSubKey('SYSTEM\CurrentControlSet\Services\AmdPpkgSvc'))) {
    $wasRunning = $false
    try {
        $svc = Get-Service -Name AmdPpkgSvc
        if ($svc.Status -eq 'Running') {
            $wasRunning = $true
            Restart-Service -Name AmdPpkgSvc -ErrorAction Stop
            $svc.WaitForStatus('Running',[TimeSpan]::FromSeconds(15))
        } elseif ($svc.Status -ne 'Stopped') { $failed = $true }
    } catch {
        $failed = $true
        if ($wasRunning) { Start-Service -Name AmdPpkgSvc -ErrorAction SilentlyContinue }
    }
}
$build = [int][Microsoft.Win32.Registry]::GetValue('HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion','CurrentBuildNumber',0)
$processor = if ($build -ge 22000) { 'AMD.Power.Processor.2.ppkg' } else { 'AMD.Power.Processor.ppkg' }
$common = [Environment]::GetFolderPath('CommonApplicationData')
$installed = @{}
foreach ($d in @("$windows\Provisioning\Packages","$common\Microsoft\Provisioning")) {
    if (![IO.Directory]::Exists($d)) { continue }
    try {
        $dir = [IO.DirectoryInfo]::new($d)
        if (!(Test-TrustedItem $dir.Parent) -or !(Test-TrustedItem $dir)) { continue }
        foreach ($file in $dir.EnumerateFiles('*.ppkg')) {
            if (!(Test-Applicable $file.Name $amd $processor) -or $installed.ContainsKey($file.Name)) { continue }
            if (!(Test-TrustedItem $file)) { continue }
            $pin = [IO.File]::Open($file.FullName,'Open','Read','Read')
            try {
                $res = Install-ProvisioningPackage -PackagePath $file.FullName -QuietInstall -ForceInstall -ErrorAction Stop
                if ($res -and $res.PSObject.Properties['IsInstalled'] -and !$res.IsInstalled) { $failed = $true }
                else { $installed[$file.Name] = $true }
            } catch { $failed = $true }
            finally { $pin.Dispose() }
        }
    } catch { $failed = $true }
}
if ($failed) { exit 11 }
if ($installed.Count -eq 0) { exit 10 }
if ($amd -and $installed.Count -ne 2) { exit 11 }
exit 0
