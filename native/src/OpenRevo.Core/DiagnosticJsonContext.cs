using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace OpenRevo.Core;

[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata, MaxDepth = 16)]
[JsonSerializable(typeof(JsonObject))]
[JsonSerializable(typeof(JsonNode))]
[JsonSerializable(typeof(JsonElement))]
[JsonSerializable(typeof(InternalDisplayCandidate))]
[JsonSerializable(typeof(InternalDisplayCandidate[]))]
internal partial class DiagnosticJsonContext : JsonSerializerContext { }
