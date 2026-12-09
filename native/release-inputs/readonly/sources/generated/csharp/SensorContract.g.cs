// Generated from semantic sensor ABI contract, not implementation identity.
#nullable enable
namespace OpenRevo.Sensors;
public static class SensorContract
{
    public const string Schema = "revocore.sensor.native-candidate.v1";
    public const string ContractId = "revocore.panel-sensor.cabi.v1";
    public const string ContractSha256 = "e84193bdbf098a3cdc89e62f36d1875f79952f360809951097a1bc7dbba60ce2";
    public const string BridgePath = "openrevo_native_bridge.dll";
    public const string DescriptorPath = "sensor-contract-manifest.json";
    public const string ReturnSemantics = "panel-sensor-return-v1";
    public const string OpenExport = "or_native_panel_sensor_open";
    public const string ReadExport = "or_native_panel_sensor_read";
    public const string CloseExport = "or_native_panel_sensor_close";
    public const string PureExport = "or_native_project_telemetry_v1";
    public const int ContractVersion = 1;
    public const int RequestMinBytes = 1;
    public const int RequestMaxBytes = 2048;
    public const int OutputMinBytes = 1;
    public const int OutputMaxBytes = 65536;
}
