// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using Microsoft.Win32;

namespace OpenRevo.Frontend.Presentation;
public sealed record DeviceIdentity(string Manufacturer, string Product, string Board, string Processor, string[] Gpus);
