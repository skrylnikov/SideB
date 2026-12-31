#if os(iOS) || OPUS_TEST || SIDEB_DESKTOP
import AVFoundation
import Foundation
import Accelerate

enum LocalOpus {
  static func open(_ file: URL) throws -> OpaquePointer {
    guard file.isFileURL, let decoder = op_open_file(file.path, nil) else {
      throw URLError(.cannotDecodeContentData)
    }
    return decoder
  }

  nonisolated static func validate(_ file: URL) async throws {
    let decoder = try open(file)
    defer { op_free(decoder) }
    var pcm = [Float](repeating: 0, count: 11520)
    let size = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    guard op_raw_total(decoder, -1) == Int64(size), op_pcm_total(decoder, -1) > 0,
      op_read_float_stereo(decoder, &pcm, 11520) > 0 else {
      throw URLError(.cannotDecodeContentData)
    }
  }

  #if !SIDEB_DESKTOP
  nonisolated static func metadata(_ file: URL) async throws -> (duration: Double, gain: Double?) {
    try Task.checkCancellation()
    let decoder = try open(file)
    defer { op_free(decoder) }
    var gain: Int32 = 0
    let db = op_tags(decoder, 0).flatMap { opus_tags_get_track_gain($0, &gain) == 0 ? Double(gain) / 256 : nil }
    return (Double(op_pcm_total(decoder, -1)) / 48000, db)
  }

  static func waveform(_ file: URL) throws -> [UInt8] {
    let decoder = try open(file)
    defer { op_free(decoder) }
    let frames = op_pcm_total(decoder, -1)
    guard frames > 0 else { throw URLError(.cannotDecodeContentData) }
    var levels = [Double](repeating: 0, count: 384)
    var counts = [Int](repeating: 0, count: 384)
    var pcm = [Float](repeating: 0, count: 11520)
    var cursor: Int64 = 0
    while true {
      try Task.checkCancellation()
      let n = Int(op_read_float_stereo(decoder, &pcm, 11520))
      guard n >= 0 else { throw URLError(.cannotDecodeContentData) }
      if n == 0 { break }
      var start = 0
      while start < n {
        let bin = min(383, Int(Double(cursor) * 384 / Double(frames)))
        let boundary = Int64(ceil(Double(bin + 1) * Double(frames) / 384))
        let end = min(n, start + max(1, Int(boundary - cursor)))
        levels[bin] += Double(vDSP.sumOfSquares(pcm[(start * 2)..<(end * 2)]))
        counts[bin] += (end - start) * 2
        cursor += Int64(end - start)
        start = end
      }
    }
    return Offline.waveformBytes(levels, counts)
  }
  #endif
}

// A duplicate descriptor survives the atomic move into the cache. Only verified
// ranges are visible to the decoder, even after an out-of-order seek.
final class OpusFeed: @unchecked Sendable {
  private let lock = NSCondition()
  private var fd: Int32 = -1
  private var available = IndexSet()
  private var readEnd = 0

  func verifiedBytesAhead() -> Int {
    lock.lock()
    defer { lock.unlock() }
    // A verified tail after a seek cannot cover a gap before it.
    return (available.rangeView.first { $0.contains(readEnd) }?.upperBound ?? readEnd) - readEnd
  }
  private var ended = false
  @MainActor var interrupted = false
  @MainActor var ready: ((Int, Int) -> Void)? {
    didSet { if let first { ready?(first.0, first.1) } }
  }
  @MainActor private var first: (Int, Int)?
  struct Timing: Sendable {
    let received: TimeInterval
    let waitMS, peerMS: Int

    func details(start: TimeInterval, active: TimeInterval) -> String {
      let first = max(0, Int((received - start) * 1000))
      let decode = max(0, Int((active - start) * 1000) - first)
      let ready = max(0, first - waitMS)
      var parts = ["Метаданные и очередь \(ready)"]
      if peerMS >= 0 && waitMS <= first {
        parts.append("пир ≈\(peerMS)")
        parts.append("первый блок \(waitMS - peerMS)")
      } else {
        parts.append("первый блок \(first - ready)")
      }
      parts.append("декодер и буфер \(decode)")
      return parts.joined(separator: " · ") + " мс"
    }
  }
  @MainActor private(set) var timing: Timing?

  deinit { if fd >= 0 { close(fd) } }

  func receive(_ file: Int32, index: Int, offset: Int, count: Int, length: Int,
    waitMS: Int = 0, peerMS: Int = -1) {
    lock.lock()
    defer { lock.broadcast(); lock.unlock() }
    if fd < 0 {
      fd = dup(file)
      guard fd >= 0 else { return }
      let timing = Timing(received: ProcessInfo.processInfo.systemUptime, waitMS: waitMS, peerMS: peerMS)
      Task { @MainActor in
        self.timing = timing
        self.first = (index, length)
        self.ready?(index, length)
      }
    }
    available.insert(integersIn: offset..<(offset + count))
  }

