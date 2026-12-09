// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using OpenRevo.Frontend.Presentation;
using System.Diagnostics;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace OpenRevo.Native.ResidentSupport;
public sealed partial class CommunityUrls
{
    public const string Repository = "csucm/open-revo-winUI3";
    public const string ReleasesPage = "https://github.com/" + Repository + "/releases";
}
