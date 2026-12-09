using Microsoft.UI.Xaml.Controls;

namespace OpenRevo.Native;

// The tile declares its read-only data needs when its visual content is created.
internal sealed partial class OverviewTelemetryTile : Grid
{
    internal OverviewTelemetryTile(ResidentSensorFields sensorFields) => SensorFields = sensorFields;

    internal ResidentSensorFields SensorFields { get; }
}
