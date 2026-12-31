import Foundation
import Observation

@MainActor @Observable
final class OfflineJournal: API.GuestStorage {
  private let files: Offline.Directory
  private var guest: Bool { files.guest }
  fileprivate struct ListEdit: Codable {
    let request: UUID
    var list: Playlist
    let delete: Bool
    var rejected: Bool?
  }
  fileprivate struct State: Codable {
    var importedLocal: Bool?
    var edits: [ListEdit]?
    var recent: [API.Action]?
    var events: [API.Action] = []
    var playlists: [Playlist]?
    var lastPlaylistID: Int?
    var dates = false
    var model: ListenerModel?
    var lessArtists: [String: String]?
    var albums: [String]?
    var datesClearedAt: Int64?
    var taste: [String: Taste] = [:]
  }
  private var state = State()
  private(set) var storageError: String?
  var unsent: Int { guest ? 0 : state.events.count + (state.edits?.count ?? 0) }
  var pendingEvents: Bool { !state.events.isEmpty }

  struct Snapshot {
    fileprivate var state = State()
    fileprivate var error: String?

    init(root: URL, guest: Bool) {
      if guest {
        state.dates = true
        state.model = .initial
      }
      do {
        state = try JSONDecoder().decode(State.self, from: Data(contentsOf: root.appending(path: "events.json")))
      } catch CocoaError.fileReadNoSuchFile {
      } catch {
        self.error = "Не удалось открыть журнал прослушиваний. Данные оставлены на устройстве."
      }
    }
  }

  init(files: Offline.Directory, snapshot: Snapshot) {
    self.files = files
    state = snapshot.state
    storageError = snapshot.error
  }

  private func commit(_ next: State) throws {
    if storageError != nil { throw CocoaError(.fileReadCorruptFile) }
    try files.write(next, "events.json")
    state = next
  }

  var localProfile: Profile {
    Profile(
      taste: state.taste, dates: state.dates, model: state.model,
      lessArtists: state.lessArtists, albums: state.albums, datesClearedAt: state.datesClearedAt)
  }

  func merge(_ remote: Profile, lists: [Playlist]? = nil) throws -> Profile {
    guard !guest else { return localProfile }
    var next = state
    if let lists {
      let pending = Set((state.edits ?? []).map { $0.list.id })
      next.playlists = playlists.filter { pending.contains($0.id) } + lists.filter { !pending.contains($0.id) }
    }
    var result = remote
    next.dates = remote.dates
    next.lessArtists = remote.lessArtists
    next.albums = remote.albums
    next.datesClearedAt = remote.datesClearedAt
    if let cutoff = remote.datesClearedAt {
      next.recent?.removeAll { ($0.at ?? 0) <= cutoff }
    }
    for i in next.events.indices {
      if !remote.dates || (next.events[i].at ?? 0) <= (remote.datesClearedAt ?? -1) {
        next.events[i].at = nil
        next.events[i].item = nil
      }
      next.events[i].apply(to: &result)
    }
    next.model = result.model
    if !remote.dates { next.recent = nil }
    next.taste = result.taste
    try commit(next)
    return result
  }

  func append(_ action: API.Action, profile: inout Profile) throws {
    var next = state
    if !guest || (action.at != nil && (action.kind == "heard" || action.kind == "finish")) {
      next.events.append(action)
    }
    var updated = profile
    action.apply(to: &updated)
    next.taste[action.track] = updated.taste[action.track]
    next.dates = updated.dates
    next.model = updated.model
    try commit(next)
    profile = updated
  }

  func flushBatch(_ send: ([API.Action]) async throws -> Void) async throws {
    guard !guest else { return }
    let batch = Array(state.events.prefix(50))
    guard !batch.isEmpty else { return }
    try await send(batch)
    try Task.checkCancellation()
    // A profile refresh may have redacted the queued events during the request.
    let confirmed = state.events.prefix(batch.count)
    guard confirmed.elementsEqual(batch, by: { $0.id == $1.id }) else { return }
    var next = state
    if next.dates {
      let heard = confirmed.filter { $0.at != nil && ($0.kind == "heard" || $0.kind == "finish") }
      next.recent = Array(((next.recent ?? []) + heard).suffix(1000))
    }
    next.events.removeFirst(batch.count)
    try commit(next)
  }

  func history(before: API.Event?, since: Int) -> [API.Event] {
    guard state.dates else { return [] }
    let cursor = (before?.at ?? Int.max, before?.seq ?? Int.max)
    let history = (state.recent ?? []) + state.events.filter { $0.kind == "heard" || $0.kind == "finish" }
    let events = history.enumerated().compactMap { seq, action -> API.Event? in
      guard let date = action.at, let at = Int(exactly: date), at >= since, (at, seq) < cursor
      else { return nil }
      return API.Event(seq: seq, at: at, seconds: action.seconds, kind: action.kind,
        track: action.track, item: action.item)
    }
    return Array(events.sorted { ($0.at, $0.seq) > ($1.at, $1.seq) }.prefix(1000))
  }

  func importLocal(_ source: OfflineJournal, remote: Library, copyFiles: () throws -> Void) throws {
    guard !guest, source.guest, state.importedLocal != true else { return }
    guard source.storageError == nil, storageError == nil else { throw CocoaError(.fileReadCorruptFile) }
    guard source.playlists.isEmpty || remote.lists != nil else { throw APIError.failed(404) }
    try copyFiles()
    var next = state
    for list in source.playlists { addLocal(list, to: &next) }
    for (key, taste) in source.state.taste where taste.liked == true && remote.profile.taste[key]?.liked == nil {
      next.events.append(API.Action(likedKey: key))
    }
    if remote.profile.dates { next.events += source.state.events }
    next.importedLocal = true
    try commit(next)
  }
}

