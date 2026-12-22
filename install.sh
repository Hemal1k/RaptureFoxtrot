#!/bin/sh
# Installs Rapture Foxtrot for the current user on Linux:
#   ./install.sh              install (the ready programs of the download, or built from the source)
#   ./install.sh --uninstall  remove the programs (profiles and settings stay)
# Programs go to ~/.local/lib/rapture-foxtrot. Only the udev rule that lets the
# user open the keyboard needs the administrator (asked for by pkexec).
# Needs GTK 4 (4.12 or newer); to build from the source also Rust, a C compiler and pkg-config.
set -eu
cd "$(dirname "$0")"

id=io.github.hemal1k.RaptureFoxtrot
data=${XDG_DATA_HOME:-$HOME/.local/share}
config=${XDG_CONFIG_HOME:-$HOME/.config}
lib=$HOME/.local/lib/rapture-foxtrot
bin=$HOME/.local/bin
desktop=$data/applications/$id.desktop
rule=/etc/udev/rules.d/70-rapture-foxtrot.rules

stop() {
    # politely over its socket; it answers "ok" and ends
    if [ -x "$lib/foxtrot" ]; then "$lib/foxtrot" stop >/dev/null 2>&1 || true; fi
    # a new one refuses to start until the old one is gone
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        pgrep -u "$(id -u)" -x foxtrotd >/dev/null || break
        sleep 0.3
    done
}

if [ "${1:-}" = --uninstall ]; then
    stop
    rm -f "$lib/foxtrot" "$lib/foxtrotd" "$lib/foxtrot-gui"
    [ ! -d "$lib" ] || rmdir "$lib"
    rm -f "$bin/foxtrot" "$bin/foxtrot-gui" "$desktop" "$config/autostart/$id.Daemon.desktop"
    for s in 16 24 32 48 64 128 256; do
        rm -f "$data/icons/hicolor/${s}x$s/apps/$id.png"
    done
    if [ -e "$rule" ]; then
        pkexec rm -f "$rule" || echo "Kept: $rule"
    fi
    echo "Removed. Profiles and settings stay in: $data/Rapture Foxtrot"
    exit 0
fi

if [ -x bin/foxtrotd ] && [ -x bin/foxtrot ] && [ -x bin/foxtrot-gui ]; then
    # the download with ready programs (rapture-foxtrot-<version>-linux-x86_64.tar.gz)
    built=bin
else
    # rustup without a default toolchain: take the first installed one
    if ! cargo --version >/dev/null 2>&1 && command -v rustup >/dev/null; then
        RUSTUP_TOOLCHAIN=$(rustup toolchain list | sed -n '1{s/ .*//;p}')
        export RUSTUP_TOOLCHAIN
    fi
    cargo build --release --locked -p foxtrot-daemon -p foxtrot-cli -p foxtrot-gui
    built=target/release
fi

running=no
if [ -x "$lib/foxtrot" ] && "$lib/foxtrot" status >/dev/null 2>&1; then running=yes; fi
stop
mkdir -p "$lib" "$bin" "$data/applications"
for f in foxtrot foxtrotd foxtrot-gui; do
    install -m 755 "$built/$f" "$lib/$f"
done
ln -sf "$lib/foxtrot" "$bin/foxtrot"
ln -sf "$lib/foxtrot-gui" "$bin/foxtrot-gui"
sed "s|^Exec=.*|Exec=\"$lib/foxtrot-gui\"|" "linux/$id.desktop" >"$desktop"
for s in 16 24 32 48 64 128 256; do
    install -Dm 644 "assets/icon-$s.png" "$data/icons/hicolor/${s}x$s/apps/$id.png"
done
touch "$data/icons/hicolor"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$data/applications" || true
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true

if ! cmp -s linux/70-rapture-foxtrot.rules "$rule"; then
    echo "Access to the keyboard: the administrator password is needed once."
    pkexec sh -c 'install -m 644 "$1" "$2" && udevadm control --reload && udevadm trigger --action=change --subsystem-match=hidraw && udevadm settle' \
        sh "$PWD/linux/70-rapture-foxtrot.rules" "$rule" ||
        echo "Not installed: the app will not reach the keyboard without $rule" >&2
fi

if [ "$running" = yes ]; then
    setsid "$lib/foxtrotd" >/dev/null 2>&1 </dev/null &
fi
echo "Installed. Start \"Rapture Foxtrot\" from the application menu."
