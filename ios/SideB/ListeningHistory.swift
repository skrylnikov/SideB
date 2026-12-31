import Foundation

struct ListeningHistory: Equatable {
  private let api: API
  private let paused: Bool
  private let since: Int

  @MainActor init?(api: API?, profile: Profile, offline: Bool) {
    guard let api, profile.dates, !offline || api.isGuest else { return nil }
    self.api = api
    paused = api.paused
    if let cutoff = profile.datesClearedAt {
      guard cutoff < Int.max else { return nil }
      since = max(0, Int(cutoff) + 1)
    } else { since = 0 }
  }

  static func == (lhs: Self, rhs: Self) -> Bool {
    lhs.api === rhs.api && lhs.paused == rhs.paused && lhs.since == rhs.since
  }

  static func files(_ tracks: [Track]) -> [String: Track] {
    var files = [String: Track]()
    for track in tracks where files[track.id] == nil { files[track.id] = track }
    for track in tracks where files[track.key] == nil { files[track.key] = track }
    return files
  }

  @MainActor private func page(before cursor: API.Event?) async throws -> (events: [API.Event], next: API.Event?) {
    try Task.checkCancellation()
    guard api.paused == paused else { throw CancellationError() }
    let events = try await api.history(before: cursor, since: since)
    try Task.checkCancellation()
    let next = events.count == 1000 ? events.last : nil
    if let next, let cursor, (next.at, next.seq) >= (cursor.at, cursor.seq) {
      throw URLError(.cannotParseResponse)
    }
    return (events, next)
  }

  @MainActor func heard(before cursor: API.Event? = nil) async throws -> (events: [API.Event], next: API.Event?) {
    var before = cursor
    while true {
      let page = try await page(before: before)
      let events = page.events.filter { $0.kind == "heard" }
      if !events.isEmpty || page.next == nil { return (events, page.next) }
      before = page.next
    }
  }

  @MainActor func statistics(tracks: [Track]) async throws -> [Listen] {
    let files = Self.files(tracks)
    var result = [Listen]()
    var cursor: API.Event?
    repeat {
      let page = try await page(before: cursor)
      result.append(contentsOf: page.events.compactMap { Listen($0, files: files) })
      cursor = page.next
    } while cursor != nil
    return result
  }
}

extension Listen {
  init?(_ event: API.Event, files: [String: Track]) {
    guard event.kind == "finish" else { return nil }
    let file = files[event.item?.id ?? ""] ?? files[event.track]
    self.init(
      at: event.at, seconds: event.seconds, artist: event.item?.artist ?? file?.artist ?? "",
      album: event.item?.album ?? file?.album ?? "", title: event.item?.title ?? file?.title ?? "",
      genre: file?.genre, year: file?.year)
  }
}
extension ListeningStats {
  mutating func add(_ events: [API.Event], files: [String: Track], since: Int, until: Int) {
    for event in events {
      if let row = Listen(event, files: files) {
        add(row, since: since, until: until, previous: since)
      }
    }
  }
}
