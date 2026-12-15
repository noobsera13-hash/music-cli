#!/usr/bin/env sh
# Build and install music-cli in a native Termux session.
set -eu

die() { printf '%s\n' "$*" >&2; exit 1; }
usage() { printf 'Usage: sh scripts/build-termux.sh [--no-install] [--name NAME]\n'; }

install_binary=true
name=music
while [ "$#" -gt 0 ]; do
    case "$1" in
        --no-install) install_binary=false ;;
        --name)
            [ "$#" -ge 2 ] || die 'Usage: --name NAME'
            name=$2
            shift
            ;;
        -h|--help) usage; exit 0 ;;
        *) die "Unknown option: $1" ;;
    esac
    shift
done
case "$name" in
    ''|[-_]*|*[!a-zA-Z0-9_-]*) die "Invalid command name: $name" ;;
esac

prefix=${PREFIX:-}
case "$prefix" in
    /*) ;;
    *) die 'Run this script in Termux with its PREFIX set.' ;;
esac
bin_dir="$prefix/bin"
[ "$(command -v pkg || :)" = "$bin_dir/pkg" ] || die 'Run this script in the native Termux shell with $PREFIX/bin in PATH.'

missing=
for tool in cargo rustc clang pkg-config sha256sum install grep sed; do
    command -v "$tool" >/dev/null 2>&1 && continue
    case "$tool" in
        cargo|rustc) package=rust ;;
        sha256sum|install) package=coreutils ;;
        *) package=$tool ;;
    esac
    case " $missing " in
        *" $package "*) ;;
        *) missing="$missing $package" ;;
    esac
done
[ -z "$missing" ] || die "Install missing dependencies: pkg install$missing"

host=$(rustc -vV | sed -n 's/^host: //p')
case "$host" in
    *-linux-android|*-linux-androideabi) ;;
    *) die "Rust host $host is not Android. Use the native toolchain: pkg install rust" ;;
esac

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
build_dir=${CARGO_TARGET_DIR:-target}
CC="${CC:-clang}" cargo build --profile termux --locked --target "$host" --target-dir "$build_dir" \
    --config "target.$host.linker=\"clang\""
binary="$build_dir/$host/termux/term-player"
[ -x "$binary" ] || die "Build finished but $binary is missing."
case "$binary" in /*) ;; *) binary="$root/$binary" ;; esac
"$binary" --version

if "$install_binary"; then
    dest="$bin_dir/$name"
    marker="$dest.music-cli.sha256"
    lock="$marker.lock"
    mkdir "$lock" || die "Cannot acquire installation lock: $lock"
    trap 'rm -f -- "$lock/player" "$lock/owner"; rmdir -- "$lock"' 0
    trap 'exit 1' HUP INT TERM

    resolved=$(command -v "$name" || :)
    [ -z "$resolved" ] || [ "$resolved" = "$dest" ] ||
        die "Command $name is already taken. Choose a free name with --name."
    [ ! -L "$marker" ] || die "Installation metadata path is a link: $marker"
    [ ! -e "$marker" ] || [ -f "$marker" ] || die "Installation metadata path is occupied: $marker"
    old_digest=
    if [ -e "$dest" ] || [ -L "$dest" ]; then
        [ -f "$dest" ] && [ ! -L "$dest" ] && [ -f "$marker" ] ||
            die "Cannot verify ownership of $dest. Choose a free name with --name."
        old_sum=$(sha256sum < "$dest")
        old_digest=${old_sum%% *}
        grep -Fxq "$old_digest" "$marker" ||
            die "Cannot verify ownership of $dest. Choose a free name with --name."
    fi

    install -m 755 "$binary" "$lock/player"
    sum=$(sha256sum < "$lock/player")
    digest=${sum%% *}
    printf '%s\n' "$digest" > "$lock/owner"
    if [ -n "$old_digest" ] && [ "$old_digest" != "$digest" ]; then
        printf '%s\n' "$old_digest" >> "$lock/owner"
    fi
    mv -f -- "$lock/owner" "$marker"
    mv -f -- "$lock/player" "$dest"
    printf 'Installed: %s\nSHA-256: %s\n' "$dest" "$digest"
else
    printf 'Binary: %s\n' "$binary"
fi

printf '%s\n' 'Audio: pkg install pulseaudio; pulseaudio --start' \
    'Background playback: run termux-wake-lock before music and termux-wake-unlock when done.'
