import AVFoundation
import Foundation
import MediaPlayer
import AppKit
import CoreAudio
import ImageIO

// GPUI needs a PNG in memory. Keep the downloaded JPEG XL intact on disk.
@_cdecl("sb_thumbnail")
public func thumbnail(_ input: UnsafeRawPointer, _ count: Int, _ edge: Int,
                      _ output: UnsafeMutableRawPointer, _ capacity: Int) -> Int {
  autoreleasepool {
    guard let source = CGImageSourceCreateWithData(Data(bytes: input, count: count) as CFData, nil),
      CGImageSourceGetCount(source) == 1,
      let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
      let w = info[kCGImagePropertyPixelWidth] as? Int, (1...6000).contains(w),
      let h = info[kCGImagePropertyPixelHeight] as? Int, (1...6000).contains(h),
      w * h <= 24 * 1024 * 1024 else { return 0 }
    let options: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceThumbnailMaxPixelSize: min(edge, max(w, h))
    ]
    let png = NSMutableData()
    guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
      let dest = CGImageDestinationCreateWithData(png, "public.png" as CFString, 1, nil)
    else { return 0 }
    CGImageDestinationAddImage(dest, image, nil)
    guard CGImageDestinationFinalize(dest), png.length <= capacity else { return 0 }
    png.getBytes(output, length: png.length)
    return png.length
  }
}

// All transport calls come from GPUI's main thread. The libopus decoder owns
// its worker threads. Keep both players behind a single transport.
@MainActor private final class Deck {
  var direct: OpusStream?
  var fallback: AVPlayer?
  var observer: NSObjectProtocol?
  var source: URL!
  var token = ""
  var duration = 0.0
  var rate = 160
  var quality = 0
  var output = ""
  var adjustment: Float = 1 { didSet { applyGain() } }
  func applyGain() {
    direct?.volume = gain * adjustment
    fallback?.volume = gain * adjustment
  }
  var state: Int32 = 0
  var paused = false
  var monitor = StreamMonitor()
  var sampleTime = 0.0
  var upcoming: (url: URL, seconds: Double, index: Int32, rate: Int)?
  var promoted: Int32 = -1
  var gain: Float = 1 {
    didSet { applyGain() }
  }
  var bands = [Int](repeating: 0, count: 5)
  var commands = [Int32]()
  var registered = false
  var metadata: [String: Any] = [:]
  var lastSecond = -1
  var lastState: Int32 = -1

  func registerCommands() {
    guard !registered else { return }
    registered = true
    let center = MPRemoteCommandCenter.shared()
    let actions: [(MPRemoteCommand, Int32)] = [
      (center.playCommand, 1), (center.pauseCommand, 2), (center.togglePlayPauseCommand, 3),
      (center.nextTrackCommand, 4), (center.previousTrackCommand, 5)
    ]
    for (command, code) in actions {
      command.isEnabled = true
      command.addTarget { [weak self] _ in
        Task { @MainActor in self?.commands.append(code) }
        return .success
      }
    }
    center.changePlaybackPositionCommand.addTarget { [weak self] event in
      guard let pos = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime else {
        return .commandFailed
      }
      Task { @MainActor in self?.seek(pos) }
      return .success
    }
  }

  func publish(_ status: Int32) {
    guard !metadata.isEmpty else { return }
    let position = time()
    guard lastSecond != Int(position) || lastState != status else { return }
    lastSecond = Int(position)
    lastState = status
    metadata[MPNowPlayingInfoPropertyElapsedPlaybackTime] = position
    metadata[MPMediaItemPropertyPlaybackDuration] = duration
    metadata[MPNowPlayingInfoPropertyPlaybackRate] = status == 2 ? 1.0 : 0.0
    let center = MPNowPlayingInfoCenter.default()
    center.nowPlayingInfo = metadata
    center.playbackState = status == 2 ? .playing : .paused
  }

  func stop() {
    if !metadata.isEmpty {
      MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
      MPNowPlayingInfoCenter.default().playbackState = .stopped
      metadata.removeAll()
    }
    upcoming = nil
    promoted = -1
    commands.removeAll()
    if let observer { NotificationCenter.default.removeObserver(observer) }
    observer = nil
    fallback?.pause()
    fallback = nil
    direct?.stop()
    direct = nil
    token = ""
    paused = false
    state = 0
  }

  func request(_ source: URL, _ rate: Int) -> URLRequest {
    if source.isFileURL { return URLRequest(url: source) }
    var r = URLRequest(url: source.appendingPathComponent("opus\(rate)"))
    r.setValue("sideb=" + token, forHTTPHeaderField: "Cookie")
    r.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
    return r
  }

