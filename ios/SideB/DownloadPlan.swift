import Foundation

struct DownloadPlan {
  let batch: [Track]
  let queueIDs: Set<String>
  let mixIDs: Set<String>
  private let upcoming: [Track]

  @MainActor init(upcoming: [Track], favorites: [Track], mixes: [Track], compact: Bool,
    pending: Set<String>, saved: Offline, isLiked: (Track) -> Bool)
  {
    self.upcoming = upcoming
    queueIDs = Set(upcoming.map(\.id))
    mixIDs = Set(mixes.map(\.id))
    let prefs = saved.preferences
    var ids = Set<String>()
    batch = (upcoming + (compact ? [] : favorites + mixes)).filter { t in
      guard t.meshVersion == nil, !pending.contains(t.id), !prefs.excluded.contains(t.id),
        ids.insert(t.id).inserted else { return false }
      return saved.file(t) == nil || (prefs.autoFavorites && isLiked(t) && saved.isCached(t))
    }
  }

  func protectedIDs(for track: Track, ahead: Bool, playing: Set<String>) -> Set<String> {
    // A distant track may yield space to a closer one, never the reverse.
    if ahead { return playing.union(upcoming.prefix { $0.id != track.id }.map(\.id)) }
    return playing.union(mixIDs).union(queueIDs)
  }
}
