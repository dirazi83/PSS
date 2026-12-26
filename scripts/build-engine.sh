#!/usr/bin/env bash
# Builds the package engine helper from a pinned LibProsperoPKG commit.
#   scripts/build-engine.sh [work-dir] [output-dir]
# Requires git and the .NET 10 SDK. The result embeds the library's key material:
# keep it for your own use and do not redistribute it.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
work="${1:-$root/engine/.work}"
out="${2:-$root/engine/dist}"
commit="$(tr -d '[:space:]' < "$root/engine/LIBPROSPEROPKG_COMMIT")"
lib="$work/vendor/LibProsperoPKG"

mkdir -p "$work"
for f in Program.cs ps5pkg-engine.csproj NuGet.config Sha3Fallback.cs Directory.Build.targets; do
  cp "$root/engine/$f" "$work/"
done
if [ ! -d "$lib/.git" ]; then
  git clone --quiet https://github.com/SvenGDK/LibProsperoPKG.git "$lib"
fi
git -C "$lib" cat-file -e "$commit^{commit}" 2>/dev/null || git -C "$lib" fetch --quiet origin
git -C "$lib" checkout --quiet --force "$commit"
test "$(git -C "$lib" rev-parse HEAD)" = "$commit"

dotnet publish "$work/ps5pkg-engine.csproj" -c Release -o "$out" \
  -p:LibProsperoPkgCommit="$commit" --nologo
cp "$lib/LICENSE" "$out/LICENSE-GPL-3.0.txt"
echo "Engine built: $out/ps5pkg-engine.dll"
