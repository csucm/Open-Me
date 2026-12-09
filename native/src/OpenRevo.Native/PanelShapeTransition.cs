using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Media;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using System.Runtime.InteropServices;
using Windows.Graphics;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
#if RESIDENT_PANEL_HOST
    private bool panelShapeChanging = false;
    private PanelCompositionGuard? panelCompositionGuard = null;
#else
    private bool panelShapeChanging;
    private PanelCompositionGuard? panelCompositionGuard;
#endif
    private Task panelShapeCompletion = Task.CompletedTask;
    
#if !RESIDENT_PANEL_HOST
private long panelCloakStarted;
#endif

    
#if !RESIDENT_PANEL_HOST
private double lastPanelCloakMs;
#endif

#if RESIDENT_PANEL_HOST
    private int panelTargetPixelWidth = 0;
#else
    private int panelTargetPixelWidth;
#endif
    
#if !RESIDENT_PANEL_HOST
private void PreparePanelLayout(RectInt32 target)
    {
        double scale=GetDpiForWindow(captionWindow)/96d;if(scale<=0)scale=1;
        GetPanelClientRect(captionWindow,out var client);
        int frameWidth=AppWindow.Size.Width-(client.Right-client.Left),frameHeight=AppWindow.Size.Height-(client.Bottom-client.Top);
        root.Width=Math.Max(1,(target.Width-frameWidth)/scale);
        root.Height=Math.Max(1,(target.Height-frameHeight)/scale);
        root.UpdateLayout();ArrangeDesktopViewport();root.UpdateLayout();
    }
#endif

    [StructLayout(LayoutKind.Sequential)]private struct PanelClientRect{public int Left,Top,Right,Bottom;}
    
#if !RESIDENT_PANEL_HOST
[DllImport("user32.dll",EntryPoint="GetClientRect")]
    private static extern bool GetPanelClientRect(nint window,out PanelClientRect rect);
#endif


    
#if !RESIDENT_PANEL_HOST
private async Task FinishPanelShape(bool showFallback)
    {
        var watch = System.Diagnostics.Stopwatch.StartNew();
        try
        {
            await NextPanelFrame();
            if (closed) return;
            root.UpdateLayout();
            var commit = ElementCompositionPreview.GetElementVisual(root).Compositor.RequestCommitAsync().AsTask();
            await Task.WhenAny(commit, Task.Delay(80));
            if (commit.IsCompleted) await commit;
            if (!closed) PanelCompositionGuard.Flush();
        }
        catch (Exception error) { DiagnosticLog.Failure("window.shape_commit", error); }
        finally
        {
            if(!closed)ResetCaptionHover();
            panelCompositionGuard?.Dispose(); panelCompositionGuard = null;
            lastPanelCloakMs=System.Diagnostics.Stopwatch.GetElapsedTime(panelCloakStarted).TotalMilliseconds;
            panelShapeChanging = false;
            panelTargetPixelWidth=0;
            if (showFallback && !closed && !trayHidden && !exitRequested) AppWindow.Show();
            DiagnosticLog.Record("window.shape_committed", new System.Text.Json.Nodes.JsonObject { ["mini"]=mini,["elapsedMs"]=watch.ElapsedMilliseconds,["cloakMs"]=lastPanelCloakMs });
        }
    }
#endif

    private static async Task NextPanelFrame()
    {
        var ready = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        EventHandler<object>? handler = null;
        handler = (_, _) => ready.TrySetResult();
        CompositionTarget.Rendering += handler;
        try { await Task.WhenAny(ready.Task, Task.Delay(32)); }
        finally { CompositionTarget.Rendering -= handler; }
    }
}

