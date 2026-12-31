import Foundation
import Observation

@MainActor @Observable
final class MixLibrary {
  private(set) var sound: SoundIndex?
  private(set) var indexLoading = false
  private(set) var indexCached = false
  @ObservationIgnored private var indexTask: Task<Void, Never>?
  @ObservationIgnored private var mixTask: Task<Void, Never>?
  private(set) var building = false
  private(set) var problem: String?

  func reset() {
    mixTask?.cancel()
    indexTask?.cancel()
    mixTask = nil
    indexTask = nil
    building = false
    problem = nil
    sound = nil
    indexLoading = false
    indexCached = false
  }

  func refresh(_ catalog: TrackLibrary, profile: Profile, saved: Offline, checkLibrary: Bool,
    commit: @escaping (MixBook) throws -> Void)
  {
    let date = Date()
    guard checkLibrary || saved.mixBook.due(at: date) else { return }
    if indexLoading && sound == nil && !checkLibrary { return }
    mixTask?.cancel()
    building = true
    problem = nil
    let book = saved.mixBook
    let index = sound
    let discovery = saved.preferences.discovery
    mixTask = Task {
      guard !Task.isCancelled else { return }
      defer { if !Task.isCancelled { building = false } }
      let work = Task.detached(priority: .utility) {
        var next = book
        next.update(catalog, profile: profile, sound: index, date: date, discovery: discovery)
        return next
      }
      let next = await withTaskCancellationHandler(
        operation: { await work.value }, onCancel: { work.cancel() })
      guard !Task.isCancelled else { return }
      do { try commit(next) } catch { problem = error.localizedDescription }
    }
  }

  func loadIndex(from api: API, file: URL, online: @escaping () -> Bool, finished: @escaping () -> Void) {
    indexTask?.cancel()
    indexLoading = true
    indexTask = Task {
      guard !Task.isCancelled else { return }
      defer {
        if !Task.isCancelled {
          indexLoading = false
          finished()
        }
      }
      if sound == nil {
        let local = await Task.detached(priority: .utility) { () -> SoundIndex? in
          guard let data = try? Data(contentsOf: file) else { return nil }
          return try? JSONDecoder().decode(SoundIndex.self, from: data)
        }.value
        guard !Task.isCancelled else { return }
        sound = local
        indexCached = local != nil
      }
      guard online() else { return }
      do {
        let fresh = try await api.soundIndex(cache: file)
        guard !Task.isCancelled else { return }
        sound = fresh
        indexCached = false
      } catch { if !Task.isCancelled { indexCached = sound != nil } }
    }
  }
}
