import Foundation

enum PlaybackSource {
  case apple(file: URL?, rate: Int?)
  #if os(iOS) || OPUS_TEST
    case opus(URLRequest)
  #endif
  #if os(iOS)
    case torrent(Guest, Offline)
  #endif
  case missingDownload, unavailable

  @MainActor static func label(for url: URL, track: Track, saved: Offline?) -> String {
    if url.scheme == "ipod-library" { return "Медиатека iPhone" }
    if url.isFileURL {
      let entry = saved?.entries[track.id]
      let opus = (track.format.lowercased() == "opus" || entry?.mixOpus == true) && url.pathExtension == "m4a"
      let source = saved?.isCached(track) == true ? "Кеш" : "Офлайн"
      if let rate = entry?.opusRate { return source + " · Opus · \(rate) кбит/с" }
      return source + " · " + (opus ? "Opus" : url.pathExtension.uppercased())
    }
    if track.meshVersion != nil { return "Z-Torrent" }
    if url.pathExtension == "m4a" {
      let rate = url.deletingPathExtension().lastPathComponent.dropFirst(4)
      return rate.isEmpty ? "Opus" : "Opus · \(rate) кбит/с"
    }
    return track.format.uppercased()
  }
}

extension Player {
  func source(for track: Track, api: API, rate: Int?, attempt: PlaybackRecovery.Attempt = .preferred)
    -> PlaybackSource
  {
    if let file = saved?.file(track) {
      #if os(iOS) || OPUS_TEST
        if file.pathExtension == "opus" { return .opus(URLRequest(url: file)) }
      #endif
      return .apple(file: file, rate: nil)
    }
    guard !offline else { return .missingDownload }
    #if os(iOS)
      if (api.isGuest || track.fromMesh || track.meshVersion != nil) && meshReader == nil {
        return .unavailable
      }
      if attempt == .preferred, let saved, let guest = transport, guest.canFetch(track, rate: rate) {
        return .torrent(guest, saved)
      }
    #endif
    guard !track.fromMesh, !api.isGuest, !api.paused, !serverPaused else { return .unavailable }
    #if os(iOS) || OPUS_TEST
      if attempt == .preferred || attempt == .server, let request = api.opusRequest(track, rate: rate) {
        return .opus(request)
      }
    #endif
    return .apple(file: nil, rate: attempt == .transcode ? 160 : rate)
  }
}

struct PlaybackRecovery {
  enum Attempt { case preferred, server, avPlayer, transcode }
  enum Action: Equatable { case waitForNetwork, lower(Int), transcode, refresh, stop }

  var attempt = Attempt.preferred
  private var retried = false

  func failure(local: Bool, connected: Bool, adaptive: Bool, rate: Int?, format: String) -> Action {
    guard !local else { return .stop }
    guard connected else { return .waitForNetwork }
    if adaptive, let rate, let lower = StreamMonitor.lower(rate) { return .lower(lower) }
    if rate == nil, attempt != .transcode, format.lowercased() != "opus" { return .transcode }
    return .refresh
  }

  mutating func retry() -> Bool {
    guard !retried else { return false }
    retried = true
    return true
  }
}
