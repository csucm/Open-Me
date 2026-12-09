// Generated transport declarations; DO NOT EDIT.
// Structurally closed wire roots; product pairing is verified separately.
// Schema SHA256: d9815cbe6341b5508b3c4a946035f4639dcf93240d6312f6bba39004f16d81cd
// Generator SHA256: c903c2a685d5724ef4d6f62cb969b3900d23f1c988e23e35b6cf8769e1e3eb5f
#nullable enable
using System;
using System.Linq;
using System.Text.Json.Serialization;

namespace OpenRevo.ResidentProtocol;

public static partial class PanelProtocol
{
    public const int Revision = 15;
    public const int FrontendContract = 2;
    public const int MaximumIccBytes = 4194304;
    public const int MaximumTuningPresetBytes = 1048576;
    public const string PipePrefix = "OpenRevo.Resident.Panel.";
    public const string TrayDefault = "performance,gpu,battery,panel";
    public static readonly string[] TrayIds = ["performance", "gpu", "battery", "panel", "boost", "awake"];
    public const int VisualContract = 1;
    public const string Profile = "V15VisualBoundary1";
    public const string TransportSchemaDigest = "d9815cbe6341b5508b3c4a946035f4639dcf93240d6312f6bba39004f16d81cd";
    public const string TransportGeneratorDigest = "c903c2a685d5724ef4d6f62cb969b3900d23f1c988e23e35b6cf8769e1e3eb5f";
}

public enum PanelWakeTarget { Default = 0, Mini = 1, Full = 2, Settings = 3, Updates = 4 }

public enum PanelFrontendRole { Mini = 1, Full = 2 }

public enum PanelFrontendPhase { Preparing = 1, Active = 2, Yielding = 3, Parked = 4, Retiring = 5 }

public enum PanelFrontendAction { Ready = 1, Yielded = 2, Switch = 3 }

public enum PanelDesktopGroup { Lighting = 1, Color = 2, Power = 3 }

public enum PanelTuningAction { Read = 1, Apply = 2, SetCeiling = 3, SelectPreset = 4, CreatePreset = 5, SavePreset = 6, RestorePreset = 7, RenamePreset = 8, ImportPreset = 9, ExportPreset = 10, DeletePreset = 11, SaveDeclared = 12, ApplyDeclared = 13, OpenDirectory = 14 }

public enum PanelCpuLimit { Pl1 = 0, Pl2 = 1, Pl4 = 2 }

public enum PanelMaintenanceAction { Read = 1, OpenData = 2, OpenDiagnostics = 3, PrepareMigration = 4, Migrate = 5, Reset = 6, ReadReport = 7, SetLogging = 8 }

public enum PanelApplicationAction { CheckUpdate = 1, DownloadUpdate = 2, CancelUpdate = 3, OpenUpdateDirectory = 4, ReadStartup = 5, SetStartup = 6, ShowTrayMenu = 7, ReadUpdatePreferences = 8, SetUpdateAutoCheck = 9, MarkUpdateShown = 10 }

public enum PanelUpdatePhase { Idle = 0, Checking = 1, Current = 2, Available = 3, Downloading = 4, Verified = 5, Cancelled = 6, Failed = 7 }

public enum PanelPreferenceKind { Theme = 1, SampleSeconds = 2, WakeMode = 3, MiniAutoHide = 4, BatteryOverride = 5, TrayTelemetry = 6, TrayContents = 7 }

public enum PanelPluginOperation { Refresh = 1, Enable = 2, Disable = 3, Revoke = 4, ReadView = 5, Input = 6, CloseViews = 7, OpenViews = 8, ReadState = 9, OpenDirectory = 10 }

public enum PanelPluginDestination { Overview = 1, Display = 2, Power = 3, Devices = 4, Settings = 5 }

public enum PanelPresentationDemand { Hidden = 0, Controls = 1, Overview = 2, Mini = 3, MiniGpu = 4, Lighting = 5 }

public enum PanelOperation { Takeover = 1, Release = 2, SelectMode = 3, SetBatteryLimit = 4, ToggleFanBoost = 5, ToggleKeepAwake = 6, Detach = 7, ReadGpu = 8, SelectGpu = 9, ReadSwitches = 10, ToggleCamera = 11, ToggleMicrophone = 12, ToggleWinLock = 13, ToggleWifi = 14, ToggleBluetooth = 15, ToggleTouchpad = 16, ToggleFnLock = 17, ReadDisplay = 18, SetBrightness = 19, BeginRefresh = 20, KeepRefresh = 21, RestoreRefresh = 22, LoadBackgroundPlugins = 23, StopBackgroundPlugins = 24, SetOsdEnabled = 25, SetOsdAppearance = 26, Desktop = 27, Plugins = 28, Preferences = 29, Layout = 30, ExitResident = 31, SetDeclaredFnLock = 32, PresentationDemand = 33, Tuning = 34, Maintenance = 35, Application = 36, Frontend = 37 }

public enum PanelFrameKind { Attached = 1, Snapshot = 2, Raise = 3, Result = 4, PluginNavigate = 5, TrayNotice = 6, Presentation = 7 }

public enum PanelOutcome { Applied = 1, ReadbackConfirmed = 2, CommandSent = 3, Rejected = 4, Busy = 5, Unknown = 6, Detached = 7, TrialStarted = 8, ConfigurationSaved = 9, ConfigurationSaveFailed = 10 }

public enum PanelRequestSettlement { Completed = 1, DeniedBusy = 2, DeniedClosing = 3, DeniedCancelled = 4, WaitCancelledOrTimedOut = 5, WaitChannelClosing = 6, WaitChannelDisconnected = 7, DeniedStaleLease = 8, DeniedNotReady = 9 }

public enum PanelDeviceExecution { NotRun = 1, Skipped = 2, CommandSent = 3, ReadbackConfirmed = 4, Rejected = 5, Unknown = 6 }

public enum PanelPersistenceState { NotApplicable = 1, NotAttempted = 2, Saved = 3, Failed = 4, Unknown = 5 }

public enum PanelPersistenceTarget { BatteryTargetFile = 1, GpuBootCheckpoint = 2, GpuBootAndPreferences = 3 }

public enum PanelGpuReadbackStage { Firmware = 1, Runtime = 2 }

