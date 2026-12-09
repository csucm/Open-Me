using Microsoft.UI.Xaml;
using OpenRevo.PluginHost;
using OpenRevo.PluginSdk;

namespace OpenRevo.Native;

internal sealed partial class NativePluginViewPresenter
{
    internal void Apply(PluginView? view, bool running, string? failureCode, bool preview = false)
    {
        if (view == null)
        {
            BeginApply(false, running, failureCode, preview);
            return;
        }
        BeginApply(true, running, failureCode, preview);
        PluginViewPolicy.Validate(view);
        title.Text = pluginName + " · " + view.Title;
        var prior = previous as PluginView;
        bool same = prior != null && prior.Controls.Length == view.Controls.Length &&
            prior.Controls.Zip(view.Controls).All(pair => pair.First.Id == pair.Second.Id &&
                pair.First.Kind == pair.Second.Kind && pair.First.Label == pair.Second.Label &&
                (pair.First.Choices ?? []).SequenceEqual(pair.Second.Choices ?? []));
        if (!same)
        {
            rows.Children.Clear(); controls.Clear();
            foreach (var model in view.Controls)
            {
                var choices = model.Choices;
                AddControl(model.Id, model.Kind, model.Label, model.Value,
                    choices?.Select(c => c.Label).ToArray(),
                    choices == null ? -1 : Array.FindIndex(choices, c => c.Value == model.Value),
                    choices == null ? null : index => Input?.Invoke(model.Id, choices[index].Value));
            }
        }
        foreach (var model in view.Controls)
            UpdateControl(model.Id, model.Value, running && model.Enabled,
                model.Choices == null ? -1 : Array.FindIndex(model.Choices, c => c.Value == model.Value));
        previous = view;
    }
}

public sealed partial class MainWindow
{
    private FrameworkElement CreateNativePluginSurface(PluginSession session, bool showHeading = true)
    {
        var surface = new NativePluginViewPresenter(session.Manifest.Name, showHeading);
        surface.Input += (controlId, value) => { session.PostUiEvent(new(controlId, value)); };
        bool loaded = false; int pending = 0;
        void Render() => surface.Apply(session.View, session.IsRunning, session.FailureCode);
        void Changed()
        {
            if (Interlocked.Exchange(ref pending, 1) != 0) return;
            if (!DispatcherQueue.TryEnqueue(() =>
            {
                Interlocked.Exchange(ref pending, 0);
                if (loaded) Render();
            })) Interlocked.Exchange(ref pending, 0);
        }
        surface.Loaded += (_, _) => { if (loaded) return; loaded = true; session.Changed += Changed; Render(); };
        surface.Unloaded += (_, _) =>
        {
            loaded = false; session.Changed -= Changed;
        };
        return surface;
    }
}
