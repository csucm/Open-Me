namespace OpenRevo.Mini;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        // No default connection, mutex, auto-start, UAC or hardware discovery.
        try
        {
            using var session = args switch
            {
                ["--offline", var snapshot, var replies, var trace] => new MiniSession(snapshot, replies, trace),
                ["--resident-panel", var pipe, var parent] when int.TryParse(parent, out int pid) && pid > 0 =>
                    new MiniSession(OpenRevo.ResidentProtocol.PanelClient.ConnectAsync(pipe, pid, nativeCore: true,
                        expectedRole: OpenRevo.ResidentProtocol.PanelFrontendRole.Mini).GetAwaiter().GetResult()),
                _ => throw new ArgumentException("需要配对Core启动，或显式离线参数。")
            };
            string root = Path.GetFullPath(args is ["--offline", _, _, _]
                ? AppContext.BaseDirectory : Path.Combine(AppContext.BaseDirectory, ".."));
#if VISUAL_BOUNDARY_CANDIDATE
            if(session.Online)root=OpenRevo.Frontend.AdmittedReadonlyRoot.Resolve(root);
#endif
            session.BindProjection(root);
            if (session.Online) session.BindSensors(root, ResidentSensorReader.DescriptorSha256);
            return new MiniWindow(session).Run();
        }
        catch (Exception error)
        {
            try
            {
                string detail = error.ToString();
                File.WriteAllText(OpenRevo.ResidentProtocol.PanelLocalStorage.DiagnosticFile("mini-startup-failure.txt"), detail.Length <= 32768 ? detail : detail[..32768]);
            }
            catch (Exception failure) when (failure is IOException or UnauthorizedAccessException) { }
            MiniWindow.ShowError(error.Message);
            return 1;
        }
    }
}
