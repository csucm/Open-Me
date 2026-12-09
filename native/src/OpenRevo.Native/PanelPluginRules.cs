using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

internal static class PanelPluginRules
{
    // The old projection dereferenced all controls/choices before entering Apply.
    // Preserve that rejection point without allocating a second set of models.
    internal static void CheckSource(PanelPluginPage page)
    {
        ArgumentNullException.ThrowIfNull(page.Controls, "source");
        foreach (var control in page.Controls)
        {
            _ = control.Id;
            if (control.Choices is { } choices)
                foreach (var choice in choices) _ = choice.Value;
        }
    }

    internal static void Validate(PanelPluginPage page)
    {
        if (page.Title is not { Length: > 0 and <= 120 } || page.Controls is not { Length: <= 32 })
            throw new InvalidDataException("Invalid plugin view.");
        var ids = new HashSet<string>(StringComparer.Ordinal);
        foreach (var control in page.Controls)
        {
            if (control == null || !Identifier(control.Id) || !ids.Add(control.Id) ||
                control.Kind is not ("text" or "button" or "toggle" or "choice") ||
                control.Label is not { Length: <= 160 } || control.Value?.Length > 1024)
                throw new InvalidDataException("Invalid plugin control.");
            if (control.Kind == "toggle" && control.Value is not ("true" or "false"))
                throw new InvalidDataException("Invalid toggle value.");
            if (control.Kind == "choice")
            {
                if (control.Choices is not { Length: >= 1 and <= 12 } ||
                    control.Choices.Any(c => c == null || !Identifier(c.Value) || c.Label is not { Length: > 0 and <= 80 }) ||
                    control.Choices.Select(c => c.Value).Distinct(StringComparer.Ordinal).Count() != control.Choices.Length ||
                    !control.Choices.Any(c => c.Value == control.Value))
                    throw new InvalidDataException("Invalid choice options.");
            }
            else if (control.Choices != null) throw new InvalidDataException("Unexpected choice options.");
        }
    }

    private static bool Identifier(string? value) => value is { Length: > 0 and <= 64 } &&
        char.IsAsciiLetterOrDigit(value[0]) &&
        value.All(c => c is >= 'a' and <= 'z' or >= '0' and <= '9' or '-' or '_');

    internal static bool SameStructure(PanelPluginPage? previous, PanelPluginPage page)
        => previous != null && previous.Controls.Length == page.Controls.Length &&
           previous.Controls.Zip(page.Controls).All(pair => pair.First.Id == pair.Second.Id &&
               pair.First.Kind == pair.Second.Kind && pair.First.Label == pair.Second.Label &&
               (pair.First.Choices ?? []).SequenceEqual(pair.Second.Choices ?? []));

    internal static bool RequiredPermission(string permission) => permission is "lifecycle.background" or "ui.theme";

    internal static string PermissionLabel(string permission) => permission switch
    {
        "ui.theme" => "应用静态窗口配色",
        "lifecycle.background" => "藏盘后继续运行",
        "state.summary.read" => "读取系统摘要",
        "state.power.read" => "读取供电状态",
        "config.own" => "保存插件自己的配置",
        "ui.view" => "显示插件控件",
        "ui.navigate" => "在已打开面板中切换页面",
        "hardware.performance.set" => "设置性能档位",
        "hardware.fanBoost.set" => "设置强冷",
        "hardware.battery.limit.set" => "设置充电上限",
        _ => permission
    };
}
