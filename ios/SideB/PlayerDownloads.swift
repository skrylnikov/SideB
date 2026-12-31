import Foundation
import Observation

@MainActor @Observable
final class PlayerDownloads {
  let automatic: AutomaticDownloads
  private(set) var pending = Set<String>()
  private(set) var favoritePending = Set<String>()
  var problem: String?
  @ObservationIgnored var onManualEnd: (() -> Void)?
  @ObservationIgnored private var manual: Task<Void, Never>?
  @ObservationIgnored private var transfers: Transfers?
  private let trace: Bool

  init(trace: Bool) {
    self.trace = trace
    automatic = AutomaticDownloads(trace: trace)
  }

  func reset() {
    automatic.cancel()
    automatic.problem = nil
    cancelLocal()
    favoritePending = []
    problem = nil
    transfers?.detach()
    transfers = nil
  }

  func attach(_ manager: Transfers, api: API, store: Offline, changed: @escaping () -> Void) {
    transfers = manager
    manager.onChange = { [weak self, weak api, weak manager] manual, favorites in
      guard let self, let api, let manager, !api.paused else { return }
      let finished = !self.pending.isEmpty && manual.isEmpty
      self.pending = manual
      self.favoritePending = favorites
      changed()
      // Scheduling favorites calls Transfers.add, which also notifies observers.
      if finished {
        Task { [weak self] in
          guard let self, self.transfers === manager, !api.paused, self.pending.isEmpty else { return }
          self.onManualEnd?()
        }
      }
    }
    manager.onError = { [weak self] message in self?.problem = message }
    manager.attach(api, store: store)
    if api.paused { manager.suspend() }
  }

  func pauseServer() {
    automatic.cancel()
    transfers?.suspend()
    pending = []
    favoritePending = []
  }

  func cancelLocal() {
    manual?.cancel()
    manual = nil
    pending.removeAll()
  }

  func cancelManual() {
    if manual != nil {
      cancelLocal()
      onManualEnd?()
    } else {
      transfers?.cancel(wifi: false)
    }
  }

  func download(_ tracks: [Track], state: DownloadContext, expired: @escaping () -> Void) {
    guard pending.isEmpty else { return }
    let saved = state.saved
    var ids = Set<String>()
    let batch = tracks.filter {
      $0.meshVersion == nil && (saved.file($0) == nil || saved.isCached($0)) && ids.insert($0.id).inserted
    }
    guard !batch.isEmpty else { return }
    automatic.cancel()
    problem = nil
    if let transfers, !state.api.paused {
      transfers.add(batch)
      if pending.isEmpty { onManualEnd?() }
      return
    }
    pending = ids
    manual = Task {
      var failures = 0
      for t in batch {
        guard !Task.isCancelled else { return }
        do {
          let staged = try await state.stagedFile(t)
          try Task.checkCancellation()
          try await saved.save(t, api: state.api, taste: saved.journal.localProfile.taste[t.key],
            staged: staged?.url, stagedRate: staged?.rate)
          #if os(iOS)
            if let staged { state.transport?.imported(staged.url) }
          #endif
        } catch {
          guard !Task.isCancelled else { return }
          if case APIError.expired = error {
            cancelLocal()
            expired()
            return
          }
          failures += 1
        }
        guard !Task.isCancelled else { return }
        pending.remove(t.id)
      }
      manual = nil
      if failures > 0 {
        problem = "Не удалось скачать треков: \(failures). Проверьте доступ к файлам и свободное место."
      }
      onManualEnd?()
    }
  }

  func schedule(_ state: DownloadContext, queue: PlaybackQueue, catalog: TrackLibrary,
    plan: AheadPlan, protectingStream: Bool, current: @escaping () -> DownloadContext?,
    didSave: @escaping (Track) -> Void)
  {
    let saved = state.saved
    let prefs = saved.preferences
    let profile = state.profile
    let wifi = state.wifi
    let wanted = prefs.autoFavorites ? catalog.tracks.filter {
      profile.taste[$0.key]?.liked == true && !prefs.excluded.contains($0.id)
    } : []
    if let transfers, !state.api.paused {
      let idsToKeep = Set(wanted.map(\.id))
      if !favoritePending.isSubset(of: idsToKeep) {
        transfers.cancel(wifi: true, except: idsToKeep)
      }
      if wifi && !wanted.isEmpty {
        transfers.add(wanted.filter { !$0.fromMesh }, wifi: true)
      }
    }
    guard !protectingStream, wifi || state.cellularAhead, pending.isEmpty else { return }
    let compact = prefs.mode == .adaptive && state.adaptiveRate != 160
    if compact && prefs.ahead != AheadPlan.automatic { return }
    let upcoming = queue.upcoming(plan.tracks)
    var warm: [Track] = []
    #if os(iOS)
      if state.wantsPlayback, let guest = state.transport, guest.peers {
        var seen = Set<String>()
        warm = queue.upcoming(plan.prefixes).filter {
          $0.meshVersion == nil && saved.file($0) == nil && !prefs.excluded.contains($0.id)
            && !favoritePending.contains($0.id) && seen.insert($0.id).inserted && guest.canFetch($0, rate: state.rate)
        }
      }
    #endif
    let liked = wifi ? wanted.filter { transfers == nil || state.api.paused || $0.fromMesh } : []
    let selected = prefs.mixes ?? []
    let mixes =
      wifi && prefs.limit > 0 && !selected.isEmpty && !saved.mixBook.due(at: Date())
      ? saved.mixBook.downloads(selected, files: catalog, profile: profile) : []
    let downloads = DownloadPlan(upcoming: upcoming, favorites: liked, mixes: mixes, compact: compact,
      pending: favoritePending, saved: saved, isLiked: { profile.taste[$0.key]?.liked == true })
    #if os(iOS)
      if trace && state.transport?.peers == true && (!downloads.batch.isEmpty || !warm.isEmpty) {
        print("ZT ahead plan \(plan)")
      }
    #endif
    automatic.start(downloads, warm: warm, current: current, didSave: didSave)
  }
}
