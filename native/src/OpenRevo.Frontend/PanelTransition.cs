namespace OpenRevo.Frontend;

// Screen/content coordinates remain physical pixels. Conversion from a host's
// RectInt32 or content rectangle happens at that host, before this pure math.
public readonly record struct PanelTransitionRect(int X, int Y, int Width, int Height);
public readonly record struct PanelTransitionWindowFrame(double Opacity, double OffsetX, double OffsetY, bool AcceptsInput);
public readonly record struct PanelTransitionFrame(PanelTransitionWindowFrame Full, PanelTransitionWindowFrame Mini);

public enum PanelTransitionInputPolicy
{
    IndependentOpacityComparisons,
    MiniWinsOtherwiseFull
}

public static class PanelTransitionGeometry
{
    public const int DurationMilliseconds = 220;

    public static double Smooth(double value)
    {
        double t = Math.Clamp(value, 0, 1);
        return t * t * (3 - 2 * t);
    }

    public static (double X, double Y) Travel(PanelTransitionRect large, PanelTransitionRect small, double scale)
    {
        double x = small.X + small.Width / 2d - large.X - large.Width / 2d;
        double y = small.Y + small.Height / 2d - large.Y - large.Height / 2d;
        double limit = 16 * scale, length = Math.Sqrt(x * x + y * y);
        double factor = length > limit ? limit / length : 1;
        return (x * factor, y * factor);
    }

    // Do not pre-clamp progress: legacy opacity consumes the original value,
    // while its public Progress property separately stores a clamped value.
    public static (double Large, double Mini) Opacity(double progress) =>
        (1 - Smooth(progress / .67), Smooth((progress - .36) / .64));

    public static PanelTransitionFrame Frame(double progress, double travelX, double travelY,
        PanelTransitionInputPolicy inputPolicy = PanelTransitionInputPolicy.IndependentOpacityComparisons)
    {
        var (a, b) = Opacity(progress);
        bool miniInput = b >= a;
        bool fullInput = inputPolicy == PanelTransitionInputPolicy.MiniWinsOtherwiseFull ? !miniInput : a > b;
        return new(new(a, (1 - a) * travelX, (1 - a) * travelY, fullInput),
            new(b, -(1 - b) * travelX, -(1 - b) * travelY, miniInput));
    }
}

// These two forms preserve the existing hosts' distinct endpoint clamps.
// Hosts still supply their own elapsed time and motion preference.
public sealed class PanelTransitionTimeline(double initialProgress, long frequency, double playbackRate = 1)
{
    private double startProgress = Math.Clamp(initialProgress, 0, 1);
    private long startTimestamp;
    private bool targetMini, playing;

    public static double Advance(double progress, double elapsedMilliseconds, bool targetMini, double playbackRate = 1)
    {
        double delta = elapsedMilliseconds * playbackRate / PanelTransitionGeometry.DurationMilliseconds;
        return Math.Clamp(progress + (targetMini ? delta : -delta), 0, 1);
    }

    public static double FromStart(double progress, double elapsedMilliseconds, bool targetMini, double playbackRate = 1)
    {
        double delta = elapsedMilliseconds * playbackRate / PanelTransitionGeometry.DurationMilliseconds;
        return targetMini ? Math.Min(1, progress + delta) : Math.Max(0, progress - delta);
    }

    public double At(long timestamp)
    {
        if (!playing) return startProgress;
        // A local observation can arrive late or carry a regressed timestamp.
        // Keep legacy FromStart untouched; the new driver never advances before
        // its sampled start. Unsigned subtraction avoids signed-delta overflow.
        double elapsedTicks = timestamp <= startTimestamp ? 0 : unchecked((ulong)timestamp - (ulong)startTimestamp);
        return Advance(startProgress, elapsedTicks * 1000d / frequency, targetMini, playbackRate);
    }

    public void Retarget(bool mini, long timestamp, bool motionEnabled)
    {
        // Reduced motion never needs a functioning clock or a playback rate.
        if (motionEnabled && (frequency <= 0 || !double.IsFinite(playbackRate) || playbackRate <= 0))
            throw new ArgumentOutOfRangeException(nameof(frequency), "Motion requires a positive clock frequency and playback rate.");
        double current = At(timestamp);
        if (motionEnabled && !double.IsFinite(current))
            throw new ArgumentOutOfRangeException(nameof(initialProgress), "Motion requires a finite starting progress.");
        startProgress = motionEnabled ? current : mini ? 1 : 0;
        startTimestamp = timestamp;
        targetMini = mini;
        playing = motionEnabled && startProgress != (mini ? 1 : 0);
    }

    public void Stop(long timestamp)
    {
        startProgress = At(timestamp);
        startTimestamp = timestamp;
        playing = false;
    }

    public bool CompleteAt(long timestamp) => At(timestamp) == (targetMini ? 1 : 0);
}

// An observation/action seam used by the offline engine's two fake windows.
// It intentionally has no activation, Core message, lease or device capability.
// Real platform integration is a later, separately validated host adapter.
public interface IPanelTransitionWindow
{
    bool IsAvailable { get; }
    void Apply(PanelTransitionWindowFrame frame);
}

public sealed class PanelTransitionDriver
{
    private readonly IPanelTransitionWindow full, mini;
    private readonly PanelTransitionTimeline timeline;
    private readonly double travelX, travelY;
    private long renderGeneration;
    private bool active;
    public double Progress { get; private set; }

    public PanelTransitionDriver(IPanelTransitionWindow full, IPanelTransitionWindow mini,
        PanelTransitionRect fullContent, PanelTransitionRect miniContent, double sourceScale,
        double initialProgress, long clockFrequency, double playbackRate = 1)
    {
        this.full = full;
        this.mini = mini;
        (travelX, travelY) = PanelTransitionGeometry.Travel(fullContent, miniContent, sourceScale);
        timeline = new(initialProgress, clockFrequency, playbackRate);
        Progress = Math.Clamp(initialProgress, 0, 1);
    }

    // This is an opaque local render token, not validation or ownership of a
    // Core epoch. The authenticated host decides which external event to adopt.
    public bool Retarget(long generation, bool targetMini, long timestamp, bool motionEnabled)
    {
        timeline.Retarget(targetMini, timestamp, motionEnabled);
        renderGeneration = generation;
        active = true;
        return Tick(generation, timestamp);
    }

    public bool Tick(long generation, long timestamp)
    {
        if (!active || generation != renderGeneration) return false;
        if (!full.IsAvailable || !mini.IsAvailable)
        {
            timeline.Stop(timestamp);
            active = false;
            return false;
        }
        Progress = timeline.At(timestamp);
        var frame = PanelTransitionGeometry.Frame(Progress, travelX, travelY);
        // Logical application order only; a fake cannot establish real z-order,
        // physical presentation or an atomic cross-process frame transaction.
        full.Apply(frame.Full);
        mini.Apply(frame.Mini);
        if (timeline.CompleteAt(timestamp)) active = false;
        return true;
    }

    public void Cancel(long generation, long timestamp)
    {
        if (!active || generation != renderGeneration) return;
        timeline.Stop(timestamp);
        Progress = timeline.At(timestamp);
        active = false;
    }
}
