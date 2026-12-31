#!/usr/bin/env bash
set -euo pipefail

version=${1:?Pass the workspace version}
root=$(git rev-parse --show-toplevel)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"

app_dir="$work/AppDir"
install -Dm644 "$root/LICENSE" "$app_dir/usr/share/doc/player2_npc/LICENSE"
install -Dm644 "$root/mod/target/horizon-mod/player2_npc.hmod" "$app_dir/usr/share/player2_npc/player2_npc.hmod"
for size in 16 24 32 48 64 128 256 512; do
    install -Dm644 "$root/packaging/icons/${size}x${size}/player2_npc.png" \
        "$app_dir/usr/share/icons/hicolor/${size}x${size}/apps/player2_npc.png"
done
install -Dm644 "$root/packaging/player2_npc.svg" "$app_dir/usr/share/icons/hicolor/scalable/apps/player2_npc.svg"
desktop-file-validate "$root/packaging/player2_npc.desktop"

curl --fail --silent --show-error --location \
    https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage \
    -o linuxdeploy.AppImage
sha256sum --check <<'SUM'
c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  linuxdeploy.AppImage
SUM
chmod +x linuxdeploy.AppImage

image="Player2NPC-v${version}-linux-x86_64.AppImage"
# The bundled strip may not understand newer system libraries.
NO_STRIP=1 APPIMAGE_EXTRACT_AND_RUN=1 OUTPUT="$image" ./linuxdeploy.AppImage \
    --appdir "$app_dir" --executable "$root/target/release/player2_npc" \
    --desktop-file "$root/packaging/player2_npc.desktop" --icon-file "$root/packaging/player2_npc.svg" \
    --output appimage

"./$image" --appimage-extract > /dev/null
[[ "$(APPDIR="$work/squashfs-root" timeout 30s squashfs-root/AppRun --version)" == "Player 2 NPC $version" ]]
test -s squashfs-root/usr/share/doc/player2_npc/LICENSE
cmp "$root/mod/target/horizon-mod/player2_npc.hmod" squashfs-root/usr/share/player2_npc/player2_npc.hmod
desktop-file-validate squashfs-root/usr/share/applications/player2_npc.desktop

mkdir -p "$root/dist"
mv "$image" "$root/dist/"
