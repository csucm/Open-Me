using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed partial class MiniSession
{
    internal bool CommandPending(string key)=>Pending(key);
}

internal sealed unsafe partial class MiniWindow
{
    private nint tooltips;
    [StructLayout(LayoutKind.Sequential)]private struct TooltipInfo
    {
        internal uint Size,Flags;internal nint Window;internal nuint Id;internal Rect Bounds;
        internal nint Instance,Text,Data,Reserved;
    }
    private sealed record TooltipEntry(TooltipInfo Info,string Text);
    private readonly Dictionary<nuint,TooltipEntry> tooltipEntries=[];
    private void InitializeTooltips()
    {
        try
        {
            if(!barsInitialized){var controls=new CommonControls{Size=8,Classes=4};if(!InitCommonControlsEx(ref controls))throw new System.ComponentModel.Win32Exception();barsInitialized=true;}
            tooltips=CreateWindowExW(0x88,"tooltips_class32","",0x80000003,0,0,0,0,window,0,GetModuleHandleW(null),0);
            if(tooltips==0)throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            SendMessageW(tooltips,0x418,0,Px(400));SendMessageW(tooltips,0x30,(nuint)cjkSmallFont,0);
            RefreshTooltips();
        }
        catch(Exception error){DisposeTooltips();MiniSession.RecordFailure("mini.tooltip.initialize",error);}
    }
    private void HideTooltips(){if(tooltips!=0)SendMessageW(tooltips,0x41C,0,0);}
    private void DisposeTooltips()
    {
        if(tooltips!=0){DestroyWindow(tooltips);tooltips=0;}
        foreach(var entry in tooltipEntries.Values)if(entry.Info.Text!=0)Marshal.FreeHGlobal(entry.Info.Text);
        tooltipEntries.Clear();
    }
    private void SetTooltip(nuint id,nint target,Rect bounds,string text,bool child)
    {
        tooltipEntries.TryGetValue(id,out var previous);
        if(string.IsNullOrWhiteSpace(text))
        {
            if(previous!=null){var old=previous.Info;SendMessageW(tooltips,0x433,0,(nint)(&old));Marshal.FreeHGlobal(old.Text);tooltipEntries.Remove(id);}return;
        }
        // V2 size is accepted by both comctl32 v5 and v6. No activation-context
        // dependency is added just to render tooltips.
        var info=new TooltipInfo{Size=(uint)Marshal.OffsetOf<TooltipInfo>(nameof(TooltipInfo.Reserved)).ToInt64(),
            Flags=child?0x11u:0x10u,Window=target,Id=id,Bounds=bounds};
        bool changed=previous==null||previous.Text!=text;
        bool moved=previous==null||previous.Info.Window!=target||previous.Info.Flags!=info.Flags||!previous.Info.Bounds.Equals(bounds);
        if(!changed&&!moved)return;
        info.Text=changed?Marshal.StringToHGlobalUni(text):previous!.Info.Text;
        if(previous==null)
        {
            if(SendMessageW(tooltips,0x432,0,(nint)(&info))==0){Marshal.FreeHGlobal(info.Text);throw new InvalidOperationException("Tooltip tool registration failed.");}
        }
        else
        {
            if(moved)SendMessageW(tooltips,0x434,0,(nint)(&info));
            if(changed){SendMessageW(tooltips,0x439,0,(nint)(&info));Marshal.FreeHGlobal(previous.Info.Text);}
        }
        tooltipEntries[id]=new(info,text);
    }
    private void RefreshTooltips()
    {
        if(tooltips==0)return;
        try
        {
            GetClientRect(viewport,out var visible);
            for(int i=0;i<cards.Count;i++)
            {
                var (key,y)=cards[i];var rect=new Rect(Math.Max(0,Px(12)-scrollX),Math.Max(0,Px(y-32)-scrollY),
                    Math.Min(visible.Right,Px(LayoutWidth-12)-scrollX),Math.Min(visible.Bottom,Px(y-32+CardHeight(key))-scrollY));
                SetTooltip((nuint)(10000+i),viewport,rect,rect.Right>rect.Left&&rect.Bottom>rect.Top?MiniAvailability(key):"",false);
            }
            foreach(var button in buttons.Values)
            {
                string text=QuickKey(button.Key)?QuickTooltip(button.Key):button.Key switch
                {
                    "theme"=>dark?"切换浅色模式":"切换深色模式","expand"=>"展开大面板","tuning"=>"编辑自定义预设",
                    "caption-minimize"=>"藏到托盘","caption-close"=>"关闭面板并藏到托盘",
                    _=>cards.Any(c=>c.Id==button.Key)?MiniAvailability(button.Key):""
                };
                SetTooltip((nuint)button.Hwnd,GetParentForTooltip(button.Hwnd),default,text,true);
            }
            foreach(var (handle,slider) in sliders)
                SetTooltip((nuint)handle,viewport,default,slider.Key=="white"?WhiteKeyboardTooltip(session.Keyboard):slider.Key=="brightness"?MiniAvailability("brightness"):MiniAvailability("keyboard"),true);
        }
        catch(Exception error){DisposeTooltips();MiniSession.RecordFailure("mini.tooltip.refresh",error);}
    }
    private string MiniAvailability(string key)
    {
        if(!session.Supported(key))return "当前机型不支持 · 布局记录保留";
        if(key is "performance" or "battery"&&!Data.Active)return "未接管硬件 · 位置保留";
        return key switch
        {
            "gpu" when !Data.Gpu.Fresh&&Data.Device?.IntegratedOnly!=true=>"显卡状态未知 · 位置保留",
            "refresh" or "brightness" when !Data.Display.Active=>"内置屏暂不可用 · 位置保留",
            "refresh" when Data.Display.Rates.Length==0=>"刷新率档位未知 · 位置保留",
            "brightness" when Data.Display.Brightness==null=>"亮度状态未知 · 位置保留",
            "battery" when Data.BatteryLimit==null=>"充电上限未知 · 位置保留",
            "keyboard" when session.Keyboard is { Kind: "White" } white => WhiteKeyboardTooltip(white),
            "keyboard" when session.Keyboard?.ConfirmedRgb==null=>"背光状态未知 · 位置保留",_=>""
        };
    }
    private string WhiteKeyboardTooltip(PanelKeyboardSnapshot? keyboard)
    {
        if (!Data.Ready) return "正在读取键盘背光状态";
        if (!Data.Active) return "请在设置中接管硬件后调节白色背光";
        if (keyboard?.MonochromeLevels.Length is not > 1) return "驱动未提供可调档位";
        return ConfirmedWhiteLevel(keyboard).HasValue ? "" : "白色背光当前档位未能读取。";
    }

