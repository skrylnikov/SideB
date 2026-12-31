import AVFoundation
import Foundation
import Observation
import SwiftUI

@MainActor @Observable
final class Player {
  private static let tracePlayback = ProcessInfo.processInfo.environment["SIDEB_PROBE"] == "playback"
  private let network = PlayerNetwork()
  let session = PlayerSession()
  var api: API? { session.api }
  var offline: Bool { session.offline }
  var needsLogin: Bool { session.needsLogin }
  private var wifi: Bool { network.wifi }

  private func changeSession(_ client: API?) {
    progressID = nil
    savedSecond = -1
    network.cancel()
    downloads.reset()
    previousQuickSkip = false
    resumeAfterInterruption = false
    listening.attach(saved)
    session.attach(client)
  }
  #if os(iOS)
    var transport: Guest? { collection.transport }
    var guest: Guest? { api?.isGuest == true ? transport : nil }
    var meshReader: Guest? { collection.meshReader }

    @discardableResult private func resumeTorrent() -> Bool {
      guard let track = current, let guest = meshReader, guest.online, wantsPlayback,
        !offline, network.available, !session.waitingForServer else { return false }
      if direct?.interrupted == true, let api, let saved {
        // Refill while the decoder is still playing the old verified ranges.
        if opus.transfer == nil {
          protectingStream = true
          fetchTorrent(track, api: api, saved: saved, guest: guest)
        }
        return true
      }
      guard interruptedID == track.id else { return false }
      self.interruptedID = nil
      prepare()
      return true
    }

    private func waitForTorrent(_ track: Track) {
      guard wantsPlayback, !offline, meshReader != nil else { return }
      interruptedID = track.id
      playing = false
      buffering = true
      nowPlaying()
      checkpoint()
      resumeTorrent()
    }
    private func localCatalog() {
      guard let saved else { return }
      session.useLibrary()
      collection.show(.local, saved: saved)
      lists = saved.journal.playlists
      restoreQueue()
    }

    func pauseServer(_ paused: Bool) {
      guard let api, !api.isGuest, !busy, let saved else { return }
      var prefs = saved.preferences
      prefs.serverPaused = paused
      do { try saved.configure(prefs) } catch { self.error = error.localizedDescription; return }
      api.paused = paused
      if paused {
        checkpoint()
        network.cancel()
        downloads.pauseServer()
        session.cancelSync()
        session.waitingForServer = false
        let resume = wantsPlayback
        pause()
        playing = false
        buffering = false
        detach()
        audio.removeAllItems()
        transport?.close()
        transport?.resume()
        localCatalog()
        if resume, let current, catalog.contains(current.id) {
          wantsPlayback = true
          prepare()
        }
      } else {
        downloads.cancelLocal()
        Task { await refresh() }
      }
    }

    func allowPublicPeers(_ enabled: Bool) {
      guard let saved, let transport else { return }
      var prefs = saved.preferences
      prefs.peerConsent = enabled
      do { try saved.configure(prefs) } catch { self.error = error.localizedDescription; return }
      transport.setPeers(enabled)
      if !enabled {
        guestRecommendations?.cancel()
        automatic.cancel()
        pruneQueue { track in
          saved.file(track) == nil && (track.fromMesh || track.meshVersion != nil || self.serverPaused)
        }
      }
    }
    @ObservationIgnored private var guestRecommendations: Task<Void, Never>?

    func scanMusic() {
      guard let saved, guest != nil else { return }
      saved.sources.rescan(saved) { [weak self] problem in
        guard let self, self.saved === saved else { return }
        if let problem {
          self.error = problem.localizedDescription
          self.restoreQueue()
        } else { self.reloadMusic(saved) }
      }
    }

    private func reloadMusic(_ saved: Offline) {
      collection.show(offline ? .downloads : .guest, saved: saved)
      pruneQueue { !$0.fromMesh && saved.file($0) == nil }
      restoreQueue()
      refreshMixes(checkLibrary: true)
    }

    func openMusic(_ url: URL) async {
      guard url.isFileURL else { return }
      if busy {
        error = "Дождитесь завершения текущей операции и откройте файл ещё раз."
        return
      }
      if api == nil { await restore() }
      if guest != nil {
        await importMusic([url])
      } else {
        busy = true
        defer { busy = false }
        do {
          let client = API.guest()
          let store = try await Offline.open(server: client.root)
          try await store.importAudio(url, api: client)
          error = "Трек добавлен в локальный профиль «Музыка на iPhone»."
        } catch { self.error = error.localizedDescription }
      }
    }

    func importMusic(_ urls: [URL]) async {
      guard let saved, let api, api.isGuest, !busy else { return }
      busy = true
      defer { busy = false }
      let problem = await saved.sources.importFiles(urls, into: saved, api: api)
      guard self.saved === saved else { return }
      reloadMusic(saved)
      if let problem { error = problem }
    }

    func enterGuest() {
      guard api == nil, !busy, opening == nil else { return }
      beginOpening(API.guest())
    }

    private func startGuest(_ reader: Guest, store: Offline) {
      supportsLists = true
      do {
        try reader.migrate(to: store, bookmarkKey: bookmarkKey) { t in
          guard profile.taste[t.key] == nil else { return }
          _ = listening.setLike(true, for: t)
        }
      } catch { self.error = error.localizedDescription }
      collection.show(.guest, saved: store)
      restoreQueue(requireAll: true)
      reader.onPreviews = { [weak self, weak reader] hash, tracks in
        guard let self, let reader, self.guest === reader, !self.offline else { return }
        self.collection.updatePreviews(hash: hash, previews: tracks, store: store)
        if let duration = self.playbackQueue.updatePreviews(hash: hash, previews: tracks,
          isSaved: { store.file($0) != nil }) {
          self.direct?.updateDuration(duration)
          self.nowPlaying()
        }
      }
      scanMusic()
      reader.open()
    }

    private func extendGuestWave(_ track: Track) {
      guestRecommendations?.cancel()
      guard let guest = meshReader, !offline, wave != nil || station != nil else { return }
      guestRecommendations = Task {
        guard let hits = try? await guest.similar(track), !Task.isCancelled,
          self.transport === guest, !offline, current?.id == track.id else { return }
        let recent = playbackQueue.recent(newOnly: wave == .new)
        let more = (wave ?? .mix).picks(hits, profile: profile, recent: recent, limit: 2,
          discovery: saved?.preferences.discovery, current: track.id, meshOrder: hits.map(\.id),
          skipped: listening.skipped)
        if !more.isEmpty {
          playbackQueue.insertSuggestions(more)
          prefetchMetadata()
          scheduleDownloads()
        }
        checkpoint()
      }
    }
  #endif
  private let collection = PlayerLibrary()
  var catalog: TrackLibrary { collection.catalog }
  var songs: [Track] { catalog.tracks }
  private(set) var lists: [Playlist] = []
  private(set) var supportsLists = true
  private let listening = PlayerListening()
  var profile: Profile { listening.profile }
  var history: ListeningHistory? { ListeningHistory(api: api, profile: profile, offline: offline) }
  private var playbackQueue = PlaybackQueue()
  var queue: [Track] { playbackQueue.tracks }
  var index: Int { playbackQueue.index }
  private(set) var slideDirection = 1
  private(set) var position = 0.0
  private(set) var playing = false
  private(set) var buffering = false
  private(set) var busy = false
  var error: String?
  var current: Track? { playbackQueue.current }
  var favorites: [Track] { songs.filter { isLiked($0) } }
  func isLiked(_ t: Track) -> Bool { listening.isLiked(t) }

