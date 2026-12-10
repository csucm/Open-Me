using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

// Owns only this HWND tree and GDI/GDI+ resources. Repaint is invalidation driven.
internal sealed unsafe partial class MiniWindow
{
    private readonly MiniSession session;
    internal MiniWindow(MiniSession session) => this.session = session;
    private static MiniWindow? current;
    private nint window, font, smallFont, boldSmallFont, captionFont, badgeFont, cjkFont, cjkSmallFont, cjkBoldSmallFont, gdiplus;
    private double scale = 1;
    private bool dark, closing, closePending;
    private enum WindowPhase { Creating, ContentReady, Running, Stopping }
    private WindowPhase windowPhase;
    private System.Runtime.ExceptionServices.ExceptionDispatchInfo? callbackFailure;
    private bool deferButtonSyncDraw;
#if !VISUAL_BOUNDARY_CANDIDATE
    private PanelFrontendState? lastPresentation;
#endif
    private string layoutSignature = "";
    private string paletteSignature="",bodySignature="";
    private int? bodyBrightness;
    private int immersiveTheme=-1;
    private int? captionBackground,captionInk;
    private readonly Dictionary<nint,(string Text,bool Enabled,string Description)> buttonStates=[];
    private readonly Dictionary<int, (nint Hwnd, string Key, int? Value, string Name, string? Icon)> buttons = [];
    private readonly Dictionary<string, nint> images = [];
    private MiniImageSampler? imageSampler;
    private readonly List<(string Id, int Y)> cards = [];
    private int contentHeight;
    private int footerY;
    private double statusWidth;
    private const uint UpdateMessage = 0x8001;
    private int Px(double value) => (int)Math.Round(value * scale);
    // A transition owns one presentation of its content. Live snapshots and
    // read-only sensors can advance independently of that displayed frame.
    private sealed record MiniPaintView(PanelSnapshot Snapshot,int? Cpu,int? Gpu,int? Brightness,int? ConfirmedWhite,
        PanelKeyboardSnapshot? Keyboard,PanelSetKeyboardRgb? Rgb);
    private MiniPaintView? heldPaint;
    private MiniPaintView CaptureMiniPaint() => new(session.Snapshot,
        cards.Any(card=>card.Id=="performance")?session.CpuTemperature:null,
        cards.Any(card=>card.Id=="gpu")?session.GpuTemperature:null,
        session.DisplayedBrightness,session.MonochromeLevel,session.Keyboard,session.DisplayedRgb);
    private PanelSnapshot Data => heldPaint?.Snapshot??session.Snapshot;
    private PanelSetKeyboardRgb? ConfirmedPaintRgb => heldPaint is {} view?view.Keyboard?.ConfirmedRgb:session.Keyboard?.ConfirmedRgb;
    private static string Name(string key) => key switch
    {
        "performance" => "性能模式", "battery" => "电池健康", "gpu" => "显卡模式",
        "refresh" => "屏幕刷新率", "brightness" => "屏幕亮度", "keyboard" => "键盘背光",
        "touchpad" => "触摸板", "win" => "Win 键锁", "fn" => "F1–F12", "camera" => "相机",
        "mic" => "麦克风", "osd" => "OSD 提示", "boost" => "一键强冷", "awake" => "防休眠", "screen" => "关闭屏幕", _ => key
    };
    private static string Icon(string key) => key switch { "win" => "win-lock", "fn" => "fn-lock", "boost" => "fan", "refresh" or "screen" => "display", _ => key };

