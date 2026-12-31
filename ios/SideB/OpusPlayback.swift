#if os(iOS) || OPUS_TEST
import Foundation

@MainActor protocol TorrentSource: AnyObject {
  var playbackHash: String? { get set }
  func file(_ track: Track, rate: Int?, adaptive: Bool, automatic: Bool,
    start: ((OpusFeed, URL, GuestHit.Variant) -> Void)?) async throws -> (url: URL, rate: Int?, cached: Bool)
  func imported(_ url: URL)
}

#if os(iOS)
  extension Guest: TorrentSource {}
#endif

@MainActor final class OpusPlayback {
  private(set) var stream: OpusStream?
  private(set) var rate: Int?
  private(set) var timing: OpusFeed.Timing?
  private(set) var transfer: Task<Void, Never>?
  private weak var source: TorrentSource?
  private var transferID: UUID?

  func open(timing: OpusFeed.Timing?, event: @escaping (OpusStream, OpusStream.Event) -> Void) -> OpusStream {
    stream?.stop()
    let decoder = OpusStream()
    stream = decoder
    self.timing = timing
    decoder.event = { [weak self, weak decoder] update in
      guard let self, let decoder, self.stream === decoder else { return }
      if case .advanced = update {
        // Gapless transitions keep the decoder but end the previous track's transfer.
        self.cancelTransfer()
        self.timing = nil
      }
      event(decoder, update)
    }
    return decoder
  }

  func stop() {
    cancelTransfer()
    stream?.stop()
    stream = nil
    timing = nil
    rate = nil
  }

  func configureTrack(_ track: Track, local: Bool, torrent: Bool, saved: Offline?, guest: Bool, rate: Int?) -> String {
    self.rate = rate
    guard local else { return track.meshVersion == nil ? "Ogg Opus" : "Z-Torrent · Ogg Opus" }
    let source: String
    if torrent { source = "Z-Torrent" }
    else if saved?.isCached(track) == true || saved?.file(track) == nil {
      source = guest ? "Z-Torrent · кеш" : "Кеш"
    } else { source = "Офлайн" }
    return source + " · Ogg Opus" + (rate.map { " · \($0) кбит/с" } ?? "")
  }

  @discardableResult func changeRate(_ rate: Int?, track: Track, api: API) -> Bool {
    guard let stream, stream.localFile == nil, let request = api.opusRequest(track, rate: rate) else { return false }
    self.rate = rate
    stream.load(request, duration: track.duration)
    return true
  }

  func seek(_ position: Double, track: Track, api: API?) -> Bool {
    guard let stream, let request = stream.localFile.map({ URLRequest(url: $0) })
      ?? api?.opusRequest(track, rate: rate) else { return false }
    stream.load(request, seek: position, duration: track.duration)
    return true
  }

  func prepareNext(_ queue: PlaybackQueue, position: Double, transition: Transition, connected: Bool,
    source: (Track) -> PlaybackSource)
  {
    guard let stream else { return }
    guard transition != .normal, let i = queue.automaticNext, let t = queue.current,
      t.duration > 0, t.duration - position <= 14,
      case let .opus(request) = source(queue.tracks[i]),
      request.url?.isFileURL == true || connected else { stream.cancelNext(); return }
    stream.prepareNext(request, duration: queue.tracks[i].duration, fade: transition == .fade)
  }

  enum TorrentEvent {
    case ready(OpusFeed, URL, GuestHit.Variant)
    case verified(url: URL, duration: Double, rate: Int?, cached: Bool)
    case cacheError(Error)
    case failed(Error)
  }

  func cancelTransfer() {
    transfer?.cancel()
    transfer = nil
    transferID = nil
    source?.playbackHash = nil
    source = nil
  }

  func fetch(_ track: Track, from guest: TorrentSource, state: DownloadContext,
    protect: @escaping () -> Set<String>, receive: @escaping (TorrentEvent) -> Void)
  {
    cancelTransfer()
    let id = UUID()
    transferID = id
    source = guest
    guest.playbackHash = track.artworkHash
    transfer = Task { [weak self] in
      guard let self, !Task.isCancelled else { return }
      defer {
        if transferID == id {
          guest.playbackHash = nil
          source = nil
          transferID = nil
          transfer = nil
        }
      }
      do {
        let saved = state.saved
        let file = try await guest.file(track, rate: state.rate, adaptive: saved.preferences.mode == .adaptive,
          automatic: false) { [weak self] feed, url, variant in
            guard let self, self.transferID == id, self.stream == nil else { return }
            receive(.ready(feed, url, variant))
          }
        try Task.checkCancellation()
        var verified = track
        verified.duration = try await LocalOpus.metadata(file.url).duration
        try Task.checkCancellation()
        do {
          try await saved.save(verified, api: state.api, taste: saved.journal.localProfile.taste[track.key],
            cache: true, protect: protect(), staged: file.url, stagedRate: file.rate)
          try Task.checkCancellation()
          guest.imported(file.url)
        } catch {
          guard !Task.isCancelled else { return }
          receive(.cacheError(error))
        }
        guard !Task.isCancelled else { return }
        let url = saved.file(track) ?? file.url
        stream?.completedFile(url, duration: verified.duration)
        receive(.verified(url: url, duration: verified.duration, rate: file.rate, cached: file.cached))
      } catch {
        guard !Task.isCancelled else { return }
        receive(.failed(error))
      }
    }
  }
}
#endif
