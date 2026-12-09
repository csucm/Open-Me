using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private bool HasCustom => Data.Device?.Declared != true || Data.Device.SupportsCustomTuning;
    private string ControlLayoutSignature() => string.Join(',',Data.Layouts.Mini.Top)+"/"+string.Join(',',Data.Layouts.Mini.Quick)+
        "/"+(session.Keyboard?.Kind=="White")+"/"+string.Join(',',session.Keyboard?.MonochromeLevels??[])+"/"+HasCustom+"/"+Data.Device?.IntegratedOnly+
        "/"+string.Join(',',Data.Display.Rates)+"/"+string.Join(',',Data.Layouts.Mini.Top.Concat(Data.Layouts.Mini.Quick.Where(key=>key!=null)!).Select(key=>session.Supported(key!)));
    private int CardHeight(string key) => key switch
    {
        "gpu" when Data.Device?.IntegratedOnly==true=>74,"performance" or "gpu"=>100,"refresh" or "battery"=>74,"brightness"=>68,
        "keyboard" when session.Keyboard?.Kind=="White"=>72,"keyboard"=>111,_=>52
    };
    private static string GpuName(int mode)=>mode switch{1=>"核显模式",2=>"混合输出",3=>"独显直连",_=>"待读取"};
    private void BuildCardControls(string key,int y,ref int id)
    {
        if(key=="gpu"&&Data.Device?.IntegratedOnly==true)return;
        if(key is "performance" or "gpu" or "battery")
        {
            var choices=key switch
            {
                "battery"=>new[]{("工作站",60),("平衡",80),("长效",100)},
                "gpu"=>new[]{(GpuName(1),1),(GpuName(2),2),(GpuName(3),3)},
                _=>HasCustom?new[]{("办公",1),("均衡",2),("狂暴",3),("自定义",4)}:new[]{("办公",1),("均衡",2),("狂暴",3)}
            };
            int width=(InnerWidth-(choices.Length-1)*6)/choices.Length;
            for(int i=0;i<choices.Length;i++)
                AddButton(id++,key,choices[i].Item2,choices[i].Item1,key switch
                {
                    "performance"=>new[]{"mode-office","mode-balanced","mode-performance","mode-custom"}[i],
                    "gpu"=>new[]{"gpu-integrated","gpu-hybrid","gpu-discrete"}[i],_=>null
                },20+i*(width+6),y+36,width,key=="battery"?30:56);
            if(key=="performance"&&HasCustom)AddButton(id++,"tuning",null,"编辑自定义预设","utility-settings",20+choices.Length*width+(choices.Length-1)*6-26,y+38,24,24);
        }
        else if(key=="refresh")
        {
            int width=(InnerWidth-12)/3;
            AddButton(id++,"low-refresh",null,"拔电低刷",null,20,y+36,width,30);
            int[] rates=Data.Display.Rates.Where(r=>r>1).Distinct().Order().ToArray();
            AddButton(id++,"refresh",rates.Length>0?rates[0]:0,rates.Length>0?rates[0]+" Hz":"最低刷新率",null,26+width,y+36,width,30);
            AddButton(id++,"refresh",rates.Length>0?rates[^1]:0,rates.Length>0?rates[^1]+" Hz":"最高刷新率",null,32+width*2,y+36,width,30);
        }
        else if(key=="brightness")
        {
            foreach(var (value,index) in new[]{25,60,100}.Select((n,i)=>(n,i)))
                AddButton(id++,"brightness",value,value switch{25=>"暗光25%",60=>"室内60%",_=>"户外100%"},null,20+InnerWidth-194+index*66,y+8,62,23);
            AddSlider("brightness","屏幕亮度",10,100,session.DisplayedBrightness??100,20,y+32,InnerWidth);
        }
        else if(key=="keyboard")
        {
            if(session.Keyboard?.Kind=="White")
            {
                int[] levels=session.Keyboard.MonochromeLevels;
                AddSlider("white","键盘背光亮度，最左侧关闭",0,Math.Max(1,levels.Length-1),
                    Math.Max(0,Array.IndexOf(levels,session.DisplayedMonochrome??-1)),20,y+36,InnerWidth);
            }
            else
            {
                int width=(InnerWidth-12)/3;
                AddButton(id++,"rgb-effect",null,"背光模式",null,20,y+36,width,35);
                AddButton(id++,"rgb-color",null,"背光颜色",null,26+width,y+36,width,35);
                AddButton(id++,"lighting-more",null,"更多","lighting",32+width*2,y+36,width,35);
                AddSlider("rgb","键盘背光亮度，最左侧关闭",0,4,session.DisplayedRgb?.Level??3,20,y+75,InnerWidth);
            }
        }
    }
    private string ButtonLabel(string key,string fallback)=>key switch
    {
        "settings"=>Data.Active?"● 已接管":"● 未接管",
        "rgb-effect"=>ConfirmedPaintRgb is not {} mode?"状态未知":mode.Level==0?"关闭背光":mode.Rainbow?"彩虹循环":"静态单色",
        "rgb-color"=>ConfirmedPaintRgb switch
        {
            null => "颜色待读取",
            { Level: 0 } => "#000000",
            { Rainbow: true } => "彩虹循环",
            var color => $"#{color.Rgb:X6}",
        },
        _=>fallback
    };
}
