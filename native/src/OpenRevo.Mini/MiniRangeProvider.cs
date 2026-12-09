using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace OpenRevo.Mini;

// A server-side range pattern layered over the standard HWND provider. It keeps
// native focus/navigation and exposes device units instead of trackbar percent.
internal sealed unsafe class MiniRangeProvider
{
    private readonly string name;
    private readonly int minimum,maximum;
    private readonly nint hwnd,owner;
    private sealed record State(int Value,bool Enabled,string Description);
    private State state;
    internal MiniRangeProvider(string name,int minimum,int maximum,nint hwnd,nint owner)
    {this.name=name;this.minimum=minimum;this.maximum=maximum;this.hwnd=hwnd;this.owner=owner;state=new(minimum,false,"状态未知");}
    private int alive=1;
    internal const uint SetMessage=0x8003;
    internal void Update(int value,bool enabled,string description)=>Volatile.Write(ref state,new(value,enabled,description));
    internal void Close(){Volatile.Write(ref alive,0);}
    internal nint Pointer=>Wrappers.Instance.GetOrCreateComInterfaceForObject(this,CreateComInterfaceFlags.None);
    [StructLayout(LayoutKind.Explicit,Size=24)]private struct Variant
    {
        [FieldOffset(0)]internal ushort Kind;
        [FieldOffset(8)]internal int Integer;
        [FieldOffset(8)]internal short Boolean;
        [FieldOffset(8)]internal double Number;
        [FieldOffset(8)]internal nint String;
    }
    private static MiniRangeProvider Get(ComWrappers.ComInterfaceDispatch* self)=>ComWrappers.ComInterfaceDispatch.GetInstance<MiniRangeProvider>(self);
    private const int Gone=unchecked((int)0x80040201),Invalid=unchecked((int)0x80070057),Disabled=unchecked((int)0x80040200);
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static int Options(ComWrappers.ComInterfaceDispatch* self,int* value){if(value==null)return Invalid;*value=2;return 0;}
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static int Pattern(ComWrappers.ComInterfaceDispatch* self,int id,nint* value)
    {
        if(value==null)return Invalid;*value=0;
        try
        {
            var item=Get(self);if(Volatile.Read(ref item.alive)==0)return Gone;
            if(id==10003)
            {
                nint unknown=item.Pointer;
                try{Guid iid=Wrappers.Range;return Marshal.QueryInterface(unknown,in iid,out *value);}
                finally{Marshal.Release(unknown);}
            }
            return 0;
        }
        catch(Exception error){return error.HResult;}
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static int Property(ComWrappers.ComInterfaceDispatch* self,int id,Variant* value)
    {
        if(value==null)return Invalid;*value=default;
        try
        {
            var item=Get(self);if(Volatile.Read(ref item.alive)==0)return Gone;var current=Volatile.Read(ref item.state);
            switch(id)
            {
                case 30003:value->Kind=3;value->Integer=50015;break;
                case 30005:value->Kind=8;value->String=SysAllocString(item.name);break;
                case 30013:value->Kind=8;value->String=SysAllocString(current.Description);break;
                case 30009:case 30016:case 30017:case 30033:value->Kind=11;value->Boolean=-1;break;
                case 30010:value->Kind=11;value->Boolean=current.Enabled?(short)-1:(short)0;break;
                case 30047:case 30049:case 30050:case 30051:case 30052:
                    value->Kind=5;value->Number=id switch{30047=>current.Value,30049=>item.minimum,30050=>item.maximum,30051=>5,_=>1};break;
                case 30048:value->Kind=11;value->Boolean=current.Enabled?(short)0:(short)-1;break;
            }
            return 0;
        }
        catch(Exception error){return error.HResult;}
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static int Host(ComWrappers.ComInterfaceDispatch* self,nint* value)
    {
        if(value==null)return Invalid;*value=0;
        try{var item=Get(self);return Volatile.Read(ref item.alive)==0?Gone:UiaHostProviderFromHwnd(item.hwnd,out *value);}
        catch(Exception error){return error.HResult;}
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]
    private static int Set(ComWrappers.ComInterfaceDispatch* self,double value)
    {
        try
        {
            var item=Get(self);if(Volatile.Read(ref item.alive)==0)return Gone;
            if(!Volatile.Read(ref item.state).Enabled)return Disabled;
            if(!double.IsFinite(value)||value<item.minimum||value>item.maximum)return Invalid;
            return PostMessageW(item.owner,SetMessage,(nuint)item.hwnd,(nint)(int)Math.Round(value))?0:Gone;
        }
        catch(Exception error){return error.HResult;}
    }
    private static int Number(ComWrappers.ComInterfaceDispatch* self,double* value,int kind)
    {
        if(value==null)return Invalid;*value=0;
        try{var item=Get(self);if(Volatile.Read(ref item.alive)==0)return Gone;*value=kind switch{0=>Volatile.Read(ref item.state).Value,1=>item.maximum,2=>item.minimum,3=>5,_=>1};return 0;}
        catch(Exception error){return error.HResult;}
    }
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]private static int Value(ComWrappers.ComInterfaceDispatch* self,double* value)=>Number(self,value,0);
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]private static int Maximum(ComWrappers.ComInterfaceDispatch* self,double* value)=>Number(self,value,1);
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]private static int Minimum(ComWrappers.ComInterfaceDispatch* self,double* value)=>Number(self,value,2);
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]private static int Large(ComWrappers.ComInterfaceDispatch* self,double* value)=>Number(self,value,3);
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]private static int Small(ComWrappers.ComInterfaceDispatch* self,double* value)=>Number(self,value,4);
    [UnmanagedCallersOnly(CallConvs=[typeof(CallConvStdcall)])]private static int Readonly(ComWrappers.ComInterfaceDispatch* self,int* value)
    {
        if(value==null)return Invalid;*value=1;
        try{var item=Get(self);if(Volatile.Read(ref item.alive)==0)return Gone;*value=Volatile.Read(ref item.state).Enabled?0:1;return 0;}
        catch(Exception error){return error.HResult;}
    }
    private sealed class Wrappers:ComWrappers
    {
        internal static readonly Wrappers Instance=new();
        internal static readonly Guid Range=new("36dc7aef-33e6-4691-afe1-2be7274b3d33");
        private static readonly ComInterfaceEntry* entries=Create();
        private static ComInterfaceEntry* Create()
        {
            GetIUnknownImpl(out var qi,out var add,out var release);
            nint* simple=(nint*)RuntimeHelpers.AllocateTypeAssociatedMemory(typeof(Wrappers),7*sizeof(nint));
            simple[0]=qi;simple[1]=add;simple[2]=release;
            simple[3]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,int*,int>)&Options;
            simple[4]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,int,nint*,int>)&Pattern;
            simple[5]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,int,Variant*,int>)&Property;
            simple[6]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,nint*,int>)&Host;
            nint* range=(nint*)RuntimeHelpers.AllocateTypeAssociatedMemory(typeof(Wrappers),10*sizeof(nint));
            range[0]=qi;range[1]=add;range[2]=release;
            range[3]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,double,int>)&Set;
            range[4]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,double*,int>)&Value;
            range[5]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,int*,int>)&Readonly;
            range[6]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,double*,int>)&Maximum;
            range[7]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,double*,int>)&Minimum;
            range[8]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,double*,int>)&Large;
            range[9]=(nint)(delegate* unmanaged[Stdcall]<ComInterfaceDispatch*,double*,int>)&Small;
            var list=(ComInterfaceEntry*)RuntimeHelpers.AllocateTypeAssociatedMemory(typeof(Wrappers),2*sizeof(ComInterfaceEntry));
            list[0]=new(){IID=new("d6dd68d1-86fd-4332-8666-9abedea2d24c"),Vtable=(nint)simple};
            list[1]=new(){IID=Range,Vtable=(nint)range};return list;
        }
        protected override ComInterfaceEntry* ComputeVtables(object obj,CreateComInterfaceFlags flags,out int count){if(obj is not MiniRangeProvider)throw new ArgumentException();count=2;return entries;}
        protected override object CreateObject(nint externalComObject,CreateObjectFlags flags)=>throw new NotSupportedException();
        protected override void ReleaseObjects(System.Collections.IEnumerable objects)=>throw new NotSupportedException();
    }
    [DllImport("UIAutomationCore.dll")]private static extern int UiaHostProviderFromHwnd(nint hwnd,out nint provider);
    [DllImport("oleaut32.dll",CharSet=CharSet.Unicode)]private static extern nint SysAllocString(string text);
    [DllImport("user32.dll")]private static extern bool PostMessageW(nint hwnd,uint message,nuint wp,nint lp);
}
