using System.Text.Json.Nodes;
using System.Text.Json.Serialization;
using OpenRevo.Core.Hal;

namespace OpenRevo.Core;

[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata,
    PropertyNameCaseInsensitive = true, WriteIndented = true)]
[JsonSerializable(typeof(TuningPreset))]
[JsonSerializable(typeof(TuningProfile))]
[JsonSerializable(typeof(JsonObject))]
internal partial class TuningPresetJsonContext : JsonSerializerContext { }