  func load(at position: Double?) {
    monitor = StreamMonitor()
    sampleTime = ProcessInfo.processInfo.systemUptime
    if position != nil { state = paused ? 0 : 1 }
    direct?.load(request(source, rate), seek: position, duration: duration)
  }

  func start(_ url: URL, _ cookie: String, _ seconds: Double, _ position: Double) {
    stop()
    source = url
    token = cookie
    duration = seconds
    rate = quality == 0 ? 160 : quality
    adjustment = 1
    if url.isFileURL && url.pathExtension.lowercased() != "opus" {
      rate = 0
      playAsset(url, position)
      return
    }
    let stream = OpusStream()
    if !output.isEmpty, let device = outputs().first(where: { $0.uid == output }) {
      do { try stream.route(to: device.id) }
      catch { state = -1; return }
    }
    stream.volume = gain
    direct = stream
    stream.equalize(bands, active: bands.contains { $0 != 0 })
    stream.event = { [weak self] event in
      guard let self else { return }
      switch event {
      case .update(_, let seconds, _, let playing):
        if seconds > 0 { self.duration = seconds }
        self.state = self.paused ? 0 : (playing ? 2 : 1)
      case .ended: self.state = 3
      case .advanced:
        guard let next = self.upcoming else { return }
        self.source = next.url
        self.duration = next.seconds
        self.rate = next.rate
        self.promoted = next.index
        self.upcoming = nil
        self.monitor = StreamMonitor()
        self.sampleTime = ProcessInfo.processInfo.systemUptime
      case .failed: self.recover()
      }
    }
    load(at: position)
  }

  var lowerRate: Int? { rate == 64 ? 48 : StreamMonitor.lower(rate) }

  func recover() {
    let pos = direct?.position ?? 0
    guard !source.isFileURL else { state = -1; return }
    if quality == 0, let lower = lowerRate {
      rate = lower
      load(at: pos)
      return
    }
    direct?.stop()
    direct = nil
    let profile = source.path.contains("/siftmesh/audio/") ? "apple-opus\(rate)" : "opus\(rate).m4a"
    playAsset(source.appendingPathComponent(profile), pos)
  }

  func playAsset(_ url: URL, _ pos: Double) {
    state = 1
    var options: [String:Any] = [:]
    if !url.isFileURL {
      guard let cookie = HTTPCookie(properties: [
        .name: "sideb", .value: token, .domain: source.host!, .path: source.path + "/",
        .secure: source.scheme == "https" ? "TRUE" : ""
      ]) else { state = -1; return }
      options = [AVURLAssetHTTPCookiesKey: [cookie], AVURLAssetOverrideMIMETypeKey: "audio/mp4"]
    }
    let asset = AVURLAsset(url: url, options: options)
    let item = AVPlayerItem(asset: asset)
    fallback = AVPlayer(playerItem: item)
    if !output.isEmpty { fallback?.audioOutputDeviceUniqueID = output }
    applyGain()
    observer = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime,
      object: item, queue: .main) { [weak self, weak item] _ in
      Task { @MainActor in
        if let item, self?.fallback?.currentItem === item { self?.state = 3 }
      }
    }
    if pos > 0 { seek(pos) }
    if !paused { fallback?.play() }
  }

  func seek(_ pos: Double) {
    upcoming = nil
    if let fallback { fallback.seek(to: CMTime(seconds: pos, preferredTimescale: 600)) }
    else { load(at: pos) }
  }
  func status() -> Int32 {
    guard state != 3 && state != -1 else { return state }
    if let fallback {
      if fallback.error != nil || fallback.currentItem?.status == .failed { return -1 }
      return Int32(fallback.timeControlStatus.rawValue)
    }
    if quality == 0, !paused, let direct, !source.isFileURL {
      let now = ProcessInfo.processInfo.systemUptime
      let elapsed = now - sampleTime
      sampleTime = now
      if monitor.sample(elapsed: elapsed, position: direct.position, end: direct.position + direct.ahead,
          duration: duration, waiting: state == 1) == .lower, let lower = lowerRate {
        rate = lower
        load(at: nil)
      }
    }
    return state
  }
}

