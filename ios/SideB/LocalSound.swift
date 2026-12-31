import AVFoundation

struct LocalSound: Codable {
  let loudness, brightness, pulse: Double
  var energy: Double { 0.4 * loudness + 0.35 * brightness + 0.25 * pulse }

  func similarity(to other: Self?) -> Double {
    guard let other else { return 0 }
    let distance = abs(loudness - other.loudness) + abs(brightness - other.brightness)
      + abs(pulse - other.pulse)
    return max(0, 1 - distance)
  }

  // Match src/sound.rs using a mono 8 kHz excerpt and 50 ms frames.
  static func analyze(_ asset: AVURLAsset, seconds: Double) async throws -> Self? {
    guard seconds.isFinite, seconds > 0,
      let track = try await asset.loadTracks(withMediaType: .audio).first else { return nil }
    let reader = try AVAssetReader(asset: asset)
    reader.timeRange = CMTimeRange(
      start: CMTime(seconds: max(0, seconds - 20) * 0.4, preferredTimescale: 8000),
      duration: CMTime(seconds: min(20, seconds), preferredTimescale: 8000))
    let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
      AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 8000, AVNumberOfChannelsKey: 1,
      AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false
    ])
    guard reader.canAdd(output) else { return nil }
    reader.add(output)
    guard reader.startReading() else { return nil }
    defer { reader.cancelReading() }
    var pcm = [Int16]()
    while let sample = output.copyNextSampleBuffer() {
      try Task.checkCancellation()
      guard let block = CMSampleBufferGetDataBuffer(sample) else { continue }
      let bytes = CMBlockBufferGetDataLength(block)
      guard bytes > 0, bytes % 2 == 0, pcm.count + bytes / 2 <= 200_000 else { return nil }
      let offset = pcm.count
      pcm.append(contentsOf: repeatElement(0, count: bytes / 2))
      guard pcm.withUnsafeMutableBufferPointer({ buffer in
        CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: bytes,
                                   destination: buffer.baseAddress! + offset)
      }) == noErr else { return nil }
    }
    guard reader.status == .completed, !pcm.isEmpty else { return nil }
    var last = 0.0, attacks = 0.0, power = 0.0, high = 0.0
    for start in stride(from: 0, to: pcm.count, by: 400) {
      let end = min(start + 400, pcm.count)
      var sum = 0.0
      for i in start..<end {
        let value = Double(pcm[i]) / 32768
        sum += value * value
        if i > start {
          let diff = value - Double(pcm[i - 1]) / 32768
          high += diff * diff
        }
      }
      power += sum
      let rms = sqrt(sum / Double(end - start))
      attacks += max(0, rms - last)
      last = rms
    }
    let level = sqrt(power / Double(pcm.count))
    return Self(loudness: min(1, level * 5), brightness: min(1, sqrt(high / max(power, 1e-8))),
      pulse: min(1, attacks * 1600 / Double(pcm.count) / max(level, 0.001)))
  }
}
