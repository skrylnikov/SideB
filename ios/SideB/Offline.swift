import AVFoundation
import Accelerate
import CryptoKit
import Foundation
import Observation

@MainActor @Observable
final class Offline {
  let journal: OfflineJournal
  private let files: Directory
  private var root: URL { files.root }
  private var guest: Bool { files.guest }

  @MainActor struct Directory {
    let root: URL
    let guest: Bool
    private let openedAt = Offline.generation

    var isCurrent: Bool { !guest || openedAt == Offline.generation }
    func checkCurrent() throws {
      guard isCurrent else { throw CancellationError() }
    }

    func ensureRoot() throws {
      try checkCurrent()
      var dir = root
      try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
      var flags = URLResourceValues()
      flags.isExcludedFromBackup = true
      try dir.setResourceValues(flags)
    }

    func write<T: Encodable>(_ value: T, _ name: String) throws {
      try ensureRoot()
      try JSONEncoder().encode(value).write(to: root.appending(path: name), options: .atomic)
      Offline.changed(root)
    }
  }

  struct Entry: Codable {
    var track: Track
    var taste: Taste?
    let bytes: Int64
    var coverBytes: Int64?
    var gain: ReplayGain?
    var cachedAt: Date?
    var size: Int64 { bytes + (coverBytes ?? 0) }
    var cacheSize: Int64 { cachedAt == nil ? 0 : size }
    var mixOpus: Bool?
    var opusRate: Int?
    var storedExtension: String?
    var ext: String {
      storedExtension ?? (track.format.lowercased() == "opus" ? "mp3" : track.fileExtension)
    }
  }
  struct Preferences: Codable {
    var serverPaused: Bool?
    var peerConsent: Bool?
    var musicLibrary: Bool?
    var musicFolders: [String: Data]?
    var discovery: Int?
    var artistNames: Set<String>?
    var mixes: Set<Mix>?
    var limitMB = 512
    var ahead = AheadPlan.automatic
    var autoFavorites = false
    var compactMobile = false
    var streaming: StreamingMode?
    var downloadMode: StreamingMode?
    var downloads: StreamingMode { downloadMode ?? .high }
    var normalize: Bool?
    var mode: StreamingMode { streaming ?? (compactMobile ? .compact : .adaptive) }
    var excluded = Set<String>()
    var limit: Int64 { Int64(limitMB) * 1024 * 1024 }
  }
  private(set) var preferences = Preferences()
  private(set) var mixBook = MixBook()
  func saveMixes(_ book: MixBook) throws {
    try files.write(book, "mixes.json")
    mixBook = book
  }

  func importLocal(_ source: Offline, remote: Library) throws {
    try journal.importLocal(source.journal, remote: remote) {
      try source.files.checkCurrent()
      try files.ensureRoot()
      for (id, entry) in source.entries where entry.cachedAt == nil {
        if try reuse(entry.track, cache: false) { continue }
        let tmp = root.appending(path: "pending-" + UUID().uuidString)
        try fm.createDirectory(at: tmp, withIntermediateDirectories: false)
        defer { try? fm.removeItem(at: tmp) }
        let audio = "audio." + entry.ext
        try fm.linkItem(at: source.folder(id).appending(path: audio), to: tmp.appending(path: audio))
        if entry.coverBytes != nil {
          try fm.linkItem(at: source.folder(id).appending(path: "cover.jpg"), to: tmp.appending(path: "cover.jpg"))
        }
        try install(entry, from: tmp)
      }
    }
  }

  private(set) var bytes: Int64 = 0
  private(set) var cachedBytes: Int64 = 0

  // An import and the player can open the same folder. A pin must survive eviction in either.
  private static let stores = NSHashTable<Offline>.weakObjects()

  private func setEntry(_ id: String, _ entry: Entry?, trackChanged: Bool = true) {
    Self.changed(root)
    for store in Self.stores.allObjects where store.root == root && store.files.isCurrent {
      if trackChanged { store.ordered = nil }
      store.indexEntry(id, entry)
    }
  }

  private func indexEntry(_ id: String, _ entry: Entry?) {
    let old = entries[id]
    entries[id] = entry
    let total = (entry?.size ?? 0) - (old?.size ?? 0)
    let cached = (entry?.cacheSize ?? 0) - (old?.cacheSize ?? 0)
    if total != 0 { bytes += total }
    if cached != 0 { cachedBytes += cached }
  }

