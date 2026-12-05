#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
set -euo pipefail

if [[ $# -ne 1 ]]; then
    printf 'Usage: OUCD_BIN=/path/to/oucd bash scripts/build.sh /path/to/SukiSU_KernelPatch_patch\n' >&2
    exit 2
fi

if [[ -z "${OUCD_BIN:-}" || ! -f "$OUCD_BIN" || ! -s "$OUCD_BIN" ]]; then
    printf 'Set OUCD_BIN to the Android arm64 oucd binary before packaging.\n' >&2
    exit 1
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
cp -- "$OUCD_BIN" "$staging/module/bin/oucd"
cp -- "$repo/kpm/ouc.kpm" "$staging/ouc.kpm"
cp -- "$staging/ouc.kpm" "$staging/module/ouc.kpm"
chmod 0755 "$staging/module/"*.sh "$staging/module/bin/"*.sh "$staging/module/etc/"*.sh "$staging/module/bin/oucd"
version=$(sed -n 's/^version=//p' "$repo/module/module.prop")
if [[ ! $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    printf 'bad version in module.prop: %s\n' "$version" >&2
    exit 1
fi
zip_name=ouc-$version.zip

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
