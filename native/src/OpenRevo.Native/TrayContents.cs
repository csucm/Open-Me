using Microsoft.UI.Xaml;
using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    
#if RESIDENT_PANEL_HOST
private async Task EditTrayContentsAsync()
    {
        if (residentSnapshot == null || PanelActionBusy(PanelOperation.Preferences, PanelPreferenceKind.TrayContents))
            return;
        var visible = residentSnapshot.Preferences.TrayContents.Split(',', StringSplitOptions.RemoveEmptyEntries).ToList();
        var order = visible.Concat(PanelPreferenceSnapshot.TrayGroups.Except(visible)).ToList();
        var rows = Paint.Stack(0);
        string Name(string id) => id switch
        {
            "performance" => "性能模式",
            "gpu" => "显卡模式",
            "battery" => "充电上限",
            "panel" => "面板",
            "boost" => "强冷",
            "awake" => "防休眠",
            _ => id
        };
        void Rebuild()
        {
            rows.Children.Clear();
            foreach (string id in order)
            {
                var toggle = PaintSwitch.Create(Name(id), visible.Contains(id), enabled =>
                {
                    if (enabled)
                        visible.Add(id);
                    else
                        visible.Remove(id);
                });
                Task Move(int offset)
                {
                    int index = order.IndexOf(id), next = index + offset;
                    if (next >= 0 && next < order.Count)
                    {
                        (order[index], order[next]) = (order[next], order[index]);
                        Rebuild();
                    }

                    return Task.CompletedTask;
                }

                var up = PB("上移", () => Move(-1));
                var down = PB("下移", () => Move(1));
                up.IsEnabled = order.IndexOf(id) > 0;
                down.IsEnabled = order.IndexOf(id) < order.Count - 1;
                rows.Children.Add(PaintSetting(Name(id), id is "boost" or "awake" ? "可选快捷操作" : "", Paint.Inline(8, toggle, up, down)));
            }
        }

        Rebuild();
        var restore = PB("恢复默认", () =>
        {
            visible = PanelPreferenceSnapshot.DefaultTrayContents.Split(',').ToList();
            order = visible.Concat(PanelPreferenceSnapshot.TrayGroups.Except(visible)).ToList();
            Rebuild();
            return Task.CompletedTask;
        });
        var content = Paint.Stack(12, Paint.Text("仅改变托盘显示；设置与退出始终保留。左键继续使用唤醒面板偏好。", 12, muted: true), rows, restore);
        if (!await PaintDialog("托盘内容", content, "保存", "取消"))
            return;
        string saved = string.Join(',', order.Where(visible.Contains));
        try
        {
            await SetResidentPreferenceAsync(new(PanelPreferenceKind.TrayContents, Text: saved));
        }
        catch (Exception error)
        {
            await ShowMessage("托盘内容保存未完成", error.Message);
        }
    }
#else
private async Task EditTrayContentsAsync()
    {
        if (residentClient == null || residentSnapshot == null ||
            PanelActionBusy(PanelOperation.Preferences, PanelPreferenceKind.TrayContents)) return;

        var visible = residentSnapshot.Preferences.TrayContents.Split(',', StringSplitOptions.RemoveEmptyEntries).ToList();
        var order = visible.Concat(PanelPreferenceSnapshot.TrayGroups.Except(visible)).ToList();
        var rows = Paint.Stack(0);
        string Name(string id) => id switch
        {
            "performance" => "性能模式", "gpu" => "显卡模式", "battery" => "充电上限",
            "panel" => "面板", "boost" => "强冷", "awake" => "防休眠", _ => id
        };
        void Rebuild()
        {
            rows.Children.Clear();
            foreach (string id in order)
            {
                var toggle = PaintSwitch.Create(Name(id), visible.Contains(id), enabled =>
                {
                    if (enabled) visible.Add(id); else visible.Remove(id);
                });
                Task Move(int offset)
                {
                    int index = order.IndexOf(id), next = index + offset;
                    if (next >= 0 && next < order.Count)
                    {
                        (order[index], order[next]) = (order[next], order[index]);
                        Rebuild();
                    }
                    return Task.CompletedTask;
                }
                var up = PB("上移", () => Move(-1));
                var down = PB("下移", () => Move(1));
                up.IsEnabled = order.IndexOf(id) > 0;
                down.IsEnabled = order.IndexOf(id) < order.Count - 1;
                rows.Children.Add(PaintSetting(Name(id), id is "boost" or "awake" ? "可选快捷操作" : "",
                    Paint.Inline(8, toggle, up, down)));
            }
        }
        Rebuild();
        var restore = PB("恢复默认", () =>
        {
            visible = PanelPreferenceSnapshot.DefaultTrayContents.Split(',').ToList();
            order = visible.Concat(PanelPreferenceSnapshot.TrayGroups.Except(visible)).ToList();
            Rebuild();
            return Task.CompletedTask;
        });
        var content = Paint.Stack(12,
            Paint.Text("仅改变托盘显示；设置与退出始终保留。左键继续使用唤醒面板偏好。", 12, muted: true),
            rows, restore);
        if (!await PaintDialog("托盘内容", content, "保存", "取消")) return;
        string saved = string.Join(',', order.Where(visible.Contains));
        try
        {
            await SetResidentPreferenceAsync(new(PanelPreferenceKind.TrayContents, Text: saved));
        }
        catch (Exception error)
        {
            await ShowMessage("托盘内容保存未完成", error.Message);
        }
    }
#endif

}
