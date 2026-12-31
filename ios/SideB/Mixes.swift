import Foundation

enum Mix: String, CaseIterable, Codable {
  case daily, discoveries, forgotten, calm, energetic, focus, road

  var title: String {
    switch self {
    case .daily: "Микс дня"
    case .discoveries: "Открытия недели"
    case .forgotten: "Забытое любимое"
    case .calm: "Спокойный"
    case .energetic: "Энергичный"
    case .focus: "Для работы"
    case .road: "В дорогу"
    }
  }
  var icon: String {
    switch self {
    case .daily: "sun.max.fill"
    case .discoveries: "sparkles"
    case .forgotten: "heart.fill"
    case .calm: "leaf.fill"
    case .energetic: "bolt.fill"
    case .focus: "headphones"
    case .road: "car.fill"
    }
  }
  func period(_ date: Date, zone: TimeZone = .current) -> Date {
    var calendar = Calendar(identifier: .iso8601)
    calendar.timeZone = zone
    return calendar.dateInterval(of: self == .discoveries ? .weekOfYear : .day, for: date)!.start
  }
  func picks(
    _ tracks: [Track], profile: Profile, sound: SoundIndex?, date: Date,
    discovery: Int?
  ) -> [Track] {
    let wave: Wave =
      switch self {
      case .discoveries: .new
      case .forgotten: .old
      case .calm: .calm
      case .energetic: .upbeat
      default: .mix
      }
    if self == .forgotten && !profile.dates { return [] }
    let pool = self == .forgotten ? tracks.filter { profile.taste[$0.key]?.liked == true } : tracks
    let target: Double? = self == .focus ? 0.35 : (self == .road ? 0.72 : nil)
    return wave.picks(
      pool, profile: profile, now: date.timeIntervalSince1970 * 1000, limit: 30,
      sound: sound, discovery: self == .daily ? discovery : nil, targetEnergy: target)
  }
}

// Keep the order and recommendation context for the period without duplicating media or history.
struct MixBook: Codable {
  struct Pick: Codable {
    let id: String
    let recommendation: Recommendation?
  }
  struct Edition: Codable {
    let period: Date
    let picks: [Pick]
  }
  var editions: [Mix: Edition] = [:]
  func due(at date: Date) -> Bool {
    Mix.allCases.contains { editions[$0]?.period != $0.period(date) }
  }
  mutating func update(
    _ catalog: TrackLibrary, profile: Profile, sound: SoundIndex?, date: Date, discovery: Int?
  ) {
    for mix in Mix.allCases {
      guard !Task.isCancelled else { return }
      let period = mix.period(date)
      if let old = editions[mix], old.period == period,
        old.picks.contains(where: { catalog.contains($0.id) }), mix != .forgotten || profile.dates
      {
        continue
      }
      let selection = mix.picks(
        catalog.tracks, profile: profile, sound: sound, date: date, discovery: discovery)
      editions[mix] = Edition(
        period: period, picks: selection.map { Pick(id: $0.id, recommendation: $0.recommendation) })
    }
  }
  func resolve(_ mix: Mix, files: TrackLibrary, profile: Profile, now: Date = Date()) -> [Track]
  {
    guard let edition = editions[mix] else { return [] }
    return edition.picks.compactMap { pick in
      guard var track = files[pick.id] else { return nil }
      let taste = profile.taste[track.key]
      guard taste?.hidden != true, (taste?.snoozedUntil ?? 0) <= now.timeIntervalSince1970 * 1000
      else { return nil }
      if mix == .forgotten && (!profile.dates || taste?.liked != true) { return nil }
      track.recommendation = pick.recommendation
      return track
    }
  }
  func downloads(_ selected: Set<Mix>, files: TrackLibrary, profile: Profile) -> [Track] {
    let groups = Mix.allCases.filter(selected.contains).map {
      resolve($0, files: files, profile: profile)
    }
    var seen = Set<String>()
    var result = [Track]()
    for i in 0..<(groups.map(\.count).max() ?? 0) {
      for group in groups where group.indices.contains(i) && seen.insert(group[i].id).inserted {
        result.append(group[i])
      }
    }
    return result
  }
}
