using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private void ApplyPresentation()
    {
#if VISUAL_BOUNDARY_CANDIDATE
        if(session.Online)ApplyVisualWindowPresentation();
#else

        var state = session.Presentation;
        if (state == null || state == lastPresentation) return;
        bool alreadyActive=lastPresentation?.Phase==PanelFrontendPhase.Active;
        lastPresentation = state;
        if(state.Phase!=PanelFrontendPhase.Active){lightingMenu?.Finish(false,false);HideTooltips();}
        switch (state.Phase)
        {
            case PanelFrontendPhase.Preparing:
                int hidden = 1; DwmSetWindowAttribute(window, 13, ref hidden, 4);
                ShowWindow(window, 4); InvalidateRect(window, 0, false);
                break;
            case PanelFrontendPhase.Active:
                ReleaseOutgoing(keepPlayback:true);
                if(!alreadyActive&&BeginIncoming(state))break;
                EndIncoming(false);
                RevealActiveWindow();
                break;
            case PanelFrontendPhase.Parked:
            case PanelFrontendPhase.Retiring:
                ShowWindow(window, 0);
                break;
        }
        RecordPresentation(state);
    
#endif
}
    private void RevealActiveWindow()
    {
        ShowWindow(window,IsIconic(window)?9:5);
        FitViewport();
        int visible=0;DwmSetWindowAttribute(window,13,ref visible,4);
        BringWindowToTop(window);SetForegroundWindow(window);
        PanelHandoffLayer.Flush();
    }
    private void RecordPresentation(PanelFrontendState state)
    {
        try
        {
            int result=DwmGetWindowAttribute(window,14,out int cloaked,4);
            string path=PanelLocalStorage.DiagnosticFile("mini-presentation-"+Environment.ProcessId+".log");
            if(File.Exists(path)&&new FileInfo(path).Length>32768)File.Delete(path);
            File.AppendAllText(path,$"{DateTimeOffset.UtcNow:O} {state.Phase} epoch={state.Epoch} lease={state.Lease} visible={IsWindowVisible(window)} cloak={cloaked} result={result} playback={incomingPlayback!=null}\n");
        }
        catch(Exception error)when(error is IOException or UnauthorizedAccessException){MiniSession.RecordFailure("mini.presentation.diagnostic",error);}
    }
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(nint window);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(nint window);
    [DllImport("user32.dll")] private static extern bool IsIconic(nint window);
    [DllImport("user32.dll")] private static extern bool BringWindowToTop(nint window);
    [DllImport("dwmapi.dll")] private static extern int DwmGetWindowAttribute(nint window,uint attribute,out int value,int size);
}
