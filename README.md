<p align="center">
  <img src="linux/data/icons/128x128/sshdeck.png" width="96" alt="SSH Deck icon">
</p>

<h1 align="center">SSH Deck</h1>

<p align="center">
  Your <code>~/.ssh/config</code> hosts in a sidebar, each one click away from a terminal.<br>
  Native, fast and quiet. Available for Windows and Linux.
</p>

<p align="center">
  <img src="docs/screenshot.png" alt="SSH Deck: host sidebar with status dots next to an embedded terminal session">
</p>

## What it does

SSH Deck reads the `Host` entries from your ssh config and lists them in a sidebar. Click one (or hit Enter) and you get an embedded terminal running `ssh <alias>`. Every open session keeps running in the background, so you can jump between hosts without juggling tabs or windows.

There's nothing to set up. If `ssh myhost` works in your shell, it works in SSH Deck. Your keys, agent, `ProxyJump`, `IdentityFile` and everything else stay in your ssh config, where they already are.

- **Live host list.** Concrete `Host` aliases are read from `~/.ssh/config`, including `Include` files and globs. Wildcard patterns like `Host *.internal` are skipped. The list updates as soon as you save the config.
- **Status at a glance.** Each host has a dot: grey for idle, yellow while connecting, green once the server answers, red when the session ended.
- **One terminal per host.** Sessions stay alive while you look at another host. When one ends, a bar lets you reconnect with Enter.
- **Keyboard first.** Filter, connect and switch without touching the mouse.
- **Same look everywhere.** One dark palette across the sidebar, window chrome and terminal.

## Download

Grab the latest build from [**Releases**](https://github.com/hanneskiene/sshdeck/releases/latest):

- **Windows:** `SshDeck-windows-x64.exe` is a single self-contained exe. Download and run it; no .NET install needed.
- **Linux:** `sshdeck-linux-x86_64.tar.gz` contains a prebuilt binary. It needs GTK ≥ 4.14 and VTE ≥ 0.76 (GTK 4) from your distro, for example Arch, Fedora 40+ or Ubuntu 24.04+. Unpack it and run `./install.sh` to put it in `~/.local/bin` with a menu entry.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+K` | Filter hosts (`Ctrl+K` also works outside a terminal) |
| `Enter` | Connect to the selected host, or reconnect an ended session |
| `↑` / `↓` | Move through the list (switches between already open sessions) |
| `Ctrl+PgDn` / `Ctrl+PgUp` | Cycle through open sessions (`Ctrl+Tab` / `Ctrl+Shift+Tab` also work outside a terminal) |
| `Ctrl+Shift+W` | Close the current session |
| `Esc` (in filter) | Clear the filter and go back to the terminal |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy / paste (on Windows, right-click does too) |
| `Ctrl+Click` | Open a link in the terminal (Linux) |

While a terminal has focus, every other key (`Ctrl+K`, `Tab`, `Ctrl+Tab`, arrows, …) goes to the remote shell.

Right-click a host to connect, reconnect or disconnect it.

## Building on Linux

Written in Rust with **GTK 4** and **VTE**, the terminal engine behind GNOME Terminal and Ptyxis. It renders on the GPU, starts instantly and ships as a single ~500 KB binary. It uses the window manager's decorations, so it fits right in on tiling WMs like i3 and Sway.

**Requirements:** GTK ≥ 4.14, VTE ≥ 0.76 (GTK 4 build), an `ssh` client and a Rust toolchain.

```sh
# Arch
sudo pacman -S gtk4 vte4 openssh rust
# Debian / Ubuntu
sudo apt install libgtk-4-dev libvte-2.91-gtk4-dev openssh-client cargo
# Fedora
sudo dnf install gtk4-devel vte291-gtk4-devel openssh-clients cargo
```

Build and install for the current user (binary in `~/.local/bin`, plus a desktop entry and icon):

```sh
cd linux
./install.sh
```

Or just build and run it with `cargo run --release`.

## Building on Windows

A WPF app on .NET 9, using the Windows Terminal control ([EasyWindowsTerminalControl](https://github.com/mitchcapper/EasyWindowsTerminalControl)) for the terminal and the OpenSSH client that ships with Windows. On Windows 11 the title bar is tinted to match the app.

**Requirements:** Windows 10/11 with the OpenSSH client, and the [.NET 9 SDK](https://dotnet.microsoft.com/download).

```powershell
cd windows
dotnet publish -c Release -o publish
.\publish\SshDeck.exe
```

## Configuration

SSH Deck reads `~/.ssh/config` by default. To point it at another file, set `SSHDECK_CONFIG`. That file is also passed to ssh with `-F`:

```sh
SSHDECK_CONFIG=~/work/ssh_config sshdeck
```

"Edit config" in the sidebar opens the config in your default editor. If the file doesn't exist yet, it's created with a commented example.

Tip: if hosts that are offline leave you waiting, add a connect timeout:

```
Host *
    ConnectTimeout 10
```

## Repository layout

```
linux/     Rust + GTK 4 + VTE
windows/   C# + WPF + Windows Terminal control
docs/      screenshot
```

## License

[MIT](LICENSE)