    internal int Run()
    {
        current = this;
        try
        {
        var startup = new GdiStartup { Version = 1 };
        Check(GdiplusStartup(out gdiplus, ref startup, 0), "GDI+ startup");
        InitializeAccessibility();
        var wc = new WindowClass
        {
            Procedure = (nint)(delegate* unmanaged[Stdcall]<nint, uint, nuint, nint, nint>)&WindowProc,
            Instance = GetModuleHandleW(null), Cursor = LoadCursorW(0, 32512),
            Icon = LoadIconW(GetModuleHandleW(null), 32512), Name = "OpenRevo.IsolatedMini"
        };
        if (RegisterClassW(ref wc) == 0) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        window = CreateWindowExW(0x10000, wc.Name, session.Online ? "Open Revo · Mini" : "Open-Revo · Mini · 离线替身", 0x02CB0000,
            0, 0, 400, 500, 0, 0, wc.Instance, 0);
        if (window == 0) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        SetFocusCuesHidden(true);
        CreateViewport(wc);
        session.Changed += OnChanged;
#if !VISUAL_BOUNDARY_CANDIDATE
        session.PrepareYield=RequestHandoffCapture;
#endif
        Layout();
        callbackFailure?.Throw();
        windowPhase=WindowPhase.ContentReady;
#if VISUAL_BOUNDARY_CANDIDATE
        InitializeVisualWindow();
#else
        if (session.Online) { int cloak = 1; DwmSetWindowAttribute(window, 13, ref cloak, 4); }
#endif
        windowPhase=WindowPhase.Running;
#if VISUAL_BOUNDARY_CANDIDATE
        if(session.Online)visualOwn!.PrepareContentSurface();
        else ShowWindow(window,5);
#else
        ShowWindow(window, session.Online ? 4 : 5);
#endif
        session.Start();
        callbackFailure?.Throw();
            while (true)
            {
                int result = GetMessageW(out var msg, 0, 0, 0);
                callbackFailure?.Throw();
                if (result == 0) return 0;
                if (result == -1) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
                UpdateFocusCues(msg.Id,msg.WParam);
                // IsDialogMessage consumes arrow keys for dialog-group focus
                // navigation before the BUTTON subclass sees WM_KEYDOWN.
                if(msg.Id==0x100&&lightingMenu==null&&StepLighting(msg.Window,msg.WParam))continue;
                if(msg.Id==0x100&&msg.WParam==13)
                {
                    int buttonId=buttons.FirstOrDefault(b=>b.Value.Hwnd==msg.Window).Key;
                    if(buttonId!=0)
                    {
                        if(IsWindowEnabled(msg.Window))PostMessageW(window,0x111,(nuint)buttonId,msg.Window);
                        continue;
                    }
                }
                if(lightingMenu is {Window:not 0} menu&&(menu.Key(msg)||IsDialogMessageW(menu.Window,ref msg)))continue;
                if(dialogSurface is {Window:not 0} dialog&&
                    (dialog.Key(msg.Id,msg.WParam)||IsDialogMessageW(dialog.Window,ref msg)))continue;
                if (!IsDialogMessageW(window, ref msg)) { TranslateMessage(ref msg); DispatchMessageW(ref msg); }
                callbackFailure?.Throw();
            }
        }
        finally
        {
            windowPhase=WindowPhase.Stopping;
            closing=true;
            try
            {
                session.Changed -= OnChanged;
                try
                {
                    lightingMenu?.Finish(false,false);
                    dialogSurface?.Finish();
                }
                finally
                {
#if VISUAL_BOUNDARY_CANDIDATE
                    try { DisposeVisualWindow(); }
#else
                    try { session.PrepareYield=null;DisposeHandoff(); }
#endif
                    finally { if(window!=0&&IsWindow(window))DestroyWindow(window); }
                }
            }
            finally
            {
                DisposeAccessibility();
                foreach (var image in images.Values) GdipDisposeImage(image);
                imageSampler?.Dispose();
                DisposeBrandIcons();
                DisposeButtonBuffer();DisposeTooltips();
                if (font != 0) DeleteObject(font);
                if (smallFont != 0) DeleteObject(smallFont);
                if (boldSmallFont != 0) DeleteObject(boldSmallFont);
                foreach(nint ownedFont in new[]{captionFont,badgeFont,cjkFont,cjkSmallFont,cjkBoldSmallFont})if(ownedFont!=0)DeleteObject(ownedFont);
                if(gdiplus!=0)GdiplusShutdown(gdiplus);
                current = null;
            }
        }
    }

    private void SetFocusCuesHidden(bool hide)
    {
        if(window==0||(((uint)SendMessageW(window,0x0129,0,0)&1)!=0)==hide)return;
        SendMessageW(window,0x0127,(nuint)((hide?1:2)|(1<<16)),0);
        nint focused=GetFocus();
        if(focused!=0)InvalidateRect(focused,0,false);
    }

    private void UpdateFocusCues(uint message,nuint key)
    {
        if(message is 0x0201 or 0x0204 or 0x0207 or 0x00A1)SetFocusCuesHidden(true);
        else if(message==0x0100&&(key is 9 or 13 or 32 or (>=33 and <=40)))SetFocusCuesHidden(false);
    }

    private void OnChanged()
    {
        if (!closing) PostMessageW(window, UpdateMessage, 0, 0);
    }

