namespace OpenRevo.ResidentProtocol;

// Display-only companion. Fields and validation remain generated from schema.
public sealed partial record PanelPluginEntry
{
    public override string ToString() => Name + (Running ? " · 运行中" : Enabled ? " · 已启用" : "");
}

public sealed partial record PanelPluginChoice
{
    public override string ToString() => Label;
}
