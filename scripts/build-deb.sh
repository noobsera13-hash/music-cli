#!/usr/bin/env sh
# Build the native Debian package on a Debian-compatible system.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
for tool in cargo pkg-config dpkg dpkg-deb dpkg-shlibdeps install awk; do
    command -v "$tool" >/dev/null 2>&1 || {
        printf 'Missing %s. Install Rust and run: sudo apt install build-essential pkg-config libasound2-dev dpkg-dev\n' "$tool" >&2
        exit 1
    }
done
pkg-config --exists alsa || { printf 'Install libasound2-dev to compile audio output.\n' >&2; exit 1; }

target=${CARGO_TARGET_DIR:-"$root/target"}
case "$target" in /*) ;; *) target="$root/$target" ;; esac
version=${DEB_VERSION:-$(awk '/^version = "/ { gsub(/"/, "", $3); print $3; exit }' Cargo.toml)}
dpkg --validate-version "$version"
arch=$(dpkg --print-architecture)
out=${1:-"$target/deb"}
mkdir -p "$out"
out=$(CDPATH= cd -- "$out" && pwd)
stage=$(mktemp -d "$out/.package.XXXXXXXX")
trap 'rm -rf -- "$stage"' 0
trap 'exit 1' HUP INT TERM

CARGO_TARGET_DIR="$target" cargo build --locked --release --bin term-player
install -Dm755 "$target/release/term-player" "$stage/package/usr/bin/music"
install -Dm644 LICENSE "$stage/package/usr/share/doc/music-cli/copyright"
mkdir -p "$stage/debian" "$stage/package/DEBIAN"
cat > "$stage/debian/control" <<'EOF'
Source: music-cli
Section: sound
Priority: optional
Maintainer: music-cli contributors <noobsera13-hash@users.noreply.github.com>

Package: music-cli
Architecture: any
Description: Terminal music player
EOF
deps=$(cd "$stage" && dpkg-shlibdeps -O -e package/usr/bin/music)
cat > "$stage/package/DEBIAN/control" <<EOF
Package: music-cli
Version: $version
Architecture: $arch
Section: sound
Priority: optional
Maintainer: music-cli contributors <noobsera13-hash@users.noreply.github.com>
Depends: ${deps#shlibs:Depends=}
Description: Terminal music player
 Local media, internet radio and streaming sources in a terminal interface.
EOF
name="music-cli_${version}_${arch}.deb"
dpkg-deb --root-owner-group --build "$stage/package" "$stage/$name"
mv -f -- "$stage/$name" "$out/$name"
printf 'Package: %s\n' "$out/$name"
