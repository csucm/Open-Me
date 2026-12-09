// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace OpenRevo.Frontend.Presentation;
public sealed record UpdatePreferences(bool AutoCheck = false, DateTimeOffset? LastChecked = null, string? LastShownTag = null);