[JsonPolymorphic(TypeDiscriminatorPropertyName = "Command")]
[JsonDerivedType(typeof(PanelReadDesktop), "read")]
[JsonDerivedType(typeof(PanelSetKeyboardRgb), "keyboard-rgb")]
[JsonDerivedType(typeof(PanelSetMonochrome), "keyboard-white")]
[JsonDerivedType(typeof(PanelUndoKeyboardRgb), "keyboard-undo")]
[JsonDerivedType(typeof(PanelSetLightingZone), "zone")]
[JsonDerivedType(typeof(PanelSetColor), "color")]
[JsonDerivedType(typeof(PanelApplyIcc), "icc-select")]
[JsonDerivedType(typeof(PanelImportIcc), "icc-import")]
[JsonDerivedType(typeof(PanelSetPowerPolicy), "power-policy")]
[JsonDerivedType(typeof(PanelSelectPowerPlan), "power-plan")]
[JsonDerivedType(typeof(PanelRecoverPowerPlans), "power-recovery")]
[JsonDerivedType(typeof(PanelSetLowRefresh), "display-auto-refresh")]
[JsonDerivedType(typeof(PanelScreenOff), "display-off")]
public abstract partial record PanelDesktopRequest
{
    [JsonIgnore] public bool Valid => this switch
    {
        PanelReadDesktop value => Enum.IsDefined(value.Group),
        PanelSetKeyboardRgb value => ((value.Rgb <= 16777215) && (value.Level >= 0 && value.Level <= 4)),
        PanelSetMonochrome value => (value.Level >= 0 && value.Level <= 255),
        PanelUndoKeyboardRgb value => true,
        PanelSetLightingZone value => ((value.Zone is "front" or "hinge" or "logo") && (value.Level >= 0 && value.Level <= 4) && (value.Speed >= 0 && value.Speed <= 4) && (value.Effect is 1 or 2 or 3 or 4 or 6 or 9 or 10 or 20) && (value.Rgb <= 16777215)),
        PanelSetColor value => ((value.PresetId is { Length: >= 1 and <= 100 }) && ((value.Values is null) || ((!value.Factory) && (value.Values is { Valid: true })))),
        PanelApplyIcc value => ((value.Profile is { Length: >= 1 and <= 512 }) && (value.Device is { Length: >= 1 and <= 128 })),
        PanelImportIcc value => ((value.Bytes >= 1 && value.Bytes <= PanelProtocol.MaximumIccBytes) && (value.FileName is { Length: >= 5 and <= 260 }) && (value.FileName is not null && value.FileName.All(character => !"/\\:".Contains(character))) && (value.FileName is not null && !value.FileName.Any(char.IsControl)) && (value.FileName is not null && (value.FileName.EndsWith(".icc", StringComparison.OrdinalIgnoreCase) || value.FileName.EndsWith(".icm", StringComparison.OrdinalIgnoreCase)))),
        PanelSetPowerPolicy value => (value.Key is "office" or "link" or "master" or "usb" or "recovery" or "disconnect_net" or "block_away" or "ignore_sysreq" or "disable_wake_timers" or "deep_sleep" or "hibernate_30m"),
        PanelSelectPowerPlan value => ((value.Scheme != Guid.Empty) && (value.Expected != Guid.Empty)),
        PanelRecoverPowerPlans value => value.Confirmed,
        PanelSetLowRefresh value => true,
        PanelScreenOff value => true,
        _ => false
    };
}

public static class PanelContractRules
{
    public static bool ValidUnicode(string? value)
    {
        if (value is null) return false;
        for (int i = 0; i < value.Length; i++)
        {
            if (char.IsHighSurrogate(value[i]))
            {
                if (++i >= value.Length || !char.IsLowSurrogate(value[i])) return false;
            }
            else if (char.IsLowSurrogate(value[i])) return false;
        }
        return true;
    }
    public static bool BatteryLimit(int? Value) => (Value.HasValue && (Value.Value is 60 or 80 or 100));
    public static bool TuningName(string? Name) => ((Name is null) || ((Name is { Length: >= 1 and <= 12 }) && (Name is not null && !Name.Any(char.IsControl))));
    public static bool FanCurveShape(PanelFanPoint[]? Curve) => ((Curve is { Length: 8 }) && (Curve is not null && Curve.All(item => item is not null && ((item.Celsius >= 30 && item.Celsius <= 100) && (item.Percent >= 0 && item.Percent <= 100)))));
    public static bool PresetIdentifier(string? Id) => ((Id is null) || ((Id is { Length: >= 1 and <= 64 }) && (Id is not null && Id.All(character => "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_".Contains(character)))));
    public static bool LoggingFilter(string? Filter) => (Filter is "" or "cooler" or "custom" or "light" or "power" or "ec" or "device" or "ui");
    public static bool OverviewItems(string[]? Items) => ((Items is { Length: <= 7 }) && (Items is not null && Items.All(item => item is "cpu" or "gpu" or "vram" or "fan" or "performance" or "battery" or "display")) && (Items is not null && Items.Distinct(StringComparer.Ordinal).Count() == Items.Length));
    public static bool TrayContents(string? Value) => (Value is not null && (Value.Length == 0 || Value.Split(',') is var idsValue && idsValue.All(id => PanelProtocol.TrayIds.Contains(id, StringComparer.Ordinal)) && idsValue.Distinct(StringComparer.Ordinal).Count() == idsValue.Length));
    public static bool PluginId(string? Id) => ((Id is { Length: >= 1 and <= 64 }) && (Id is { Length: > 0 } && char.IsAsciiLetterOrDigit(Id[0])) && (Id is not null && Id.All(character => "abcdefghijklmnopqrstuvwxyz0123456789-_".Contains(character))));
    public static bool Grant(string? Value) => ((Value is { Length: >= 1 and <= 64 }) && (Value is not null && Value.All(character => "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-".Contains(character))));
    public static bool ValidResultForRequest(PanelRequest Request, PanelFrame Frame) => ((Request is { Valid: true }) && (Frame is { Valid: true }) && (Request.Id == Frame.RequestId) && (Frame.Kind is PanelFrameKind.Result) && (Request.Operation switch { PanelOperation.SetBatteryLimit => (Frame is not null && (Frame.ResultFacts is not null && ((Frame.ResultFacts.ReadbackObserved is null) && (Frame.ResultFacts.GpuReadback is null) && (Frame.ResultFacts.Device is PanelDeviceExecution.NotRun or PanelDeviceExecution.CommandSent or PanelDeviceExecution.ReadbackConfirmed or PanelDeviceExecution.Rejected or PanelDeviceExecution.Unknown) && (Frame.ResultFacts.Persistence is not null && ((Frame.ResultFacts.Persistence.Target is null) || (Frame.ResultFacts.Persistence.Target.HasValue && (Frame.ResultFacts.Persistence.Target.Value is PanelPersistenceTarget.BatteryTargetFile))))))), PanelOperation.ReadGpu => (Frame is not null && (Frame.ResultFacts is not null && ((Frame.ResultFacts.ReadbackObserved is null) && (Frame.ResultFacts.Device is PanelDeviceExecution.NotRun or PanelDeviceExecution.ReadbackConfirmed or PanelDeviceExecution.Unknown) && ((Frame.ResultFacts.GpuReadback is null) || (Frame.ResultFacts.GpuReadback.HasValue && (Frame.ResultFacts.GpuReadback.Value is PanelGpuReadbackStage.Firmware))) && (Frame.ResultFacts.Persistence is not null && ((Frame.ResultFacts.Persistence.Target is null) || (Frame.ResultFacts.Persistence.Target.HasValue && (Frame.ResultFacts.Persistence.Target.Value is PanelPersistenceTarget.GpuBootCheckpoint or PanelPersistenceTarget.GpuBootAndPreferences))))))), PanelOperation.SelectGpu => (Frame is not null && (Frame.ResultFacts is not null && ((Frame.ResultFacts.ReadbackObserved is null) && (Frame.ResultFacts.Persistence is not null && ((Frame.ResultFacts.Persistence.Target is null) || (Frame.ResultFacts.Persistence.Target.HasValue && (Frame.ResultFacts.Persistence.Target.Value is PanelPersistenceTarget.GpuBootCheckpoint or PanelPersistenceTarget.GpuBootAndPreferences))))))), PanelOperation.Desktop => ((Request.Desktop is PanelSetMonochrome) ? (Frame is not null && (Frame.ResultFacts is not null && ((Frame.ResultFacts.GpuReadback is null) && (Frame.ResultFacts.Device is PanelDeviceExecution.NotRun or PanelDeviceExecution.CommandSent or PanelDeviceExecution.ReadbackConfirmed or PanelDeviceExecution.Rejected or PanelDeviceExecution.Unknown) && (Frame.ResultFacts.Persistence is not null && ((Frame.ResultFacts.Persistence.Target is null) && (Frame.ResultFacts.Persistence.State is PanelPersistenceState.NotApplicable or PanelPersistenceState.NotAttempted or PanelPersistenceState.Unknown)))))) : (Frame.ResultFacts is null)), PanelOperation.Takeover or PanelOperation.Release or PanelOperation.SelectMode or PanelOperation.ToggleFanBoost or PanelOperation.ToggleKeepAwake or PanelOperation.Detach or PanelOperation.ReadSwitches or PanelOperation.ToggleCamera or PanelOperation.ToggleMicrophone or PanelOperation.ToggleWinLock or PanelOperation.ToggleWifi or PanelOperation.ToggleBluetooth or PanelOperation.ToggleTouchpad or PanelOperation.ToggleFnLock or PanelOperation.ReadDisplay or PanelOperation.SetBrightness or PanelOperation.BeginRefresh or PanelOperation.KeepRefresh or PanelOperation.RestoreRefresh or PanelOperation.LoadBackgroundPlugins or PanelOperation.StopBackgroundPlugins or PanelOperation.SetOsdEnabled or PanelOperation.SetOsdAppearance or PanelOperation.Plugins or PanelOperation.Preferences or PanelOperation.Layout or PanelOperation.ExitResident or PanelOperation.SetDeclaredFnLock or PanelOperation.PresentationDemand or PanelOperation.Tuning or PanelOperation.Maintenance or PanelOperation.Application or PanelOperation.Frontend => (Frame.ResultFacts is null), _ => false }));
}