  func isCached(_ t: Track) -> Bool { entries[t.id]?.cachedAt != nil }
  func configure(_ next: Preferences) throws {
    try files.write(next, "preferences.json")
    preferences = next
  }
  func evict(to budget: Int64, protect: Set<String> = []) throws {
    guard cachedBytes > budget else { return }
    let candidates = entries.compactMap { id, entry -> (String, Date)? in
      guard let date = entry.cachedAt, !protect.contains(id) else { return nil }
      return (id, date)
    }.sorted { $0.1 < $1.1 }
    for (id, _) in candidates {
      if cachedBytes <= budget { break }
      try remove(id: id)
    }
  }
  private func update(_ entry: Entry, trackChanged: Bool = false) throws {
    try files.checkCurrent()
    try JSONEncoder().encode(entry).write(
      to: folder(entry.track.id).appending(path: "info.json"), options: .atomic)
    setEntry(entry.track.id, entry, trackChanged: trackChanged)
  }
  func saveGain(_ gain: ReplayGain, for id: String) throws {
    guard var entry = entries[id], entry.gain == nil else { return }
    entry.gain = gain
    try update(entry)
  }
  func pin(_ t: Track) throws {
    guard var entry = entries[t.id], entry.cachedAt != nil else { return }
    entry.cachedAt = nil
    try update(entry)
  }
  func touch(_ t: Track) {
    guard var entry = entries[t.id], entry.cachedAt != nil else { return }
    entry.cachedAt = Date()
    try? update(entry)
  }
  private let fm = FileManager.default
  private(set) var entries: [String: Entry] = [:]
  @ObservationIgnored private var ordered: [Track]?
  typealias Linked = [String: (track: Track, url: URL)]
  private(set) var linked: Linked = [:]

  nonisolated private static func orderedTracks(_ entries: [String: Entry], _ linked: Linked) -> [Track] {
    (entries.values.map(\.track) + linked.values.compactMap { entries[$0.track.id] == nil ? $0.track : nil }).albumOrder
  }

  func replaceLinked(_ found: Linked) async throws {
    guard !found.isEmpty || !linked.isEmpty else { return }
    let scan = UUID()
    Self.scans[scan] = root
    let sorted = await Self.sortSources(entries, found)
    let unchanged = Self.scans.removeValue(forKey: scan) != nil
    try Task.checkCancellation()
    try files.checkCurrent()
    linked = found
    ordered = unchanged ? sorted : nil
  }

  @concurrent nonisolated private static func sortSources(_ entries: [String: Entry], _ linked: Linked) async -> [Track] {
    orderedTracks(entries, linked)
  }
  let sources = MusicSources()
  var tracks: [Track] {
    let entries = entries, linked = linked
    if let ordered { return ordered }
    let songs = Self.orderedTracks(entries, linked)
    ordered = songs
    return songs
  }
  nonisolated private static let hex = Array("0123456789abcdef".utf8)
  nonisolated private static func digest(_ text: String) -> String {
    var bytes = [UInt8]()
    bytes.reserveCapacity(64)
    for byte in SHA256.hash(data: Data(text.utf8)) {
      bytes.append(hex[Int(byte >> 4)])
      bytes.append(hex[Int(byte & 15)])
    }
    return String(decoding: bytes, as: UTF8.self)
  }
  private static func directory(server: URL, base: URL) -> URL {
    base.appending(path: "SideB/Offline").appending(path: digest(server.absoluteString))
  }
  // Reject writes from a previous guest session that outlived logout.
  private static var generation = 0
  private static var activeWrites = Set<String>()
  static func resetGuest(base: URL = .applicationSupportDirectory) throws {
    generation += 1
    let guest = directory(server: API.guestRoot, base: base)
    do { try FileManager.default.removeItem(at: guest) }
    catch CocoaError.fileNoSuchFile {}
  }
  private struct Snapshot {
    let journal: OfflineJournal.Snapshot
    let preferences: Preferences
    let mixes: MixBook
    let published: [Track]
    var entries: [String: Entry] = [:]
    var ordered: [Track] = []
    var pending: [URL] = []
    var bytes: Int64 = 0
    var cached: Int64 = 0

