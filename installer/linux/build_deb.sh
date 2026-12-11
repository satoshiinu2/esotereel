#!/bin/bash
# Build the .deb package with CPack. Run from the repo root after a
# Release build against system Qt, e.g.:
#   cmake -S . -B build/cmake -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr
#   cmake --build build/cmake --config Release --parallel
#   bash installer/linux/build_deb.sh [build-dir]
#
# -DCMAKE_INSTALL_PREFIX=/usr is required: GNUInstallDirs only uses the
# multiarch lib dir (lib/x86_64-linux-gnu) when the prefix is /usr.
set -Eeuo pipefail

BUILD_DIR="${1:-build/cmake}"
DIST_DIR="dist"

mkdir -p "$DIST_DIR"
(cd "$BUILD_DIR" && cpack -G DEB)
cp "$BUILD_DIR"/*.deb "$DIST_DIR/"