@MainActor private let deck = Deck()
@_cdecl("sb_volume") @MainActor public func volume(_ percent: Int32) {
  deck.gain = Float(max(0, min(100, percent))) / 100
}
@_cdecl("sb_gain") @MainActor public func currentGain() -> Float {
  deck.direct?.volume ?? deck.fallback?.volume ?? deck.gain
}
@_cdecl("sb_start") @MainActor public func start(_ url: UnsafePointer<CChar>, _ token: UnsafePointer<CChar>, _ duration: Double, _ position: Double) {
  guard let source = URL(string: String(cString: url)) else { deck.stop(); deck.state = -1; return }
  deck.start(source, String(cString: token), duration, position)
}
@_cdecl("sb_stop") @MainActor public func stop() { deck.stop() }
@_cdecl("sb_seek") @MainActor public func seek(_ pos: Double) { deck.seek(pos) }
@_cdecl("sb_status") @MainActor public func status() -> Int32 {
  let status = deck.status()
  deck.publish(status)
  return status
}
@_cdecl("sb_rate") @MainActor public func rate() -> Int32 { Int32(deck.rate) }
@_cdecl("sb_time") @MainActor public func time() -> Double {
  let pos = deck.direct?.position ?? deck.fallback?.currentTime().seconds ?? 0
  return pos.isFinite ? pos : 0
}
@_cdecl("sb_toggle") @MainActor public func toggle() {
  deck.paused.toggle()
  if deck.paused { deck.direct?.pause(); deck.fallback?.pause() }
  else { deck.direct?.resume(); deck.fallback?.play() }
}

@_cdecl("sb_validate") public func validate(_ file: UnsafePointer<CChar>) -> Bool {
  let url = URL(fileURLWithPath: String(cString: file))
  guard let decoder = try? LocalOpus.open(url) else { return false }
  defer { op_free(decoder) }
  guard let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize,
        op_raw_total(decoder, -1) == Int64(size), op_pcm_total(decoder, -1) > 0 else { return false }
  var pcm = [Float](repeating: 0, count: 11520)
  var frames: Int64 = 0
  while true {
    let n = op_read_float_stereo(decoder, &pcm, 11520)
    if n < 0 { return false }
    if n == 0 { return frames == op_pcm_total(decoder, -1) }
    frames += Int64(n)
  }
}

@_cdecl("sb_plan") @MainActor public func plan(_ url: UnsafePointer<CChar>?, _ seconds: Double, _ index: Int32, _ mode: Int32) {
  guard let stream = deck.direct, deck.promoted < 0 else { return }
  guard mode > 0, let url, let source = URL(string: String(cString: url)), (!source.isFileURL || source.pathExtension.lowercased() == "opus") else {
    deck.upcoming = nil
    stream.cancelNext()
    return
  }
  let rate = deck.quality == 0 ? deck.rate : deck.quality
  deck.upcoming = (source, seconds, index, rate)
  stream.prepareNext(deck.request(source, rate), duration: seconds, fade: mode == 2)
}
@_cdecl("sb_advanced") @MainActor public func advanced() -> Int32 {
  defer { deck.promoted = -1 }
  return deck.promoted
}
@_cdecl("sb_eq") @MainActor public func equalizer(_ values: UnsafePointer<Int32>) {
  deck.bands = (0..<5).map { Int(values[$0]) }
  deck.direct?.equalize(deck.bands, active: deck.bands.contains { $0 != 0 })
}
@_cdecl("sb_title") @MainActor public func title(_ name: UnsafePointer<CChar>, _ artist: UnsafePointer<CChar>, _ album: UnsafePointer<CChar>) {
  deck.registerCommands()
  deck.metadata = [MPMediaItemPropertyTitle: String(cString: name),
    MPMediaItemPropertyArtist: String(cString: artist), MPMediaItemPropertyAlbumTitle: String(cString: album)]
  deck.lastSecond = -1
  deck.publish(deck.state)
}
@_cdecl("sb_command") @MainActor public func command() -> Int32 {
  deck.commands.isEmpty ? 0 : deck.commands.removeFirst()
}
@_cdecl("sb_ready") @MainActor public func ready() -> Bool {
  deck.source?.isFileURL == true || (deck.direct?.ahead ?? 0) >= 5
}

