#!/usr/bin/env bash
# Builds Jabberwrite and its installers for this platform into dist/. On Windows, run it in Git Bash.
# Needs cargo-packager: cargo install cargo-packager --version 0.11.8 --locked
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
out=target/packages
rm -rf "$out" dist
mkdir -p dist

cargo build --release
package() {
  cargo packager --release --formats "$1"
}

# These names are part of the release: the README, PKGBUILD and scripts/latest-json.mjs use them.
name="Jabberwrite_$version"
case "$(uname -s)" in
  Linux)
    # cargo-packager would download this file too, but make it executable only for its owner, which
    # appimagetool refuses.
    tools="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage"
    mkdir -p "$tools"
    curl -fsSL -o "$tools/AppRun-x86_64" \
      https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64
    echo "f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f  $tools/AppRun-x86_64" | sha256sum -c -
    chmod 755 "$tools/AppRun-x86_64"
    package deb,appimage
    mv "$out/jabberwrite_${version}_amd64.deb" "dist/${name}_amd64.deb"
    mv "$out/jabberwrite_${version}_x86_64.AppImage" "dist/${name}_amd64.AppImage"
    ;;
  Darwin)
    package app,dmg
    mv "$out/Jabberwrite_${version}_aarch64.dmg" "dist/${name}_aarch64.dmg"
    # For the in-app updater.
    tar -czf "dist/${name}_aarch64.app.tar.gz" -C "$out" Jabberwrite.app
    ;;
  *)
    package nsis
    mv "$out/jabberwrite_${version}_x64-setup.exe" "dist/${name}_x64-setup.exe"
    ;;
esac
ls -l dist
