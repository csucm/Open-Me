namespace OpenRevo.Mini;

// UI visibility intent only. Core's plan and each caller's existing gates still
// decide which reads are admitted; quick actions never request telemetry.
internal readonly record struct MiniVisibleDemand(bool CpuThermal, bool Gpu, bool Lighting, bool Display)
{
    internal static MiniVisibleDemand FromTop(string[] top)
    {
        ArgumentNullException.ThrowIfNull(top);
        bool cpu = false, gpu = false, lighting = false, display = false;
        foreach (string id in top)
        {
            switch (id)
            {
                case "performance": cpu = true; break;
                case "gpu": gpu = true; break;
                case "keyboard": lighting = true; break;
                case "brightness":
                case "refresh": display = true; break;
            }
        }
        return new(cpu, gpu, lighting, display);
    }
}
