using System.Collections.Generic;
using System.Collections.Immutable;
using MessagePack;

namespace GameCult.Thing.Contract;

[MessagePackObject]
public sealed class KeyModifiers
{
    [Key(0)] public bool Shift { get; }
    [Key(1)] public bool Ctrl { get; }
    [Key(2)] public bool Alt { get; }
    [Key(3)] public bool Meta { get; }

    public static KeyModifiers None { get; } = new(false, false, false, false);

    public KeyModifiers(bool shift, bool ctrl, bool alt, bool meta)
    {
        Shift = shift;
        Ctrl = ctrl;
        Alt = alt;
        Meta = meta;
    }
}

[Union(0, typeof(PointerPhaseDown))]
[Union(1, typeof(PointerPhaseMove))]
[Union(2, typeof(PointerPhaseUp))]
[Union(3, typeof(PointerPhaseCancel))]
public abstract class PointerPhase
{
    internal PointerPhase() { }
}

[MessagePackObject]
public sealed class PointerPhaseDown : PointerPhase
{
    public PointerPhaseDown() { }
}

[MessagePackObject]
public sealed class PointerPhaseMove : PointerPhase
{
    public PointerPhaseMove() { }
}

[MessagePackObject]
public sealed class PointerPhaseUp : PointerPhase
{
    public PointerPhaseUp() { }
}

[MessagePackObject]
public sealed class PointerPhaseCancel : PointerPhase
{
    public PointerPhaseCancel() { }
}

[Union(0, typeof(PointerButtonPrimary))]
[Union(1, typeof(PointerButtonSecondary))]
[Union(2, typeof(PointerButtonMiddle))]
public abstract class PointerButton
{
    internal PointerButton() { }
}

[MessagePackObject]
public sealed class PointerButtonPrimary : PointerButton
{
    public PointerButtonPrimary() { }
}

[MessagePackObject]
public sealed class PointerButtonSecondary : PointerButton
{
    public PointerButtonSecondary() { }
}

[MessagePackObject]
public sealed class PointerButtonMiddle : PointerButton
{
    public PointerButtonMiddle() { }
}

[Union(0, typeof(HitModeAuto))]
[Union(1, typeof(HitModeIgnore))]
[Union(2, typeof(HitModeDropTarget))]
public abstract class HitMode
{
    internal HitMode() { }
}

[MessagePackObject]
public sealed class HitModeAuto : HitMode
{
    public HitModeAuto() { }
}

[MessagePackObject]
public sealed class HitModeIgnore : HitMode
{
    public HitModeIgnore() { }
}

[MessagePackObject]
public sealed class HitModeDropTarget : HitMode
{
    public HitModeDropTarget() { }
}

[Union(0, typeof(WheelUnitUnits))]
[Union(1, typeof(WheelUnitLines))]
public abstract class WheelUnit
{
    internal WheelUnit() { }
}

[MessagePackObject]
public sealed class WheelUnitUnits : WheelUnit
{
    public WheelUnitUnits() { }
}

[MessagePackObject]
public sealed class WheelUnitLines : WheelUnit
{
    public WheelUnitLines() { }
}

[MessagePackObject]
public sealed class PointerHitTarget
{
    [Key(0)] public string Node { get; }
    [Key(1)] public ImmutableArray<string> Items { get; }
    [Key(2)] public double X { get; }
    [Key(3)] public double Y { get; }
    [Key(4)] public double LocalX { get; }
    [Key(5)] public double LocalY { get; }
    [Key(6)] public double Width { get; }
    [Key(7)] public double Height { get; }

    public PointerHitTarget(
        string node,
        IReadOnlyList<string> items,
        double x,
        double y,
        double localX,
        double localY,
        double width,
        double height)
    {
        Node = ThingDomain.Present(node, "Node");
        Items = ThingDomain.Items(items, "Items");
        X = ThingDomain.Finite(x, "X");
        Y = ThingDomain.Finite(y, "Y");
        LocalX = ThingDomain.Finite(localX, "LocalX");
        LocalY = ThingDomain.Finite(localY, "LocalY");
        Width = ThingDomain.Finite(width, "Width");
        Height = ThingDomain.Finite(height, "Height");
    }
}

