#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p ios/.build
swiftc -module-cache-path ios/.build/modules ios/SideB/GuestCatalog.swift ios/Tests/GuestCheck.swift -o ios/.build/guest-test
ios/.build/guest-test
clang -O2 -Wno-deprecated-declarations -fobjc-arc ios/Tests/EQ.m ios/SideB/AudioFilter.m -framework AVFoundation -framework Foundation -framework MediaToolbox -framework CoreMedia -o ios/.build/eq-test
ffmpeg -v error -f lavfi -i sine=frequency=910:sample_rate=48000:duration=2 -y ios/.build/eq-test.wav
ios/.build/eq-test ios/.build/eq-test.wav
clang -fobjc-arc -O2 -c ios/SideB/AudioFilter.m -o ios/.build/AudioFilter.o
test -f ios/.build/xiph/arm64-macosx/libSideBOpus.a || bash ios/build-opus.sh
cargo rustc --locked -p sideb-recommendations --features bridge --crate-type staticlib
swiftc target/debug/libsideb_recommendations.a -D EQ_TEST -D OPUS_TEST -I ios/.build/xiph/include ios/.build/xiph/arm64-macosx/libSideBOpus.a ios/SideB/GuestCatalog.swift ios/SideB/OpusStream.swift ios/SideB/OpusPlayback.swift -import-objc-header ios/SideB/AudioFilter.h ios/SideB/Equalizer.swift ios/.build/AudioFilter.o -framework MediaToolbox -module-cache-path ios/.build/modules ios/SideB/API.swift ios/SideB/Mesh.swift ios/SideB/MusicSources.swift ios/SideB/LocalSound.swift ios/SideB/Offline.swift ios/SideB/OfflineJournal.swift ios/SideB/Transfers.swift ios/SideB/Wave.swift ios/SideB/ListeningStats.swift ios/SideB/ListeningHistory.swift ios/SideB/Mixes.swift ios/SideB/MixLibrary.swift ios/SideB/TrackLibrary.swift ios/SideB/PlayerLibrary.swift ios/SideB/PlayerListening.swift ios/SideB/PlaybackPlan.swift ios/SideB/PlaybackQueue.swift ios/SideB/DownloadPlan.swift ios/SideB/AutomaticDownloads.swift ios/SideB/PlayerDownloads.swift ios/SideB/PlaybackSource.swift ios/SideB/PlaybackEngines.swift ios/SideB/PlayerNetwork.swift ios/SideB/PlayerSession.swift ios/SideB/Player.swift ios/Shared/Controls.swift ios/SideB/RemotePlayback.swift ios/SideB/SystemPlayback.swift ios/Tests/Smoke.swift -o ios/.build/smoke
ffmpeg -v error -i ios/.build/eq-test.wav -metadata title=Tone -metadata artist=Test -metadata genre=Jazz -y ios/.build/import-test.m4a
ffmpeg -v error -f lavfi -i color=size=128x128 -frames:v 1 -y ios/.build/thumbnail.png
ffmpeg -v error -i ios/.build/eq-test.wav -c:a libopus -metadata R128_TRACK_GAIN=-1536 -y ios/.build/gain.opus
SIDEB_GAIN_TEST=ios/.build/gain.opus SIDEB_THUMB_TEST=ios/.build/thumbnail.png SIDEB_IMPORT_TEST=ios/.build/import-test.m4a ios/.build/smoke
python3 tests/smoke.py --ios
