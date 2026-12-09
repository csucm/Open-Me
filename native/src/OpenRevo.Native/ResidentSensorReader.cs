using System.Collections.Concurrent;
using OpenRevo.Sensors;
using System.Text.Json;
using System.Text.Json.Serialization;
#if !MINI_NATIVE

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

#endif
using OpenRevo.ResidentProtocol;

#if MINI_NATIVE
namespace OpenRevo.Mini;
#else
namespace OpenRevo.Native;
#endif

internal readonly record struct ResidentSensorFields(bool CpuMetrics, bool CpuThermal, bool GpuThermal,
    bool GpuMetrics, bool GpuMemory, bool GpuTarget)
{
    internal bool Any => CpuMetrics || CpuThermal || GpuThermal || GpuMetrics || GpuMemory || GpuTarget;
}

internal sealed record ResidentSensorCapabilities(bool Supported, bool ConfigurableBase,
    int FloorWatts, int BaseMaxWatts, int BoostMaxWatts);
internal sealed record ResidentSensorReading(DateTimeOffset At, PanelOverviewCpu? Cpu, int? CpuTemperature,
    int? GpuTemperature, PanelOverviewGpu? Gpu, ResidentSensorCapabilities? Capabilities);

internal sealed record ResidentSensorRequest(bool CpuMetrics, bool CpuThermal, bool GpuThermal,
    bool GpuMetrics, bool GpuMemory, bool SampleGpu, bool AllowGpu, bool? Discrete, int? CoreCpu,
    ulong Generation, bool ProbeCaps);

[JsonSerializable(typeof(ResidentSensorRequest))]
[JsonSerializable(typeof(ResidentSensorReading))]
internal partial class ResidentSensorJsonContext : JsonSerializerContext { }

/// <summary>Owns read-only counters and driver connections on the original background worker thread.</summary>
internal sealed class ResidentSensorReader : IDisposable
{
    private readonly BlockingCollection<(PanelSensorPlan Plan, ResidentSensorFields Fields, Action<ResidentSensorReading> Deliver)> pending = new(1);
    private volatile bool stopping;

    internal const string DescriptorSha256 = "459096f165e352d2521b972b90c8e4d221092516b2b4ae6939cd41e8439b05d9";
    private readonly string absoluteRoot, expectedSensorDescriptorSha256;

    internal ResidentSensorReader(string absoluteRoot, string expectedSensorDescriptorSha256)
    {
        this.absoluteRoot = absoluteRoot;
        this.expectedSensorDescriptorSha256 = expectedSensorDescriptorSha256;
        new Thread(Run) { IsBackground = true, Name = "OpenRevo panel sensors" }.Start();
    }

    internal bool TryQueue(PanelSensorPlan plan, ResidentSensorFields fields, Action<ResidentSensorReading> deliver)
    {
        try { return !stopping && pending.TryAdd((plan, fields, deliver)); }
        catch(InvalidOperationException) when(stopping) { return false; }
    }

    private void Run()
    {
        SensorLibrary? library = null;
        try
        {
            library = new SensorLibrary(absoluteRoot, expectedSensorDescriptorSha256);
            byte[] buffer = new byte[16 * 1024];
            foreach (var (plan, fields, deliver) in pending.GetConsumingEnumerable())
            {
                if (stopping) break;
                byte[] request = JsonSerializer.SerializeToUtf8Bytes(new ResidentSensorRequest(
                    fields.CpuMetrics, fields.CpuThermal, fields.GpuThermal, fields.GpuMetrics, fields.GpuMemory,
                    plan.SampleGpu, plan.AllowGpu, plan.Discrete, plan.CoreCpu, plan.Generation,
                    plan.ProbeCaps && fields.GpuTarget), ResidentSensorJsonContext.Default.ResidentSensorRequest);
                try
                {
                    int size = library.Read(request, buffer);
                    if (size > 0 && size <= buffer.Length && !stopping &&
                        JsonSerializer.Deserialize(buffer.AsSpan(0, size), ResidentSensorJsonContext.Default.ResidentSensorReading) is { } reading)
                        deliver(reading);
                }
                catch (Exception error) { ReportFailure("resident.panel.sensor_read",error); }
            }
        }
        catch (Exception error) { ReportFailure("resident.panel.sensor_open",error); }
        finally
        {
            library?.Dispose();
        }
    }

    public void Dispose()
    {
        stopping = true;
        pending.CompleteAdding();
    }
    private static void ReportFailure(string operation,Exception error)
    {
#if MINI_NATIVE
        MiniSession.RecordFailure(operation,error);
#else
        DiagnosticLog.Failure(operation,error,throttle:true);
#endif
    }
}
