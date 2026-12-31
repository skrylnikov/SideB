import Foundation
import ImageIO
import Network
import Observation

private final class SearchPreview: Sendable {
  let receive: @MainActor @Sendable ([GuestHit], Bool) -> Void
  init(_ receive: @escaping @MainActor @Sendable ([GuestHit], Bool) -> Void) {
    self.receive = receive
  }
}

private struct GuestRequest: Encodable {
  let op: String
  var utpFastStart = UserDefaults.standard.object(forKey: "guest.utpFastStart") as? Bool ?? true
  var hash: String?
  var text: String?
  var author: String?
  var id: String?
  var revision: Int64?
  var variant: GuestHit.Variant?
  var smaller: [GuestHit.Variant]?
  var path: String?
  var thumbnail: Bool?
  var mirror: API.Mirror?
  var playing: Bool?

  struct Reply: Decodable {
    let error, path: String?
    let index: Int?
    let hits: [GuestHit]?
    let previews: [GuestHit.Preview]?
    let partial, missing: Bool?
    let preview: String?
  }
  func run(feed: OpusFeed? = nil, preview: SearchPreview? = nil) async throws -> Reply {
    try Task.checkCancellation()
    let json = String(decoding: try JSONEncoder().encode(self), as: UTF8.self)
    let context = feed.map { UInt(bitPattern: Unmanaged.passUnretained($0).toOpaque()) } ?? 0
    if context != 0 { sideb_guest_watch(context) }
    defer { withExtendedLifetime(feed) { if context != 0 { sideb_guest_stop(context) } } }
    let reply = try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation {
        (continuation: CheckedContinuation<Reply, Error>) in
        DispatchQueue.global(qos: .userInitiated).async {
          do {
            let progress: SideBProgress = { context, fd, index, offset, count, length, wait, peer in
              guard let pointer = UnsafeRawPointer(bitPattern: context) else { return }
              Unmanaged<OpusFeed>.fromOpaque(pointer).takeUnretainedValue().receive(
                fd, index: Int(index), offset: Int(offset), count: Int(count), length: Int(length),
                waitMS: Int(wait), peerMS: Int(peer))
            }
            let notify: SideBSearchPreview = { address, bytes in
              guard let pointer = UnsafeRawPointer(bitPattern: address), let bytes,
                let frame = try? JSONDecoder().decode(Reply.self, from: Data(String(cString: bytes).utf8)),
                let hits = frame.hits, frame.preview != nil else { return }
              let sink = Unmanaged<SearchPreview>.fromOpaque(pointer).takeUnretainedValue()
              Task { @MainActor in sink.receive(hits, frame.preview == "cache") }
            }
            let response = withExtendedLifetime((feed, preview)) {
              if let preview {
                return sideb_guest(json, nil, UInt(bitPattern: Unmanaged.passUnretained(preview).toOpaque()), notify)
              }
              return sideb_guest(json, feed == nil ? nil : progress, context, nil)
            }
            guard let result = response else { throw URLError(.badServerResponse) }
            defer { sideb_guest_free(result) }
            let reply = try JSONDecoder().decode(Reply.self, from: Data(String(cString: result).utf8))
            continuation.resume(returning: reply)
          } catch { continuation.resume(throwing: error) }
        }
      }
    } onCancel: {
      if context != 0 { sideb_guest_stop(context) }
    }
    try Task.checkCancellation()
    if let error = reply.error {
      throw NSError(domain: "SiftMesh", code: 1, userInfo: [NSLocalizedDescriptionKey: error])
    }
    return reply
  }
}

extension GuestHit {
  fileprivate var track: Track {
    Track(
      id: key, title: card.title, artist: card.artist, album: card.album, format: "opus",
      albumArtist: nil, track: appearance?.track.map(String.init), disc: appearance?.disc.map(String.init), date: card.year.map(String.init), genre: nil,
      recording: appearance?.recording,
      release: nil, duration: opus?.estimatedDuration ?? 0, meshVersion: nil, variants: opusFiles, community: true, energy: nil, cover: true,
      artworkHash: opus?.hash, added: Int(revision),
      bitrate: opus.map { Double($0.rate) }, artists: nil)
  }
}

