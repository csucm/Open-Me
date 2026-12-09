// UI-owned hardware-free extraction; original Core source and rollback anchors are recorded in the 3B evidence.
using System.Runtime.InteropServices;
using System.Text;

namespace OpenRevo.Frontend.Presentation;
public sealed record ClockOffsets(int CoreMhz, int MemoryMhz);
