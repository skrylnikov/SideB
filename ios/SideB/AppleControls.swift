import AppIntents
import WatchConnectivity

struct WaveMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "Моя волна"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.wave)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}
struct FavoritesMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "Любимые"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.favorites)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}
struct DownloadsMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "Скачанные треки"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.downloads)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}
struct NextMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "Следующий трек"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.next)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}
struct PreviousMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "Предыдущий трек"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.previous)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}
struct LikeMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "В любимые"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.like)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}
struct ResumeMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "Продолжить"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.resume)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}
struct PauseMusic: AudioPlaybackIntent {
  static let title: LocalizedStringResource = "Пауза"
  @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
    let state = await Player.shared.execute(.pause)
    return .result(dialog: "\(state.notice ?? state.title)")
  }
}

struct SideBShortcuts: AppShortcutsProvider {
  static var appShortcuts: [AppShortcut] {
    AppShortcut(
      intent: WaveMusic(),
      phrases: ["Включи мою волну в \(.applicationName)", "Запусти волну в \(.applicationName)"],
      shortTitle: "Моя волна", systemImageName: "waveform")
    AppShortcut(
      intent: FavoritesMusic(), phrases: ["Включи любимые в \(.applicationName)"],
      shortTitle: "Любимые", systemImageName: "heart.fill")
    AppShortcut(
      intent: DownloadsMusic(), phrases: ["Включи скачанное в \(.applicationName)"],
      shortTitle: "Скачанные треки", systemImageName: "arrow.down.circle.fill")
    AppShortcut(
      intent: ResumeMusic(), phrases: ["Продолжи воспроизведение в \(.applicationName)"],
      shortTitle: "Продолжить", systemImageName: "play.fill")
    AppShortcut(
      intent: PauseMusic(), phrases: ["Поставь на паузу в \(.applicationName)"],
      shortTitle: "Пауза", systemImageName: "pause.fill")
    AppShortcut(
      intent: NextMusic(), phrases: ["Следующий трек в \(.applicationName)"],
      shortTitle: "Следующий трек", systemImageName: "forward.end.fill")
    AppShortcut(
      intent: PreviousMusic(), phrases: ["Предыдущий трек в \(.applicationName)"],
      shortTitle: "Предыдущий трек", systemImageName: "backward.end.fill")
    AppShortcut(
      intent: LikeMusic(), phrases: ["Добавь в любимые в \(.applicationName)"],
      shortTitle: "В любимые", systemImageName: "heart")
  }
}

final class WatchLink: NSObject, WCSessionDelegate {
  static let shared = WatchLink()
  @MainActor private var last: RemoteSnapshot?
  func activate() {
    guard WCSession.isSupported() else { return }
    WCSession.default.delegate = self
    WCSession.default.activate()
  }
  @MainActor func publish(_ state: RemoteSnapshot) {
    guard WCSession.isSupported() else { return }
    let session = WCSession.default
    guard session.activationState == .activated, session.isPaired, session.isWatchAppInstalled,
      last != state
    else { return }
    do {
      try session.updateApplicationContext(state.packet)
      last = state
    } catch { last = nil }
  }
  func session(
    _ session: WCSession, activationDidCompleteWith activationState: WCSessionActivationState,
    error: Error?
  ) {
    Task { @MainActor in
      self.last = nil
      self.publish(Player.shared.snapshot)
    }
  }
  func sessionDidBecomeInactive(_ session: WCSession) {}
  func sessionDidDeactivate(_ session: WCSession) { session.activate() }
  func session(
    _ session: WCSession, didReceiveMessage message: [String: Any],
    replyHandler: @escaping ([String: Any]) -> Void
  ) {
    guard let key = message["action"] as? String, let action = RemoteAction(rawValue: key) else {
      replyHandler([:])
      return
    }
    let trackID = message["trackID"] as? String
    Task { @MainActor in
      let result = await Player.shared.execute(action, trackID: trackID)
      replyHandler(result.packet)
    }
  }
}
