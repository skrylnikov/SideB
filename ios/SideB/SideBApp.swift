import SwiftUI

enum Appearance: String, CaseIterable {
  case system = "Система"
  case light = "Светлая"
  case dark = "Тёмная"
  var scheme: ColorScheme? {
    switch self {
    case .system: nil
    case .light: .light
    case .dark: .dark
    }
  }
}

struct SideBackdrop: View {
  var body: some View {
    ZStack {
      Color.paper
      RadialGradient(
        colors: [.coral.opacity(0.19), .clear], center: .topTrailing,
        startRadius: 0, endRadius: 520)
    }.ignoresSafeArea()
  }
}
extension View {
  func sidePage() -> some View {
    self.scrollContentBackground(.hidden).background { SideBackdrop() }
      .fontDesign(.rounded).buttonBorderShape(.capsule)
  }
}

@main
struct SideBApp: App {
  @UIApplicationDelegateAdaptor(TransferDelegate.self) private var transferDelegate
  @AppStorage("appearance") private var theme = Appearance.system
  @State private var model = Player.shared
  init() {
    WatchLink.shared.activate()
    SideBShortcuts.updateAppShortcutParameters()
  }
  @Environment(\.scenePhase) private var phase
  var body: some Scene {
    WindowGroup {
      Group {
        if let api = model.api {
          LibraryView(player: model, api: api).id(ObjectIdentifier(api))
        } else {
          SideBackdrop().overlay { ProgressView() }
        }
      }
      .preferredColorScheme(theme.scheme).fontDesign(.rounded).tint(.brandInk)
      .onChange(of: model.snapshot, initial: true) { WatchLink.shared.publish(model.snapshot) }
      .task { await model.restore() }
      .onOpenURL { url in Task { await model.openMusic(url) } }
      .onReceive(NotificationCenter.default.publisher(for: .NSCalendarDayChanged)) { _ in
        model.refreshMixes()
      }
      .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
        model.discardUnusedMetadata()
      }
      .onChange(of: phase) {
        if phase != .active { model.checkpoint() } else { model.reconnect(); model.scanMusic() }
        if phase == .background { Transfers.shared.background() }
      }
      .alert(
        "SideB",
        isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })
      ) {
        Button("Закрыть", role: .cancel) {}
      } message: {
        Text(model.error ?? "")
      }
    }
  }
}

extension Color {
  static let brandInk = Color(
    uiColor: UIColor { traits in
      traits.userInterfaceStyle == .dark
        ? UIColor(red: 1, green: 0.565, blue: 0.424, alpha: 1)
        : UIColor(red: 0.667, green: 0.216, blue: 0.086, alpha: 1)
    })
  static let paper = Color(
    uiColor: UIColor { traits in
      traits.userInterfaceStyle == .dark
        ? UIColor(red: 0.090, green: 0.090, blue: 0.082, alpha: 1)
        : UIColor(red: 0.984, green: 0.980, blue: 0.969, alpha: 1)
    })
  static let ink = Color(
    uiColor: UIColor {
      $0.userInterfaceStyle == .dark
        ? UIColor(white: 0.96, alpha: 1) : UIColor(white: 0.095, alpha: 1)
    })
  static let panel = Color(
    uiColor: UIColor {
      $0.userInterfaceStyle == .dark
        ? UIColor(white: 1, alpha: 0.105) : UIColor(white: 1, alpha: 0.62)
    })
  static let waxBlack = Color(white: 0.095)
}

struct RecordView: View {
  var body: some View {
    ZStack {
      Circle().fill(Color.waxBlack)
      ForEach(0..<14) { i in
        Circle().stroke(.white.opacity(0.13), lineWidth: 0.65)
          .scaleEffect(0.42 + Double(i) * 0.041)
      }
      Circle().fill(Color.coral).scaleEffect(0.38)
      Circle().fill(Color.paper).scaleEffect(0.065)
    }.aspectRatio(1, contentMode: .fit)
  }
}

