import Foundation

enum RepeatMode: String, Codable, CaseIterable {
  case off, all, one
  var label: String {
    switch self {
    case .off: "Повтор выключен"
    case .all: "Повтор очереди"
    case .one: "Повтор трека"
    }
  }
  var cycled: Self {
    switch self {
    case .off: .all
    case .all: .one
    case .one: .off
    }
  }
}
enum Transition: String, CaseIterable {
  case normal = "Обычный"
  case gapless = "Без пауз"
  case fade = "Плавный · 5 с"
}
#if !SIDEB_DESKTOP
struct Bookmark: Codable {
  let ids: [String]
  let index: Int
  var seconds: Double
  let loop: RepeatMode
  var waveMode: String? = nil
  var stationID: String? = nil
  var stationArtist: Track.Credit? = nil
  var progressID: String? = nil

  // A delayed position write must never apply to a replacement queue or a later seek.
  static func savePosition(_ seconds: Double, id: String, key: String) {
    UserDefaults.standard.set([id: seconds], forKey: "elapsed." + key)
  }

  static func load(_ key: String) -> Bookmark? {
    let defaults = UserDefaults.standard
    guard let data = defaults.data(forKey: key),
      var mark = try? JSONDecoder().decode(Bookmark.self, from: data) else { return nil }
    if let id = mark.progressID, let at = defaults.dictionary(forKey: "elapsed." + key)?[id] as? Double,
      at.isFinite { mark.seconds = at }
    return mark
  }

  static func remove(_ key: String) {
    UserDefaults.standard.removeObject(forKey: key)
    UserDefaults.standard.removeObject(forKey: "elapsed." + key)
  }

  func resolve(_ lookup: TrackLibrary) -> ([Track], Int, Double)? {
    guard ids.indices.contains(index), let t = lookup[ids[index]] else { return nil }
    let offset = ids.prefix(index).filter(lookup.contains).count
    return (ids.compactMap { lookup[$0] }, offset, min(max(0, seconds), max(0, t.duration - 0.5)))
  }
}

#endif

enum StreamingMode: String, Codable {
  case adaptive = "Авто"
  case original = "Исходное"
  case high = "Opus · 160 кбит/с"
  case compact = "Opus · 64 кбит/с"

  var label: String {
    switch self {
    case .high: "Высокое · 160 кбит/с"
    case .compact: "Экономное · 64 кбит/с"
    default: rawValue
    }
  }

  init(from decoder: Decoder) throws {
    let container = try decoder.singleValueContainer()
    let raw = try container.decode(String.self)
    if raw == "Opus · 48 кбит/с" { self = .compact; return }
    guard let mode = Self(rawValue: raw) else {
      throw DecodingError.dataCorruptedError(in: container, debugDescription: "Unknown audio profile")
    }
    self = mode
  }

  func rate(adaptive: Int) -> Int? {
    switch self {
    case .adaptive: adaptive
    case .original: nil
    case .high: 160
    case .compact: 64
    }
  }
}

// Full tracks live in the offline cache. Prefixes use the bounded torrent RAM cache.
struct AheadPlan: Equatable {
  static let automatic = -1
  let tracks, prefixes, metadata: Int
  let reserve: Double

  static let off = Self(tracks: 0, prefixes: 0, metadata: 0, reserve: 5)
}

struct AheadPolicy {
  private var lastDrop: TimeInterval?
  private var repeated = false
  private var sample: (time: TimeInterval, end: Double)?
  private var fast = false

  mutating func resetSample() {
    sample = nil
    fast = false
  }

  mutating func disruption(at now: TimeInterval) {
    resetSample()
    // A stall and the ensuing reconnect are usually the same outage.
    if let lastDrop, now - lastDrop < 5 { return }
    repeated = lastDrop.map { now - $0 < 120 } ?? false
    lastDrop = now
  }

  // Compare consecutive windows of verified media, so a consistently slow
  // link alone does not trigger a larger batch.
  mutating func fluctuating(at now: TimeInterval, end: Double) -> Bool {
    guard let old = sample else { sample = (now, end); return false }
    let elapsed = now - old.time
    guard elapsed >= 4 else { return false }
    sample = (now, end)
    let speed = (end - old.end) / elapsed
    let dropped = elapsed < 8 && fast && speed >= 0 && speed < 0.5
    fast = elapsed < 8 && speed > 1.5
    return dropped
  }

  func plan(setting: Int, wifi: Bool, now: TimeInterval) -> AheadPlan {
    if setting != AheadPlan.automatic {
      guard setting > 0 else { return .off }
      let count = min(10, setting)
      return AheadPlan(tracks: count, prefixes: min(count, 2), metadata: 4, reserve: 5)
    }
    if let lastDrop, now - lastDrop < 120 {
      return AheadPlan(tracks: repeated ? 10 : 5, prefixes: 10, metadata: 20, reserve: repeated ? 60 : 30)
    }
    return wifi
      ? AheadPlan(tracks: 2, prefixes: 3, metadata: 5, reserve: 5)
      : AheadPlan(tracks: 3, prefixes: 5, metadata: 10, reserve: 15)
  }
}

// Measure playable seconds received, not nominal link speed or network type.
struct StreamMonitor {
  enum Decision: Equatable { case keep, lower, probeNext }
  private var previousEnd: Double?
  private var slowFor = 0.0
  private var waitingFor = 0.0
  private var healthyFor = 0.0

  static func lower(_ rate: Int) -> Int? {
    rate == 160 ? 64 : nil
  }
  mutating func sample(
    elapsed: Double, position: Double, end: Double, duration: Double,
    waiting: Bool
  ) -> Decision {
    guard elapsed > 0, elapsed <= 2, position.isFinite, end.isFinite else {
      self = Self()
      return .keep
    }
    let ahead = max(0, end - position)
    let complete = duration > 0 && end >= duration - 0.2
    let received = max(0, end - (previousEnd ?? position))
    previousEnd = end
    waitingFor = waiting && !complete ? waitingFor + elapsed : 0
    let falling = !waiting && !complete && ahead < 4 && received < elapsed * 0.95
    slowFor = falling ? slowFor + elapsed : 0
    healthyFor = !waiting && (ahead >= 5 || complete) ? healthyFor + elapsed : 0
    if waitingFor >= 4 || slowFor >= 3 { return .lower }
    if healthyFor >= 20 { return .probeNext }
    return .keep
  }
}

struct ReplayGain: Codable {
  let db, peak: Double
  // Only attenuate. Never raise a quiet master above its original playback level.
  var volume: Float {
    guard db.isFinite, peak.isFinite, peak > 0 else { return 1 }
    return Float(min(1, pow(10, db / 20), 1 / peak))
  }
}
