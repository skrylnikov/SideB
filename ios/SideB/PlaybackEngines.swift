import AVFoundation
import Foundation

extension AVPlayerItem {
  var opusRate: Int? {
    guard let url = (asset as? AVURLAsset)?.url, !url.isFileURL else { return nil }
    if url.lastPathComponent.hasPrefix("apple-opus") {
      return Int(url.lastPathComponent.dropFirst("apple-opus".count))
    }
    guard url.lastPathComponent.hasPrefix("opus")
    else { return nil }
    return Int(url.deletingPathExtension().lastPathComponent.dropFirst(4))
  }

  func buffered(at position: Double) -> Double {
    var end = position
    for value in loadedTimeRanges {
      let range = value.timeRangeValue
      if range.start.seconds <= position + 0.1, range.end.seconds.isFinite {
        end = max(end, range.end.seconds)
      }
    }
    return end - position
  }
}

@MainActor final class PlaybackEngines {
  private(set) var audio = AVQueuePlayer()
  private(set) var standby: AVQueuePlayer?
  private var outgoing: AVQueuePlayer?
  private(set) var observed: AVPlayerItem?
  #if os(iOS) || OPUS_TEST
    let opus = OpusPlayback()
    private var direct: OpusStream? { opus.stream }

    func startOpus(timing: OpusFeed.Timing?, event: @escaping (OpusStream, OpusStream.Event) -> Void) throws -> OpusStream {
      clearAudio()
      try activateSession()
      let stream = opus.open(timing: timing, event: event)
      #if os(iOS) || EQ_TEST
        stream.equalize(equalizer.bands, active: equalizer.enabled)
      #endif
      return stream
    }
  #endif

  var onTick: (() -> Void)?
  var onState: (() -> Void)?
  var onEnd: (() -> Void)?
  var onError: ((AVPlayerItem) -> Void)?
  private var pendingSeek: UUID?
  var seeking: Bool { pendingSeek != nil }
  private var stallTask: Task<Void, Never>?
  private var periodic: Any?
  private var state: NSKeyValueObservation?
  private var status: NSKeyValueObservation?
  private var ended: NSObjectProtocol?
  private var endGeneration = 0
  private var failed: NSObjectProtocol?
  private var fadeTask: Task<Void, Never>?
  private var ramp: Task<Void, Never>?
  private var volumeTarget: Float = 1

  init() { observeAudio() }

  isolated deinit {
    detach()
    stopFade()
    if let periodic { audio.removeTimeObserver(periodic) }
  }

  private func observeAudio() {
    periodic = audio.addPeriodicTimeObserver(
      forInterval: CMTime(seconds: 0.5, preferredTimescale: 600), queue: .main
    ) { [weak self, weak audio] _ in
      Task { @MainActor in
        guard let self, self.audio === audio else { return }
        self.onTick?()
      }
    }
    state = audio.observe(\.timeControlStatus, options: [.new]) { [weak self] player, _ in
      Task { @MainActor in
        guard let self, self.audio === player else { return }
        self.onState?()
      }
    }
  }

  #if os(iOS) || EQ_TEST
    let equalizer = Equalizer()
    func adjustEQ(_ gains: [Int], active: Bool) {
      let install = !equalizer.enabled && active
      equalizer.set(gains, active: active)
      #if os(iOS) || OPUS_TEST
        direct?.equalize(equalizer.bands, active: equalizer.enabled)
      #endif
      guard install else { return }
      for item in audio.items() { equalizer.install(item) }
      if let item = standby?.currentItem { equalizer.install(item) }
      if let item = outgoing?.currentItem { equalizer.install(item) }
    }
  #endif
  func makeItem(_ track: Track, file: URL?, api: API, kbps: Int?, reserve: Double)
    -> AVPlayerItem
  {
    let item = AVPlayerItem(asset: file.map { AVURLAsset(url: $0) } ?? api.asset(track, opus: kbps))
    if file == nil { item.preferredForwardBufferDuration = max(kbps == 160 ? 8 : 12, reserve) }
    #if os(iOS) || EQ_TEST
      equalizer.install(item)
    #endif
    return item
  }

  func attach(_ item: AVPlayerItem) {
    observed = item
    audio.actionAtItemEnd = .advance
    status = item.observe(\.status, options: [.initial, .new]) { [weak self] item, _ in
      guard item.status == .failed else { return }
      Task { @MainActor in self?.onError?(item) }
    }
    ended = NotificationCenter.default.addObserver(
      forName: AVPlayerItem.didPlayToEndTimeNotification, object: item, queue: .main
    ) { [weak self, weak item] _ in
      // Pause or seek can supersede this notification before AVQueuePlayer advances.
      let generation = MainActor.assumeIsolated { self?.endGeneration }
      Task { @MainActor in
        guard let self, let item, self.observed === item, self.endGeneration == generation else { return }
        self.onEnd?()
      }
    }
    failed = NotificationCenter.default.addObserver(
      forName: AVPlayerItem.failedToPlayToEndTimeNotification, object: item, queue: .main
    ) { [weak self, weak item] _ in
      Task { @MainActor in if let item { self?.onError?(item) } }
    }
  }

