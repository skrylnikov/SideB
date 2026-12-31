#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p .build/xiph
cd .build/xiph
root=$PWD
source_package() {
  local name=${1##*/} archive=${1##*/}.tar.gz
  test -s "$archive" || curl --retry 3 -fsSL "https://downloads.xiph.org/releases/$1.tar.gz" -o "$archive"
  echo "$2  $archive" | shasum -a 256 -c -
  test -d "$name" || tar xzf "$archive"
}
source_package opus/opus-1.6.1 6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
source_package ogg/libogg-1.3.6 83e6704730683d004d20e21b8f7f55dcb3383cdf84c0daedf30bde175f774638
source_package opus/opusfile-0.12 118d8601c12dd6a44f52423e68ca9083cc9f2bfe72da7a8c1acb22a80ae3550b
mkdir -p include
cp -R libogg-1.3.6/include/ogg include/
cp opus-1.6.1/include/*.h opusfile-0.12/include/opusfile.h include/
cat opus-1.6.1/COPYING libogg-1.3.6/COPYING opusfile-0.12/COPYING > ../../SideB/OpusLicenses.txt
build() (
  local sdk=$1 target=$2
  mkdir -p "arm64-$sdk"
  cd "arm64-$sdk"
  export CC="$(xcrun --sdk "$sdk" -f clang)"
  export CFLAGS="-O2 -target $target -isysroot $(xcrun --sdk "$sdk" --show-sdk-path)"
  if ! test -e Makefile; then
    ../opus-1.6.1/configure --host=aarch64-apple-darwin --disable-shared --enable-static --disable-doc --disable-extra-programs --disable-rtcd
  fi
  make -j6 libopus.la
  "$CC" $CFLAGS -I../include -c ../libogg-*/src/{bitwise,framing}.c ../opusfile-*/src/{info,internal,opusfile,stream}.c
  xcrun libtool -static -o libSideBOpus.a .libs/libopus.a *.o
)
build iphoneos arm64-apple-ios17.0
build macosx arm64-apple-macos14.0
build iphonesimulator arm64-apple-ios17.0-simulator
