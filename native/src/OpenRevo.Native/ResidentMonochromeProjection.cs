using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    // Read capability and write admission are separate. Keep the Core sample
    // time even when a late Keyboard receipt carries an earlier observation.
    internal static int? ResolveResidentMonochromeLevel(PanelSnapshot? snapshot, DateTimeOffset now) =>
        snapshot?.Switches.MonochromeAt is { } at && now-at < TimeSpan.FromSeconds(8)
            ? snapshot.Switches.MonochromeLevel : null;
}
