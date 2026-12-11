#!/bin/bash
# Build the .flatpak bundle with flatpak-builder. Run from the repo root:
#   bash installer/linux/build_flatpak.sh [build-dir]
#
# The manifest's git source commit is refreshed to the current checkout
# before building, so the bundle always contains exactly this tree.
# The manifest file is restored afterwards.
set -Eeuo pipefail

BUILD_DIR="${1:-build/flatpak-builder}"
DIST_DIR="dist"
MANIFEST="installer/linux/net.mreina_tits_leaks.Esotereel.json"
APP_ID="net.mreina_tits_leaks.Esotereel"

TMP_MANIFEST="$(mktemp)"
cp "$MANIFEST" "$TMP_MANIFEST"
trap 'cp "$TMP_MANIFEST" "$MANIFEST"; rm -f "$TMP_MANIFEST"' EXIT

HEAD="$(git rev-parse HEAD)"
python3 - "$MANIFEST" "$HEAD" <<'PYEOF'
import json, sys
manifest_path, head = sys.argv[1], sys.argv[2]
with open(manifest_path) as f:
    manifest = json.load(f)
for module in manifest.get("modules", []):
    for source in module.get("sources", []):
        if not isinstance(source, dict):
            continue
        if source.get("type") == "git":
            source["commit"] = head
with open(manifest_path, "w") as f:
    json.dump(manifest, f, indent=4)
    f.write("\n")
print(f"manifest git source set to {head}")
PYEOF

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo

mkdir -p "$DIST_DIR"
# --disable-rofiles-fuse: flatpak-builder 1.4 mounts the build tree read-only
# via fuse by default; environments without /dev/fuse (e.g. some VMs
# and containers) fail with "Build directory ... not initialized".
# Disabling it only costs some build-tree copying.
flatpak-builder --disable-rofiles-fuse --install-deps-from=flathub --repo="$BUILD_DIR/repo" --force-clean "$BUILD_DIR" "$MANIFEST"
flatpak build-bundle "$BUILD_DIR/repo" "$DIST_DIR/esotereel.flatpak" "$APP_ID"
ls -la "$DIST_DIR/esotereel.flatpak"