    init(root: URL, guest: Bool) {
      let decoder = JSONDecoder()
      func read<T: Decodable>(_ name: String, _ fallback: T) -> T {
        guard let data = try? Data(contentsOf: root.appending(path: name)) else { return fallback }
        return (try? decoder.decode(T.self, from: data)) ?? fallback
      }
      journal = OfflineJournal.Snapshot(root: root, guest: guest)
      preferences = read("preferences.json", Preferences())
      mixes = read("mixes.json", MixBook())
      published = guest ? [] : read("published.json", [Track]())
      let dirs = (try? FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? []
      entries.reserveCapacity(dirs.count)
      for dir in dirs {
        if Task.isCancelled { return }
        if dir.lastPathComponent.hasPrefix("pending-") {
          pending.append(dir)
          continue
        }
        guard dir.lastPathComponent.count == 64, let stored = try? Offline.readEntry(dir, decoder: decoder),
          stored.valid else { continue }
        let entry = stored.entry
        entries[entry.track.id] = entry
        bytes += entry.size
        cached += entry.cacheSize
      }
      ordered = entries.values.map(\.track).albumOrder
    }

    @concurrent static func load(root: URL, guest: Bool) async -> Snapshot {
      Snapshot(root: root, guest: guest)
    }
  }

  // A concurrent import or pin makes an in-flight directory scan stale.
  private static var scans: [UUID: URL] = [:]
  private static func changed(_ root: URL) {
    if !scans.isEmpty { scans = scans.filter { $0.value != root } }
  }

  static func open(server: URL, base: URL = .applicationSupportDirectory) async throws -> Offline {
    let files = Directory(root: directory(server: server, base: base), guest: server == API.guestRoot)
    while true {
      try Task.checkCancellation()
      let scan = UUID()
      scans[scan] = files.root
      let snapshot = await Snapshot.load(root: files.root, guest: files.guest)
      let unchanged = scans.removeValue(forKey: scan) != nil
      try Task.checkCancellation()
      try files.checkCurrent()
      guard unchanged else { continue }
      return Offline(files: files, snapshot: snapshot)
    }
  }

  private init(files: Directory, snapshot: Snapshot) {
    self.files = files
    journal = OfflineJournal(files: files, snapshot: snapshot.journal)
    mixBook = snapshot.mixes
    preferences = snapshot.preferences
    if preferences.streaming == .original { preferences.streaming = .high }
    if guest && preferences.downloadMode == .original { preferences.downloadMode = .high }
    publishedTracks = snapshot.published
    entries = snapshot.entries
    ordered = snapshot.ordered
    bytes = snapshot.bytes
    cachedBytes = snapshot.cached
    for dir in snapshot.pending where !Self.activeWrites.contains(dir.lastPathComponent) {
      try? fm.removeItem(at: dir)
    }
    Self.stores.add(self)
  }

  nonisolated private static func readEntry(_ dir: URL, decoder: JSONDecoder = JSONDecoder()) throws -> (entry: Entry, valid: Bool) {
    let data = try Data(contentsOf: dir.appending(path: "info.json"))
    var entry = try decoder.decode(Entry.self, from: data)
    guard dir.lastPathComponent == Self.digest(entry.track.id), !entry.ext.contains("/") else {
      throw CocoaError(.fileReadCorruptFile)
    }
    let audio = dir.appending(path: "audio." + entry.ext)
    do {
      let info = try audio.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
      guard info.isRegularFile == true, let size = info.fileSize, size > 0, Int64(size) == entry.bytes
      else { return (entry, false) }
    } catch CocoaError.fileReadNoSuchFile { return (entry, false) }
    if entry.coverBytes != nil || entry.track.cover == true {
      let size = try? dir.appending(path: "cover.jpg").resourceValues(forKeys: [.fileSizeKey]).fileSize
      entry.coverBytes = size.flatMap { $0 > 0 ? Int64($0) : nil }
    }
    return (entry, true)
  }

