using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

internal sealed unsafe partial class MiniWindow
{
    // IAccPropServices' fixed SDK vtable, without runtime COM marshalling or
    // reflection. Names and units augment the native keyboard/range provider.
    private nint accessibility;
    private bool uninitializeCom;
    private static readonly Guid AccessibleName=new("608d3df8-8128-4aa7-a428-f55e49267291");
    private static readonly Guid AccessibleValue=new("123fe443-211a-4615-9527-c45a7e93717a");
    private static readonly Guid AccessibleDescription=new("4d48dfe4-bd3f-491f-a648-492d6f20c588");
    private void InitializeAccessibility()
    {
        int initialized=CoInitializeEx(0,2);uninitializeCom=initialized is 0 or 1;
        Guid cls=new("b5f8350b-0548-48b1-a6ee-88bd00b4a5e7"),iid=new("6e26e776-04f0-495d-80e4-3330352e3169");
        int result=CoCreateInstance(ref cls,0,1,ref iid,out accessibility);
        if(result<0){accessibility=0;MiniSession.RecordFailure("mini.accessibility",Marshal.GetExceptionForHR(result)??new IOException("Accessibility annotation unavailable."));}
    }
    private void AccessibleText(nint child,Guid property,string text)
    {
        if(accessibility==0)return;
        var table=*(nint**)accessibility;
        fixed(char* value=text)
        {
            int result=((delegate* unmanaged[Stdcall]<nint,nint,uint,uint,Guid,char*,int>)table[7])
                (accessibility,child,0xfffffffc,0,property,value);
            if(result<0)MiniSession.RecordFailure("mini.accessibility.text",Marshal.GetExceptionForHR(result)??new IOException("Accessibility annotation failed."));
        }
    }
    private void ClearAccessibility(nint child)
    {
        if(accessibility==0)return;
        Guid* properties=stackalloc Guid[]{AccessibleName,AccessibleValue,AccessibleDescription};
        var table=*(nint**)accessibility;
        ((delegate* unmanaged[Stdcall]<nint,nint,uint,uint,Guid*,int,int>)table[9])(accessibility,child,0xfffffffc,0,properties,3);
    }
    private void DisposeAccessibility()
    {
        if(accessibility!=0)
        {
            foreach(var child in sliders.Keys)ClearAccessibility(child);
            var table=*(nint**)accessibility;((delegate* unmanaged[Stdcall]<nint,uint>)table[2])(accessibility);accessibility=0;
        }
        if(uninitializeCom){CoUninitialize();uninitializeCom=false;}
    }
    [DllImport("ole32.dll")]private static extern int CoInitializeEx(nint reserved,uint model);
    [DllImport("ole32.dll")]private static extern void CoUninitialize();
    [DllImport("ole32.dll")]private static extern int CoCreateInstance(ref Guid cls,nint outer,uint context,ref Guid iid,out nint instance);
}