  private(set) var saved: Offline?
  var serverPaused: Bool { saved?.preferences.serverPaused == true }
  let downloads = PlayerDownloads(trace: Player.tracePlayback)
  var pending: Set<String> { downloads.pending }
  var automatic: AutomaticDownloads { downloads.automatic }
  @ObservationIgnored private var interruptedID: String?
  var starts: [PlayerListening.StartSample] { listening.starts }
  @ObservationIgnored private var protectingStream = false
  @ObservationIgnored private var aheadPolicy = AheadPolicy()
  @ObservationIgnored private var wantsPlayback = false

  private func sessionExpired() {
    guard !needsLogin else { return }
    if network.refreshing && wantsPlayback { interruptedID = current?.id }
    session.expire()
    checkpoint()
    network.cancel()
    automatic.cancel()
    #if os(iOS)
      Transfers.shared.suspend()
    #endif
    if !offline { useDownloads(manual: false) }
  }
  var wave: Wave? { listening.wave }
  var station: Station? { listening.station }
  var mixes: MixLibrary { listening.mixes }
  func mixTracks(_ mix: Mix) -> [Track] {
    saved?.mixBook.resolve(mix, files: catalog, profile: profile) ?? []
  }
  func refreshMixes(checkLibrary: Bool = false) {
    guard !offline, let saved, let api, !songs.isEmpty, !needsLogin else { return }
    mixes.refresh(catalog, profile: profile, saved: saved, checkLibrary: checkLibrary) { [weak self] next in
      guard let self, self.api === api, self.saved === saved, !self.offline else { return }
      try saved.saveMixes(next)
      if saved.preferences.mixes?.isEmpty == false { self.scheduleDownloads() }
    }
  }
  func setMix(_ mix: Mix, enabled: Bool) {
    configure { prefs in
      var selected = prefs.mixes ?? []
      if enabled { selected.insert(mix) } else { selected.remove(mix) }
      prefs.mixes = selected
    }
  }
  private func loadIndex() {
    guard let api, let saved else { return }
    mixes.loadIndex(from: api, file: saved.indexURL, online: { [weak self] in self?.offline == false }) {
      [weak self] in self?.refreshMixes(checkLibrary: true)
    }
  }
  func radio(_ t: Track, artist: Track.Credit? = nil) {
    let source = Station(track: t, artist: artist)
    let batch = source.picks(songs, profile: profile, recent: [], sound: mixes.sound)
    guard !batch.isEmpty else {
      error = "Нет подходящих треков"
      return
    }
    play(batch)
    listening.setSource(nil, station: source)
    prefetchMetadata()
    checkpoint()
  }
  func saveList(_ list: Playlist, delete: Bool) async throws {
    guard let api else { throw URLError(.notConnectedToInternet) }
    if let saved {
      try saved.journal.savePlaylist(list, delete: delete)
      lists = saved.journal.playlists
      sync()
      return
    }
    try await api.save(list, delete: delete)
    guard self.api === api else { return }
    do {
      let updated = try await api.playlists()
      if self.api === api { lists = updated ?? [] }
    } catch { self.error = "Изменения сохранены. Обновите список плейлистов." }
  }
  private var failedInRow = 0

  func networkChanged(connected: Bool, wifi: Bool) {
    let wasRefreshing = network.refreshing
    let changedWiFi = network.wifi != wifi
    let wasDisconnected = network.update(connected: connected, wifi: wifi)
    if !connected {
      stopAhead()
      if wasRefreshing, wantsPlayback, let current { waitForServer(current) }
      else if !offline && !busy && !wantsPlayback { useDownloads(manual: false) }
      return
    }
    if wasDisconnected, wantsPlayback {
      aheadPolicy.disruption(at: ProcessInfo.processInfo.systemUptime)
      if let item = observed, (item.asset as? AVURLAsset)?.url.isFileURL == false {
        item.preferredForwardBufferDuration = max(item.preferredForwardBufferDuration, aheadPlan.reserve)
        protectingStream = true
      }
    }
    #if os(iOS)
      resumeTorrent()
    #endif
    reconnect()
    guard wasDisconnected || changedWiFi, wantsPlayback, session.canReconnect,
      interruptedID == nil, let item = observed,
      (item.asset as? AVURLAsset)?.url.isFileURL == false else { return }
    // Leave a healthy buffer alone and give AVPlayer time to resume its own request.
    network.checkStall { [weak self, weak item] in
      guard let self, let item, self.observed === item, self.audio.currentItem === item,
        self.wantsPlayback, self.network.available, !self.offline, !self.needsLogin,
        !self.engines.seeking, self.audio.timeControlStatus != .playing else { return }
      self.prepare()
    }
  }

  func reconnect() {
    guard let api, network.available, session.canReconnect else { return }
    if offline || session.waitingForServer {
      Task { [weak self] in
        guard let self, self.api === api, self.network.available, self.session.canReconnect,
          self.offline || self.session.waitingForServer else { return }
        await self.refresh()
      }
    } else {
      sync()
      refreshMixes()
      scheduleDownloads()
    }
  }

  private func retryLater() {
    network.retryLater { [weak self] in self?.reconnect() }
  }

  private func sync() {
    guard let saved, let api, !serverPaused, !busy, network.available else { return }
    session.sync(saved.journal) { [weak self] lists in
      self?.lists = lists
    } failed: { [weak self] error in
      guard let self, self.api === api else { return }
      if case APIError.expired = error { self.handle(error, from: api) }
      else { self.retryLater() }
    }
  }
  func configure(_ edit: (inout Offline.Preferences) -> Void) {
    guard let saved else { return }
    var prefs = saved.preferences
    edit(&prefs)
    do {
      let previous = saved.preferences
      try saved.configure(prefs)
      if previous.limitMB != prefs.limitMB || previous.ahead != prefs.ahead { stopAhead() }
      if previous.normalize != prefs.normalize { analyzeQueue() }
      if previous.mode != prefs.mode {
        adaptiveRate = 160
        #if os(iOS) || OPUS_TEST
          if let t = current, let api { opus.changeRate(rate(), track: t, api: api) }
        #endif
        watchBuffer()
      }
      planNext()
      scheduleDownloads()
    } catch { self.error = error.localizedDescription }
  }

  private func evictCache(_ saved: Offline, to budget: Int64) throws {
    guard saved.cachedBytes > budget else { return }
    // A temporary disconnect can leave remote tracks in the queue. Only prune actual evictions.
    let cached = offline ? queue.indices.filter { saved.isCached(queue[$0]) } : []
    let count = saved.entries.count
    defer {
      if offline, saved.entries.count != count {
        collection.show(.downloads, saved: saved)
        let removed = IndexSet(cached.filter { saved.file(queue[$0]) == nil })
        if playbackQueue.remove(removed) {
          checkpoint()
          nowPlaying()
        }
      }
    }
    try saved.evict(to: budget, protect: protectedIDs)
  }

