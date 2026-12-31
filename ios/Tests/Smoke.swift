import AVFoundation
import Foundation
import ImageIO
import MediaPlayer

@main
struct Smoke {
  @MainActor static func systemCommands(_ song: Track) async throws {
    let base = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: base) }
    let api = try API(address: "http://127.0.0.1:19873")
    api.paused = true
    let store = try await Offline.open(server: api.root, base: base)
    let deck = Player()
    precondition(deck.perform(.like(true)) == .noActionableNowPlayingItem && deck.systemInfo == nil)
    var track = song
    track.duration = 20
    let mark = Bookmark(ids: [track.id], index: 0, seconds: 4, loop: .off)
    let key = "playback." + api.root.absoluteString
    UserDefaults.standard.set(try JSONEncoder().encode(mark), forKey: key)
    deck.loadFixture(api, library: Library(tracks: [track], lists: nil, profile: store.journal.localProfile), store: store)
    precondition(deck.current?.id == track.id && deck.canLikeCurrent)
    precondition(deck.systemInfo?[MPMediaItemPropertyTitle] as? String == track.title)
    precondition(deck.systemInfo?[MPNowPlayingInfoPropertyElapsedPlaybackTime] as? Double == 4)
    precondition(deck.perform(.next) == .noSuchContent && deck.perform(.previous) == .noSuchContent)
    precondition(deck.perform(.seek(.nan)) == .commandFailed && deck.position == 4)
    precondition(deck.perform(.seek(.infinity)) == .commandFailed && deck.position == 4)
    let stale = await deck.execute(.like, trackID: "previous")
    precondition(stale.notice != nil && !deck.snapshot.liked && store.journal.unsent == 0)
    precondition(deck.perform(.like(true)) == .success && deck.snapshot.liked)
    let repeated = await deck.execute(.like, trackID: track.id)
    precondition(repeated.liked && repeated.notice == nil && store.journal.unsent == 1)
    precondition(deck.perform(.like(false)) == .success && !deck.snapshot.liked)
    precondition(deck.perform(.like(false)) == .success && store.journal.unsent == 2)
    let recovered = try await Offline.open(server: api.root, base: base)
    precondition(recovered.journal.unsent == 2 && recovered.journal.localProfile.taste[track.key]?.liked == false)
    deck.logout()
    precondition(deck.systemInfo == nil && deck.perform(.play) == .noActionableNowPlayingItem)
    track.meshVersion = "preview"
    UserDefaults.standard.set(try JSONEncoder().encode(mark), forKey: key)
    deck.loadFixture(api, library: Library(tracks: [track], lists: nil, profile: store.journal.localProfile), store: store)
    precondition(!deck.canLikeCurrent && deck.perform(.like(true)) == .commandFailed && store.journal.unsent == 2)
    deck.logout()
    track.meshVersion = nil
    track.duration = 0
    UserDefaults.standard.set(try JSONEncoder().encode(mark), forKey: key)
    let invalid = store.sourcesURL.deletingLastPathComponent().appending(path: "events.json")
    try Data("invalid".utf8).write(to: invalid)
    let broken = try await Offline.open(server: api.root, base: base)
    deck.loadFixture(api, library: Library(tracks: [track], lists: nil, profile: broken.journal.localProfile), store: broken)
    precondition(deck.current != nil && deck.systemInfo?[MPMediaItemPropertyPlaybackDuration] == nil)
    precondition(deck.perform(.seek(3)) == .commandFailed)
    precondition(deck.perform(.like(true)) == .commandFailed && !deck.snapshot.liked)
    deck.logout()
    print("System metadata, idempotent feedback, stale Watch like, unsupported tracks and logout OK")
  }

  @MainActor static func listeningSession(_ song: Track) async throws {
    let base = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: base) }
    let api = API.guest()
    let store = try await Offline.open(server: api.root, base: base)
    api.guestStorage = store.journal
    let listener = PlayerListening()
    listener.attach(store)
    listener.setSource(.mix)
    var track = song
    track.duration = 4
    track.recommendation = Recommendation(reason: "test", context: [1, 0, 0, 0, 0, 0, 1])
    let prior = listener.profile.model?.count ?? 0
    listener.resume()
    precondition(listener.start(track, source: "local"))
    precondition(!listener.start(track, source: "local") && listener.starts.count == 1)
    listener.advance(track, to: 0.5)
    listener.seek()
    listener.advance(track, to: 3.9)
    listener.finish(track)
    precondition(listener.next(track) && listener.skipped == [song.key])
    precondition((listener.profile.model?.count ?? 0) == prior)
    precondition(listener.setLike(true, for: track) && listener.skipped.isEmpty)
    listener.resetTrack()
    listener.resume()
    listener.start(track, source: "local")
    for at in [1.0, 2.0, 3.0, 4.0] { listener.advance(track, to: at) }
    listener.finish(track)
    listener.finish(track)
    precondition(listener.profile.model?.count == prior + 2)
    precondition(listener.profile.taste[song.key]?.plays == 1)
    let history = ListeningHistory(api: api, profile: listener.profile, offline: true)!
    let heard = try await history.heard()
    let stats = try await history.statistics(tracks: [song])
    precondition(heard.events.count == 1 && heard.events.first?.seconds == 2 && heard.next == nil)
    precondition(stats.count == 1 && stats[0].seconds == 4)
    var cleared = listener.profile
    cleared.datesClearedAt = Int64(stats[0].at)
    let afterClear = try await ListeningHistory(api: api, profile: cleared, offline: true)!.statistics(tracks: [song])
    precondition(afterClear.isEmpty)
    precondition(ListeningHistory(api: api, profile: Profile(taste: [:], dates: false), offline: false) == nil)
    listener.attach(nil)
    precondition(listener.starts.isEmpty && listener.wave == nil && !listener.isLiked(song))

    var prefs = store.preferences
    prefs.excluded.insert(song.id)
    try store.configure(prefs)
    let journal = store.sourcesURL.deletingLastPathComponent().appending(path: "events.json")
    // A full page of finishes must not hide an older heard event at the same timestamp.
    let rows = (0...1000).map { i -> API.Action in
      var event = API.Action(i == 0 ? "heard" : "finish", track: song, dates: true, seconds: 4)
      event.at = 42
      return event
    }
    let encoded = try JSONSerialization.jsonObject(with: JSONEncoder().encode(rows))
    try JSONSerialization.data(withJSONObject: ["dates": true, "taste": [:], "events": encoded]).write(to: journal)
    let paged = try await Offline.open(server: api.root, base: base)
    api.guestStorage = paged.journal
    let older = try await history.heard()
    let all = try await history.statistics(tracks: [song])
    precondition(older.events.count == 1 && older.events.first?.seq == 0 && older.next == nil)
    precondition(all.count == 1000)
    try Data("invalid".utf8).write(to: journal)
    let broken = try await Offline.open(server: api.root, base: base)
    let player = Player()
    player.loadFixture(api, library: Library(tracks: [song], lists: nil, profile: broken.journal.localProfile), store: broken)
    await player.like(song)
    precondition(player.error != nil && !player.isLiked(song) && broken.preferences.excluded.contains(song.id))
    let untouched = try Data(contentsOf: journal)
    precondition(untouched == Data("invalid".utf8))
    player.logout()
    print("Listening, seeks, quick skips, history, feedback and failed like isolation OK")
  }

  @MainActor static func guestData(_ song: Track) async throws {
    let base = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: base) }
    let api = API.guest()
    let saved = try await Offline.open(server: api.root, base: base)
    api.guestStorage = saved.journal
    precondition(api.isGuest && saved.journal.localProfile.dates && api.token == nil)
    var profile = saved.journal.localProfile
    for kind in ["like", "heard", "finish"] {
      var action = API.Action(kind, track: song, dates: true, seconds: 12, like: true)
      action.at = 12
      try saved.journal.append(action, profile: &profile)
    }
    try await api.save(Playlist(id: 0, name: "Test", content: .init(items: [.init(song)], rules: nil)))
    var list = try await api.playlists()!.first!
    list.name = "Edited"
    try await api.save(list)
    do {
      try await api.save(list)
      fatalError("Stale guest playlist accepted")
    } catch APIError.failed(409) {}
    let reopened = try await Offline.open(server: api.root, base: base)
    api.guestStorage = reopened.journal
    precondition(reopened.journal.playlists.first?.name == "Edited" && reopened.journal.unsent == 0)
    let taste = reopened.journal.localProfile.taste[song.key]
    precondition(taste?.liked == true && taste?.plays == 1)
    let events = try await api.history()
    let older = try await api.history(before: events.first)
    precondition(events.count == 2 && older.count == 1 && older.first?.kind == "heard")
    var stats = ListeningStats()
    stats.add(events, files: [:], since: 0, until: 20)
    precondition(stats.count == 1 && stats.seconds == 12)
    let copied = try await Offline.open(server: URL(string: "https://example.test/api")!, base: base)
    let empty = Library(tracks: [], lists: [], profile: Profile(taste: [:], dates: false))
    try copied.importLocal(reopened, remote: empty)
    try copied.importLocal(reopened, remote: empty)
    precondition(copied.journal.playlists.count == 1 && copied.journal.unsent == 2)
    precondition(reopened.journal.playlists[0].name == "Edited" && reopened.journal.unsent == 0)
    try await api.save(reopened.journal.playlists[0], delete: true)
    precondition(reopened.journal.playlists.isEmpty)
    let server = try API(address: "http://127.0.0.1:1")
    let independent = try await Offline.open(server: server.root, base: base)
    precondition(independent.journal.localProfile.taste.isEmpty)
    try await reopened.journal.flushBatch(server.send)
    do {
      try await api.login("")
      fatalError("Guest attempted HTTP login")
    } catch let error as URLError where error.code == .unsupportedURL {}
    let separate = try await Offline.open(server: server.root, base: base)
    var prefs = separate.preferences
    prefs.artistNames = ["Server"]
    try separate.configure(prefs)
    let cancelled = Task { @MainActor in try await Offline.open(server: server.root, base: base) }
    cancelled.cancel()
    do {
      _ = try await cancelled.value
      fatalError("Cancelled scan published a library")
    } catch is CancellationError {}
    let reset = Task { @MainActor in try Offline.resetGuest(base: base) }
    do {
      _ = try await Offline.open(server: api.root, base: base)
      fatalError("Guest scan survived reset")
    } catch is CancellationError {}
    try await reset.value
    do {
      try reopened.configure(prefs)
      fatalError("Stale guest write after reset")
    } catch is CancellationError {}
    do {
      try reopened.journal.append(.init(likedKey: song.key), profile: &profile)
      fatalError("Stale journal write after reset")
    } catch is CancellationError {}
    try Offline.resetGuest(base: base)
    let fresh = try await Offline.open(server: api.root, base: base)
    precondition(fresh.journal.localProfile.taste.isEmpty && fresh.preferences.artistNames == nil)
    let serverAfterReset = try await Offline.open(server: server.root, base: base)
    precondition(serverAfterReset.preferences.artistNames == ["Server"])
    print("Guest profile, history, stats, playlists, reset and storage isolation OK")
  }

  @MainActor static func playbackSources(_ player: Player, api: API, song: Track, remote: Track) {
    #if OPUS_TEST
      guard case .opus = player.source(for: remote, api: api, rate: 160),
        case .apple(nil, 64) = player.source(for: remote, api: api, rate: 64, attempt: .avPlayer),
        case .apple(nil, 160) = player.source(for: song, api: api, rate: nil, attempt: .transcode),
        case .unavailable = player.source(for: song, api: API.guest(), rate: 160)
      else { fatalError("Playback source selection") }
    #endif
    var policy = PlaybackRecovery()
    precondition(policy.failure(local: true, connected: false, adaptive: true, rate: nil, format: "mp3") == .stop)
    precondition(policy.failure(local: false, connected: true, adaptive: false, rate: nil, format: "mp3") == .transcode)
    policy.attempt = .transcode
    precondition(policy.failure(local: false, connected: true, adaptive: false, rate: nil, format: "mp3") == .refresh)
    precondition(policy.retry() && !policy.retry())
    print("Source selection, local failure and bounded recovery OK")
  }

  @MainActor static func librarySources(store: Offline, local: Track, remote: Track) throws {
    let library = PlayerLibrary()
    var stale = local
    stale.duration = 0
    stale.community = true
    library.show(.guest, saved: store)
    library.updateCommunity([stale, remote], saved: store)
    precondition(library.catalog.tracks.map(\.id) == [local.id])
    var prefs = store.preferences
    prefs.peerConsent = true
    try store.configure(prefs)
    library.updateCommunity([stale, remote, remote], saved: store)
    precondition(library.catalog.tracks.map(\.id) == [local.id, remote.id])
    precondition(library.catalog[local.id]?.duration == local.duration)
    library.show(.downloads, saved: store)
    library.updateCommunity([remote], saved: store)
    precondition(!library.catalog.contains(remote.id))

    let server = try JSONDecoder().decode(Track.self, from: Data("""
      {"id":"server","title":"One","album":"A","artist":"B","format":"flac","duration":12,"recording":"\(remote.key)"}
      """.utf8))
    try library.loadServer([server, stale], saved: store)
    precondition(library.catalog[local.id]?.duration == local.duration)
    precondition(library.catalog.tracks.map(\.id) == [server.id, local.id])
    library.show(.local, saved: store)
    precondition(library.catalog.contains(remote.id) && !library.catalog.contains(server.id))
    library.reset()
    library.show(.guest, saved: store)
    precondition(library.catalog.tracks.map(\.id) == [local.id])
    prefs.peerConsent = false
    try store.configure(prefs)
    print("Guest, server, saved copy priority, mesh deduplication and reset OK")
  }

  @MainActor static func main() async throws {
    let compilation = try JSONDecoder().decode([Track].self, from: Data("""
      [
        {"id":"a","artist":"Zoo","album":"Mix","title":"A","format":"flac","duration":12,"added":13,"albumKey":"mix","groupArtist":"Various","track":"10/12"},
        {"id":"b","artist":"B","album":"Mix","title":"B","format":"flac","duration":12,"added":24,"albumKey":"mix","groupArtist":"Various","track":"2/12"}
      ]
      """.utf8))
    precondition(Set(compilation.map(\.editionKey)) == ["mix"])
    precondition(compilation.albumOrder.map(\.id) == ["b", "a"] && compilation[0].owner == "Various")
    let byAlbum = TrackLibrary(compilation)
    for (sort, expected) in [["b", "a"], ["a", "b"], ["b", "a"], ["b", "a"]].enumerated() {
      let displayed = await byAlbum.displayTracks("", guest: false, sort: sort)
      precondition(displayed.map(\.id) == expected)
    }
    let search = await byAlbum.displayTracks("Mix B", guest: true, sort: 1)
    precondition(search.map(\.id) == ["b"])
    var order = PlaybackQueue()
    precondition(order.automaticNext == nil && order.destination(1) == nil)
    let duplicates = compilation + [compilation[0]]
    order.replace(duplicates, at: 2)
    precondition(order.automaticNext == nil && order.destination(-1) == 1)
    order.loop = order.loop.cycled
    precondition(order.loop == .all && order.automaticNext == 0 && order.destination(1) == 0)
    precondition(order.reorder(IndexSet(integer: 0), to: 3) && order.index == 1)
    precondition(!order.reorder(IndexSet(integer: 1), to: -1))
    precondition(!order.remove(IndexSet(integer: 1)) && order.current?.id == "a")
    precondition(order.upcoming(6).map(\.id) == ["a", "b"])
    order.loop = order.loop.cycled
    precondition(order.loop == .one && order.automaticNext == 1 && order.destination(1) == 2)
    precondition(order.upcoming(6).isEmpty)
    order.sleepAtEnd = true
    precondition(order.automaticNext == nil && order.destination(1) == 2)
    precondition(order.remove(IndexSet(integersIn: 0...1), includingCurrent: true))
    precondition(order.index == 0 && order.current?.id == "a")
    order.sleepAtEnd = false
    precondition(order.automaticNext == 0 && order.destination(1) == nil)
    order.replace(duplicates, shuffled: true)
    precondition(order.index == 0 && order.loop == .one && order.tracks.map(\.id).sorted() == ["a", "a", "b"])
    order.loop = order.loop.cycled
    precondition(order.loop == .off && order.destination(-1) == nil)
    order.redirect(librarySize: 2) { _ in fatalError("Manual queue must survive a wave redirect") }
    order.replace(compilation)
    precondition(order.fill(newOnly: false, librarySize: 2) { recent in
      precondition(recent.map(\.id) == ["a", "b"])
      return [compilation[0]]
    })
    precondition(order.index == 0 && order.tracks.map(\.id) == ["a", "b", "a"])
    print("Queue shuffle, duplicate rows, repeat, sleep and wave edits OK")
    var progress = ListeningProgress()
    progress.started = true
    progress.seek()
    precondition(!progress.advance(to: 1.5, duration: 4) && progress.seconds == 0)
    precondition(!progress.advance(to: 2.5, duration: 4) && progress.quickSkip(4))
    precondition(progress.advance(to: 3.5, duration: 4) && !progress.quickSkip(4))
    precondition(!progress.finished(4))
    progress.seek()
    precondition(!progress.advance(to: 0, duration: 4))
    precondition(!progress.advance(to: 1, duration: 4) && progress.finished(4))
    let catalog = try JSONDecoder().decode([Track].self, from: Data("""
      [
        {"id":"local","artist":"Test","artists":[{"name":"Test","key":"id:1"}],"album":"First","albumKey":"one","date":"2023","title":"One","format":"flac","duration":12},
        {"id":"duplicate","artist":"TEST","album":"First","date":"2023","title":"One","format":"opus","duration":12,"community":true},
        {"id":"second","artist":"Test","album":"First","date":"2023","title":"Two","format":"opus","duration":12,"community":true},
        {"id":"again","artist":"Test","album":"First","date":"2024","title":"One","format":"opus","duration":12,"community":true}
      ]
      """.utf8))
    let index = TrackLibrary(catalog)
    let albums = await index.groups(artists: false, sort: 0)
    precondition(albums.count == 3 && albums.contains { $0.id == "one" && $0.tracks.count == 1 })
    let matches = await albums.matching("TWO")
    precondition(matches.count == 1 && matches[0].tracks.map(\.id) == ["second", "again"])
    let artists = await index.groups(artists: true, sort: 1)
    precondition(artists.map(\.id) == ["test", "id:1"] && artists[0].tracks.count == 3)
    precondition(catalog.exactArtist("  TEST ")?.key == "id:1")
    precondition(Array(catalog.dropFirst()).exactArtist("test")?.name == "TEST")
    precondition(catalog.exactArtist("Tes") == nil && catalog.exactArtist("One") == nil)
    precondition("  Ёж   ИГРАЕТ ".musicName == "еж играет")
    let card = try JSONDecoder().decode(ArtistCard.self,from: Data("""
      {"revision":7,"details":{"top":[{"key":"deezer:2","title":"Two","duration":14}]}}
      """.utf8))
    precondition(card.rank(catalog[2]) == 0 && card.rank(catalog[0]) == Int.max)
    precondition(card.photoPath(full:true) == "artist-profiles/7/photo.jxl")
    precondition(card.photoPath(full: false) == "artist-profiles/7/thumb.jxl")
    precondition(ArtworkSize.row.thumbnail && !ArtworkSize.card.thumbnail && !ArtworkSize.full.thumbnail)
    precondition([ArtworkSize.row, .card, .full].map(\.pixels) == [128, 640, 1000])
    if let path = ProcessInfo.processInfo.environment["SIDEB_THUMB_TEST"] {
      let api = API.guest()
      let file = URL(fileURLWithPath: path)
      let thumb = try Data(contentsOf: file)
      let full = Data("full".utf8)
      api.guestArtwork = { _, size, offline in
        precondition(size == .card)
        if offline { throw URLError(.notConnectedToInternet) }
        return full
      }
      let row = try await api.artwork(catalog[1], local: file, size: .row)
      let card = try await api.artwork(catalog[1], local: file, size: .card)
      let saved = try await api.artwork(catalog[1], local: file, offline: true, size: .card)
      precondition(row == thumb && card == full && saved == thumb)

      var requests = 0
      api.guestArtwork = { _, _, offline in
        requests += 1
        if offline { throw URLError(.notConnectedToInternet) }
        return thumb
      }
      let first = await api.thumbnail(catalog[1], local: nil, offline: false, size: .row)
      let repeated = await api.thumbnail(catalog[1], local: nil, offline: false, size: .row)
      precondition(first?.width == 128 && first === repeated && requests == 1)
      let unavailable = await api.thumbnail(catalog[1], local: nil, offline: true, size: .row)
      precondition(unavailable == nil && requests == 2)
      for _ in 0..<2 {
        let preview = await api.thumbnail(catalog[1], local: nil, offline: false, size: .card)
        precondition(preview?.width == 128)
      }
      precondition(requests == 4)
      api.discardThumbnails()
      let reloaded = await api.thumbnail(catalog[1], local: nil, offline: false, size: .row)
      precondition(reloaded?.width == 128 && requests == 5)
      print("Artwork size selection, thumbnail reuse, preview upgrade and offline fallback OK")
    }
    let songs = catalog.artistSongs(catalog[0].credits[0])
    precondition(songs.map(\.id) == ["local", "second", "again"])
    precondition((catalog + [catalog[0]]).albumSongs(catalog[1]).map(\.id) == ["local","second"])
    precondition(catalog.albumSongs(catalog[3]).map(\.id) == ["again"])
    #if OPUS_TEST
      if let path = ProcessInfo.processInfo.environment["SIDEB_GAIN_TEST"] {
        let tags = try await LocalOpus.metadata(URL(fileURLWithPath: path))
        precondition(tags.duration == 2 && tags.gain == -6)
        print("Opus duration and R128 gain OK")
      }
    #endif
    if let path = ProcessInfo.processInfo.environment["SIDEB_IMPORT_TEST"] {
      let base = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
      defer { try? FileManager.default.removeItem(at: base) }
      let api = API.guest()
      let saved = try await Offline.open(server: api.root, base: base)
      try await listeningSession(compilation[0])
      precondition(saved.preferences.peerConsent != true)
      let file = URL(fileURLWithPath: path)
      api.guestStorage = saved.journal
      let missing = base.appending(path: "missing.m4a")
      let problem = await saved.sources.importFiles([missing, file, file], into: saved, api: api)
      precondition(problem?.contains(missing.lastPathComponent) == true)
      let reopened = try await Offline.open(server: api.root, base: base)
      precondition(reopened.tracks.count == 1 && reopened.cachedBytes == 0)
      let t = reopened.tracks[0]
      try librarySources(store: reopened, local: t, remote: catalog[2])
      precondition(t.isImported && t.title == "Tone" && t.artist == "Test" && t.genre == "Jazz")
      precondition(t.duration > 1 && (t.energy ?? 0) > 0)
      precondition(Wave.upbeat.picks(reopened.tracks, profile: reopened.journal.localProfile).first?.id == t.id)
      let asset = AVURLAsset(url: reopened.file(t)!)
      let playable = try await asset.load(.isPlayable)
      precondition(playable)
      let player = Player()
      let mark = Bookmark(ids: [t.id], index: 0, seconds: 0, loop: .off)
      UserDefaults.standard.set(try JSONEncoder().encode(mark), forKey: "playback." + api.root.absoluteString)
      player.loadFixture(api, library: Library(tracks: [t], lists: [], profile: reopened.journal.localProfile), store: reopened)
      precondition(player.current?.id == t.id)
      player.remove(t)
      precondition(player.current == nil && player.songs.isEmpty && reopened.tracks.isEmpty)
      precondition(FileManager.default.fileExists(atPath: file.path))
      let docs = base.appending(path: "Documents")
      let album = docs.appending(path: "Artist/Album")
      try FileManager.default.createDirectory(at: album, withIntermediateDirectories: true)
      let linked = album.appending(path: file.lastPathComponent)
      try FileManager.default.copyItem(at: file, to: linked)
      let sources = reopened.sources
      sources.rescan(reopened, documents: docs) { _ in fatalError("Replaced scan notified the player") }
      let replaced = sources.scanTask
      var scans = 0
      sources.rescan(reopened, documents: docs) { problem in
        precondition(problem == nil && !sources.scanning)
        scans += 1
      }
      precondition(sources.scanning)
      await replaced?.value
      await sources.scanTask?.value
      precondition(scans == 1 && !sources.scanning)
      precondition(reopened.tracks.count == 1 && reopened.file(t)?.resolvingSymlinksInPath().path == linked.resolvingSymlinksInPath().path)
      precondition(reopened.entries.isEmpty && reopened.bytes == 0)
      player.useDownloads()
      precondition(player.offline && player.songs.map(\.id) == [t.id])
      print("Offline mode with linked files only OK")
      precondition(t.localSound?.similarity(to: reopened.tracks[0].localSound) == 1)
      _ = try await Offline.localWaveform(linked, cacheInPlace: false)
      let names = try FileManager.default.contentsOfDirectory(atPath: album.path)
      precondition(names == [file.lastPathComponent])
      let stamp = Date(timeIntervalSince1970: 123456)
      try FileManager.default.setAttributes([.modificationDate: stamp], ofItemAtPath: reopened.sourcesURL.path)
      try await sources.scan(reopened, documents: docs)
      let savedStamp = try reopened.sourcesURL.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate
      precondition(reopened.tracks.count == 1 && savedStamp == stamp)
      try FileManager.default.removeItem(at: linked)
      sources.rescan(reopened, documents: docs) { _ in fatalError("Cancelled scan updated the player") }
      let cancelled = sources.scanTask
      sources.cancelScan()
      await cancelled?.value
      precondition(!sources.scanning && reopened.tracks.count == 1)
      try await sources.scan(reopened, documents: docs)
      precondition(reopened.tracks.isEmpty)
      print("Local import and source scan OK")
      return
    }
    let autoAhead = Offline.Preferences().ahead
    precondition(autoAhead == AheadPlan.automatic)
    var policy = AheadPolicy()
    precondition(policy.plan(setting: autoAhead, wifi: true, now: 0) ==
      AheadPlan(tracks: 2, prefixes: 3, metadata: 5, reserve: 5))
    precondition(policy.plan(setting: autoAhead, wifi: false, now: 0) ==
      AheadPlan(tracks: 3, prefixes: 5, metadata: 10, reserve: 15))
    precondition(!policy.fluctuating(at: 0, end: 0))
    precondition(!policy.fluctuating(at: 4, end: 1))
    precondition(!policy.fluctuating(at: 8, end: 2))
    precondition(!policy.fluctuating(at: 12, end: 10))
    precondition(policy.fluctuating(at: 16, end: 11))
    policy.disruption(at: 16)
    policy.disruption(at: 17)
    precondition(policy.plan(setting: autoAhead, wifi: false, now: 18) ==
      AheadPlan(tracks: 5, prefixes: 10, metadata: 20, reserve: 30))
    policy.disruption(at: 25)
    precondition(policy.plan(setting: autoAhead, wifi: true, now: 26) ==
      AheadPlan(tracks: 10, prefixes: 10, metadata: 20, reserve: 60))
    precondition(policy.plan(setting: 0, wifi: true, now: 26) == .off)
    precondition(policy.plan(setting: 1, wifi: true, now: 26).tracks == 1)
    precondition(policy.plan(setting: autoAhead, wifi: true, now: 146).tracks == 2)
    print("Adaptive queue, drop detection, recovery and fixed limits OK")
    var legacyPreferences = Offline.Preferences()
    legacyPreferences.ahead = 5
    legacyPreferences.streaming = .compact
    legacyPreferences.downloadMode = .compact
    let encoded = String(decoding: try JSONEncoder().encode(legacyPreferences), as: UTF8.self)
    let legacy = encoded.replacingOccurrences(of: "Opus · 64", with: "Opus · 48")
    precondition(legacy != encoded)
    let migrated = try JSONDecoder().decode(Offline.Preferences.self, from: Data(legacy.utf8))
    precondition(migrated.mode == .compact && migrated.downloads == .compact && migrated.ahead == 5)
    let env = ProcessInfo.processInfo.environment
    guard let address = env["SIDEB_TEST_URL"], address.hasPrefix("http://127.0.0.1:"),
      let password = env["SIDEB_PASSWORD"]
    else { throw APIError.address }
    let api = try API(address: address)
    do {
      _ = try await api.library()
      fatalError("Missing authentication")
    } catch APIError.expired {}
    try await api.login(password)
    // The test server binds its socket before its asynchronous catalog scan finishes.
    var library = try await api.library()
    for _ in 0..<50 where library.tracks.count < 3 {
      try await Task.sleep(for: .milliseconds(100))
      library = try await api.library()
    }
    precondition(library.tracks.count == 3)
    precondition(zip(library.tracks, library.tracks.dropFirst()).allSatisfy {
      $0.title.localizedStandardCompare($1.title) != .orderedDescending
    })
    let song = library.tracks.first { $0.format == "mp3" }!
    let stream = AVPlayerItem(asset: api.asset(song, opus: 64))
    precondition(stream.opusRate == 64 && stream.buffered(at: 0) == 0)
    var remote = song
    remote.meshVersion = "version"
    precondition(AVPlayerItem(asset: api.asset(remote, opus: 160)).opusRate == 160)
    precondition(AVPlayerItem(asset: api.asset(song)).opusRate == nil)
    try await guestData(song)
    try await systemCommands(song)
    let queueAPI = try API(address: "http://127.0.0.1:19872")
    let queueKey = "playback." + queueAPI.root.absoluteString
    let third = Bookmark(ids: library.tracks.map(\.id), index: 2, seconds: 0, loop: .off)
    UserDefaults.standard.set(try JSONEncoder().encode(third), forKey: queueKey)
    let plain = Player()
    plain.loadFixture(queueAPI, library: library)
    playbackSources(plain, api: api, song: song, remote: remote)
    precondition(!plain.canAdvance && plain.wave == nil)
    plain.continueWave()
    precondition(plain.canAdvance && plain.wave == .mix && plain.index == 2)
    let restoredWave = Player()
    restoredWave.loadFixture(queueAPI, library: library)
    precondition(restoredWave.wave == .mix && restoredWave.canAdvance)
    UserDefaults.standard.removeObject(forKey: queueKey)
    if CommandLine.arguments.contains("--audio") {
      let flac = library.tracks.first { $0.format == "flac" }!
      precondition(StreamingMode.adaptive.rate(adaptive: 160) == 160)
      precondition(StreamingMode.high.rate(adaptive: 64) == 160)
      precondition(StreamingMode.original.rate(adaptive: 64) == nil)
      precondition(StreamingMode.compact.rate(adaptive: 160) == 64)
      precondition(StreamMonitor.lower(160) == 64 && StreamMonitor.lower(64) == nil)
      var monitor = StreamMonitor()
      for n in 0...6 {
        let t = Double(n) / 2
        let result = monitor.sample(
          elapsed: 0.5, position: t, end: 3 + t * 0.5, duration: 25, waiting: false)
        precondition(result == (n == 6 ? .lower : .keep))
      }
      for n in 1...40 {
        let t = Double(n) / 2
        let result = monitor.sample(
          elapsed: 0.5, position: t, end: t + 8, duration: 60, waiting: false)
        precondition(result == (n == 40 ? .probeNext : .keep))
      }
      precondition(abs(ReplayGain(db: -6, peak: 1).volume - 0.501187) < 0.0001)
      precondition(ReplayGain(db: 6, peak: 2).volume == 0.5)
      precondition(ReplayGain(db: 6, peak: 0.1).volume == 1)
      let levels = try await api.waveform(flac)
      precondition(!levels.isEmpty && levels.allSatisfy { $0 == 0 })
      let measured = try await api.gain(flac)
      precondition(measured.volume == 1 && measured.peak == 0)
      for rate in [64, 160] {
        let asset = api.asset(flac, opus: rate)
        let audio = try await asset.loadTracks(withMediaType: .audio)
        let desc = try await audio[0].load(.formatDescriptions)
        let duration = try await asset.load(.duration)
        precondition(CMFormatDescriptionGetMediaSubType(desc[0]) == kAudioFormatOpus)
        precondition(abs(duration.seconds - 25) < 0.1)
        print("Opus", rate, duration.seconds)
      }
      #if OPUS_TEST
      let peer = try API(address: env["SIDEB_TEST_160"]!, token: api.token)
      let remote = try await peer.distributedTracks(for: flac)
      precondition(remote.count == 1 && remote[0].duration == 0)
      let torrent = Player()
      torrent.loadFixture(peer, library: library)
      torrent.play(remote)
      for _ in 0..<90 where !torrent.playing || torrent.current?.duration == 0 {
        try await Task.sleep(for: .milliseconds(100))
      }
      precondition(torrent.playing && torrent.sourceLabel == "Z-Torrent · Ogg Opus" &&
        abs((torrent.current?.duration ?? 0) - 90) < 0.1)
      torrent.toggle()
      torrent.seek(55)
      torrent.seek(76)
      try await Task.sleep(for: .milliseconds(500))
      precondition(!torrent.playing && torrent.position == 76)
      torrent.toggle()
      for _ in 0..<50 where torrent.position < 76.25 {
        try await Task.sleep(for: .milliseconds(100))
      }
      precondition((76.25...79).contains(torrent.position))
      print("Remote playlist, pinned redirect, duration and seek OK")
      torrent.loop = .one
      torrent.transition = .gapless
      torrent.seek(88)
      for _ in 0..<100 where torrent.starts.count < 2 { try await Task.sleep(for: .milliseconds(50)) }
      precondition(torrent.opusQueued && torrent.opusOverlap == 0 && torrent.starts.first?.prepared == true)
      print("Remote Opus gapless repeat OK")
      torrent.logout()
      let constrained = Player()
      let low = try API(address: env["SIDEB_TEST_64"]!, token: api.token)
      constrained.loadFixture(low, library: library)
      constrained.play(remote)
      for _ in 0..<145 where constrained.position < 0.3 {
        try await Task.sleep(for: .milliseconds(100))
      }
      precondition(constrained.sourceLabel.contains("Ogg") && constrained.playing && constrained.position >= 0.3)
      print("Ogg adaptive startup 160 → 64 OK")
      constrained.logout()
      let stream = OpusStream()
      stream.volume = 0
      var last = 0.0
      var ended = false
      stream.event = { event in
        switch event {
        case .update(let at, _, _, _):
          precondition(at >= last && (last == 0 || at - last < 0.25))
          last = at
        case .advanced: fatalError("Unexpected queued transition")
        case .ended: ended = true
        case .failed: fatalError("Opus switch failed")
        }
      }
      stream.load(peer.opusRequest(remote[0], rate: 160)!, seek: 82, duration: 90)
      for _ in 0..<50 where stream.position < 82.3 {
        try await Task.sleep(for: .milliseconds(100))
      }
      precondition(stream.position >= 82.3 && stream.ahead > 0)
      stream.equalize(EQPreset.bass.bands, active: true)
      stream.load(peer.opusRequest(remote[0], rate: 64)!, duration: 90)
      for _ in 0..<105 where !ended {
        try await Task.sleep(for: .milliseconds(100))
      }
      precondition(ended && abs(stream.position - 90) < 0.001)
      stream.stop()
      print("Ogg live bitrate switch, continuous sample clock and exact end OK")
      #endif
      for target in [160, 64] {
        let player = Player()
        let slow = try API(address: env["SIDEB_TEST_\(target)"]!, token: api.token)
        player.loadFixture(slow, library: library)
        player.transition = .gapless
        player.play([flac], at: 0, seconds: 7)
        for _ in 0..<165 where !player.playing || player.position < 7.3 {
          try await Task.sleep(for: .milliseconds(100))
        }
        print("Target", target, player.sourceLabel, player.position, player.playing)
        precondition(
          player.sourceLabel.contains(String(target)) && player.playing
            && (7.3...12).contains(player.position), player.sourceLabel + String(player.position))
        player.logout()
      }
      return
    }
    if CommandLine.arguments.contains("--connect") {
      let player = Player()
      player.loadFixture(api, library: library)
      guard let incoming = try await api.handoff() else { fatalError("Missing web offer") }
      precondition(
        incoming.source == "web" && incoming.index == 2 && incoming.ids[0] == incoming.ids[2])
      precondition(abs(incoming.seconds - 7.25) < 0.5)
      try await player.receiveQueue(incoming)
      let bookmark = UserDefaults.standard.data(forKey: "playback." + api.root.absoluteString)!
      let received = try JSONDecoder().decode(Bookmark.self, from: bookmark)
      precondition(received.index == incoming.index && received.seconds == incoming.seconds)
      precondition(player.queue.map(\.id) == incoming.ids && player.index == incoming.index)
      for _ in 0..<80 where !player.playing || player.position < 7.35 {
        try await Task.sleep(for: .milliseconds(50))
      }
      precondition(player.playing && (7.35...12).contains(player.position))
      player.seek(13.5)
      let outgoing = try await player.sendQueue(previous: nil)
      precondition(outgoing.source == "ios" && outgoing.ids == incoming.ids && outgoing.index == 2)
      do {
        try await player.receiveQueue(incoming)
        fatalError("Stale offer accepted")
      } catch API.ConnectError.changed {}
      player.logout()
      print("Swift received web queue, played from offset, returned queue and rejected stale claim")
      return
    }
    let cover = try await api.artwork(song)
    for (size, width) in [(ArtworkSize.row, 128), (.card, 320), (.full, 320)] {
      let bytes = size == .full ? cover : try await api.artwork(song, size: size)
      precondition(bytes.starts(with: [0xff, 0x0a]))
      let source = CGImageSourceCreateWithData(bytes as CFData, nil)!
      precondition(CGImageSourceCreateImageAtIndex(source, 0, nil)?.width == width)
    }
    let small = await api.thumbnail(song, local: nil, offline: false, size: .row)
    let large = await api.thumbnail(song, local: nil, offline: false, size: .card)
    precondition(small?.width == 128 && large?.width == 320)
    for t in library.tracks {
      let duration: CMTime
      do { duration = try await api.asset(t).load(.duration) } catch {
        print("Fallback", t.format, error)
        duration = try await api.asset(t, opus: 160).load(.duration)
      }
      print(t.format, duration.seconds)
      precondition(duration.seconds > 24)
    }
    try await api.event("like", track: song, dates: false, like: true)
    try await api.event("heard", track: song, dates: true, seconds: 14)
    try await api.event("finish", track: song, dates: true, seconds: 24)
    let restored = try API(address: address, token: api.token)
    let profile = try await restored.library().profile
    precondition(profile.taste[song.key]?.liked == true && profile.taste[song.key]?.plays == 1)
    try trackLibrary(song, profile: profile)
    let smart = Playlist(
      id: 1, name: "Любимые",
      content: .init(
        items: [],
        rules: .init(
          genre: "", from: nil, to: nil, low: nil, high: nil, plays: 1, days: nil, liked: true)))
    precondition(smart.resolve(in: TrackLibrary(library.tracks), profile: profile).map(\.id) == [song.id])
    let events = try await restored.history()
    precondition(events.contains { $0.kind == "heard" && $0.track == song.key })
    var stats = ListeningStats()
    stats.add(events, files: [:], since: 0, until: Int.max)
    precondition(stats.count == 1 && stats.timed == 1 && stats.seconds == 24)
    precondition(
      stats.artists[song.artist] == 1 && stats.albums.count == 1 && stats.songs.count == 1)
    let future = try await restored.history(since: Int(Date().timeIntervalSince1970 * 1000) + 10000)
    precondition(future.isEmpty)
    print("Listening time, artist, album and song rankings, date filter OK")
    let older = try await restored.history(before: events.last)
    precondition(older.isEmpty)
    var draft = Playlist(
      id: 0, name: "Test", content: .init(items: [.init(song), .init(song)], rules: nil))
    let requestID = UUID()
    let firstID = try await restored.save(draft, requestID: requestID)
    let retryID = try await restored.save(draft, requestID: requestID)
    precondition(firstID == retryID)
    let created = try await restored.playlists()!.first!
    precondition(created.version != nil && created.content.items.count == 2)
    draft = created
    draft.name = "Changed"
    draft.content.items.removeLast()
    try await restored.save(draft)
    do {
      try await restored.save(created)
      fatalError("stale edit")
    } catch APIError.failed(409) {}
    let changed = try await restored.playlists()!.first!
    precondition(changed.name == "Changed" && changed.content.items.count == 1)
    try await restored.save(changed, delete: true)
    let removed = try await restored.playlists()
    precondition(removed?.isEmpty == true)
    var auto = Playlist(id: 0, name: "Smart", content: smart.content)
    try await restored.save(auto)
    auto = try await restored.playlists()!.first!
    precondition(auto.resolve(in: TrackLibrary(library.tracks), profile: profile).count == 1)
    try await restored.save(auto, delete: true)
    let station = Station(track: song, artist: nil)
    precondition(station.picks(library.tracks, profile: profile, recent: []).first?.key == song.key)
    precondition(
      !station.picks(library.tracks, profile: profile, recent: [song]).contains {
        $0.key == song.key
      })
    let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    try await mixes(
      api, library: try await api.library(), song: song, base: folder.appending(path: "mixes"))
    let rejections = try await Offline.open(server: api.root, base: folder).journal
    do {
      let name = String(repeating: "a", count: 99) + "🇷🇺"
      try rejections.savePlaylist(Playlist(id: 0, name: name, content: draft.content), delete: false)
      fatalError("accepted more than 100 Unicode scalars")
    } catch APIError.failed(400) {}
    let oversized = Playlist(id: 0, name: "Too large",
      content: .init(items: Array(repeating: Playlist.Entry(song), count: 25000), rules: nil))
    try rejections.savePlaylist(oversized, delete: false)
    try await rejections.flushList(api)
    precondition(rejections.rejectedList == oversized.name && !rejections.pendingLists)
    try rejections.savePlaylist(Playlist(id: 0, name: "Other", content: draft.content), delete: false)
    try await rejections.flushList(api)
    let retryLists = try await Offline.open(server: api.root, base: folder).journal
    precondition(retryLists.rejectedList == oversized.name && retryLists.playlists[1].id > 0)
    var fixed = retryLists.playlists[0]
    fixed.content = draft.content
    try retryLists.savePlaylist(fixed, delete: false)
    try await retryLists.flushList(api)
    precondition(retryLists.unsent == 0 && retryLists.playlists[0].version == 1)
    for list in retryLists.playlists {
      try retryLists.savePlaylist(list, delete: true)
      try await retryLists.flushList(api)
    }
    let offlineLists = try await Offline.open(server: api.root, base: folder).journal
    try offlineLists.savePlaylist(Playlist(id: 0, name: "Local", content: draft.content), delete: false)
    var pendingList = offlineLists.playlists[0]
    pendingList.name = "Renamed"
    try offlineLists.savePlaylist(pendingList, delete: false)
    let resumed = try await Offline.open(server: api.root, base: folder).journal
    _ = try resumed.merge(library.profile, lists: [])
    precondition(resumed.unsent == 2 && resumed.playlists[0].id < 0)
    try await resumed.flushList(api)
    try await resumed.flushList(api)
    let synced = try await api.playlists()!
    precondition(synced.count == 1 && synced[0].name == "Renamed" && synced[0].id == resumed.playlists[0].id)
    var concurrent = synced[0]
    concurrent.name = "Server"
    try await api.save(concurrent)
    try resumed.savePlaylist(synced[0], delete: false)
    try await resumed.flushList(api)
    try await resumed.flushList(api)
    let resolved = try await api.playlists()!
    precondition(Set(resolved.map(\.name)) == ["Server", "Renamed (iPhone)"])
    for item in resolved {
      try resumed.savePlaylist(item, delete: true)
      try await resumed.flushList(api)
    }
    precondition(resumed.unsent == 0)
    print("Offline playlist queue and idempotent retry OK")
    let local = try await Offline.open(server: api.root, base: folder)
    for t in library.tracks { try await local.save(t, api: api, taste: profile.taste[t.key]) }
    let bytes = local.bytes
    try await local.save(song, api: api, taste: nil)
    precondition(bytes > 0 && local.bytes == bytes)
    let reopened = try await Offline.open(server: api.root, base: folder)
    let offlineCover = try await api.artwork(song, local: reopened.coverFile(song), offline: true)
    precondition(offlineCover == cover)
    precondition(reopened.tracks.count == 3 && reopened.bytes == bytes)
    let otherStore = try await Offline.open(server: api.root.appending(path: "other"), base: folder)
    precondition(otherStore.tracks.isEmpty)
    let broken = folder.appending(path: "truncated.opus")
    precondition(reopened.hasFile(song))
    let data = try Data(contentsOf: reopened.file(song)!)
    try data.dropLast(10).write(to: broken)
    let invalid = try await Offline.open(server: api.root, base: folder.appending(path: "invalid"))
    do {
      try await invalid.save(song, api: api, taste: nil, staged: broken, stagedRate: 160)
      fatalError("accepted incomplete Ogg page")
    } catch let error as URLError {
      precondition(error.code == .cannotDecodeContentData && invalid.entries.isEmpty)
    }
    print("Truncated Ogg rejected before import OK")
    try await cacheRecovery(api, library: library, song: song, original: reopened.file(song)!,
      base: folder.appending(path: "cache-recovery"))
    #if OPUS_TEST
      let file = reopened.file(reopened.tracks.first!)!
      let handle = try FileHandle(forReadingFrom: file)
      let size = Int(try handle.seekToEnd())
      let timing = OpusFeed.Timing(received: 12, waitMS: 800, peerMS: 300)
      assert(timing.details(start: 10, active: 12.5) == "Метаданные и очередь 1200 · пир ≈300 · первый блок 500 · декодер и буфер 500 мс")
      assert(timing.details(start: 13, active: 13.25) == "Метаданные и очередь 0 · первый блок 0 · декодер и буфер 250 мс")
      let sparse = OpusFeed()
      sparse.receive(handle.fileDescriptor, index: 0, offset: 0, count: 4, length: size)
      sparse.receive(handle.fileDescriptor, index: 0, offset: size - 4, count: 4, length: size)
      sparse.finish()
      var buffer = [UInt8](repeating: 0, count: 8)
      precondition(sparse.verifiedBytesAhead() == 4)
      precondition(sparse.read(&buffer, at: 0, size: 8) { false } == 4)
      precondition(sparse.verifiedBytesAhead() == 0)
      precondition(sparse.read(&buffer, at: 4, size: 8) { false } == -1)
      precondition(sparse.read(&buffer, at: size - 4, size: 8) { false } == 4)
      weak var abandoned: OpusFeed?
      do {
        let empty = OpusFeed()
        abandoned = empty
        let waiting = OpusStream()
        waiting.event = { if case .failed = $0 { fatalError("Cancelled decoder reported a failure") } }
        for i in 0..<24 {
          waiting.load(URLRequest(url: file), seek: Double(i), duration: 25, feed: empty, size: size)
          await Task.yield()
        }
        waiting.stop()
      }
      for _ in 0..<100 where abandoned != nil { try await Task.sleep(for: .milliseconds(10)) }
      precondition(abandoned == nil, "Blocked decoders retained an empty feed")
      let feed = OpusFeed()
      let live = OpusStream()
      live.event = { if case .failed = $0 { fatalError("Growing Opus failed") } }
      feed.receive(handle.fileDescriptor, index: 0, offset: 0, count: size / 2, length: size)
      live.load(URLRequest(url: file), seek: 0, duration: 0, feed: feed, size: size)
      for _ in 0..<80 where live.position < 0.3 { try await Task.sleep(for: .milliseconds(50)) }
      precondition(live.position >= 0.3 && live.rendering)
      live.pause()
      let pausedAt = live.position
      try await Task.sleep(for: .milliseconds(300))
      precondition(!live.rendering && live.position == pausedAt)
      let queued = live.queuedFrames
      precondition(queued.used > 0 && queued.used == queued.capacity)
      print("Opus paused PCM: \(queued.blocks) blocks, \(queued.capacity * 8) bytes vs \(queued.blocks * 10560 * 8)")
      live.resume()
      for _ in 0..<80 where live.position <= pausedAt { try await Task.sleep(for: .milliseconds(50)) }
      precondition(live.rendering && live.position > pausedAt)
      live.updateDuration(25)
      precondition((live.torrentReserve ?? 0) >= 8)
      feed.receive(handle.fileDescriptor, index: 0, offset: size / 2, count: size - size / 2, length: size)
      feed.finish()
      try handle.close()
      live.load(URLRequest(url: file), seek: 18, duration: 25)
      for _ in 0..<80 where live.position <= 18 { try await Task.sleep(for: .milliseconds(50)) }
      precondition(live.position > 18)
      live.stop()
      precondition(!live.rendering && live.queuedFrames.blocks == 0)
      print("Opus plays before completion, pauses, resumes and seeks after close OK")
      let partial = OpusFeed()
      let interrupted = OpusStream()
      var drained = false
      interrupted.event = { if case .failed = $0 { drained = true } }
      let source = try FileHandle(forReadingFrom: file)
      partial.receive(source.fileDescriptor, index: 0, offset: 0, count: size / 6, length: size)
      try source.close()
      partial.interrupted = true
      partial.finish()
      interrupted.load(URLRequest(url: file), seek: 0, duration: 25, feed: partial, size: size)
      for _ in 0..<160 where !drained { try await Task.sleep(for: .milliseconds(50)) }
      precondition(drained && interrupted.position > 1 && interrupted.ahead == 0)
      interrupted.stop()
      print("Interrupted torrent plays buffered audio before retry OK")
      let reconnecting = OpusFeed()
      let refill = OpusStream()
      refill.event = { if case .failed = $0 { fatalError("Refill lost the buffered stream") } }
      let original = try FileHandle(forReadingFrom: file)
      reconnecting.receive(original.fileDescriptor, index: 0, offset: 0, count: size / 6, length: size)
      try original.close()
      reconnecting.interrupted = true
      reconnecting.finish()
      refill.load(URLRequest(url: file), seek: 0, duration: 25, feed: reconnecting, size: size)
      for _ in 0..<40 where refill.position < 0.3 { try await Task.sleep(for: .milliseconds(50)) }
      let beforeRefill = refill.position
      precondition(beforeRefill >= 0.3 && refill.interrupted)
      refill.completedFile(file, duration: 25)
      precondition(!refill.interrupted && refill.position == beforeRefill)
      for _ in 0..<80 where refill.ahead < 5 { try await Task.sleep(for: .milliseconds(50)) }
      precondition(refill.ahead >= 5)
      refill.stop()
      print("Reconnected torrent extends the playing buffer OK")
      let sandbox = folder.appendingPathExtension("transitions")
      try FileManager.default.copyItem(at: folder, to: sandbox)
      defer { try? FileManager.default.removeItem(at: sandbox) }
      try await opusTransitions(library, store: Offline.open(server: api.root, base: sandbox))
    #endif
    for t in reopened.tracks {
      let file = reopened.file(t)!
      precondition(file.pathExtension == "opus")
      let decoder = try LocalOpus.open(file)
      let samples = op_pcm_total(decoder, -1)
      op_free(decoder)
      precondition(samples > 24 * 48000)
      let player = Player()
      let mark = Bookmark(ids: [t.id], index: 0, seconds: 0, loop: .off)
      UserDefaults.standard.set(try JSONEncoder().encode(mark), forKey: "playback." + api.root.absoluteString)
      player.loadFixture(api, library: Library(tracks: [t], lists: [], profile: reopened.journal.localProfile), store: reopened)
      precondition(player.current?.id == t.id)
      player.useDownloads()
      let remaining = Set(reopened.tracks.map(\.id)).subtracting([t.id])
      player.remove(t)
      precondition(player.current == nil && Set(player.songs.map(\.id)) == remaining
        && Set(reopened.tracks.map(\.id)) == remaining)
    }
    let cleared = try await Offline.open(server: api.root, base: folder)
    precondition(cleared.tracks.isEmpty)
    try await smartOffline(api, library: try await api.library(), base: folder.appending(path: "smart"), song: song)
    var prefs = profile
    let now = Date().timeIntervalSince1970 * 1000
    prefs.taste[song.key]?.lastHeard = now - 8 * 86_400_000
    let pool = library.tracks + [song]
    precondition(Wave.old.picks(pool, profile: prefs, now: now).map(\.key) == [song.key])
    precondition(!Wave.new.picks(pool, profile: prefs).contains { $0.key == song.key })
    prefs.taste[song.key]?.hidden = true
    for mode in Wave.allCases {
      let picks = mode.picks(pool, profile: prefs)
      precondition(!picks.contains { $0.key == song.key })
      precondition(Set(picks.map(\.key)).count == picks.count)
    }
    let player = Player()
    player.loadFixture(try API(address: api.address, token: api.token), library: library)
    let other = library.tracks.first { $0.id != song.id }!
    let tracks = [song, other, song]
    player.transition = .normal
    player.play(tracks)
    func waitFor(_ label: String, _ condition: () -> Bool) async throws {
      for _ in 0..<100 {
        if condition() {
          print(label, "OK")
          return
        }
        try await Task.sleep(for: .milliseconds(100))
      }
      throw NSError(
        domain: label + " " + (player.error ?? "")
          + " index=\(player.index) time=\(player.position)", code: 1)
    }
    try await waitFor("Start") { player.playing && !player.starts.isEmpty }
    precondition(player.starts.first?.title == tracks.first?.title)
    let first = player.streamPlayer.currentItem!
    NotificationCenter.default.post(name: AVPlayerItem.didPlayToEndTimeNotification, object: first)
    player.interrupt()
    try await Task.sleep(for: .milliseconds(100))
    precondition(player.index == 0 && !player.playing && !player.buffering, "Late end overrode interruption")
    player.endInterruption(resume: true)
    try await waitFor("Resume after late end") { player.playing && player.index == 0 }
    NotificationCenter.default.post(name: AVPlayerItem.didPlayToEndTimeNotification, object: first)
    player.seek(14)
    try await waitFor("Warm next item") { player.nextReady && player.position >= 14 }
    precondition(player.index == 0 && player.streamPlayer.currentItem === first)
    player.move(1)
    try await waitFor("Manual next reuses prepared item") {
      player.playing && player.starts.first?.title == other.title && player.starts.first?.prepared == true
    }
    player.seek(7)
    try await waitFor("Play before disconnect") { player.position > 7.25 }
    player.networkChanged(connected: false, wifi: false)
    player.simulateStreamFailure()
    try await waitFor("Stream interrupted") { !player.playing && player.buffering }
    player.networkChanged(connected: true, wifi: false)
    try await waitFor("Reconnect at saved position") {
      player.index == 1 && player.playing && (7...11).contains(player.position)
    }
    player.simulateStreamFailure()
    try await waitFor("Lower quality at saved position") {
      player.playing && player.index == 1 && player.sourceLabel.contains("64") && (7...12).contains(player.position)
    }
    player.simulateStreamFailure()
    for _ in 0..<100 where !player.busy { await Task.yield() }
    precondition(player.busy)
    player.networkChanged(connected: false, wifi: false)
    player.networkChanged(connected: true, wifi: true)
    try await waitFor("Reconnect during cancelled refresh") {
      !player.busy && !player.session.waitingForServer && player.playing && player.index == 1
    }
    player.simulateStreamFailure()
    await Task.yield()
    player.transition = .gapless
    player.play(tracks)
    try await waitFor("Track change cancels stale recovery") {
      !player.busy && player.playing && player.starts.first?.title == song.title
    }
    precondition(!player.offline && !player.session.waitingForServer && player.error == nil)
    #if EQ_TEST
      player.adjustEQ(EQPreset.bass.bands, active: true)
      try await waitFor("EQ on active Opus stream") { player.filtering && player.playing }
      precondition(player.equalizer.preset == .bass)
    #endif
    player.toggle()
    try await waitFor("Pause before seek") { !player.playing }
    player.networkChanged(connected: false, wifi: false)
    player.networkChanged(connected: true, wifi: false)
    for target in [16.0, 3.25, 18.5, 6.75] {
      player.seek(target)
      precondition(player.position == target)
    }
    for _ in 0..<20 {
      try await Task.sleep(for: .milliseconds(50))
      precondition(abs(player.position - 6.75) < 0.1)
    }
    precondition(!player.playing)
    player.toggle()
    try await waitFor("Resume after rapid seeks") {
      player.playing && player.position > 7 && player.position < 9
    }
    let healthy = player.streamPlayer.currentItem!
    player.networkChanged(connected: true, wifi: true)
    try await Task.sleep(for: .milliseconds(1200))
    precondition(player.streamPlayer.currentItem === healthy && player.playing)
    player.streamPlayer.pause()
    player.networkChanged(connected: true, wifi: false)
    try await waitFor("Stalled stream resumes on direct network handover") {
      player.playing && player.streamPlayer.currentItem !== healthy && player.position >= 7
    }
    player.reorder(IndexSet(integer: 0), to: 3)
    precondition(player.index == 2 && player.current?.id == song.id)
    player.reorder(IndexSet(integer: 2), to: 0)
    player.discard(IndexSet(integer: 2))
    precondition(player.index == 0 && player.queue.count == 2)
    player.seek(23)
    try await waitFor("Gapless") { player.index == 1 && player.playing }
    #if EQ_TEST
      try await waitFor("EQ on gapless transition") { player.filtering && player.playing }
    #endif
    player.loop = .one
    player.sleep(end: true)
    player.seek(23)
    try await waitFor("Sleep overrides repeat") { !player.sleepAtEnd && !player.playing }
    player.loop = .all
    player.transition = .fade
    player.select(1)
    try await waitFor("Restart") { player.playing }
    player.seek(20.1)
    try await waitFor("Crossfade starts before end") {
      player.index == 0 && player.playing && player.position > 0
    }
    #if EQ_TEST
      try await waitFor("EQ after crossfade") { player.filtering && player.playing }
      player.adjustEQ(EQPreset.flat.bands, active: false)
    #endif
    player.toggle()
    player.seek(12)
    let copy = Player()
    copy.loadFixture(try API(address: api.address, token: api.token), library: library)
    precondition(
      !copy.playing && copy.current?.id == song.id && copy.loop == .all && copy.position == 12)
    let forward = await copy.execute(.next)
    precondition(copy.index == 1 && forward.title == other.title)
    let backward = await copy.execute(.previous)
    precondition(copy.index == 0 && backward.title == song.title)
    precondition(RemoteSnapshot.decode(backward.packet) == backward)
    precondition(RemoteSnapshot.decode(["state": Data()]) == nil)
    let missing = await copy.execute(.downloads)
    precondition(missing.notice != nil)
    let wave = await copy.execute(.wave)
    precondition(copy.wave == .mix && !wave.title.isEmpty)
    player.logout()
    copy.logout()
    let locked = await copy.execute(.favorites)
    precondition(locked.notice != nil && copy.current == nil)
    print("Remote playback and watch snapshot OK")
    try await recommendations(api, library: try await api.library())
    try await recovery(
      api, password: password, library: library, base: folder.appending(path: "restart"))
    print("SideB Swift API, Wave, offline and transport OK")
  }

  #if OPUS_TEST
    @MainActor private final class DelayedTorrent: TorrentSource {
      var playbackHash: String?
      var start: ((OpusFeed, URL, GuestHit.Variant) -> Void)?
      var result: CheckedContinuation<URL, Error>?
      var importedURL: URL?

      func file(_ track: Track, rate: Int?, adaptive: Bool, automatic: Bool,
        start: ((OpusFeed, URL, GuestHit.Variant) -> Void)?) async throws -> (url: URL, rate: Int?, cached: Bool)
      {
        self.start = start
        let file = try await withCheckedThrowingContinuation { result = $0 }
        return (file, rate, false)
      }
      func imported(_ url: URL) { importedURL = url }
    }

    @MainActor static func torrentTransition(track: Track, file: URL) async throws {
      let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
      defer { try? FileManager.default.removeItem(at: folder) }
      let api = API.guest()
      let store = try await Offline.open(server: api.root, base: folder)
      let state = DownloadContext(api: api, saved: store, profile: store.journal.localProfile, adaptiveRate: 160,
        protectedIDs: [], wifi: true, cellularAhead: false)
      let opus = OpusPlayback()
      let source = DelayedTorrent()
      var song = track
      song.artworkHash = String(repeating: "a", count: 64)
      let variant = GuestHit.Variant(hash: song.artworkHash!, format: "opus", index: 0,
        rate: 160, bytes: 1024, original: false, parents: nil)
      opus.fetch(song, from: source, state: state, protect: { [] }) { _ in
        fatalError("Event from the previous torrent reached the next track")
      }
      let previous = opus.transfer!
      while source.result == nil { await Task.yield() }
      let oldStart = source.start!
      let oldResult = source.result!
      source.result = nil
      let timing = OpusFeed.Timing(received: 1, waitMS: 20, peerMS: 10)
      let decoder = opus.open(timing: timing) { _, event in
        guard case .advanced = event else { fatalError("Stale decoder event") }
      }
      let oldEvent = decoder.event!
      oldEvent(.advanced)
      precondition(opus.transfer == nil && source.playbackHash == nil && opus.timing == nil)
      precondition(previous.isCancelled && opus.stream === decoder)
      opus.stop()

      // Repeat the same ID so checking only the current track cannot pass this test.
      var verified = false
      opus.fetch(song, from: source, state: state, protect: { [] }) { event in
        guard case .verified(let url, let duration, let rate, _) = event else { fatalError("Unexpected event") }
        precondition(url == store.file(song) && duration > 0 && rate == 160)
        verified = true
      }
      let next = opus.transfer!
      while source.result == nil { await Task.yield() }
      oldStart(OpusFeed(), file, variant)
      oldEvent(.failed)
      oldResult.resume(throwing: URLError(.networkConnectionLost))
      await previous.value
      precondition(opus.transfer != nil && source.playbackHash == song.artworkHash)
      source.result?.resume(returning: file)
      await next.value
      precondition(verified && source.importedURL == file && opus.transfer == nil && source.playbackHash == nil)
      print("Gapless torrent cleanup, stale callbacks, repeated track and verified cache OK")
    }

    @MainActor static func opusTransitions(_ library: Library, store: Offline) async throws {
      let format = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 2)!
      func samples(_ count: Int, channel: Int) -> AVAudioPCMBuffer {
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(count))!
        buffer.frameLength = buffer.frameCapacity
        for c in 0..<2 {
          for i in 0..<count { buffer.floatChannelData![c][i] = c == channel ? 0.5 : 0 }
        }
        return buffer
      }
      let head = [samples(5, channel: 1), samples(4, channel: 1)]
      OpusStream.mix(tail: [samples(3, channel: 0), samples(6, channel: 0)], head: head, frames: 9)
      var previous: Float = -1
      for buffer in head {
        let pcm = buffer.floatChannelData!
        for i in 0..<Int(buffer.frameLength) {
          let x = pcm[0][i], y = pcm[1][i]
          precondition(y > previous && abs(x*x + y*y - 0.25) < 0.00001)
          previous = y
        }
      }
      precondition(head[0].floatChannelData![1][0] == 0 && abs(previous - 0.5) < 0.00001)
      let deck = Player()
      deck.loadFixture(try API(address: "http://127.0.0.1:1"), library: library, store: store)
      deck.useDownloads()
      deck.networkChanged(connected: false, wifi: false)
      let songs = store.tracks
      try await torrentTransition(track: songs[0], file: store.file(songs[0])!)
      deck.transition = .gapless
      deck.play(songs, seconds: 23)
      for _ in 0..<30 where !deck.opusPrepared { try await Task.sleep(for: .milliseconds(50)) }
      precondition(deck.opusPrepared)
      deck.discard(IndexSet(integer: 1))
      for _ in 0..<100 where deck.index == 0 { try await Task.sleep(for: .milliseconds(50)) }
      precondition(deck.current?.id == songs[2].id && deck.starts.first?.prepared == true)
      precondition(deck.opusQueued && deck.opusOverlap == 0)
      print("Offline Opus gapless after queue edit OK")
      deck.transition = .fade
      deck.play(songs, seconds: 18)
      for _ in 0..<100 where deck.index == 0 { try await Task.sleep(for: .milliseconds(50)) }
      precondition(deck.index == 1 && deck.opusQueued && deck.starts.first?.prepared == true)
      precondition((226000...240000).contains(deck.opusOverlap ?? -1))
      deck.sleep(end: true)
      deck.seek(24)
      for _ in 0..<70 where deck.playing { try await Task.sleep(for: .milliseconds(50)) }
      precondition(!deck.playing && deck.index == 1 && !deck.opusPrepared)
      print("Offline Opus equal-power crossfade and sleep timer OK")
      deck.play(songs)
      let key = "playback." + deck.api!.root.absoluteString
      let initial = UserDefaults.standard.data(forKey: key)!
      let original = try JSONDecoder().decode(Bookmark.self, from: initial)
      for _ in 0..<90 where deck.position < 5 { try await Task.sleep(for: .milliseconds(100)) }
      precondition(deck.position >= 5 && UserDefaults.standard.data(forKey: key) == initial)
      let progress = Bookmark.load(key)!
      precondition(progress.seconds >= 5 && progress.ids == original.ids)
      deck.seek(1)
      Bookmark.savePosition(9, id: original.progressID!, key: key)
      precondition(Bookmark.load(key)?.seconds == 1)
      print("Playback position restored without rewriting the queue, stale progress after seek ignored OK")
      for i in 0..<24 {
        let index = (i + 1) % songs.count
        deck.select(index)
        deck.seek(19)
        deck.seek(1)
        deck.interrupt()
        deck.networkChanged(connected: i % 3 != 0, wifi: i % 2 == 0)
        deck.setPlaying(false)
        deck.endInterruption(resume: true)
        deck.seek(6)
        try await Task.sleep(for: .milliseconds(10))
        precondition(deck.offline && !deck.playing && !deck.buffering && deck.error == nil)
        precondition(deck.current?.id == songs[index].id && deck.position == 6)
      }
      deck.setPlaying(true)
      for _ in 0..<100 where deck.position <= 6 { try await Task.sleep(for: .milliseconds(30)) }
      precondition(deck.playing && deck.position > 6 && deck.position < 8)
      deck.interrupt()
      deck.endInterruption(resume: true)
      for _ in 0..<100 where deck.position < 6.5 { try await Task.sleep(for: .milliseconds(30)) }
      precondition(deck.playing && deck.position >= 6.5)
      deck.move(1)
      deck.logout()
      precondition(Bookmark.load(key) == nil && UserDefaults.standard.object(forKey: "elapsed." + key) == nil)
      try await Task.sleep(for: .milliseconds(100))
      precondition(deck.current == nil && !deck.playing && !deck.buffering && deck.error == nil)
      print("24 Opus track changes, 72 seeks, interrupts, route pauses, network changes and logout OK")
    }
  #endif

  static func trackLibrary(_ song: Track, profile: Profile) throws {
    var duplicate = song
    duplicate.duration += 10
    let partial = TrackLibrary([song, duplicate])
    let mark = Bookmark(ids: ["missing", song.id, song.id], index: 2, seconds: 0, loop: .off)
    let restored = mark.resolve(partial)
    precondition(restored?.0.map(\.duration) == [song.duration, song.duration] && restored?.1 == 1)
    precondition(mark.resolve(TrackLibrary()) == nil)
    let list = Playlist(id: 1, name: "Repeat", content: .init(items: [.init(song), .init(song)]))
    precondition(list.resolve(in: partial, profile: profile).map(\.duration) == [song.duration, song.duration])
    func recording(_ id: String) throws -> Track {
      try JSONDecoder().decode(Track.self, from: Data("""
        {"id":"\(id)","recording":"recording","title":"Red","artist":"Fox","album":"","duration":10,"format":"mp3"}
        """.utf8))
    }
    let old = try recording("old")
    let copy = try recording("copy")
    let changed = TrackLibrary([copy])
    let previous = Playlist(id: 2, name: "Moved", content: .init(items: [.init(old)]))
    precondition(previous.resolve(in: changed, profile: profile).first?.id == copy.id)
    precondition(changed.matching("Fox - Red", guest: true).count == 1)
    precondition(changed.matching("Fox - Red", guest: false).isEmpty)
    print("Catalog duplicate IDs, queue offsets, playlist fallback and guest search OK")
  }

  @MainActor static func mixes(_ api: API, library: Library, song: Track, base: URL) async throws {
    let tracks = library.tracks
    let files = TrackLibrary(tracks)
    let mixes = MixLibrary()
    let cache = base.appending(path: "mix-index.json")
    try FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
    try JSONEncoder().encode(SoundIndex(ids: [song.id], rankings: [:])).write(to: cache)
    mixes.loadIndex(from: api, file: cache, online: { false }) { fatalError("Cancelled index completed") }
    mixes.reset()
    var loaded = false
    mixes.loadIndex(from: api, file: cache, online: { false }) { loaded = true }
    for _ in 0..<100 where mixes.indexLoading { try await Task.sleep(for: .milliseconds(10)) }
    precondition(loaded && mixes.indexCached && mixes.sound?.ids == [song.id])
    mixes.reset()
    precondition(!mixes.indexCached && mixes.sound == nil)
    var profile = library.profile
    let date = ISO8601DateFormatter().date(from: "2026-12-23T12:00:00Z")!
    profile.taste[song.key] = Taste(
      liked: true, plays: 3,
      lastHeard: date.addingTimeInterval(-9 * 86400).timeIntervalSince1970 * 1000)
    var book = MixBook()
    book.update(TrackLibrary(tracks + [song]), profile: profile, sound: nil, date: date, discovery: nil)
    precondition(book.editions.count == 7 && !book.due(at: date))
    precondition(book.resolve(.daily, files: files, profile: profile).count == 3)
    precondition(book.resolve(.forgotten, files: files, profile: profile).map(\.id) == [song.id])
    let unseen = book.resolve(.discoveries, files: files, profile: profile).map(\.id)
    precondition(unseen.count == 2 && !unseen.contains(song.id))
    let tomorrow = date.addingTimeInterval(86400)
    precondition(book.due(at: tomorrow))
    book.update(files, profile: profile, sound: nil, date: tomorrow, discovery: nil)
    precondition(book.resolve(.discoveries, files: files, profile: profile).map(\.id) == unseen)
    precondition(book.editions[.daily]?.period == Mix.daily.period(tomorrow))
    precondition(
      book.editions[.discoveries]?.period
        != Mix.discoveries.period(date.addingTimeInterval(7 * 86400)))
    precondition(
      book.downloads([.daily, .focus, .road], files: files, profile: profile).count == 3)
    profile.taste[song.key]?.hidden = true
    precondition(
      !book.resolve(.daily, files: files, profile: profile).contains { $0.id == song.id })
    let store = try await Offline.open(server: api.root, base: base)
    try await store.save(song, api: api, taste: nil)
    let player = Player()
    player.loadFixture(
      try API(address: api.address, token: api.token), library: library, store: store, wifi: true)
    player.setMix(.daily, enabled: true)
    player.setMix(.focus, enabled: true)
    for _ in 0..<160 where store.entries.count < 3 { try await Task.sleep(for: .milliseconds(50)) }
    precondition(store.entries.count == 3 && store.cachedBytes > 0 && !store.isCached(song))
    let cached = tracks.first { $0.id != song.id }!
    precondition(store.file(cached)?.pathExtension == "opus")
    try await LocalOpus.validate(store.file(cached)!)
    let reopened = try await Offline.open(server: api.root, base: base)
    precondition(reopened.preferences.mixes == [.daily, .focus])
    precondition(
      reopened.mixBook.resolve(.daily, files: files, profile: library.profile).map(\.id)
        == player.mixTracks(.daily).map(\.id))
    player.useDownloads()
    precondition(player.mixTracks(.daily).count == 3)
    player.configure { $0.limitMB = 0 }
    precondition(store.entries.count == 1 && store.file(song) != nil)
    player.logout()
    precondition(!player.mixes.building && !player.mixes.indexLoading && player.mixes.sound == nil)
    print("Daily/weekly mixes, hidden tracks, shared cache, offline, pin and restart OK")
  }

  @MainActor static func recovery(_ api: API, password: String, library: Library, base: URL)
    async throws
  {
    weak var retired: PlayerNetwork?
    do {
      let pending = PlayerNetwork()
      retired = pending
      pending.retryLater { fatalError("Retry after teardown") }
      pending.checkStall { fatalError("Stall check after teardown") }
    }
    await Task.yield()
    precondition(retired == nil, "Timers retained PlayerNetwork")
    let network = PlayerNetwork()
    let session = PlayerSession()
    session.attach(api)
    var refreshes = 0
    var interruptions = 0
    for _ in 0..<2 {
      network.refreshStream(api, session: session) {
        refreshes += 1
        session.waitingForServer = true
      } resolve: { resolution in
        guard case .interrupted = resolution else { fatalError("Retry while waiting for server") }
        interruptions += 1
      }
    }
    for _ in 0..<50 where network.refreshing { try await Task.sleep(for: .milliseconds(10)) }
    precondition(refreshes == 1 && interruptions == 1 && !network.refreshing)
    network.refreshStream(api, session: session) { refreshes += 1 } resolve: { _ in
      fatalError("Stale recovery after disconnect")
    }
    network.update(connected: false, wifi: false)
    await Task.yield()
    precondition(!network.refreshing && refreshes == 1)
    print("Single recovery per stream and cancellation on disconnect OK")
    let client = try API(address: api.address, token: "expired")
    var renewals = 0
    client.renewalPassword = {
      renewals += 1
      return password
    }
    let fresh = try await client.library()
    precondition(renewals == 1 && fresh.tracks.count == library.tracks.count)
    let store = try await Offline.open(server: client.root, base: base)
    try store.prepareTransfers()
    // Manifest from 0.9.8 with no directOpus field, restored after upgrade.
    let job = Transfers.Job(key: UUID(), track: fresh.tracks[0], wifi: false, created: Date(), rate: 160)
    let manifest = store.transfersURL.appending(path: job.key.uuidString + ".json")
    try JSONEncoder().encode(job).write(to: manifest)
    let transfers = Transfers()
    let downloads = PlayerDownloads(trace: false)
    var completions = 0
    downloads.onManualEnd = { completions += 1 }
    downloads.attach(transfers, api: client, store: store) {}
    precondition(downloads.pending == [job.track.id])
    transfers.add([fresh.tracks[2]], wifi: true)
    transfers.cancel(wifi: true)
    for _ in 0..<200 where completions == 0 { try await Task.sleep(for: .milliseconds(50)) }
    precondition(completions == 1 && downloads.pending.isEmpty && downloads.problem == nil)
    precondition(!FileManager.default.fileExists(atPath: manifest.path))
    var prefs = store.preferences
    prefs.downloadMode = .compact
    try store.configure(prefs)
    let compact = fresh.tracks[1]
    transfers.add([compact], wifi: true)
    precondition(downloads.favoritePending == [compact.id])
    let context = DownloadContext(api: client, saved: store, profile: fresh.profile, adaptiveRate: 160,
      protectedIDs: [], wifi: true, cellularAhead: false)
    downloads.download([job.track, compact, compact], state: context) { fatalError("Expired") }
    transfers.cancel(wifi: true)
    precondition(downloads.pending == [compact.id] && downloads.favoritePending.isEmpty)
    let files = try FileManager.default.contentsOfDirectory(at: store.transfersURL, includingPropertiesForKeys: nil)
    let jobs = try files.filter { $0.pathExtension == "json" }.map {
      try JSONDecoder().decode(Transfers.Job.self, from: Data(contentsOf: $0))
    }
    precondition(jobs.count == 1 && jobs[0].track.id == compact.id && !jobs[0].wifi)
    for _ in 0..<200 where completions < 2 { try await Task.sleep(for: .milliseconds(50)) }
    precondition(completions == 2 && downloads.pending.isEmpty && downloads.problem == nil && store.entries.count == 2)
    downloads.reset()
    print("Manual priority, persisted Wi-Fi promotion, deduplication and prefetch resumption OK")
    precondition(store.entries[compact.id]?.opusRate == 64)
    precondition(store.file(job.track)?.pathExtension == "m4a")
    precondition(store.file(compact)?.pathExtension == "opus")
    let original = fresh.tracks[2]
    prefs.downloadMode = .original
    try store.configure(prefs)
    try await store.save(original, api: client, taste: nil)
    precondition(store.file(original)?.pathExtension == original.format.lowercased())
    let mixed = try await Offline.open(server: client.root, base: base)
    let offline = Player()
    offline.loadFixture(try API(address: "http://127.0.0.1:1"), library: fresh, store: mixed)
    offline.useDownloads()
    offline.networkChanged(connected: false, wifi: false)
    offline.play([compact, job.track])
    for _ in 0..<80 where offline.position < 0.2 { try await Task.sleep(for: .milliseconds(50)) }
    precondition(offline.playing && offline.sourceLabel.contains("Ogg Opus") && offline.position > 0)
    offline.interrupt()
    precondition(!offline.playing && !offline.buffering)
    precondition(offline.perform(.pause) == .success)
    offline.endInterruption(resume: true)
    precondition(!offline.playing)
    precondition(offline.perform(.seek(5)) == .success)
    precondition(offline.perform(.seek(18)) == .success)
    try await Task.sleep(for: .milliseconds(200))
    precondition(!offline.playing && offline.position == 18)
    precondition(offline.perform(.toggle) == .success)
    for _ in 0..<80 where offline.position <= 18.2 { try await Task.sleep(for: .milliseconds(50)) }
    precondition(offline.playing && (18.2...21).contains(offline.position))
    offline.interrupt()
    offline.endInterruption(resume: true)
    for _ in 0..<80 where !offline.playing { try await Task.sleep(for: .milliseconds(50)) }
    precondition(offline.playing && offline.perform(.next) == .success)
    for _ in 0..<80 where offline.position < 0.2 { try await Task.sleep(for: .milliseconds(50)) }
    precondition(offline.playing && offline.current?.id == job.track.id &&
      offline.sourceLabel.contains("Офлайн") && !offline.sourceLabel.contains("Ogg"))
    offline.logout()
    print("Ogg Opus, offline seek, original format and restored M4A playback OK")
    let waveform = try await Offline.localWaveform(store.file(compact)!)
    precondition(
      waveform.count == 384 && waveform.allSatisfy { $0 == 0 },
      "count \(waveform.count), peak \(waveform.max() ?? 0)")
    transfers.detach()
    let stale = try API(address: api.address, token: "expired")
    let player = Player()
    let mark = Bookmark(ids: fresh.tracks.map(\.id), index: 1, seconds: 0, loop: .off)
    UserDefaults.standard.set(
      try JSONEncoder().encode(mark), forKey: "playback." + stale.root.absoluteString)
    player.loadFixture(stale, library: fresh, store: store)
    await player.refresh()
    precondition(player.needsLogin && player.offline && player.queue.map(\.id) == mark.ids)
    player.logout()
    print(
      "Session renewal, queue retention, persisted transfers, deduplication and cancellation OK")
  }

  @MainActor static func cacheRecovery(_ api: API, library: Library, song: Track, original: URL, base: URL)
    async throws
  {
    let store = try await Offline.open(server: api.root, base: base)
    let other = Task { @MainActor in try await Offline.open(server: api.root, base: base) }
    try await store.save(song, api: api, taste: nil, cache: true)
    let second = try await other.value
    precondition(second.isCached(song))
    let size = store.entries[song.id]!.bytes
    precondition(store.cachedBytes == store.bytes && store.bytes > size)
    try await second.save(song, api: api, taste: nil, staged: original)
    try store.evict(to: 0)
    precondition(!second.isCached(song) && store.cachedBytes == 0 && second.bytes == store.bytes && store.bytes > 0)
    try FileManager.default.removeItem(at: second.coverFile(song)!)
    let withoutCover = try await Offline.open(server: api.root, base: base)
    precondition(withoutCover.coverFile(song) == nil && withoutCover.bytes == size && withoutCover.cachedBytes == 0)
    await withoutCover.fillCover(song, api: api, wifiOnly: false)
    precondition(withoutCover.bytes == store.bytes)
    try FileManager.default.removeItem(at: withoutCover.file(song)!)
    let damaged = try await Offline.open(server: api.root, base: base)
    precondition(damaged.entries.isEmpty && damaged.bytes == 0)
    try await damaged.save(song, api: api, taste: nil, cache: true, staged: original)
    let restored = try await Offline.open(server: api.root, base: base)
    precondition(restored.file(song) != nil && restored.bytes == size && restored.cachedBytes == 0)

    let guest = API.guest()
    let old = try await Offline.open(server: guest.root, base: base)
    try await old.save(song, api: guest, taste: nil, staged: original)
    try Offline.resetGuest(base: base)
    let fresh = try await Offline.open(server: guest.root, base: base)
    try await fresh.save(song, api: guest, taste: nil, staged: original)
    do {
      try old.remove(song)
      fatalError("Old guest removed a new download")
    } catch is CancellationError {}
    let configure = Task { @MainActor in
      var prefs = fresh.preferences
      prefs.limitMB = 128
      try fresh.configure(prefs)
    }
    let afterReset = try await Offline.open(server: guest.root, base: base)
    try await configure.value
    precondition(afterReset.bytes == size && afterReset.preferences.limitMB == 128)
    print("Async open, cancelled scan, reset and overlapping preferences write OK")
    weak var released: Offline?
    do {
      let temporary = try await Offline.open(server: guest.root, base: base)
      released = temporary
      precondition(temporary.bytes == size)
    }
    precondition(released == nil)
    print("Concurrent store, cover accounting, missing audio repair, pin and guest reset OK")

    let tracks = library.tracks.filter { $0.id != song.id }
    for track in tracks { try await restored.save(track, api: api, taste: nil, cache: true, staged: original) }
    let deck = Player()
    let client = try API(address: "http://127.0.0.1:19876")
    deck.loadFixture(client, library: library, store: restored)
    deck.useDownloads()
    deck.play([tracks[1], song, tracks[0], tracks[1], song], at: 1)
    deck.setPlaying(false)
    deck.discardUnusedMetadata()
    precondition(deck.queue.count == 5 && deck.index == 1 && restored.entries.count == 3)
    deck.clearCache()
    precondition(deck.queue.map(\.id) == [song.id, tracks[0].id, song.id] && deck.index == 0)
    precondition(restored.cachedBytes == size && restored.bytes == size * 2 && deck.songs.count == 2)
    deck.play([tracks[0], song, tracks[0]], at: 1)
    deck.setPlaying(false)
    deck.loop = .one
    deck.configure { $0.limitMB = 0 }
    precondition(deck.queue.map(\.id) == [song.id] && deck.index == 0 && !deck.playing)
    precondition(restored.cachedBytes == 0 && restored.bytes == size && deck.songs.count == 1)
    deck.logout()
    print("Offline queue, duplicate tracks, current and next protection and zero budget OK")
  }

  @MainActor static func smartOffline(_ api: API, library: Library, base: URL, song: Track)
    async throws
  {
    let store = try await Offline.open(server: api.root, base: base)
    let folder = base.appending(path: "late-history")
    let journal = try await Offline.open(server: api.root, base: folder).journal
    var p = Profile(taste: [:], dates: true)
    var old = API.Action("heard", track: song, dates: true)
    old.at = 1
    try journal.append(old, profile: &p)
    var freshEvent = API.Action("heard", track: song, dates: true)
    freshEvent.at = 3
    try await journal.flushBatch { batch in
      precondition(batch.count == 1 && batch[0].at == 1)
      p = try journal.merge(Profile(taste: [:], dates: true, albums: ["favorite"], datesClearedAt: 2))
      precondition(p.taste[song.key]?.lastHeard == nil && journal.history(before: nil, since: 0).isEmpty)
      try journal.append(freshEvent, profile: &p)
    }
    let recovered = try await Offline.open(server: api.root, base: folder).journal
    precondition(recovered.unsent == 1 && recovered.localProfile.albums == ["favorite"])
    precondition(recovered.history(before: nil, since: 0).map(\.at) == [3])
    try await recovered.flushBatch { batch in
      precondition(batch.count == 1 && batch[0].id == freshEvent.id)
    }
    precondition(recovered.unsent == 0 && recovered.history(before: nil, since: 0).map(\.at) == [3])
    print("History cleared during batch delivery, pending event retained after restart OK")
    p = try store.journal.merge(library.profile)
    let flac = library.tracks.first { $0.format == "flac" }!
    let m4a = library.tracks.first { $0.format == "m4a" }!
    let planned = DownloadPlan(upcoming: [song, flac, song], favorites: [flac, m4a],
      mixes: [m4a], compact: false, pending: [], saved: store, isLiked: { _ in false })
    precondition(planned.batch.map(\.id) == [song.id, flac.id, m4a.id])
    precondition(planned.protectedIDs(for: flac, ahead: true, playing: []) == [song.id])
    precondition(planned.protectedIDs(for: m4a, ahead: false, playing: []) == [song.id, flac.id, m4a.id])
    let compact = DownloadPlan(upcoming: [song, flac], favorites: [m4a], mixes: [m4a],
      compact: true, pending: [song.id], saved: store, isLiked: { _ in false })
    precondition(compact.batch.map(\.id) == [flac.id])
    let downloads = AutomaticDownloads(trace: false)
    downloads.start(compact, warm: [], current: { fatalError("Replaced download ran") },
      didSave: { _ in fatalError("Replaced download saved") })
    let replaced = downloads.task
    var wifi = true
    downloads.start(compact, warm: []) {
      defer { wifi = false }
      return DownloadContext(api: api, saved: store, profile: p, adaptiveRate: 160,
        protectedIDs: [], wifi: wifi, cellularAhead: false)
    } didSave: { _ in fatalError("Saved after Wi-Fi loss") }
    await replaced?.value
    await downloads.task?.value
    precondition(!wifi && store.file(flac) == nil && downloads.track == nil && downloads.problem == nil)
    print("Automatic download replacement and Wi-Fi loss OK")
    try await store.save(song, api: api, taste: nil, cache: true, wifiOnly: true)
    let url = store.file(song)
    let localDownloads = PlayerDownloads(trace: false)
    var completed = 0
    localDownloads.onManualEnd = { completed += 1 }
    let context = DownloadContext(api: api, saved: store, profile: p, adaptiveRate: 160,
      protectedIDs: [], wifi: true, cellularAhead: false)
    localDownloads.download([flac, flac], state: context) { fatalError("Expired") }
    precondition(localDownloads.pending == [flac.id])
    localDownloads.cancelManual()
    localDownloads.download([song, song], state: context) { fatalError("Expired") }
    for _ in 0..<50 where !localDownloads.pending.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
    precondition(completed == 2 && localDownloads.pending.isEmpty && localDownloads.problem == nil && store.file(flac) == nil)
    print("Manual cancellation, replacement and cache pin OK")
    precondition(store.cachedBytes == 0 && store.file(song) == url)
    let concurrent = try await Offline.open(server: api.root, base: base.appending(path: "cache-race"))
    async let background: Void = concurrent.save(song, api: api, taste: nil, cache: true, staged: url)
    async let manual: Void = concurrent.save(song, api: api, taste: nil, staged: url)
    _ = try await (background, manual)
    precondition(concurrent.file(song) != nil && !concurrent.isCached(song))
    for t in [flac, m4a] { try await store.save(t, api: api, taste: nil, cache: true) }
    let originalPrefs = store.preferences
    var small = originalPrefs
    small.limitMB = 1
    try store.configure(small)
    let refused = try store.makeRoom(for: small.limit, protect: [flac.id])
    precondition(!refused && store.file(m4a) != nil && store.file(flac) != nil)
    var distant = m4a
    // A silent Opus fixture can compress to only a few kilobytes.
    distant.duration = Double(small.limit) / (160 * 125)
    precondition(store.fitsCache(distant, rate: 160, protect: [song.id]))
    precondition(!store.fitsCache(distant, rate: 160, protect: [song.id, flac.id]))
    try store.configure(originalPrefs)
    store.touch(flac)
    try store.evict(to: store.entries[flac.id]!.size)
    precondition(store.hasFile(song) && !store.hasFile(m4a) && store.hasFile(flac))
    precondition(store.file(song) != nil && store.file(m4a) == nil && store.file(flac) != nil)
    try store.evict(to: 0, protect: [flac.id])
    precondition(store.file(flac) != nil)
    try store.evict(to: 0)
    precondition(store.entries.count == 1 && store.file(song) != nil)
    let action = API.Action("finish", track: song, dates: true, seconds: 24)
    try store.journal.append(action, profile: &p)
    try store.journal.append(.init("like", track: song, dates: false, like: false), profile: &p)
    try await api.send([action])
    let reopened = try await Offline.open(server: api.root, base: base)
    precondition(reopened.journal.unsent == 2 && reopened.journal.localProfile.taste[song.key]?.liked == false)
    do {
      try await reopened.journal.flushBatch(
        API(address: api.root.deletingLastPathComponent().absoluteString).send)
      fatalError("accepted unauthenticated sync")
    } catch APIError.expired {}
    precondition(reopened.journal.unsent == 2)
    try await reopened.journal.flushBatch(api.send)
    let fresh = try await api.library()
    precondition(
      fresh.profile.taste[song.key]?.plays == 2 && fresh.profile.taste[song.key]?.liked == false)
    let sent = try await Offline.open(server: api.root, base: base)
    precondition(sent.journal.unsent == 0)
    let hidden = API.Action("heard", track: m4a, dates: false)
    precondition(hidden.at == nil && hidden.item == nil)
    try reopened.journal.append(.init("heard", track: m4a, dates: true), profile: &p)
    _ = try reopened.journal.merge(Profile(taste: [:], dates: false))
    try await reopened.journal.flushBatch(api.send)
    let events = try await api.history()
    precondition(!events.contains { $0.track == m4a.key })
    let player = Player()
    player.loadFixture(
      try API(address: api.address, token: api.token), library: fresh, store: reopened, wifi: true)
    player.networkChanged(connected: false, wifi: false)
    precondition(player.offline && player.session.canReconnect)
    player.networkChanged(connected: true, wifi: true)
    player.useDownloads()
    await Task.yield()
    precondition(player.offline && !player.session.canReconnect)

    let goOffline = Task { @MainActor in
      precondition(player.busy)
      player.useDownloads()
    }
    await player.refresh()
    await goOffline.value
    precondition(player.offline && !player.session.canReconnect)
    print("Manual offline survives queued and in-flight reconnects OK")
    await player.like(song)
    precondition(player.isLiked(song) && reopened.journal.unsent == 1)
    await player.refresh()
    for _ in 0..<100 where reopened.journal.unsent > 0 { try await Task.sleep(for: .milliseconds(50)) }
    let synced = try await api.library()
    precondition(reopened.journal.unsent == 0 && synced.profile.taste[song.key]?.liked == true)
    player.play([song, m4a, flac])
    for _ in 0..<150 where reopened.entries.count < 3 {
      try await Task.sleep(for: .milliseconds(50))
    }
    precondition(reopened.isCached(m4a) && reopened.isCached(flac))
    player.configure { $0.autoFavorites = true }
    await player.like(m4a)
    for _ in 0..<100 where reopened.isCached(m4a) { try await Task.sleep(for: .milliseconds(50)) }
    precondition(!reopened.isCached(m4a) && reopened.file(m4a) != nil)
    player.remove(m4a)
    precondition(reopened.preferences.excluded.contains(m4a.id) && reopened.file(m4a) == nil)
    player.logout()
    let mobile = Player()
    mobile.loadFixture(
      try API(address: api.address, token: api.token), library: synced, store: reopened)
    mobile.configure { $0.compactMobile = true }
    precondition(
      reopened.preferences.mode == .compact && reopened.preferences.mode.rate(adaptive: 160) == 64)
    mobile.logout()
    let final = try await Offline.open(server: api.root, base: base)
    precondition(final.preferences.compactMobile && final.preferences.autoFavorites)
    var state = try final.journal.merge(synced.profile)
    for _ in 0..<55 { try final.journal.append(.init("start", track: song, dates: false), profile: &state) }
    let count = final.journal.unsent
    try await final.journal.flushBatch(api.send)
    precondition(final.journal.unsent == count - 50)
    try await final.journal.flushBatch(api.send)
    precondition(final.journal.unsent == 0)
    print("LRU, pin, restart, duplicate, privacy, reconnect, prefetch and mobile OK")
  }

  static func recommendations(_ api: API, library: Library) async throws {
    let tracks = library.tracks
    let seed = tracks[0]
    let sound = SoundIndex(
      ids: tracks.map(\.id), rankings: ["CLAP Music": [[1, 2, -1, 50, 1]], "DSP": [[2, 1]]])
    let neighbors = sound.neighbours(seed.id, "CLAP Music")
    precondition(neighbors.count == 2 && neighbors[tracks[1].id] == 1)
    precondition(sound.neighbours("missing", "DSP").isEmpty)
    var profile = library.profile
    let batch = Wave.mix.picks(tracks, profile: profile, recent: [seed], sound: sound)
    let selected = batch.first { $0.id == tracks[1].id }!
    let reason = selected.recommendation!
    precondition(
      !reason.reason.isEmpty && reason.context.count == 7 && reason.context[0] == 1
        && reason.context[6] == 1)
    let actions = [
      API.Action("like", track: selected, dates: false, like: true),
      API.Action("skip", track: selected, dates: false),
      API.Action("finish", track: selected, dates: false),
    ]
    let priorCount = profile.model?.count ?? 0
    precondition(actions[1].context == nil)
    for event in actions { event.apply(to: &profile) }
    precondition(profile.model?.count == priorCount + 2)
    try await api.send(actions)
    try await api.send(actions)
    let after = try await api.library().profile
    let expected = profile.model!
    let actual = after.model!
    precondition(zip(actual.weights, expected.weights).allSatisfy { abs($0 - $1) < 1e-10 })
    precondition(
      zip(actual.inverse.flatMap { $0 }, expected.inverse.flatMap { $0 }).allSatisfy {
        abs($0 - $1) < 1e-10
      })
    let samples = try (0..<8).map { i in
      try JSONDecoder().decode(
        Track.self,
        from: JSONSerialization.data(withJSONObject: [
          "id": String(i), "artist": "artist" + String(i), "album": "album", "title": "track",
          "duration": 25, "format": "mp3",
        ]))
    }
    let firstWave = Wave.mix.picks(
      samples, profile: Profile(taste: [:], dates: false),
      sound: SoundIndex(ids: samples.map(\.id), rankings: ["CLAP Music": [[2], [3]]]),
      initialArtists: ["artist0", "artist1"])
    precondition(["artist0", "artist1"].contains(firstWave.first!.artist))
    precondition(firstWave.filter { $0.recommendation?.context[0] == 1 }.count == 2)
    let known = Profile(
      taste: Dictionary(
        uniqueKeysWithValues: samples.prefix(4).map { ($0.id, Taste(liked: true)) }), dates: false)
    let directions = SoundIndex(ids: samples.map(\.id),
      rankings: ["CLAP Music": [[2,3,4], [5], [4], [4]]])
    let two = Profile(taste: ["0": Taste(liked: true), "1": Taste(plays: 3)], dates: false)
    let afterSkip = Wave.mix.picks(samples, profile: two, recent: Array(samples[0...1]),
      sound: directions, skipped: [samples[1].key])
    precondition(afterSkip.first { $0.id == "4" }!.recommendation!.context[0] > 0)
    precondition(afterSkip.first { $0.id == "5" }!.recommendation!.context[0] == 0)
    let change = Wave.mix.picks(samples, profile: two, recent: Array(samples[2...3]),
      limit: 1, sound: directions, change: true)
    precondition(change.first?.id == "1" || change.first?.id == "5")
    precondition(change.first?.recommendation?.reason == "Смена направления")
    for quota in [0, 25, 50, 75, 100] {
      let picks = Wave.mix.picks(samples, profile: known, limit: 4, discovery: quota)
      precondition(picks.filter { known.taste[$0.id] == nil }.count == quota / 25)
    }
    let query = MeshQuery.publicCatalog("test")
    precondition(query.payload == ["text": "test"] && query.path == "siftmesh/community/search")
    let result = try JSONDecoder().decode(
      MeshResult.self,
      from: Data(
        #"{"partial":true,"hits":[{"fields":{"artist":"artist1","title":"track","album":"album"}},{"card":{"artist":"artist2","title":"track","album":"album"}}]}"#
          .utf8))
    precondition(
      result.incomplete && result.hits![0].matches(samples).first?.id == "1"
        && result.hits![1].matches(samples).first?.id == "2")
    print("CLAP/DSP, model parity, discovery ratios and mesh responses OK")
  }
}
