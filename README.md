# smolws

smolws runs persistent microVM workspaces on Linux on top of
[smolvm](https://github.com/smol-machines/smolvm) (libkrun/KVM). It is a shell script, with an
optional desktop app.

Each workspace is a microVM with its own kernel. All smolvm state (disks, images, the machine
database) lives in one LUKS2-encrypted vault file that is mounted only while unlocked. smolws starts
the VMs inside a network namespace whose only exit is a WireGuard interface, and drops anything
else: LAN, host services, Tailscale and any traffic outside the VPN (a kill switch).

![The smolws desktop app: vaults on the left, a running workspace with live CPU and memory history](docs/screenshot.png)

## Requirements

- Linux with `/dev/kvm`, `cryptsetup`, `nftables`, `iptables`, `setpriv` (util-linux), `socat`
- smolvm: `curl -sSL https://smolmachines.com/install.sh | bash -s -- --no-modify-path`
- A WireGuard interface carrying the default route (default name `wg0`)
- `sudo` for `cryptsetup`, `mount` and entering the namespace
- For the desktop app: a system tray that speaks StatusNotifierItem (KDE Plasma, or GNOME with the
  AppIndicator extension) to run it in the background; Rust 1.88 or newer only to build it from
  source

## Download

The install script downloads the latest release and checks its sha256. It installs `smolws` and
`smolws-gui` into `~/.local/bin`, then installs and starts the `smolws-netns` service with sudo:

```bash
curl -fsSL https://raw.githubusercontent.com/l3sni/smolws/main/install.sh | sh
```

[install.sh](install.sh) is short enough to read first. Settings go before `sh`, as in
`curl ... | SMOLWS_VPN_IF=wg1 sh`: `SMOLWS_DRY_RUN=1` prints the sudo commands instead of running
them, `SMOLWS_NO_SYSTEM=1` skips them, `SMOLWS_VPN_IF` sets the WireGuard interface, and
`SMOLWS_VERSION=v0.1.1` installs a specific release. If the service already runs, the script leaves
it running and says how to restart it.

To remove smolws again:

```bash
curl -fsSL https://raw.githubusercontent.com/l3sni/smolws/main/install.sh | sh -s -- --uninstall
```

It removes `smolws`, `smolws-gui`, their desktop and autostart entries, and the `smolws-netns`
service. It refuses while a workspace runs, because stopping the service cuts their network, so
lock your vaults first. Your vaults and smolvm stay; delete `~/.local/share/smolws` yourself if you
want the data gone. `SMOLWS_DRY_RUN=1` lists everything it would remove. The release bundle has
`install.sh` too, so `sh install.sh --uninstall` also works offline from an unpacked download.

To do it by hand, the [latest release](https://github.com/l3sni/smolws/releases/latest) has
`smolws-VERSION-x86_64-linux.tar.gz`: the scripts (including `install.sh`), the systemd unit, a
prebuilt `smolws-gui` for x86_64 Linux (glibc 2.35 or newer), its desktop file, this README and the
license. GitHub Actions builds it from the tagged source. With curl, which follows `releases/latest`
to the newest tag:

```bash
tag=$(curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/l3sni/smolws/releases/latest); tag=${tag##*/}
f=smolws-${tag#v}-x86_64-linux.tar.gz
curl -fsSLO "https://github.com/l3sni/smolws/releases/download/$tag/$f"
curl -fsSLO "https://github.com/l3sni/smolws/releases/download/$tag/$f.sha256"
sha256sum -c "$f.sha256" && tar -xzf "$f" && cd "${f%.tar.gz}"
```

Or with the GitHub CLI:

```bash
gh release download -R l3sni/smolws -p 'smolws-*-x86_64-linux.tar.gz*'
sha256sum -c smolws-*-x86_64-linux.tar.gz.sha256
tar -xzf smolws-*-x86_64-linux.tar.gz && cd smolws-*-x86_64-linux
```

Then run the install steps below from that folder. For the desktop app, install the prebuilt
binary instead of building it:

```bash
install -Dm755 smolws-gui ~/.local/bin/smolws-gui
install -Dm644 smolws-gui.desktop ~/.local/share/applications/smolws-gui.desktop
```

## Install

```bash
ln -s "$PWD/smolws" ~/.local/bin/smolws
sudo install -m 755 smolws-netns /usr/local/sbin/smolws-netns
sudo install -m 644 smolws-netns.service /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now smolws-netns
```

For another WireGuard interface name, add a drop-in (`sudo systemctl edit smolws-netns`):

```ini
[Service]
Environment=SMOLWS_VPN_IF=wg1
```

### Desktop app from source

```bash
cd gui
cargo build --release
install -Dm755 target/release/smolws-gui ~/.local/bin/smolws-gui
install -Dm644 smolws-gui.desktop ~/.local/share/applications/smolws-gui.desktop
```

To start it in the tray at login, copy the desktop file to `~/.config/autostart/` and change its
`Exec` line to `smolws-gui --hidden`.

## Usage

```bash
smolws init 25G            # create the vault (asks for a new passphrase)
smolws new dev --net       # Debian trixie workspace, network = VPN only
smolws shell dev           # start if needed, open a shell
smolws exec --name dev -- apt-get install -y git
smolws ls
smolws lock                # stop all workspaces, unmount, close the vault
smolws unlock              # open it again
```

Any other `smolvm machine` subcommand passes through with the vault's `--state-dir`
(`start`, `stop`, `cp`, `rm`, `update`, `checkpoint`, ...).

### Vaults

One vault holds any number of workspaces behind one passphrase. For separate passphrases, use
separate vaults; `-V NAME` (or `SMOLWS_VAULT=NAME`) selects one, `default` otherwise.

```bash
smolws vaults                  # list vaults: state, size, used
smolws -V work init 10G        # second vault with its own passphrase
smolws -V work new web --net
smolws -V work shell web
smolws grow +10G               # enlarge an unlocked vault; asks for its passphrase, VMs keep running
smolws passwd                  # change a vault's passphrase
```

Vaults cannot shrink. Back up the LUKS header once
(`sudo cryptsetup luksHeaderBackup ~/.local/share/smolws/vault.img --header-backup-file vault.hdr`):
a damaged header makes the vault unrecoverable even with the passphrase.

### Reaching a service in a workspace

The host and the LAN cannot reach a workspace. `smolws new --net` adds `--auto-ports`, which
publishes listening guest ports (>= 1024) on the VPN namespace's own loopback only. `forward`
exposes one of them on the host's `127.0.0.1` while it runs. Any TCP protocol works (HTTP, SSH,
databases, ...); UDP does not.

```bash
smolws forward dev 8080          # 127.0.0.1:8080 -> dev:8080, Ctrl+C to stop
smolws forward dev 2222          # ssh: first `smolws update --name dev -p 2222:22` (stopped VM),
                                 # since ports < 1024 are not auto-published; then ssh -p 2222 root@127.0.0.1
smolws forward dev 9000:3000     # host 9000 -> guest 3000
```

Both relays (`socat`) run as your user; smolws uses `sudo` only to enter the namespace. Older
workspaces need `smolws stop --name X && smolws update --name X --auto-ports` once.

### GUI programs from a workspace

`gui` runs a program in the workspace with its windows on the host's X display (`ssh -X` as
root through the `forward NAME 2222` relay above, which must be running; `-p PORT` for another
one). The guest needs `openssh-server` with `X11Forwarding yes`, `xauth`, and the program's X/GL
libraries (for egui/winit apps: `libegl1 libgl1-mesa-dri libxkbcommon-x11-0`). It runs in a bash
login shell, so `~/.local/bin` is on PATH; the command returns when its windows close.

