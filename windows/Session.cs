using System.IO;
using System.Windows;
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
        Host = host;
        CreateTerminal();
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

        Terminal.Loaded += (_, _) => WatchProcess(gen);
    }

    private async void WatchProcess(int gen)
    {
        // The control spawns the process asynchronously once it's loaded; wait for it.
        IProcessHandle? proc = null;
        for (var i = 0; i < 200 && proc is null; i++)
        {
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