    private void Layout()
    {
#if VISUAL_BOUNDARY_CANDIDATE
        // Do not tear down child HWNDs or invoke FitViewport/SetWindowPos mid-transition;
        // FlushDeferredMiniVisualWork() replays the layout immediately after Playing settles.
        if(visualWindow?.Playing==true||heldPaint!=null)
        {visualLayoutPending=true;return;}
        // Keep actual captured controls through same-lease content/theme refresh.
        // Rebuild once their real gesture settles, never via a stale HWND callback.
        if(editingSliders.Count>0&&session.Online&&session.VisualClient.Visual.InputReady)
        {sliderLayoutPending=true;return;}
#endif
        sliderLayoutPending=false;
        foreach(var handle in editingSliders.ToArray())CommitSliderEdit(handle);
        lightingMenu?.Finish(false,false);
        DisposeTooltips();
        scale = GetDpiForWindow(window) / 96d;
        RefreshBrandIcons();
        if (font != 0) DeleteObject(font);
        if (smallFont != 0) DeleteObject(smallFont);
        if (boldSmallFont != 0) DeleteObject(boldSmallFont);
        foreach(nint ownedFont in new[]{captionFont,badgeFont,cjkFont,cjkSmallFont,cjkBoldSmallFont})if(ownedFont!=0)DeleteObject(ownedFont);
        font = CreateFontW(-Px(14), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, "Segoe UI");
        smallFont = CreateFontW(-Px(12), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, "Segoe UI");
        boldSmallFont = CreateFontW(-Px(12), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, "Segoe UI");
        captionFont=CreateFontW(-Px(14),0,0,0,600,0,0,0,1,0,0,5,0,"Segoe UI");
        badgeFont=CreateFontW(-Px(8),0,0,0,600,0,0,0,1,0,0,5,0,"Segoe UI");
        cjkFont=CreateFontW(-Px(14),0,0,0,400,0,0,0,1,0,0,5,0,"Microsoft YaHei");
        cjkSmallFont=CreateFontW(-Px(12),0,0,0,400,0,0,0,1,0,0,5,0,"Microsoft YaHei");
        cjkBoldSmallFont=CreateFontW(-Px(12),0,0,0,700,0,0,0,1,0,0,5,0,"Microsoft YaHei");
        var focused = CaptureControlFocus(GetFocus());
        var pendingFocus = CaptureControlFocus(dialogRestoreFocus);
        foreach (var button in buttons.Values) DestroyWindow(button.Hwnd);
        foreach (var slider in sliders.Keys){ClearAccessibility(slider);DestroyWindow(slider);}
        sliders.Clear();
        sliderStates.Clear();buttonStates.Clear();paletteSignature=bodySignature="";
        editingSliders.Clear();
        buttons.Clear(); cards.Clear();
        contentControls.Clear();
        int id = 100, y = 36;
        foreach (string key in Data.Layouts.Mini.Top)
        {
            if (!session.Supported(key)) continue;
            cards.Add((key, y));
            BuildCardControls(key,y,ref id);
            y += CardHeight(key)+6;
        }
        int slot = 0;
        foreach (string? key in Data.Layouts.Mini.Quick)
        {
            if (key != null && session.Supported(key)) AddButton(id++, key, null, Name(key), Icon(key),
                12+(int)Math.Round(slot*((LayoutWidth-24-20)/6+4)),y,(int)Math.Round((LayoutWidth-24-20)/6),50);
            slot++; // Empty/unsupported cells retain their saved positions.
        }
        footerY=y+68;
        contentHeight=footerY+28+(session.Online?0:42);
        statusWidth=MeasureTextPixels(Data.Active?"● 已接管":"● 未接管",smallFont,cjkSmallFont)/scale+14;
        AddButton(id++,"settings",null,Data.Active?"● 已接管":"● 未接管",null,LayoutWidth-12-statusWidth,footerY,statusWidth,22);
        AddButton(id++, "theme", null, "切换明暗主题", "brightness", 222, 0, 40, 32);
        layoutSignature=ControlLayoutSignature();
        dialogRestoreFocus=ResolveControlFocus(pendingFocus);
        FitViewport();
        nint restored=ResolveControlFocus(focused);
        if(dialogSurface==null&&restored!=0)SetFocus(restored);
        Sync();
        InitializeTooltips();
    }

    private void AddButton(int id, string key, int? value, string name, string? icon, double x, double y, double width, double height)
    {
        bool caption = key == "theme";
        nint child = CreateWindowExW(0, "BUTTON", name, caption?0x5401000Bu:0x5001000Bu, Px(x), Px(y)-(caption?0:Px(32)), Px(width), Px(height), caption?window:viewport, id, GetModuleHandleW(null), 0);
        if (child == 0) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        buttons.Add(id, (child, key, value, name, icon));
        AttachButtonInput(child);
        if(!caption)contentControls.Add(child,new(Px(x),Px(y-32),Px(x+width),Px(y-32+height)));
    }

    private bool Selected(string key, int? value) => value.HasValue ? key switch
    {
        "performance"=>Data.Mode==value,"battery"=>Data.BatteryLimit==value,"gpu"=>Data.Gpu.FirmwareMode==value,
        "refresh"=>Data.Display.Hertz==value,_=>false
    } : key=="low-refresh"&&Data.LowRefreshOnBattery;

