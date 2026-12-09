using System.Text.Json.Serialization;

namespace OpenRevo.Core;

[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata,
    PropertyNamingPolicy = JsonKnownNamingPolicy.SnakeCaseLower)]
[JsonSerializable(typeof(OverviewTelemetry))]
[JsonSerializable(typeof(OverviewSwitches))]
[JsonSerializable(typeof(CoreOsdEvent))]
internal partial class OverviewJsonContext : JsonSerializerContext { }