  private func install(_ entry: Entry, from tmp: URL) throws {
    try files.checkCurrent()
    var entry = entry
    let id = entry.track.id
    let dest = folder(id)
    let exists = fm.fileExists(atPath: dest.path)
    if exists {
      // A second Offline instance may have finished the same download.
      let stored = try Self.readEntry(dest)
      if stored.valid {
        setEntry(id, stored.entry)
        if entry.cachedAt == nil { try pin(entry.track) }
        return
      }
      if stored.entry.cachedAt == nil { entry.cachedAt = nil }
    }
    try JSONEncoder().encode(entry).write(to: tmp.appending(path: "info.json"))
    if exists {
      _ = try fm.replaceItemAt(dest, withItemAt: tmp)
    } else {
      try fm.moveItem(at: tmp, to: dest)
    }
    setEntry(id, entry)
  }
  var transfersURL: URL { root.appending(path: "Transfers") }
  func prepareTransfers() throws {
    try files.ensureRoot()
    try fm.createDirectory(at: transfersURL, withIntermediateDirectories: true)
  }
  private(set) var publishedTracks: [Track] = []
  func rememberPublished(_ tracks: [Track]) throws {
    try files.write(tracks, "published.json")
    publishedTracks = tracks
  }
  func saveSourceIndex(_ tracks: [String: Track]) throws {
    try files.write(tracks, "sources.json")
  }
  func analyzeImports() async throws {
    for entry in entries.values where entry.track.isImported && entry.track.localSound == nil {
      try Task.checkCancellation()
      guard let url = file(entry.track),
        let sound = try? await LocalSound.analyze(AVURLAsset(url: url), seconds: entry.track.duration),
        var current = entries[entry.track.id] else { continue }
      current.track.localSound = sound
      current.track.energy = sound.energy
      try update(current, trackChanged: true)
    }
  }
  var sourcesURL: URL { root.appending(path: "sources.json") }
  var indexURL: URL { root.appending(path: "sound.json") }
  private func folder(_ id: String) -> URL { root.appending(path: Self.digest(id)) }
  func hasFile(_ t: Track) -> Bool { entries[t.id] != nil || linked[t.id] != nil }
  func file(_ t: Track) -> URL? {
    guard let entry = entries[t.id] else { return linked[t.id]?.url }
    return folder(t.id).appending(path: "audio." + entry.ext)
  }
  func fillCover(_ t: Track, api: API, wifiOnly: Bool) async {
    guard t.cover == true, entries[t.id]?.coverBytes == nil,
      let data = try? await api.artwork(t, wifiOnly: wifiOnly), !data.isEmpty, !Task.isCancelled,
      var entry = entries[t.id], entry.coverBytes == nil
    else { return }
    do {
      try files.checkCurrent()
      try data.write(to: folder(t.id).appending(path: "cover.jpg"), options: .atomic)
      entry.coverBytes = Int64(data.count)
      try update(entry)
    } catch {}
  }
  func coverFile(_ t: Track) -> URL? {
    guard entries[t.id]?.coverBytes != nil else { return nil }
    return folder(t.id).appending(path: "cover.jpg")
  }
  func remove(_ t: Track) throws { try remove(id: t.id) }

  private func remove(id: String) throws {
    try files.checkCurrent()
    guard entries[id] != nil else { return }
    do { try fm.removeItem(at: folder(id)) }
    catch CocoaError.fileNoSuchFile {}
    setEntry(id, nil)
  }
  private var skippedSizes: [String: Int64] = [:]

  func fitsCache(_ track: Track, rate: Int?, protect: Set<String>) -> Bool {
    let duration = track.duration.isFinite ? min(max(track.duration, 0), 604800) : 0
    var required = Int64(duration * Double(rate ?? 160) * 125)
    #if os(iOS)
      if let variant = GuestHit.Variant.published(track.variants, rate: rate) {
        required = Int64(variant.bytes)
      }
    #endif
    return (skippedSizes[track.id] ?? required) <= availableCache(protect: protect)
  }

  private func availableCache(protect: Set<String>) -> Int64 {
    let reserved = protect.reduce(Int64(0)) { sum, id in
      guard let entry = entries[id], entry.cachedAt != nil else { return sum }
      return sum + entry.size
    }
    return preferences.limit - reserved
  }

  func makeRoom(for bytes: Int64, protect: Set<String>) throws -> Bool {
    // Don't evict useful files if the new one cannot fit even after eviction.
    guard bytes <= availableCache(protect: protect) else { return false }
    try evict(to: preferences.limit - bytes, protect: protect)
    return true
  }

  private func reuse(_ track: Track, cache: Bool) throws -> Bool {
    guard entries[track.id] != nil else { return false }
    if !cache { try pin(track) }
    return true
  }