@MainActor @Observable final class Guest {
  private struct Legacy: Decodable {
    let artists: Set<String>?
    let queue, liked, history: [GuestHit]
    let index: Int
    let seconds: Double
  }
  private let legacy = UserDefaults.standard.data(forKey: "guest.profile").flatMap {
    try? JSONDecoder().decode(Legacy.self, from: $0)
  }
  func migrate(to store: Offline, bookmarkKey: String, like: (Track) -> Void) throws {
    guard let legacy else { return }
    if UserDefaults.standard.data(forKey: bookmarkKey) == nil,
      legacy.queue.indices.contains(legacy.index) {
      let mark = Bookmark(ids: legacy.queue.map(\.key), index: legacy.index,
        seconds: legacy.seconds, loop: .off)
      UserDefaults.standard.set(try? JSONEncoder().encode(mark), forKey: bookmarkKey)
    }
    for hit in legacy.liked { like(hit.track) }
    if store.preferences.artistNames == nil, let artists = legacy.artists {
      var prefs = store.preferences
      prefs.artistNames = artists
      try store.configure(prefs)
    }
  }

  var onPreviews: ((String, [String: GuestHit.Preview]) -> Void)?
  private var previews = [(hash: String, entries: [GuestHit.Preview])]()

  func preview(_ track: Track) -> GuestHit.Preview? {
    guard let album = previews.first(where: { $0.hash == track.artworkHash }),
      let hit = available.first(where: { $0.key == track.id }) else { return nil }
    return hit.preview(album.entries, hash: album.hash)
  }

  private func enriched(_ hit: GuestHit) -> Track {
    var track = hit.track
    if let info = preview(track) {
      track.duration = info.duration
      track.energy = info.energy
    }
    return track
  }

  private func loadPreviews(_ hash: String) async {
    guard peers, online, !previews.contains(where: { $0.hash == hash }),
      let result = try? await GuestRequest(op: "prefetch", hash: hash).run(),
      let entries = result.previews, !entries.isEmpty, online, !Task.isCancelled else { return }
    var tracks = [String: GuestHit.Preview]()
    for hit in available {
      guard let entry = hit.preview(entries, hash: hash) else { continue }
      tracks[hit.key] = entry
    }
    if ProcessInfo.processInfo.environment["SIDEB_PROBE"] == "playback" {
      print("ZT preview \(hash.prefix(8)) tracks=\(tracks.count) samples=\(entries.first?.levels.count ?? 0)")
    }
    previews.removeAll { $0.hash == hash }
    previews.append((hash, entries))
    if previews.count > 24 { previews.removeFirst() }
    onPreviews?(hash, tracks)
  }

  var onCatalog: (([Track]) -> Void)?
  private var catalog = [GuestHit]()
  private var details = [GuestHit]()
  private var available: some Collection<GuestHit> { [details, catalog].joined() }
  private(set) var loading = false
  private(set) var message = ""
  var cellular = UserDefaults.standard.bool(forKey: "guest.cellular") {
    didSet {
      UserDefaults.standard.set(cellular, forKey: "guest.cellular")
      updateNetwork()
    }
  }
  private var probed = false
  private var monitor: NWPathMonitor?
  private(set) var online = false
  var onOnline: (() -> Void)?
  private let server: API?
  private(set) var peers: Bool
  init(server: API? = nil, peers: Bool) {
    self.server = server
    self.peers = peers
  }
  func setPeers(_ enabled: Bool) {
    guard peers != enabled else { return }
    close()
    peers = enabled
    catalog = []
    onCatalog?([])
    open()
  }
  func canFetch(_ track: Track, rate: Int?) -> Bool {
    guard peers else { return false }
    if track.fromMesh { return true }
    guard server != nil else { return false }
    return GuestHit.Variant.published(track.variants, rate: rate) != nil
  }
  private var suspended = false
  @ObservationIgnored private var lookup: Task<Void, Never>?
  @ObservationIgnored private var serverPrefetch: Task<Void, Never>?
  @ObservationIgnored private var serverWindow: [String] = []
  @ObservationIgnored private var metadataTask: Task<Void, Never>?
  @ObservationIgnored private var metadataWindow: [String] = []
  private static let cacheDirectory = URL.cachesDirectory.appending(
    path: "Guest", directoryHint: .isDirectory)
  private var cache: URL { Self.cacheDirectory }

  static func reset() throws {
    try Offline.resetGuest()
    Bookmark.remove("playback." + API.guestRoot.absoluteString)
    for key in [
      "guest.active", "guest.profile", "guest.catalog", "guest.cellular", "guest.utpFastStart", "guest.waveMode",
    ] {
      UserDefaults.standard.removeObject(forKey: key)
    }
    do { try FileManager.default.removeItem(at: cacheDirectory) } catch CocoaError.fileNoSuchFile {}
  }

