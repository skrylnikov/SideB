import AVFoundation
import Foundation
import ImageIO

enum ArtworkSize {
  case row, card, full
  var thumbnail: Bool { self == .row }
  var pixels: Int {
    switch self {
    case .row: return 128
    case .card: return 640
    case .full: return 1000
    }
  }
}

struct Track: Codable, Identifiable {
  let id, title, artist, album, format: String
  let albumArtist, track, disc, date, genre, recording, release: String?
  var duration: Double
  var meshVersion: String?
  #if os(iOS)
    var variants: [GuestHit.Variant]?
  #endif
  var community: Bool?
  var isImported: Bool { id.hasPrefix("local-") }
  var fromMesh: Bool { community == true || (artworkHash != nil && id.contains(":")) }
  var localSound: LocalSound?
  var energy: Double?
  let cover: Bool?
  var coverHue: Double?
  var artworkHash: String?
  let added: Int?
  let bitrate: Double?
  var recommendation: Recommendation?
  struct Credit: Codable, Hashable { let name, key: String; var role: String? }
  let artists: [Credit]?
  var credits: [Credit] {
    if let artists, !artists.isEmpty { return artists }
    return artist.isEmpty ? [] : [Credit(name: artist, key: artist.lowercased())]
  }

  var fileExtension: String {
    let value = format.lowercased()
    if value == "opus" { return "opus" }
    return ["flac", "m4a", "mp3", "wav", "aac", "alac"].contains(value) ? value : "mp3"
  }
  func downloadExtension(rate: Int?) -> String {
    rate == nil ? fileExtension : "opus"
  }
  var key: String { recording.flatMap { $0.isEmpty ? nil : $0 } ?? id }
  var albumKey, groupArtist, originalAlbum: String?
  var owner: String {
    if let groupArtist, !groupArtist.isEmpty { return groupArtist }
    return albumArtist.flatMap { $0.isEmpty ? nil : $0 } ?? artist
  }
  var year: String { String((date ?? "").prefix(4)) }
  var albumTitle: String { album.isEmpty ? "Без альбома" : album }
  var editionKey: String {
    if let albumKey, !albumKey.isEmpty { return albumKey }
    if let release, !release.isEmpty { return release }
    return owner + "\u{1f}" + album
  }
  var discNumber: String { disc?.split(separator: "/").first.map(String.init) ?? "1" }
  var trackNumber: String? { track?.split(separator: "/").first.map(String.init) }
  var order: String { [discNumber, trackNumber ?? "", title].joined(separator: "/") }
  func matches(_ text: String) -> Bool {
    text.isEmpty || [title, artist, album].contains { $0.localizedCaseInsensitiveContains(text) }
  }
}

extension String {
  var musicName: String {
    split(whereSeparator: { $0.isWhitespace }).joined(separator: " ").lowercased()
      .replacingOccurrences(of: "ё", with: "е")
  }
}

extension Track {
  var networkSong: Bool { fromMesh || meshVersion != nil }
  var editionName: String { owner.musicName + "\u{1f}" + album.musicName }

  func sameSong(_ other: Track) -> Bool {
    guard title.musicName == other.title.musicName, artist.musicName == other.artist.musicName,
      album.musicName == other.album.musicName,
      year.isEmpty || other.year.isEmpty || year == other.year,
      trackNumber == nil || other.trackNumber == nil || trackNumber == other.trackNumber,
      disc == nil || other.disc == nil || discNumber == other.discNumber
    else { return false }
    return duration <= 0 || other.duration <= 0 || abs(duration - other.duration) <= 3
  }
}

extension Array where Element == Track {
  // Keep the original local IDs for playback, sharing and playlist operations.
  var mergedEditions: [Track] {
    var ids = Set<String>()
    var songs = filter { !$0.networkSong && ids.insert($0.id).inserted }
    let local = Dictionary(grouping: songs, by: \.editionName)
    var byTitle = Dictionary(grouping: songs, by: { $0.title.musicName })
    for var t in self where t.networkSong && ids.insert(t.id).inserted {
      let name = t.title.musicName
      if byTitle[name]?.contains(where: { $0.sameSong(t) }) == true { continue }
      let matches = Set((local[t.editionName] ?? []).filter {
        t.year.isEmpty || $0.year.isEmpty || $0.year == t.year
      }.map(\.editionKey))
      if matches.count == 1 {
        t.albumKey = matches.first
      } else {
        t.albumKey = "mesh:" + t.editionName + "\u{1f}" + t.year
      }
      byTitle[name, default: []].append(t)
      songs.append(t)
    }
    return songs
  }

