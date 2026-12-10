using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;

namespace SshDeck;

public partial class MainWindow : Window
{
    private readonly ObservableCollection<HostEntry> _hosts = [];
    private readonly ICollectionView _view;
    private readonly Dictionary<HostEntry, Session> _sessions = [];
    private readonly DispatcherTimer _reloadDebounce;
    private FileSystemWatcher? _watcher;

    /// <summary>The host whose session (or exited panel) is on screen; null shows the placeholder.</summary>
    private HostEntry? _active;

    public MainWindow()
    {
        InitializeComponent();

        _view = System.Windows.Data.CollectionViewSource.GetDefaultView(_hosts);
        _view.Filter = o => o is HostEntry h && Matches(h, FilterBox.Text);
        HostList.ItemsSource = _view;
        HostList.ContextMenu = new ContextMenu(); // replaced per item in ContextMenuOpening

        _reloadDebounce = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
        _reloadDebounce.Tick += (_, _) => { _reloadDebounce.Stop(); ReloadHosts(); };

        SourceInitialized += (_, _) => Native.StyleTitleBar(this, Palette.Sidebar, Palette.Text, Palette.Border);
        PreviewKeyDown += Window_PreviewKeyDown;
        // The wheel and right-click go straight to the terminal's native window, so catch them at the message loop.
        ComponentDispatcher.ThreadFilterMessage += OnThreadFilterMessage;
        Closing += (_, _) => { foreach (var s in _sessions.Values) s.Close(); };

        ReloadHosts();
        EnsureWatcher();
        Loaded += (_, _) => (_hosts.Count > 0 ? (UIElement)HostList : FilterBox).Focus();
#if DEBUG
        // Dev aid: SSHDECK_AUTOCONNECT=alias1,alias2 opens sessions at startup.
        if (Environment.GetEnvironmentVariable("SSHDECK_AUTOCONNECT") is { Length: > 0 } auto)
            Loaded += (_, _) =>
            {
                foreach (var a in auto.Split(','))
                    if (_hosts.FirstOrDefault(h => h.Alias == a) is { } h) Connect(h);
            };
#endif
    }

    // ───────────── Hosts ─────────────

    private void ReloadHosts()
    {
        var infos = SshConfig.Load();
        var byAlias = _hosts.ToDictionary(h => h.Alias, StringComparer.OrdinalIgnoreCase);
        var selected = HostList.SelectedItem as HostEntry;

        var next = new List<HostEntry>();
        foreach (var info in infos)
        {
            if (!byAlias.Remove(info.Alias, out var h)) h = new HostEntry(info.Alias);
            h.HostName = info.HostName;
            h.User = info.User;
            h.Port = info.Port;
            next.Add(h);
        }

        // Hosts removed from the config: end their sessions.
        foreach (var gone in byAlias.Values) Disconnect(gone);

        _hosts.Clear();
        foreach (var h in next) _hosts.Add(h);

        if (selected is not null && _hosts.Contains(selected)) HostList.SelectedItem = selected;
        CountText.Text = _hosts.Count > 0 ? _hosts.Count.ToString() : "";
        UpdateView();
    }

    private void EnsureWatcher()
    {
        if (_watcher is not null || !Directory.Exists(SshConfig.ConfigDir)) return;
        _watcher = new FileSystemWatcher(SshConfig.ConfigDir)
        {
            IncludeSubdirectories = true,
            NotifyFilter = NotifyFilters.LastWrite | NotifyFilters.FileName | NotifyFilters.Size,
            EnableRaisingEvents = true,
        };
        FileSystemEventHandler h = (_, e) =>
        {
            // known_hosts etc. change on every connect; only react to config files.
            var name = Path.GetFileName(e.FullPath);
            if (name.StartsWith("known_hosts", StringComparison.OrdinalIgnoreCase)) return;
            Dispatcher.BeginInvoke(() => { _reloadDebounce.Stop(); _reloadDebounce.Start(); });
        };
        _watcher.Changed += h;
        _watcher.Created += h;
        _watcher.Deleted += h;
        _watcher.Renamed += (s, e) => h(s, e);
    }

    private static bool Matches(HostEntry h, string filter) =>
        string.IsNullOrWhiteSpace(filter)
        || h.Alias.Contains(filter.Trim(), StringComparison.OrdinalIgnoreCase)
        || h.Subtitle.Contains(filter.Trim(), StringComparison.OrdinalIgnoreCase);

    // ───────────── Sessions ─────────────

    /// <summary>Show a host's session, starting one if needed (or restarting if it ended).</summary>
    private void Connect(HostEntry host)
    {
        if (!_sessions.TryGetValue(host, out var session))
        {
            session = new Session(host);
            session.Exited += _ => UpdateView();
            _sessions[host] = session;
            TerminalStack.Children.Add(session.Terminal);
        }
        else if (host.State == SessionState.Exited)
        {
            Reconnect(host);
            return;
        }

        _active = host;
        if (!ReferenceEquals(HostList.SelectedItem, host)) HostList.SelectedItem = host;
        UpdateView();
        FocusTerminal(session);
    }

