#!/bin/bash
# Build the .rpm package with CPack. Run from the repo root after a
# Release build against system Qt, e.g.:
#   cmake -S . -B build/cmake -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr
#   cmake --build build/cmake --config Release --parallel
#   bash installer/linux/build_rpm.sh [build-dir]
#
# -DCMAKE_INSTALL_PREFIX=/usr is required: GNUInstallDirs only uses the
# multiarch lib dir when the prefix is /usr.
#
# Build the rpm in a Fedora container, not on Ubuntu: the package depends
# on system Qt, so the Qt it links must come from Fedora's Qt packages.
set -Eeuo pipefail

BUILD_DIR="${1:-build/cmake}"
DIST_DIR="dist"

mkdir -p "$DIST_DIR"
(cd "$BUILD_DIR" && cpack -G RPM)
cp "$BUILD_DIR"/*.rpm "$DIST_DIR/"
