import Foundation

struct GuestHit: Codable, Identifiable {
  struct Preview: Decodable {
    let indices: [Int]
    let durationMs: Int
    let energy: Double?
    let levels: [UInt8]
    var duration: Double { Double(durationMs) / 1000 }
  }
  struct Card: Codable {
    let artist, title, album: String
    var year: Int?
  }
  var stale: Bool?
  struct Variant: Codable {
    struct Encoding: Codable {
      let format: String
      let rate: Int
    }
    let hash, format: String
    let index, rate, bytes: Int
    let original: Bool
    let parents: [Encoding]?
    var key: String { "\(hash)-\(index)" }
    var playable: Bool {
      format == "opus" && (0..<256).contains(index) && (47...(48 << 20)).contains(bytes)
        && hash.wholeMatch(of: #/[a-f0-9]{64}/#) != nil
    }
    static func published(_ files: [Self]?, rate: Int?) -> Self? {
      files?.first { $0.playable && (rate == nil ? $0.original : $0.rate == rate) }
    }
    var estimatedDuration: Double {
      guard (6...512).contains(rate), (47...(48 << 20)).contains(bytes) else { return 0 }
      return Double(bytes) / (125 * Double(rate))
    }
  }
  struct Appearance: Codable {
    struct Torrent: Codable { let variants: [Variant] }
    let recording: String
    let torrent: Torrent?
    var disc: Int? = nil
    var track: Int? = nil
  }
  let author, id: String
  let revision: Int64
  let card: Card
  let appearance: Appearance?
  var key: String { author + ":" + id }
  var opus: Variant? { opus(rate: nil) }
  var opusFiles: [Variant] {
    let files = appearance?.torrent?.variants.filter {
      $0.playable
    } ?? []
    let profiles = files.filter { $0.rate == 160 || $0.rate == 64 }
    // Older torrents may contain only an original Opus or a previous profile.
    return profiles.isEmpty ? files : profiles
  }

  func preview(_ entries: [Preview], hash: String) -> Preview? {
    guard let variant = opus, variant.hash == hash else { return nil }
    return entries.first { $0.indices.contains(variant.index) }
  }

  func smaller(than file: Variant) -> [Variant] {
    opusFiles.filter {
      $0.hash == file.hash && $0.index != file.index && $0.bytes < file.bytes
        && file.rate == 160 && $0.rate == 64
    }
  }

  func opus(rate: Int?) -> Variant? {
    let choices = opusFiles
    if let rate,
      let best = choices.filter({ $0.rate > 0 && $0.rate <= rate }).max(by: { $0.rate < $1.rate })
    {
      return best
    }
    if rate == nil {
      return choices.first(where: { $0.original }) ?? choices.max { $0.rate < $1.rate }
    }
    return choices.min { $0.rate < $1.rate }
  }
  var fresh: Bool {
    stale != true && revision > Int64(Date().timeIntervalSince1970 * 1000) - 86_400_000
  }

  static func metadataHashes(
    _ ids: [String], in catalog: some Collection<GuestHit>, rate: Int?, cached: (Variant) -> Bool
  ) -> [String] {
    var seen = Set<String>()
    return ids.compactMap { id in
      guard let hit = catalog.first(where: { $0.key == id }), hit.fresh,
        let variant = hit.opus(rate: rate), !cached(variant),
        seen.insert(variant.hash).inserted else { return nil }
      return variant.hash
    }
  }

  static func merge(
    _ incoming: [GuestHit], with saved: [GuestHit], cached: (GuestHit) -> Bool = { _ in false }
  ) -> [GuestHit] {
    var keys = Set<String>()
    return Array(
      (incoming + saved).filter {
        $0.opus != nil && ($0.fresh || cached($0)) && keys.insert($0.key).inserted
      }.prefix(300))
  }

  static func mix(_ groups: [[GuestHit]], excluding previous: [GuestHit] = []) -> [GuestHit] {
    var keys = Set(previous.map(\.key))
    var seen = Set(previous.compactMap { $0.appearance?.recording })
    var files = Set(previous.compactMap { $0.opus?.key })
    var result = [GuestHit]()
    for i in 0..<(groups.map(\.count).max() ?? 0) {
      for group in groups where group.indices.contains(i) {
        let hit = group[i]
        guard let recording = hit.appearance?.recording, let file = hit.opus?.key,
          !keys.contains(hit.key), !files.contains(file), seen.insert(recording).inserted
        else { continue }
        keys.insert(hit.key)
        files.insert(file)
        result.append(hit)
      }
    }
    for i in result.indices.dropFirst() where result[i].card.artist == result[i - 1].card.artist {
      if let other = result[i...].firstIndex(where: { $0.card.artist != result[i - 1].card.artist })
      {
        result.swapAt(i, other)
      }
    }
    return result
  }
}

// A swipe can promote a prefetch to playback while Z-Torrent is still running.
@MainActor final class GuestDownloads {
  typealias File = (url: URL, rate: Int?)
  private var transfers: [String: Task<File, Error>] = [:]

  private var automatic: [String: String] = [:]

  func file(_ key: String, automaticFor track: String? = nil,
    load: @escaping @MainActor () async throws -> File) async throws -> File {
    try Task.checkCancellation()
    let task: Task<File, Error>
    if let pending = transfers[key] {
      // A manual save keeps a shared transfer alive across skips.
      if track == nil { automatic[key] = nil }
      task = pending
    } else {
      task = Task {
        defer {
          if !Task.isCancelled {
            transfers[key] = nil
            automatic[key] = nil
          }
        }
        return try await load()
      }
      transfers[key] = task
      automatic[key] = track
    }
    let file = try await task.value
    try Task.checkCancellation()
    return file
  }

  func prioritize(_ id: String) {
    for (key, track) in automatic where track != id {
      transfers.removeValue(forKey: key)?.cancel()
      automatic[key] = nil
    }
  }

  func cancel() {
    for task in transfers.values { task.cancel() }
    transfers.removeAll()
    automatic.removeAll()
  }

  func contains(_ key: String) -> Bool { transfers[key] != nil }
}