  func open() {
    guard peers, monitor == nil else { return }
    let monitor = NWPathMonitor()
    self.monitor = monitor
    monitor.pathUpdateHandler = { [weak self] _ in Task { @MainActor in self?.updateNetwork() } }
    monitor.start(queue: DispatchQueue(label: "SideB.Guest"))
    catalog =
      UserDefaults.standard.data(forKey: "guest.catalog").flatMap {
        try? JSONDecoder().decode([GuestHit].self, from: $0)
      } ?? []
    if server == nil, let legacy { catalog += legacy.queue + legacy.liked + legacy.history }
    publish([])
  }

  func suspend() {
    suspended = true
    updateNetwork()
  }

  func resume() {
    suspended = false
    if monitor == nil { open() } else if peers { publish([]) }
    let wasOnline = online
    updateNetwork()
    if peers && wasOnline && online && !loading { search("") }
  }

  func discardPreviews() {
    previews.removeAll()
    missingArt.removeAll()
  }

  func close() {
    details = []
    metadataWindow = []
    discardPreviews()
    stopPrefetch()
    for task in images.values { task.cancel() }
    images.removeAll()
    monitor?.cancel()
    monitor = nil
    online = false
    lookup?.cancel()
    loading = false
    downloads.cancel()
    sideb_guest_cancel()
  }

  private func publish(_ hits: [GuestHit]) {
    catalog = GuestHit.merge(hits, with: catalog) { hit in hit.opusFiles.contains { cached($0) != nil } }
    if let data = try? JSONEncoder().encode(catalog) {
      UserDefaults.standard.set(data, forKey: "guest.catalog")
    }
    onCatalog?(catalog.map(enriched))
  }

  private func updateNetwork() {
    guard let monitor else { return }
    let wasOnline = online
    let path = monitor.currentPath
    online =
      !suspended && path.status == .satisfied
      && (cellular || (path.usesInterfaceType(.wifi) && !path.isExpensive))
    if peers && online && !probed && ProcessInfo.processInfo.environment["SIDEB_PROBE"] != nil {
      probed = true
      print("ZT path cellular=\(path.usesInterfaceType(.cellular)) wifi=\(path.usesInterfaceType(.wifi)) v4=\(path.supportsIPv4) v6=\(path.supportsIPv6)")
      if ProcessInfo.processInfo.environment["SIDEB_PROBE"] != "playback" {
        Task {
          do { _ = try await GuestRequest(op: "probe").run() }
          catch { print("ZT probe error \(error.localizedDescription)") }
        }
      }
    }
    if !online {
      stopPrefetch()
      lookup?.cancel()
      loading = false
      if (wasOnline && peers) || suspended || path.status != .satisfied {
        for feed in feeds.values { feed.interrupted = true }
        downloads.cancel()
        sideb_guest_cancel()
      }
      message = suspended ? "Офлайн" : (cellular ? "Нет сети" : "Ожидаем Wi-Fi")
    } else if peers && !wasOnline {
      onOnline?()
      startPrefetch()
      if !loading { search("") }
    } else {
      message = ""
    }
  }

  func prefetchMetadata(_ tracks: [Track], rate: Int?) {
    guard peers else { return }
    if let server, !server.paused {
      let albums = tracks.filter { !$0.fromMesh && $0.meshVersion == nil }
        .compactMap { GuestHit.Variant.published($0.variants, rate: rate)?.hash }
      if albums != serverWindow {
        serverPrefetch?.cancel()
        serverWindow = albums
        serverPrefetch = Task(priority: .utility) {
          var seen = Set<String>()
          for hash in albums where seen.insert(hash).inserted {
            guard !Task.isCancelled else { return }
            _ = try? await server.mirror(hash, peers: false)
          }
        }
      }
    }
    let hashes = GuestHit.metadataHashes(tracks.map(\.id), in: available, rate: rate) { cached($0) != nil }
    guard metadataWindow != hashes else { return }
    metadataWindow = hashes
    startPrefetch()
  }

  private func stopPrefetch() {
    serverWindow = []
    serverPrefetch?.cancel()
    metadataTask?.cancel()
    metadataTask = nil
  }

