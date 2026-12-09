using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace OpenRevo.Core;

// Preserve the original default options for files and the native preference ABI.
// Validation, atomic writes, unknown-format preservation and commit owners stay
// in their existing stores; deserialization never performs a device action.
[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata)]
[JsonSerializable(typeof(AppPreferences))]
[JsonSerializable(typeof(SystemPreferences))]
[JsonSerializable(typeof(UpdatePreferences))]
[JsonSerializable(typeof(MiniLayout))]
[JsonSerializable(typeof(DesktopServicePreferences))]
[JsonSerializable(typeof(string))]
[JsonSerializable(typeof(string[]))]
[JsonSerializable(typeof(JsonObject))]
internal partial class PreferenceJsonContext : JsonSerializerContext { }