public sealed partial record PanelPluginKey(string Id, string Digest)
{
    [JsonIgnore] public bool Valid => (PanelContractRules.PluginId(Id) && (Digest is { Length: >= 64 and <= 64 }) && (Digest is not null && Digest.All(character => "0123456789abcdefABCDEF".Contains(character))));
}

public sealed partial record PanelFrontendState(int Contract, PanelFrontendRole Role, PanelFrontendPhase Phase, long Epoch, long Lease, PanelWakeTarget Target)
{
    [JsonIgnore] public bool Valid => ((Contract == PanelProtocol.FrontendContract) && Enum.IsDefined(Role) && Enum.IsDefined(Phase) && (Epoch > 0) && (Lease >= 0) && Enum.IsDefined(Target) && ((Phase is PanelFrontendPhase.Active or PanelFrontendPhase.Yielding) ? (Lease > 0) : (Lease == 0)));
    public const int CurrentContract = PanelProtocol.FrontendContract;
}

public sealed partial record PanelFrontendRequest(PanelFrontendAction Action, long Epoch, PanelWakeTarget? Target = null, int? Contract = null)
{
    [JsonIgnore] public bool Valid => ((Epoch > 0) && (((Action is PanelFrontendAction.Ready or PanelFrontendAction.Yielded) && (Target is null)) || ((Action is PanelFrontendAction.Switch) && (Target.HasValue && (Target.Value is PanelWakeTarget.Mini or PanelWakeTarget.Full or PanelWakeTarget.Settings or PanelWakeTarget.Updates)))) && ((Action is PanelFrontendAction.Ready) ? (Contract.HasValue && (Contract.Value == PanelProtocol.FrontendContract)) : (Contract is null)));
}

public sealed partial record PanelFanPoint(int Celsius, int Percent);

public sealed partial record PanelDeclaredProfile(int? Pl1, int? Pl2, int Temperature, bool CustomFans, PanelFanPoint[] CpuCurve, PanelFanPoint[] GpuCurve, bool RestoreOnAc)
{
    [JsonIgnore] public bool Valid => (((Pl1 is null) || (Pl1.HasValue && (Pl1.Value >= 0))) && ((Pl2 is null) || (Pl2.HasValue && (Pl2.Value >= 0))) && ((Temperature is 0) || (Temperature >= 70 && Temperature <= 100)) && PanelContractRules.FanCurveShape(CpuCurve) && PanelContractRules.FanCurveShape(GpuCurve));
}

public sealed partial record PanelMiniLayout(string[] Top, string?[] Quick)
{
    [JsonIgnore] public bool Valid => ((Top is { Length: <= 6 }) && (Quick is { Length: 6 }) && (Top is not null && Top.All(item => item is "performance" or "gpu" or "refresh" or "brightness" or "keyboard" or "battery")) && (Quick is not null && Quick.All(item => item is null or "touchpad" or "win" or "fn" or "camera" or "mic" or "osd" or "boost" or "awake" or "screen")) && (Top is not null && Top.Distinct(StringComparer.Ordinal).Count() == Top.Length) && (Quick is not null && Quick.OfType<string>().Distinct(StringComparer.Ordinal).Count() == Quick.Count(item => item != null)));
}

public sealed partial record PanelLayouts(string[] Overview, PanelMiniLayout Mini, string? MiniIssue);

public sealed partial record PanelReadDesktop(PanelDesktopGroup Group) : PanelDesktopRequest;

public sealed partial record PanelSetKeyboardRgb(uint Rgb, int Level, bool Rainbow) : PanelDesktopRequest;

public sealed partial record PanelSetMonochrome(int Level) : PanelDesktopRequest;

public sealed partial record PanelUndoKeyboardRgb : PanelDesktopRequest;

public sealed partial record PanelSetLightingZone(string Zone, bool Enabled, int Effect, int Level, int Speed, uint Rgb) : PanelDesktopRequest;

public sealed partial record PanelSetColor(string PresetId, bool Enabled, bool Factory = false, PanelColorValues? Values = null) : PanelDesktopRequest;

public sealed partial record PanelApplyIcc(string Device, string Profile) : PanelDesktopRequest;

public sealed partial record PanelImportIcc(string FileName, int Bytes) : PanelDesktopRequest;

public sealed partial record PanelSetPowerPolicy(string Key, bool Enabled) : PanelDesktopRequest;

public sealed partial record PanelSelectPowerPlan(Guid Scheme, Guid Expected) : PanelDesktopRequest;

public sealed partial record PanelRecoverPowerPlans(bool Confirmed) : PanelDesktopRequest;

public sealed partial record PanelSetLowRefresh(bool Enabled) : PanelDesktopRequest;

public sealed partial record PanelScreenOff : PanelDesktopRequest;

