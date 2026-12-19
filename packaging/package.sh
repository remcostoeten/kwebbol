#!/usr/bin/env bash
set -euo pipefail

: "${SYSTEM:?}" "${VERSION:?}" "${PROGRAM:?}"
name="kwebbol-$VERSION-$SYSTEM"
work="$(mktemp -d)"
trap 'rm -rf "${work:?}"' EXIT
mkdir -p dist

package_linux() {
  local root="$work/$name"
  install -Dm755 "$PROGRAM" "$root/bin/kwebbol"
  install -Dm644 packaging/linux/kwebbol.desktop "$root/share/applications/kwebbol.desktop"
  install -Dm644 assets/kwebbol.png "$root/share/icons/hicolor/256x256/apps/kwebbol.png"
  install -Dm644 assets/kwebbol.svg "$root/share/icons/hicolor/scalable/apps/kwebbol.svg"
  install -Dm644 LICENSE "$root/share/licenses/kwebbol/LICENSE"
  tar -C "$work" -czf "dist/$name.tar.gz" "$name"
}

package_macos() {
  local app="$work/disk/Kwebbol.app" icons="$work/kwebbol.iconset" size
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" packaging/macos/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" packaging/macos/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$icons" -o "$app/Contents/Resources/kwebbol.icns"
  cp "$PROGRAM" "$app/Contents/MacOS/kwebbol"
  sed "s/@VERSION@/${VERSION%%-*}/" packaging/macos/Info.plist > "$app/Contents/Info.plist"
  codesign --force --sign - "$app"
  codesign --verify --strict "$app"
  ln -s /Applications "$work/disk/Applications"
  hdiutil create -volname Kwebbol -srcfolder "$work/disk" -format UDZO "dist/$name.dmg"
}

package_windows() {
  mkdir -p "$work/$name"
  cp "$PROGRAM" "$work/$name/Kwebbol.exe"
  (cd "$work" && 7z a -tzip "$name.zip" "$name" >/dev/null)
  cp "$work/$name.zip" "dist/$name.zip"
}

case "$SYSTEM" in
  linux-*) package_linux ;;
  macos-*) package_macos ;;
  windows-*) package_windows ;;
  *) echo "unknown system: $SYSTEM" >&2; exit 1 ;;
esac
