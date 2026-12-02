#!/usr/bin/env bash
# Export the engine image as a rootfs tarball usable with `wsl --import`.
#
#   engine/export-wsl.sh [IMAGE] [OUTPUT.tar.gz]
#
# IMAGE defaults to indiesilicon/engine:dev. OUTPUT defaults to
# .scratch/indie-engine-rootfs.tar.gz. The script only creates and removes the one
# temporary container it makes itself. It never imports the rootfs; importing creates a
# WSL distro and is left to `indie setup`, which asks the user first:
#
#   wsl --import indie-engine <install-dir> indie-engine-rootfs.tar.gz --version 2
#
# /etc/wsl.conf (default user indie, appendWindowsPath=false) is baked into the image by the
# Dockerfile from engine/wsl.conf, so it is part of the exported rootfs.
set -euo pipefail

image="${1:-indiesilicon/engine:dev}"
out="${2:-.scratch/indie-engine-rootfs.tar.gz}"

if ! docker image inspect "$image" > /dev/null 2>&1; then
  echo "export-wsl: image '$image' not found locally; build or pull it first" >&2
  exit 1
fi

mkdir -p "$(dirname "$out")"
tmp="${out}.part"
name="indie-engine-export-$$"

cleanup() {
  docker rm -f "$name" > /dev/null 2>&1 || true
  rm -f "$tmp"
}
trap cleanup EXIT

# `docker create` never starts the container; the command is only needed because the image
# may define no default one.
docker create --name "$name" "$image" /bin/true > /dev/null
docker export "$name" | gzip -c > "$tmp"
# Sanity check before publishing the file: the rootfs must carry the WSL config.
if ! tar -tzf "$tmp" etc/wsl.conf > /dev/null 2>&1; then
  echo "export-wsl: etc/wsl.conf is missing from the exported rootfs; not writing $out" >&2
  exit 1
fi
mv "$tmp" "$out"

size=$(wc -c < "$out" | tr -d ' ')
echo "export-wsl: wrote $out ($size bytes) from $image"
