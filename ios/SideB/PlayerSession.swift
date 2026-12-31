import Foundation
import Observation

@MainActor @Observable
final class PlayerSession {
  private enum Mode { case online, disconnected, manual }
  private var mode = Mode.online
  var offline: Bool { mode != .online }
  var canReconnect: Bool { mode != .manual && !needsLogin }
  private(set) var api: API?
  private(set) var needsLogin = false
  var waitingForServer = false
  private(set) var syncing = false
  private(set) var syncProblem: String?
  @ObservationIgnored private var sending: Task<Void, Never>?

  func attach(_ client: API?) {
    cancelSync()
    syncProblem = nil
    needsLogin = false
    waitingForServer = false
    mode = .online
    api = client
  }

  func useDownloads(manual: Bool) {
    if mode != .manual { mode = manual ? .manual : .disconnected }
  }

  func useLibrary() { mode = .online }

  func expire() {
    needsLogin = true
    cancelSync()
  }

  func cancelSync() {
    sending?.cancel()
    sending = nil
    syncing = false
  }

  func sync(_ journal: OfflineJournal, listsChanged: @escaping ([Playlist]) -> Void,
    failed: @escaping (Error) -> Void)
  {
    guard let api, !api.isGuest, !offline, !api.paused, !needsLogin, !syncing, journal.unsent > 0 else { return }
    syncing = true
    sending = Task {
      defer { if !Task.isCancelled { syncing = false } }
      do {
        while !Task.isCancelled && !offline && journal.unsent > 0 {
          if journal.pendingEvents {
            try await journal.flushBatch(api.send)
          } else if journal.pendingLists {
            try await journal.flushList(api)
            if !Task.isCancelled { listsChanged(journal.playlists) }
          } else { break }
        }
        if !Task.isCancelled { syncProblem = nil }
      } catch {
        guard !Task.isCancelled else { return }
        if case APIError.expired = error { return failed(error) }
        syncProblem = error.localizedDescription
        failed(error)
      }
    }
  }

  func library(from client: API) async throws -> Library? {
    if mode == .manual { mode = .disconnected }
    await sending?.value
    guard api === client, canReconnect else { return nil }
    return try await client.library()
  }

  #if os(iOS)
    static func storedClient() -> API? {
      guard !UserDefaults.standard.bool(forKey: "guest.active"),
        let address = UserDefaults.standard.string(forKey: "server"),
        let token = Account.restore(address: address) else { return nil }
      return try? API(address: address, token: token)
    }

    func configure(_ client: API, renewed: @escaping (String?) -> Void, expired: @escaping () -> Void) {
      let address = client.address
      client.renewalPassword = { Account.password(address: address) }
      client.didRenew = { [weak self, weak client] token in
        guard let self, let client, self.api === client else { return }
        self.needsLogin = false
        renewed(Self.persist(client, token: token, password: Account.password(address: address)))
      }
      client.expired = { [weak self, weak client] in
        guard let self, let client, self.api === client else { return }
        expired()
      }
    }

    static func persist(_ client: API, token: String, password: String?) -> String? {
      if Account.save(address: client.address, token: token, password: password) { return nil }
      Account.clear()
      return "Связка ключей недоступна. После перезапуска потребуется вход."
    }

    func reauthenticate(_ client: API, password: String, remember: Bool) async throws -> String? {
      try await client.login(password)
      guard api === client, let token = client.token else { throw CancellationError() }
      needsLogin = false
      return Self.persist(client, token: token, password: remember ? password : nil)
    }
  #endif
}
