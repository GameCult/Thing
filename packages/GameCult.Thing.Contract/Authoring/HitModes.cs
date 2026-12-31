namespace GameCult.Thing.Contract.Authoring;

/// <summary>Hit-mode factories for Thing surface nodes.</summary>
public static class HitModes
{
    public static HitMode Auto => new HitModeAuto();
    public static HitMode Ignore => new HitModeIgnore();
    public static HitMode DropTarget => new HitModeDropTarget();
}