    private void Sync()
    {
        if(heldPaint!=null)return;
        if(layoutSignature!=ControlLayoutSignature()){Layout();return;}
        dark = Data.Preferences.Theme == 2 || Data.Preferences.Theme == 0 && SystemDark();
        int immersive = dark ? 1 : 0;
        if(immersiveTheme!=immersive){DwmSetWindowAttribute(window,20,ref immersive,sizeof(int));immersiveTheme=immersive;}
        int nativeBackground=(int)Color("background"),nativeInk=(int)Color("text");
        if(captionBackground!=nativeBackground){DwmSetWindowAttribute(window,35,ref nativeBackground,sizeof(int));captionBackground=nativeBackground;}
        if(captionInk!=nativeInk){DwmSetWindowAttribute(window,36,ref nativeInk,sizeof(int));captionInk=nativeInk;}
        string palette=dark+"|"+string.Join('|',Data.Theme?.Colors.Select(c=>$"{c.Surface}:{c.Mode}:{c.Token}:{c.Value}")??[]);
        bool paletteChanged=palette!=paletteSignature;paletteSignature=palette;
        if(paletteChanged)dialogSurface?.RefreshPalette();
        dialogSurface?.RefreshActions();
        deferButtonSyncDraw=true;
        try
        {
            foreach (var button in buttons.Values)
            {
                bool enabled = session.VisualAvailable(button.Key,button.Value);
                bool displayOnly=button.Key=="rgb-color"&&ConfirmedPaintRgb is {Rainbow:true,Level:>0};
                string state = button.Value.HasValue ? (Selected(button.Key, button.Value) ? " · 已选中" : "") :
                    button.Key == "low-refresh" ? (Data.LowRefreshOnBattery?" · 已开启":" · 已关闭") :
                    button.Key is "screen" or "expand" or "theme" or "tuning" or "lighting-more" or "rgb-effect" or "rgb-color" or "settings" ? "" :
                    session.State(button.Key) switch { true => " · 已开启", false => " · 已关闭", _ => " · 状态未知" };
                string name=button.Key=="theme"?(dark?"切换浅色模式":"切换深色模式"):ButtonLabel(button.Key,button.Name);
                string text=name+state+(enabled||displayOnly?"":" · 暂不可用"),description=button.Key=="settings"?session.Status:"";
                enabled&=!displayOnly;
                bool known=buttonStates.TryGetValue(button.Hwnd,out var previous);
                if(!known||previous.Text!=text)SetWindowTextW(button.Hwnd,text);
                if(!known||previous.Description!=description)AccessibleText(button.Hwnd,AccessibleDescription,description);
                if(!known||previous.Enabled!=enabled)EnableWindow(button.Hwnd,enabled);
                if(!known||previous.Text!=text||previous.Enabled!=enabled||paletteChanged)
                {
                    InvalidateRect(button.Hwnd,0,false);
                    if(button.Key=="performance"&&button.Value==4)
                        foreach(var tuning in buttons.Values.Where(b=>b.Key=="tuning"))InvalidateRect(tuning.Hwnd,0,false);
                }
                buttonStates[button.Hwnd]=(text,enabled,description);
            }
        }
        finally{deferButtonSyncDraw=false;}
        SyncSliders(paletteChanged);
        lightingMenu?.Refresh(paletteChanged);
        RefreshTooltips();
        if(paletteChanged)InvalidateRect(window,0,false);
        string body=$"{Data.Mode}|{Data.BatteryLimit}|{Data.Gpu.FirmwareMode}|{Data.Gpu.Fresh}|{Data.Gpu.RestartPending}|{Data.Device?.IntegratedOnly}|{Data.Display.Hertz}|{Data.Display.Panel}|{session.Keyboard?.Kind}|{session.Keyboard?.Name}|{session.Keyboard?.ConfirmedRgb}|{session.DisplayedRgb}|{session.MonochromeLevel}|{session.CpuTemperature}|{session.GpuTemperature}|{Data.Details?.Ec?.CpuFan}|{Data.Details?.Ec?.GpuFan}|{Data.Device?.Board}|{session.Online}|{(session.Online?"":session.Status)}";
        SettleAutoHide();
        if(paletteChanged||body!=bodySignature)InvalidateRect(viewport,0,false);
        else if(bodyBrightness!=session.DisplayedBrightness)InvalidateSliderHeading("brightness");
        bodySignature=body;bodyBrightness=session.DisplayedBrightness;
    }

    private void InvalidateSliderHeading(string sliderKey)
    {
        string cardKey=sliderKey=="brightness"?"brightness":"keyboard";
        foreach(var (key,y) in cards)
            if(key==cardKey)
            {
                int right=cardKey=="brightness"?174:(int)Math.Round(LayoutWidth)-20;
                var heading=new Rect(Px(50)-scrollX,Px(y+8)-Px(32)-scrollY,Px(right)-scrollX,Px(y+32)-Px(32)-scrollY);
                InvalidateRect(viewport,(nint)(&heading),false);
                break;
            }
    }