[MessagePackObject]
public sealed class PointerEventPayload
{
    public const string SchemaName = "gamecult.thing.pointer_event.v1";

    [Key(0)] public PointerPhase Phase { get; }
    [Key(1)] public PointerButton Button { get; }
    [Key(2)] public double X { get; }
    [Key(3)] public double Y { get; }
    [Key(4)] public double LocalX { get; }
    [Key(5)] public double LocalY { get; }
    [Key(6)] public double Width { get; }
    [Key(7)] public double Height { get; }
    [Key(8)] public KeyModifiers Modifiers { get; }
    [Key(9)] public double SurfaceX { get; }
    [Key(10)] public double SurfaceY { get; }
    [Key(11)] public bool OverSurface { get; }
    [Key(12)] public PointerHitTarget? Target { get; }

    public PointerEventPayload(
        PointerPhase phase,
        PointerButton button,
        double x,
        double y,
        double localX,
        double localY,
        double width,
        double height,
        KeyModifiers modifiers,
        double surfaceX,
        double surfaceY,
        bool overSurface,
        PointerHitTarget? target)
    {
        Phase = ThingDomain.Present(phase, "Phase");
        Button = ThingDomain.Present(button, "Button");
        X = ThingDomain.Finite(x, "X");
        Y = ThingDomain.Finite(y, "Y");
        LocalX = ThingDomain.Finite(localX, "LocalX");
        LocalY = ThingDomain.Finite(localY, "LocalY");
        Width = ThingDomain.Finite(width, "Width");
        Height = ThingDomain.Finite(height, "Height");
        Modifiers = ThingDomain.Present(modifiers, "Modifiers");
        SurfaceX = ThingDomain.Finite(surfaceX, "SurfaceX");
        SurfaceY = ThingDomain.Finite(surfaceY, "SurfaceY");
        OverSurface = overSurface;
        Target = target;
    }
}

[MessagePackObject]
public sealed class WheelEventPayload
{
    public const string SchemaName = "gamecult.thing.wheel_event.v1";

    [Key(0)] public double X { get; }
    [Key(1)] public double Y { get; }
    [Key(2)] public double LocalX { get; }
    [Key(3)] public double LocalY { get; }
    [Key(4)] public double Width { get; }
    [Key(5)] public double Height { get; }
    [Key(6)] public double DeltaX { get; }
    [Key(7)] public double DeltaY { get; }
    [Key(8)] public WheelUnit Unit { get; }
    [Key(9)] public KeyModifiers Modifiers { get; }

    public WheelEventPayload(
        double x,
        double y,
        double localX,
        double localY,
        double width,
        double height,
        double deltaX,
        double deltaY,
        WheelUnit unit,
        KeyModifiers modifiers)
    {
        X = ThingDomain.Finite(x, "X");
        Y = ThingDomain.Finite(y, "Y");
        LocalX = ThingDomain.Finite(localX, "LocalX");
        LocalY = ThingDomain.Finite(localY, "LocalY");
        Width = ThingDomain.Finite(width, "Width");
        Height = ThingDomain.Finite(height, "Height");
        DeltaX = ThingDomain.Finite(deltaX, "DeltaX");
        DeltaY = ThingDomain.Finite(deltaY, "DeltaY");
        Unit = ThingDomain.Present(unit, "Unit");
        Modifiers = ThingDomain.Present(modifiers, "Modifiers");
    }
}

