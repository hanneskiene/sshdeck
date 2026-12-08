using System.ComponentModel;
using System.Runtime.CompilerServices;

namespace SshDeck;

public enum SessionState { Idle, Connecting, Connected, Exited }

/// <summary>One Host block from ~/.ssh/config, plus the live state of its session.</summary>
public sealed class HostEntry : INotifyPropertyChanged
{
    public HostEntry(string alias) => Alias = alias;

    public string Alias { get; }

    private string? _hostName, _user, _port;
    public string? HostName { get => _hostName; set { _hostName = value; Changed(); Changed(nameof(Subtitle)); } }
    public string? User { get => _user; set { _user = value; Changed(); Changed(nameof(Subtitle)); } }
    public string? Port { get => _port; set { _port = value; Changed(); Changed(nameof(Subtitle)); } }

    /// <summary>user@hostname:port, omitting whatever the config doesn't specify.</summary>
    public string Subtitle
    {
        get
        {
            var host = string.IsNullOrEmpty(HostName) ? Alias : HostName;
            var s = string.IsNullOrEmpty(User) ? host : $"{User}@{host}";
            if (!string.IsNullOrEmpty(Port) && Port != "22") s += $":{Port}";
            return s;
        }
    }

    private SessionState _state;
    public SessionState State { get => _state; set { if (_state == value) return; _state = value; Changed(); } }

    public event PropertyChangedEventHandler? PropertyChanged;
    private void Changed([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