  func finish() {
    lock.lock()
    ended = true
    lock.broadcast()
    lock.unlock()
  }

  fileprivate func wakeReaders() {
    lock.lock()
    lock.broadcast()
    lock.unlock()
  }

  func read(_ dst: UnsafeMutablePointer<UInt8>, at offset: Int, size: Int, cancelled: () -> Bool) -> Int32 {
    lock.lock()
    #if os(iOS)
      if !available.contains(offset) && !ended && !cancelled() {
        sideb_guest_request(UInt(bitPattern: Unmanaged.passUnretained(self).toOpaque()), UInt(offset))
      }
    #endif
    while !available.contains(offset) && !ended && !cancelled() {
      lock.wait()
    }
    let end = available.rangeView.first { $0.contains(offset) }?.upperBound ?? offset
    let count = min(size, end - offset)
    if count > 0 { readEnd = offset + count }
    lock.unlock()
    guard count > 0, !cancelled() else { return -1 }
    let n = pread(fd, dst, count, off_t(offset))
    return n > 0 ? Int32(n) : -1
  }
}

// libopusfile has synchronous callbacks. Only the decoder worker waits for data.
private final class OpusInput: @unchecked Sendable {
  private var request: URLRequest
  private let session: URLSession?
  private var cursor = 0
  private var length: Int?
  private var start = 0
  private var bytes = Data()
  private let lock = NSLock()
  private var stopped = false
  // Count completed buffers, not reserved slots. Cancellation may discard
  // decoded buffers before AVAudioPlayerNode ever schedules them.
  let completed = DispatchSemaphore(value: 0)
  var cancelled: Bool { lock.withLock { stopped } }

  let feed: OpusFeed?
  var feedSize: Int? { feed == nil ? nil : length }
  init(_ request: URLRequest, feed: OpusFeed?, size: Int?) {
    self.feed = feed
    self.length = size
    self.request = request
    if request.url?.isFileURL == true {
      session = nil
      return
    }
    let config = URLSessionConfiguration.ephemeral
    config.urlCache = nil
    config.httpShouldSetCookies = false
    config.timeoutIntervalForRequest = 18
    session = URLSession(configuration: config)
  }
  func cancel() {
    lock.withLock { stopped = true }
    // A seek replaces the reader but keeps the same feed alive.
    feed?.wakeReaders()
    session?.invalidateAndCancel()
    completed.signal()
  }

  private final class Result: @unchecked Sendable {
    let ready = DispatchSemaphore(value: 0)
    var body: Data?
    var reply: HTTPURLResponse?
  }

  private func fetch() -> Bool {
    guard let session else { return false }
    let count = length == nil ? 16384 : 65536
    request.setValue("bytes=\(cursor)-\(cursor + count - 1)", forHTTPHeaderField: "Range")
    let result = Result()
    lock.lock()
    guard !stopped else { lock.unlock(); return false }
    session.dataTask(with: request) { data, reply, _ in
      result.body = data
      result.reply = reply as? HTTPURLResponse
      result.ready.signal()
    }.resume()
    lock.unlock()
    guard result.ready.wait(timeout: .now() + 22) == .success, !cancelled,
      let reply = result.reply, reply.statusCode == 206,
      let url = reply.url, url.host == request.url?.host, url.scheme == request.url?.scheme,
      url.port == request.url?.port, let body = result.body, !body.isEmpty, body.count <= count,
      let header = reply.value(forHTTPHeaderField: "Content-Range"),
      let total = Int(header.split(separator: "/").last ?? ""),
      header == "bytes \(cursor)-\(cursor + body.count - 1)/\(total)",
      cursor + body.count <= total, length == nil || length == total
    else { return false }
    // Keep the redirect's variant pinned even when peer speeds change.
    request.url = url
    length = total
    start = cursor
    bytes = body
    return true
  }

  private func read(_ dst: UnsafeMutablePointer<UInt8>, size: Int) -> Int32 {
    if cancelled { return -1 }
    if cursor == length || size == 0 { return 0 }
    if let feed {
      let n = feed.read(dst, at: cursor, size: size) { self.cancelled }
      if n > 0 { cursor += Int(n) }
      return n
    }
    if cursor < start || cursor >= start + bytes.count {
      guard fetch() else { return -1 }
    }
    let n = min(size, start + bytes.count - cursor)
    bytes.copyBytes(to: dst, from: (cursor - start)..<(cursor - start + n))
    cursor += n
    return Int32(n)
  }