    private string QuickTooltip(string key)
    {
        bool? state=session.State(key);
        if(key=="screen")return "仅息屏，电脑继续运行";
        if(key=="win")return session.CommandPending("win")?"正在切换 Windows 软件锁":state switch{true=>"软件锁已开启 · 退出程序解除",false=>"软件锁已关闭",_=>"软件锁状态未知"};
        if(Data.Device?.Declared==true)
        {
            if(key=="camera")return state.HasValue?state.Value?"Windows 相机已启用":"Windows 相机已禁用":"Windows设备状态未知";
            if(key=="touchpad")return state.HasValue?state.Value?"Windows已开启 · 固件未回读":"Windows已关闭 · 固件未回读":"触摸板状态暂不可用";
            if(key=="fn"&&!state.HasValue)return Data.Device.CanSendFnLock?"可发送 Fn 锁命令 · 固件状态未知":"Fn 锁状态暂不可用";
        }
        if(!state.HasValue)return "状态未知";
        return key switch
        {
            "fn"=>state.Value?"Fn Lock 已开启":"Fn Lock 已关闭","mic"=>state.Value?"收音已开启":"已静音",
            "boost"=>state.Value?"强冷已开启":"自动温控","awake"=>state.Value?"保持唤醒":"随系统休眠",
            _=>state.Value?"已开启":"已关闭"
        };
    }
    [DllImport("user32.dll",EntryPoint="GetParent")]private static extern nint GetParentForTooltip(nint child);
}