public sealed partial record PanelColorValues(int? Temperature = null, double? Saturation = null, double? Contrast = null, double? Gamma = null, double? Red = null, double? Green = null, double? Blue = null)
{
    [JsonIgnore] public bool Valid => (((Temperature is null) || (Temperature.HasValue && (Temperature.Value >= 4000 && Temperature.Value <= 9000))) && ((Saturation is null) || (Saturation.HasValue && (Saturation.Value >= 0 && Saturation.Value <= 2))) && ((Contrast is null) || (Contrast.HasValue && (Contrast.Value >= 0.5 && Contrast.Value <= 1.5))) && ((Gamma is null) || (Gamma.HasValue && (Gamma.Value >= 0.7 && Gamma.Value <= 1.3))) && ((Red is null) || (Red.HasValue && (Red.Value >= 0.5 && Red.Value <= 1.5))) && ((Green is null) || (Green.HasValue && (Green.Value >= 0.5 && Green.Value <= 1.5))) && ((Blue is null) || (Blue.HasValue && (Blue.Value >= 0.5 && Blue.Value <= 1.5))));
}

public sealed partial record PanelDesktopSnapshot(PanelLightingSnapshot? Lighting = null, PanelColorSnapshot? Color = null, PanelPowerSnapshot? Power = null);

public sealed partial record PanelLightingSnapshot(PanelKeyboardSnapshot? Keyboard, PanelZoneSnapshot[] Zones);

public sealed partial record PanelKeyboardSnapshot(string Kind, string Name, bool CanSetRgb, bool CanUndoRgb, bool CommandOnly, PanelSetKeyboardRgb? ConfirmedRgb, int[] MonochromeLevels, int? MonochromeReadback);

public sealed partial record PanelZoneSnapshot(PanelSetLightingZone SavedCommand, bool CanSet, bool HasSpeed, int[] Effects);

public sealed partial record PanelDesktopChoice(string Id, string Name);

public sealed partial record PanelColorPreset(string Id, string Name, PanelColorValues? Values, bool FactoryAvailable);

public sealed partial record PanelIccSnapshot(string Device, string ActiveProfile, bool Enabled, bool HdrActive, PanelDesktopChoice[] Profiles);

public sealed partial record PanelColorSnapshot(bool? RuntimeEnabled, bool SavedEnabled, bool? GammaApplied, PanelColorPreset? ActivePreset, PanelColorPreset[] Presets, PanelIccSnapshot? Icc);

public sealed partial record PanelPowerPolicy(string Key, bool Supported, bool? Enabled);

public sealed partial record PanelPowerPlan(Guid Id, string Name);

public sealed partial record PanelPowerSnapshot(PanelPowerPlan[] Plans, Guid? ActivePlan, PanelPowerPolicy[] Policies, bool LowRefreshOnBattery);

public sealed partial record PanelClockOffsets(int CoreMhz, int MemoryMhz);

public sealed partial record PanelTuningProfile(int Pl1, int Pl2, int Pl4, bool TemperatureEnabled, int TemperatureC, bool GpuSuperPerformance, bool GpuBoostEnabled, int GpuBoostWatts, int GpuBaseWatts, PanelClockOffsets? Offsets, bool CustomFans, PanelFanPoint[] CpuCurve, PanelFanPoint[] GpuCurve, bool SmoothFans, int FanStepMs)
{
    [JsonIgnore] public bool Valid => (PanelContractRules.FanCurveShape(CpuCurve) && PanelContractRules.FanCurveShape(GpuCurve));
}

public sealed partial record PanelTuningPresetEdit(string? PresetId, PanelTuningProfile Profile);

public sealed partial record PanelCpuCeiling(int Minimum, int Value, int Maximum, int Default);

public sealed partial record PanelCpuTuning(int Pl1Max, int Pl2Max, int Pl4Max, PanelCpuCeiling Pl1, PanelCpuCeiling Pl2, PanelCpuCeiling Pl4);

public sealed partial record PanelGpuTuning(bool Supported, bool ConfigurableBase, int FloorWatts, int BaseMaxWatts, int BoostMaxWatts, int CoreOffsetMax, int MemoryOffsetMax);

public sealed partial record PanelTuningPreset(string Id, string Name, bool BuiltIn, PanelTuningProfile Profile);

public sealed partial record PanelTuningClassic(PanelTuningProfile Current, PanelCpuTuning? Cpu, PanelGpuTuning Gpu, PanelTuningPreset[] Presets, bool CanCreatePreset, string? SelectedPreset, string Directory);

public sealed partial record PanelTuningDeclared(string Model, int Pl1Min, int Pl1Max, int Pl2Min, int Pl2Max, bool FanCurve, PanelDeclaredProfile? Saved);

public sealed partial record PanelFactoryPower(byte Pl1, byte Pl2, byte Pl4);

public sealed partial record PanelTuningFactory(PanelFactoryPower Office, PanelFactoryPower Balance, PanelFactoryPower Turbo, string[] Presets);

public sealed partial record PanelTuningSnapshot(Guid Baseline, PanelTuningClassic? Classic = null, PanelTuningDeclared? Declared = null, PanelTuningFactory? Unverified = null, string? Export = null, string? ExportName = null);

public sealed partial record PanelTuningRequest(PanelTuningAction Action, Guid Baseline = default, string? PresetId = null, string? Name = null, PanelTuningProfile? Profile = null, PanelDeclaredProfile? Declared = null, PanelCpuLimit? Limit = null, int? Watts = null, int? Bytes = null)
{
    [JsonIgnore] public bool Valid => (((Action is PanelTuningAction.Read) == (!(Baseline != Guid.Empty))) && PanelContractRules.PresetIdentifier(PresetId) && PanelContractRules.TuningName(Name) && ((Profile is null) || (Profile is { Valid: true })) && ((Declared is null) || (Declared is { Valid: true })) && ((!(Limit is null)) == (!(Watts is null))) && ((!(Limit is null)) == (Action is PanelTuningAction.SetCeiling)) && ((!(Bytes is null)) == (Action is PanelTuningAction.ImportPreset)) && (Action switch { PanelTuningAction.Read or PanelTuningAction.OpenDirectory => ((PresetId is null) && (Name is null) && (Profile is null) && (Declared is null)), PanelTuningAction.Apply => ((PresetId is null) && (Name is null) && (!(Profile is null)) && (Declared is null)), PanelTuningAction.SetCeiling => ((Limit.HasValue && Enum.IsDefined(Limit.Value)) && (Watts.HasValue && (Watts.Value >= 1 && Watts.Value <= 255)) && ((PresetId is null) && (Name is null) && (Profile is null) && (Declared is null))), PanelTuningAction.SelectPreset or PanelTuningAction.RestorePreset or PanelTuningAction.DeletePreset => ((!(PresetId is null)) && ((Name is null) && (Profile is null) && (Declared is null))), PanelTuningAction.CreatePreset => ((PresetId is null) && (!(Name is null)) && ((Profile is null) && (Declared is null))), PanelTuningAction.SavePreset => (((PresetId is null) == (!(Name is null))) && (!(Profile is null)) && (Declared is null)), PanelTuningAction.RenamePreset => ((!(PresetId is null)) && (!(Name is null)) && (!(Profile is null)) && (Declared is null)), PanelTuningAction.ImportPreset => (((PresetId is null) && (Name is null) && (Profile is null) && (Declared is null)) && (Bytes.HasValue && (Bytes.Value >= 1 && Bytes.Value <= PanelProtocol.MaximumTuningPresetBytes))), PanelTuningAction.ExportPreset => ((Name is null) && (!(Profile is null)) && (Declared is null)), PanelTuningAction.SaveDeclared or PanelTuningAction.ApplyDeclared => (((PresetId is null) && (Name is null) && (Profile is null)) && (!(Declared is null))), _ => false }));
}

