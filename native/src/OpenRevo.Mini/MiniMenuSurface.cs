using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    // The original PaintSelect popup is bounded to XamlRoot. Keep the same
    // light-dismiss card and menu palette without a WinUI dependency.
    private bool DismissLightingMenu(nint target,uint message)
    {
        if(lightingMenu is not{} menu||menu.Owns(target)||message is not (0x0201 or 0x0204 or 0x0207 or 0x00A1))return false;
        menu.Finish();return true;
    }

    private sealed class MenuSurface(MiniWindow owner,nint anchor,string key,string[] items,int selected)
    {
        internal nint Window;
        private nint viewport;
        private readonly List<nint> controls=[];
        private int offset,extent;
        private Rect card;
        private bool finished;
        private static bool registered;
        private uint Color(string token)=>owner.Color(token,"menu");
        private uint HoverColor=>owner.Data.Theme?.Colors.Any(c=>c.Surface=="menu"&&c.Mode==(owner.dark?"dark":"light"))==true
            ?Color("subtle"):owner.dark?0x43342Cu:0xF8F0ECu;
        internal void Open()
        {
            if(!registered)
            {
                var type=new WindowClass{Procedure=(nint)(delegate* unmanaged[Stdcall]<nint,uint,nuint,nint,nint>)&MenuProc,
                    Instance=GetModuleHandleW(null),Cursor=LoadCursorW(0,32512),Name="OpenRevo.Mini.Menu"};
                if(RegisterClassW(ref type)==0)throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
                registered=true;
            }
            GetClientRect(owner.window,out var client);int width=client.Right,height=client.Bottom;
            if(width<=0||height<=0||(long)width*height*4>64*1024*1024)throw new InvalidDataException("Menu client extent is invalid.");
            if(!GetWindowRect(anchor,out var bounds))throw new System.ComponentModel.Win32Exception();
            var origin=new PixelPoint();if(!ClientToScreen(owner.window,ref origin))throw new System.ComponentModel.Win32Exception();
            int cw=Math.Min(Math.Max(bounds.Right-bounds.Left,owner.Px(160)),Math.Max(1,width-owner.Px(16)));
            extent=owner.Px((items.Length-1)*37)+owner.Px(34);
            int ch=Math.Min(extent+owner.Px(14),Math.Min(owner.Px(320),Math.Max(1,height-owner.Px(16))));
            int x=Math.Clamp(bounds.Left-origin.X,owner.Px(8),Math.Max(owner.Px(8),width-cw-owner.Px(8)));
            int y=bounds.Bottom-origin.Y+owner.Px(6);
            if(y+ch>height-owner.Px(8))y=Math.Max(owner.Px(8),bounds.Top-origin.Y-ch-owner.Px(6));
            card=new(0,0,cw,ch);
            Window=CreateWindowExW(0x10000,"OpenRevo.Mini.Menu",key=="rgb-effect"?"背光模式菜单":"背光颜色菜单",0x56000000,x,y,cw,ch,owner.window,0,GetModuleHandleW(null),0);
            if(Window==0)throw new System.ComponentModel.Win32Exception();
            SetWindowPos(Window,0,0,0,0,0,0x13);
            int corner=owner.Px(12)*2;
            nint region=CreateRoundRectRgn(0,0,cw+1,ch+1,corner,corner);
            if(region!=0&&SetWindowRgn(Window,region,false)==0)DeleteObject(region);
            viewport=CreateWindowExW(0x10000,"OpenRevo.Mini.Menu","菜单选项",0x52000000,owner.Px(7),owner.Px(7),Math.Max(1,cw-owner.Px(14)),Math.Max(1,ch-owner.Px(14)),Window,0,GetModuleHandleW(null),0);
            if(viewport==0)throw new System.ComponentModel.Win32Exception();
            for(int i=0;i<items.Length;i++)
            {
                nint button=CreateWindowExW(0,"BUTTON",items[i]+(i==selected?" · 已选中":""),0x5001000B,0,0,1,1,viewport,100+i,GetModuleHandleW(null),0);
                if(button==0)throw new System.ComponentModel.Win32Exception();controls.Add(button);owner.AttachButtonInput(button);
            }
            PlaceItems();
            owner.lightingMenuOpen=true;SetFocus(controls[Math.Max(0,selected)]);InvalidateRect(Window,0,false);
        }
        private void PlaceItems()
        {
            GetClientRect(viewport,out var client);ShowScrollBar(viewport,1,extent>client.Bottom);
            GetClientRect(viewport,out client);offset=Math.Clamp(offset,0,Math.Max(0,extent-client.Bottom));
            for(int i=0;i<controls.Count;i++)SetWindowPos(controls[i],0,0,owner.Px(i*37)-offset,client.Right,owner.Px(34),0x14);
            var info=new ScrollInfo{Size=(uint)Marshal.SizeOf<ScrollInfo>(),Mask=7,Maximum=extent-1,Page=(uint)Math.Max(1,client.Bottom),Position=offset};SetScrollInfo(viewport,1,ref info,true);
            InvalidateRect(viewport,0,false);
        }
        internal void Refresh(bool paletteChanged=false)
        {
            if(finished)return;
            if(!owner.session.Available(key)){Finish();return;}
            if(!paletteChanged)return;
            InvalidateRect(Window,0,false);InvalidateRect(viewport,0,false);
            foreach(nint button in controls)InvalidateRect(button,0,false);
        }
        private void FocusItem(int index)
        {
            index=Math.Clamp(index,0,controls.Count-1);GetClientRect(viewport,out var client);
            int top=owner.Px(index*37),bottom=top+owner.Px(34);
            if(top<offset)offset=top;else if(bottom>offset+client.Bottom)offset=bottom-client.Bottom;
            PlaceItems();SetFocus(controls[index]);
        }
        internal bool Key(Message message)
        {
            if(message.Id!=0x100)return false;
            if(message.WParam==27){Finish();return true;}
            int index=controls.IndexOf(GetFocus());
            if(message.WParam is 13 or 32){if(index>=0)Choose(index);return true;}
            if(message.WParam is 38 or 40){FocusItem(index+(message.WParam==40?1:-1));return true;}
            if(message.WParam is 36 or 35){FocusItem(message.WParam==36?0:items.Length-1);return true;}
            return false;
        }
        private void Choose(int index)
        {
            Finish();owner.ChooseLighting(key,index);
        }
        internal void Finish(bool focus=true,bool sync=true)
        {
            if(finished)return;finished=true;
            if(ReferenceEquals(owner.lightingMenu,this))owner.lightingMenu=null;owner.lightingMenuOpen=false;
            nint handle=Window;Window=0;if(handle!=0)DestroyWindow(handle);
            if(focus)owner.dialogRestoreFocus=anchor;
            if(sync&&!owner.closing){owner.Sync();owner.RestoreDialogFocus();}
        }
        internal nint Message(nint target,uint message,nuint wp,nint lp)
        {
            if(message==0x14)return 1;
            if(message==0xF)
            {
                nint dc=BeginPaint(target,out var paint);
                try{if(target==Window){Fill(dc,card,Color("surface"));owner.NativeBox(dc,card,Color("surface"),Color("border"),12);}else{GetClientRect(viewport,out var client);Fill(dc,client,Color("surface"));}}
                finally{EndPaint(target,ref paint);}return 0;
            }
            if(message==0x111&&(wp>>16)==0&&(wp&0xffff)>=100&&(wp&0xffff)<(nuint)(100+items.Length)){Choose((int)(wp&0xffff)-100);return 0;}
            if(message is 0x20A or 0x115)
            {
                if(message==0x20A)offset-=(short)(wp>>16)*owner.Px(37)/120;
                else{var scroll=new ScrollInfo{Size=(uint)Marshal.SizeOf<ScrollInfo>(),Mask=0x10};GetScrollInfo(viewport,1,ref scroll);offset=(wp&0xffff) switch{0=>offset-owner.Px(37),1=>offset+owner.Px(37),2=>offset-owner.Px(148),3=>offset+owner.Px(148),4 or 5=>scroll.Track,6=>0,7=>extent,_=>offset};}
                PlaceItems();return 0;
            }
            if(message==0x2B)
            {
                var draw=Marshal.PtrToStructure<DrawItem>(lp);int index=controls.IndexOf(draw.Window);if(index<0)return 0;
                Fill(draw.Dc,draw.Bounds,Color("surface"));bool focus=GetFocus()==draw.Window&&((uint)SendMessageW(draw.Window,0x0129,0,0)&1)==0,hover=owner.hoveredButton==draw.Window;
                owner.NativeBox(draw.Dc,draw.Bounds,hover?HoverColor:Color(index==selected?"tint":"surface"),Color(focus||index==selected?"accent":"border"),9);
                SetTextColor(draw.Dc,Color(index==selected?"accent":"text"));SetBkMode(draw.Dc,1);
                var text=draw.Bounds;text.Left+=owner.Px(12);text.Right-=owner.Px(12);DrawTextRuns(draw.Dc,items[index],text,owner.font,owner.cjkFont);return 1;
            }
            return DefWindowProcW(target,message,wp,lp);
        }
        internal bool Owns(nint target)=>target==Window||target==viewport||controls.Contains(target);
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static nint MenuProc(nint target,uint message,nuint wp,nint lp)
    {
        try{if(current?.lightingMenu is{} menu&&menu.Owns(target))return menu.Message(target,message,wp,lp);}
        catch(Exception error)
        {
            // Cleanup may synchronously re-enter a projection-backed getter.
            if (OpenRevo.Projection.TelemetryProjector.IsFailure(error))
            {
                try { MiniSession.RecordFailure("mini.menu.window", error); } catch (Exception) { }
            }
            else { MiniSession.RecordFailure("mini.menu.window", error); }
            try { current?.lightingMenu?.Finish(); }
            catch (Exception cleanup) when (OpenRevo.Projection.TelemetryProjector.IsFailure(cleanup))
            { try { MiniSession.RecordFailure("mini.menu.window.cleanup", cleanup); } catch (Exception) { } }
        }
        return DefWindowProcW(target,message,wp,lp);
    }
    [DllImport("gdi32.dll")]private static extern nint CreateRoundRectRgn(int left,int top,int right,int bottom,int ellipseWidth,int ellipseHeight);
    [DllImport("user32.dll")]private static extern int SetWindowRgn(nint window,nint region,bool redraw);
}