    private uint Color(string token,string surface="mini")
    {
        string? value = Data.Theme?.Colors.LastOrDefault(c => c.Surface == surface && c.Mode == (dark ? "dark" : "light") && c.Token == token)?.Value;
        value ??= (token, dark) switch
        {
            ("background", false) => "ECEEF2", ("background", true) => "171B24",
            ("surface", false) => "F8F9FB", ("surface", true) => "252B37",
            ("border", false) => "DCDFE4", ("border", true) => "3D4451",
            ("text", false) => "242B38", ("text", true) => "EEF1F8",
            ("muted", false) => "5F697A", ("muted", true) => "ACB6C8",
            ("tint", false) => "DFE6F5", ("tint", true) => "333D51",
            ("subtle", false) => "E8ECF2", ("subtle", true) => "343C4B",
            ("accent", false) => "3468CE", ("accent", true) => "92B9FF", _ => "000000"
        };
        if (value.Length != 6 || !uint.TryParse(value, System.Globalization.NumberStyles.HexNumber, null, out uint rgb)) throw new InvalidDataException("无效主题颜色。");
        return RgbColorRef(rgb);
    }
    private static uint RgbColorRef(uint rgb)=>(rgb&0xff)<<16|rgb&0xff00|rgb>>16;

    private uint HoverColor(string surface="mini")=>Data.Theme?.Colors.Any(c=>c.Surface==surface&&c.Mode==(dark?"dark":"light"))==true?Color("subtle",surface):dark?0x43342cu:0xf8f0ecu;
    private int? ConfirmedWhiteLevel(PanelKeyboardSnapshot keyboard)
    {
        int? white = heldPaint is { } view ? view.ConfirmedWhite : session.MonochromeLevel;
        if (white is int observed && keyboard.MonochromeLevels.Length > 0 && !keyboard.MonochromeLevels.Contains(observed))
            return null;
        return white;
    }

    private string KeyboardBrightnessText(PanelKeyboardSnapshot? keyboard)
    {
        if (keyboard?.Kind == "White")
        {
            int? white = ConfirmedWhiteLevel(keyboard);
            return white switch { null => "状态未知", 0 => "关闭", _ => $"{white} 档" };
        }
        if (PointerSliderValue("rgb") is int preview) return $"{preview} / 4";
        if (keyboard?.ConfirmedRgb is not { } confirmed) return "状态未知";
        int level = (heldPaint is { } paint ? paint.Rgb : session.DisplayedRgb)?.Level ?? confirmed.Level;
        return level == 0 ? "关闭" : $"{level} / 4";
    }

    private static string? KeyboardCapabilityText(PanelKeyboardSnapshot? keyboard) => keyboard?.Kind switch
    {
        "White" => "白光",
        "SingleZone" => "单区 RGB",
        "4Zone" => "四区 RGB",
        "PerKey" => "逐键 RGB",
        _ => keyboard?.Name
    };

    private void PaintBody(nint dc)
    {
        var view=heldPaint;
        var keyboard=view is null?session.Keyboard:view.Keyboard;
        GetClientRect(viewport, out var bounds);
        nint target=dc;dc=bodySurface.Begin(target,bounds,out int surfaceSaved);
        bool Visible(Rect area)
        {
            var pixels=new Rect(Px(area.Left)-scrollX-1,Px(area.Top)-Px(32)-scrollY-1,
                Px(area.Right)-scrollX+1,Px(area.Bottom)-Px(32)-scrollY+1);
            return RectVisible(target,ref pixels);
        }
        try
        {
        Fill(dc, bounds, Color("background"));
        int saved=SaveDC(dc);SetViewportOrgEx(dc,-scrollX,-Px(32)-scrollY,0);
        foreach (var (key, y) in cards)
        {
            var card=new Rect(12,y,(int)Math.Round(LayoutWidth)-12,y+CardHeight(key));
            if(!Visible(card))continue;
            Box(dc,card,Color("surface"),Color("border"));
            if(Visible(new(20,y+8,44,y+32)))Picture(dc,Icon(key),true,20,y+8,24);
            string title = key switch
            {
                "performance" => "性能模式：" + (Data.Mode switch { 1 => "办公", 2 => "均衡", 3 => "狂暴", 4 => "自定义", _ => "—" }),
                "battery" => "电池健康",
                "gpu" => "显卡模式：" + (Data.Device?.IntegratedOnly==true?"集成显卡":!Data.Gpu.Fresh?"待读取":Data.Gpu.RestartPending?"待重启":GpuName(Data.Gpu.FirmwareMode)),
                "refresh" => "屏幕刷新率：" + (Data.Display.Hertz?.ToString() ?? "—") + " Hz",
                "brightness" => "屏幕亮度：" + ((PointerSliderValue("brightness")??(view is null?session.DisplayedBrightness:view.Brightness))?.ToString() ?? "—") + "%",
                "keyboard" => "键盘背光：" + KeyboardBrightnessText(keyboard),
                _ => Name(key)
            };
            Text(dc, title, 50, y + 8, key switch { "brightness" => 124, "performance" or "gpu" => 158, "keyboard" => 148, _ => InnerWidth-30 }, 24, Color("text"),true,bold:true);
            string? meta=key switch
            {
                "performance"=>"CPU "+((view is null?session.CpuTemperature:view.Cpu)?.ToString()??"—")+"°C · fans "+(Data.Details?.Ec?.CpuFan?.ToString()??"—")+" RPM",
                "gpu" when Data.Device?.IntegratedOnly!=true=>"GPU "+((view is null?session.GpuTemperature:view.Gpu)?.ToString()??"—")+"°C · fans "+(Data.Details?.Ec?.GpuFan?.ToString()??"—")+" RPM",
                "battery"=>Data.BatteryLimit is int limit?$"上限 {limit}%":"上限 —",
                "refresh"=>string.IsNullOrWhiteSpace(Data.Display.Panel)?"内置屏待识别":Data.Display.Panel,
                "keyboard"=>KeyboardCapabilityText(keyboard),
                _=>null
            };
            if(meta!=null)Text(dc,meta,198,y+8,(int)Math.Round(LayoutWidth)-218,24,Color("muted"),true,right:true);
            if(key=="gpu"&&Data.Device?.IntegratedOnly==true)
                Text(dc,"此机型不支持三模切换",24,y+37,350,24,Color("muted"),true);
        }
        if(Visible(new(12,footerY,(int)Math.Round(LayoutWidth)-12,footerY+22)))
            Text(dc,Data.Device?.Board??"机型待读取",12,footerY,LayoutWidth-24-statusWidth-16,22,Color("muted"),true);
        if(!session.Online&&Visible(new(12,footerY+24,(int)Math.Round(LayoutWidth)-12,footerY+60)))
            Text(dc,session.Status,12,footerY+24,(int)Math.Round(LayoutWidth)-24,36,Color("muted"),true);
        RestoreDC(dc,saved);
        }
        finally{bodySurface.Present(target,bounds,0,false,surfaceSaved);}
    }

