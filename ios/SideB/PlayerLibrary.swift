import Foundation
import Observation

@MainActor @Observable
final class PlayerLibrary {
  enum Scope { case downloads, guest, server, local }

  private(set) var catalog = TrackLibrary()
  @ObservationIgnored private var scope = Scope.downloads
  @ObservationIgnored private var server: [Track] = []
  @ObservationIgnored private var published: [Track] = []
  @ObservationIgnored private var community = TrackLibrary()

  func show(_ scope: Scope, saved: Offline?) {
    self.scope = scope
    let local = saved?.tracks ?? []
    let peers = saved?.preferences.peerConsent == true
    let mesh = peers ? community.tracks : []
    switch scope {
    case .downloads:
      catalog = TrackLibrary(local)
    case .guest:
      guard !mesh.isEmpty else { catalog = TrackLibrary(local); return }
      // A downloaded copy owns its metadata even if a later search returns the same ID.
      var ids = Set(local.map(\.id))
      catalog = TrackLibrary(local + mesh.filter { ids.insert($0.id).inserted })
    case .server, .local:
      let base: [Track]
      if scope == .server {
        let imports = local.filter(\.isImported)
        let ids = Set(imports.map(\.id))
        base = imports.isEmpty ? server : server.filter { !ids.contains($0.id) } + imports
      } else {
        let files = local.filter { !$0.fromMesh }
        var ids = Set(files.map(\.id))
        base = files + (peers ? published.filter { ids.insert($0.id).inserted } : [])
      }
      catalog = TrackLibrary(server: base, community: local.filter(\.fromMesh) + mesh) {
        saved?.file($0) != nil
      }
    }
  }

  func loadServer(_ tracks: [Track], saved: Offline?) throws {
    server = tracks
    show(.server, saved: saved)
    #if os(iOS)
      published = server.filter { $0.variants?.contains(where: \.playable) == true }
      try saved?.rememberPublished(published)
    #endif
  }

  func updateCommunity(_ tracks: [Track], saved: Offline) {
    community = TrackLibrary(tracks)
    if scope != .downloads { show(scope, saved: saved) }
  }

  func remove(_ track: Track) {
    if track.isImported { server.removeAll { $0.id == track.id } }
    catalog = TrackLibrary(catalog.tracks.filter { $0.id != track.id })
  }

  #if os(iOS)
    private(set) var transport: Guest?
    var meshReader: Guest? { transport?.peers == true ? transport : nil }

    func attach(_ client: API, store: Offline, changed: @escaping () -> Void) -> Guest {
      let reader = Guest(server: client.isGuest ? nil : client, peers: store.preferences.peerConsent == true)
      transport = reader
      client.guestStorage = store.journal
      client.guestArtwork = { [weak reader] track, size, offline in
        guard let reader else { throw CancellationError() }
        return try await reader.artwork(track, size: size, offline: offline)
      }
      if !client.isGuest { published = store.publishedTracks }
      reader.onCatalog = { [weak self, weak reader] tracks in
        guard let self, let reader, self.transport === reader else { return }
        self.updateCommunity(tracks, saved: store)
        if self.scope != .downloads { changed() }
      }
      return reader
    }

    func updatePreviews(hash: String, previews: [String: GuestHit.Preview], store: Offline) {
      community.updatePreviews(hash: hash, previews: previews)
      let unsaved = previews.filter { id, _ in
        guard let track = catalog[id] else { return false }
        return store.file(track) == nil
      }
      catalog.updatePreviews(hash: hash, previews: unsaved)
    }
  #endif

  func reset() {
    #if os(iOS)
      transport?.onCatalog = nil
      transport?.onPreviews = nil
      transport?.onOnline = nil
      transport?.close()
      transport = nil
    #endif
    scope = .downloads
    server = []
    published = []
    community = TrackLibrary()
    catalog = TrackLibrary()
  }
}
