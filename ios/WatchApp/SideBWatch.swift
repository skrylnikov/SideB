import SwiftUI
import WatchConnectivity

final class Remote: NSObject, ObservableObject, WCSessionDelegate {
  @Published var snapshot = RemoteSnapshot()
  @Published var sending = false
  @Published var problem: String?
  override init() {
    super.init()
    let session = WCSession.default
    session.delegate = self
    session.activate()
  }
  @MainActor func send(_ action: RemoteAction) {
    guard !sending, WCSession.default.activationState == .activated else { return }
    sending = true
    problem = nil
    var message = ["action": action.rawValue]
    if action == .like { message["trackID"] = snapshot.trackID }
    WCSession.default.sendMessage(
      message,
      replyHandler: { packet in
        let value = RemoteSnapshot.decode(packet)
        Task { @MainActor in
          self.sending = false
          if let value {
            self.snapshot = value
            self.problem = value.notice
          } else {
            self.problem = "Обновите приложение SideB."
          }
        }
      },
      errorHandler: { _ in
        Task { @MainActor in
          self.sending = false
          self.problem = "Проверьте связь с iPhone."
        }
      })
  }
  func session(
    _ session: WCSession, activationDidCompleteWith activationState: WCSessionActivationState,
    error: Error?
  ) {
    let state = RemoteSnapshot.decode(session.receivedApplicationContext)
    Task { @MainActor in
      if let state { self.snapshot = state }
      if activationState == .activated {
        self.send(.status)
      } else {
        self.problem = "Нет связи с iPhone."
      }
    }
  }
  func session(_ session: WCSession, didReceiveApplicationContext applicationContext: [String: Any])
  {
    guard let state = RemoteSnapshot.decode(applicationContext) else { return }
    Task { @MainActor in
      self.snapshot = state
      self.problem = state.notice
    }
  }
}

@main struct SideBWatch: App {
  @StateObject private var remote = Remote()
  @Environment(\.scenePhase) private var phase
  private func control(_ action: RemoteAction) -> some View {
    Button {
      remote.send(action)
    } label: {
      Image(
        systemName: action == .toggle
          ? (remote.snapshot.playing ? "pause.fill" : "play.fill") : action.symbol
      )
      .frame(maxWidth: .infinity)
    }.accessibilityLabel(action.title)
  }
  var body: some Scene {
    WindowGroup {
      ScrollView {
        VStack(spacing: 6) {
          Text(remote.snapshot.title.isEmpty ? "SideB" : remote.snapshot.title).font(.headline)
            .lineLimit(2)
          Text(remote.snapshot.artist).font(.caption).foregroundStyle(.secondary).lineLimit(1)
          HStack {
            control(.previous)
            control(.toggle).tint(.orange)
            control(.next)
          }
          if let problem = remote.problem { Text(problem).font(.caption).foregroundStyle(.orange) }
          if remote.sending { ProgressView() }
          ForEach([RemoteAction.wave, .favorites, .downloads, .like, .status], id: \.self) {
            action in
            Button {
              remote.send(action)
            } label: {
              Label(
                action == .like && remote.snapshot.liked ? "В любимых" : action.title,
                systemImage: action.symbol)
            }.disabled(action == .like && (remote.snapshot.liked || remote.snapshot.canLike == false || remote.snapshot.title.isEmpty))
          }
        }.disabled(remote.sending)
      }.onChange(of: phase) { if phase == .active { remote.send(.status) } }
    }
  }
}