  private func startPrefetch() {
    guard peers, online, metadataTask == nil, !metadataWindow.isEmpty else { return }
    // A skip or a new recommendation can change the window while the FFI call is running.
    metadataTask = Task(priority: .utility) {
      defer { if !Task.isCancelled { metadataTask = nil } }
      var attempted = Set<String>()
      while online, !Task.isCancelled, let hash = metadataWindow.first(where: { !attempted.contains($0) }) {
        attempted.insert(hash)
        await loadPreviews(hash)
      }
    }
  }

  func discography(artist: String, album: String?) async throws -> ([Track], Bool) {
    guard !artist.musicName.isEmpty else { return ([], false) }
    let text = [artist, album].compactMap { $0 }.joined(separator: " ").trimmingCharacters(in: .whitespacesAndNewlines)
    return try await searchTracks(text, matching: {
      $0.card.artist.musicName == artist.musicName && (album == nil || $0.card.album.musicName == album?.musicName)
    })
  }

  func searchTracks(_ text: String,
    preview: (@MainActor @Sendable ([GuestHit], Bool) -> Void)? = nil,
    matching: (GuestHit) -> Bool = { _ in true }) async throws -> ([Track], Bool) {
    guard peers, online else { throw URLError(.notConnectedToInternet) }
    guard text.utf8.count <= 192,
      text.filter({ $0.isLetter || $0.isNumber }).count >= 2,
      text.split(whereSeparator: { !$0.isLetter && !$0.isNumber }).count <= 12
    else { return ([], false) }
    let reply = try await GuestRequest(op: "search", text: text).run(preview: preview.map(SearchPreview.init))
    guard peers, online, !Task.isCancelled else { throw CancellationError() }
    let hits = (reply.hits ?? []).filter {
      $0.fresh && $0.opus != nil && matching($0)
    }
    // Keep signed offers available for playback without replacing the search results.
    var ids = Set<String>()
    details = Array((hits + details).filter { $0.fresh && ids.insert($0.key).inserted }.prefix(960))
    return (hits.map(enriched), reply.partial == true)
  }

  func search(_ text: String) {
    guard peers, online else {
      message = "Для поиска нужна сеть. Проверьте настройки Wi-Fi."
      return
    }
    lookup?.cancel()
    loading = true
    lookup = Task {
      defer { if !Task.isCancelled { loading = false } }
      do {
        let request = GuestRequest(op: text.isEmpty ? "sample" : "search", text: text)
        for attempt in 0...1 {
          let reply = try await request.run()
          guard online, !Task.isCancelled else { return }
          let hits = (reply.hits ?? []).filter { $0.opus != nil && $0.fresh }
          publish(hits)
          let count = Set(catalog.map(\.card.artist)).count
          if text.isEmpty && count < 3 && attempt == 0 { continue }
          message =
            text.isEmpty && count > 0
            ? "Исполнителей в подборке · \(count)"
            : (hits.isEmpty ? "Нет доступных записей Opus" : "")
          break
        }
      } catch { if !Task.isCancelled { message = error.localizedDescription } }
    }
  }

  func similar(_ track: Track) async throws -> [Track] {
    guard peers, online, let hit = available.first(where: {
      $0.key == track.id || $0.appearance?.torrent?.variants.contains(where: { variant in
        track.variants?.contains(where: { $0.key == variant.key }) == true
      }) == true
    }), hit.fresh else {
      throw URLError(.resourceUnavailable)
    }
    let reply = try await GuestRequest(
      op: "wave", author: hit.author, id: hit.id, revision: hit.revision
    ).run()
    guard peers, online, !Task.isCancelled else { throw CancellationError() }
    let hits = GuestHit.mix([(reply.hits ?? []).filter(\.fresh)], excluding: [hit])
    if !hits.isEmpty { publish(hits) }
    return hits.map(enriched)
  }

  private func cached(_ v: GuestHit.Variant) -> URL? {
    guard v.hash.count == 64, v.hash.allSatisfy(\.isHexDigit) else {
      return nil
    }
    let url = cache.appendingPathComponent(v.key + ".opus")
    return (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) == v.bytes ? url : nil
  }
  func imported(_ url: URL) {
    let fm = FileManager.default
    guard url.deletingLastPathComponent().standardizedFileURL == cache.standardizedFileURL,
      let links = try? fm.attributesOfItem(atPath: url.path)[.referenceCount] as? NSNumber,
      links.intValue > 1
    else { return }
    try? fm.removeItem(at: url)
  }
  @ObservationIgnored private var images: [String: Task<Data, Error>] = [:]
  private var missingArt = Set<String>()