    [DllImport("gdi32.dll")]private static extern bool RectVisible(nint dc,ref Rect bounds);

    private void PaintButtonContents(DrawItem item,bool enabled,uint backdrop,bool forDialogBackdrop=false)
    {
        if (!buttons.TryGetValue((int)item.ControlId, out var button)) return;
        bool selected = Selected(button.Key, button.Value);
        bool caption = button.Key == "theme";
        bool pressed = (item.State & 0x0001) != 0; // ODS_SELECTED
        bool hot=!forDialogBackdrop&&heldPaint==null&&enabled&&(hoveredButton==item.Window||pressed||button.Key=="performance"&&button.Value==4&&TuningHovered());
        bool focused=!forDialogBackdrop&&heldPaint==null&&(item.State&0x10)!=0&&(item.State&0x200)==0;
        Fill(item.Dc, item.Bounds, backdrop);
        if(caption)
        {
            uint captionFill = hot ? Color("subtle") : backdrop;
            if(hot)Fill(item.Dc,item.Bounds,captionFill);
            if(focused){var focus=item.Bounds;InflateRect(ref focus,-Px(2),-Px(2));NativeBox(item.Dc,focus,captionFill,Color("accent"),5);}
        }
        else if(button.Key!="tuning")NativeBox(item.Dc,item.Bounds,hot?HoverColor():Color(selected?"tint":"surface"),Color(selected||focused?"accent":"border"),button.Key=="settings"?5:9);
        else if(focused)NativeBox(item.Dc,item.Bounds,backdrop,Color("accent"),5);
        uint ink = Color(button.Key=="settings"?"muted":selected?"accent":"text");
        double x=item.Bounds.Left/scale,y=item.Bounds.Top/scale,width=(item.Bounds.Right-item.Bounds.Left)/scale,height=(item.Bounds.Bottom-item.Bounds.Top)/scale;
        if(button.Key is "theme" or "tuning")
        {
            int size=button.Key=="tuning"?16:18;
            Picture(item.Dc,button.Key=="theme"?(dark?"utility-theme-sun":"utility-moon"):button.Icon!,true,x+(width-size)/2,y+(height-size)/2,size);
            return;
        }
        if(button.Key is "rgb-effect" or "rgb-color")
        {
            var rgb=ConfirmedPaintRgb;
            if(button.Key=="rgb-color"&&rgb is {Level:>0,Rainbow:true})
            {
                ReadOnlySpan<uint> colors=[0xf5436a,0xe19615,0x189e70,0x586de4];
                const string rainbow="彩虹循环";
                for(int i=0;i<rainbow.Length;i++)
                    Text(item.Dc,rainbow[i].ToString(),x+(width-56)/2+i*14,y+4,14,height-8,RgbColorRef(colors[i]),true,true);
                return;
            }
            uint? swatch = button.Key == "rgb-color" && rgb is {} color
                ? color.Level == 0 ? 0u : color.Rgb
                : null;
            if(swatch is uint fill)
            {
                int left=item.Bounds.Left+Px(7),top=item.Bounds.Top+(item.Bounds.Bottom-item.Bounds.Top-Px(13))/2;
                NativeBox(item.Dc,new(left,top,left+Px(13),top+Px(13)),RgbColorRef(fill),Color("border"),3);
            }
            Text(item.Dc,ButtonLabel(button.Key,button.Name),x+(swatch.HasValue?25:7),y+4,Math.Max(1,width-(swatch.HasValue?48:38)),height-8,ink);
            Picture(item.Dc,"utility-chevron",true,x+width-21,y+(height-14)/2,14);return;
        }
        if(button.Key=="lighting-more")
        {
            double label=MeasureTextPixels("更多",smallFont,cjkSmallFont)/scale,left=x+(width-23-label)/2;
            Picture(item.Dc,"lighting",true,left,y+(height-18)/2,18);Text(item.Dc,"更多",left+23,y+(height-18)/2,label,18,ink,true);return;
        }
        if (button.Icon != null)
        {
            bool mode=button.Key is "performance" or "gpu",on=button.Value.HasValue?selected:button.Key=="screen"||MiniSession.State(button.Key,Data)==true;
            int size=mode?28:24;
            Picture(item.Dc, button.Icon, on, x+(width-size)/2,y+(mode?4.5:3),size);
            string label=button.Key switch{"win"=>"Win键锁","osd"=>"OSD提示",_=>button.Name};
            Text(item.Dc,label,x+2,y+(mode?36.5:29),width-4,mode?15:18,ink,true,true);
        }
        else Text(item.Dc,ButtonLabel(button.Key,button.Name),x+2,y+2,width-4,height-4,ink,button.Key is not ("refresh" or "low-refresh"),true);
    }

