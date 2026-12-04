#!/bin/bash
# Build dist/RonusDisk.app and dist/RonusDisk-<version>.dmg.
# Usage: scripts/bundle.sh [target triple ...]   (default: this Mac; two targets make a universal app)
set -euo pipefail
cd "$(dirname "$0")/.."

[ $# -gt 0 ] || set -- "$(rustc --print host-tuple)"
out=${CARGO_TARGET_DIR:-target}
icon=${ICON:-assets/icon.png}
id=$(cargo pkgid --locked)
version=${id##*[#@]}
app=dist/RonusDisk.app
res=$app/Contents/Resources
MACOSX_DEPLOYMENT_TARGET=$(plutil -extract LSMinimumSystemVersion raw assets/Info.plist)
export MACOSX_DEPLOYMENT_TARGET

flags=() filters=() bins=()
for t in "$@"; do
  flags+=(--target "$t")
  filters+=(--filter-platform "$t")
  bins+=("$out/$t/release/ronus-disk")
done
cargo build --release --locked --bin ronus-disk "${flags[@]}"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$res"
lipo -create "${bins[@]}" -output "$app/Contents/MacOS/ronus-disk"
cp assets/Info.plist "$app/Contents/Info.plist"
for key in CFBundleShortVersionString CFBundleVersion; do
  plutil -insert "$key" -string "$version" "$app/Contents/Info.plist"
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir "$work/icon.iconset"
for s in 16 32 128 256 512; do
  sips -z $s $s "$icon" --out "$work/icon.iconset/icon_${s}x$s.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) "$icon" --out "$work/icon.iconset/icon_${s}x$s@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$res/RonusDisk.icns"

# License texts. Some crates do not contain their text: scripts/licenses/ has it, by repository name.
cp LICENSE "$res/LICENSE.txt"
cargo metadata --locked --format-version 1 "${filters[@]}" |
  jq -r '.packages[] | select(.source) | [.name, .version, .license // "-", .repository // "-", .manifest_path] | @tsv' >"$work/crates"
while IFS=$'\t' read -r name ver license repo manifest; do
  printf '\n\n======== %s %s (%s) %s\n' "$name" "$ver" "$license" "$repo"
  texts=$(find "$(dirname "$manifest")" -maxdepth 2 -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' \
    -o -iname 'notice*' -o -iname 'unlicense*' -o -path '*/fonts/*.txt' \) ! -name '*.rs' | sort)
  if [ -z "$texts" ] || [ "$name" = epaint_default_fonts ]; then
    own=scripts/licenses/$(basename "$repo").txt
    [ -f "$own" ] || { [[ $license == *Apache-2.0* ]] && own=scripts/licenses/Apache-2.0.txt; } ||
      { echo "No license text for $name $ver. Add $own." >&2; exit 1; }
    texts+=$'\n'$own
  fi
  while read -r f; do
    [ -z "$f" ] || { printf '\n---- %s\n' "$(basename "$f")"; cat "$f"; }
  done <<<"$texts"
done <"$work/crates" >"$res/THIRD-PARTY-LICENSES.txt"

# Ad-hoc signature: the app is not notarized.
xattr -cr "$app"
codesign --force --sign - --options runtime "$app"
codesign --verify --strict "$app"

mkdir "$work/dmg"
cp -R "$app" "$work/dmg/"
ln -s /Applications "$work/dmg/Applications"
hdiutil create -quiet -ov -volname RonusDisk -srcfolder "$work/dmg" -format UDZO "dist/RonusDisk-$version.dmg"
echo "dist/RonusDisk-$version.dmg"
