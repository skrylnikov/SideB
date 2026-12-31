import Foundation
import Observation

@MainActor @Observable
final class PlayerListening {
  struct StartSample: Identifiable {
    let id = UUID()
    let title, source: String
    let milliseconds: Int
    let prepared: Bool
    let details: String?
  }

  private(set) var profile = Profile(taste: [:], dates: false)
  private(set) var starts: [StartSample] = []
  private(set) var wave: Wave?
  private(set) var station: Station?
  let mixes = MixLibrary()
  @ObservationIgnored var onRecord: ((Error?) -> Void)?
  @ObservationIgnored private var store: Offline?
  @ObservationIgnored private var progress = ListeningProgress()
  @ObservationIgnored private(set) var skipped: [String] = []
  @ObservationIgnored private(set) var startTime: TimeInterval?
  @ObservationIgnored var usedPrepared = false

  func attach(_ store: Offline?) {
    self.store = store
    profile = store?.journal.localProfile ?? Profile(taste: [:], dates: false)
    starts.removeAll()
    resetTrack()
    setSource(nil)
    mixes.reset()
  }

  func restoreCachedTaste() {
    guard let store else { return }
    for entry in store.entries.values where profile.taste[entry.track.key] == nil {
      profile.taste[entry.track.key] = entry.taste
    }
  }

  func merge(_ library: Library) throws {
    profile = library.profile
    if let store { profile = try store.journal.merge(library.profile, lists: library.lists) }
  }

  func isLiked(_ track: Track) -> Bool { profile.taste[track.key]?.liked == true }

  func setLike(_ value: Bool, for track: Track) -> Bool {
    guard record("like", track, like: value) else { return false }
    if value { skipped.removeAll { $0 == track.key } }
    return true
  }

  func resetTrack() {
    progress = ListeningProgress()
    startTime = nil
    usedPrepared = false
  }

  func resume() {
    if !progress.started && startTime == nil { startTime = ProcessInfo.processInfo.systemUptime }
  }

  func pause() { startTime = nil }
  func seek() { progress.seek() }

  @discardableResult
  func start(_ track: Track, source: String, details: String? = nil) -> Bool {
    guard !progress.started else { return false }
    progress.started = true
    if let startTime {
      let elapsed = ProcessInfo.processInfo.systemUptime - startTime
      starts.insert(StartSample(title: track.title, source: source,
        milliseconds: Int(elapsed * 1000), prepared: usedPrepared, details: details), at: 0)
      if starts.count > 20 { starts.removeLast() }
      self.startTime = nil
    }
    record("start", track)
    return true
  }

  func advance(_ track: Track, to position: Double) {
    if progress.advance(to: position, duration: track.duration) { record("heard", track) }
  }

  func finish(_ track: Track) {
    guard progress.started, progress.finished(track.duration) else { return }
    progress.started = false
    skipped.removeAll { $0 == track.key }
    record("finish", track)
  }

  func next(_ track: Track?) -> Bool {
    guard progress.started, let track else { return false }
    let quick = progress.quickSkip(track.duration)
    if quick && (wave != nil || station != nil) {
      skipped.removeAll { $0 == track.key }
      skipped.append(track.key)
      if skipped.count > 5 { skipped.removeFirst() }
    }
    record(quick ? "skip" : "next", track)
    return quick
  }

  @discardableResult
  private func record(_ kind: String, _ track: Track, like: Bool? = nil) -> Bool {
    guard let store, track.meshVersion == nil else { return false }
    let event = API.Action(kind, track: track, dates: profile.dates,
      seconds: like == nil ? progress.seconds : 0, like: like)
    do {
      try store.journal.append(event, profile: &profile)
      onRecord?(nil)
      return true
    } catch {
      onRecord?(error)
      return false
    }
  }

  func setSource(_ wave: Wave?, station: Station? = nil) {
    self.wave = wave
    self.station = station
    skipped.removeAll()
  }

  func initialTracks(_ mode: Wave, songs: [Track]) -> [Track] {
    mode.picks(songs, profile: profile, limit: 6, sound: mixes.sound,
      discovery: store?.preferences.discovery, initialArtists: store?.preferences.artistNames ?? [])
  }

  func fill(_ queue: inout PlaybackQueue, songs: [Track]) -> Bool {
    guard let current = queue.current, wave != nil || station != nil else { return false }
    let mode = wave ?? .mix
    return queue.fill(newOnly: mode == .new, librarySize: songs.count) { recent in
      mode.picks(songs, profile: profile, recent: recent, limit: 6, sound: mixes.sound, station: station,
        discovery: store?.preferences.discovery, initialArtists: store?.preferences.artistNames ?? [],
        current: current.id, skipped: skipped)
    }
  }

  func redirect(_ queue: inout PlaybackQueue, songs: [Track]) {
    guard wave == .mix, station == nil else { return }
    queue.redirect(librarySize: songs.count) { recent in
      Wave.mix.picks(songs, profile: profile, recent: recent, limit: 6,
        sound: mixes.sound, discovery: store?.preferences.discovery, change: true, skipped: skipped)
    }
  }
}