extension OfflineJournal {
  private var nextEdit: ListEdit? { state.edits?.first { $0.rejected != true } }
  var pendingLists: Bool { nextEdit != nil }
  var rejectedList: String? { state.edits?.first { $0.rejected == true }?.list.name }
  var playlists: [Playlist] { state.playlists ?? [] }

  func savePlaylist(_ list: Playlist, delete: Bool) throws {
    let name = list.name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !name.isEmpty, name.unicodeScalars.count <= 100,
      list.content.items.allSatisfy({ !$0.id.isEmpty }) else { throw APIError.failed(400) }
    if let rules = list.content.rules {
      guard list.content.items.isEmpty, (rules.low ?? 0) >= 0, (rules.low ?? 0) <= (rules.high ?? 100),
        UInt16(exactly: rules.from ?? 0) != nil, UInt16(exactly: rules.to ?? 0) != nil,
        UInt32(exactly: rules.plays ?? 0) != nil, UInt32(exactly: rules.days ?? 0) != nil,
        (rules.high ?? 100) <= 100, (rules.from ?? 0) <= (rules.to ?? 9999)
      else { throw APIError.failed(400) }
    }
    var next = state
    var lists = playlists
    if list.id == 0 && !delete {
      var draft = list
      draft.name = name
      addLocal(draft, to: &next)
      try commit(next)
      return
    } else {
      guard let i = lists.firstIndex(where: { $0.id == list.id && $0.version == list.version })
      else { throw APIError.failed(409) }
      if delete {
        lists.remove(at: i)
      } else {
        lists[i] = list
        lists[i].name = name
        lists[i].version = (list.version ?? 0) + 1
      }
    }
    if !guest {
      var draft = list
      draft.name = name
      if let failed = next.edits?.first(where: { $0.list.id == list.id && $0.rejected == true }) {
        next.edits?.removeAll { $0.request == failed.request }
        draft.version = failed.list.version
        if let i = lists.firstIndex(where: { $0.id == list.id }) {
          lists[i].version = (draft.version ?? 0) + 1
        }
        if delete && list.id < 0 {
          next.playlists = lists
          try commit(next)
          return
        }
      }
      if next.edits == nil { next.edits = [] }
      next.edits?.append(ListEdit(request: UUID(), list: draft, delete: delete))
    }
    next.playlists = lists
    try commit(next)
  }

  private func addLocal(_ list: Playlist, to next: inout State) {
    let n = (next.lastPlaylistID ?? 0) + 1
    next.lastPlaylistID = n
    var copy = Playlist(id: guest ? n : -n, name: list.name, content: list.content, version: 1)
    if next.playlists == nil { next.playlists = [] }
    next.playlists?.append(copy)
    if !guest {
      copy.version = nil
      if next.edits == nil { next.edits = [] }
      next.edits?.append(ListEdit(request: UUID(), list: copy, delete: false))
    }
  }

  func flushList(_ api: API) async throws {
    guard !guest, !api.isGuest, let edit = nextEdit else { return }
    let id: Int
    do {
      id = try await api.save(edit.list, delete: edit.delete, requestID: edit.request)
    } catch APIError.failed(409) {
      // Keep the newer server version and preserve the final local edit as a separate list.
      let remote = try await api.playlists()?.first { $0.id == edit.list.id }
      try Task.checkCancellation()
      guard nextEdit?.request == edit.request else { return }
      var next = state
      next.edits?.removeAll { $0.list.id == edit.list.id }
      if var copy = playlists.first(where: { $0.id == edit.list.id }) {
        next.playlists?.removeAll { $0.id == edit.list.id }
        copy.name = String(copy.name.unicodeScalars.prefix(89)) + " (iPhone)"
        addLocal(copy, to: &next)
      }
      if let remote { next.playlists?.append(remote) }
      try commit(next)
      return
    } catch APIError.failed(let code) where [400, 413, 422].contains(code) {
      try Task.checkCancellation()
      guard nextEdit?.request == edit.request else { return }
      // A rejected snapshot never advanced the server version. Keep later edits independent.
      var next = state
      guard let latest = next.edits?.last(where: { $0.list.id == edit.list.id }) else { return }
      next.edits?.removeAll { $0.list.id == edit.list.id }
      if !latest.delete || edit.list.id > 0 {
        var retry = latest.list
        retry.version = edit.list.version
        let rejected = latest.request == edit.request
        next.edits?.append(ListEdit(request: UUID(), list: retry, delete: latest.delete, rejected: rejected))
        if let i = next.playlists?.firstIndex(where: { $0.id == retry.id }) {
          next.playlists?[i].version = (retry.version ?? 0) + 1
        }
      }
      try commit(next)
      return
    }
    try Task.checkCancellation()
    guard nextEdit?.request == edit.request else { return }
    var next = state
    next.edits?.removeAll { $0.request == edit.request }
    if edit.list.id < 0 {
      if let i = next.playlists?.firstIndex(where: { $0.id == edit.list.id }) {
        next.playlists?[i].id = id
      }
      for i in next.edits?.indices ?? 0..<0 where next.edits?[i].list.id == edit.list.id {
        next.edits?[i].list.id = id
      }
    }
    try commit(next)
  }
}
