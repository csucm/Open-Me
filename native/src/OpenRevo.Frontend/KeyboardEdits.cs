using System.Diagnostics.CodeAnalysis;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Frontend;

// The caller owns synchronization, scheduling and confirmed device state.
// Only the existing keyboard-lighting family shares these two edit slots.
public sealed class KeyboardEdits
{
    public PanelDesktopRequest? Pending { get; private set; }
    public PanelDesktopRequest? InFlight { get; private set; }
    public long DueAt { get; private set; }
    public PanelDesktopRequest? ShownRequest => Pending ?? InFlight;
    private bool pendingLevelOnly;
    public bool InFlightLevelOnly { get; private set; }
    public bool ShownLevelOnly => Pending != null ? pendingLevelOnly : InFlightLevelOnly;
    public bool IsEditing => Pending != null || InFlight != null;

    public bool Offer(PanelDesktopRequest value, long dueAt, bool levelOnly = false)
    {
        if (value == ShownRequest && levelOnly == ShownLevelOnly)
        {
            if(Pending==null||dueAt>=DueAt)return false;
            DueAt=dueAt;
            return true;
        }
        DueAt = Pending==null ? dueAt : Math.Min(DueAt,dueAt);
        Pending = value;
        pendingLevelOnly = levelOnly;
        return true;
    }

    public bool TryTake(long now, bool bypassDelay,
        [NotNullWhen(true)] out PanelDesktopRequest? request, out long delay)
    {
        request = Pending;
        delay = request == null || bypassDelay ? 0 : DueAt - now;
        if (request == null) return false;
        if (delay <= 0)
        {
            InFlight = request;
            InFlightLevelOnly = pendingLevelOnly;
            Pending = null;
        }
        return true;
    }

    public void Settle(bool discardRepeatedEdit)
    {
        if (discardRepeatedEdit && Pending == InFlight && pendingLevelOnly == InFlightLevelOnly) Pending = null;
        InFlight = null;
        InFlightLevelOnly = false;
    }

    public void ClearPending() => Pending = null;
}