struct LoginView: View {
  let player: Player
  @State private var address =
    UserDefaults.standard.string(forKey: "server")
    ?? (Bundle.main.object(forInfoDictionaryKey: "SideBServer") as? String) ?? ""
  @State private var importLocal = false
  @State private var password = ""
  @State private var remember = false
  var body: some View {
    ScrollView {
      VStack(spacing: 18) {
        RecordView().frame(width: 175, height: 175).shadow(
          color: .black.opacity(0.15), radius: 14, y: 10)
        Text("SideB").font(.sideTitle(50, relativeTo: .largeTitle)).tracking(-2.5)
        Toggle("Перенести локальный профиль", isOn: $importLocal)
        Text("Один раз для этого сервера. На сервер отправятся лайки и плейлисты, а при включённом хранении дат — история. Закреплённая музыка останется на iPhone. Исходный профиль сохранится.").font(.footnote).foregroundStyle(.secondary)
        Text("Подключить свой сервер").foregroundStyle(.secondary)
        VStack(spacing: 0) {
          TextField("Адрес сервера", text: $address)
            .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
            .padding()
          Divider()
          SecureField("Пароль владельца", text: $password).textContentType(.password).padding()
        }.background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 18))
        if address.lowercased().hasPrefix("https://") {
          RememberAccess(remember: $remember)
        }
        if address.lowercased().hasPrefix("http://") {
          Text("HTTP передаёт пароль без шифрования. Используйте только в доверенной сети.").font(
            .footnote
          ).foregroundStyle(.secondary)
        }
        Button {
          let secret = password
          password = ""
          Task { await player.connect(address: address, password: secret, remember: remember, importLocal: importLocal) }
        } label: {
          Group {
            if player.busy { ProgressView().tint(.waxBlack) } else { Text("Подключиться").bold() }
          }.frame(maxWidth: .infinity, minHeight: 52)
        }.background(Color.coral, in: Capsule()).foregroundStyle(Color.waxBlack)
          .disabled(player.busy || address.isEmpty || password.isEmpty)
        Text(
          "Укажите полный адрес SideB, например https://music.example.org или http://mac.local:3080."
        )
        .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
      }.padding(28).padding(.top, 40)
    }.sidePage()
  }
}

struct RememberAccess: View {
  @Binding var remember: Bool
  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      Toggle("Автоматический вход", isOn: $remember)
      Text("Сохранить пароль в Связке ключей этого iPhone для входа после перезапуска сервера.")
        .font(.footnote).foregroundStyle(.secondary)
    }
  }
}
struct RenewAccess: View {
  let player: Player
  let api: API
  @State private var password = ""
  @State private var remember = false
  @Environment(\.dismiss) private var dismiss
  var body: some View {
    NavigationStack {
      Form {
        Section(player.needsLogin ? "Сессия истекла" : "Автовход") {
          Text(api.root.host ?? "SideB")
          SecureField("Пароль владельца", text: $password).textContentType(.password)
          if api.root.scheme == "https" {
            RememberAccess(remember: $remember)
          } else {
            Text("HTTP передаёт пароль без шифрования.").font(.footnote)
          }
          Button("Войти") {
            let secret = password
            password = ""
            Task {
              await player.reauthenticate(secret, remember: remember)
              if !player.needsLogin && player.error == nil { dismiss() }
            }
          }.disabled(password.isEmpty || player.busy)
          if player.busy { ProgressView() }
          if let problem = player.error { Text(problem).foregroundStyle(.red) }
        }
        Text(
          "Скачанные записи и очередь сохранятся. После входа SideB отправит накопленные события.")
      }.sidePage().onAppear { remember = Account.password(address: api.address) != nil }
        .navigationTitle(
          "Подключение"
        ).navigationBarTitleDisplayMode(.inline)
        .toolbar { Button("Закрыть") { dismiss() } }
    }
  }
}
