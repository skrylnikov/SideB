import Foundation

enum RemoteAction: String, CaseIterable {
  case status, resume, pause, wave, favorites, downloads, toggle, next, previous, like
  var title: String {
    switch self {
    case .resume: "Продолжить"
    case .pause: "Пауза"
    case .status: "Обновить"
    case .wave: "Моя волна"
    case .favorites: "Любимые"
    case .downloads: "Офлайн"
    case .toggle: "Пуск / пауза"
    case .next: "Следующий"
    case .previous: "Предыдущий"
    case .like: "В любимые"
    }
  }
  var symbol: String {
    switch self {
    case .resume: "play.fill"
    case .pause: "pause.fill"
    case .status: "arrow.clockwise"
    case .wave: "waveform"
    case .favorites, .like: "heart.fill"
    case .downloads: "arrow.down.circle.fill"
    case .toggle: "playpause.fill"
    case .next: "forward.end.fill"
    case .previous: "backward.end.fill"
    }
  }
}

struct RemoteSnapshot: Codable, Equatable {
  var title = ""
  var artist = ""
  var playing = false
  var liked = false
  var trackID: String?
  var canLike: Bool?
  var notice: String?
  var packet: [String: Any] { ["state": (try? JSONEncoder().encode(self)) ?? Data()] }
  static func decode(_ packet: [String: Any]) -> RemoteSnapshot? {
    guard let data = packet["state"] as? Data else { return nil }
    return try? JSONDecoder().decode(Self.self, from: data)
  }
}

#if os(iOS)
  import AppIntents

  enum SideBAction: String, AppEnum {
    case wave, favorites, downloads, toggle, next, previous, like
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Действие SideB"
    static let caseDisplayRepresentations: [SideBAction: DisplayRepresentation] = [
      .wave: "Моя волна", .favorites: "Любимые", .downloads: "Скачанные треки",
      .toggle: "Пуск или пауза", .next: "Следующий трек", .previous: "Предыдущий трек",
      .like: "В любимые",
    ]
    var command: RemoteAction { RemoteAction(rawValue: rawValue)! }
  }

  // AudioPlaybackIntent executes in the containing app, including from WidgetKit.
  struct SideBIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Управлять SideB"
    static let description = IntentDescription("Запускает музыку и управляет воспроизведением.")
    @Parameter(title: "Действие") var action: SideBAction
    init() {}
    init(_ value: SideBAction) { action = value }
    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
      #if WIDGET
        return .result(dialog: "Откройте SideB на iPhone.")
      #else
        let snapshot = await Player.shared.execute(action.command)
        if let notice = snapshot.notice { return .result(dialog: "\(notice)") }
        return .result(dialog: "\(snapshot.title)")
      #endif
    }
  }
#endif