[Union(0, typeof(ShortcutKeySpace))]
[Union(1, typeof(ShortcutKeyEnter))]
[Union(2, typeof(ShortcutKeyEscape))]
[Union(3, typeof(ShortcutKeyLeft))]
[Union(4, typeof(ShortcutKeyRight))]
[Union(5, typeof(ShortcutKeyUp))]
[Union(6, typeof(ShortcutKeyDown))]
[Union(7, typeof(ShortcutKeyHome))]
[Union(8, typeof(ShortcutKeyEnd))]
[Union(9, typeof(ShortcutKeyPageUp))]
[Union(10, typeof(ShortcutKeyPageDown))]
[Union(11, typeof(ShortcutKeyBackspace))]
[Union(12, typeof(ShortcutKeyDelete))]
[Union(13, typeof(ShortcutKeyInsert))]
[Union(14, typeof(ShortcutKeyTab))]
[Union(15, typeof(FunctionKey))]
[Union(16, typeof(CharKey))]
public abstract class ShortcutKey
{
    internal ShortcutKey() { }
}

[MessagePackObject]
public sealed class ShortcutKeySpace : ShortcutKey
{
    public ShortcutKeySpace() { }
}

[MessagePackObject]
public sealed class ShortcutKeyEnter : ShortcutKey
{
    public ShortcutKeyEnter() { }
}

[MessagePackObject]
public sealed class ShortcutKeyEscape : ShortcutKey
{
    public ShortcutKeyEscape() { }
}

[MessagePackObject]
public sealed class ShortcutKeyLeft : ShortcutKey
{
    public ShortcutKeyLeft() { }
}

[MessagePackObject]
public sealed class ShortcutKeyRight : ShortcutKey
{
    public ShortcutKeyRight() { }
}

[MessagePackObject]
public sealed class ShortcutKeyUp : ShortcutKey
{
    public ShortcutKeyUp() { }
}

[MessagePackObject]
public sealed class ShortcutKeyDown : ShortcutKey
{
    public ShortcutKeyDown() { }
}

[MessagePackObject]
public sealed class ShortcutKeyHome : ShortcutKey
{
    public ShortcutKeyHome() { }
}

[MessagePackObject]
public sealed class ShortcutKeyEnd : ShortcutKey
{
    public ShortcutKeyEnd() { }
}

[MessagePackObject]
public sealed class ShortcutKeyPageUp : ShortcutKey
{
    public ShortcutKeyPageUp() { }
}

[MessagePackObject]
public sealed class ShortcutKeyPageDown : ShortcutKey
{
    public ShortcutKeyPageDown() { }
}

[MessagePackObject]
public sealed class ShortcutKeyBackspace : ShortcutKey
{
    public ShortcutKeyBackspace() { }
}

[MessagePackObject]
public sealed class ShortcutKeyDelete : ShortcutKey
{
    public ShortcutKeyDelete() { }
}

[MessagePackObject]
public sealed class ShortcutKeyInsert : ShortcutKey
{
    public ShortcutKeyInsert() { }
}

[MessagePackObject]
public sealed class ShortcutKeyTab : ShortcutKey
{
    public ShortcutKeyTab() { }
}

[MessagePackObject]
public sealed class FunctionKey : ShortcutKey
{
    [Key(0)] public int Number { get; }

    public FunctionKey(int number)
    {
        Number = ThingDomain.FunctionKey(number);
    }
}

[MessagePackObject]
public sealed class CharKey : ShortcutKey
{
    [Key(0)] public string Ch { get; }

    public CharKey(string ch)
    {
        Ch = ThingDomain.CharKey(ch);
    }
}

[MessagePackObject]
public sealed class ShortcutDecl
{
    [Key(0)] public ShortcutKey Key { get; }
    [Key(1)] public KeyModifiers Modifiers { get; }
    [Key(2)] public string Command { get; }
    [Key(3)] public bool AllowRepeat { get; }

    public ShortcutDecl(ShortcutKey key, KeyModifiers modifiers, string command, bool allowRepeat)
    {
        Key = ThingDomain.Present(key, "Key");
        Modifiers = ThingDomain.Present(modifiers, "Modifiers");
        Command = ThingDomain.Present(command, "Command");
        AllowRepeat = allowRepeat;
    }
}