public sealed partial record PanelTuningEditorDraft(string? SelectedPreset, PanelTuningPresetEdit[] Classic, PanelDeclaredProfile? Declared, string? DeclaredModel, bool Open, bool HasClassicSelection)
{
    [JsonIgnore] public bool Valid => (PanelContractRules.PresetIdentifier(SelectedPreset) && (Classic is not null && Classic.All(item => item is not null && ((item.Profile is { Valid: true }) && PanelContractRules.PresetIdentifier(item.PresetId)))) && (Classic is not null && Classic.Select(item => item.PresetId).Distinct(StringComparer.Ordinal).Count() == Classic.Length) && ((Declared is null) || (Declared is { Valid: true })) && ((Declared is null) ? (DeclaredModel is null) : (DeclaredModel is { Length: >= 1 and <= 256 })));
}

public sealed partial record PanelMaintenanceRequest(PanelMaintenanceAction Action, string? Destination = null, bool Confirmed = false, bool? Compact = null, int? LogLevel = null, string? LogFilter = null)
{
    [JsonIgnore] public bool Valid => ((Action is PanelMaintenanceAction.SetLogging) ? ((Destination is null) && (!Confirmed) && (Compact is null) && (LogLevel.HasValue && (LogLevel.Value >= 0 && LogLevel.Value <= 2)) && PanelContractRules.LoggingFilter(LogFilter)) : ((LogLevel is null) && (LogFilter is null) && (Action switch { PanelMaintenanceAction.Read or PanelMaintenanceAction.OpenData or PanelMaintenanceAction.OpenDiagnostics or PanelMaintenanceAction.PrepareMigration or PanelMaintenanceAction.ReadReport => ((Destination is null) && (!Confirmed) && (Compact is null)), PanelMaintenanceAction.Migrate => (Confirmed && (!(Compact is null)) && (Destination is { Length: >= 1 and <= 1024 }) && (Destination is not null && !Destination.Any(char.IsControl))), PanelMaintenanceAction.Reset => (Confirmed && (Destination is null) && (Compact is null)), _ => false })));
    public static bool ValidFilter(string? @filter) => PanelContractRules.LoggingFilter(@filter);
}

public sealed partial record PanelMaintenanceSnapshot(string DataDirectory, string DiagnosticsDirectory, string MigrationRoot, bool DebugAvailable, int LogLevel, string LogFilter, bool AllowLocalDestinations = false);

public sealed partial record PanelMaintenanceReply(PanelMaintenanceSnapshot? Settings = null, string? Directory = null, string? Report = null, bool ExitRequired = false);

public sealed partial record PanelApplicationRequest(PanelApplicationAction Action, bool? Enabled = null, string? ReleaseTag = null)
{
    [JsonIgnore] public bool Valid => (Enum.IsDefined(Action) && ((Action is PanelApplicationAction.SetStartup or PanelApplicationAction.SetUpdateAutoCheck) == (!(Enabled is null))) && ((Action is PanelApplicationAction.MarkUpdateShown) ? ((ReleaseTag is { Length: >= 1 and <= 128 }) && (ReleaseTag is not null && !ReleaseTag.Any(char.IsControl))) : (ReleaseTag is null)));
}

public sealed partial record PanelUpdateSnapshot(string CurrentVersion, bool CanInstall, PanelUpdatePhase Phase, string? AvailableVersion = null, long? Size = null, int? Percent = null, string? Message = null, string? ReleaseTag = null, string? ReleaseNotes = null)
{
    [JsonIgnore] public bool Busy => (Phase is PanelUpdatePhase.Checking or PanelUpdatePhase.Downloading or PanelUpdatePhase.Verified);
}

public sealed partial record PanelUpdatePreferences(bool AutoCheck, DateTimeOffset? LastChecked = null, string? LastShownTag = null);

public sealed partial record PanelApplicationReply(string? Directory = null, bool StartupAvailable = false, bool? StartupEnabled = null, PanelUpdatePreferences? UpdatePreferences = null);

public sealed partial record PanelLayoutEdit(string[]? Overview = null, PanelMiniLayout? Mini = null, bool ReplaceUnrecognized = false)
{
    [JsonIgnore] public bool Valid => ((Overview is null) ? (Mini is { Valid: true }) : ((Mini is null) && (!ReplaceUnrecognized) && PanelContractRules.OverviewItems(Overview)));
}

public sealed partial record PanelDeviceInfo(string Board, string Product, string Processor, bool Declared, bool IntegratedOnly, bool SupportsCustomTuning, bool SupportsFnLock, bool CanSendFnLock, bool? SupportsTouchpad = null);

public sealed partial record PanelPreferenceRequest(PanelPreferenceKind Kind, int? Number = null, string? Text = null, bool? Enabled = null, bool Confirmed = false)
{
    [JsonIgnore] public bool Valid => (Kind switch { PanelPreferenceKind.Theme => ((Number.HasValue && (Number.Value >= 0 && Number.Value <= 2)) && (Text is null) && (Enabled is null) && (!Confirmed)), PanelPreferenceKind.SampleSeconds => ((Number.HasValue && (Number.Value is 2 or 5 or 10)) && (Text is null) && (Enabled is null) && (!Confirmed)), PanelPreferenceKind.WakeMode => ((Text is "remember" or "mini" or "full") && (Number is null) && (Enabled is null) && (!Confirmed)), PanelPreferenceKind.MiniAutoHide or PanelPreferenceKind.TrayTelemetry => ((!(Enabled is null)) && (Number is null) && (Text is null) && (!Confirmed)), PanelPreferenceKind.TrayContents => (PanelContractRules.TrayContents(Text) && (Number is null) && (Enabled is null) && (!Confirmed)), PanelPreferenceKind.BatteryOverride => ((!(Enabled is null)) && (Number is null) && (Text is null) && (Confirmed == (Enabled.HasValue && Enabled.Value))), _ => false });
}

public sealed partial record PanelPreferenceSnapshot(int Theme, int SampleSeconds, string WakeMode, bool MiniAutoHide, bool BatteryOverride, bool TrayTelemetry = false, string TrayContents = PanelProtocol.TrayDefault)
{
    [JsonIgnore] public bool Valid => (PanelContractRules.TrayContents(TrayContents) && (Theme >= 0 && Theme <= 2) && (SampleSeconds is 2 or 5 or 10) && (WakeMode is "remember" or "mini" or "full"));
    public const string DefaultTrayContents = PanelProtocol.TrayDefault;
    public static readonly string[] TrayGroups = PanelProtocol.TrayIds;
    public static bool ValidTrayContents(string? @value) => PanelContractRules.TrayContents(@value);
}

public sealed partial record PanelSystemSummary(DateTimeOffset SampledAt, double? CpuPercent, double? UsedMemoryGiB, double? TotalMemoryGiB, int? BatteryPercent, bool? OnAc, bool? Charging);

