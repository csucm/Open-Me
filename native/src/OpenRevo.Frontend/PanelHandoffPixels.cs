using System.IO.MemoryMappedFiles;

namespace OpenRevo.ResidentProtocol;

public readonly record struct PanelPixelBounds(int X,int Y,int Width,int Height);
public sealed record PanelHandoffPixels(PanelPixelBounds Bounds,PanelPixelBounds Content,double Scale,byte[] Bgra)
{
    public bool Valid => Bounds.Width is >0 and <=8192 && Bounds.Height is >0 and <=8192 &&
        (long)Bounds.Width*Bounds.Height*4==Bgra.Length && Bgra.Length<=64*1024*1024 && Scale is >=.5 and <=8 &&
        Content.Width>0&&Content.Height>0&&Content.X>=Bounds.X&&Content.Y>=Bounds.Y&&
        (long)Content.X+Content.Width<=(long)Bounds.X+Bounds.Width&&(long)Content.Y+Content.Height<=(long)Bounds.Y+Bounds.Height;
}

// Ephemeral presentation pixels only. No paths, configuration, input or device
// state travel through this channel. The authenticated Core PID and lease epoch
// scope the kernel object; its default user DACL protects ordinary UI peers.
public sealed class PanelHandoffPublication : IDisposable
{
    private readonly MemoryMappedFile mapping;
    private readonly MemoryMappedViewAccessor view;
    private const long Magic=0x31494f565245564f;
    private const int Header=128;
    private PanelHandoffPublication(MemoryMappedFile mapping,MemoryMappedViewAccessor view)
    {this.mapping=mapping;this.view=view;}
    private static string Name(int core,long epoch,PanelFrontendRole role)=>$"Local\\OpenRevo.UiPixels.{core}.{epoch}.{(int)role}";
    public static PanelHandoffPublication Publish(int core,long epoch,PanelFrontendRole role,PanelHandoffPixels image,double? progress=null)
    {
        double position=progress??(role==PanelFrontendRole.Full?0:1);
        if(core<=0||epoch<=0||!image.Valid||!double.IsFinite(position)||position is <0 or >1)throw new InvalidDataException("Invalid handoff image.");
        var map=MemoryMappedFile.CreateNew(Name(core,epoch,role),Header+image.Bgra.Length,MemoryMappedFileAccess.ReadWrite);
        try
        {
            var view=map.CreateViewAccessor();
            try
            {
                view.Write(0,Magic);view.Write(8,core);view.Write(12,(int)role);view.Write(16,epoch);
                view.Write(24,image.Bounds.X);view.Write(28,image.Bounds.Y);view.Write(32,image.Bounds.Width);view.Write(36,image.Bounds.Height);
                view.Write(40,image.Content.X);view.Write(44,image.Content.Y);view.Write(48,image.Content.Width);view.Write(52,image.Content.Height);
                view.Write(56,image.Scale);view.Write(72,position);view.WriteArray(Header,image.Bgra,0,image.Bgra.Length);view.Write(64,1);view.Flush();
                return new(map,view);
            }
            catch{view.Dispose();throw;}
        }
        catch{map.Dispose();throw;}
    }
    public bool Taken=>view.ReadInt32(64)==2;
    public double Progress=>view.ReadDouble(72);
    public static PanelHandoffPublication? Open(int core,long epoch,PanelFrontendRole role,out PanelHandoffPixels? image)
    {
        image=null;MemoryMappedFile? map=null;MemoryMappedViewAccessor? view=null;
        try
        {
            map=MemoryMappedFile.OpenExisting(Name(core,epoch,role),MemoryMappedFileRights.ReadWrite);
            view=map.CreateViewAccessor();
            if(view.Capacity<Header||view.ReadInt64(0)!=Magic||view.ReadInt32(8)!=core||view.ReadInt32(12)!=(int)role||
                view.ReadInt64(16)!=epoch||view.ReadInt32(64)!=1)throw new InvalidDataException("Stale handoff image.");
            var bounds=new PanelPixelBounds(view.ReadInt32(24),view.ReadInt32(28),view.ReadInt32(32),view.ReadInt32(36));
            long size=(long)bounds.Width*bounds.Height*4;
            if(bounds.Width is <=0 or >8192||bounds.Height is <=0 or >8192||size>64*1024*1024||size+Header>view.Capacity)
                throw new InvalidDataException("Oversized handoff image.");
            byte[] data=new byte[(int)size];view.ReadArray(Header,data,0,data.Length);
            image=new(bounds,new(view.ReadInt32(40),view.ReadInt32(44),view.ReadInt32(48),view.ReadInt32(52)),view.ReadDouble(56),data);
            double progress=view.ReadDouble(72);
            if(!image.Valid||!double.IsFinite(progress)||progress is <0 or >1)throw new InvalidDataException("Invalid handoff geometry.");
            return new(map,view);
        }
        catch(Exception error)when(error is InvalidDataException or IOException or UnauthorizedAccessException or ArgumentException)
        {view?.Dispose();map?.Dispose();image=null;return null;}
    }
    public void Acknowledge(){view.Write(64,2);view.Flush();}
    public void Dispose(){view.Dispose();mapping.Dispose();}
}