  func clearCache() {
    guard let saved else { return }
    automatic.cancel()
    do {
      try evictCache(saved, to: 0)
      planNext(waitForCache: false)
    } catch { self.error = error.localizedDescription }
  }
  private var protectedIDs: Set<String> {
    var ids = Set<String>()
    if let current { ids.insert(current.id) }
    if let i = automaticNext { ids.insert(queue[i].id) }
    return ids
  }
  private var adaptiveRate = 160
  @ObservationIgnored private var gainTask: Task<Void, Never>?
  private var gains: [String: ReplayGain] = [:]
  func discardUnusedMetadata() {
    api?.discardThumbnails()
    let keep = protectedIDs
    gains = gains.filter { keep.contains($0.key) }
    #if os(iOS)
      transport?.discardPreviews()
    #endif
  }
  private(set) var sourceLabel = ""
  private var mode: StreamingMode { saved?.preferences.mode ?? .adaptive }
  private var normalize: Bool { saved?.preferences.normalize == true }
  private var volumeTarget: Float {
    guard normalize, let id = current?.id else { return 1 }
    return gains[id]?.volume ?? saved?.entries[id]?.gain?.volume ?? 1
  }
  var qualityLabel: String {
    var label = sourceLabel
    #if os(iOS) || OPUS_TEST
      if direct != nil, let averageRate, !label.contains("кбит/с") {
        label += " · ≈\(averageRate) кбит/с"
      }
    #endif
    guard normalize else { return label }
    if let id = current?.id, gains[id] != nil || saved?.entries[id]?.gain != nil {
      return label
        + String(format: " · %.1f дБ", 20 * log10(max(0.00001, Double(volumeTarget))))
    }
    return label
  }
  private func rate() -> Int? {
    mode.rate(adaptive: adaptiveRate)
  }
  #if os(iOS) || EQ_TEST
    var equalizer: Equalizer { engines.equalizer }
    #if EQ_TEST
      var filtering: Bool { audio.currentItem?.audioMix != nil }
    #endif
    func adjustEQ(_ gains: [Int], active: Bool) {
      engines.adjustEQ(gains, active: active)
    }
  #endif
  private func lowerQuality(_ rate: Int) {
    guard let track = current else { return }
    #if os(iOS) || OPUS_TEST
      if direct != nil {
        guard let api, opus.changeRate(rate, track: track, api: api) else { return }
        adaptiveRate = rate
        automatic.cancel()
        watchBuffer()
        return
      }
    #endif
    guard let item = observed else { return }
    adaptiveRate = rate
    automatic.cancel()
    position = engines.position(item, fallback: position)
    prepare(.avPlayer)
  }

  private var monitoredRate: Int? {
    #if os(iOS) || OPUS_TEST
      if let direct { return direct.localFile == nil ? opus.rate : nil }
    #endif
    return audio.timeControlStatus == .paused ? nil : observed?.opusRate
  }

  private func watchBuffer() {
    guard mode == .adaptive, wantsPlayback, let active = monitoredRate else {
      engines.stopMonitoring()
      return
    }
    engines.monitorBuffer { [weak self] in
      guard let self, self.network.available, !self.offline, !self.needsLogin, let t = self.current else { return nil }
      return (self.position, t.duration, self.buffering)
    } decision: { [weak self] decision in
      guard let self else { return }
      switch decision {
      case .lower:
        if let lower = StreamMonitor.lower(active) { self.lowerQuality(lower) }
      case .probeNext:
        if active == self.adaptiveRate && active < 160 {
          self.adaptiveRate = 160
          self.planNext()
        }
      case .keep: break
      }
    }
  }
  private func adjustVolume(immediate: Bool) {
    engines.adjustVolume(volumeTarget, immediate: immediate)
  }
  private func analyzeQueue(immediate: Bool = false) {
    gainTask?.cancel()
    adjustVolume(immediate: immediate)
    guard normalize, let api, let current else { return }
    #if os(iOS)
      if api.isGuest || current.fromMesh {
        guard gains[current.id] == nil, let file = direct?.localFile else { return }
        gainTask = Task { [weak self] in
          guard let gain = try? await LocalOpus.metadata(file).gain, !Task.isCancelled,
            let self, self.api === api, self.current?.id == current.id else { return }
          self.gains[current.id] = ReplayGain(db: gain, peak: 1)
          self.adjustVolume(immediate: false)
        }
        return
      }
    #endif
    let tracks = [current] + (automaticNext.map { [queue[$0]] } ?? [])
    gainTask = Task { [weak self] in
      for track in tracks where track.meshVersion == nil && !track.fromMesh && !track.isImported {
        guard let self, !Task.isCancelled, self.api === api else { return }
        if let measured = self.gains[track.id] {
          try? self.saved?.saveGain(measured, for: track.id)
          continue
        }
        guard !self.offline, self.saved?.entries[track.id]?.gain == nil,
          let value = try? await api.gain(track), !Task.isCancelled, self.api === api
        else { continue }
        self.gains[track.id] = value
        try? self.saved?.saveGain(value, for: track.id)
        if self.current?.id == track.id { self.adjustVolume(immediate: false) }
      }
    }
  }

  private var aheadPlan: AheadPlan {
    guard let prefs = saved?.preferences, prefs.limit > 0, !sleepAtEnd, !offline, !needsLogin,
      network.available, wifi || cellularAhead else { return .off }
    return aheadPolicy.plan(setting: prefs.ahead, wifi: wifi, now: ProcessInfo.processInfo.systemUptime)
  }

  private func prefetchMetadata() {
    #if os(iOS)
      let upcoming = playbackQueue.upcoming(protectingStream ? 0 : aheadPlan.metadata)
      transport?.prefetchMetadata(upcoming.filter {
        saved?.file($0) == nil && saved?.preferences.excluded.contains($0.id) != true
      }, rate: rate())
    #endif
  }

  private func stopAhead() {
    automatic.cancel()
    #if os(iOS)
      transport?.prefetchMetadata([], rate: rate())
      if let current { transport?.prioritize(current.id) }
    #endif
  }

  private func checkReserve(at position: Double, seconds: Double, remaining: Double, active: Bool) {
    guard wantsPlayback, network.available, !offline, !engines.seeking else { return }
    let now = ProcessInfo.processInfo.systemUptime
    let plan = aheadPlan
    let tail = (current?.duration ?? 0) > 0 && seconds >= remaining - 0.5
    if !tail, plan.tracks > 0 {
      let falling = aheadPolicy.fluctuating(at: now, end: position + seconds)
      if (falling && seconds < plan.reserve) || (!protectingStream && seconds < 2) {
        aheadPolicy.disruption(at: now)
        if let observed {
          observed.preferredForwardBufferDuration = max(observed.preferredForwardBufferDuration, aheadPlan.reserve)
        }
        if !protectingStream {
          protectingStream = true
          stopAhead()
        }
        return
      }
    }
    if protectingStream && active && (tail || seconds >= plan.reserve) {
      protectingStream = false
      scheduleDownloads()
      planNext()
    }
  }

  #if os(iOS)
    func allowGuestCellular(_ allowed: Bool) {
      transport?.cellular = allowed
      if !allowed && !wifi { stopAhead() }
      scheduleDownloads()
    }
  #endif

  private var cellularAhead: Bool {
    #if os(iOS)
      return meshReader?.cellular == true && wantsPlayback && network.cellular
    #else
      return false
    #endif
  }

  private func downloadContext(_ api: API, _ saved: Offline) -> DownloadContext {
    var context = DownloadContext(api: api, saved: saved, profile: profile, adaptiveRate: adaptiveRate,
      protectedIDs: protectedIDs, wifi: wifi, cellularAhead: cellularAhead)
    #if os(iOS)
      context.wantsPlayback = wantsPlayback
      context.transport = transport
      context.guestPlayback = opus.transfer
    #endif
    return context
  }

  private func scheduleDownloads() {
    automatic.cancel()
    automatic.problem = nil
    guard let saved, let api else { return }
    let prefs = saved.preferences
    let plan = aheadPlan
    if !wifi && !cellularAhead { stopAhead() } else { prefetchMetadata() }
    do { try evictCache(saved, to: prefs.limit) } catch {
      automatic.problem = error.localizedDescription
      return
    }
    guard !offline, !needsLogin, network.available else { return }
    downloads.schedule(downloadContext(api, saved), queue: playbackQueue, catalog: catalog,
      plan: plan, protectingStream: protectingStream) { [weak self] in
      guard let self, self.api === api, self.saved === saved, !self.offline,
        !self.needsLogin, self.network.available else { return nil }
      return self.downloadContext(api, saved)
    } didSave: { [weak self] track in
      guard let self, let next = self.automaticNext, self.queue[next].id == track.id,
        self.audio.items().count < 2, self.standby == nil else { return }
      self.planNext(waitForCache: false)
    }
  }

