namespace GameCult.Thing.Contract.Authoring;

/// <summary>Shortcut key factories for Thing surface keyboard shortcuts.</summary>
public static class ShortcutKeys
{
    public static ShortcutKey Space => new ShortcutKeySpace();
    public static ShortcutKey Enter => new ShortcutKeyEnter();
    public static ShortcutKey Escape => new ShortcutKeyEscape();
    public static ShortcutKey Left => new ShortcutKeyLeft();
    public static ShortcutKey Right => new ShortcutKeyRight();
    public static ShortcutKey Up => new ShortcutKeyUp();
    public static ShortcutKey Down => new ShortcutKeyDown();
    public static ShortcutKey Home => new ShortcutKeyHome();
    public static ShortcutKey End => new ShortcutKeyEnd();
    public static ShortcutKey PageUp => new ShortcutKeyPageUp();
    public static ShortcutKey PageDown => new ShortcutKeyPageDown();
    public static ShortcutKey Backspace => new ShortcutKeyBackspace();
    public static ShortcutKey Delete => new ShortcutKeyDelete();
    public static ShortcutKey Insert => new ShortcutKeyInsert();
    public static ShortcutKey Tab => new ShortcutKeyTab();

    public static ShortcutKey Char(string ch) => new CharKey(ch);
    public static ShortcutKey Char(char ch) => new CharKey(ch.ToString());
    public static ShortcutKey F(int number) => new FunctionKey(number);
}