  private func seek(_ offset: Int64, _ origin: Int32) -> Int32 {
    guard let length else { return -1 }
    let base = origin == SEEK_SET ? 0 : origin == SEEK_CUR ? cursor : length
    guard offset >= -Int64(base), offset <= Int64(length - base) else { return -1 }
    cursor = base + Int(offset)
    return 0
  }

  enum Failure: Error { case input, invalid, seek, decode }
  private func open(seekable: Bool) throws -> OpaquePointer {
    if feed == nil, let url = request.url, url.isFileURL { return try LocalOpus.open(url) }
    // Preload so SEEK_CUR and SEEK_END have a known content length at open.
    if feed == nil { guard fetch(), bytes.starts(with: "OggS".utf8) else { throw Failure.input } }
    var callbacks = OpusFileCallbacks()
    callbacks.read = { context, dst, size in
      Unmanaged<OpusInput>.fromOpaque(context!).takeUnretainedValue().read(dst!, size: Int(size))
    }
    if seekable {
      callbacks.seek = { context, offset, origin in
        Unmanaged<OpusInput>.fromOpaque(context!).takeUnretainedValue().seek(offset, origin)
      }
      callbacks.tell = { context in
        Int64(Unmanaged<OpusInput>.fromOpaque(context!).takeUnretainedValue().cursor)
      }
    }
    var error: Int32 = 0
    guard let decoder = op_open_callbacks(Unmanaged.passUnretained(self).toOpaque(),
      &callbacks, nil, 0, &error) else { throw Failure.invalid }
    return decoder
  }

  func decode(from frame: Int64, duration: Double, send: @escaping (AVAudioPCMBuffer, Double, Int?) -> Void) throws {
    let decoder = try open(seekable: frame > 0 || (duration <= 0 && feed == nil))
    defer { op_free(decoder) }
    let seconds = Double(op_pcm_total(decoder, -1)) / 48000
    // Non-seekable HTTP streams expose their total size in Content-Range.
    let bits = Double(op_bitrate(decoder, -1))
    let kbps = bits > 0 ? bits / 1000 : Double(length ?? 0) / 125 / duration
    let average = (1...10000).contains(kbps) ? Int(kbps.rounded()) : nil
    if frame > 0 && op_pcm_seek(decoder, frame) != 0 { throw Failure.seek }
    let format = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 2)!
    // Keep room for one final 120 ms packet in the decoder, not in every queued block.
    let target = 4800, packet = 5760
    var pcm = [Float](repeating: 0, count: 2 * (target + packet))
    var initialBuffers = 60
    while !cancelled {
      if initialBuffers > 0 { initialBuffers -= 1 } else { completed.wait() }
      if cancelled { return }
      var frames = 0
      while frames < target {
        let n = pcm.withUnsafeMutableBufferPointer {
          op_read_float_stereo(decoder, $0.baseAddress! + 2 * frames, Int32(2 * packet))
        }
        guard n >= 0 else { throw Failure.decode }
        if n == 0 { break }
        frames += Int(n)
      }
      if frames == 0 { return }
      let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames))!
      let channels = buffer.floatChannelData!
      for i in 0..<frames {
        channels[0][i] = pcm[2 * i]
        channels[1][i] = pcm[2 * i + 1]
      }
      buffer.frameLength = AVAudioFrameCount(frames)
      send(buffer, seconds, average)
      if frames < target { return }
    }
  }
}

@MainActor final class OpusStream {
  enum Event {
    case update(position: Double, duration: Double, ahead: Double, playing: Bool)
    case advanced, ended, failed
  }
  var event: ((Event) -> Void)?
  private let engine = AVAudioEngine()
  #if SIDEB_DESKTOP
  func route(to device: AudioDeviceID) throws {
    try engine.outputNode.auAudioUnit.setDeviceID(device)
  }
  #endif
  private let node = AVAudioPlayerNode()
  private let eq = AVAudioUnitEQ(numberOfBands: 5)
  private struct Block {
    let pcm: AVAudioPCMBuffer
    let input: OpusInput
    var frames: Int64 { Int64(pcm.frameLength) }
  }

  @MainActor private final class Source {
    var input: OpusInput?
    var url: URL?
    var buffers: [Block] = []
    var inFlight = 0
    var delivered: Int64 = 0
    var decoded: Int64 = 0
    var duration = 0.0
    var averageRate: Int?
    var eof = false
    var failed = false
    var remaining: Int64 {
      buffers.dropFirst(inFlight).reduce(0) { $0 + $1.frames }
    }
    deinit { input?.cancel() }
  }

