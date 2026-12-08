using System.IO;
using System.Text.RegularExpressions;

namespace SshDeck;

/// <summary>Minimal ~/.ssh/config reader: concrete Host aliases with HostName/User/Port.</summary>
public static class SshConfig
{
    public static string SshDir { get; } =
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".ssh");

    /// <summary>~/.ssh/config, or SSHDECK_CONFIG if set (also handed to ssh via -F).</summary>
    public static string? Override { get; } = Environment.GetEnvironmentVariable("SSHDECK_CONFIG") is { Length: > 0 } o
        ? Path.GetFullPath(o) : null;

    public static string ConfigPath { get; } = Override ?? Path.Combine(SshDir, "config");

    public static string ConfigDir => Path.GetDirectoryName(ConfigPath)!;

    public record HostInfo(string Alias, string? HostName, string? User, string? Port);

    public static List<HostInfo> Load()
    {
        var hosts = new List<HostInfo>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var visited = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        ParseFile(ConfigPath, hosts, seen, visited);
        return hosts;
    }

    private static void ParseFile(string path, List<HostInfo> hosts, HashSet<string> seen, HashSet<string> visited)
    {
        if (!File.Exists(path) || !visited.Add(Path.GetFullPath(path))) return;

        string[] lines;
        try { lines = File.ReadAllLines(path); }
        catch (IOException) { return; }
        catch (UnauthorizedAccessException) { return; }

        // Aliases of the Host block we're currently in, and the values collected for it.
        List<string> current = [];
        string? hostName = null, user = null, port = null;

        void Flush()
        {
            foreach (var a in current)
                if (seen.Add(a)) hosts.Add(new HostInfo(a, hostName, user, port));
            current = [];
            hostName = user = port = null;
        }

        foreach (var raw in lines)
        {
            var line = raw.Trim();
            if (line.Length == 0 || line.StartsWith('#')) continue;

            var m = Regex.Match(line, @"^(\S+?)\s*(?:=|\s)\s*(.*)$");
            if (!m.Success) continue;
            var key = m.Groups[1].Value.ToLowerInvariant();
            var value = m.Groups[2].Value.Trim();

            switch (key)
            {
                case "host":
                    Flush();
                    current = Tokenize(value)
                        .Where(a => a.IndexOfAny(['*', '?', '!']) < 0)
                        .ToList();
                    break;
                case "match":
                    Flush(); // Match blocks don't define selectable hosts
                    break;
                case "include":
                    Flush();
                    foreach (var pattern in Tokenize(value))
                        foreach (var file in ExpandInclude(pattern))
                            ParseFile(file, hosts, seen, visited);
                    break;
                // ssh uses the first value it sees for each keyword
                case "hostname": hostName ??= Unquote(value); break;
                case "user": user ??= Unquote(value); break;
                case "port": port ??= Unquote(value); break;
            }
        }
        Flush();
    }

    private static IEnumerable<string> ExpandInclude(string pattern)
    {
        pattern = Unquote(pattern);
        if (pattern.StartsWith('~'))
            pattern = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) + pattern[1..];
        if (!Path.IsPathRooted(pattern))
            pattern = Path.Combine(SshDir, pattern);

        var dir = Path.GetDirectoryName(pattern);
        var name = Path.GetFileName(pattern);
        if (dir is null || !Directory.Exists(dir)) return [];
        if (name.IndexOfAny(['*', '?']) < 0) return [pattern];
        try { return Directory.GetFiles(dir, name).OrderBy(f => f, StringComparer.Ordinal); }
        catch { return []; }
    }

    private static IEnumerable<string> Tokenize(string s)
    {
        foreach (Match m in Regex.Matches(s, "\"[^\"]*\"|\\S+"))
            yield return Unquote(m.Value);
    }

    private static string Unquote(string s) =>
        s.Length >= 2 && s[0] == '"' && s[^1] == '"' ? s[1..^1] : s;
}
