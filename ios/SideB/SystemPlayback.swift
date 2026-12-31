import Foundation
import MediaPlayer

enum SystemCommand: Sendable {
  case play, pause, toggle, next, previous
  case seek(Double), like(Bool)
}

extension Player {
  var canLikeCurrent: Bool {
    guard let current, let saved else { return false }
    return current.meshVersion == nil && saved.journal.storageError == nil
  }

  var systemInfo: [String: Any]? {
    guard let track = current, api != nil else { return nil }
    var info: [String: Any] = [
      MPMediaItemPropertyTitle: track.title, MPMediaItemPropertyArtist: track.artist,
      MPMediaItemPropertyAlbumTitle: track.album,
      MPNowPlayingInfoPropertyElapsedPlaybackTime: position,
      MPNowPlayingInfoPropertyPlaybackRate: playing ? 1.0 : 0.0,
      MPNowPlayingInfoPropertyPlaybackQueueIndex: index,
      MPNowPlayingInfoPropertyPlaybackQueueCount: queue.count,
    ]
    if track.duration.isFinite && track.duration > 0 { info[MPMediaItemPropertyPlaybackDuration] = track.duration }
    return info
  }

  func perform(_ command: SystemCommand) -> MPRemoteCommandHandlerStatus {
    guard let current, api != nil else { return .noActionableNowPlayingItem }
    switch command {
    case .play: setPlaying(true)
    case .pause: setPlaying(false)
    case .toggle: toggle()
    case .next:
      guard canAdvance else { return .noSuchContent }
      move(1)
    case .previous:
      guard index > 0 else { return .noSuchContent }
      move(-1)
    case .seek(let seconds):
      guard seconds.isFinite, current.duration.isFinite, current.duration > 0 else { return .commandFailed }
      seek(seconds)
    case .like(let liked):
      guard canLikeCurrent, setLiked(liked, for: current) else { return .commandFailed }
    }
    return .success
  }
}

#if os(iOS)
import AVFoundation
import UIKit

@MainActor final class SystemPlayback {
  private let remote = MPRemoteCommandCenter.shared()
  private var targets: [(MPRemoteCommand, Any)] = []
  private var observers: [NSObjectProtocol] = []
  private var coverTask: Task<Void, Never>?
  private var cover: MPMediaItemArtwork?
  private var trackID: String?
  private weak var client: API?

  isolated deinit {
    coverTask?.cancel()
    for (command, token) in targets { command.removeTarget(token) }
    for observer in observers { NotificationCenter.default.removeObserver(observer) }
  }

  func connect(_ player: Player) {
    func register(_ command: MPRemoteCommand, _ action: @escaping @Sendable (MPRemoteCommandEvent) -> SystemCommand?) {
      command.isEnabled = false
      let token = command.addTarget { @Sendable [weak player] event in
        guard let action = action(event) else { return .commandFailed }
        // MediaPlayer expects a synchronous result, including storage failures.
        let perform = { @MainActor [weak player] in
          player?.perform(action) ?? MPRemoteCommandHandlerStatus.noActionableNowPlayingItem
        }
        if Thread.isMainThread { return MainActor.assumeIsolated { perform() } }
        return DispatchQueue.main.sync { perform() }
      }
      targets.append((command, token))
    }
    register(remote.playCommand) { _ in .play }
    register(remote.pauseCommand) { _ in .pause }
    register(remote.togglePlayPauseCommand) { _ in .toggle }
    register(remote.nextTrackCommand) { _ in .next }
    register(remote.previousTrackCommand) { _ in .previous }
    register(remote.changePlaybackPositionCommand) {
      ($0 as? MPChangePlaybackPositionCommandEvent).map { .seek($0.positionTime) }
    }
    register(remote.likeCommand) {
      ($0 as? MPFeedbackCommandEvent).map { .like(!$0.isNegative) }
    }

    let center = NotificationCenter.default
    let session = AVAudioSession.sharedInstance()
    observers.append(center.addObserver(forName: AVAudioSession.interruptionNotification, object: session,
      queue: .main) { [weak player] note in
        guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
          let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
        let options = AVAudioSession.InterruptionOptions(rawValue: note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0)
        MainActor.assumeIsolated {
          if type == .began { player?.interrupt() }
          else { player?.endInterruption(resume: options.contains(.shouldResume)) }
        }
      })
    observers.append(center.addObserver(forName: AVAudioSession.routeChangeNotification, object: session,
      queue: .main) { [weak player] note in
        guard let reason = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
          reason == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue else { return }
        MainActor.assumeIsolated { player?.setPlaying(false) }
      })
  }

  func update(_ player: Player) {
    WatchLink.shared.publish(player.snapshot)
    guard let track = player.current, let api = player.api, var info = player.systemInfo else {
      coverTask?.cancel()
      coverTask = nil
      cover = nil
      trackID = nil
      client = nil
      for (command, _) in targets { command.isEnabled = false }
      remote.likeCommand.isActive = false
      MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
      return
    }
    if track.id != trackID || client !== api {
      trackID = track.id
      client = api
      coverTask?.cancel()
      cover = nil
      if track.cover == true || api.isGuest {
        let local = player.saved?.coverFile(track)
        let offline = player.offline
        coverTask = Task { [weak self, weak player] in
          guard let data = try? await api.artwork(track, local: local, offline: offline),
            !Task.isCancelled, let self, let player, player.api === api, player.current?.id == track.id,
            let image = UIImage(data: data) else { return }
          cover = MPMediaItemArtwork(boundsSize: image.size) { _ in image }
          update(player)
        }
      }
    }

    remote.playCommand.isEnabled = true
    remote.pauseCommand.isEnabled = true
    remote.togglePlayPauseCommand.isEnabled = true
    remote.previousTrackCommand.isEnabled = player.index > 0
    remote.nextTrackCommand.isEnabled = player.canAdvance
    let canSeek = track.duration.isFinite && track.duration > 0
    remote.changePlaybackPositionCommand.isEnabled = canSeek
    let liked = player.isLiked(track)
    remote.likeCommand.isEnabled = player.canLikeCurrent
    remote.likeCommand.isActive = liked
    remote.likeCommand.localizedTitle = liked ? "Убрать из любимых" : "Добавить в любимые"
    remote.likeCommand.localizedShortTitle = liked ? "Убрать" : "В любимые"
    if let cover { info[MPMediaItemPropertyArtwork] = cover }
    MPNowPlayingInfoCenter.default().nowPlayingInfo = info
  }
}
#endif
