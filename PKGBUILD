pkgname=music-cli
pkgver=0.2.0
pkgrel=1
pkgdesc="Hi-Res terminal audio player with visualizations, lyrics, and streaming"
arch=('x86_64' 'aarch64')
url="https://github.com/noobsera13-hash/music-cli"
license=('unknown')
depends=('alsa-lib')
makedepends=('cargo' 'pkgconf')
optdepends=('yt-dlp: YouTube Music streaming and track downloads')
source=("$pkgname-$pkgver.tar.gz::https://github.com/noobsera13-hash/music-cli/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('af17e76a40e4d280c9604d671f8a9ff2b068e83c4ab3ef85b5f28e6637001a1f')

_rust_target="$CARCH-unknown-linux-gnu"

prepare() {
  cd "$srcdir/music-cli-$pkgver"
  cargo fetch --locked --target "$_rust_target"
}

build() {
  cd "$srcdir/music-cli-$pkgver"
  cargo build --release --frozen
}

package() {
  cd "$srcdir/music-cli-$pkgver"

  install -Dm755 target/release/term-player "$pkgdir/usr/bin/music"
  install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
}