  func exactArtist(_ query: String) -> Track.Credit? {
    let name = query.musicName
    guard !name.isEmpty else { return nil }
    return lazy.flatMap(\.credits).first { $0.name.musicName == name }
  }

  func artistSongs(_ artist: Track.Credit) -> [Track] {
    let name = artist.name.musicName
    let matches = filter { t in
      t.credits.contains { $0.key == artist.key || $0.name.musicName == name }
    }
    let keys = Set(matches.filter { !$0.networkSong }.flatMap(\.credits)
      .filter { $0.name.musicName == name }.map(\.key))
    return matches.filter { t in
      t.credits.contains { $0.key == artist.key }
        || (keys.count <= 1 && (t.networkSong || artist.key == artist.name.lowercased()))
    }.mergedEditions
  }

  func albumSongs(_ track: Track) -> [Track] {
    let matches = filter { t in
      t.editionKey == track.editionKey || (t.editionName == track.editionName
        && (track.year.isEmpty || t.year.isEmpty || track.year == t.year))
    }.mergedEditions
    let key = matches.first { $0.id == track.id }?.editionKey
      ?? matches.first { $0.sameSong(track) }?.editionKey ?? track.editionKey
    return matches.filter { $0.editionKey == key }.albumOrder
  }
}

extension Array where Element == Track {
  var albumOrder: [Track] {
    let keys = map(\.order)
    return indices.sorted { keys[$0].localizedStandardCompare(keys[$1]) == .orderedAscending }.map { self[$0] }
  }
}

struct Taste: Codable {
  var liked: Bool?
  var plays: Int?
  var lastHeard: Double?
  var hidden, heard: Bool?
  var snoozedUntil: Double?
}
struct Profile: Codable {
  var taste: [String: Taste]
  let dates: Bool
  var model: ListenerModel?
  var lessArtists: [String: String]?
  var albums: [String]?
  var datesClearedAt: Int64?
}

struct Playlist: Codable, Identifiable {
  struct Entry: Codable {
    let id: String
    let recording: String?
    let title, artist, album: String
    let origin: String?
    init(_ t: Track) {
      id = t.id
      recording = t.recording ?? ""
      title = t.title
      artist = t.artist
      album = t.album
      origin = nil
    }
  }
  struct Rules: Codable {
    var genre: String
    var from, to, low, high, plays, days: Int?
    var liked: Bool

    func matches(_ t: Track, _ taste: Taste?, now: Date) -> Bool {
      if liked && taste?.liked != true { return false }
      if (taste?.plays ?? 0) < (plays ?? 0) { return false }
      if from != nil || to != nil {
        guard let year = Int((t.date ?? "").prefix(4)),
          year >= (from ?? 0), year <= (to ?? 9999)
        else { return false }
      }
      if low != nil || high != nil {
        guard let energy = t.energy, energy * 100 >= Double(low ?? 0),
          energy * 100 <= Double(high ?? 100)
        else { return false }
      }
      if let days, days > 0 {
        guard let last = taste?.lastHeard,
          now.timeIntervalSince1970 - last / 1000 >= Double(days) * 86400
        else { return false }
      }
      return genre.isEmpty || (t.genre ?? "").localizedCaseInsensitiveContains(genre)
    }
  }
  struct Content: Codable {
    var items: [Entry]
    var rules: Rules?
  }
  var id: Int
  var name: String
  var content: Content
  var version: Int? = nil