public sealed partial record PanelPluginRequest(PanelPluginOperation Operation, PanelPluginKey? Target = null, string[]? Grants = null, string? ControlId = null, string? Value = null)
{
    [JsonIgnore] public bool Valid => (((Operation is PanelPluginOperation.Input) ? (PanelContractRules.PluginId(ControlId) && ((Value is null) || PanelContractRules.PluginId(Value))) : ((ControlId is null) && (Value is null))) && ((Grants is null) || ((Operation is PanelPluginOperation.Enable) && (Grants is { Length: <= 16 }) && (Grants is not null && Grants.All(item => PanelContractRules.Grant(item))) && (Grants is not null && Grants.Distinct(StringComparer.Ordinal).Count() == Grants.Length))) && (Operation switch { PanelPluginOperation.Refresh or PanelPluginOperation.CloseViews or PanelPluginOperation.OpenViews or PanelPluginOperation.ReadState or PanelPluginOperation.OpenDirectory => (Target is null), PanelPluginOperation.Enable or PanelPluginOperation.Disable or PanelPluginOperation.Revoke or PanelPluginOperation.ReadView or PanelPluginOperation.Input => (Target is { Valid: true }), _ => false }));
}

public sealed partial record PanelPluginSnapshot(PanelPluginEntry[]? Entries = null, string[]? Errors = null, PanelPluginPage? Page = null, string? Directory = null);

public sealed partial record PanelPluginEntry(PanelPluginKey Key, string Name, string Version, string? Description, string? Author, string[] Requested, string[]? Granted, bool Background, bool Supported, bool Enabled, bool Running, string? Fault, string Folder = "", bool Theme = false, bool HasView = false);

public sealed partial record PanelPluginPage(PanelPluginKey Key, bool Running, string? Fault, string? Title, PanelPluginControl[] Controls);

public sealed partial record PanelPluginControl(string Id, string Kind, string Label, string? Value, bool Enabled, PanelPluginChoice[]? Choices);

public sealed partial record PanelPluginChoice(string Value, string Label);

public sealed partial record PanelThemeColor(string Surface, string Mode, string Token, string Value);

public sealed partial record PanelThemeSnapshot(long Revision, PanelThemeColor[] Colors);

public sealed partial record PanelDetailedTelemetry(PanelEcTelemetry? Ec, PanelThermalTelemetry? Temperature, PanelOverviewTelemetry? Overview, PanelOverviewPower? Power, PanelSensorPlan? Sampling = null);

public sealed partial record PanelSensorPlan(DateTimeOffset At, PanelPresentationDemand Demand, ulong Generation, bool AllowGpu, bool SampleGpu, bool? Discrete, int? CoreCpu, bool ProbeCaps);

public sealed partial record PanelEcTelemetry(int? CpuFan, int? GpuFan, int? BatteryLimit, bool? FanBoost, string Status);

public sealed partial record PanelThermalTelemetry(int? Cpu, int? Gpu, string CpuSource);

public sealed partial record PanelOverviewTelemetry(DateTimeOffset At, bool Fresh, bool Reading, PanelOverviewCpu Cpu, PanelOverviewGpu? Gpu);

public sealed partial record PanelOverviewCpu(int? Mhz, int? Usage, double? PowerW, bool PowerEstimated);

public sealed partial record PanelOverviewGpu(int? Temperature, int? CoreMhz, int? MemoryMhz, int? Usage, ulong? MemoryTotalBytes, ulong? MemoryUsedBytes, double? PowerW, string? AdapterName, string? AdapterKind, ulong? SharedLimitBytes, ulong? SharedUsedBytes);

public sealed partial record PanelOverviewPower(int Mode, int? Pl1Watts, int? TgpWatts, int? BaseTgpWatts, int? MaximumBoostWatts, string Detail, DateTimeOffset At, PanelGpuTarget? GpuTarget = null);

public sealed partial record PanelGpuTarget(int? BaseOffset, bool? BoostOn, int? BoostWatts);

public sealed partial record PanelViewDraft(string Page, string LightingZone, string TuningReturnPage, bool TuningReturnMini)
{
    [JsonIgnore] public bool Valid => ((Page is "overview" or "display" or "power" or "devices" or "plugins" or "settings" or "minicustomization" or "sleep" or "lightingzone" or "tuning" or "color" or "osdsettings" or "storage" or "diagnostics" or "updates") && (LightingZone is "keyboard" or "front" or "hinge" or "logo") && (TuningReturnPage is "overview" or "display"));
}

public sealed partial record PanelDraft(bool Compact = false, int? BatteryLimit = null, PanelSetKeyboardRgb? Keyboard = null, PanelSetLightingZone[]? Zones = null, PanelSetColor? Color = null, int? Brightness = null, int? Refresh = null, int? Monochrome = null, PanelApplyIcc? Icc = null, Guid? PowerPlan = null, string[]? OverviewDraft = null, PanelMiniLayout? MiniDraft = null, bool ReplaceMiniLayout = false, PanelTuningEditorDraft? Tuning = null, PanelViewDraft? View = null)
{
    [JsonIgnore] public bool Valid => (((BatteryLimit is null) || PanelContractRules.BatteryLimit(BatteryLimit)) && ((Keyboard is null) || (Keyboard is { Valid: true })) && ((Zones is null) || ((Zones is { Length: <= 3 }) && (Zones is not null && Zones.All(item => item is { Valid: true })) && (Zones is not null && Zones.Select(item => item.Zone).Distinct(StringComparer.Ordinal).Count() == Zones.Length))) && ((Color is null) || ((Color is { Valid: true }) && (Color is not null && (!Color.Factory)))) && ((Brightness is null) || (Brightness.HasValue && (Brightness.Value >= 10 && Brightness.Value <= 100))) && ((Refresh is null) || (Refresh.HasValue && (Refresh.Value > 1))) && ((Monochrome is null) || (Monochrome.HasValue && (Monochrome.Value >= 0 && Monochrome.Value <= 255))) && ((Icc is null) || (Icc is { Valid: true })) && ((PowerPlan is null) || (PowerPlan.HasValue && PowerPlan.Value != Guid.Empty)) && ((OverviewDraft is null) || PanelContractRules.OverviewItems(OverviewDraft)) && ((MiniDraft is null) ? (!ReplaceMiniLayout) : (MiniDraft is { Valid: true })) && ((Tuning is null) || (Tuning is { Valid: true })) && ((View is null) || (View is { Valid: true })));
}

public sealed partial record PanelSnapshot(long Revision, bool Ready, bool Active, int? Mode, bool CanSelectMode, bool CanSetBatteryLimit, bool CanToggleFanBoost, int? BatteryLimit, bool? FanBoost, bool? RequestedFanBoost, bool KeepAwake, bool WaitingForTakeover, PanelGpuSnapshot Gpu, PanelSwitchSnapshot Switches, PanelDisplaySnapshot Display, int RunningBackgroundPlugins, PanelOsdSnapshot Osd, long PluginRevision, PanelPreferenceSnapshot Preferences, PanelLayouts Layouts, bool LowRefreshOnBattery, PanelSystemSummary? SystemSummary = null, PanelDeviceInfo? Device = null, PanelDetailedTelemetry? Details = null, PanelThemeSnapshot? Theme = null, long PluginCatalogRevision = 0, PanelUpdateSnapshot? Update = null);

public sealed partial record PanelGpuSnapshot(bool Fresh, bool Declared, int FirmwareMode, int RuntimeMode, bool RestartPending, bool Integrated, bool Hybrid, bool Discrete);

