using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using EasyWindowsTerminalControl;
using Microsoft.Terminal.Wpf;

namespace SshDeck;

/// <summary>A live ssh process for one host, rendered by an embedded Windows Terminal control.</summary>
public sealed class Session
{
    private static readonly string SshExe =
        Path.Combine(Environment.SystemDirectory, "OpenSSH", "ssh.exe") is var p && File.Exists(p) ? p : "ssh.exe";

    public HostEntry Host { get; }
    public EasyTerminalControl Terminal { get; private set; } = null!;

    /// <summary>Raised on the UI thread when the ssh process ends on its own.</summary>
    public event Action<Session>? Exited;

    private int _generation; // ignore exit notifications from a terminal we already replaced
    private bool _closing;

    public Session(HostEntry host)
    {
        Host = host;        CreateTerminal();
    }

    private void CreateTerminal()
    {
        var gen = ++_generation;
        Host.State = SessionState.Connecting;

        Terminal = new EasyTerminalControl
        {
            StartupCommandLine = SshConfig.Override is { } cfg
                ? $"\"{SshExe}\" -F \"{cfg}\" \"{Host.Alias}\""
                : $"\"{SshExe}\" \"{Host.Alias}\"",
            FontFamilyWhenSettingTheme = new FontFamily("Cascadia Mono, Cascadia Code, Consolas"),
            FontSizeWhenSettingTheme = 11,
            Theme = Palette.Terminal,
            IsCursorVisible = true,
            Focusable = true,
        };
        Modes.Reset();
        _wheelRemainder = 0;
        _host = null;
        _control = null;

        Terminal.Loaded += (_, _) => WatchProcess(gen);
    }

    /// <summary>Terminal modes the remote program has switched on (mouse reporting, alternate screen…).</summary>
    public TerminalModes Modes { get; } = new();

    private async void WatchProcess(int gen)
    {
        // The control spawns the process asynchronously once it's loaded; wait for it.
        IProcessHandle? proc = null;
        var hooked = false;
        for (var i = 0; i < 200 && proc is null; i++)
        {
            if (!hooked && Terminal.ConPTYTerm is { } pty)
            {
                pty.InterceptOutputToUITerminal = (ref Span<char> text) => Modes.Feed(text);
                hooked = true;
            }
            proc = ProcessOf(Terminal);
            if (proc is null) await Task.Delay(50);
        }
        if (gen != _generation) return;
        if (proc is null) { Host.State = SessionState.Exited; Exited?.Invoke(this); return; }

        Host.State = SessionState.Connected;
        await Task.Run(proc.WaitForExit);

        if (gen != _generation || _closing) return;
        Host.State = SessionState.Exited;
        Exited?.Invoke(this);
    }

    /// <summary>Replaces the terminal with a fresh ssh process. Returns the new control.</summary>
    public EasyTerminalControl Restart()
    {
        KillProcess();
        CreateTerminal();
        return Terminal;
    }

    // ───────────── Mouse wheel ─────────────

    private int _wheelRemainder;
    private HwndHost? _host;
    private TerminalControl? _control;

    /// <summary>True if <paramref name="hwnd"/> is the terminal's native window or a child of it.</summary>
    public bool OwnsWindow(IntPtr hwnd)
    {
        if (_host is null || !_host.IsDescendantOf(Terminal)) _host = FindDescendant<HwndHost>(Terminal);
        var root = _host?.Handle ?? IntPtr.Zero;
        return root != IntPtr.Zero && (hwnd == root || Native.IsChild(root, hwnd));
    }

    /// <summary>
    /// Routes a wheel turn like a regular terminal: mouse reports when the program asked for them,
    /// arrow keys on the alternate screen (less, man…), otherwise false so the control scrolls its
    /// scrollback. Shift+wheel skips mouse reporting.
    /// </summary>
    public bool HandleWheel(int delta, bool shift, int screenX, int screenY)
    {
        var mouse = Modes.MouseReporting && !shift;
        if (!mouse && !Modes.AlternateScreen) { _wheelRemainder = 0; return false; }

        _wheelRemainder += delta;
        var steps = _wheelRemainder / 120;
        _wheelRemainder %= 120;
        if (steps == 0) return true;

        var up = steps > 0;
        string one;
        var count = Math.Abs(steps);
        if (mouse)
        {
            var (col, row) = CellAt(screenX, screenY);
            var button = up ? 64 : 65;
            one = Modes.SgrMouse
                ? $"\x1b[<{button};{col};{row}M"
                : $"\x1b[M{(char)(32 + button)}{(char)(32 + Math.Min(col, 223))}{(char)(32 + Math.Min(row, 223))}";
        }
        else
        {
            // One arrow key per notch, as Windows Terminal does.
            one = Modes.AppCursorKeys ? (up ? "\x1bOA" : "\x1bOB") : (up ? "\x1b[A" : "\x1b[B");
        }
        SendInput(string.Concat(Enumerable.Repeat(one, count)));
        return true;
    }