  func useDownloads(manual: Bool = true) {
    guard let saved else { return }
    if manual && saved.entries.isEmpty && saved.linked.isEmpty { return }
    if manual { network.cancel() }
    session.useDownloads(manual: manual)
    automatic.cancel()
    if !manual {
      collection.show(.downloads, saved: saved)
      return
    }
    #if os(iOS)
      transport?.suspend()
      if guest != nil || serverPaused { downloads.cancelLocal() } else { Transfers.shared.suspend() }
    #else
      downloads.cancelLocal()
    #endif
    collection.show(.downloads, saved: saved)
    if let current {
      let upcoming = queue.dropFirst(index + 1).filter { saved.file($0) != nil }
      if saved.file(current) == nil {
        pause()
        detach()
        audio.removeAllItems()
        playbackQueue.replace([])
        nowPlaying()
        listening.resetTrack()
        listening.setSource(nil)
      } else {
        playbackQueue.replace([current] + upcoming)
        queueChanged()
      }
    }
  }

  func pin(_ t: Track) {
    do { try saved?.pin(t) } catch { self.error = error.localizedDescription }
  }
  func download(_ tracks: [Track]) {
    guard !offline, !needsLogin, let api, let saved else { return }
    downloads.download(tracks, state: downloadContext(api, saved)) { [weak self] in
      self?.handle(APIError.expired, from: api)
    }
  }

  private func pruneQueue(_ unavailable: (Track) -> Bool) {
    let offsets = IndexSet(queue.indices.filter { unavailable(queue[$0]) })
    guard !offsets.isEmpty else { return }
    guard offsets.contains(index) else { discard(offsets); return }
    pause()
    detach()
    audio.removeAllItems()
    playing = false
    buffering = false
    _ = playbackQueue.remove(offsets, includingCurrent: true)
    listening.resetTrack()
    position = 0
    if queue.isEmpty {
      listening.setSource(nil)
      Bookmark.remove(bookmarkKey)
      nowPlaying()
    } else {
      queueChanged()
    }
  }

  func remove(_ t: Track) {
    do {
      try saved?.remove(t)
      configure { $0.excluded.insert(t.id) }
      if saved?.linked[t.id] != nil {
        if offline { collection.show(.downloads, saved: saved) }
        return
      }
      if offline || t.isImported {
        collection.remove(t)
        pruneQueue { $0.id == t.id }
      }
    } catch { self.error = error.localizedDescription }
  }

  @discardableResult func startWave(_ mode: Wave) -> Bool {
    let tracks = listening.initialTracks(mode, songs: songs)
    guard !tracks.isEmpty else {
      error =
        mode == .old
        ? "Нужны прослушивания с датами старше недели." : "Нет подходящих треков для этого режима."
      return false
    }
    failedInRow = 0
    listening.setSource(mode)
    playbackQueue.replace(tracks)
    select(0)
    return true
  }

  #if os(iOS) || OPUS_TEST
    private var opus: OpusPlayback { engines.opus }
    private var direct: OpusStream? { opus.stream }
    private var averageRate: Int?
  #endif
  private let engines = PlaybackEngines()
  private var audio: AVQueuePlayer { engines.audio }
  private var observed: AVPlayerItem? { engines.observed }
  private var standby: AVQueuePlayer? { engines.standby }
  @ObservationIgnored private var sleepTask: Task<Void, Never>?
  #if os(iOS)
    private let system = SystemPlayback()
  #endif
  @ObservationIgnored private var resumeAfterInterruption = false
  @ObservationIgnored private var savedSecond = -1
  @ObservationIgnored private var progressID: String?
  var loop: RepeatMode {
    get { playbackQueue.loop }
    set {
      guard newValue != loop else { return }
      playbackQueue.loop = newValue
      queueChanged()
    }
  }
  var transition =
    Transition(rawValue: UserDefaults.standard.string(forKey: "transition") ?? "") ?? .gapless
  {
    didSet {
      UserDefaults.standard.set(transition.rawValue, forKey: "transition")
      planNext()
    }
  }
  private(set) var sleepUntil: Date?
  var sleepAtEnd: Bool { playbackQueue.sleepAtEnd }
  var canAdvance: Bool { playbackQueue.destination(1) != nil }
  private var automaticNext: Int? { playbackQueue.automaticNext }
  func sleep(minutes: Int? = nil, end: Bool = false) {
    sleepTask?.cancel()
    playbackQueue.sleepAtEnd = end
    sleepUntil = minutes.map { Date().addingTimeInterval(Double($0) * 60) }
    planNext()
    scheduleDownloads()
    if let minutes {
      sleepTask = Task { [weak self] in
        do { try await Task.sleep(for: .seconds(minutes * 60)) } catch { return }
        self?.pause()
        self?.sleepUntil = nil
      }
    }
  }
  private var bookmarkKey: String { "playback." + (api?.root.absoluteString ?? "") }
  func checkpoint() {
    guard current != nil, api != nil, position.isFinite else { return }
    let mark = Bookmark(ids: queue.map(\.id), index: index, seconds: position, loop: loop,
      waveMode: wave?.rawValue, stationID: station?.track.id, stationArtist: station?.artist,
      progressID: UUID().uuidString)
    progressID = nil
    guard let data = try? JSONEncoder().encode(mark) else { return }
    UserDefaults.standard.set(data, forKey: bookmarkKey)
    progressID = mark.progressID
    savedSecond = Int(position)
  }
  private func restoreQueue(requireAll: Bool = false) {
    guard saved?.sources.scanning != true else { return }
    guard current == nil, let mark = Bookmark.load(bookmarkKey),
      let (tracks, i, seconds) = mark.resolve(catalog)
    else { return }
    // Do not overwrite a full bookmark with the subset available after an offline launch.
    if (offline || requireAll) && tracks.count != mark.ids.count { return }
    playbackQueue.replace(tracks, at: i)
    playbackQueue.loop = mark.loop
    let source = mark.stationID.flatMap { catalog[$0] }.map { Station(track: $0, artist: mark.stationArtist) }
    listening.setSource(mark.waveMode.flatMap(Wave.init(rawValue:)), station: source)
    fillQueue()
    position = seconds
    listening.seek()
    nowPlaying()
  }
  func reorder(_ from: IndexSet, to: Int) {
    if playbackQueue.reorder(from, to: to) { queueChanged() }
  }
  func discard(_ offsets: IndexSet) {
    if playbackQueue.remove(offsets) { queueChanged() }
  }
  private func queueChanged() {
    planNext()
    scheduleDownloads()
    checkpoint()
    nowPlaying()
  }
  func interrupt() {
    guard wantsPlayback || playing || buffering else { return }
    pause()
    resumeAfterInterruption = true
  }

  func endInterruption(resume: Bool) {
    guard resumeAfterInterruption else { return }
    resumeAfterInterruption = false
    if resume { setPlaying(true) }
  }

