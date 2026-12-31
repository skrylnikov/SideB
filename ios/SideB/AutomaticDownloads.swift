import Foundation
import Observation

@MainActor struct DownloadContext {
  let api: API
  let saved: Offline
  let profile: Profile
  let adaptiveRate: Int
  let protectedIDs: Set<String>
  let wifi: Bool
  let cellularAhead: Bool
  #if os(iOS)
    var wantsPlayback = false
    var transport: Guest?
    var guestPlayback: Task<Void, Never>?
  #endif

  var rate: Int? { saved.preferences.mode.rate(adaptive: adaptiveRate) }

  func stagedFile(_ track: Track, ahead: Bool = false, automatic: Bool = false) async throws -> (url: URL, rate: Int?)? {
    #if os(iOS)
      if let guest = transport, saved.file(track) == nil {
        let quality = ahead ? saved.preferences.mode : saved.preferences.downloads
        let rate = quality.rate(adaptive: ahead ? adaptiveRate : 160)
        guard guest.canFetch(track, rate: rate) else { return nil }
        do {
          let file = try await guest.file(track, rate: rate, adaptive: quality == .adaptive, automatic: automatic)
          return (file.url, file.rate)
        } catch {
          guard !api.isGuest, !api.paused, saved.preferences.serverPaused != true, !track.fromMesh, !Task.isCancelled else { throw error }
        }
      }
    #endif
    return nil
  }
}

@MainActor @Observable
final class AutomaticDownloads {
  private(set) var track: Track?
  var problem: String?
  @ObservationIgnored private(set) var task: Task<Void, Never>?
  private let trace: Bool

  init(trace: Bool) { self.trace = trace }

  func cancel() {
    task?.cancel()
    task = nil
    track = nil
  }

  func start(_ plan: DownloadPlan, warm: [Track], current: @escaping () -> DownloadContext?,
    didSave: @escaping (Track) -> Void)
  {
    cancel()
    guard !plan.batch.isEmpty || !warm.isEmpty else { return }
    task = Task {
      guard !Task.isCancelled else { return }
      defer {
        if !Task.isCancelled {
          track = nil
          task = nil
        }
      }
      #if os(iOS)
        if let guest = current()?.transport, guest.peers {
          // A torrent can only have one active file selection per album.
          let activeHash = guest.playbackHash
          let deferAlbum = { (t: Track) in activeHash != nil && t.artworkHash == activeHash }
          for deferred in [false, true] {
            if deferred && !Task.isCancelled { await current()?.guestPlayback?.value }
            for t in warm where deferAlbum(t) == deferred {
              guard !Task.isCancelled, let state = current(), state.transport === guest,
                state.wifi || state.cellularAhead else { return }
              if warm.count > 1 || !plan.queueIDs.contains(t.id) || state.guestPlayback != nil {
                await guest.warm(t, rate: state.rate)
              }
            }
          }
        }
      #endif
      for t in plan.batch {
        let next = plan.queueIDs.contains(t.id)
        guard !Task.isCancelled, let state = current(), state.wifi || (next && state.cellularAhead)
        else { return }
        let saved = state.saved
        let cache = !(state.wifi && saved.preferences.autoFavorites && state.profile.taste[t.key]?.liked == true)
        let ahead = cache && next
        let protect = plan.protectedIDs(for: t, ahead: ahead, playing: state.protectedIDs)
        if ahead && !saved.fitsCache(t, rate: state.rate, protect: protect) { continue }
        track = t
        do {
          if trace && ahead { print("ZT ahead start \(t.artworkHash?.prefix(8) ?? "-")") }
          let staged = try await state.stagedFile(t, ahead: ahead, automatic: true)
          try Task.checkCancellation()
          guard let live = current(), live.api === state.api, live.saved === saved else { return }
          guard !saved.preferences.excluded.contains(t.id),
            live.wifi || (next && staged != nil && live.cellularAhead) else { continue }
          try await saved.save(
            t, api: live.api, taste: live.profile.taste[t.key], cache: cache, wifiOnly: true,
            protect: plan.protectedIDs(for: t, ahead: ahead, playing: live.protectedIDs),
            staged: staged?.url, mix: cache && plan.mixIDs.contains(t.id), stagedRate: staged?.rate)
          #if os(iOS)
            if let staged { live.transport?.imported(staged.url) }
            if trace && ahead { print("ZT ahead cached=\(saved.file(t) != nil) \(t.artworkHash?.prefix(8) ?? "-")") }
          #endif
          guard !Task.isCancelled else { return }
          if cache && plan.mixIDs.contains(t.id) && saved.entries[t.id] == nil {
            problem = "Не все треки миксов помещаются в кеш."
            continue
          }
          didSave(t)
        } catch {
          guard !Task.isCancelled else { return }
          problem = error.localizedDescription
          if error is URLError || error is CocoaError { break }
        }
      }
    }
  }
}
