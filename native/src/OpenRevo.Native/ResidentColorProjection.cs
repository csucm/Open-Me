
#if !RESIDENT_PANEL_HOST
using OpenRevo.Core;
#endif

using OpenRevo.ResidentProtocol;

namespace OpenRevo.Native;

public sealed partial class MainWindow
{
    private static ColorPreset? CreateResidentColorDraft(PanelColorPreset? preset, PanelColorValues? edits = null)
    {
        if (preset?.Values is not { Valid: true } values || edits is { Valid: false }) return null;
        var draft = ColorPreset.CreateDraft(preset.Id, preset.Name);
        (ColorParameter Parameter, double? Value)[] parameters =
        [
            (ColorParameter.TemperatureKelvin, edits?.Temperature ?? values.Temperature),
            (ColorParameter.Saturation, edits?.Saturation ?? values.Saturation),
            (ColorParameter.Contrast, edits?.Contrast ?? values.Contrast),
            (ColorParameter.Gamma, edits?.Gamma ?? values.Gamma),
            (ColorParameter.RedGain, edits?.Red ?? values.Red),
            (ColorParameter.GreenGain, edits?.Green ?? values.Green),
            (ColorParameter.BlueGain, edits?.Blue ?? values.Blue)
        ];
        foreach (var (parameter, value) in parameters)
            if (value.HasValue) draft.Set(parameter, value.Value);
        return draft;
    }

    private static PanelSetColor ResidentColorIntent(ColorPreset preset, bool enabled)
    {
        double? temperature = preset.Get(ColorParameter.TemperatureKelvin);
        if (temperature is double kelvin && kelvin != Math.Truncate(kelvin))
            throw new IOException("色温必须是整数开尔文。");
        return new(preset.Id ?? throw new IOException("未取得色彩预设。"), enabled, Values: new(
            (int?)temperature, preset.Get(ColorParameter.Saturation), preset.Get(ColorParameter.Contrast),
            preset.Get(ColorParameter.Gamma), preset.Get(ColorParameter.RedGain), preset.Get(ColorParameter.GreenGain),
            preset.Get(ColorParameter.BlueGain)));
    }

    // Selecting an existing editable preset does not require an editable current
    // draft. Runtime availability and the caller's frontend/busy gate still apply.
    private static bool CanSelectResidentColorPreset(PanelColorSnapshot? state, bool blocked) =>
        !blocked && state is { RuntimeEnabled: not null, Presets: { } presets } &&
        presets.Any(preset => preset.Values is { Valid: true });

    private static async Task<bool> SelectResidentColorPresetAsync(PanelColorSnapshot? state,
        int index, bool blocked, Func<ColorPreset, Task> commit)
    {
        var presets = state?.Presets ?? [];
        if (!CanSelectResidentColorPreset(state, blocked) ||
            index < 0 || index >= presets.Length ||
            CreateResidentColorDraft(presets[index]) is not { } draft) return false;
        await commit(draft);
        return true; // The explicit selection callback ran; not a device receipt.
    }
}
