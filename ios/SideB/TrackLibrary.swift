import Foundation

struct CatalogGroup: Identifiable {
  let id: String
  let title: String
  var tracks: [Track]

  var artwork: Track { tracks.first { $0.cover == true } ?? tracks[0] }
}

struct TrackLibrary {
  private(set) var revision = UUID()
  private(set) var tracks: [Track]
  private var positions: [String: Int] = [:]

  init(_ tracks: [Track] = []) {
    self.tracks = tracks
    positions.reserveCapacity(tracks.count)
    for (i, track) in tracks.enumerated() where positions[track.id] == nil {
      positions[track.id] = i
    }
  }

  subscript(id: String) -> Track? {
    positions[id].map { tracks[$0] }
  }

  func contains(_ id: String) -> Bool { positions[id] != nil }

  func matching(_ query: String, guest: Bool) -> [Track] {
    guard !query.isEmpty else { return tracks }
    guard guest else { return tracks.filter { $0.matches(query) } }
    let words = query.split { !$0.isLetter && !$0.isNumber }.map(String.init)
    return tracks.filter { words.allSatisfy($0.matches) }
  }

  @concurrent func displayTracks(_ query: String, guest: Bool, sort: Int) async -> [Track] {
    guard !Task.isCancelled else { return [] }
    let songs = matching(query, guest: guest)
    guard songs.count > 1, !Task.isCancelled else { return songs }
    switch sort {
    case 1: return songs.sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
    case 2: return songs.sorted { $0.artist.localizedStandardCompare($1.artist) == .orderedAscending }
    case 3: return songs.sorted { ($0.added ?? 0) > ($1.added ?? 0) }
    default:
      let keys = songs.map(\.order)
      return songs.indices.sorted { i, j in
        if songs[i].album == songs[j].album {
          return keys[i].localizedStandardCompare(keys[j]) == .orderedAscending
        }
        return songs[i].album.localizedStandardCompare(songs[j].album) == .orderedAscending
      }.map { songs[$0] }
    }
  }

  @concurrent func groups(artists: Bool, sort: Int) async -> [CatalogGroup] {
    var items = [String: CatalogGroup]()
    for t in tracks {
      if Task.isCancelled { return [] }
      if artists {
        for c in t.credits {
          items[c.key, default: CatalogGroup(id: c.key, title: c.name, tracks: [])].tracks.append(t)
        }
      } else {
        let key = t.editionKey
        items[key, default: CatalogGroup(id: key, title: t.albumTitle, tracks: [])].tracks.append(t)
      }
    }
    return items.values.sorted { a, b in
      let x = a.tracks[0]
      let y = b.tracks[0]
      if artists && sort == 1 && a.tracks.count != b.tracks.count {
        return a.tracks.count > b.tracks.count
      }
      if !artists && sort == 1 && x.owner != y.owner {
        return x.owner.localizedStandardCompare(y.owner) == .orderedAscending
      }
      if sort == 2 && x.year != y.year { return x.year > y.year }
      let order = a.title.localizedStandardCompare(b.title)
      return order == .orderedSame ? a.id < b.id : order == .orderedAscending
    }
  }

  init(server: [Track], community: [Track], isSaved: (Track) -> Bool) {
    self.init(server)
    guard !community.isEmpty else { return }
    let recordings = Set(server.map(\.key))
    #if os(iOS)
      let files = Set(server.flatMap { $0.variants?.map(\.key) ?? [] })
    #endif
    for track in community where !contains(track.id) {
      var duplicate = recordings.contains(track.key)
      #if os(iOS)
        duplicate = duplicate || track.variants?.contains { files.contains($0.key) } == true
      #endif
      guard !duplicate || isSaved(track) else { continue }
      positions[track.id] = tracks.count
      tracks.append(track)
    }
  }

  #if os(iOS)
    mutating func updatePreviews(hash: String, previews: [String: GuestHit.Preview]) {
      var changed = false
      for (id, info) in previews {
        guard let i = positions[id], tracks[i].artworkHash == hash else { continue }
        changed = true
        tracks[i].energy = info.energy
        tracks[i].duration = info.duration
      }
      if changed { revision = UUID() }
    }
  #endif
}

extension Array where Element == CatalogGroup {
  @concurrent func matching(_ query: String) async -> [CatalogGroup] {
    guard !query.isEmpty else { return self }
    return filter { item in
      !Task.isCancelled && (item.title.localizedCaseInsensitiveContains(query)
        || item.tracks.contains {
          $0.matches(query) || $0.owner.localizedCaseInsensitiveContains(query)
        })
    }
  }
}