public sealed partial record PanelSwitchSnapshot(bool? Camera, bool? Microphone, bool? WinLock, bool? Wifi, bool? Bluetooth, bool? Touchpad, bool? FnLock, bool CameraAvailable = false, int? MonochromeLevel = null, DateTimeOffset? MonochromeAt = null);

public sealed partial record PanelDisplaySnapshot(int? Hertz, int[] Rates, int? Brightness, bool Active, int Width, int Height, string? Device, string? Panel);

public sealed partial record PanelRefreshTrial(Guid Id, int Target, DateTimeOffset Deadline);

public sealed partial record PanelOsdSnapshot(bool Enabled, PanelOsdAppearance Appearance);

public sealed partial record PanelOsdAppearance(string Theme, int Scale, string Position, string Motion)
{
    [JsonIgnore] public bool Valid => ((Theme is "cinema" or "fade" or "pill") && (Scale is 80 or 100 or 120 or 140) && (Position is "top-left" or "bottom-center" or "center") && (Motion is "fast" or "normal" or "slow" or "off"));
}

public sealed partial record PanelRequest(int Version, long Id, PanelOperation Operation, int? Value = null, PanelDraft? Draft = null, int? Expected = null, Guid? TrialId = null, long? ObservedWake = null, PanelOsdAppearance? OsdAppearance = null, PanelDesktopRequest? Desktop = null, PanelPluginRequest? Plugin = null, PanelPreferenceRequest? Preference = null, PanelLayoutEdit? Layout = null, PanelPresentationDemand? Demand = null, PanelTuningRequest? Tuning = null, PanelMaintenanceRequest? Maintenance = null, PanelApplicationRequest? Application = null, long? FrontendLease = null, PanelFrontendRequest? Frontend = null)
{
    [JsonIgnore] public bool Valid => (Arguments && ValidDetails);
    [JsonIgnore] public bool ValidDetails => (((TrialId is null) || (TrialId.HasValue && TrialId.Value != Guid.Empty)) && ((Draft is null) || (Draft is { Valid: true })) && ((Frontend is null) || (Frontend is { Valid: true })) && ((Tuning is null) || (Tuning is { Valid: true })) && ((Maintenance is null) || (Maintenance is { Valid: true })) && ((Application is null) || (Application is { Valid: true })) && ((Layout is null) || (Layout is { Valid: true })) && ((Preference is null) || (Preference is { Valid: true })) && ((Plugin is null) || (Plugin is { Valid: true })) && ((Desktop is null) || (Desktop is { Valid: true })) && ((OsdAppearance is null) || (OsdAppearance is { Valid: true })));
    private bool Arguments => ((Version == PanelProtocol.Revision) && (Id > 0) && ((Operation is PanelOperation.Frontend) ? FrontendArguments : ((Frontend is null) && (FrontendLease.HasValue && (FrontendLease.Value > 0)))) && ((Operation is PanelOperation.PresentationDemand) ? (Demand.HasValue && Enum.IsDefined(Demand.Value)) : (Demand is null)) && ((Operation is PanelOperation.Tuning) == (!(Tuning is null))) && ((Operation is PanelOperation.Maintenance) == (!(Maintenance is null))) && ((Operation is PanelOperation.Application) == (!(Application is null))) && ((Operation is PanelOperation.Layout) == (!(Layout is null))) && ((Operation is PanelOperation.Preferences) == (!(Preference is null))) && ((Operation is PanelOperation.Plugins) == (!(Plugin is null))) && ((Operation is PanelOperation.Desktop) == (!(Desktop is null))) && ((Operation is PanelOperation.SetOsdAppearance) == (!(OsdAppearance is null))) && ((Operation is PanelOperation.Detach) ? (ObservedWake.HasValue && (ObservedWake.Value >= 0)) : (ObservedWake is null)) && ((!(TrialId is null)) == (Operation is PanelOperation.KeepRefresh or PanelOperation.RestoreRefresh)) && (Operation switch { PanelOperation.SelectMode => ((Value.HasValue && (Value.Value is 1 or 2 or 3 or 4)) && (Draft is null) && (Expected is null)), PanelOperation.SelectGpu => ((Value.HasValue && (Value.Value is 1 or 2 or 3)) && (Draft is null) && (Expected.HasValue && (Expected.Value is 1 or 2 or 3))), PanelOperation.SetBatteryLimit => (PanelContractRules.BatteryLimit(Value) && (Draft is null) && (Expected is null)), PanelOperation.SetBrightness => ((Value.HasValue && (Value.Value >= 10 && Value.Value <= 100)) && (Draft is null) && (Expected is null)), PanelOperation.SetOsdEnabled or PanelOperation.SetDeclaredFnLock => ((Value.HasValue && (Value.Value is 0 or 1)) && (Draft is null) && (Expected is null)), PanelOperation.BeginRefresh => ((Value.HasValue && (Value.Value > 1)) && (Expected.HasValue && (Expected.Value > 1)) && (!(Value == Expected)) && (Draft is null)), PanelOperation.KeepRefresh or PanelOperation.RestoreRefresh => ((Value is null) && (Draft is null) && (Expected is null)), PanelOperation.Detach => ((Value is null) && (Expected is null) && (!(Draft is null))), PanelOperation.Frontend => true, PanelOperation.Takeover or PanelOperation.Release or PanelOperation.ToggleFanBoost or PanelOperation.ToggleKeepAwake or PanelOperation.ReadGpu or PanelOperation.ReadSwitches or PanelOperation.ToggleCamera or PanelOperation.ToggleMicrophone or PanelOperation.ToggleWinLock or PanelOperation.ToggleWifi or PanelOperation.ToggleBluetooth or PanelOperation.ToggleTouchpad or PanelOperation.ToggleFnLock or PanelOperation.ReadDisplay or PanelOperation.LoadBackgroundPlugins or PanelOperation.StopBackgroundPlugins or PanelOperation.SetOsdAppearance or PanelOperation.Desktop or PanelOperation.Plugins or PanelOperation.Preferences or PanelOperation.Layout or PanelOperation.ExitResident or PanelOperation.PresentationDemand or PanelOperation.Tuning or PanelOperation.Maintenance or PanelOperation.Application => ((Value is null) && (Draft is null) && (Expected is null)), _ => false }));
    private bool FrontendArguments => ((Frontend is { Valid: true }) && (Value is null) && (Expected is null) && (TrialId is null) && (ObservedWake is null) && (Demand is null) && (OsdAppearance is null) && (Desktop is null) && (Plugin is null) && (Preference is null) && (Layout is null) && (Tuning is null) && (Maintenance is null) && (Application is null) && ((Frontend is not null && (Frontend.Action is PanelFrontendAction.Switch)) ? (FrontendLease.HasValue && (FrontendLease.Value > 0)) : (FrontendLease is null)) && ((Frontend is not null && (Frontend.Action is PanelFrontendAction.Yielded)) ? (Draft is { Valid: true }) : (Draft is null)));
}

