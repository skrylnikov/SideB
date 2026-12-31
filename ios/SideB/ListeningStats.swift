import Foundation

struct Listen: Decodable {
  let at: Int
  let seconds: Double?
  let artist, album, title: String
  let genre, year: String?
}

struct ListeningStats {
  var count = 0
  var seconds = 0.0
  var timed = 0
  var artists = [String: Int]()
  var albums = [String: Int]()
  var songs = [String: Int]()
  var genres = [String: Int]()
  var decades = [String: Int]()
  var days = [Date: Int]()
  var earlier = [String: Int]()
  var first = [String: Int]()
  var discoveries = 0

  mutating func add(_ event: Listen, since: Int, until: Int, previous: Int) {
    guard event.at < until else { return }
    let artist = event.artist
    if !artist.isEmpty {
      first[artist] = min(first[artist] ?? event.at, event.at)
    }
    guard event.at >= since else {
      if event.at >= previous && !artist.isEmpty { earlier[artist, default: 0] += 1 }
      return
    }
    count += 1
    if let duration = event.seconds, duration.isFinite && duration >= 0 {
      seconds += duration
      timed += 1
    }
    let date = Date(timeIntervalSince1970: Double(event.at) / 1000)
    days[Calendar.current.startOfDay(for: date), default: 0] += 1
    if !artist.isEmpty { artists[artist, default: 0] += 1 }
    if !event.album.isEmpty {
      albums[[artist, event.album].filter { !$0.isEmpty }.joined(separator: " — "), default: 0] += 1
    }
    if !event.title.isEmpty {
      songs[[artist, event.title].filter { !$0.isEmpty }.joined(separator: " — "), default: 0] += 1
    }
    if let genre = event.genre?.trimmingCharacters(in: .whitespacesAndNewlines), !genre.isEmpty {
      genres[genre, default: 0] += 1
    }
    if let value = event.year, let year = Int(value.prefix(4)), year >= 1000 {
      decades[String(year / 10 * 10) + "-е", default: 0] += 1
    }
  }

  static func report(_ events: [Listen], period: Int, today: Date = Date()) -> Self {
    let calendar = Calendar.current
    func start(_ n: Int) -> Int {
      if n == 0 { return 0 }
      let day = calendar.date(byAdding: .day, value: 1 - n, to: calendar.startOfDay(for: today))!
      return Int(day.timeIntervalSince1970 * 1000)
    }
    let since = start(period)
    let prior = start(period * 2)
    var result = Self()
    for event in events {
      result.add(
        event, since: since, until: Int(today.timeIntervalSince1970 * 1000) + 1, previous: prior)
    }
    result.discoveries = result.first.values.filter { $0 >= since }.count
    return result
  }
}

struct LyricLine: Codable {
  let at: Double
  let words: String

  static func load(_ file: URL) throws -> [Self] {
    guard let size = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= 512 * 1024
    else {
      throw CocoaError(.fileReadTooLarge)
    }
    let text = try String(contentsOf: file, encoding: .utf8)
    let offset =
      text.firstMatch(of: #/\[offset:([+-]?\d{1,9})\]/#.ignoresCase()).flatMap { Double($0.1) } ?? 0
    var result: [Self] = []
    for line in text.split(whereSeparator: \.isNewline) {
      let stamps = line.matches(of: #/\[(\d{1,3}):([0-5]\d(?:\.\d{1,3})?)\]/#)
      guard let last = stamps.last else { continue }
      let words = line[last.range.upperBound...].trimmingCharacters(in: .whitespaces)
      for stamp in stamps {
        guard let minutes = Double(stamp.1), let seconds = Double(stamp.2) else { continue }
        result.append(Self(at: minutes * 60 + seconds - offset / 1000, words: words))
      }
    }
    guard result.contains(where: { !$0.words.isEmpty }) else {
      throw CocoaError(.fileReadCorruptFile)
    }
    return result.sorted { $0.at < $1.at }
  }
}
