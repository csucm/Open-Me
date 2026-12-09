using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    // The original PaintDialog shades the current client and centers a themed
    // card. This HWND surface retains that presentation without a XAML runtime.
    private sealed record DialogChoice(string Label,bool Primary=false,Func<bool>? Enabled=null);
    private sealed class DialogSurface(MiniWindow owner,MiniNotice notice,DialogChoice[] choices,
        Action<int> activate,Action closed,int commandCount=0)
    {
        internal nint Window;
        private nint backdrop,bitmap,previousBitmap,title,body,titleFont,bodyFont,cardBrush;
        private readonly List<nint> controls=[];
        internal Action? Timeout;
        private nint priorFocus;
        private ControlFocusTarget? priorTarget;
        private int captureWidth,captureHeight;
        private double captureScale;
        private readonly PaintSurface surface=new();
        private Rect card;
        private bool finished,presented;
        private long? paletteRevision;
        private bool paletteDark;
        private static bool registered;
        private uint Color(string token)=>owner.Color(token,"dialog");
        internal void RefreshPalette(){if(!finished&&(paletteRevision!=owner.Data.Theme?.Revision||paletteDark!=owner.dark))Reflow(true);}
        internal void RefreshActions()
        {
            if(finished)return;
            for(int i=0;i<controls.Count;i++){EnableWindow(controls[i],choices[i].Enabled?.Invoke()!=false);InvalidateRect(controls[i],0,false);}
            if(presented&&Window!=0&&GetFocus()==0&&choices[commandCount].Enabled?.Invoke()!=false)SetFocus(controls[commandCount]);
        }
        internal bool Key(uint message,nuint key)
        {
            if(message!=0x100||key is not (13 or 27))return false;
            if(key==27)Finish();
            else {int index=controls.IndexOf(GetFocus());Choose(index>=0?index:commandCount);}
            return true;
        }
        private void Choose(int index)
        {
            if(index<0||index>=choices.Length||choices[index].Enabled?.Invoke()==false)return;
            activate(index);if(!finished)RefreshActions();
        }
        internal void Open()
        {
            owner.lightingMenu?.Finish(false,false);
            owner.HideTooltips();
            priorFocus=owner.dialogRestoreFocus!=0?owner.dialogRestoreFocus:GetFocus();
            priorTarget=owner.CaptureControlFocus(priorFocus);
            if(!registered)
            {
                var type=new WindowClass{Procedure=(nint)(delegate* unmanaged[Stdcall]<nint,uint,nuint,nint,nint>)&DialogProc,
                    Instance=GetModuleHandleW(null),Cursor=LoadCursorW(0,32512),Name="OpenRevo.Mini.Dialog"};
                if(RegisterClassW(ref type)==0)throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
                registered=true;
            }
            CaptureBackdrop();
            // Build under a hidden, clipped parent. No standard child can be
            // exposed before its card and the complete shaded backdrop exist.
            Window=CreateWindowExW(0x10000,"OpenRevo.Mini.Dialog",notice.Title,0x46000000,0,0,captureWidth,captureHeight,owner.window,0,GetModuleHandleW(null),0);
            if(Window==0)throw new System.ComponentModel.Win32Exception();
            title=CreateWindowExW(0,"STATIC",notice.Title,0x50000000,0,0,1,1,Window,10,GetModuleHandleW(null),0);
            body=CreateWindowExW(0,"EDIT",notice.Message,0x50000844,0,0,1,1,Window,11,GetModuleHandleW(null),0);
            if(title==0||body==0)throw new System.ComponentModel.Win32Exception();
            for(int i=0;i<choices.Length;i++)
            {
                nint button=CreateWindowExW(0,"BUTTON",choices[i].Label,0x5001000B,0,0,1,1,Window,100+i,GetModuleHandleW(null),0);
                if(button==0)throw new System.ComponentModel.Win32Exception();
                controls.Add(button);owner.AttachButtonInput(button);
            }
            owner.AccessibleText(Window,AccessibleDescription,notice.Message);
            owner.AccessibleText(body,AccessibleName,"提示正文");
            owner.session.BeginUiDialog();Reflow();RefreshActions();
            // Exchange only child layers, without exposing their default erase
            // or changing the top-level window's visibility/activation state.
            SetWindowPos(owner.viewport,0,0,0,0,0,0x9F); // HIDE | NOREDRAW | NOMOVE | NOSIZE | NOZORDER | NOACTIVATE
            foreach(var button in owner.buttons.Values.Where(button=>!owner.contentControls.ContainsKey(button.Hwnd)))SetWindowPos(button.Hwnd,0,0,0,0,0,0x9F);
            if(!SetWindowPos(Window,0,0,0,0,0,0x5B))throw new System.ComponentModel.Win32Exception(); // HWND_TOP | SHOW | NOREDRAW | NOMOVE | NOSIZE | NOACTIVATE
            presented=true;EnableWindow(owner.viewport,false);
            RedrawWindow(Window,0,0,0x1A1); // INVALIDATE | NOERASE | ALLCHILDREN | UPDATENOW
            SetFocus(controls[commandCount]);
        }
        private void CaptureBackdrop(bool shaded=true)
        {
            GetClientRect(owner.window,out var client);int width=client.Right,height=client.Bottom;
            if(width<=0||height<=0||(long)width*height*4>64*1024*1024)throw new InvalidDataException("Mini notice client extent is invalid.");
            nint nextDc=0,nextBitmap=0,nextPrevious=0;bool committed=false;
            try
            {
                nextDc=CreateCompatibleDC(0);if(nextDc==0)throw new System.ComponentModel.Win32Exception();
                var info=new PixelBitmapInfo{Size=40,Width=width,Height=-height,Planes=1,Bits=32};
                nextBitmap=CreateDIBSection(nextDc,ref info,0,out var bits,0,0);if(nextBitmap==0)throw new System.ComponentModel.Win32Exception();
                nextPrevious=SelectObject(nextDc,nextBitmap);
                // Render only our client into memory. Printing the live top-level
                // WS_CAPTION window can briefly paint native caption buttons on
                // its desktop surface. A modal reflow must not reveal that tree.
                Fill(nextDc,client,owner.Color("background"));
                owner.PaintCaption(nextDc);
                GetClientRect(owner.viewport,out var view);
                int top=owner.Px(32),bodySaved=SaveDC(nextDc);
                if(bodySaved==0)throw new System.ComponentModel.Win32Exception();
                try
                {
                    IntersectClipRect(nextDc,0,top,view.Right,top+view.Bottom);
                    SetViewportOrgEx(nextDc,0,top,0);owner.PaintBody(nextDc);
                }
                finally{RestoreDC(nextDc,bodySaved);}
                foreach(var (id,button) in owner.buttons.OrderBy(entry=>entry.Key))
                {
                    Rect position;
                    bool inViewport=owner.contentControls.TryGetValue(button.Hwnd,out position);
                    if(inViewport)
                    {
                        position.Left-=owner.scrollX;position.Right-=owner.scrollX;
                        position.Top+=top-owner.scrollY;position.Bottom+=top-owner.scrollY;
                    }
                    else
                    {
                        var origin=new PixelPoint();
                        if(!GetWindowRect(button.Hwnd,out position)||!ClientToScreen(owner.window,ref origin))throw new IOException("Mini caption geometry unavailable.");
                        position.Left-=origin.X;position.Right-=origin.X;position.Top-=origin.Y;position.Bottom-=origin.Y;
                    }
                    int saved=SaveDC(nextDc);if(saved==0)throw new System.ComponentModel.Win32Exception();
                    try
                    {
                        if(inViewport)IntersectClipRect(nextDc,0,top,view.Right,top+view.Bottom);
                        SetViewportOrgEx(nextDc,position.Left,position.Top,0);
                        // Match WM_DRAWITEM's client extent. Rounding both layout
                        // endpoints can differ by a pixel from rounding its size.
                        if(!GetClientRect(button.Hwnd,out var bounds))throw new IOException("Mini button client geometry unavailable.");
                        owner.DrawButton(new DrawItem{ControlType=4,ControlId=(uint)id,Action=1,State=0x200,Window=button.Hwnd,Dc=nextDc,
                            Bounds=bounds},forDialogBackdrop:shaded);
                    }
                    finally{RestoreDC(nextDc,saved);}
                }
                foreach(var handle in owner.sliders.Keys)
                {
                    if(!owner.contentControls.TryGetValue(handle,out var position))continue;
                    int saved=SaveDC(nextDc);if(saved==0)throw new System.ComponentModel.Win32Exception();
                    try
                    {
                        IntersectClipRect(nextDc,0,top,view.Right,top+view.Bottom);
                        SetViewportOrgEx(nextDc,position.Left-owner.scrollX,position.Top+top-owner.scrollY,0);
                        owner.PaintSliderToDc(handle,nextDc,forDialogBackdrop:shaded);
                    }
                    finally{RestoreDC(nextDc,saved);}
                }
                var bytes=new Span<byte>((void*)bits,checked(width*height*4));
                if(shaded)for(int i=0;i<bytes.Length;i+=4)for(int c=0;c<3;c++)bytes[i+c]=(byte)((bytes[i+c]*153+127)/255);
                if(previousBitmap!=0&&backdrop!=0)SelectObject(backdrop,previousBitmap);
                if(bitmap!=0)DeleteObject(bitmap);if(backdrop!=0)DeleteDC(backdrop);
                backdrop=nextDc;bitmap=nextBitmap;previousBitmap=nextPrevious;
                captureWidth=width;captureHeight=height;captureScale=owner.scale;committed=true;
            }
            finally
            {
                if(!committed){if(nextPrevious!=0&&nextDc!=0)SelectObject(nextDc,nextPrevious);if(nextBitmap!=0)DeleteObject(nextBitmap);if(nextDc!=0)DeleteDC(nextDc);}
            }
        }
        internal void Reflow(bool refreshBackdrop=false)
        {
            if(Window==0||finished)return;
            priorFocus=owner.ResolveControlFocus(priorTarget);
            GetClientRect(owner.window,out var extent);
            if(refreshBackdrop||captureWidth!=extent.Right||captureHeight!=extent.Bottom||Math.Abs(captureScale-owner.scale)>0.001)
            {
                try{CaptureBackdrop();}
                catch(Exception error){MiniSession.RecordFailure("mini.dialog.backdrop",error);}
            }
            paletteRevision=owner.Data.Theme?.Revision;paletteDark=owner.dark;
            if(titleFont!=0)DeleteObject(titleFont);if(bodyFont!=0)DeleteObject(bodyFont);if(cardBrush!=0)DeleteObject(cardBrush);
            titleFont=CreateFontW(-owner.Px(16),0,0,0,700,0,0,0,1,0,0,5,0,"Microsoft YaHei");
            bodyFont=CreateFontW(-owner.Px(14),0,0,0,400,0,0,0,1,0,0,5,0,"Microsoft YaHei");
            cardBrush=CreateSolidBrush(Color("surface"));
            SendMessageW(title,0x30,(nuint)titleFont,0);SendMessageW(body,0x30,(nuint)bodyFont,0);
            GetClientRect(owner.window,out var client);int width=Math.Max(1,Math.Min(owner.Px(520),client.Right-owner.Px(40)));
            int padding=Math.Min(owner.Px(24),Math.Max(0,width/8)),inner=Math.Max(1,width-2*padding);
            var measured=new Rect(0,0,inner,0);nint previous=SelectObject(backdrop,bodyFont);
            DrawTextW(backdrop,notice.Message,-1,ref measured,0x400|0x10|0x800);SelectObject(backdrop,previous);
            int commands=commandCount>0?owner.Px(40):0;
            int bodyHeight=Math.Min(Math.Max(owner.Px(21),measured.Bottom),Math.Max(owner.Px(21),client.Bottom-owner.Px(180)-commands));
            int height=2*padding+owner.Px(24+16+16+32)+bodyHeight+commands;
            int x=Math.Max(0,(client.Right-width)/2),y=Math.Max(0,(client.Bottom-height)/2);
            card=new(x,y,x+width,y+height);
            SetWindowPos(Window,0,0,0,client.Right,client.Bottom,0x10);
            SetWindowPos(title,0,x+padding,y+padding,inner,owner.Px(24),0x14);
            SetWindowPos(body,0,x+padding,y+padding+owner.Px(40),inner,bodyHeight,0x14);
            ShowScrollBar(body,1,measured.Bottom>bodyHeight);
            int right=x+width-padding;
            for(int i=choices.Length-1;i>=commandCount;i--)
            {
                int buttonWidth=owner.Px(Math.Max(70,choices[i].Label.Length*14+24));right-=buttonWidth;
                SetWindowPos(controls[i],0,right,y+height-padding-owner.Px(32),buttonWidth,owner.Px(32),0x14);right-=owner.Px(8);
            }
            int left=x+padding;
            for(int i=0;i<commandCount;i++)
            {
                int buttonWidth=Math.Min(owner.Px(choices[i].Label.Length*14+24),Math.Max(1,(inner-owner.Px(8)*(commandCount-1))/commandCount));
                SetWindowPos(controls[i],0,left,y+padding+owner.Px(48)+bodyHeight,buttonWidth,owner.Px(32),0x14);left+=buttonWidth+owner.Px(8);
            }
            if(presented)RedrawWindow(Window,0,0,0x181);
            else InvalidateRect(Window,0,false);
        }
        internal void Finish()
        {
            if(finished)return;finished=true;
            nint handle=Window;
            bool ownerWasVisible=IsWindowVisible(owner.window);
            try
            {
                // Sync may lay out the top-level HWND or refresh its DWM theme.
                // Keep it visible and the complete modal above the hidden base.
                try{closed();}
                finally
                {
                    owner.session.EndUiDialog();
                    EnableWindow(owner.viewport,true);
                    if(!owner.closing)owner.Sync();
                }
                if(handle!=0&&presented&&ownerWasVisible&&!owner.closing&&IsWindowVisible(owner.window))
                {
                    // Seed the shared client pixels with a complete, unshaded
                    // scene before individual live controls repaint. Hide modal
                    // children first so WS_CLIPCHILDREN cannot leave text holes.
                    CaptureBackdrop(shaded:false);
                    SetWindowPos(title,0,0,0,0,0,0x9F);SetWindowPos(body,0,0,0,0,0,0x9F);
                    foreach(var control in controls)SetWindowPos(control,0,0,0,0,0,0x9F);
                    nint dc=GetDC(handle);if(dc==0)throw new System.ComponentModel.Win32Exception();
                    try
                    {
                        GetClientRect(handle,out var extent);
                        if(!StretchBlt(dc,0,0,extent.Right,extent.Bottom,backdrop,0,0,captureWidth,captureHeight,0xcc0020)||!GdiFlush())
                            throw new System.ComponentModel.Win32Exception();
                    }
                    finally{ReleaseDC(handle,dc);}
                }
            }
            finally
            {
                if(ReferenceEquals(owner.dialogSurface,this))owner.dialogSurface=null;
                try
                {
                    if(handle!=0)
                    {
                        SetWindowPos(handle,0,0,0,0,0,0x9F);
                        KillTimer(handle,1);
                        try{owner.ClearAccessibility(body);owner.ClearAccessibility(handle);}
                        finally{DestroyWindow(handle);}
                    }
                }
                finally
                {
                    Window=0;presented=false;
                    try
                    {
                        EnableWindow(owner.viewport,true);
                        SetWindowPos(owner.viewport,0,0,0,0,0,0x5F); // SHOW | NOREDRAW | NOMOVE | NOSIZE | NOZORDER | NOACTIVATE
                        foreach(var button in owner.buttons.Values.Where(button=>!owner.contentControls.ContainsKey(button.Hwnd)))SetWindowPos(button.Hwnd,0,0,0,0,0,0x5F);
                    }
                    finally
                    {
                        if(previousBitmap!=0&&backdrop!=0)SelectObject(backdrop,previousBitmap);
                        if(bitmap!=0)DeleteObject(bitmap);if(backdrop!=0)DeleteDC(backdrop);
                        if(titleFont!=0)DeleteObject(titleFont);if(bodyFont!=0)DeleteObject(bodyFont);if(cardBrush!=0)DeleteObject(cardBrush);
                        surface.Dispose();
                        backdrop=bitmap=previousBitmap=titleFont=bodyFont=cardBrush=0;
                        owner.dialogRestoreFocus=owner.ResolveControlFocus(priorTarget);
                        if(!owner.closing&&ownerWasVisible&&IsWindowVisible(owner.window))
                        {RedrawWindow(owner.window,0,0,0x1A1);owner.RestoreDialogFocus();}
                    }
                }
            }
        }
        internal nint Message(uint message,nuint wp,nint lp)
        {
            if(message==0x111)
            {
                int id=(int)(wp&0xffff);
                // EDIT sends EN_SETFOCUS/EN_CHANGE through WM_COMMAND too.
                // Only clicked buttons and the dialog's explicit keyboard IDs
                // are actions; reading the body must never dismiss a prompt.
                if((wp>>16)==0)
                {
                    if(id==2)Finish();else if(id==1)Choose(commandCount);
                    else if(id>=100&&id<100+controls.Count)Choose(id-100);
                }
                return 0;
            }
            if(message==0x113&&wp==1){Timeout?.Invoke();return 0;}
            if(message==0x10||message==0x100&&wp==27){Finish();return 0;}
            if(message==0x14)return 1;
            if(message is 0x133 or 0x138){SetTextColor((nint)wp,Color("text"));SetBkMode((nint)wp,1);return cardBrush;}
            if(message==0xF)
            {
                nint target=BeginPaint(Window,out var paint);
                try
                {
                    GetClientRect(Window,out var client);nint dc=surface.Begin(target,client,out int saved);
                    try{SetStretchBltMode(dc,4);StretchBlt(dc,0,0,client.Right,client.Bottom,backdrop,0,0,captureWidth,captureHeight,0xcc0020);owner.NativeBox(dc,card,Color("surface"),Color("border"),16);}
                    finally{surface.Present(target,client,0,false,saved,opaque:true);}
                }
                finally{EndPaint(Window,ref paint);}return 0;
            }
            if(message==0x2B)
            {
                var draw=Marshal.PtrToStructure<DrawItem>(lp);int index=controls.IndexOf(draw.Window);if(index<0)return 0;
                bool hover=owner.hoveredButton==draw.Window,pressed=(draw.State&1)!=0;
                bool primary=choices[index].Primary,enabled=(draw.State&4)==0;
                nint target=draw.Dc;draw.Dc=owner.BeginDimmedPaint(target,draw.Bounds,out int saved);
                try
                {
                    Fill(draw.Dc,draw.Bounds,Color("surface"));
                    owner.NativeBox(draw.Dc,draw.Bounds,primary?Color("accent"):enabled&&(pressed||hover)?owner.HoverColor("dialog"):Color("surface"),Color(primary?"accent":"border"),8);
                    owner.Text(draw.Dc,choices[index].Label,2,4,(int)((draw.Bounds.Right-draw.Bounds.Left)/owner.scale)-4,24,
                        primary?owner.dark?0x241b17u:0xffffffu:Color("text"),false,true);
                    if((draw.State&16)!=0&&(draw.State&0x200)==0){var focus=draw.Bounds;InflateRect(ref focus,-owner.Px(3),-owner.Px(3));DrawFocusRect(draw.Dc,ref focus);}
                }
                finally{owner.EndDimmedPaint(target,draw.Bounds,Color("surface"),!enabled,saved);}return 1;
            }
            return DefWindowProcW(Window,message,wp,lp);
        }
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static nint DialogProc(nint window,uint message,nuint wp,nint lp)
    {
        try{if(current?.dialogSurface is{} dialog&&dialog.Window==window)return dialog.Message(message,wp,lp);}
        catch(Exception error)
        {
            // Cleanup may synchronously re-enter a projection-backed getter.
            if (OpenRevo.Projection.TelemetryProjector.IsFailure(error))
            {
                try { MiniSession.RecordFailure("mini.dialog.window", error); } catch (Exception) { }
            }
            else { MiniSession.RecordFailure("mini.dialog.window", error); }
            try { current?.dialogSurface?.Finish(); }
            catch (Exception cleanup) when (OpenRevo.Projection.TelemetryProjector.IsFailure(cleanup))
            { try { MiniSession.RecordFailure("mini.dialog.window.cleanup", cleanup); } catch (Exception) { } }
        }
        return DefWindowProcW(window,message,wp,lp);
    }
    [DllImport("gdi32.dll")]private static extern bool StretchBlt(nint target,int x,int y,int width,int height,nint source,int sx,int sy,int sw,int sh,uint operation);
    [DllImport("gdi32.dll")]private static extern int SetStretchBltMode(nint dc,int mode);
    [DllImport("user32.dll")]private static extern bool ShowScrollBar(nint window,int bar,bool show);
    [DllImport("gdi32.dll")]private static extern int IntersectClipRect(nint dc,int left,int top,int right,int bottom);
    [DllImport("user32.dll")]private static extern bool RedrawWindow(nint window,nint updateRect,nint updateRegion,uint flags);
    [DllImport("user32.dll")]private static extern nint GetDC(nint window);
    [DllImport("user32.dll")]private static extern int ReleaseDC(nint window,nint dc);
}