    private void Reconnect(HostEntry host)
    {
        if (!_sessions.TryGetValue(host, out var session)) { Connect(host); return; }
        TerminalStack.Children.Remove(session.Terminal);
        TerminalStack.Children.Add(session.Restart());
        _active = host;
        UpdateView();
        FocusTerminal(session);
    }

    private void Disconnect(HostEntry host)
    {
        if (!_sessions.Remove(host, out var session)) return;
        session.Close();
        TerminalStack.Children.Remove(session.Terminal);
        UpdateView();
    }

    private void FocusTerminal(Session s) =>
        Dispatcher.BeginInvoke(DispatcherPriority.Input, () =>
        {
            s.Terminal.Focus();
            Keyboard.Focus(s.Terminal);
        });

    /// <summary>Single place that decides what the content pane shows.</summary>
    private void UpdateView()
    {
        if (_active is not null && !_hosts.Contains(_active)) _active = null;
        var activeSession = _active is not null && _sessions.TryGetValue(_active, out var s) ? s : null;
        var exited = activeSession is not null && _active!.State == SessionState.Exited;

        foreach (var session in _sessions.Values)
            session.Terminal.Visibility = session == activeSession ? Visibility.Visible : Visibility.Collapsed;

        EmptyConfig.Visibility = _hosts.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        Placeholder.Visibility = _hosts.Count > 0 && activeSession is null ? Visibility.Visible : Visibility.Collapsed;
        ExitedPanel.Visibility = exited ? Visibility.Visible : Visibility.Collapsed;
        NoMatchText.Visibility = _hosts.Count > 0 && HostList.Items.Count == 0 ? Visibility.Visible : Visibility.Collapsed;

        if (exited)
        {
            ExitedHost.Text = _active!.Alias;
            // Pull focus out of the dead terminal so Enter hits Reconnect.
            if (!FilterBox.IsKeyboardFocused)
                Dispatcher.BeginInvoke(DispatcherPriority.Input, () => ReconnectButton.Focus());
        }

        Title = activeSession is null ? "SSH Deck" : $"{_active!.Alias} — SSH Deck";
    }

    /// <summary>Hosts with an open session, in sidebar order (for Ctrl+Tab).</summary>
    private void Cycle(int dir)
    {
        var open = _hosts.Where(_sessions.ContainsKey).ToList();
        if (open.Count == 0) return;
        var i = _active is null ? -1 : open.IndexOf(_active);
        var next = open[((i + dir) % open.Count + open.Count) % open.Count];
        if (next.State == SessionState.Exited) { _active = next; HostList.SelectedItem = next; UpdateView(); }
        else Connect(next);
    }

    // ───────────── Events ─────────────

