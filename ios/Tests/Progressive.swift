import AVFoundation
import Foundation

@main
struct Progressive {
  static func main() async throws {
    let url = URL(string: CommandLine.arguments[1])!
    let cookie = HTTPCookie.cookies(
      withResponseHeaderFields: [
        "Set-Cookie": ProcessInfo.processInfo.environment["TEST_COOKIE"]! + "; Path=/"
      ],
      for: url)
    let asset = AVURLAsset(
      url: url,
      options: [
        AVURLAssetOverrideMIMETypeKey: "audio/mp4", AVURLAssetHTTPCookiesKey: cookie,
      ])
    let item = AVPlayerItem(asset: asset)
    item.preferredForwardBufferDuration = 8
    let player = AVPlayer(playerItem: item)
    player.isMuted = true
    let start = Date()
    player.play()
    for _ in 0..<200 {
      try await Task.sleep(for: .milliseconds(50))
      if player.currentTime().seconds > 0.1 {
        print(
          "AVPlayer started by", Date().timeIntervalSince(start), "duration", item.duration.seconds)
        return
      }
      if let error = item.error { throw error }
    }
    throw URLError(.timedOut)
  }
}
