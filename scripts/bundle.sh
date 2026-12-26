#!/bin/zsh
# Builds dist/Pond.app from a release build, with its icon, signed ad hoc.
#
# Signed like this it runs on the Mac that built it. Whoever gets it from somewhere else has to allow it
# by hand in System Settings. CODESIGN_IDENTITY="Developer ID Application: ..." signs it for real.
set -euo pipefail
cd ${0:A:h}/..

# What GPUI compiles its shaders for. Rust and the C in its crates follow this variable.
export MACOSX_DEPLOYMENT_TARGET=12.0
# A directory of its own, for the variable above would make every other build start over.
export CARGO_TARGET_DIR=$PWD/target/bundle
cargo build --release --locked -p pond-app
version=$(cargo pkgid -p pond-app | sed 's/.*[#@]//')

app=dist/Pond.app
work=$(mktemp -d)
trap 'rm -rf $work' EXIT
rm -rf $app
mkdir -p $app/Contents/{MacOS,Resources}
cp $CARGO_TARGET_DIR/release/pond $app/Contents/MacOS/pond
strip -S $app/Contents/MacOS/pond
sed -e "s/@VERSION@/${version%%-*}/" -e "s/@MINIMUM@/$MACOSX_DEPLOYMENT_TARGET/" \
  packaging/Info.plist > $app/Contents/Info.plist
plutil -lint -s $app/Contents/Info.plist

cargo run --release --locked -q -p pond-water --example icon $work/Pond.iconset
iconutil -c icns -o $app/Contents/Resources/Pond.icns $work/Pond.iconset

if [[ -n ${CODESIGN_IDENTITY:-} ]]; then
  codesign --force --options runtime --timestamp --sign $CODESIGN_IDENTITY $app
else
  codesign --force --sign - $app
fi
codesign --verify --strict $app
echo "$app, version $version, $(du -sh $app | cut -f1 | tr -d ' ')"