    private void HostList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        // Arrowing through the list switches between already-open sessions, but never opens new ones.
        if (HostList.SelectedItem is HostEntry h && _sessions.ContainsKey(h) && h != _active)
        {
            _active = h;
            UpdateView();
        }
    }

    private void HostList_Click(object sender, MouseButtonEventArgs e)
    {
        var item = ItemsControl.ContainerFromElement(HostList, (DependencyObject)e.OriginalSource) as ListBoxItem;
        if (item?.DataContext is HostEntry h) Connect(h);
    }

    private void HostList_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter && HostList.SelectedItem is HostEntry h) { Connect(h); e.Handled = true; }
    }

    private void FilterBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        FilterHint.Visibility = FilterBox.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        _view.Refresh();
        UpdateView();
    }

    private void FilterBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        switch (e.Key)
        {
            case Key.Down when HostList.Items.Count > 0:
                HostList.SelectedIndex = Math.Max(0, HostList.SelectedIndex);
                (HostList.ItemContainerGenerator.ContainerFromIndex(HostList.SelectedIndex) as UIElement)?.Focus();
                e.Handled = true;
                break;
            case Key.Enter when HostList.Items.Count > 0:
                Connect((HostEntry)(HostList.SelectedItem is HostEntry sel && HostList.Items.Contains(sel)
                    ? sel : HostList.Items[0]));
                e.Handled = true;
                break;
            case Key.Escape:
                FilterBox.Clear();
                if (_active is not null && _sessions.TryGetValue(_active, out var s)) FocusTerminal(s);
                else HostList.Focus();
                e.Handled = true;
                break;
        }
    }

    private void Window_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        var ctrl = Keyboard.Modifiers.HasFlag(ModifierKeys.Control);
        var shift = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift);

        // While a terminal has focus, only Ctrl+Shift shortcuts and Ctrl+PgUp/PgDn belong to the app;
        // Ctrl+K, Ctrl+Tab etc. go to the shell. WPF reports no focused element while the hosted
        // terminal window has focus, but the key event still comes from inside the terminal control.
        Session? focused = null;
        var inTerminal = _active is not null && _sessions.TryGetValue(_active, out focused)
                         && e.OriginalSource is DependencyObject src
                         && (src == focused.Terminal || focused.Terminal.IsAncestorOf(src));
        // WPF would turn Tab into focus navigation (jumping to the filter box) before the hosted
        // terminal window ever sees it, so feed it to the shell ourselves.
        if (inTerminal && e.Key == Key.Tab && !Keyboard.Modifiers.HasFlag(ModifierKeys.Alt))
        {
            focused!.SendInput(shift ? "\x1b[Z" : "\t");
            e.Handled = true;
            return;
        }

        if (!ctrl) return;

        if (inTerminal && shift && !Keyboard.Modifiers.HasFlag(ModifierKeys.Alt) && e.Key is (Key.C or Key.V))
        {
            if (e.Key == Key.C) focused!.Copy();
            else focused!.Paste();
            e.Handled = true;
            return;
        }

        switch (e.Key)
        {
            case Key.Tab when !inTerminal:
                Cycle(shift ? -1 : 1);
                e.Handled = true;
                break;
            case Key.PageDown when !shift:
                Cycle(1);
                e.Handled = true;
                break;
            case Key.PageUp when !shift:
                Cycle(-1);
                e.Handled = true;
                break;
            case Key.K when shift || !inTerminal:
                FilterBox.Focus();
                FilterBox.SelectAll();
                e.Handled = true;
                break;
            case Key.W when shift && _active is not null:
                Disconnect(_active);
                e.Handled = true;
                break;
        }
    }

    /// <summary>
    /// Sends wheel turns over the terminal to the remote program when it wants them, and handles
    /// right-click (copy the selection, or paste) in place of the control's own broken paste.
    /// </summary>
    private void OnThreadFilterMessage(ref MSG msg, ref bool handled)
    {
        if (handled || msg.message is not (Native.WM_MOUSEWHEEL or Native.WM_RBUTTONDOWN)) return;
        if (_active is null || !_sessions.TryGetValue(_active, out var s) || !s.OwnsWindow(msg.hwnd)) return;

        if (msg.message == Native.WM_RBUTTONDOWN)
        {
            // Programs that asked for mouse reports get the click themselves; Shift overrides.
            if (s.Modes.MouseReporting && !Keyboard.Modifiers.HasFlag(ModifierKeys.Shift)) return;
            if (!s.Copy()) s.Paste();
            handled = true;
            return;
        }

        var wParam = (long)msg.wParam;
        var lParam = (long)msg.lParam;
        var delta = (short)((wParam >> 16) & 0xFFFF);
        var shift = (wParam & 0x0004) != 0; // MK_SHIFT
        handled = s.HandleWheel(delta, shift, (short)(lParam & 0xFFFF), (short)((lParam >> 16) & 0xFFFF));
    }

    private void Reconnect_Click(object sender, RoutedEventArgs e)
    {
        if (_active is not null) Reconnect(_active);
    }

    /// <summary>Per-host context menu, built on demand for the item under the cursor.</summary>
    private void HostList_ContextMenuOpening(object sender, ContextMenuEventArgs e)
    {
        var item = ItemsControl.ContainerFromElement(HostList, (DependencyObject)e.OriginalSource) as ListBoxItem;
        if (item?.DataContext is not HostEntry h) { e.Handled = true; return; }

        var open = _sessions.ContainsKey(h);
        var menu = new ContextMenu();
        MenuItem Add(string header, bool enabled, Action act)
        {
            var mi = new MenuItem { Header = header, IsEnabled = enabled };
            mi.Click += (_, _) => act();
            menu.Items.Add(mi);
            return mi;
        }
        Add(open && h.State != SessionState.Exited ? "Show" : "Connect", true, () => Connect(h));
        Add("Reconnect", open, () => Reconnect(h));
        Add("Disconnect", open, () => Disconnect(h));
        HostList.ContextMenu = menu;
    }

    private void Reload_Click(object sender, RoutedEventArgs e)
    {
        EnsureWatcher();
        ReloadHosts();
    }

    private void OpenConfig_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            Directory.CreateDirectory(SshConfig.ConfigDir);
            if (!File.Exists(SshConfig.ConfigPath))
                File.WriteAllText(SshConfig.ConfigPath,
                    "# Each Host entry appears in SSH Deck's sidebar.\n" +
                    "#\n" +
                    "# Host example\n" +
                    "#     HostName example.com\n" +
                    "#     User me\n" +
                    "#     Port 22\n" +
                    "#     IdentityFile ~/.ssh/id_ed25519\n");
            EnsureWatcher();
            Process.Start(new ProcessStartInfo("notepad.exe", $"\"{SshConfig.ConfigPath}\"") { UseShellExecute = true });
        }
        catch (Exception ex)
        {
            MessageBox.Show(this, ex.Message, "Couldn't open ssh config", MessageBoxButton.OK, MessageBoxImage.Warning);
        }
    }
}