  func resolve(in catalog: TrackLibrary, profile: Profile, now: Date = Date()) -> [Track] {
    let tracks = catalog.tracks
    if let rules = content.rules {
      return tracks.filter { rules.matches($0, profile.taste[$0.key], now: now) }
    }
    lazy var recordings = Dictionary(
      tracks.indices.lazy.map { (tracks[$0].key, $0) }, uniquingKeysWith: { first, _ in first })
    return content.items.compactMap { item in
      if let track = catalog[item.id] { return track }
      guard let key = item.recording, !key.isEmpty, let i = recordings[key] else { return nil }
      return tracks[i]
    }
  }
}

struct ArtistCard: Decodable {
  struct Member: Decodable { let name: String }
  struct Entry: Decodable {
    let title, key: String
    let duration: Double
  }
  struct Details: Decodable {
    let bio: String?
    let top: [Entry]?
    let dates: [String: String]?
  }
  let revision: Int?
  let hash, latest, article, description: String?
  let members: [Member]?
  let details: Details?

  func rank(_ track: Track) -> Int {
    details?.top?.firstIndex {
      if track.recording?.hasPrefix("deezer:") == true { return track.recording == $0.key }
      return track.title.musicName == $0.title.musicName && abs(track.duration - $0.duration) <= 4
    } ?? Int.max
  }

  func photoPath(full: Bool) -> String? {
    if let hash, hash.count == 64, hash.allSatisfy(\.isHexDigit) {
      if full, let latest, latest.hasSuffix(".jxl"), latest.count > 4,
        latest.dropLast(4).allSatisfy({ $0.isASCII && $0.isNumber }) {
        return "artist-photos/\(hash)/\(latest)"
      }
      return "artist-photos/\(hash)/thumb.jxl"
    }
    guard let revision else { return nil }
    return "artist-profiles/\(revision)/" + (full ? "photo.jxl" : "thumb.jxl")
  }
}

struct Library {
  let tracks: [Track]
  let lists: [Playlist]?
  let profile: Profile
}

enum APIError: LocalizedError {
  case address, login, expired
  case failed(Int)
  var errorDescription: String? {
    switch self {
    case .address: "Введите HTTPS-адрес сервера или локальный адрес в домашней сети."
    case .login: "Проверьте пароль владельца."
    case .expired: "Сессия истекла. Войдите заново."
    case .failed(409): "Плейлист уже изменён. Обновите список и откройте его заново."
    case .failed(400): "Проверьте название и диапазоны фильтров."
    case .failed(let code): "Сервер SideB вернул ошибку \(code)."
    }
  }
}

private final class NoRedirect: NSObject, URLSessionTaskDelegate {
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
  ) {
    completionHandler(nil)
  }
}

final class API {
  @MainActor protocol GuestStorage: AnyObject {
    var playlists: [Playlist] { get }
    func savePlaylist(_ list: Playlist, delete: Bool) throws
    func history(before: Event?, since: Int) -> [Event]
  }
  @MainActor private lazy var thumbnails: NSCache<NSString, CGImage> = {
    let cache = NSCache<NSString, CGImage>()
    cache.totalCostLimit = 24 * 1024 * 1024
    cache.countLimit = 256
    return cache
  }()

  @MainActor func discardThumbnails() { thumbnails.removeAllObjects() }

