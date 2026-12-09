// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using OpenRevo.Frontend.Presentation;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace OpenRevo.Native.ResidentSupport;
[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata, MaxDepth = 16)]
[JsonSerializable(typeof(JsonObject))]
[JsonSerializable(typeof(JsonNode))]
[JsonSerializable(typeof(System.Text.Json.JsonElement))]
[JsonSerializable(typeof(InternalDisplayCandidate))]
[JsonSerializable(typeof(InternalDisplayCandidate[]))]
internal partial class DiagnosticJsonContext : JsonSerializerContext
{
}
