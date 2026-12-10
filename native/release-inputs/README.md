# Open-Revo 0.7.4 source and build inputs

This tree contains the source corresponding to the Windows x64 installer. The build uses .NET SDK 10.0.402, the Rust MSVC x64 toolchain, Visual Studio C++ Build Tools, the Windows SDK and Inno Setup. Run the commands from the checkout root.

## Full and Mini

```powershell
New-Item -ItemType Directory -Force .build | Out-Null
Copy-Item -Recurse native/release-inputs/locks .build/locks
Copy-Item -Recurse native/release-inputs/mini-assets .build/mini-assets

$common = @('-p:Platform=x64', '-p:Configuration=Release',
    '-p:VisualBoundaryCandidate=true', '-p:PublicReleaseVersion=0.7.4',
    '-p:InternalBuildVersion=1.1.2', '-p:IncludeSourceRevisionInInformationalVersion=false')
$full = @('-p:RevoUICandidateRole=PanelAot', '-p:ResidentPanelHost=true',
    '-p:NativeResidentCore=true', '-p:PublishProfile=RevoUIAot',
    '-p:WindowsAppSDKSelfContained=false')
$mini = @('-p:RevoUICandidateRole=Mini')

dotnet restore native/src/OpenRevo.Native/OpenRevo.Native.csproj --locked-mode @common @full
dotnet publish native/src/OpenRevo.Native/OpenRevo.Native.csproj --no-restore @common @full -o .build/full
dotnet restore native/src/OpenRevo.Mini/OpenRevo.Mini.csproj --locked-mode @common @mini
dotnet publish native/src/OpenRevo.Mini/OpenRevo.Mini.csproj --no-restore @common @mini -o .build/mini
```

The resident contract assembly and readonly library inputs are in `contracts/` and `readonly/` beside this guide. The contract assembly source is under `contracts/sources/`. Mini artwork is included at the raster resolution used by the release.

## Resident and installer

```powershell
cargo build --manifest-path native/src/OpenRevo.CoreBridge/Cargo.toml --package openrevo-native-bridge --release --locked --features visual-boundary1 --lib --bin openrevo-resident --target x86_64-pc-windows-msvc
```

Build the installed launcher, Tools and PluginWorker from their projects under `native/src/` using Release, x64 and `VisualBoundaryCandidate=true`. Their NuGet locks are under `managed-locks/`. The Windows task entry and folder-selection DLL can be built with `native/installer/build-filter.ps1`.

`native/packaging/Compose-ResidentPayload.py` composes the resident, panels and installer validator from hashed component manifests. The layout uses the `panel-native`, `panel-mini`, `ui-readonly` and `PluginWorker` directories. The Inno Setup recipe is `native/installer.iss`. Supply the composed payload through `AppPayloadDir` and compile using the `AppVersion=0.7.4`, `InternalBuildVersion=1.1.2.0`, `NativeResident` and `ResidentLayout` defines. The bundled release text and input lock are inputs to the launcher and installer validation.

`SOURCE-PROVENANCE.json` records source hashes from the build inputs and the paths adjusted for portability in this source distribution. Toolchain and environment differences can affect rebuilt binary hashes.