private struct Output: Encodable {
  let id: AudioDeviceID
  let uid: String
  let name: String
}
private func outputs() -> [Output] {
  var address = AudioObjectPropertyAddress(mSelector:kAudioHardwarePropertyDevices,
    mScope:kAudioObjectPropertyScopeGlobal, mElement:kAudioObjectPropertyElementMain)
  let system = AudioObjectID(kAudioObjectSystemObject)
  var bytes: UInt32 = 0
  guard AudioObjectGetPropertyDataSize(system,&address,0,nil,&bytes) == noErr, bytes > 0 else {return []}
  var ids = [AudioDeviceID](repeating:0,count:Int(bytes)/MemoryLayout<AudioDeviceID>.size)
  guard AudioObjectGetPropertyData(system,&address,0,nil,&bytes,&ids) == noErr else {return []}
  return ids.compactMap { id in
    var streams = AudioObjectPropertyAddress(mSelector:kAudioDevicePropertyStreams,
      mScope:kAudioDevicePropertyScopeOutput,mElement:kAudioObjectPropertyElementMain)
    var size: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(id,&streams,0,nil,&size) == noErr, size>0 else {return nil}
    func text(_ selector: AudioObjectPropertySelector) -> String? {
      var key = AudioObjectPropertyAddress(mSelector:selector,mScope:kAudioObjectPropertyScopeGlobal,
        mElement:kAudioObjectPropertyElementMain)
      var data: Unmanaged<CFString>?
      var count = UInt32(MemoryLayout.size(ofValue:data))
      guard AudioObjectGetPropertyData(id,&key,0,nil,&count,&data) == noErr,
        let data else {return nil}
      return data.takeRetainedValue() as String
    }
    guard let uid=text(kAudioDevicePropertyDeviceUID), let name=text(kAudioObjectPropertyName) else {return nil}
    return Output(id:id,uid:uid,name:name)
  }
}
@_cdecl("sb_outputs") @MainActor public func outputList() -> UnsafeMutablePointer<CChar>? {
  guard let data=try? JSONEncoder().encode(outputs()) else {return nil}
  return strdup(String(decoding:data,as:UTF8.self))
}
@_cdecl("sb_free_outputs") public func freeList(_ list: UnsafeMutablePointer<CChar>) { free(list) }
@_cdecl("sb_route") @MainActor public func route(_ output: UnsafePointer<CChar>, _ quality:Int32) {
  deck.output=String(cString:output)
  deck.quality=Int(quality)
}
@_cdecl("sb_normalize") @MainActor public func normalize(_ db: Double, _ peak: Double) {
  deck.adjustment=ReplayGain(db:db,peak:peak).volume
}
@_cdecl("sb_float") @MainActor public func floating(_ on:Bool) {
  for window in NSApp.windows where window.title.hasPrefix("SideB · ") {
    window.level = on ? .floating : .normal
  }
}
@_cdecl("sb_is_floating") @MainActor public func isFloating() -> Bool {
  NSApp.windows.contains { $0.title.hasPrefix("SideB · ") && $0.level == .floating }
}

// Both buffers contain side × side tightly packed BGRA pixels. vImage rotates
// about the centre, with positive angles measured counter-clockwise.
import Accelerate
@_cdecl("sb_rotate_label") public func rotateLabel(_ src: UnsafeRawPointer,
    _ dst: UnsafeMutableRawPointer, _ side: Int, _ radians: Float) -> Bool {
  let n = vImagePixelCount(side)
  var input = vImage_Buffer(data: UnsafeMutableRawPointer(mutating: src), height: n, width: n, rowBytes: side * 4)
  var output = vImage_Buffer(data: dst, height: n, width: n, rowBytes: side * 4)
  return vImageRotate_ARGB8888(&input, &output, nil, -radians, [0,0,0,0],
    vImage_Flags(kvImageDoNotTile | kvImageEdgeExtend)) == kvImageNoError
}


@_cdecl("sb_reduce_motion")
public func sb_reduce_motion() -> Bool {
  NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
}

import SwiftUI

@_cdecl("sb_lyrics")
public func readLyrics(_ path: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>? {
  let file = URL(fileURLWithPath: String(cString: path))
  guard let lines = try? LyricLine.load(file), let data = try? JSONEncoder().encode(lines) else {
    return nil
  }
  return strdup(String(decoding: data, as: UTF8.self))
}

@_cdecl("sb_listening_report") @MainActor
public func listeningReport(_ bytes: UnsafeRawPointer, _ count: Int, _ light: Bool) -> Bool {
  guard let owner = NSApp.keyWindow, owner.attachedSheet == nil,
    let events = try? JSONDecoder().decode([Listen].self, from: Data(bytes: bytes, count: count))
  else { return false }
  let panel = NSPanel(
    contentRect: NSRect(x: 0, y: 0, width: 600, height: min(690, owner.frame.height - 44)),
    styleMask: [.titled, .resizable], backing: .buffered, defer: false)
  panel.title = "Статистика"
  panel.appearance = NSAppearance(named: light ? .aqua : .darkAqua)
  let report = VStack(spacing: 0) {
    HStack {
      Text("Статистика").font(.sideTitle(25))
      Spacer()
      Button("Готово") { [weak owner, weak panel] in
        if let panel { owner?.endSheet(panel) }
      }.keyboardShortcut(.cancelAction)
    }.padding()
    ListeningReport(events: events)
  }.tint(
    light ? Color(red: 0.667, green: 0.216, blue: 0.086) : Color(red: 1, green: 0.565, blue: 0.424))
  panel.contentView = NSHostingView(rootView: report)
  owner.beginSheet(panel)
  return true
}