  func save(
    _ t: Track, api: API, taste: Taste?, cache: Bool = false, wifiOnly: Bool = false,
    protect: Set<String> = [], staged: URL? = nil, mix: Bool = false, stagedRate: Int? = nil
  ) async throws {
    if try reuse(t, cache: cache) { return }
    try files.ensureRoot()
    let rate = staged == nil ? preferences.downloads.rate(adaptive: 160) : stagedRate
    if mix && !fitsCache(t, rate: rate, protect: protect) { return }
    let tmp = root.appending(path: "pending-" + UUID().uuidString)
    try fm.createDirectory(at: tmp, withIntermediateDirectories: false)
    Self.activeWrites.insert(tmp.lastPathComponent)
    defer {
      Self.activeWrites.remove(tmp.lastPathComponent)
      try? fm.removeItem(at: tmp)
    }
    let ext = staged?.pathExtension ?? t.downloadExtension(rate: rate)
    let file = tmp.appending(path: "audio." + ext)
    if let staged {
      try fm.linkItem(at: staged, to: file)
    } else {
      try await api.download(t, to: file, wifiOnly: wifiOnly, opus: rate)
    }
    if ext == "opus" {
      try await LocalOpus.validate(file)
    } else {
      let asset = AVURLAsset(url: file)
      guard try await asset.load(.isPlayable) else { throw URLError(.cannotDecodeContentData) }
    }
    try Task.checkCancellation()
    let size = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    guard size > 0 else { throw URLError(.zeroByteResource) }
    var clean = t
    clean.recommendation = nil
    var entry = Entry(track: clean, taste: taste, bytes: Int64(size), storedExtension: ext)
    entry.opusRate = rate
    if mix && rate != nil { entry.mixOpus = true }
    if staged == nil, t.cover == true, let data = try? await api.artwork(t, wifiOnly: wifiOnly),
      !data.isEmpty,
      (try? data.write(to: tmp.appending(path: "cover.jpg"))) != nil
    {
      entry.coverBytes = Int64(data.count)
    }
    try Task.checkCancellation()
    try files.checkCurrent()
    // Another transfer may have cached this track while the manual download was awaiting I/O.
    if try reuse(t, cache: cache) { return }
    if cache {
      if mix { skippedSizes[t.id] = entry.size }
      guard try makeRoom(for: entry.size, protect: protect) else { return }
      entry.cachedAt = Date()
    }
    try install(entry, from: tmp)
    skippedSizes[t.id] = nil
  }
}

extension Offline {
  // Read only a small PCM block at a time, including for files saved before 0.9.4.
  nonisolated static func localWaveform(_ file: URL, cacheInPlace: Bool = true) async throws -> [UInt8] {
    let cache = file.deletingLastPathComponent().appending(path: "waveform.bin")
    if cacheInPlace, let data = try? Data(contentsOf: cache), data.count == 384 { return Array(data) }
    if file.pathExtension == "opus" {
      let bytes = try LocalOpus.waveform(file)
      if cacheInPlace { try? Data(bytes).write(to: cache, options: .atomic) }
      return bytes
    }
    let asset = AVURLAsset(url: file)
    guard let track = try await asset.loadTracks(withMediaType: .audio).first else { return [] }
    let duration = try await asset.load(.duration).seconds
    guard duration.isFinite, duration > 0 else { return [] }
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(
      track: track,
      outputSettings: [
        AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 32,
        AVLinearPCMIsFloatKey: true, AVLinearPCMIsNonInterleaved: false,
      ])
    reader.add(output)
    guard reader.startReading() else { throw reader.error ?? URLError(.cannotDecodeContentData) }
    defer { reader.cancelReading() }
    var levels = [Double](repeating: 0, count: 384)
    var counts = [Int](repeating: 0, count: levels.count)
    while let sample = output.copyNextSampleBuffer() {
      try Task.checkCancellation()
      guard let block = CMSampleBufferGetDataBuffer(sample) else { continue }
      let start = CMSampleBufferGetPresentationTimeStamp(sample).seconds
      let length = CMSampleBufferGetDuration(sample).seconds
      guard start.isFinite, length.isFinite else { continue }
      let bytes = CMBlockBufferGetDataLength(block)
      var pcm = [Float](repeating: 0, count: bytes / 4)
      guard bytes > 0, bytes % 4 == 0,
        pcm.withUnsafeMutableBytes({ ptr in
          CMBlockBufferCopyDataBytes(
            block, atOffset: 0, dataLength: bytes, destination: ptr.baseAddress!)
        }) == noErr
      else { continue }
      let stride = length / Double(pcm.count)
      var offset = 0
      while offset < pcm.count {
        let i = Int(min(383, max(0, (start + Double(offset) * stride) * 384 / duration)))
        let boundary = Double(i + 1) * duration / 384
        let limit = stride > 0 && i < 383 ? ceil((boundary - start) / stride) : Double(pcm.count)
        let end = Int(max(Double(offset + 1), min(Double(pcm.count), limit)))
        levels[i] += Double(vDSP.sumOfSquares(pcm[offset..<end]))
        counts[i] += end - offset
        offset = end
      }
    }
    guard reader.status == .completed, counts.contains(where: { $0 > 0 }) else {
      throw reader.error ?? URLError(.cannotDecodeContentData)
    }
    let bytes = waveformBytes(levels, counts)
    if cacheInPlace { try? Data(bytes).write(to: cache, options: .atomic) }
    return bytes
  }