  @MainActor var guestArtwork: ((Track, ArtworkSize, Bool) async throws -> Data)?
  @MainActor weak var guestStorage: GuestStorage?
  static let guestRoot = URL(string: "sideb-guest://local/api")!
  var isGuest: Bool { root == Self.guestRoot }
  static func guest() -> API { API() }
  private init() {
    root = Self.guestRoot
    address = root.absoluteString
    session = URLSession(configuration: .ephemeral)
  }
  let root: URL
  private let session: URLSession
  private(set) var token: String?
  let address: String
  @MainActor private var renewal: Task<Void, Error>?
  @MainActor private var invalidated = false
  @MainActor var paused = false {
    didSet {
      guard paused else { return }
      #if os(iOS)
        manifests.removeAll()
      #endif
      session.getAllTasks { tasks in tasks.forEach { $0.cancel() } }
    }
  }
  @MainActor var renewalPassword: (() -> String?)?
  @MainActor var didRenew: ((String) -> Void)?
  @MainActor var expired: (() -> Void)?
  @MainActor func invalidate() {
    invalidated = true
    discardThumbnails()
    guestStorage = nil
    guestArtwork = nil
    renewal?.cancel()
    renewalPassword = nil
    didRenew = nil
    expired = nil
    session.invalidateAndCancel()
  }
  @MainActor func renew(rejected: String?) async throws {
    guard !invalidated else { throw CancellationError() }
    if token != rejected { return }
    if let renewal {
      try await renewal.value
      return
    }
    guard let password = renewalPassword?() else {
      expired?()
      throw APIError.expired
    }
    let task = Task<Void, Error> {
      do { try await self.login(password) } catch APIError.login {
        self.renewalPassword = nil
        self.expired?()
        throw APIError.expired
      }
      try Task.checkCancellation()
      if let token = self.token { self.didRenew?(token) }
    }
    renewal = task
    defer { renewal = nil }
    try await task.value
  }
  private struct Catalog: Decodable { let tracks: [Track] }
  private struct Listener: Decodable { let profile: Profile }

  init(address: String, token: String? = nil) throws {
    guard let url = URL(string: address.trimmingCharacters(in: .whitespacesAndNewlines)),
      let host = url.host?.lowercased(), !host.isEmpty, url.user == nil, url.password == nil,
      url.query == nil, url.fragment == nil, ["", "/"].contains(url.path)
    else { throw APIError.address }
    let octets = host.split(separator: ".", omittingEmptySubsequences: false)
    let ip = octets.compactMap { UInt8($0) }
    let local =
      host.hasSuffix(".local") || host == "localhost"
      || (ip.count == 4 && octets.count == 4
        && (ip[0] == 10 || ip[0] == 127 || (ip[0] == 192 && ip[1] == 168)
          || (ip[0] == 172 && (16...31).contains(ip[1]))))
    guard url.scheme == "https" || (url.scheme == "http" && local) else { throw APIError.address }
    root = url.appendingPathComponent("api")
    self.address = address
    self.token = token
    let config = URLSessionConfiguration.ephemeral
    config.httpShouldSetCookies = false
    config.httpCookieStorage = nil
    config.timeoutIntervalForRequest = 30
    session = URLSession(configuration: config, delegate: NoRedirect(), delegateQueue: nil)
  }

  deinit { session.invalidateAndCancel() }

  @MainActor private func request(
    _ path: String, body: Data? = nil, query: [URLQueryItem] = [], wifiOnly: Bool = false,
    retry: Bool = true
  ) async throws
    -> Data
  {
    guard !invalidated else { throw CancellationError() }
    guard !paused else { throw URLError(.notConnectedToInternet) }
    guard !isGuest else { throw URLError(.unsupportedURL) }
    let sentToken = token
    var url = root.appendingPathComponent(path)
    if !query.isEmpty { url.append(queryItems: query) }
    var req = URLRequest(url: url)
    if path.hasSuffix(".jxl") || path.hasSuffix("/cover") {
      req.setValue("image/jxl", forHTTPHeaderField: "Accept")
    }
    if path.hasPrefix("siftmesh/seed/") { req.timeoutInterval = 3 }
    if wifiOnly {
      req.allowsCellularAccess = false
      req.allowsExpensiveNetworkAccess = false
      req.allowsConstrainedNetworkAccess = false
    }
    if let token { req.setValue("sideb=" + token, forHTTPHeaderField: "Cookie") }
    if let body {
      req.httpMethod = "POST"
      req.httpBody = body
      req.setValue("application/json", forHTTPHeaderField: "Content-Type")
      req.setValue("1", forHTTPHeaderField: "x-sideb")
    }
    let (data, reply) = try await session.data(for: req)
    guard let http = reply as? HTTPURLResponse else { throw URLError(.badServerResponse) }
    if http.statusCode == 401 {
      if path == "login" { throw APIError.login }
      guard retry else {
        expired?()
        throw APIError.expired
      }
      try await renew(rejected: sentToken)
      return try await request(path, body: body, query: query, wifiOnly: wifiOnly, retry: false)
    }
    guard (200...299).contains(http.statusCode) else { throw APIError.failed(http.statusCode) }
    if path == "login" {
      let header = http.value(forHTTPHeaderField: "Set-Cookie") ?? ""
      let cookies = HTTPCookie.cookies(
        withResponseHeaderFields: ["Set-Cookie": header], for: req.url!)
      guard let cookie = cookies.first(where: { $0.name == "sideb" }), !cookie.value.isEmpty else {
        throw APIError.login
      }
      token = cookie.value
    }
    return data
  }

