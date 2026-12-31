import Foundation
import Network

@MainActor final class PlayerNetwork {
  private(set) var available = true
  private(set) var wifi = false
  private var retry: Task<Void, Never>?
  private var recovery: Task<Void, Never>?
  private(set) var refreshing = false
  var playback = PlaybackRecovery()

  enum Resolution { case interrupted, resume, stop }

  #if os(iOS)
    private let monitor = NWPathMonitor()
    var cellular: Bool {
      let path = monitor.currentPath
      return path.status == .satisfied && path.usesInterfaceType(.cellular) && !path.isConstrained
    }

    func observe(_ changed: @escaping @MainActor (Bool, Bool) -> Void) {
      monitor.pathUpdateHandler = { path in
        let connected = path.status == .satisfied
        let wifi = connected && path.usesInterfaceType(.wifi) && !path.isConstrained && !path.isExpensive
        Task { @MainActor in changed(connected, wifi) }
      }
      monitor.start(queue: DispatchQueue(label: "dev.dskr.sideb.network"))
    }
  #endif

  isolated deinit {
    cancel()
    #if os(iOS)
      monitor.cancel()
    #endif
  }

  @discardableResult
  func update(connected: Bool, wifi: Bool) -> Bool {
    let restored = connected && !available
    available = connected
    self.wifi = connected && wifi
    if !connected { cancel() }
    return restored
  }

  func cancel() {
    cancelRetry()
    cancelRecovery()
  }

  func cancelRetry() {
    retry?.cancel()
    retry = nil
  }

  func cancelRecovery() {
    recovery?.cancel()
    recovery = nil
    refreshing = false
  }

  func retryLater(_ reconnect: @escaping () -> Void) {
    cancelRetry()
    guard available else { return }
    retry = Task { [weak self] in
      do { try await Task.sleep(for: .seconds(45)) } catch { return }
      guard let self, !Task.isCancelled else { return }
      self.retry = nil
      reconnect()
    }
  }

  func checkStall(_ resume: @escaping () -> Void) {
    guard !refreshing else { return }
    cancelRecovery()
    recovery = Task { [weak self] in
      do { try await Task.sleep(for: .seconds(1)) } catch { return }
      guard let self, !Task.isCancelled else { return }
      self.recovery = nil
      resume()
    }
  }

  func refreshStream(_ api: API, session: PlayerSession, refresh: @escaping () async -> Void,
    resolve: @escaping (Resolution) -> Void)
  {
    guard !refreshing else { return }
    cancelRecovery()
    refreshing = true
    let token = api.token
    recovery = Task { [weak self] in
      defer { if !Task.isCancelled { self?.refreshing = false; self?.recovery = nil } }
      guard !Task.isCancelled, session.api === api else { return }
      if session.canReconnect { await refresh() }
      guard !Task.isCancelled, session.api === api else { return }
      if session.offline || session.needsLogin || session.waitingForServer {
        resolve(.interrupted)
      } else if token != api.token {
        resolve(.resume)
      } else if self?.playback.retry() == true {
        do { try await Task.sleep(for: .seconds(1)) } catch { return }
        guard !Task.isCancelled, session.api === api, !session.offline, session.canReconnect, self?.available == true else { return }
        resolve(.resume)
      } else {
        resolve(.stop)
      }
    }
  }
}
