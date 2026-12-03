#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
set -euo pipefail

if [[ $# -ne 1 ]]; then
    printf 'Usage: bash scripts/build.sh /path/to/SukiSU_KernelPatch_patch\n' >&2
    exit 2
fi

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
sdk=$(cd -- "$1" && pwd)
if [[ ! -f "$sdk/kernel/include/kpmodule.h" ]]; then
    printf 'KernelPatch SDK headers not found in %s\n' "$sdk" >&2
    exit 1
fi

compiler=${TARGET_COMPILE:-aarch64-linux-gnu-}
make -B -C "$repo/kpm" TARGET_COMPILE="$compiler" KP_DIR="$sdk"

dist=$repo/dist
mkdir -p -- "$dist"
staging=$(mktemp -d "$dist/.ouc-build.XXXXXX")
trap 'rm -rf -- "$staging"' EXIT
mkdir -- "$staging/module"
cp -R -- "$repo/module/." "$staging/module/"
cp -- "$repo/kpm/ouc.kpm" "$staging/ouc.kpm"
cp -- "$staging/ouc.kpm" "$staging/module/ouc.kpm"
chmod 0755 "$staging/module/"*.sh "$staging/module/bin/ouc-ctl.sh" "$staging/module/bin/ouc-daemon.sh"
zip_name=ouc-v0.1.1.zip

(
    cd -- "$staging/module"
    zip -q -X -r "../$zip_name" .
)
(
    cd -- "$staging"
    sha256sum ouc.kpm "$zip_name" > SHA256SUMS
    mv -f -- ouc.kpm "$zip_name" SHA256SUMS "$dist/"
)
printf 'OUC artifacts in %s\n' "$dist"
