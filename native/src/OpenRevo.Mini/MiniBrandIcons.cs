using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    private nint brandLargeIcon;
    private int brandSmallSize,brandLargeSize;
    private void RefreshBrandIcons()
    {
        int smallSize=Math.Max(16,Px(16)),largeSize=Math.Max(32,Px(32));
        if(brandIcon!=0&&brandSmallSize==smallSize&&brandLargeSize==largeSize)return;
        nint instance=GetModuleHandleW(null);
        nint small=LoadBrandImage(instance,32512,1,smallSize,smallSize,0);
        int smallError=small==0?Marshal.GetLastWin32Error():0;
        nint large=LoadBrandImage(instance,32512,1,largeSize,largeSize,0);
        int largeError=large==0?Marshal.GetLastWin32Error():0;
        if(small==0||large==0)
        {
            if(small!=0)DestroyBrandIcon(small);
            if(large!=0)DestroyBrandIcon(large);
            MiniSession.RecordFailure("mini.brand.icon.load",new System.ComponentModel.Win32Exception(
                small==0?smallError:largeError,$"Cannot load Mini brand icons ({smallSize}/{largeSize}px; small error {smallError}, large error {largeError}); retaining previous icons."));
            return;
        }
        nint oldSmall=brandIcon,oldLarge=brandLargeIcon;
        brandIcon=small;brandLargeIcon=large;brandSmallSize=smallSize;brandLargeSize=largeSize;
        SendMessageW(window,0x80,0,small);SendMessageW(window,0x80,1,large);
        if(oldSmall!=0)DestroyBrandIcon(oldSmall);
        if(oldLarge!=0)DestroyBrandIcon(oldLarge);
    }
    private void DisposeBrandIcons()
    {
        if(brandIcon!=0)DestroyBrandIcon(brandIcon);
        if(brandLargeIcon!=0)DestroyBrandIcon(brandLargeIcon);
        brandIcon=brandLargeIcon=0;
    }
    [DllImport("user32.dll",EntryPoint="LoadImageW",SetLastError=true)]private static extern nint LoadBrandImage(nint instance,nint name,uint type,int width,int height,uint flags);
    [DllImport("user32.dll",EntryPoint="DestroyIcon")]private static extern bool DestroyBrandIcon(nint icon);
}