  struct Offer: Decodable {
    let id, source: String
    let ids: [String]
    let index: Int
    let seconds: Double
  }
  struct TransferQueue: Encodable {
    let source = "ios"
    let ids: [String]
    let index: Int
    let seconds: Double
  }
  struct ConnectAction: Encodable {
    let action: String
    var previous: String? = nil
    var queue: TransferQueue? = nil
    var id: String? = nil
  }
  enum ConnectError: LocalizedError {
    case changed, missing, unsupported, invalid
    var errorDescription: String? {
      switch self {
      case .changed: "Передача изменилась или истекла. Обновите SideB Connect."
      case .missing: "Некоторые треки недоступны. Обновите библиотеку."
      case .unsupported: "Обновите сервер для SideB Connect."
      case .invalid: "Не удалось передать очередь. Проверьте её размер и позицию."
      }
    }
  }
  @MainActor func handoff(_ command: ConnectAction? = nil) async throws -> Offer? {
    do {
      let body = try command.map { try JSONEncoder().encode($0) }
      let data = try await request("connect", body: body)
      return try JSONDecoder().decode(Offer?.self, from: data)
    } catch APIError.failed(409) { throw ConnectError.changed } catch APIError.failed(404) {
      throw ConnectError.unsupported
    } catch APIError.failed(400) { throw ConnectError.invalid }
  }

  func login(_ password: String) async throws {
    _ = try await request("login", body: JSONEncoder().encode(password))
  }

  struct Event: Decodable {
    let seq, at: Int
    let seconds: Double?
    let kind, track: String
    let item: Playlist.Entry?
  }
  @MainActor func history(before: Event? = nil, since: Int = 0) async throws -> [Event] {
    if isGuest || paused, let guestStorage { return guestStorage.history(before: before, since: since) }
    var query = [URLQueryItem(name: "since", value: String(since))]
    if let before {
      query += [
        .init(name: "before", value: String(before.at)),
        .init(name: "seq", value: String(before.seq)),
      ]
    }
    return try JSONDecoder().decode([Event].self, from: await request("history", query: query))
  }
  @MainActor @discardableResult func save(_ list: Playlist, delete: Bool = false, requestID: UUID? = nil) async throws -> Int {
    if isGuest, let guestStorage {
      try guestStorage.savePlaylist(list, delete: delete)
      return list.id
    }
    struct Reply: Decodable { let id: Int }
    struct Change: Encodable {
      let request: UUID?
      let id, version: Int?
      let name: String
      let content: Playlist.Content
      let delete: Bool
    }
    let body = Change(
      request: requestID, id: list.id <= 0 ? nil : list.id, version: list.version, name: list.name,
      content: delete ? .init(items: [], rules: nil) : list.content, delete: delete)
    let data = try await request("playlists", body: JSONEncoder().encode(body))
    return try JSONDecoder().decode(Reply.self, from: data).id
  }
  @MainActor func playlists() async throws -> [Playlist]? {
    if isGuest, let guestStorage { return guestStorage.playlists }
    do {
      return try JSONDecoder().decode([Playlist].self, from: await request("playlists"))
    } catch APIError.failed(404) { return nil }
  }

  func soundIndex(cache: URL?) async throws -> SoundIndex {
    let data = try await request("lab")
    let index = try JSONDecoder().decode(SoundIndex.self, from: data)
    try Task.checkCancellation()
    if let cache { try? data.write(to: cache, options: .atomic) }
    return index
  }