  private func pause() {
    resumeAfterInterruption = false
    network.cancelRecovery()
    #if os(iOS)
      if !wifi { stopAhead() }
      if direct == nil { opus.cancelTransfer() }
    #endif
    wantsPlayback = false
    listening.pause()
    interruptedID = nil
    engines.pause()
    playing = false
    buffering = false
    stopFade()
    checkpoint()
    nowPlaying()
  }
  private func stopFade() {
    engines.stopFade()
    adjustVolume(immediate: true)
  }
  private var preparedItem: AVPlayerItem? {
    transition == .gapless ? audio.items().dropFirst().first : standby?.currentItem
  }
  private func planNext(waitForCache: Bool = true) {
    prefetchMetadata()
    #if os(iOS) || OPUS_TEST
      if direct != nil { planDirect(); return }
    #endif
    guard observed != nil, observed === audio.currentItem, let api, let i = automaticNext
    else {
      engines.clearPrepared()
      return
    }
    let t = queue[i]
    guard case let .apple(file, kbps) = source(for: t, api: api, rate: rate()) else {
      engines.clearPrepared()
      return
    }
    let prepared = preparedItem
    if let prepared, prepared.status != .failed,
      let old = (prepared.asset as? AVURLAsset)?.url,
      old == (file ?? api.asset(t, opus: kbps).url)
    {
      return
    }
    engines.clearPrepared()
    if file == nil, (current?.duration ?? 0) - position > 12,
      protectingStream || (transition == .normal && !wifi) { return }
    if waitForCache, t.meshVersion == nil, file == nil, mode != .adaptive || adaptiveRate == 160, wifi, !offline,
      pending.isEmpty, let saved,
      aheadPlan.tracks > 0,
      !saved.preferences.excluded.contains(t.id),
      i != index, (current?.duration ?? 0) - position > 12
    {
      return
    }
    let item = engines.makeItem(t, file: file, api: api, kbps: kbps, reserve: aheadPlan.reserve)
    engines.prepare(item, gapless: transition == .gapless)
  }
  private func crossfade(_ remaining: Double) {
    guard remaining > 0, remaining <= 5, playing, let next = automaticNext,
      let incoming = standby, let item = incoming.currentItem, item.status == .readyToPlay,
      let t = current, t.duration > 10, queue[next].duration > 10
    else { return }
    listening.finish(t)
    stopFade()
    detach()
    engines.takeOver(incoming, fadeFor: remaining)
    begin(next)
    listening.usedPrepared = true
    attach(item)
    audio.play()
  }

  @ObservationIgnored private var previousQuickSkip = false

  init() {
    downloads.onManualEnd = { [weak self] in
      guard let self, !self.offline else { return }
      self.scheduleDownloads()
    }
    listening.onRecord = { [weak self] problem in
      if let problem { self?.error = "Не удалось сохранить событие на iPhone. " + problem.localizedDescription }
      else { self?.sync() }
    }
    engines.onTick = { [weak self] in self?.tick() }
    engines.onState = { [weak self] in self?.stateChanged() }
    engines.onEnd = { [weak self] in self?.finish() }
    engines.onError = { [weak self] in self?.playbackError($0) }
    #if os(iOS)
      network.observe { [weak self] connected, wifi in
        self?.networkChanged(connected: connected, wifi: wifi)
      }
      system.connect(self)
    #endif
  }

  #if os(iOS)
    private func configureSession(_ client: API) {
      session.configure(client) { [weak self] problem in
        guard let self else { return }
        if let problem { error = problem }
        engines.clearPrepared()
        planNext()
      } expired: { [weak self] in self?.sessionExpired() }
    }
    private func attach(_ client: API, store: Offline) {
      saved = store
      changeSession(client)
      lists = store.journal.playlists
      let reader = collection.attach(client, store: store) { [weak self, weak client] in
        guard let self, let client, self.api === client, !self.offline else { return }
        self.restoreQueue()
        if client.isGuest {
          if self.fillQueue() { self.queueChanged() } else { self.prefetchMetadata() }
        }
        self.refreshMixes(checkLibrary: true)
      }
      reader.onOnline = { [weak self] in
        guard let self, self.network.available else { return }
        if !self.resumeTorrent() { self.scheduleDownloads() }
      }
      if client.isGuest {
        startGuest(reader, store: store)
        return
      }
      configureSession(client)
      client.paused = serverPaused
      reader.open()
      let manager = Transfers.shared
      manager.transport = reader
      downloads.attach(manager, api: client, store: store) { [weak self] in
        guard let self, self.offline else { return }
        self.collection.show(.downloads, saved: self.saved)
      }
    }

    // The scene, remote controls and background transfers can all launch the app.
    @ObservationIgnored private var opening: Task<Void, Never>?

    private func beginOpening(_ client: API) {
      opening = Task { [weak self] in
        let store = try? await Offline.open(server: client.root)
        guard let self, !Task.isCancelled else { return }
        self.opening = nil
        guard let store, self.api == nil else { return }
        self.attach(client, store: store)
        guard !client.isGuest else { return }
        self.session.useDownloads(manual: false)
        self.collection.show(.downloads, saved: store)
        self.listening.restoreCachedTaste()
        self.restoreQueue()
        self.loadIndex()
      }
    }

    func attachStoredAccount() async {
      if api == nil, !busy, opening == nil, let client = PlayerSession.storedClient() {
        beginOpening(client)
      }
      await opening?.value
    }

    func restore() async {
      await attachStoredAccount()
      guard let api else {
        enterGuest()
        await opening?.value
        return
      }
      guard !api.isGuest, offline, session.canReconnect else { return }
      await refresh()
      if self.api === api { restoreQueue() }
    }

    func connect(address: String, password: String, remember: Bool = false, importLocal: Bool = false) async {
      guard !busy, opening == nil else { return }
      let previous = api
      busy = true
      defer {
        busy = false
        sync()
      }
      do {
        let client = try API(address: address)
        try await client.login(password)
        let library = try await client.library()
        guard let token = client.token else { throw APIError.expired }
        let store = try await Offline.open(server: client.root)
        guard self.api === previous else { return }
        if guest != nil, importLocal, let saved {
          try store.importLocal(saved, remote: library)
        }
        if guest != nil { logout() }
        UserDefaults.standard.set(address, forKey: "server")
        if let problem = PlayerSession.persist(client, token: token, password: remember ? password : nil) { error = problem }
        attach(client, store: store)
        if serverPaused {
          configure { $0.serverPaused = false }
          client.paused = serverPaused
          guard !serverPaused else { localCatalog(); return }
          Transfers.shared.resume()
        }
        apply(library)
        restoreQueue()
      } catch { self.error = error.localizedDescription }
    }
    func reauthenticate(_ password: String, remember: Bool) async {
      guard let api, !busy else { return }
      busy = true
      error = nil
      do {
        let problem = try await session.reauthenticate(api, password: password, remember: remember)
        guard self.api === api else { busy = false; return }
        if let problem { error = problem }
        configureSession(api)
        downloads.problem = nil
        busy = false
        await refresh()
      } catch {
        busy = false
        if self.api === api { self.error = error.localizedDescription }
      }
    }
  #else
    var streamPlayer: AVQueuePlayer { audio }
    var nextReady: Bool { preparedItem?.status == .readyToPlay }
    func simulateStreamFailure() {
      if let observed { playbackError(observed) }
    }
    func loadFixture(
      _ client: API, library: Library, store: Offline? = nil, wifi: Bool = false
    ) {
      network.update(connected: true, wifi: wifi)
      saved = store
      changeSession(client)
      apply(library)
      restoreQueue()
    }
  #endif
  func refresh() async {
    #if os(iOS)
      if serverPaused {
        transport?.resume()
        localCatalog()
        return
      }
      if let guest {
        session.useLibrary()
        guest.resume()
        scanMusic()
        return
      }
    #endif
    guard let api, !busy, !needsLogin else { return }
    busy = true
    defer {
      busy = false
      // The path can recover while the cancelled request still owns the busy flag.
      if Task.isCancelled, self.api === api, session.waitingForServer { reconnect() }
      else { sync() }
    }
    do {
      guard let updated = try await session.library(from: api) else { return }
      if !Task.isCancelled, api === self.api, session.canReconnect {
        apply(updated)
        network.cancelRetry()
        session.waitingForServer = false
        #if os(iOS)
          transport?.resume()
          Transfers.shared.resume()
        #endif
        if wantsPlayback, let interruptedID, current?.id == interruptedID {
          self.interruptedID = nil
          prepare()
        } else if current == nil {
          restoreQueue()
        }
      }
    } catch {
      guard !Task.isCancelled, self.api === api, session.canReconnect else { return }
      if error is URLError || Self.isTemporary(error) {
        session.waitingForServer = true
        #if os(iOS)
          if meshReader != nil && network.available { localCatalog() } else { useDownloads(manual: false) }
        #else
          useDownloads(manual: false)
        #endif
        retryLater()
        return
      }
      handle(error, from: api)
    }
  }