    private void Picture(nint dc, string id, bool on, double x, double y, double size)
    {
        string file = Path.Combine(AppContext.BaseDirectory, "Assets", "Approved", id == "expand"||id.StartsWith("utility-",StringComparison.Ordinal)
            ? (id=="expand"?"utility-expand":id) + (dark ? "-dark" : "-light") + ".png"
            : id + (dark ? "-dark" : "-light") + "-compact" + (on ? "" : "-off") + ".png");
        PictureFile(dc,file,x,y,size);
    }
    private void PictureFile(nint dc,string file,double x,double y,double size)
    {
        if (!images.TryGetValue(file, out nint bitmap))
        {
            Check(GdipLoadImageFromFile(file, out bitmap), "原图标加载：" + Path.GetFileName(file));
            images.Add(file, bitmap);
        }
        int saved=SaveDC(dc);nint graphics=0;
        try
        {
            Check(GdipCreateFromHDC(dc, out graphics), "GDI+ context");
            (imageSampler??=new()).Draw(graphics,bitmap,Px(x),Px(y),Px(size),Px(size));
        }
        finally { if(graphics!=0)GdipDeleteGraphics(graphics); RestoreDC(dc,saved); }
    }

    private void Text(nint dc, string value, double x, double y, double width, double height, uint color, bool small = false, bool center = false,bool bold=false,bool right=false)
    {
        SetBkMode(dc, 1); SetTextColor(dc, color);
        var rect = new Rect(Px(x), Px(y), Px(x + width), Px(y + height));
        DrawTextRuns(dc,value,rect,small?bold?boldSmallFont:smallFont:bold?captionFont:font,small?bold?cjkBoldSmallFont:cjkSmallFont:cjkFont,center,right);
    }
    private void Box(nint dc, Rect dip, uint fill, uint line) => NativeBox(dc, new(Px(dip.Left), Px(dip.Top), Px(dip.Right), Px(dip.Bottom)), fill, line,12);
    private static void Fill(nint dc, Rect rect, uint color) { nint brush = CreateSolidBrush(color); FillRect(dc, ref rect, brush); DeleteObject(brush); }
    private static bool SystemDark()
    {
        uint size = 4, value = 1;
        return RegGetValueW(unchecked((nint)0x80000001), "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme", 0x10, 0, ref value, ref size) == 0 && value == 0;
    }
    internal static void ShowError(string message) => MessageBoxW(0, message, "Open Revo · Mini", 0x10);
    [DllImport("user32.dll")]private static extern bool IsWindow(nint hwnd);
    private static void Check(int result, string operation) { if (result != 0) throw new InvalidOperationException(operation + " / GDI+ " + result); }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvStdcall)])]
    private static nint WindowProc(nint hwnd, uint message, nuint wparam, nint lparam)
    {
        try
        {
            var self = current;
            if (self == null) return DefWindowProcW(hwnd, message, wparam, lparam);
            self.UpdateFocusCues(message,wparam);
            if(self.DismissLightingMenu(hwnd,message))return 0;
            if(self.HandleWindowChrome(hwnd,message,wparam,lparam,out var chrome))return chrome;
#if VISUAL_BOUNDARY_CANDIDATE
            if(self.HandleVisualWindowMessage(hwnd,message,wparam,lparam))return 0;
#else
            if(self.HandleHandoff(hwnd,message,wparam,lparam))return 0;
#endif
            if(self.HandleAutoHide(hwnd,message,wparam))return 0;
            switch (message)
            {
                case FinalRangeCommitMessage:
                    if(self.sliders.TryGetValue((nint)wparam,out var finalSlider)&&finalSlider.Generation==(long)lparam)
                        self.CommitSliderEdit((nint)wparam);
                    return 0;
                case MiniRangeProvider.SetMessage:
                    nint slider=(nint)wparam;
                    if(self.sliders.TryGetValue(slider,out var control)&&self.SliderEditable(control))
                    {SetFocus(slider);self.RevealFocusedControl(slider);SendMessageW(slider,0x405,1,lparam);self.SliderChanged(slider);}
                    return 0;
                case UpdateMessage:
                    self.closePending = self.session.Closing;
#if VISUAL_BOUNDARY_CANDIDATE
                    self.ObserveMiniResultContent();
#endif
                    if(self.layoutSignature!=self.ControlLayoutSignature())self.Layout();
                    self.RememberDialogFocus();
                    self.ApplyPresentation();
                    self.CheckRefreshDialog();
                    self.CheckNotice();
                    self.Sync();
                    self.RestoreDialogFocus();
                    if (self.session.ExitRequested&&self.outgoingPixels==null) { self.windowPhase = WindowPhase.Stopping; self.closing = true; DestroyWindow(self.window); }
                    return 0;
                case 0x0014: return 1; // Background painted once in WM_PAINT.
                case 0x000F:
                    nint dc = BeginPaint(hwnd, out var paint);
                    try { if (self.font != 0) { if(hwnd==self.viewport)self.PaintBody(dc);else self.PaintCaption(dc,clearSystemButtons:true); } }
                    finally { EndPaint(hwnd, ref paint); }
                    if(hwnd==self.window){UpdateWindow(self.viewport);_ = self.session.FrameReadyAsync();}
                    return 0;
                case 0x0318:
                    if(self.font!=0){if(hwnd==self.viewport)self.PaintBody((nint)wparam);else self.PaintCaption((nint)wparam);}return 0;
                case 0x002B: if(!self.deferButtonSyncDraw)self.DrawButton(Marshal.PtrToStructure<DrawItem>(lparam)); return 1;
                case 0x0111:
                    if (self.closePending) return 0;
                    if((wparam>>16)==6){self.RevealFocusedControl(lparam);return 0;}
                    if ((wparam >> 16) == 0 && self.buttons.TryGetValue((int)(wparam & 0xffff), out var button))
                    {
                        int? value = button.Value;
                        if(!self.session.Available(button.Key,value))return 0;
                        self.dialogRestoreFocus=button.Hwnd;
                        if(button.Key=="theme")value=self.session.NextThemeTarget(self.dark);
                        if(button.Key is "rgb-effect" or "rgb-color"){self.OpenLightingMenu(button.Hwnd,button.Key);return 0;}
                        if (button.Key == "fn" && self.session.State("fn") == null)
                        {
                            self.OpenFnDialog();return 0;
                        }
                        _ = self.session.InvokeAsync(button.Key, value);
                    }
                    return 0;
                case 0x02E0:
                    var suggested=Marshal.PtrToStructure<Rect>(lparam);
                    SetWindowPos(self.window,0,suggested.Left,suggested.Top,suggested.Right-suggested.Left,suggested.Bottom-suggested.Top,0x14);
                    self.ExtendCaptionFrame();
                    self.Layout();return 0;
                case 0x001A: self.Sync(); return 0;
                case 0x0114:
                    if((wparam&0xffff)==8)self.CommitSliderEdit(lparam);
                    else self.SliderChanged(lparam);
                    return 0;
                case 0x004E:
                    var header=Marshal.PtrToStructure<NotifyHeader>(lparam);
                    if(header.Code==-7)self.RevealFocusedControl(header.Window);
                    break;
                case 0x0010:
                    if (self.closePending) return 0;
                    if(self.lightingMenu is{} menu){menu.Finish();return 0;}
                    if(self.dialogSurface is {} notice){notice.Finish();return 0;}
                    self.CommitMiniSliderEdits();
                    self.closePending = true; self.Sync(); _ = self.session.RequestCloseAsync(); return 0;
                case 0x0002: PostQuitMessage(0); return 0;
            }
        }
        catch (Exception error)
        {
            // Exceptions cannot cross an unmanaged window procedure. Transfer
            // the first real failure to the owning message loop with its stack;
            // never block a reentrant geometry callback with a modal popup.
            if(current is {} owner&&owner.callbackFailure==null)
            {
                owner.callbackFailure=System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(error);
                MiniSession.RecordFailure($"mini.window message=0x{message:X} phase={owner.windowPhase}",error);
#if VISUAL_BOUNDARY_CANDIDATE
                if(owner.session.Online)owner.session.FailVisualConnection(error);
#endif
                PostQuitMessage(1);
            }
        }
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
}