  func detach() {
    pendingSeek = nil
    stopMonitoring()
    #if os(iOS) || OPUS_TEST
      opus.stop()
    #endif
    ramp?.cancel()
    observed = nil
    standby = nil
    status = nil
    if let ended { NotificationCenter.default.removeObserver(ended) }
    if let failed { NotificationCenter.default.removeObserver(failed) }
    ended = nil
    failed = nil
  }

  private func activateSession() throws {
    #if os(iOS)
      let session = AVAudioSession.sharedInstance()
      try session.setCategory(.playback, mode: .default)
      try session.setActive(true)
    #endif
  }

  func resume() throws -> Bool {
    #if os(iOS) || OPUS_TEST
      if let direct {
        try activateSession()
        direct.resume()
        return true
      }
    #endif
    guard let observed, audio.currentItem === observed else { return false }
    try activateSession()
    audio.play()
    return true
  }

  func pause() {
    endGeneration += 1
    stopMonitoring()
    #if os(iOS) || OPUS_TEST
      direct?.pause()
    #endif
    audio.pause()
  }

  func seek(to position: Double, completed: @escaping (Bool) -> Void) {
    endGeneration += 1
    let request = UUID()
    pendingSeek = request
    audio.seek(to: CMTime(seconds: position, preferredTimescale: 600),
      toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] finished in
      Task { @MainActor in
        guard let self, self.pendingSeek == request else { return }
        self.pendingSeek = nil
        completed(finished)
      }
    }
  }

  func stopMonitoring() {
    stallTask?.cancel()
    stallTask = nil
  }

  func monitorBuffer(state: @escaping () -> (position: Double, duration: Double, waiting: Bool)?,
    decision: @escaping (StreamMonitor.Decision) -> Void)
  {
    stopMonitoring()
    stallTask = Task { [weak self] in
      var monitor = StreamMonitor()
      var last = ProcessInfo.processInfo.systemUptime
      while !Task.isCancelled {
        do { try await Task.sleep(for: .milliseconds(500)) } catch { return }
        guard let self else { return }
        let now = ProcessInfo.processInfo.systemUptime
        defer { last = now }
        guard let sample = state() else { continue }
        guard let (position, ahead) = buffer(fallback: sample.position) else { return }
        decision(monitor.sample(elapsed: now - last, position: position, end: position + ahead,
          duration: sample.duration, waiting: sample.waiting))
      }
    }
  }

  private func buffer(fallback: Double) -> (Double, Double)? {
    #if os(iOS) || OPUS_TEST
      if let direct { return (direct.position, direct.ahead) }
    #endif
    guard let item = observed, audio.currentItem === item else { return nil }
    let at = position(item, fallback: fallback)
    return (at, item.buffered(at: at))
  }

  func position(_ item: AVPlayerItem, fallback: Double) -> Double {
    let at = item.currentTime().seconds
    return !seeking && at.isFinite && at > 0 ? at : fallback
  }

  private func clearAudio() {
    audio.pause()
    audio.removeAllItems()
  }

  func clearPrepared() {
    standby?.pause()
    standby = nil
    for item in audio.items().dropFirst() { audio.remove(item) }
  }

  func prepare(_ item: AVPlayerItem, gapless: Bool) {
    if gapless {
      if audio.canInsert(item, after: audio.currentItem) {
        audio.insert(item, after: audio.currentItem)
      }
    } else {
      standby = AVQueuePlayer(playerItem: item)
      standby?.actionAtItemEnd = .pause
    }
  }

  func takeOver(_ incoming: AVQueuePlayer, fadeFor remaining: Double = 0) {
    let old = audio
    if let periodic { old.removeTimeObserver(periodic) }
    state = nil
    audio = incoming
    observeAudio()
    guard remaining > 0 else { old.pause(); return }
    let oldVolume = old.volume
    audio.volume = 0
    outgoing = old
    fadeTask = Task { [weak self] in
      let start = ContinuousClock.now
      while let self, !Task.isCancelled {
        let elapsed = start.duration(to: .now).components
        let ratio = min(
          1, (Double(elapsed.seconds) + Double(elapsed.attoseconds) * 1e-18) / remaining)
        self.audio.volume = self.volumeTarget * Float(sin(ratio * .pi / 2))
        old.volume = oldVolume * Float(cos(ratio * .pi / 2))
        if ratio >= 1 {
          old.pause()
          self.outgoing = nil
          break
        }
        try? await Task.sleep(for: .milliseconds(40))
      }
    }
  }

  func stopFade() {
    fadeTask?.cancel()
    fadeTask = nil
    outgoing?.pause()
    outgoing = nil
  }

  func adjustVolume(_ target: Float, immediate: Bool) {
    volumeTarget = target
    ramp?.cancel()
    #if os(iOS) || OPUS_TEST
      if let direct { direct.volume = volumeTarget; return }
    #endif
    guard outgoing == nil else { return }
    let start = audio.volume
    let end = volumeTarget
    if immediate || start == end {
      audio.volume = end
      return
    }
    ramp = Task { [weak self] in
      for step in 1...20 {
        guard !Task.isCancelled else { return }
        self?.audio.volume = start + (end - start) * Float(step) / 20
        do { try await Task.sleep(for: .milliseconds(25)) } catch { return }
      }
    }
  }
}