```bash
smolws gui dev xterm
smolws gui dev -p 2223 xterm
```

X11 forwarding lets guest programs see and send input to your host's X server, so the VM is less
isolated while one runs.

### Reading markdown

`md` runs [go-grip](https://github.com/chrishrb/go-grip) in the workspace and opens the page in
the host browser through a forward on the same port (default 6419, `-p` for another; it must be
free on the host). The page looks like GitHub's, renders mermaid and math, and reloads when the file
is saved; a folder gets a file listing. PATH is relative to `/root`. Ctrl+C stops go-grip and the
forward. It needs `--auto-ports` (see above) and go-grip in the guest:
`GOBIN=/root/.local/bin go install github.com/chrishrb/go-grip@latest`.

```bash
smolws md dev notes.md           # one file
smolws md dev Proj/foo           # a folder (README.md rendered below the listing)
```

For the terminal, `glow` (`GOBIN=/root/.local/bin go install github.com/charmbracelet/glow/v2@latest`)
works in `smolws shell`: `glow -p notes.md`, or `glow` alone to browse.

### Watching a workspace's traffic

`capture` runs `tcpdump` on the guest's `eth0` and streams it live into Wireshark on the host
(needs `tcpdump` in the guest and membership in the `wireshark` group). Extra words are a
tcpdump filter. With stdout redirected it writes the pcap instead. Closing Wireshark or Ctrl+C
stops the capture in the guest too.

```bash
smolws capture dev                    # everything, live in Wireshark
smolws capture dev not port 22        # with a capture filter
smolws capture dev -i lo              # another guest interface (default eth0; also `any`)
smolws capture dev port 443 > dev.pcap   # to a file, Ctrl+C to stop
```

### Using the desktop app

`smolws-gui` shows every vault and its workspaces, with live CPU and memory history for running
ones. Every button runs the `smolws` command, so the app and the terminal never disagree:

- vaults: create, unlock, lock, grow, change passphrase
- workspaces: create, start, stop, pause, resume, resize, delete, logs, open a shell in a terminal
- click a published port to forward it to the same host port, or forward any port; Markdown
  previews; refused outbound connections; image cache and prune

It lives in the system tray: closing the window hides it while forwards keep running, and the
tray's Quit stops every forward and preview it started. Without a tray, closing the window quits.
The app hands passphrases to `smolws` on stdin and clears them once sent; it stores nothing.

### Settings

| Variable | Default | Meaning |
|---|---|---|
| `SMOLWS_HOME` | `~/.local/share/smolws` | root for vaults (`default` here, others in `vaults/NAME`) |
| `SMOLWS_VAULT` | `default` | vault used when `-V` is not given |
| `SMOLWS_IMAGE` | `debian:trixie` | image for `smolws new` without `--image` |
| `SMOLWS_VPN_IF` | `wg0` | WireGuard interface (environment of `smolws-netns.service`) |
| `SMOLWS_BIN` | `smolws` | the `smolws` command the desktop app runs |
| `SMOLWS_TERMINAL` | `x-terminal-emulator -e` | terminal the desktop app opens shells in, e.g. `konsole -e`, `kitty`, `gnome-terminal --` |

## Network layout

```
VM ── smolvm process ── netns "smolws" (10.200.0.2) ── veth smolws0 (10.200.0.1) ── NAT ── wg0 ── VPN
                                                                └── anything else: dropped
```

## Threat model

smolws protects workspace data at rest (locked vault, stolen disk) and isolates workloads from the host,
the LAN and each other. It does not protect an unlocked vault or running VMs from root on the host.
Workspaces share the host's VPN tunnel and exit IP.

## License

smolws is free software under the [GNU General Public License v3.0 or later](LICENSE).

The desktop app bundles [Instrument Sans](https://github.com/Instrument/instrument-sans) and
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) (SIL Open Font License 1.1) and
[Lucide](https://lucide.dev) icons (ISC); their licenses are next to them in `gui/assets/`.