  nonisolated static func waveformBytes(_ values: [Double], _ counts: [Int]) -> [UInt8] {
    var levels = values
    for i in levels.indices {
      let rms = sqrt(levels[i] / Double(max(1, counts[i])))
      levels[i] = rms.isFinite && rms > 0.00003162 ? rms : 0
    }
    let peak = max(1e-8, levels.max() ?? 0)
    return levels.map { UInt8(clamping: Int((255 * $0 / peak).rounded())) }
  }
}

extension Offline {
  func importAudio(_ source: URL, api: API) async throws {
    guard guest, api.isGuest else { throw URLError(.unsupportedURL) }
    let dir = fm.temporaryDirectory.appending(path: UUID().uuidString)
    try fm.createDirectory(at: dir, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: dir) }
    let file = dir.appending(path: "audio").appendingPathExtension(source.pathExtension.lowercased())
    let track = try await Self.readAudio(source, into: file)
    guard entries[track.id] == nil, linked[track.id] == nil else { return }
    try await save(track, api: api, taste: nil, staged: file)
  }

  nonisolated private static func readAudio(_ source: URL, into file: URL) async throws -> Track {
    let access = source.startAccessingSecurityScopedResource()
    defer { if access { source.stopAccessingSecurityScopedResource() } }
    let values = try source.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
    guard values.isRegularFile == true, values.isSymbolicLink != true else { throw URLError(.badURL) }
    try FileManager.default.copyItem(at: source, to: file)
    return try await inspectAudio(file, name: source.deletingPathExtension().lastPathComponent)
  }

  nonisolated static func inspectAudio(_ file: URL, name: String) async throws -> Track {
    let input = try FileHandle(forReadingFrom: file)
    defer { try? input.close() }
    var digest = SHA256()
    while let chunk = try input.read(upToCount: 1 << 20), !chunk.isEmpty {
      try Task.checkCancellation()
      digest.update(data: chunk)
    }
    let id = "local-" + digest.finalize().map { String(format: "%02x", $0) }.joined()
    let asset = AVURLAsset(url: file)
    let seconds = try await asset.load(.duration).seconds
    guard seconds.isFinite, seconds > 0, try await asset.load(.isPlayable),
      try await asset.loadTracks(withMediaType: .video).isEmpty
    else { throw URLError(.cannotDecodeContentData) }
    let tags = (try? await asset.load(.metadata)) ?? []
    func tag(_ keys: [String]) async -> String? {
      for item in tags {
        let key = item.identifier?.rawValue.split(separator: "/").last.map(String.init) ?? ""
        guard keys.contains(key) || keys.contains(item.commonKey?.rawValue ?? "") else { continue }
        if let text = try? await item.load(.stringValue)?.trimmingCharacters(in: .whitespacesAndNewlines),
          !text.isEmpty { return text }
      }
      return nil
    }
    let parts = name.components(separatedBy: " - ")
    guard let sound = try await LocalSound.analyze(asset, seconds: seconds) else {
      throw URLError(.cannotDecodeContentData)
    }
    return Track(id: id, title: await tag(["title", "TIT2", "%A9nam"]) ?? (parts.count > 1 ? parts.dropFirst().joined(separator: " - ") : name),
      artist: await tag(["artist", "TPE1", "%A9ART"]) ?? (parts.count > 1 ? parts[0] : ""),
      album: await tag(["albumName", "TALB", "%A9alb"]) ?? "На iPhone", format: file.pathExtension,
      albumArtist: await tag(["aART", "TPE2"]), track: await tag(["TRCK"]), disc: await tag(["TPOS"]),
      date: await tag(["creationDate", "TDRC", "TYER", "%A9day"]), genre: await tag(["genre", "TCON", "%A9gen"]),
      recording: nil, release: nil, duration: seconds, localSound: sound, energy: sound.energy, cover: false,
      added: Int(Date().timeIntervalSince1970 * 1000), bitrate: nil, artists: nil)
  }
}
