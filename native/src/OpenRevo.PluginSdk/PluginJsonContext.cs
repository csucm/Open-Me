using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace OpenRevo.PluginSdk;

[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata,
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase, MaxDepth = PluginProtocol.MaximumJsonDepth,
    UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow,
    RespectRequiredConstructorParameters = true, AllowDuplicateProperties = false)]
[JsonSerializable(typeof(PluginMessage))]
[JsonSerializable(typeof(PluginCapabilities))]
[JsonSerializable(typeof(PluginCapabilityCatalog))]
[JsonSerializable(typeof(PluginThemeSchema))]
[JsonSerializable(typeof(PluginSystemSummary))]
[JsonSerializable(typeof(PluginPowerState))]
[JsonSerializable(typeof(PluginResult))]
[JsonSerializable(typeof(PluginEvent))]
[JsonSerializable(typeof(PluginAction))]
[JsonSerializable(typeof(PluginConfig))]
[JsonSerializable(typeof(PluginTopic))]
[JsonSerializable(typeof(PluginUiEvent))]
[JsonSerializable(typeof(PluginView))]
[JsonSerializable(typeof(PluginPlatformState))]
// Preserve the existing generic object payload contract with registered runtime roots.
[JsonSerializable(typeof(object))]
[JsonSerializable(typeof(JsonObject))]
[JsonSerializable(typeof(JsonElement))]
internal partial class PluginJsonContext : JsonSerializerContext { }