  private var current = Source()
  private var next: Source?
  private var fade = false
  private var committed = false
  private var generation = 0
  private var paused = false
  var averageRate: Int? { current.averageRate }
  var localFile: URL? { current.url?.isFileURL == true ? current.url : nil }
  var preparedURL: URL? { next?.url }
  var prepared: Bool { next?.buffers.isEmpty == false && next?.failed == false }
  #if OPUS_TEST
    private(set) var lastOverlap: Int64?
    private(set) var queuedBeforeBoundary = false
    var rendering: Bool { engine.isRunning }
    var queuedFrames: (blocks: Int, used: Int, capacity: Int) {
      let blocks = current.buffers + (next?.buffers ?? [])
      return (blocks.count, blocks.reduce(0) { $0 + Int($1.pcm.frameLength) },
        blocks.reduce(0) { $0 + Int($1.pcm.frameCapacity) })
    }
  #endif
  private var observer: NSObjectProtocol?
  var volume: Float {
    get { node.volume }
    set { node.volume = newValue }
  }
  var position: Double { Double(current.delivered) / 48000 }
  var ahead: Double { Double(current.decoded - current.delivered) / 48000 }
  var usesTorrent: Bool { current.input?.feed != nil }
  var interrupted: Bool { current.input?.feed?.interrupted == true }
  var torrentReserve: Double? {
    guard let input = current.input, let feed = input.feed, let size = input.feedSize, size > 0,
      current.duration > 0 else { return nil }
    return ahead + Double(feed.verifiedBytesAhead()) * current.duration / Double(size)
  }
  init() {
    let format = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 2)!
    engine.attach(node)
    engine.attach(eq)
    engine.connect(node, to: eq, format: format)
    engine.connect(eq, to: engine.mainMixerNode, format: format)
    for (band, hz) in zip(eq.bands, [60, 230, 910, 3600, 12000]) {
      band.filterType = .parametric
      band.frequency = Float(hz)
      band.bandwidth = 1.8
      band.bypass = false
    }
    observer = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange,
      object: engine, queue: .main) { [weak self] _ in
      Task { @MainActor in
        guard let self, self.current.input != nil, !self.engine.isRunning else { return }
        self.event?(.failed)
      }
    }
  }
  deinit {
    if let observer { NotificationCenter.default.removeObserver(observer) }
  }
  func equalize(_ bands: [Int], active: Bool) {
    for (filter, db) in zip(eq.bands, bands) { filter.gain = Float(db) }
    eq.bypass = !active
  }
  func pause() {
    paused = true
    node.pause()
    engine.pause()
    update()
  }

  func resume() {
    paused = false
    pump()
    update()
  }

  func stop() {
    generation += 1
    current.input?.cancel()
    next?.input?.cancel()
    next = nil
    node.stop()
    engine.stop()
    current.buffers.removeAll()
    current.inFlight = 0
    event = nil
  }

  private func update() {
    if current.failed && current.buffers.isEmpty && !paused {
      event?(.failed)
    } else if current.eof && current.buffers.isEmpty && !paused && !committed {
      event?(.ended)
    } else {
      event?(.update(position: position, duration: current.duration, ahead: ahead,
        playing: !paused && current.inFlight > 0))
    }
  }

  func cancelNext() {
    next?.input?.cancel()
    next = nil
    guard committed else { return }
    // A queue edit or sleep timer can arrive after the next audio was submitted.
    // Requeue the original tail, which we never modified in place.
    generation += 1
    committed = false
    node.stop()
    current.inFlight = 0
    pump()
  }

  func updateDuration(_ seconds: Double) { current.duration = seconds }

  func completedFile(_ url: URL, duration: Double) {
    current.url = url
    current.duration = duration
    if interrupted && !current.eof {
      current.failed = false
      decode(URLRequest(url: url), into: current, duration: duration)
    }
  }

  func prepareNext(_ request: URLRequest, duration: Double, fade: Bool) {
    if next?.url == request.url && self.fade == fade { return }
    cancelNext()
    self.fade = fade
    let source = Source()
    next = source
    decode(request, into: source, duration: duration)
  }

  // With no explicit seek, append the next quality exactly after the queued PCM.
  func load(_ request: URLRequest, seek: Double? = nil, duration known: Double,
    feed: OpusFeed? = nil, size: Int? = nil) {
    let continuing = current.url == request.url ? current.input : nil
    if let seek {
      generation += 1
      current.input?.cancel()
      next?.input?.cancel()
      next = nil
      committed = false
      node.stop()
      current = Source()
      current.delivered = Int64(max(0, seek) * 48000)
      current.decoded = current.delivered
    } else if committed || current.eof {
      return
    }
    decode(request, into: current, duration: known, feed: feed ?? continuing?.feed, size: size ?? continuing?.feedSize)
    update()
  }

  private func decode(_ request: URLRequest, into source: Source, duration known: Double, feed: OpusFeed? = nil, size: Int? = nil) {
    source.input?.cancel()
    let input = OpusInput(request, feed: feed, size: size)
    source.input = input
    source.url = request.url
    source.duration = known
    source.averageRate = nil
    let frame = source.decoded
    DispatchQueue.global(qos: .userInitiated).async { [weak self, weak source] in
      do {
        try input.decode(from: frame, duration: known) { [weak self, weak source] buffer, seconds, average in
          DispatchQueue.main.async {
            guard let self, let source, source.input === input, !input.cancelled else { return }
            source.averageRate = average
            if seconds > 0 { source.duration = seconds }
            let block = Block(pcm: buffer, input: input)
            source.decoded += block.frames
            source.buffers.append(block)
            let starting = self.current.inFlight == 0
            self.pump()
            if starting && self.current.inFlight > 0 { self.update() }
          }
        }
        DispatchQueue.main.async {
          guard let self, let source, source.input === input, !input.cancelled else { return }
          source.eof = true
          self.pump()
          if source === self.current { self.update() }
        }
      } catch {
        DispatchQueue.main.async {
          guard let self, let source, source.input === input, !input.cancelled else { return }
          source.failed = true
          // A disconnected feed can still have seconds of verified PCM queued.
          if source === self.current && (!self.interrupted || source.buffers.isEmpty) { self.event?(.failed) }
        }
      }
    }
  }

  // The decoder keeps about six seconds ready. Submit only a few buffers to
  // Core Audio so the last five seconds can still be mixed or cancelled.
  private func pump() {
    guard !paused, event != nil else { return }
    while current.inFlight + (next?.inFlight ?? 0) < 4 {
      if !committed, current.eof, let next, prepared {
        let tail = current.remaining
        let canFade = fade && current.duration > 10 && next.duration > 10
        if tail == 0 || (canFade && tail <= 240000 && next.decoded >= tail) {
          if tail > 0 {
            Self.mix(tail: current.buffers.dropFirst(current.inFlight).map(\.pcm),
              head: next.buffers.map(\.pcm), frames: Int(tail))
          }
          committed = true
          #if OPUS_TEST
            lastOverlap = tail
            queuedBeforeBoundary = current.inFlight > 0
          #endif
        }
      }
      let source = committed ? next! : current
      guard source.inFlight < source.buffers.count else { break }
      let block = source.buffers[source.inFlight]
      source.inFlight += 1
      let epoch = generation
      node.scheduleBuffer(block.pcm, completionCallbackType: .dataPlayedBack) { [weak self, weak source] _ in
        block.input.completed.signal()
        DispatchQueue.main.async {
          guard let self, let source, self.generation == epoch else { return }
          source.buffers.removeFirst()
          source.inFlight -= 1
          source.delivered += block.frames
          self.pump()
          self.update()
        }
      }
    }
    if committed, current.inFlight == 0, let incoming = next {
      current.input?.cancel()
      current = incoming
      next = nil
      committed = false
      event?(.advanced)
      if incoming.failed { event?(.failed); return }
    }
    if current.inFlight > 0 && !node.isPlaying {
      do {
        if !engine.isRunning { try engine.start() }
        node.play()
      } catch { event?(.failed) }
    }
  }

  // Equal-power envelope over the actual overlap, independent of packet boundaries.
  static func mix(tail: [AVAudioPCMBuffer], head: [AVAudioPCMBuffer], frames: Int) {
    var a = 0, b = 0, i = 0, j = 0
    let step = Float.pi / (2 * Float(max(1, frames - 1)))
    var offset = 0
    while offset < frames {
      let left = tail[a].floatChannelData!
      let right = head[b].floatChannelData!
      let endA = Int(tail[a].frameLength), endB = Int(head[b].frameLength)
      let count = min(endA - i, endB - j, frames - offset)
      for k in 0..<count {
        let theta = Float(offset + k) * step
        let fadeOut = cos(theta), fadeIn = sin(theta)
        for channel in 0..<2 {
          let value = left[channel][i + k] * fadeOut + right[channel][j + k] * fadeIn
          right[channel][j + k] = min(1, max(-1, value))
        }
      }
      offset += count
      i += count
      j += count
      if i == endA { i = 0; a += 1 }
      if j == endB { j = 0; b += 1 }
    }
  }
}
#endif
