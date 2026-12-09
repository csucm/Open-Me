#if VISUAL_BOUNDARY1
namespace OpenRevo.ResidentProtocol;

/// <summary>Independent VisualBoundary1 roots; no legacy runtime downgrade.</summary>
public static class PanelTransportCodec
{
    public const int DeviceProtocol = PanelProtocol.Revision;
    public const int FrontendContract = PanelProtocol.FrontendContract;
    public const int VisualContract = 1;
    public const string Profile = PanelProtocol.Profile;
    public const string TransportSchemaDigest = PanelProtocol.TransportSchemaDigest;
    public const int MaximumRequestReadBytes = 1024 * 1024;
    public const int MaximumFrameReadBytes = 8 * 1024 * 1024;
    public static PanelIngress DecodeIngress(System.ReadOnlySpan<byte> utf8) => VisualBoundaryCodec.DecodeIngress(utf8);
    public static byte[] EncodeIngress(PanelIngress value) => VisualBoundaryCodec.EncodeIngress(value);
    public static PanelWireFrame DecodeFrame(System.ReadOnlySpan<byte> utf8) => VisualBoundaryCodec.DecodeFrame(utf8);
    public static byte[] EncodeFrame(PanelWireFrame value) => VisualBoundaryCodec.EncodeFrame(value);
}
#else
using System.Text.Json;
using System.Text.Json.Serialization;

namespace OpenRevo.ResidentProtocol;

/// <summary>Pure UTF-8 transport for the two V15Contract1 roots.</summary>
public static class PanelTransportCodec
{
    public const int DeviceProtocol = PanelProtocol.Revision;
    public const int FrontendContract = PanelProtocol.FrontendContract;
    public const string Profile = PanelProtocol.Profile;
    public const string TransportSchemaDigest = PanelProtocol.TransportSchemaDigest;
    public const int MaximumRequestReadBytes = LargeFrameBytes;
    public const int MaximumFrameReadBytes = DiagnosticFrameBytes;

    private const int NormalFrameBytes = 32 * 1024;
    private const int LargeFrameBytes = 1024 * 1024;
    private const int DiagnosticFrameBytes = 8 * 1024 * 1024;
    private static readonly PanelJsonContext Context = new(new JsonSerializerOptions
    {
        MaxDepth = 12,
        RespectRequiredConstructorParameters = true,
        AllowDuplicateProperties = false,
        UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow
    });

    public static byte[] EncodeRequest(PanelRequest? request)
    {
        byte[] bytes = JsonSerializer.SerializeToUtf8Bytes<PanelRequest>(request!, Context.PanelRequest);
        if (bytes.Length > FrameLimit(request)) throw new InvalidDataException("面板消息过长。");
        return bytes;
    }

    public static PanelRequest DecodeRequest(ReadOnlySpan<byte> utf8)
    {
        PanelRequest request = JsonSerializer.Deserialize(utf8, Context.PanelRequest)
            ?? throw new InvalidDataException("面板消息为空。");
        if (utf8.Length > FrameLimit(request)) throw new InvalidDataException("面板消息长度不合法。");
        return request;
    }

    public static byte[] EncodeFrame(PanelFrame? frame)
    {
        byte[] bytes = JsonSerializer.SerializeToUtf8Bytes<PanelFrame>(frame!, Context.PanelFrame);
        if (bytes.Length > FrameLimit(frame)) throw new InvalidDataException("面板消息过长。");
        return bytes;
    }

    public static PanelFrame DecodeFrame(ReadOnlySpan<byte> utf8)
    {
        PanelFrame frame = JsonSerializer.Deserialize(utf8, Context.PanelFrame)
            ?? throw new InvalidDataException("面板消息为空。");
        if (utf8.Length > FrameLimit(frame)) throw new InvalidDataException("面板消息长度不合法。");
        return frame;
    }

    public static int PayloadBytes(PanelRequest? request) => request switch
    {
        { Desktop: PanelImportIcc { Valid: true } import } => import.Bytes,
        { Tuning: { Action: PanelTuningAction.ImportPreset, Valid: true, Bytes: int bytes } } => bytes,
        _ => 0
    };

    public static int FrameLimit(PanelRequest? request) => request is
        { Operation: PanelOperation.Frontend, Frontend.Action: PanelFrontendAction.Yielded, Draft.Tuning.Valid: true } or
        { Operation: PanelOperation.Detach, Draft.Tuning.Valid: true }
            ? LargeFrameBytes : NormalFrameBytes;

    public static int FrameLimit(PanelFrame? frame) => frame is
        { Kind: PanelFrameKind.Result, Maintenance.Report.Length: > 0 }
            ? DiagnosticFrameBytes : frame is
        { Kind: PanelFrameKind.Result, Desktop: not null } or
        { Kind: PanelFrameKind.Result, Plugins: not null } or
        { Kind: PanelFrameKind.Result, Tuning: not null } or
        { Kind: PanelFrameKind.Attached, Draft.Tuning.Valid: true } or
        { Kind: PanelFrameKind.Presentation, Draft.Tuning.Valid: true }
            ? LargeFrameBytes : NormalFrameBytes;
}

#endif
