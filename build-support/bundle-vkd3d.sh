#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Copy vkd3d's Windows build (and the MinGW runtime DLLs it needs) into
# <dest>, for release archives: Hematite forwards D3DCompile to it, and
# most distributions don't package it. The DLLs come from Fedora's
# mingw64-vkd3d package, fetched in a Fedora container, with their licenses.
#
#   build-support/bundle-vkd3d.sh dist/hematite-<version>-linux-x86_64/dlls
#
# vkd3d is LGPL-2.1-or-later; libgcc_s is GPL-3.0 with the GCC Runtime
# Library Exception; winpthreads is MIT/BSD-style. See dlls/licenses/.
set -eu

dest=${1:?usage: bundle-vkd3d.sh <dest-dir>}
image=${FEDORA_IMAGE:-registry.fedoraproject.org/fedora:44}

mkdir -p "$dest"
dest=$(cd "$dest" && pwd)

docker run --rm -v "$dest:/out" "$image" sh -euc '
  dnf -y -q install mingw64-vkd3d >/dev/null
  bin=/usr/x86_64-w64-mingw32/sys-root/mingw/bin
  for f in libvkd3d-utils-1.dll libvkd3d-shader-1.dll libvkd3d-1.dll libgcc_s_seh-1.dll libwinpthread-1.dll; do
    cp "$bin/$f" /out/
  done
  mkdir -p /out/licenses/vkd3d /out/licenses/libgcc /out/licenses/winpthreads
  cp /usr/share/licenses/mingw64-vkd3d/* /out/licenses/vkd3d/
  cp /usr/share/licenses/mingw64-libgcc/* /out/licenses/libgcc/
  cp /usr/share/licenses/mingw64-winpthreads/* /out/licenses/winpthreads/
  rpm -q --qf "%{NAME} %{VERSION}-%{RELEASE}\n" mingw64-vkd3d mingw64-libgcc mingw64-winpthreads > /out/VERSIONS
  chown -R '"$(id -u):$(id -g)"' /out
'

cat > "$dest/README.txt" <<'EOF'
Windows DLLs Hematite loads for titles, unmodified from Fedora's MinGW
packages (versions in VERSIONS):

- libvkd3d-utils-1.dll, libvkd3d-shader-1.dll, libvkd3d-1.dll: vkd3d's HLSL
  compiler, which Hematite's D3DCompile uses (LGPL-2.1-or-later,
  https://gitlab.winehq.org/wine/vkd3d).
- libgcc_s_seh-1.dll, libwinpthread-1.dll: the MinGW runtime vkd3d needs.

Licenses are in licenses/. Source: the matching Fedora source packages
(vkd3d, mingw-gcc, mingw-winpthreads).
EOF
ls -l "$dest"