  func distributedTracks(for seed: Track) async throws -> [Track] {
    struct Result: Decodable { let remote: [Track] }
    let data = try await request("siftmesh/wave/\(seed.id)")
    if data.isEmpty { return [] }
    return try JSONDecoder().decode(Result.self, from: data).remote.filter {
      $0.id.wholeMatch(of: #/(?:nas|mac|mesh)-[0-9a-f]{32}/#) != nil &&
        $0.meshVersion?.wholeMatch(of: #/[0-9a-f]{64}-[0-9]{1,3}/#) != nil
    }
  }

  func mesh(_ query: MeshQuery) async throws -> MeshResult {
    let data = try await request(query.path, body: JSONEncoder().encode(query.payload))
    return try JSONDecoder().decode(MeshResult.self, from: data)
  }

  #if os(iOS)
    struct Mirror: Encodable {
      let url, metainfo: String
      let `public`: Bool
    }
    private struct Manifest: Decodable { let ticket, metainfo: String }
    @MainActor private var manifests: [(hash: String, expires: Date, info: Manifest)] = []
    @MainActor func mirror(_ hash: String, peers: Bool) async throws -> Mirror {
      guard !paused, !invalidated else { throw CancellationError() }
      guard hash.wholeMatch(of: #/[a-f0-9]{64}/#) != nil else { throw URLError(.badURL) }
      let info: Manifest
      if let match = manifests.first(where: { $0.hash == hash && $0.expires > Date() }) {
        info = match.info
      } else {
        let data = try await request("siftmesh/seed/\(hash)")
        try Task.checkCancellation()
        // A queue lookup and playback can overlap. Keep the first ticket
        // so the torrent with verified prefixes remains reusable.
        guard !paused, !invalidated else { throw CancellationError() }
        manifests.removeAll { $0.expires <= Date() }
        if let match = manifests.first(where: { $0.hash == hash }) {
          info = match.info
        } else {
          info = try JSONDecoder().decode(Manifest.self, from: data)
          guard UUID(uuidString: info.ticket) != nil, info.metainfo.utf8.count <= 699052 else {
            throw URLError(.badServerResponse)
          }
          if manifests.count >= 24 { manifests.removeFirst() }
          manifests.append((hash, Date().addingTimeInterval(600), info))
        }
      }
      let url = root.appendingPathComponent("seed/\(info.ticket)", isDirectory: true)
      return Mirror(url: url.absoluteString, metainfo: info.metainfo, public: peers)
    }
  #endif

  func artistCard(_ key: String) async throws -> ArtistCard {
    try JSONDecoder().decode(ArtistCard.self, from: await request("artist-card",query:[.init(name:"artist",value:key)]))
  }
  func artistImage(_ path: String) async throws -> Data { try await request(path) }

  @concurrent func library() async throws -> Library {
    async let tracks = request("tracks", query: [.init(name: "torrents", value: "true")])
    async let lists = playlists()
    async let listener = request("listener")
    let decoder = JSONDecoder()
    return try await Library(
      tracks: decoder.decode(Catalog.self, from: tracks).tracks.sorted {
        $0.title.localizedStandardCompare($1.title) == .orderedAscending
      },
      lists: lists,
      profile: decoder.decode(Listener.self, from: listener).profile)
  }

  @MainActor func transferRequest(_ t: Track, wifiOnly: Bool = false, opus: Int? = nil, legacy: Bool = false) throws
    -> URLRequest
  {
    guard !paused, !isGuest, !t.fromMesh else { throw URLError(.unsupportedURL) }
    let kind: String
    if legacy {
      kind = opus.map { "opus\($0).m4a" } ?? (t.format.lowercased() == "opus" ? "opus.m4a" : "audio")
    } else {
      kind = opus.map { "opus\($0)" } ?? "audio"
    }
    var req = URLRequest(url: root.appendingPathComponent("tracks/\(t.id)/\(kind)"))
    req.setValue("1", forHTTPHeaderField: "X-SideB-Download")
    if wifiOnly {
      req.allowsCellularAccess = false
      req.allowsExpensiveNetworkAccess = false
      req.allowsConstrainedNetworkAccess = false
    }
    guard let token else { throw APIError.expired }
    req.setValue("sideb=" + token, forHTTPHeaderField: "Cookie")
    return req
  }
  @MainActor func download(
    _ t: Track, to file: URL, wifiOnly: Bool = false, opus: Int? = nil, retry: Bool = true
  )
    async throws
  {
    let req = try transferRequest(t, wifiOnly: wifiOnly, opus: opus)
    let sentToken = token
    let (temp, reply) = try await session.download(for: req)
    defer { try? FileManager.default.removeItem(at: temp) }
    guard let http = reply as? HTTPURLResponse else { throw URLError(.badServerResponse) }
    if http.statusCode == 401 {
      guard retry else {
        expired?()
        throw APIError.expired
      }
      try await renew(rejected: sentToken)
      return try await download(t, to: file, wifiOnly: wifiOnly, opus: opus, retry: false)
    }
    guard http.statusCode == 200 else { throw APIError.failed(http.statusCode) }
    try FileManager.default.moveItem(at: temp, to: file)
  }

  @concurrent static func readArtwork(_ file: URL) async -> Data? {
    guard !Task.isCancelled else { return nil }
    return try? Data(contentsOf: file)
  }

  @concurrent private static func decodeThumbnail(_ data: Data, edge: Int) async -> CGImage? {
    guard !Task.isCancelled, let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
    return CGImageSourceCreateThumbnailAtIndex(source, 0, [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceThumbnailMaxPixelSize: edge,
      kCGImageSourceShouldCacheImmediately: true
    ] as CFDictionary)
  }

  @MainActor func thumbnail(_ track: Track, local: URL?, offline: Bool, size: ArtworkSize) async -> CGImage? {
    guard !invalidated, !Task.isCancelled else { return nil }
    let key = "\(size)-\(offline)-\(track.artworkHash ?? "")-\(track.id)-\(local?.absoluteString ?? "")" as NSString
    if let image = thumbnails.object(forKey: key) { return image }
    guard let data = try? await artwork(track, local: local, offline: offline, size: size),
      let image = await Self.decodeThumbnail(data, edge: size.pixels), !Task.isCancelled, !invalidated
    else { return nil }
    // A mesh card can still upgrade from its 128 px preview.
    if !(track.fromMesh && size == .card && image.width <= 128) {
      thumbnails.setObject(image, forKey: key, cost: image.bytesPerRow * image.height)
    }
    return image
  }

  @MainActor func artwork(_ track: Track, local: URL? = nil, offline: Bool = false, wifiOnly: Bool = false, size: ArtworkSize = .full)
    async throws -> Data
  {
    if let local, let data = await Self.readArtwork(local) {
      try Task.checkCancellation()
      // Older downloads can contain just the 128 px fallback.
      if track.fromMesh, !size.thumbnail, let guestArtwork,
        let source = CGImageSourceCreateWithData(data as CFData, nil),
        let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
        info[kCGImagePropertyPixelWidth] as? Int == 128,
        let cover = try? await guestArtwork(track, size, offline)
      { return cover }
      return data
    }
    try Task.checkCancellation()
    if isGuest || track.fromMesh, let guestArtwork { return try await guestArtwork(track, size, offline) }
    guard !offline else { throw URLError(.notConnectedToInternet) }
    return try await request("tracks/\(track.id)/cover",
      query: [.init(name: "size", value: String(size.pixels))], wifiOnly: wifiOnly)
  }

  func waveform(_ track: Track) async throws -> [UInt8] {
    try JSONDecoder().decode([UInt8].self, from: await request("tracks/\(track.id)/waveform"))
  }

  func gain(_ track: Track) async throws -> ReplayGain {
    try JSONDecoder().decode(ReplayGain.self, from: await request("tracks/\(track.id)/gain"))
  }
  @MainActor func opusRequest(_ track: Track, rate: Int?) -> URLRequest? {
    guard !paused, !track.fromMesh, let token else { return nil }
    var url: URL
    if let version = track.meshVersion {
      let profile = rate.map { "opus\($0)" } ?? "original"
      url = root.appendingPathComponent("siftmesh/audio/\(track.id)/\(version)/\(profile)")
      if let rate, rate < 160 { url.append(queryItems: [.init(name: "fast", value: "0")]) }
    } else {
      guard track.format.lowercased() == "opus" else { return nil }
      let profile = rate.map { "opus\($0)" } ?? "audio"
      url = root.appendingPathComponent("tracks/\(track.id)/\(profile)")
    }
    var request = URLRequest(url: url)
    request.setValue("sideb=" + token, forHTTPHeaderField: "Cookie")
    request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
    return request
  }

  @MainActor func asset(_ track: Track, opus: Int? = nil) -> AVURLAsset {
    if isGuest || paused || track.fromMesh { return AVURLAsset(url: Self.guestRoot) }
    let kind =
      opus.map { "opus\($0).m4a" } ?? (track.format.lowercased() == "opus" ? "opus.m4a" : "audio")
    let url: URL
    if let version = track.meshVersion {
      let profile = opus.map { "opus\($0)" } ?? "original"
      url = root.appendingPathComponent("siftmesh/audio/\(track.id)/\(version)/apple-\(profile)")
    } else {
      url = root.appendingPathComponent("tracks/\(track.id)/\(kind)")
    }
    var properties: [HTTPCookiePropertyKey: Any] = [
      .name: "sideb", .value: token ?? "", .domain: root.host!, .path: "/api/",
    ]
    if root.scheme == "https" { properties[.secure] = "TRUE" }
    let cookie = HTTPCookie(properties: properties)
    let type = kind == "audio" ? track.format.lowercased() : "m4a"
    var options: [String: Any] = [AVURLAssetHTTPCookiesKey: [cookie].compactMap { $0 }]
    if track.meshVersion != nil { return AVURLAsset(url: url, options: options) }
    options[AVURLAssetOverrideMIMETypeKey] =
      ["mp3": "audio/mpeg", "flac": "audio/flac", "m4a": "audio/mp4"][type]
    return AVURLAsset(url: url, options: options)
  }

  struct Action: Codable {
    let id, kind, track: String
    let seconds: Double
    let value: Bool?
    var context: [Double]?
    let year: Int?
    var at: Int64?
    var item: Playlist.Entry?
    init(likedKey: String) {
      id = UUID().uuidString
      kind = "like"
      track = likedKey
      seconds = 0
      value = true
      year = nil
    }
    init(_ kind: String, track t: Track, dates: Bool, seconds: Double = 0, like: Bool? = nil) {
      let now = Date()
      id = UUID().uuidString
      self.kind = kind
      track = t.key
      self.seconds = seconds
      value = like
      context = kind == "skip" ? nil : t.recommendation?.context
      year = kind == "finish" ? Calendar(identifier: .gregorian).component(.year, from: now) : nil
      at = dates ? Int64(now.timeIntervalSince1970 * 1000) : nil
      item = dates && ["heard", "finish"].contains(kind) ? Playlist.Entry(t) : nil
    }
    func apply(to profile: inout Profile) {
      if let context, kind != "skip" {
        let update = Feedback(model: profile.model, context: context, kind: kind, value: value)
        if let model: ListenerModel = recommend(3, update) { profile.model = model }
      }
      switch kind {
      case "like":
        profile.taste[track, default: Taste()].liked = value
        profile.taste[track]?.hidden = false
      case "heard", "finish":
        profile.taste[track, default: Taste()].heard = true
        if let at, profile.dates {
          let old = profile.taste[track]?.lastHeard ?? 0
          profile.taste[track]?.lastHeard = max(Double(at), old)
        }
        if kind == "finish" {
          let n = profile.taste[track]?.plays ?? 0
          profile.taste[track]?.plays = n + 1
        }
      default: break
      }
    }
  }
  func send(_ events: [Action]) async throws {
    _ = try await request("listener", body: JSONEncoder().encode(events))
  }
  func event(_ kind: String, track: Track, dates: Bool, seconds: Double = 0, like: Bool? = nil)
    async throws
  {
    try await send([Action(kind, track: track, dates: dates, seconds: seconds, like: like)])
  }
}