  private static func isTemporary(_ error: Error) -> Bool {
    if case APIError.failed(let code) = error { return code >= 500 }
    return false
  }
  private func apply(_ library: Library) {
    session.useLibrary()
    do { try collection.loadServer(library.tracks, saved: saved) }
    catch { self.error = error.localizedDescription }
    supportsLists = library.lists != nil
    lists = library.lists ?? []
    do {
      try listening.merge(library)
      if let saved, supportsLists { lists = saved.journal.playlists }
    } catch { self.error = saved?.journal.storageError ?? error.localizedDescription }
    loadIndex()
    scheduleDownloads()
    if current != nil { nowPlaying() }
  }

  private func handle(_ problem: Error, from client: API) {
    guard client === api, !offline || busy else { return }
    if case APIError.expired = problem {
      sessionExpired()
      return
    }
    error = problem.localizedDescription
  }

  #if os(iOS)
    func resetGuest() {
      guard guest != nil, api?.isGuest == true else { return }
      logout()
      do { try Guest.reset() }
      catch { self.error = "Не удалось полностью сбросить локальный профиль. " + error.localizedDescription }
      enterGuest()
    }
  #endif

  func logout() {
    playing = false
    buffering = false
    wantsPlayback = false
    saved?.sources.cancelScan()
    #if os(iOS)
      opening?.cancel()
      opening = nil
      if guest != nil {
        checkpoint()
        UserDefaults.standard.set(false, forKey: "guest.active")
      }
    #endif
    collection.reset()
    gainTask?.cancel()
    sourceLabel = ""
    adaptiveRate = 160
    aheadPolicy = AheadPolicy()
    gains.removeAll()
    api?.invalidate()
    interruptedID = nil
    if api?.isGuest != true { Bookmark.remove(bookmarkKey) }
    sleepTask?.cancel()
    sleepUntil = nil
    stopFade()
    saved = nil
    audio.pause()
    detach()
    audio.removeAllItems()
    #if os(iOS)
      try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
      if api?.isGuest != true { Account.clear() }
    #endif
    playbackQueue.replace([])
    playbackQueue.sleepAtEnd = false
    lists = []
    changeSession(nil)
    nowPlaying()
  }

  func like(_ song: Track) async {
    _ = setLiked(!isLiked(song), for: song)
  }

  func setLiked(_ value: Bool, for song: Track) -> Bool {
    guard value != isLiked(song) else { return true }
    guard listening.setLike(value, for: song) else { return false }
    if value { configure { $0.excluded.remove(song.id) } } else { scheduleDownloads() }
    if current?.key == song.key { nowPlaying() }
    return true
  }

  func sendQueue(previous: String?) async throws -> API.Offer {
    guard let api, !offline, current != nil else { throw API.ConnectError.missing }
    let ids = queue.map(\.id)
    guard queue.allSatisfy({ !$0.fromMesh && !$0.isImported && catalog.contains($0.id) }) else {
      throw API.ConnectError.missing
    }
    pause()
    let snapshot = API.TransferQueue(ids: ids, index: index, seconds: position)
    guard
      let offer = try await api.handoff(
        .init(action: "publish", previous: previous, queue: snapshot)),
      self.api === api
    else { throw API.ConnectError.changed }
    return offer
  }

  func receiveQueue(_ offer: API.Offer) async throws {
    guard let api, !offline, offer.ids.indices.contains(offer.index) else {
      throw API.ConnectError.missing
    }
    let tracks = offer.ids.compactMap { catalog[$0] }
    guard tracks.count == offer.ids.count else { throw API.ConnectError.missing }
    guard try await api.handoff(.init(action: "claim", id: offer.id))?.id == offer.id,
      self.api === api
    else { throw API.ConnectError.changed }
    play(tracks, at: offer.index, seconds: offer.seconds)
  }

  func play(_ songs: [Track], at i: Int = 0, seconds: Double = 0, shuffled: Bool = false) {
    guard songs.indices.contains(i) else { return }
    failedInRow = 0
    listening.setSource(nil)
    playbackQueue.replace(songs, at: i, shuffled: shuffled)
    begin(i, seconds: seconds)
    prepare()
  }

  func enqueue(_ t: Track, next: Bool) {
    if current == nil {
      play([t])
      return
    }
    playbackQueue.enqueue(t, next: next)
    queueChanged()
  }

  func move(_ step: Int) {
    guard let dest = playbackQueue.destination(step) else { return }
    let quick = step == 1 && listening.next(current)
    let consecutive = quick && previousQuickSkip
    if consecutive && dest == index + 1 { listening.redirect(&playbackQueue, songs: songs) }
    select(dest, direction: step)
    previousQuickSkip = quick && !consecutive && wave == .mix && station == nil
  }

  func select(_ i: Int, direction: Int? = nil) {
    guard queue.indices.contains(i) else { return }
    let step = direction ?? (i < index ? -1 : 1)
    if i == automaticNext, let api, let ready = preparedItem, ready.status == .readyToPlay,
      case let .apple(file, kbps) = source(for: queue[i], api: api, rate: rate()),
      (ready.asset as? AVURLAsset)?.url == (file ?? api.asset(queue[i], opus: kbps).url)
    {
      let incoming = standby
      stopFade()
      detach()
      if let incoming {
        engines.takeOver(incoming)
      } else {
        audio.advanceToNextItem()
      }
      begin(i, direction: step)
      listening.usedPrepared = true
      attach(ready)
      resume()
      stateChanged()
      return
    }
    begin(i, direction: step)
    prepare()
  }
  var queueSource: String {
    if let station { return "Радио · " + station.name }
    if let wave { return "Моя волна · " + wave.rawValue }
    return "Из списка"
  }

  func continueWave() {
    guard current != nil else { return }
    previousQuickSkip = false
    listening.setSource(.mix)
    if !fillQueue(), !canAdvance {
      listening.setSource(nil)
      error = "Нет других треков. Обновите подборку."
      return
    }
    queueChanged()
  }

  @discardableResult private func fillQueue() -> Bool {
    listening.fill(&playbackQueue, songs: songs)
  }

  private func begin(_ i: Int, direction: Int = 1, seconds: Double = 0) {
    previousQuickSkip = false
    resumeAfterInterruption = false
    aheadPolicy.resetSample()
    listening.resetTrack()
    listening.resume()
    network.playback = PlaybackRecovery()
    wantsPlayback = true
    slideDirection = direction
    interruptedID = nil
    playbackQueue.select(i)
    stopAhead()
    fillQueue()
    position = min(max(0, seconds), max(0, queue[i].duration - 0.5))
    if position > 0 { listening.seek() }
    saved?.touch(queue[i])
    checkpoint()
  }

  private func detach() {
    #if os(iOS)
      guestRecommendations?.cancel()
    #endif
    engines.detach()
    network.cancelRecovery()
    gainTask?.cancel()
  }

  #if os(iOS) || OPUS_TEST
    private func setDirectTrack(_ track: Track, local: Bool, torrent: Bool = false, selectedRate: Int? = nil,
      streaming: Bool = false) {
      averageRate = nil
      protectingStream = !local || streaming
      let selected = local ? saved?.entries[track.id]?.opusRate ?? selectedRate : rate()
      sourceLabel = opus.configureTrack(track, local: local, torrent: torrent, saved: saved,
        guest: api?.isGuest == true, rate: selected)
      if local { scheduleDownloads() } else { automatic.cancel() }
      analyzeQueue(immediate: true)
    }