  func artwork(_ track: Track, size: ArtworkSize, offline: Bool) async throws -> Data {
    let thumbnail = size.thumbnail
    let hit = available.first { $0.key == track.id }
    guard let hash = track.artworkHash ?? hit?.opus?.hash, hash.count == 64,
      hash.allSatisfy(\.isHexDigit)
    else { throw URLError(.badURL) }
    func cachedImage(_ name: String) -> URL {
      let legacy = cache.appendingPathComponent(hash + "-" + name + ".webp")
      if FileManager.default.fileExists(atPath: legacy.path) { return legacy }
      return cache.appendingPathComponent(hash + "-" + name + ".art")
    }
    let full = cachedImage("cover")
    let small = cachedImage("thumb")
    let dest = thumbnail ? small : full
    let key = dest.lastPathComponent
    if let data = await API.readArtwork(dest) { return data }
    if thumbnail, let data = await API.readArtwork(full) { return data }
    try Task.checkCancellation()
    guard online, !offline, let hit, hit.fresh, let variant = hit.opus, variant.hash == hash,
      !missingArt.contains(key)
    else {
      if let data = await API.readArtwork(small) { return data }
      throw URLError(.resourceUnavailable)
    }
    // Limit DHT lookups while scrolling. Reserve a slot for the player.
    while playbackHash == hash || (images[key] == nil && images.count >= (size == .full ? 3 : 2)) {
      try await Task.sleep(for: .milliseconds(150))
      guard online, !missingArt.contains(key) else { throw URLError(.resourceUnavailable) }
      if let data = try? Data(contentsOf: dest) { return data }
    }
    if let task = images[key] { return try await task.value }
    try Task.checkCancellation()
    let task = Task<Data, Error> {
      try Task.checkCancellation()
      let fm = FileManager.default
      try fm.createDirectory(at: cache, withIntermediateDirectories: true)
      let temp = cache.appendingPathComponent(UUID().uuidString + ".art")
      defer { try? fm.removeItem(at: temp) }
      let reply = try await GuestRequest(
        op: "artwork", variant: variant, path: temp.path,
        thumbnail: thumbnail
      ).run()
      guard peers, online, !Task.isCancelled else { throw CancellationError() }
      if reply.missing == true {
        missingArt.insert(key)
        throw URLError(.fileDoesNotExist)
      }
      let size = thumbnail ? 128 : 1000
      guard reply.path == temp.path, let source = CGImageSourceCreateWithURL(temp as CFURL, nil),
        CGImageSourceGetCount(source) == 1,
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
        props[kCGImagePropertyPixelWidth] as? Int == size,
        props[kCGImagePropertyPixelHeight] as? Int == size,
        CGImageSourceCreateImageAtIndex(source, 0, nil) != nil
      else { throw URLError(.cannotDecodeContentData) }
      try fm.moveItem(at: temp, to: dest)
      return try Data(contentsOf: dest)
    }
    images[key] = task
    defer { images[key] = nil }
    return try await task.value
  }

  private let downloads = GuestDownloads()

  var playbackHash: String?
  @ObservationIgnored private var feeds: [String: OpusFeed] = [:]

  func prioritize(_ id: String) { downloads.prioritize(id) }

  private func mirror(_ track: Track, hash: String) async throws -> API.Mirror? {
    guard !track.fromMesh, let server, !server.paused, track.meshVersion == nil else { return nil }
    do { return try await server.mirror(hash, peers: peers && online) }
    catch {
      guard peers && online else { throw error }
      return nil
    }
  }

  func warm(_ track: Track, rate: Int?) async {
    guard peers, online, !Task.isCancelled else { return }
    let variant: GuestHit.Variant?
    if server != nil && !track.fromMesh {
      variant = GuestHit.Variant.published(track.variants, rate: rate)
    } else {
      variant = available.first { $0.key == track.id && $0.fresh }?.opus(rate: rate)
    }
    guard let v = variant, cached(v) == nil, !downloads.contains(v.key),
      !downloads.contains(v.key + "-auto") else { return }
    let seed = try? await mirror(track, hash: v.hash)
    guard peers, online, !Task.isCancelled, seed?.public != false else { return }
    _ = try? await GuestRequest(op: "warm", variant: v,
      path: cache.appendingPathComponent(v.key + ".opus").path, mirror: seed).run(feed: OpusFeed())
  }

