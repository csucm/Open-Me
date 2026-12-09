using System.Text.Json.Serialization;
using OpenRevo.Core;

namespace OpenRevo.Native;

[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata)]
[JsonSerializable(typeof(ProcessResources))]
internal partial class PanelDiagnosticJsonContext : JsonSerializerContext { }