    private func planDirect() {
      guard let api else { direct?.cancelNext(); return }
      opus.prepareNext(playbackQueue, position: position, transition: transition, connected: network.available) {
        source(for: $0, api: api, rate: rate())
      }
    }

    #if OPUS_TEST
      var opusOverlap: Int64? { direct?.lastOverlap }
      var opusQueued: Bool { direct?.queuedBeforeBoundary == true }
      var opusPrepared: Bool { direct?.prepared == true }
    #endif

    private func opusFailed(_ stream: OpusStream, track: Track) {
      if Self.tracePlayback { print("ZT player opus failed") }
      position = stream.position
      detach()
      playing = false
      buffering = false
      guard wantsPlayback else { return }
      #if os(iOS)
        if stream.interrupted { waitForTorrent(track); return }
      #endif
      if stream.usesTorrent {
        if api?.isGuest == false && !serverPaused && !track.fromMesh { prepare(.server) }
        else { skipFailed() }
      } else if stream.localFile != nil {
        wantsPlayback = false
        error = "Не удалось прочитать скачанный Opus. Скачайте трек заново."
        nowPlaying()
      } else if !network.available {
        waitForServer(track)
      } else {
        prepare(.avPlayer)
      }
    }

    private func startDirect(_ request: URLRequest, track: Track, torrent: Bool = false, selectedRate: Int? = nil,
      feed: OpusFeed? = nil, size: Int? = nil) {
      let local = request.url?.isFileURL == true
      let stream: OpusStream
      do {
        stream = try engines.startOpus(timing: feed?.timing) { [weak self] stream, event in
          self?.opusEvent(event, from: stream)
        }
      } catch {
        if local {
          playing = false
          buffering = false
          wantsPlayback = false
          self.error = error.localizedDescription
          nowPlaying()
        } else { prepare(.avPlayer) }
        return
      }
      setDirectTrack(track, local: local, torrent: torrent, selectedRate: selectedRate, streaming: feed != nil)
      #if os(iOS)
        extendGuestWave(track)
      #endif
      stream.load(request, seek: position, duration: track.duration, feed: feed, size: size)
      planDirect()
      watchBuffer()
      nowPlaying()
    }

    private func opusEvent(_ event: OpusStream.Event, from stream: OpusStream) {
      guard let t = current else { return }
      switch event {
      case .update(let at, let seconds, let ahead, let active):
        if Self.tracePlayback && (playing != active || Int(at) != Int(position)) {
          print("ZT player active=\(active) time=\(at) ahead=\(ahead)")
        }
        if averageRate != stream.averageRate { averageRate = stream.averageRate }
        let durationChanged = seconds.isFinite && seconds > 0
          && (t.duration == 0 || (api?.isGuest == true && seconds != t.duration))
        if durationChanged { playbackQueue.updateDuration(seconds) }
        let changed = durationChanged || playing != active || buffering != (wantsPlayback && !active)
        playing = active
        buffering = wantsPlayback && !active
        if active {
          let details = listening.startTime.flatMap { start in
            opus.timing?.details(start: start, active: ProcessInfo.processInfo.systemUptime)
          }
          if listening.start(t, source: sourceLabel, details: details) { failedInRow = 0 }
        }
        if !stream.interrupted, let reserve = stream.torrentReserve {
          checkReserve(at: at, seconds: reserve, remaining: t.duration - at, active: active)
        } else if !stream.interrupted && active && protectingStream && (ahead >= 5 || (t.duration > 0 && t.duration - at < 12)) {
          protectingStream = false
          scheduleDownloads()
        }
        progress(t, at: at)
        if active && stream.preparedURL == nil && t.duration - at <= 14 {
          planDirect()
        }
        if changed { nowPlaying() }
      case .advanced:
        guard let next = automaticNext else { finish(); return }
        listening.finish(t)
        begin(next)
        listening.usedPrepared = true
        setDirectTrack(queue[next], local: stream.localFile != nil)
        #if os(iOS)
          extendGuestWave(queue[next])
        #endif
        watchBuffer()
        nowPlaying()
      case .ended:
        finish()
      case .failed:
        opusFailed(stream, track: t)
      }
    }
  #endif

  #if os(iOS)
    private func fetchTorrent(_ t: Track, api: API, saved: Offline, guest: Guest) {
      opus.fetch(t, from: guest, state: downloadContext(api, saved), protect: { [weak self] in
        self?.protectedIDs ?? []
      }) { [weak self, weak guest] event in
        guard let self, let guest, self.transport === guest, self.current?.id == t.id else { return }
        switch event {
        case .ready(let feed, let url, let variant):
          guard wantsPlayback else { return }
          let estimate = guest.preview(t)?.duration ?? (t.duration > 0 ? t.duration : variant.estimatedDuration)
          if estimate > 0 { playbackQueue.updateDuration(estimate) }
          if Self.tracePlayback { print("ZT player streaming rate=\(variant.rate) size=\(variant.bytes) duration=\(estimate)") }
          startDirect(URLRequest(url: url), track: queue[index], torrent: true,
            selectedRate: variant.rate, feed: feed, size: variant.bytes)
        case .verified(let url, let seconds, let selectedRate, let fromCache):
          if Self.tracePlayback { print("ZT player opus verified cache=\(fromCache) rate=\(selectedRate ?? 0)") }
          playbackQueue.updateDuration(seconds)
          if direct != nil {
            if protectingStream {
              protectingStream = false
              scheduleDownloads()
            }
            analyzeQueue()
            nowPlaying()
          } else if wantsPlayback {
            startDirect(URLRequest(url: url), track: queue[index], torrent: !fromCache, selectedRate: selectedRate)
          }
        case .cacheError(let problem):
          automatic.problem = problem.localizedDescription
        case .failed(let problem):
          guard direct?.interrupted != true else { return }
          if direct == nil, !guest.online && (api.isGuest || serverPaused || t.fromMesh || !network.available) {
            waitForTorrent(t)
            return
          }
          if !api.isGuest && !serverPaused && !t.fromMesh && wantsPlayback {
            prepare(.server)
            return
          }
          if direct != nil { detach(); playing = false }
          if Self.tracePlayback { print("ZT player failure \(problem.localizedDescription)") }
          skipFailed()
          if !wantsPlayback { error = problem.localizedDescription }
        }
      }
    }
  #endif

  private func prepare(_ attempt: PlaybackRecovery.Attempt? = nil) {
    guard let t = current, let api else { return }
    stopFade()
    detach()
    if let attempt { network.playback.attempt = attempt }
    if Self.tracePlayback { print("ZT player prepare cached=\(saved?.file(t) != nil) hash=\(t.artworkHash?.prefix(8) ?? "-")") }
    switch source(for: t, api: api, rate: rate(), attempt: network.playback.attempt) {
    case .missingDownload:
      audio.removeAllItems()
      wantsPlayback = false
      buffering = false
      playing = false
      nowPlaying()
      error = "Трек не скачан. Выберите трек в разделе «Офлайн»."
    case .unavailable:
      audio.removeAllItems()
      skipFailed()
    #if os(iOS)
      case .torrent(let guest, let saved):
        protectingStream = true
        audio.removeAllItems()
        playing = false
        buffering = true
        sourceLabel = "Z-Torrent · загрузка"
        nowPlaying()
        fetchTorrent(t, api: api, saved: saved, guest: guest)
    #endif
    #if os(iOS) || OPUS_TEST
      case .opus(let request):
        startDirect(request, track: t)
    #endif
    case .apple(let file, let kbps):
      let item = engines.makeItem(t, file: file, api: api, kbps: kbps, reserve: aheadPlan.reserve)
      audio.removeAllItems()
      audio.insert(item, after: nil)
      attach(item)
      if position > 0 { seek(position) }
      resume()
    }
  }