  func file(_ track: Track, rate: Int?, adaptive: Bool, automatic: Bool = false,
    start: ((OpusFeed, URL, GuestHit.Variant) -> Void)? = nil) async throws -> (url: URL, rate: Int?, cached: Bool) {
    guard peers else { throw URLError(.resourceUnavailable) }
    let local = server != nil && !track.fromMesh
    let hit = local ? nil : available.first(where: { $0.key == track.id })
    guard let v = local ? GuestHit.Variant.published(track.variants, rate: rate) : hit?.opus(rate: rate) else {
      throw URLError(.resourceUnavailable)
    }
    try Task.checkCancellation()
    let alternatives = track.variants?.filter {
      $0.playable && $0.hash == v.hash && v.rate == 160 && $0.rate == 64 && $0.bytes < v.bytes
    } ?? []
    let smaller = adaptive ? (hit?.smaller(than: v) ?? alternatives) : []
    for option in [v] + smaller {
      if let url = cached(option) { return (url, option.rate > 0 ? option.rate : nil, true) }
    }
    guard local || (peers && online && hit?.fresh == true) else { throw URLError(.resourceUnavailable) }
    let key = smaller.isEmpty ? v.key : v.key + "-auto"
    let feed = (downloads.contains(key) ? feeds[key] : nil) ?? OpusFeed()
    feeds[key] = feed
    if let start {
      if !local { Task { await loadPreviews(v.hash) } }
      feed.ready = { [weak feed] index, size in
        guard let feed, let selected = ([v] + smaller).first(where: { $0.index == index && $0.bytes == size }) else { return }
        start(feed, self.cache.appendingPathComponent(selected.key + ".opus"), selected)
      }
    }
    let file = try await downloads.file(key, automaticFor: automatic || start != nil ? track.id : nil) { [self] in
      defer {
        feed.ready = nil
        feed.finish()
        if self.feeds[key] === feed { self.feeds[key] = nil }
      }
      try Task.checkCancellation()
      let mirror = try await self.mirror(track, hash: v.hash)
      try Task.checkCancellation()
      guard mirror != nil || (peers && online) else { throw URLError(.notConnectedToInternet) }
      return try await self.download(v, smaller: smaller, feed: feed, mirror: mirror)
    }
    return (file.url, file.rate, false)
  }

  private func download(_ primary: GuestHit.Variant, smaller: [GuestHit.Variant], feed: OpusFeed, mirror: API.Mirror?) async throws -> GuestDownloads.File {
    try Task.checkCancellation()
    let fm = FileManager.default
    try fm.createDirectory(at: cache, withIntermediateDirectories: true)
    let temp = cache.appendingPathComponent(UUID().uuidString + ".opus")
    defer { try? fm.removeItem(at: temp) }
    let reply = try await GuestRequest(op: "download", variant: primary, smaller: smaller,
      path: temp.path, mirror: mirror, playing: feed.ready != nil).run(feed: feed)
    guard reply.path == temp.path, let v = ([primary] + smaller).first(where: { $0.index == reply.index }),
      v.hash.count == 64, v.hash.allSatisfy(\.isHexDigit),
      try temp.resourceValues(forKeys: [.fileSizeKey]).fileSize == v.bytes else {
      throw URLError(.badServerResponse)
    }
    try await LocalOpus.validate(temp)
    try Task.checkCancellation()
    guard online || mirror != nil else { throw CancellationError() }
    let selected = v.rate > 0 ? v.rate : nil
    if let url = cached(v) { return (url, selected) }
    let dest = cache.appendingPathComponent(v.key + ".opus")
    if fm.fileExists(atPath: dest.path) {
      _ = try fm.replaceItemAt(dest, withItemAt: temp)
    } else {
      try fm.moveItem(at: temp, to: dest)
    }
    let files =
      (try? fm.contentsOfDirectory(
        at: cache, includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey])) ?? []
    var bytes = 0
    for url in files.sorted(by: { $0.lastModified > $1.lastModified })
    where url.lastPathComponent.contains("-") && url.lastPathComponent.count > 64 {
      bytes += (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
      if bytes > 512 << 20 && url != dest {
        try? fm.removeItem(at: url)
      }
    }
    return (dest, selected)
  }
}

extension URL {
  fileprivate var lastModified: Date {
    (try? resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate)
      ?? .distantPast
  }
}
