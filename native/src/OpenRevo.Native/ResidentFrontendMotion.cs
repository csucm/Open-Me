using System.Diagnostics;

#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private PanelHandoffSurface? residentOutgoingSurface;
    private PanelHandoffPublication? residentOutgoingPixels;
    private PanelHandoffPublication? residentOutgoingPeerPixels;
    private PanelHandoffPlayback? residentPlayback;
    private bool residentCrossMotion;
    private long residentMotionEpoch;
    private async Task PrepareOutgoingFrontendAsync(PanelFrontendState state)
    {
        ReleaseOutgoingFrontend(keepPlayback:true);
        if(!MotionDesign.Enabled){ReleaseOutgoingFrontend();return;}
        try
        {
            if(residentPlayback is {} retained)
            {
                residentOutgoingPixels=PanelHandoffPublication.Publish(residentClient!.CoreProcessId,state.Epoch,PanelFrontendRole.Full,retained.LargePixels,retained.Progress);
                residentOutgoingPeerPixels=PanelHandoffPublication.Publish(residentClient.CoreProcessId,state.Epoch,PanelFrontendRole.Mini,retained.SmallPixels,retained.Progress);
                return;
            }
            var captured=await CapturePanelHandoff();
            if(closed||residentClient!.Presentation.Phase!=PanelFrontendPhase.Yielding||residentClient.Presentation.Epoch!=state.Epoch)
            {captured.Dispose();return;}
            residentOutgoingSurface=captured;
            var image=residentOutgoingSurface.ExportPixels(GetDpiForWindow(captionWindow)/96d);
            residentOutgoingPixels=PanelHandoffPublication.Publish(residentClient!.CoreProcessId,state.Epoch,PanelFrontendRole.Full,image);
            residentOutgoingSurface.Paint(1,0,0,true);
            residentPreparationCloak??=new PanelCompositionGuard(captionWindow);
        }
        catch(Exception error){ReleaseOutgoingFrontend();DiagnosticLog.Failure("resident.handoff.capture",error);}
    }
    private void ReleaseOutgoingFrontend(bool keepPlayback=false)
    {
        residentOutgoingPixels?.Dispose();residentOutgoingPixels=null;
        residentOutgoingSurface?.Dispose();residentOutgoingSurface=null;
        residentOutgoingPeerPixels?.Dispose();residentOutgoingPeerPixels=null;
        if(!keepPlayback){residentPlayback?.Dispose();residentPlayback=null;}
    }
    private async Task SettleOutgoingPresentationAsync()
    {
        var published=residentOutgoingPixels;var clock=Stopwatch.StartNew();
        while(!closed&&published!=null&&ReferenceEquals(residentOutgoingPixels,published)&&!published.Taken&&clock.ElapsedMilliseconds<1200)
            await Task.Delay(12);
        if(ReferenceEquals(residentOutgoingPixels,published))ReleaseOutgoingFrontend();
    }
    private async Task AnimateIncomingFrontendAsync(PanelFrontendState state)
    {
        if(!MotionDesign.Enabled){ReleaseOutgoingFrontend();return;}
        using var incoming=PanelHandoffPublication.Open(residentClient!.CoreProcessId,state.Epoch,PanelFrontendRole.Mini,out var source);
        if(residentPlayback==null&&(incoming==null||source==null))return;
        residentCrossMotion=true;
        residentMotionEpoch=state.Epoch;
        try
        {
            double start=residentPlayback?.Progress??incoming!.Progress;
            if(residentPlayback==null)
            {
                using var peer=PanelHandoffPublication.Open(residentClient.CoreProcessId,state.Epoch,PanelFrontendRole.Full,out var large);
                if(large==null)
                {root.UpdateLayout();await NextPanelFrame();using var capture=await CapturePanelHandoff();large=capture.ExportPixels(GetDpiForWindow(captionWindow)/96d);}
                if(closed||residentClient.Presentation.Epoch!=state.Epoch||residentClient.Presentation.Phase!=PanelFrontendPhase.Active)return;
                residentPlayback=new(large,source!,command=>QueueCaptionAction(()=>
                    {if(command==0xf060)HideToTray();else if(command is 0xf030 or 0xf020)_=RequestFrontendSwitchAsync(PanelWakeTarget.Mini);}));
                peer?.Acknowledge();
            }
            var playback=residentPlayback;
            playback.Paint(start);PanelHandoffLayer.Flush();incoming?.Acknowledge();
            var clock=Stopwatch.StartNew();int frames=0;
            while(!closed&&residentClient.Presentation.Phase==PanelFrontendPhase.Active&&residentClient.Presentation.Epoch==state.Epoch)
            {
                if(!MotionDesign.Enabled)break;
                double progress=OpenRevo.Frontend.PanelTransitionTimeline.FromStart(start,clock.Elapsed.TotalMilliseconds,false);
                playback.Paint(progress);
                frames++;
                if(progress<=0)break;
                await NextPanelFrame();
            }
            if(!closed&&residentClient.Presentation.Phase==PanelFrontendPhase.Active&&residentClient.Presentation.Epoch==state.Epoch)
            {residentPreparationCloak?.Reveal();AppWindow.Show();PanelHandoffLayer.Flush();}
            DiagnosticLog.Record("resident.handoff.playback.completed",new System.Text.Json.Nodes.JsonObject
                {["epoch"]=state.Epoch,["frames"]=frames,["elapsedMs"]=clock.Elapsed.TotalMilliseconds});
        }
        catch(Exception error){DiagnosticLog.Failure("resident.handoff.playback",error);}
        finally
        {
            incoming?.Acknowledge();
            if(residentMotionEpoch==state.Epoch)
            {
                residentCrossMotion=false;
                if(closed||residentClient.Presentation.Phase!=PanelFrontendPhase.Yielding)
                {residentPlayback?.Dispose();residentPlayback=null;}
            }
        }
    }
}
