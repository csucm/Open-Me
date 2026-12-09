using System.Runtime.InteropServices;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private void OpenLightingMenu(nint owner,string key)
    {
        if(!session.Available(key)||lightingMenu!=null)return;
        HideTooltips();
        try
        {
            lightingMenu=new(this,owner,key,LightingChoices(key),LightingChoice(key));lightingMenu.Open();
        }
        catch(Exception error){lightingMenu?.Finish();MiniSession.RecordFailure("mini.menu.open",error);}
    }
    private MenuSurface? lightingMenu;
    private static string[] LightingChoices(string key)=>key=="rgb-effect"?["静态单色","彩虹循环","关闭背光"]:MiniSession.ColorPresets.Select(p=>p.Name).ToArray();
    private int LightingChoice(string key)
    {
        if(session.Keyboard?.ConfirmedRgb==null||session.DisplayedRgb is not{} rgb)return -1;
        return key=="rgb-effect"?rgb.Level==0?2:rgb.Rainbow?1:0:Array.FindIndex(MiniSession.ColorPresets,p=>p.Rgb==rgb.Rgb);
    }
    private void ChooseLighting(string key,int index)
    {
        if(!session.Available(key)||index<0||index>=LightingChoices(key).Length||index==LightingChoice(key))return;
        var rgb=session.DisplayedRgb??new OpenRevo.ResidentProtocol.PanelSetKeyboardRgb(0x12c7bf,3,true);
        if(key=="rgb-effect")session.QueueRgb(new PanelSetKeyboardRgb(rgb.Rgb, index==2?0:rgb.Level>0?rgb.Level:session.LastKeyboardLevel, index==1), modeChange:true);
        else session.QueueRgb(new PanelSetKeyboardRgb(MiniSession.ColorPresets[index].Rgb, rgb.Level>0?rgb.Level:session.LastKeyboardLevel, false));
    }
    private bool StepLighting(nint child,nuint key)
    {
        if(key is not (38 or 40))return false;
        var button=buttons.Values.FirstOrDefault(b=>b.Hwnd==child);
        if(button.Key is not ("rgb-effect" or "rgb-color"))return false;
        if(session.Available(button.Key))ChooseLighting(button.Key,Math.Clamp(LightingChoice(button.Key)+(key==40?1:-1),0,LightingChoices(button.Key).Length-1));
        return true;
    }
    [DllImport("user32.dll")]private static extern bool GetWindowRect(nint window,out Rect rect);
}
