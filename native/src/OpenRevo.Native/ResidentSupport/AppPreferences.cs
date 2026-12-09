// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using OpenRevo.Frontend.Presentation;
using System.Text.Json;

namespace OpenRevo.Native.ResidentSupport;
public static class PanelDiagnosticPaths
{
    public static string InstallationDirectory
    {
        get
        {
            var directory = new DirectoryInfo(AppContext.BaseDirectory);
            return directory.Name is "panel-native" or "panel" ? directory.Parent!.FullName : directory.FullName;
        }
    }

    public static string DiagnosticsPath => Path.Combine(InstallationDirectory, "data", "diagnostics");
}
