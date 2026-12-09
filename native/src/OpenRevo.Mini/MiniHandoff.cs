using System.Diagnostics;
using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private const uint CaptureMessage=0x8002;
    private const nuint MotionTimer=0x5256;
    private PanelHandoffPublication? outgoingPixels;
    private PanelHandoffPublication? outgoingPeerPixels;
    private PanelHandoffLayer? outgoingLayer;
    private PanelHandoffPlayback? incomingPlayback;
    private TaskCompletionSource<bool>? captureCompletion;
    private long outgoingStarted,incomingStarted;
    private double incomingStartProgress;
    private Task RequestHandoffCapture(long epoch)
    {
        var completion=new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        captureCompletion=completion;
        if(!PostMessageW(window,CaptureMessage,0,(nint)epoch))completion.TrySetResult(false);
        return completion.Task;
    }
    private PanelHandoffPixels CapturePixels()
    {
        GetWindowRect(window,out var rect);int width=rect.Right-rect.Left,height=rect.Bottom-rect.Top;
        GetClientRect(window,out var client);var origin=new PixelPoint();
        if(!ClientToScreen(window,ref origin))throw new System.ComponentModel.Win32Exception();
        int offsetX=origin.X-rect.Left,offsetY=origin.Y-rect.Top;
        int contentWidth=client.Right,contentHeight=client.Bottom;
        if(offsetX<0||offsetY<0||contentWidth<=0||contentHeight<=0||offsetX+contentWidth>width||offsetY+contentHeight>height)
            throw new InvalidDataException("Mini client crop is outside the window pixels.");
        if(width<=0||height<=0||(long)width*height*4>64*1024*1024)throw new InvalidDataException("Mini frame is too large.");
        nint dc=CreateCompatibleDC(0),bitmap=0,previous=0;
        if(dc==0)throw new System.ComponentModel.Win32Exception();
        try
        {
            var info=new PixelBitmapInfo{Size=40,Width=width,Height=-height,Planes=1,Bits=32};
            bitmap=CreateDIBSection(dc,ref info,0,out var bits,0,0);if(bitmap==0)throw new System.ComponentModel.Win32Exception();
            previous=SelectObject(dc,bitmap);
            if(!PrintWindow(window,dc,0))throw new IOException("Mini pixels could not be captured.");
            // The DIB remains owned until finally. Flush GDI before reading its
            // pixels directly; a managed copy would retain another whole frame.
            if(!GdiFlush())throw new IOException("Mini capture drawing could not be completed.");
            ReadOnlySpan<byte> source=new((void*)bits,checked(width*height*4));
            double radius=OperatingSystem.IsWindowsVersionAtLeast(10,0,22000)?8*scale:0;
            // Match Full's client-only capture. The standard frame includes
            // invisible non-client margins which WM_PRINT leaves unpainted.
            var shadow=new PanelHandoffShadow(contentWidth,contentHeight,radius,scale,true);
            int padding=shadow.Padding,pixelWidth=contentWidth+padding*2,pixelHeight=contentHeight+padding*2;
            byte[] pixels=new byte[checked(pixelWidth*pixelHeight*4)];
            for(int y=0;y<pixelHeight;y++)for(int x=0;x<pixelWidth;x++)
            {
                int target=(y*pixelWidth+x)*4,cx=x-padding,cy=y-padding,alpha=0;
                if(cx>=0&&cx<contentWidth&&cy>=0&&cy<contentHeight)
                {
                    double dx=cx+.5-Math.Clamp(cx+.5,radius,contentWidth-radius),dy=cy+.5-Math.Clamp(cy+.5,radius,contentHeight-radius);
                    alpha=radius>0?(int)Math.Round(255*Math.Clamp(radius+.5-Math.Sqrt(dx*dx+dy*dy),0,1)):255;
                    int offset=((cy+offsetY)*width+cx+offsetX)*4;
                    for(int c=0;c<3;c++)pixels[target+c]=(byte)((source[offset+c]*alpha+127)/255);
                }
                pixels[target+3]=(byte)(alpha+(shadow.Alpha(x,y)*(255-alpha)+127)/255);
            }
            return new(new(origin.X-padding,origin.Y-padding,pixelWidth,pixelHeight),new(origin.X,origin.Y,contentWidth,contentHeight),scale,pixels);
        }
        finally{if(previous!=0)SelectObject(dc,previous);if(bitmap!=0)DeleteObject(bitmap);DeleteDC(dc);}
    }
    [StructLayout(LayoutKind.Sequential)]private struct PixelPoint{internal int X,Y;}
    [DllImport("user32.dll")]private static extern bool ClientToScreen(nint window,ref PixelPoint point);
    private void PrepareOutgoing(long epoch)
    {
        try
        {
            if(session.Presentation?.Phase!=PanelFrontendPhase.Yielding||session.Presentation.Epoch!=epoch)return;
            lightingMenu?.Finish(false,false);
            ReleaseOutgoing(keepPlayback:true);
            if(!AnimationsEnabled()){EndIncoming(false);return;}
            if(incomingPlayback is {} retained)
            {
                outgoingPixels=PanelHandoffPublication.Publish(session.CoreProcessId,epoch,PanelFrontendRole.Mini,retained.SmallPixels,retained.Progress);
                outgoingPeerPixels=PanelHandoffPublication.Publish(session.CoreProcessId,epoch,PanelFrontendRole.Full,retained.LargePixels,retained.Progress);
                outgoingStarted=Environment.TickCount64;SetTimer(window,MotionTimer,12,0);return;
            }
            var image=CapturePixels();
            outgoingPixels=PanelHandoffPublication.Publish(session.CoreProcessId,epoch,PanelFrontendRole.Mini,image);
            outgoingLayer=new(image,HandoffCommand);outgoingLayer.Paint(1,input:true);
            int hide=1;DwmSetWindowAttribute(window,13,ref hide,4);
            outgoingStarted=Environment.TickCount64;SetTimer(window,MotionTimer,12,0);
        }
        catch(Exception error){ReleaseOutgoing();MiniSession.RecordFailure("mini.handoff.capture",error);}
        finally{captureCompletion?.TrySetResult(true);captureCompletion=null;}
    }
    private bool BeginIncoming(PanelFrontendState state)
    {
        if(!AnimationsEnabled()){EndIncoming(false);return false;}
        using var sourceMap=PanelHandoffPublication.Open(session.CoreProcessId,state.Epoch,PanelFrontendRole.Full,out var source);
        if(incomingPlayback==null&&(sourceMap==null||source==null))return false;
        try
        {
            incomingStartProgress=incomingPlayback?.Progress??sourceMap!.Progress;
            if(incomingPlayback==null)
            {
                using var peerMap=PanelHandoffPublication.Open(session.CoreProcessId,state.Epoch,PanelFrontendRole.Mini,out var small);
                incomingPlayback=new(source!,small??CapturePixels(),HandoffCommand);peerMap?.Acknowledge();
            }
            incomingPlayback.Paint(incomingStartProgress);PanelHandoffLayer.Flush();sourceMap?.Acknowledge();
            incomingStarted=Stopwatch.GetTimestamp();SetTimer(window,MotionTimer,12,0);return true;
        }
        catch(Exception error){EndIncoming(false);sourceMap?.Acknowledge();MiniSession.RecordFailure("mini.handoff.playback",error);return false;}
    }
    private void EndIncoming(bool reveal)
    {
        if(reveal)RevealActiveWindow();
        incomingPlayback?.Dispose();incomingPlayback=null;
    }
    private void HandoffCommand(uint command)
    {
        if(command==0xf030)_=session.SwitchAsync(session.Presentation?.Phase==PanelFrontendPhase.Yielding?PanelWakeTarget.Mini:PanelWakeTarget.Full);
        else if(command is 0xf020 or 0xf060)_=session.RequestCloseAsync();
    }
    private bool HandleHandoff(nint hwnd,uint message,nuint wp,nint lp)
    {
        if(hwnd!=window)return false;
        if(message==CaptureMessage){PrepareOutgoing((long)lp);return true;}
        if(message!=0x0113||wp!=MotionTimer)return false;
        if(outgoingPixels is {} published&&(published.Taken||Environment.TickCount64-outgoingStarted>=1200))ReleaseOutgoing();
        if(incomingPlayback is {} playback)
        {
            if(!AnimationsEnabled())
            {EndIncoming(session.Presentation?.Phase==PanelFrontendPhase.Active);}
            else
            {
                double progress=OpenRevo.Frontend.PanelTransitionTimeline.FromStart(incomingStartProgress,Stopwatch.GetElapsedTime(incomingStarted).TotalMilliseconds,true);
                if(session.Presentation?.Phase==PanelFrontendPhase.Active){playback.Paint(progress);if(progress>=1)EndIncoming(true);}
                else if(session.Presentation?.Phase!=PanelFrontendPhase.Yielding&&outgoingPixels==null)EndIncoming(false);
            }
        }
        if(outgoingPixels==null&&incomingPlayback==null)KillTimer(window,MotionTimer);
        if(session.ExitRequested&&outgoingPixels==null){windowPhase=WindowPhase.Stopping;closing=true;DestroyWindow(window);}
        return true;
    }
    private void ReleaseOutgoing(bool keepPlayback=false)
    {
        outgoingLayer?.Dispose();outgoingLayer=null;outgoingPixels?.Dispose();outgoingPixels=null;
        outgoingPeerPixels?.Dispose();outgoingPeerPixels=null;
        if(!keepPlayback)EndIncoming(false);
    }
    private void DisposeHandoff(){ReleaseOutgoing();EndIncoming(false);captureCompletion?.TrySetResult(false);captureCompletion=null;KillTimer(window,MotionTimer);}
    private bool AnimationsEnabled()=>Data.Osd.Appearance.Motion!="off"&&(!SystemParametersInfoW(0x1042,0,out bool enabled,0)||enabled);
    [StructLayout(LayoutKind.Sequential)]private struct PixelBitmapInfo
    {internal uint Size;internal int Width,Height;internal ushort Planes,Bits;internal uint Compression,Bytes;internal int X,Y;internal uint Used,Important;}
    [DllImport("gdi32.dll")]private static extern nint CreateCompatibleDC(nint dc);
    [DllImport("gdi32.dll",SetLastError=true)]private static extern nint CreateDIBSection(nint dc,ref PixelBitmapInfo info,uint usage,out nint bits,nint section,uint offset);
    [DllImport("gdi32.dll")]private static extern bool DeleteDC(nint dc);
    [DllImport("gdi32.dll")]private static extern bool GdiFlush();
    [DllImport("user32.dll")]private static extern bool PrintWindow(nint window,nint dc,uint flags);
    [DllImport("user32.dll")]private static extern bool SystemParametersInfoW(uint action,uint value,[MarshalAs(UnmanagedType.Bool)]out bool enabled,uint flags);
}