    /// <summary>1-based cell under a screen point.</summary>
    private (int Col, int Row) CellAt(int screenX, int screenY)
    {
        if (_control is null || !_control.IsDescendantOf(Terminal)) _control = FindDescendant<TerminalControl>(Terminal);
        var hwnd = _host?.Handle ?? IntPtr.Zero;
        int cols = _control?.Columns ?? 0, rows = _control?.Rows ?? 0;
        if (hwnd == IntPtr.Zero || cols <= 0 || rows <= 0 || !Native.GetClientRect(hwnd, out var rc)) return (1, 1);

        var pt = new Native.POINT { X = screenX, Y = screenY };
        Native.ScreenToClient(hwnd, ref pt);
        int width = Math.Max(1, rc.Right - rc.Left), height = Math.Max(1, rc.Bottom - rc.Top);
        return (Math.Clamp(pt.X * cols / width + 1, 1, cols), Math.Clamp(pt.Y * rows / height + 1, 1, rows));
    }

    private static T? FindDescendant<T>(DependencyObject root) where T : DependencyObject
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is T match) return match;
            if (FindDescendant<T>(child) is { } deeper) return deeper;
        }
        return null;
    }

    /// <summary>Writes raw input to the ssh process as if it had been typed in the terminal.</summary>
    public void SendInput(string text) => Terminal.ConPTYTerm?.WriteToTerm(text);

    // ───────────── Clipboard ─────────────

    /// <summary>
    /// Pastes the clipboard's text. The control's own paste sends it verbatim, so the CR LF of Windows
    /// text arrives as two newlines, and it ignores bracketed paste.
    /// </summary>
    public void Paste()
    {
        if (Host.State != SessionState.Connected) return;
        string text;
        try { text = Clipboard.GetText(); }
        catch (ExternalException) { return; } // another program is holding the clipboard
        if (PreparePaste(text, Modes.BracketedPaste) is { Length: > 0 } input) SendInput(input);
    }

    /// <summary>Copies the selected text and clears the selection. False if nothing was selected.</summary>
    public bool Copy()
    {
        var text = Terminal.Terminal?.GetSelectedText();
        if (string.IsNullOrEmpty(text)) return false;
        try { Clipboard.SetDataObject(text, copy: true); }
        catch (ExternalException) { /* another program is holding the clipboard */ }
        return true;
    }

    /// <summary>
    /// Text as it should be sent to the terminal: every line break is one CR (what Enter sends), other
    /// control characters are dropped so pasted text can't smuggle in escape sequences.
    /// </summary>
    private static string PreparePaste(string text, bool bracketed)
    {
        var sb = new StringBuilder(text.Length + 12);
        foreach (var c in text.ReplaceLineEndings("\n"))
        {
            if (c == '\n') sb.Append('\r');
            else if (c == '\t' || !char.IsControl(c)) sb.Append(c);
        }
        if (sb.Length == 0 || !bracketed) return sb.ToString();
        return sb.Insert(0, "\x1b[200~").Append("\x1b[201~").ToString();
    }

    public void Close()
    {
        _closing = true;
        _generation++;
        KillProcess();
        Host.State = SessionState.Idle;
    }

    private void KillProcess()
    {
        try
        {
            var proc = ProcessOf(Terminal);
            if (proc is { HasExited: false }) proc.Kill();
        }
        catch { /* already gone */ }
        try { Terminal.ConPTYTerm?.StopExternalTermOnly(); } catch { }
    }

    private interface IProcessHandle
    {
        bool HasExited { get; }
        void WaitForExit();
        void Kill();
    }

    private sealed class Handle(EasyWindowsTerminalControl.Internals.IProcess p) : IProcessHandle
    {
        public bool HasExited => p.HasExited;
        public void WaitForExit() => p.WaitForExit();
        public void Kill() => p.Kill(true);
    }

    private static IProcessHandle? ProcessOf(EasyTerminalControl t)
    {
        var term = t.ConPTYTerm;
        if (term is null || !term.TermProcIsStarted) return null;
        return term.Process is { } p ? new Handle(p) : null;
    }
}
