using System;
using static OpenRevo.Projection.TelemetryProjection;

namespace OpenRevo.Projection;

// Host-facing calls only. The immutable Core input owns codec and module lifetime.
public sealed class TelemetryProjector : IDisposable
{
    public const string DescriptorSha256 = "59602461c17783dc8e051e7392c1b6135676108a54b9d994fa9b22b39c0b5fd9";
    private readonly ProjectionLibrary library;
    private readonly Action<Exception> report;

    public TelemetryProjector(string absoluteRoot, Action<Exception> report)
    {
        this.report = report;
        try { library = new ProjectionLibrary(absoluteRoot, DescriptorSha256); }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public static bool IsFailure(Exception error) =>
        ProjectionContractException.TryDescribe(error, out _, out _) ||
        error is ObjectDisposedException { ObjectName: nameof(ProjectionLibrary) };

    private void Report(Exception error)
    {
        // Logging failure must not replace the original known projection failure.
        try { report(error); } catch (Exception) { }
    }

    public FullReadingPrefixResponse FullReadingPrefix(FullReadingPrefixRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeFullReadingPrefix(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public FullReadingFieldsResponse FullReadingFields(FullReadingFieldsRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeFullReadingFields(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public FullReadingAgeResponse FullReadingAge(FullReadingAgeRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeFullReadingAge(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public FullDeriveResponse FullDerive(FullDeriveRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeFullDerive(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public PowerAgeResponse PowerAge(PowerAgeRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodePowerAge(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public MiniCpuReadingResponse MiniCpuReading(MiniCpuReadingRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeMiniCpuReading(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public MiniCpuSamplingResponse MiniCpuSampling(MiniCpuSamplingRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeMiniCpuSampling(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public MiniGpuPermissionResponse MiniGpuPermission(MiniGpuPermissionRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeMiniGpuPermission(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public MiniGpuReadingResponse MiniGpuReading(MiniGpuReadingRequest request)
    {
        try
        {
            Span<byte> input = stackalloc byte[TelemetryProjection.InputMaxBytes];
            Span<byte> output = stackalloc byte[TelemetryProjection.OutputMaxBytes];
            int length = TelemetryProjection.Encode(request, input);
            int result = library.Invoke(input[..length], output);
            return TelemetryProjection.DecodeMiniGpuReading(output[..result]);
        }
        catch (Exception error) when (IsFailure(error)) { Report(error); throw; }
    }

    public void Dispose() => library.Dispose();
}
