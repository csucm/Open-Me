using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

// Shared by the resident page, local plugin UI and independent design preview.
// No plugin XAML, reflection, delegates or assembly code enter this presenter.
internal sealed partial class NativePluginViewPresenter : StackPanel
{
    private readonly string pluginName;
    private readonly TextBlock title, badge, status;
    private readonly StackPanel rows = Paint.Stack(0);
    private readonly Dictionary<string, FrameworkElement> controls = new(StringComparer.Ordinal);
    private object? previous;
    internal event Action<string, string?>? Input;
    internal NativePluginViewPresenter(string pluginName, bool showHeading = true)
    {
        this.pluginName = pluginName; Spacing = 12;
        title = Paint.Text(pluginName, 16, true);
        badge = Paint.Text("原生插件 · 尚未运行", 12, muted: true);
        status = Paint.Text("等待插件页面…", 12, muted: true);
        Children.Add(title); Children.Add(badge); Children.Add(rows); Children.Add(status);
        if (!showHeading) title.Visibility = badge.Visibility = Visibility.Collapsed;
    }
    internal void ApplyResident(PanelPluginPage? page, bool running, string? failureCode)
    {
        // A null Title was a null view in the old resident projection.
        if (page is not { Title: not null })
        {
            BeginApply(false, running, failureCode, preview: false);
            return;
        }
        PanelPluginRules.CheckSource(page);
        BeginApply(true, running, failureCode, preview: false);
        PanelPluginRules.Validate(page);
        title.Text = pluginName + " · " + page.Title;
        if (!PanelPluginRules.SameStructure(previous as PanelPluginPage, page))
        {
            rows.Children.Clear(); controls.Clear();
            foreach (var model in page.Controls)
            {
                var choices = model.Choices;
                AddControl(model.Id, model.Kind, model.Label, model.Value,
                    choices?.Select(c => c.Label).ToArray(),
                    choices == null ? -1 : Array.FindIndex(choices, c => c.Value == model.Value),
                    choices == null ? null : index => Input?.Invoke(model.Id, choices[index].Value));
            }
        }
        foreach (var model in page.Controls)
            UpdateControl(model.Id, model.Value, running && model.Enabled,
                model.Choices == null ? -1 : Array.FindIndex(model.Choices, c => c.Value == model.Value));
        previous = page;
    }

    private bool BeginApply(bool hasView, bool running, string? failureCode, bool preview)
    {
        badge.Text = preview ? "设计预览 · 按钮仅模拟反馈" : running ? "原生插件 · 沙箱运行" : "原生插件 · 已停止";
        status.Text = failureCode == null ? "" : "插件已停止：" + failureCode;
        if (!hasView)
        {
            foreach (var item in controls.Values.OfType<Control>()) item.IsEnabled = false;
            return false;
        }
        return true;
    }

    private void AddControl(string id, string kind, string label, string? value,
        string[]? choiceLabels, int selectedChoice, Action<int>? choose)
    {
        FrameworkElement element;
        switch (kind)
        {
            case "text": element = Paint.Text(value ?? "", 12, muted: true); element.MaxWidth = 440; break;
            case "button": element = new PaintButton("执行", () => Input?.Invoke(id, null)); break;
            case "toggle": element = PaintSwitch.Create(label, value == "true", enabled => Input?.Invoke(id, enabled ? "true" : "false")); break;
            case "choice": element = new PaintSelect(label, choiceLabels!, selectedChoice, choose!); break;
            default: throw new InvalidDataException("Unknown native plugin component.");
        }
        controls.Add(id, element);
        rows.Children.Add(Paint.Rule(Paint.Between(Paint.Text(label), element)));
    }

    private void UpdateControl(string id, string? value, bool enabled, int selectedChoice)
    {
        var element = controls[id];
        if (element is Control input) input.IsEnabled = enabled;
        switch (element)
        {
            case TextBlock text: text.Text = value ?? ""; break;
            case ToggleSwitch toggle: PaintSwitch.SetReadback(toggle, value == "true"); break;
            case PaintSelect choice: choice.SelectedIndex = selectedChoice; break;
        }
    }
}