  private func attach(_ item: AVPlayerItem) {
    engines.attach(item)
    protectingStream = (item.asset as? AVURLAsset)?.url.isFileURL == false && current.flatMap { saved?.file($0) } == nil
    if protectingStream { automatic.cancel() } else { scheduleDownloads() }
    if let url = (item.asset as? AVURLAsset)?.url, let current {
      sourceLabel = PlaybackSource.label(for: url, track: current, saved: saved)
    }
    analyzeQueue(immediate: true)
    planNext()
    nowPlaying()
  }

  private func waitForServer(_ track: Track) {
    interruptedID = track.id
    session.waitingForServer = true
    buffering = true
    checkpoint()
    engines.pause()
    playing = false
    nowPlaying()
    useDownloads(manual: false)
    retryLater()
  }

  private func playbackError(_ item: AVPlayerItem) {
    guard item === audio.currentItem, observed === item, wantsPlayback, !network.refreshing,
      let t = current, let api else { return }
    let url = (item.asset as? AVURLAsset)?.url
    let local = url?.isFileURL == true || url?.scheme == "ipod-library"
    position = engines.position(item, fallback: position)
    if !local && saved?.file(t) != nil { prepare(); return }
    switch network.playback.failure(local: local, connected: network.available,
      adaptive: mode == .adaptive && !offline && !needsLogin, rate: item.opusRate, format: t.format) {
    case .waitForNetwork: waitForServer(t)
    case .lower(let rate): lowerQuality(rate)
    case .transcode: prepare(.transcode)
    case .stop: skipFailed()
    case .refresh:
      checkpoint()
      engines.pause()
      buffering = false
      network.refreshStream(api, session: session) { [weak self] in
        await self?.refresh()
      } resolve: { [weak self, weak item] resolution in
        guard let self, let item, self.wantsPlayback, self.api === api,
          self.audio.currentItem === item, self.observed === item else { return }
        switch resolution {
        case .interrupted: self.interruptedID = t.id
        case .resume: self.prepare()
        case .stop: self.skipFailed()
        }
      }
    }
  }
  private func skipFailed() {
    wantsPlayback = false
    if (wave != nil || station != nil) && failedInRow < 3 && index + 1 < queue.count {
      failedInRow += 1
      select(index + 1)
      return
    }
    engines.pause()
    playing = false
    buffering = false
    nowPlaying()
    error = "Не удалось воспроизвести трек. Проверьте подключение к SideB."
  }

  func toggle() {
    setPlaying(!(playing || buffering || wantsPlayback || interruptedID != nil))
  }

  func setPlaying(_ requested: Bool) {
    resumeAfterInterruption = false
    guard current != nil else { return }
    if !requested {
      pause()
    } else if audio.currentItem?.status == .failed {
      network.playback = PlaybackRecovery()
      wantsPlayback = true
      prepare()
    } else if !wantsPlayback || (!playing && !buffering && interruptedID == nil) {
      resume()
    }
  }

  private func resume() {
    guard current != nil else { return }
    wantsPlayback = true
    listening.resume()
    do {
      guard try engines.resume() else { prepare(); return }
    } catch {
      wantsPlayback = false
      playing = false
      buffering = false
      self.error = error.localizedDescription
      nowPlaying()
      return
    }
    watchBuffer()
    #if os(iOS)
      if direct != nil, cellularAhead { scheduleDownloads() }
    #endif
  }

  func seek(_ seconds: Double) {
    guard seconds.isFinite, let t = current, t.duration.isFinite, t.duration > 0 else { return }
    position = min(max(seconds, 0), t.duration)
    aheadPolicy.resetSample()
    listening.seek()
    stopFade()
    #if os(iOS) || OPUS_TEST
      if let direct, opus.seek(position, track: t, api: api) {
        if direct.torrentReserve != nil {
          protectingStream = true
          stopAhead()
        }
        planDirect()
        if wantsPlayback { watchBuffer() }
        checkpoint()
        nowPlaying()
        return
      }
    #endif
    // Keep the requested position visible until the most recent seek settles.
    if let item = observed, item === audio.currentItem {
      if (item.asset as? AVURLAsset)?.url.isFileURL == false && item.buffered(at: position) < 2 {
        protectingStream = true
        automatic.cancel()
      }
      engines.seek(to: position) { [weak self] finished in
        guard let self else { return }
        if !finished {
          self.tick()
        } else if self.wantsPlayback, self.audio.timeControlStatus == .waitingToPlayAtSpecifiedRate,
          let active = self.observed, active === self.audio.currentItem,
          active.buffered(at: self.position) >= 2
        {
          self.audio.playImmediately(atRate: 1)
        }
        self.noteStart()
      }
    }
    watchBuffer()
    checkpoint()
    nowPlaying()
  }

  private func noteStart() {
    guard wantsPlayback, let current, let observed, audio.currentItem === observed,
      observed.status == .readyToPlay, !engines.seeking, audio.timeControlStatus == .playing
    else { return }
    if listening.start(current, source: sourceLabel) { failedInRow = 0 }
  }

  private func stateChanged() {
    #if os(iOS)
      // AVPlayer is idle while Z-Torrent is preparing audio for OpusStream.
      if opus.transfer != nil && wantsPlayback && observed == nil { return }
    #endif
    #if os(iOS) || OPUS_TEST
      guard direct == nil else { return }
    #endif
    playing = audio.timeControlStatus == .playing
    buffering = audio.timeControlStatus == .waitingToPlayAtSpecifiedRate || interruptedID != nil
    watchBuffer()
    noteStart()
    nowPlaying()
  }

  private func tick() {
    guard !engines.seeking, let t = current, let observed, observed === audio.currentItem else { return }
    if t.meshVersion != nil && t.duration == 0 {
      let seconds = observed.duration.seconds
      if seconds.isFinite && seconds > 0 {
        playbackQueue.updateDuration(seconds)
        nowPlaying()
      }
    }
    let at = audio.currentTime().seconds
    guard at.isFinite else { return }
    progress(t, at: at)
    noteStart()
    if (observed.asset as? AVURLAsset)?.url.isFileURL == false {
      checkReserve(at: at, seconds: observed.buffered(at: at), remaining: t.duration - at, active: playing)
    }
    if t.duration - at < 12, automaticNext != nil, standby == nil,
      audio.items().count == 1
    {
      planNext(waitForCache: false)
    }
    if transition == .fade { crossfade(t.duration - at) }
  }
  private func progress(_ t: Track, at: Double) {
    position = at
    if abs(Int(at) - savedSecond) >= 5 {
      if let progressID {
        Bookmark.savePosition(at, id: progressID, key: bookmarkKey)
        savedSecond = Int(at)
      } else {
        checkpoint()
      }
    }
    listening.advance(t, to: at)
  }

  private func finish() {
    guard wantsPlayback, interruptedID == nil, let t = current,
      !engines.seeking || position >= t.duration else { return }
    listening.finish(t)
    fillQueue()
    if let i = automaticNext {
      if transition == .gapless, let item = audio.currentItem, item !== observed {
        detach()
        begin(i)
        listening.usedPrepared = true
        attach(item)
        stateChanged()
      } else {
        select(i, direction: 1)
      }
    } else {
      playbackQueue.sleepAtEnd = false
      pause()
      detach()
      audio.removeAllItems()
      listening.resetTrack()
      position = 0
      checkpoint()
      nowPlaying()
    }
  }

  private func nowPlaying() {
    #if os(iOS)
      system.update(self)
    #endif
  }
}