public sealed partial record PanelFrame(int Version, PanelFrameKind Kind, long RequestId = 0, PanelSnapshot? Snapshot = null, PanelOutcome? Outcome = null, string? Message = null, PanelDraft? Draft = null, PanelRefreshTrial? Trial = null, long? Wake = null, PanelDesktopSnapshot? Desktop = null, PanelPluginSnapshot? Plugins = null, PanelWakeTarget WakeTarget = PanelWakeTarget.Default, PanelTuningSnapshot? Tuning = null, PanelPluginDestination? Destination = null, PanelMaintenanceReply? Maintenance = null, PanelApplicationReply? Application = null, PanelFrontendState? Presentation = null, PanelResultFacts? ResultFacts = null)
{
    [JsonIgnore] public bool Valid => ((Version == PanelProtocol.Revision) && ((Kind is PanelFrameKind.Attached or PanelFrameKind.Presentation) ? (Presentation is { Valid: true }) : (Presentation is null)) && (((Desktop is null) && (Plugins is null)) || ((Kind is PanelFrameKind.Result) && ((Desktop is null) || (Plugins is null)))) && ((Tuning is null) || ((Kind is PanelFrameKind.Result) && (Desktop is null) && (Plugins is null))) && ((Maintenance is null) || ((Kind is PanelFrameKind.Result) && (Desktop is null) && (Plugins is null) && (Tuning is null))) && ((Application is null) || ((Kind is PanelFrameKind.Result) && (Desktop is null) && (Plugins is null) && (Tuning is null) && (Maintenance is null))) && ((Kind is PanelFrameKind.PluginNavigate) ? (Destination.HasValue && Enum.IsDefined(Destination.Value)) : (Destination is null)) && Enum.IsDefined(WakeTarget) && ((WakeTarget is PanelWakeTarget.Default) || (Kind is PanelFrameKind.Attached or PanelFrameKind.Raise)) && ((Snapshot is null) || (Snapshot is not null && ((Snapshot.Osd is not null && (Snapshot.Osd.Appearance is { Valid: true })) && (Snapshot.Preferences is { Valid: true }) && (Snapshot.Layouts is not null && ((Snapshot.Layouts.Mini is { Valid: true }) && PanelContractRules.OverviewItems(Snapshot.Layouts.Overview)))))) && ((Outcome.HasValue && (Outcome.Value is PanelOutcome.TrialStarted)) == (!(Trial is null))) && (Kind switch { PanelFrameKind.Attached => ((RequestId == 0) && (!(Snapshot is null)) && (Draft is { Valid: true }) && (Outcome is null) && (Wake.HasValue && (Wake.Value >= 0))), PanelFrameKind.Snapshot => ((RequestId == 0) && (!(Snapshot is null)) && (Draft is null) && (Outcome is null) && (Wake is null)), PanelFrameKind.Raise => ((RequestId == 0) && (Snapshot is null) && (Draft is null) && (Outcome is null) && (Wake.HasValue && (Wake.Value > 0))), PanelFrameKind.PluginNavigate => ((RequestId == 0) && (Snapshot is null) && (Draft is null) && (Outcome is null) && (Wake is null)), PanelFrameKind.TrayNotice => (((RequestId == 0) && (Snapshot is null) && (Draft is null) && (Outcome is null) && (Wake is null)) && (Message is { Length: >= 1 and <= 4096 })), PanelFrameKind.Result => ((RequestId > 0) && (Outcome.HasValue && Enum.IsDefined(Outcome.Value)) && (Draft is null) && (Wake is null)), PanelFrameKind.Presentation => ((RequestId == 0) && (Outcome is null) && (Wake is null) && ((Draft is null) || (Draft is { Valid: true }))), _ => false }) && ((ResultFacts is null) || ((Kind is PanelFrameKind.Result) && (ResultFacts is { Valid: true }))));
}

public sealed partial record PanelPersistenceFact(PanelPersistenceState State, PanelPersistenceTarget? Target = null, bool? WriteAttempted = null)
{
    [JsonIgnore] public bool Valid => (Enum.IsDefined(State) && (State switch { PanelPersistenceState.NotApplicable or PanelPersistenceState.NotAttempted or PanelPersistenceState.Unknown => ((Target is null) && (WriteAttempted is null)), PanelPersistenceState.Saved => ((Target.HasValue && Enum.IsDefined(Target.Value)) && (WriteAttempted is null)), PanelPersistenceState.Failed => ((Target.HasValue && Enum.IsDefined(Target.Value)) && (!(WriteAttempted is null))), _ => false }));
}

public sealed partial record PanelResultFacts(PanelRequestSettlement Settlement, PanelDeviceExecution Device, PanelPersistenceFact Persistence, int? ReadbackObserved = null, PanelGpuReadbackStage? GpuReadback = null, string? Error = null, string? Warning = null)
{
    [JsonIgnore] public bool Valid => (Enum.IsDefined(Settlement) && Enum.IsDefined(Device) && (Persistence is { Valid: true }) && (Settlement switch { PanelRequestSettlement.Completed => ((Device is PanelDeviceExecution.Skipped or PanelDeviceExecution.CommandSent or PanelDeviceExecution.ReadbackConfirmed or PanelDeviceExecution.Rejected or PanelDeviceExecution.Unknown) && (Persistence is not null && (Persistence.State is PanelPersistenceState.NotApplicable or PanelPersistenceState.NotAttempted or PanelPersistenceState.Saved or PanelPersistenceState.Failed))), PanelRequestSettlement.DeniedBusy or PanelRequestSettlement.DeniedClosing or PanelRequestSettlement.DeniedCancelled or PanelRequestSettlement.DeniedStaleLease or PanelRequestSettlement.DeniedNotReady => ((Device is PanelDeviceExecution.NotRun) && (Persistence is not null && (Persistence.State is PanelPersistenceState.NotAttempted)) && (ReadbackObserved is null) && (GpuReadback is null)), PanelRequestSettlement.WaitCancelledOrTimedOut or PanelRequestSettlement.WaitChannelClosing or PanelRequestSettlement.WaitChannelDisconnected => ((Device is PanelDeviceExecution.Unknown) && (Persistence is not null && (Persistence.State is PanelPersistenceState.Unknown)) && (ReadbackObserved is null) && (GpuReadback is null)), _ => false }) && ((ReadbackObserved is null) || ((Device is PanelDeviceExecution.CommandSent) && (ReadbackObserved.HasValue && (ReadbackObserved.Value >= 0 && ReadbackObserved.Value <= 255)))) && ((GpuReadback is null) || ((GpuReadback.HasValue && Enum.IsDefined(GpuReadback.Value)) && (Settlement is PanelRequestSettlement.Completed) && (Device is PanelDeviceExecution.ReadbackConfirmed or PanelDeviceExecution.Unknown))) && ((Error is null) || ((Error is { Length: >= 1 and <= 1024 }) && (Error is not null && !Error.Contains('\0')) && PanelContractRules.ValidUnicode(Error))) && ((Warning is null) || ((Warning is { Length: >= 1 and <= 1024 }) && (Warning is not null && !Warning.Contains('\0')) && PanelContractRules.ValidUnicode(Warning))));
}

// Only the two wire roots are explicitly registered in the closed transport profile.
[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata)]
[JsonSerializable(typeof(PanelFrame))]
[JsonSerializable(typeof(PanelRequest))]
internal partial class PanelJsonContext : JsonSerializerContext { }
