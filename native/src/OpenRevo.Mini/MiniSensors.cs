using OpenRevo.Projection;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed partial class MiniSession
{
    private ResidentSensorReader? sensors;
    private string? sensorRoot, sensorDescriptorSha256;
    internal void BindSensors(string absoluteRoot, string expectedSensorDescriptorSha256)
    {
        sensorRoot = absoluteRoot;
        sensorDescriptorSha256 = expectedSensorDescriptorSha256;
    }
    private PanelSensorPlan? queuedPlan;
    private ResidentSensorReading? sensorReading;
    private TelemetryProjector projection = null!;
    internal void BindProjection(string absoluteRoot) =>
        projection = new TelemetryProjector(absoluteRoot, error => RecordFailure("mini.projection", error));

    internal int? CpuTemperature
    {
        get
        {
            var first = projection.MiniCpuReading(new(sensorReading?.CpuTemperature));
            if (first.Next != 3) return first.Cpu;
            var second = projection.MiniCpuSampling(new(Snapshot.Details?.Sampling?.CoreCpu));
            return second.Next == 4 ? Snapshot.Details?.Temperature?.Cpu : second.Cpu;
        }
    }
    internal int? GpuTemperature
    {
        get
        {
            var first = projection.MiniGpuPermission(new(Snapshot.Details?.Sampling?.AllowGpu));
            if (first.Next != 5) return first.Gpu;
            var second = projection.MiniGpuReading(new(sensorReading?.GpuTemperature));
            return second.Next == 6 ? Snapshot.Details?.Temperature?.Gpu : second.Gpu;
        }
    }
    private void QueueSensors()
    {
        // Frontend-private read-only counters use Core's sampling plan, not a
        // second control session. Drop delivery after lease/plan generation or
        // demand changes; releasing this reader never cancels a device command.
        var plan=Snapshot.Details?.Sampling;
        if(client==null||closing||Presentation?.Phase!=PanelFrontendPhase.Active||plan==null||
            plan.Demand is not (PanelPresentationDemand.Mini or PanelPresentationDemand.MiniGpu))return;
        lock(stateGate)
        {
            if(queuedPlan==plan)return;
            var fields=new ResidentSensorFields(false,VisibleDemand.CpuThermal,
                VisibleDemand.Gpu&&plan.Demand==PanelPresentationDemand.MiniGpu,false,false,false);
            if(!fields.Any&&sensors==null)return;
            long lease=Presentation.Lease;
            sensors??=new ResidentSensorReader(sensorRoot!, sensorDescriptorSha256!);
            if(sensors.TryQueue(plan,fields,reading=>
            {
                var current=Snapshot.Details?.Sampling;
                if(closing||Presentation?.Phase!=PanelFrontendPhase.Active||Presentation.Lease!=lease||current==null||
                    current.Generation!=plan.Generation||current.Demand!=plan.Demand||current.AllowGpu!=plan.AllowGpu||current.SampleGpu!=plan.SampleGpu)return;
                sensorReading=reading;Changed?.Invoke();
            }))queuedPlan=plan;
        }
    }
    private void ReleaseSensors()
    {
        lock(stateGate){sensors?.Dispose();sensors=null;queuedPlan=null;sensorReading=null;}
    }
    internal static void RecordFailure(string operation,Exception error)
    {
        try
        {
            string path=PanelLocalStorage.DiagnosticFile("mini-runtime-failure.txt");
            if(File.Exists(path)&&DateTime.UtcNow-File.GetLastWriteTimeUtc(path)<TimeSpan.FromSeconds(30))return;
            string text=DateTimeOffset.UtcNow.ToString("O")+" "+operation+Environment.NewLine+error;
            File.WriteAllText(path,text.Length<=32768?text:text[..32768]);
        }
        catch(Exception failure)when(failure is IOException or UnauthorizedAccessException){}
    }
}
