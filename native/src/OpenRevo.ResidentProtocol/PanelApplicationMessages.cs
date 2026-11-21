using System.Text.Json.Serialization;

namespace OpenRevo.ResidentProtocol;

public enum PanelApplicationAction
{
    CheckUpdate = 1, DownloadUpdate, CancelUpdate, OpenUpdateDirectory,
    ReadStartup, SetStartup, ShowTrayMenu, ReadUpdatePreferences, SetUpdateAutoCheck, MarkUpdateShown
}

public sealed record PanelApplicationRequest(PanelApplicationAction Action, bool? Enabled = null, string? ReleaseTag = null)
{
    [JsonIgnore] public bool Valid => Enum.IsDefined(Action) &&
        (Action is PanelApplicationAction.SetStartup or PanelApplicationAction.SetUpdateAutoCheck) == Enabled.HasValue &&
        (Action == PanelApplicationAction.MarkUpdateShown
            ? ReleaseTag is { Length: > 0 and <= 128 } && !ReleaseTag.Any(char.IsControl) : ReleaseTag == null);
}

public enum PanelUpdatePhase { Idle, Checking, Current, Available, Downloading, Verified, Cancelled, Failed }

public sealed record PanelUpdateSnapshot(string CurrentVersion, bool CanInstall, PanelUpdatePhase Phase,
    string? AvailableVersion = null, long? Size = null, int? Percent = null, string? Message = null,
    string? ReleaseTag = null, string? ReleaseNotes = null)
{
    [JsonIgnore] public bool Busy => Phase is PanelUpdatePhase.Checking or PanelUpdatePhase.Downloading or PanelUpdatePhase.Verified;
}

public sealed record PanelUpdatePreferences(bool AutoCheck, DateTimeOffset? LastChecked = null, string? LastShownTag = null);
public sealed record PanelApplicationReply(string? Directory = null, bool StartupAvailable = false, bool? StartupEnabled = null,
    PanelUpdatePreferences? UpdatePreferences = null);
