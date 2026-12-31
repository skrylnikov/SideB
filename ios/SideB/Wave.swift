import Foundation

struct SoundIndex: Codable {
  let ids: [String]
  let rankings: [String: [[Int]]]
  // Keep the original indices while sending only rows used by the session and taste examples.
  func focused(on seeds: Set<String>) -> Self {
    Self(ids: ids, rankings: rankings.mapValues { rows in
      rows.enumerated().map { i, row in ids.indices.contains(i) && seeds.contains(ids[i]) ? row : [] }
    })
  }
  func neighbours(_ id: String?, _ method: String) -> [String: Double] {
    guard let id, let i = ids.firstIndex(of: id), let rows = rankings[method],
      rows.indices.contains(i)
    else { return [:] }
    var scores: [String: Double] = [:]
    for (rank, j) in rows[i].enumerated()
    where ids.indices.contains(j) && j != i && scores[ids[j]] == nil {
      scores[ids[j]] = 1 / (1 + Double(rank) / 12)
    }
    return scores
  }
}

@_silgen_name("sb_rank")
private func rank(_ op: UInt32, _ data: UnsafePointer<UInt8>, _ count: Int) -> UnsafeMutablePointer<CChar>?
@_silgen_name("sb_rank_free")
private func releaseRank(_ result: UnsafeMutablePointer<CChar>)

func recommend<Input: Encodable, Output: Decodable>(_ op: UInt32, _ input: Input) -> Output? {
  guard let data = try? JSONEncoder().encode(input),
    let result = data.withUnsafeBytes({ rank(op, $0.bindMemory(to: UInt8.self).baseAddress!, $0.count) })
  else { return nil }
  defer { releaseRank(result) }
  return try? JSONDecoder().decode(Output.self, from: Data(bytes: result, count: strlen(result)))
}

struct ListeningThresholds: Decodable {
  let skip, heard, finish: Double
}

struct ListeningProgress {
  var started = false
  private(set) var seconds = 0.0
  private var previous: Double? = 0
  private var heard = false
  private var limits: (duration: Double, value: ListeningThresholds)?
  private mutating func thresholds(_ duration: Double) -> ListeningThresholds {
    if let limits, limits.duration == duration { return limits.value }
    guard let value: ListeningThresholds = recommend(4, duration.isFinite ? duration : 0) else {
      return ListeningThresholds(skip: 0, heard: .infinity, finish: .infinity)
    }
    limits = (duration, value)
    return value
  }

  mutating func seek() { previous = nil }

  mutating func advance(to position: Double, duration: Double) -> Bool {
    defer { previous = position }
    if started, let previous, position > previous, position - previous < 2 {
      seconds += position - previous
    }
    guard !heard, duration > 0, seconds > 0, seconds >= thresholds(duration).heard else { return false }
    heard = true
    return true
  }

  mutating func quickSkip(_ duration: Double) -> Bool { seconds < thresholds(duration).skip }
  mutating func finished(_ duration: Double) -> Bool { seconds >= thresholds(duration).finish }
}

struct ListenerModel: Codable {
  var weights: [Double]
  var inverse: [[Double]]
  var count: UInt64?
  static let initial: ListenerModel = recommend(1, 0)!
}
struct Feedback: Encodable {
  let model: ListenerModel?
  let context: [Double]
  let kind: String
  let value: Bool?
}
private struct Selection: Encodable {
  let tracks, recent: [Track]
  let current: String?
  let meshOrder: [String]
  let change: Bool
  let skipped: [String]
  let profile: Profile
  let now: UInt64
  let seed: UInt32
  let mode, limit: Int
  let sound: SoundIndex?
  let anchor: Track?
  let stationArtist: String?
  let startStation: Bool
  let discovery: Int?
  let targetEnergy: Double?
  let initialArtists: Set<String>
}
private struct Pick: Decodable {
  let index: Int
  let reason: String
  let context: [Double]
}

struct Recommendation: Codable {
  let reason: String
  let context: [Double]
}

struct Station {
  let track: Track
  let artist: Track.Credit?
  var name: String { artist?.name ?? track.title }
  func picks(_ tracks: [Track], profile: Profile, recent: [Track], sound: SoundIndex? = nil)
    -> [Track]
  {
    Wave.mix.picks(tracks, profile: profile, recent: recent, sound: sound, station: self)
  }
}

enum Wave: String, CaseIterable {
  case mix = "Для меня"
  case calm = "Спокойнее"
  case upbeat = "Бодрее"
  case new = "Незнакомое"
  case old = "Давно не слушал"

  func picks(
    _ tracks: [Track], profile: Profile, recent: [Track] = [],
    now: Double = Date().timeIntervalSince1970 * 1000, limit: Int = 20, sound: SoundIndex? = nil,
    station: Station? = nil, discovery: Int? = nil, targetEnergy: Double? = nil,
    initialArtists: Set<String> = [], current: String? = nil, meshOrder: [String] = [],
    change: Bool = false, skipped: [String] = []
  ) -> [Track] {
    guard limit > 0 else { return [] }
    var normalized = profile
    normalized.taste = profile.taste.mapValues { item in
      var copy = item
      copy.lastHeard = item.lastHeard?.rounded(.down)
      copy.snoozedUntil = item.snoozedUntil?.rounded(.down)
      return copy
    }
    let source = station?.track.id ?? current ?? recent.last?.id
    var index = sound
    if let source, let sound {
      var seeds: Set<String> = [source]
      if change || !skipped.isEmpty {
        let end = current.flatMap { id in recent.lastIndex { $0.id == id } } ?? recent.endIndex
        seeds.formUnion(recent.prefix(end).suffix(2).map(\.id))
      }
      if self == .mix && station == nil && targetEnergy == nil {
        for t in tracks {
          if let taste = profile.taste[t.key], taste.liked == true || (taste.plays ?? 0) >= 2 {
            seeds.insert(t.id)
          }
        }
      }
      index = sound.focused(on: seeds)
    }
    let input = Selection(tracks: tracks, recent: recent, current: current, meshOrder: meshOrder,
      change: change, skipped: skipped, profile: normalized,
      now: UInt64(max(0, now)), seed: .random(in: .min ... .max),
      mode: Self.allCases.firstIndex(of: self)!, limit: limit, sound: index,
      anchor: station?.track, stationArtist: station?.artist?.key, startStation: station != nil,
      discovery: discovery, targetEnergy: targetEnergy, initialArtists: initialArtists)
    guard let picks: [Pick] = recommend(0, input) else { return [] }
    return picks.compactMap { pick in
      guard tracks.indices.contains(pick.index) else { return nil }
      var track = tracks[pick.index]
      track.recommendation = Recommendation(reason: pick.reason, context: pick.context)
      return track
    }
  }
}
