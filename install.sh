#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Installs the latest smolws release:
#   curl -fsSL https://raw.githubusercontent.com/l3sni/smolws/main/install.sh | sh
#
# Settings (environment):
#   SMOLWS_VERSION=v0.1.1   a specific release instead of the latest
#   SMOLWS_PREFIX=DIR       where smolws and smolws-gui go (default ~/.local: bin/, share/applications/)
#   SMOLWS_VPN_IF=NAME      WireGuard interface for the kill switch (default wg0), saved in a drop-in
#   SMOLWS_NO_SYSTEM=1      skip the sudo part (smolws-netns and its systemd service)
#   SMOLWS_DRY_RUN=1        print the sudo commands instead of running them
#
# Everything runs inside main, called on the last line, so a truncated download runs nothing.
set -eu

REPO=l3sni/smolws

say() { printf 'smolws-install: %s\n' "$*"; }
die() { say "$*" >&2; exit 1; }

# Privileged commands go through here so SMOLWS_DRY_RUN can show them instead.
priv() {
	if [ "${SMOLWS_DRY_RUN:-}" = 1 ]; then
		printf '  would run: sudo %s\n' "$*"
	else
		sudo "$@"
	fi
}

# glibc version as a comparable integer (2.35 -> 235); 0 when unknown (musl, missing ldd).
glibc_version() {
	v=$(ldd --version 2>/dev/null | sed -n '1s/.* \([0-9][0-9]*\)\.\([0-9][0-9]*\)$/\1 \2/p')
	[ -n "$v" ] || { echo 0; return; }
	echo $((${v%% *} * 100 + ${v#* }))
}

main() {
	[ "$(uname -s)" = Linux ] || die "smolws needs Linux"
	[ "$(uname -m)" = x86_64 ] || die "the release has x86_64 binaries only; build from source on $(uname -m)"
	for c in curl tar sha256sum install; do
		command -v "$c" >/dev/null || die "missing $c"
	done

	prefix="${SMOLWS_PREFIX:-$HOME/.local}"
	tag="${SMOLWS_VERSION:-}"
	if [ -z "$tag" ]; then
		# releases/latest redirects to the newest tag's page.
		tag=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest")
		tag=${tag##*/}
	fi
	case "$tag" in v[0-9]*) ;; *) die "could not find the latest release (got '$tag')" ;; esac
	name="smolws-${tag#v}-x86_64-linux"

	tmp=$(mktemp -d)
	trap 'rm -rf "$tmp"' EXIT
	say "downloading $name"
	base="https://github.com/$REPO/releases/download/$tag"
	curl -fsSL -o "$tmp/$name.tar.gz" "$base/$name.tar.gz" ||
		die "could not download $name.tar.gz (is $tag a release?)"
	curl -fsSL -o "$tmp/$name.tar.gz.sha256" "$base/$name.tar.gz.sha256" ||
		die "could not download $name.tar.gz.sha256"
	(cd "$tmp" && sha256sum -c --quiet "$name.tar.gz.sha256") || die "checksum mismatch; nothing installed"
	tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
	src="$tmp/$name"

	install -Dm755 "$src/smolws" "$prefix/bin/smolws"
	say "installed $prefix/bin/smolws"
	if [ "$(glibc_version)" -ge 235 ]; then
		install -Dm755 "$src/smolws-gui" "$prefix/bin/smolws-gui"
		install -Dm644 "$src/smolws-gui.desktop" "$prefix/share/applications/smolws-gui.desktop"
		say "installed $prefix/bin/smolws-gui and its desktop entry"
	else
		say "skipped the desktop app: the prebuilt binary needs glibc 2.35 or newer (build it from gui/)"
	fi

	if [ "${SMOLWS_NO_SYSTEM:-}" = 1 ]; then
		say "skipped smolws-netns (SMOLWS_NO_SYSTEM=1); see the README to install it"
	else
		say "installing smolws-netns and its service (needs sudo)"
		priv install -m 755 "$src/smolws-netns" /usr/local/sbin/smolws-netns
		priv install -m 644 "$src/smolws-netns.service" /etc/systemd/system/smolws-netns.service
		if [ -n "${SMOLWS_VPN_IF:-}" ]; then
			dropin=/etc/systemd/system/smolws-netns.service.d/vpn-if.conf
			printf '[Service]\nEnvironment=SMOLWS_VPN_IF=%s\n' "$SMOLWS_VPN_IF" >"$tmp/vpn-if.conf"
			priv install -Dm644 "$tmp/vpn-if.conf" "$dropin"
		fi
		priv systemctl daemon-reload
		if systemctl is-active --quiet smolws-netns 2>/dev/null; then
			# Restarting tears down the namespace under running VMs; leave that to the user.
			say "smolws-netns is already running; restart it when no workspace runs: sudo systemctl restart smolws-netns"
		else
			priv systemctl enable --now smolws-netns
		fi
	fi

	missing=""
	for c in smolvm cryptsetup socat nft iptables setpriv; do
		command -v "$c" >/dev/null 2>&1 || [ -x "/usr/sbin/$c" ] || missing="$missing $c"
	done
	[ -z "$missing" ] || say "still needed:$missing (smolvm: curl -sSL https://smolmachines.com/install.sh | bash -s -- --no-modify-path)"
	case ":$PATH:" in *":$prefix/bin:"*) ;; *) say "add $prefix/bin to your PATH" ;; esac
	say "done: $tag. Next: smolws init 25G && smolws new dev --net && smolws shell dev"
}

main "$@"
