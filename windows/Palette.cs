using System.Windows.Media;
using EasyWindowsTerminalControl;
using Microsoft.Terminal.Wpf;

namespace SshDeck;

/// <summary>Shared colors so the window chrome, sidebar and terminal read as one surface.</summary>
public static class Palette
{
    public static readonly Color Sidebar = Hex("#17171A");
    public static readonly Color Surface = Hex("#111113");
    public static readonly Color Border = Hex("#26262B");
    public static readonly Color Text = Hex("#D7D7DC");

    public static TerminalTheme Terminal => new()
    {
        DefaultBackground = Val(Surface),
        DefaultForeground = Val(Text),
        DefaultSelectionBackground = Val(Hex("#3A3F5A")),
        CursorStyle = CursorStyle.BlinkingBar,
        // black, red, green, yellow, blue, magenta, cyan, white, then bright variants
        ColorTable =
        [
            Val(Hex("#1E1E22")), Val(Hex("#E06C75")), Val(Hex("#98C379")), Val(Hex("#E5C07B")),
            Val(Hex("#61AFEF")), Val(Hex("#C678DD")), Val(Hex("#56B6C2")), Val(Hex("#C8C8CE")),
            Val(Hex("#5C5C66")), Val(Hex("#EF8891")), Val(Hex("#B1D99A")), Val(Hex("#F0D197")),
            Val(Hex("#82C1F5")), Val(Hex("#D69AE8")), Val(Hex("#7CCAD4")), Val(Hex("#F2F2F5")),
        ],
    };

    private static uint Val(Color c) => EasyTerminalControl.ColorToVal(c);
    private static Color Hex(string s) => (Color)ColorConverter.ConvertFromString(s);
}
