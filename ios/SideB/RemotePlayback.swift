import Foundation

extension Player {
  static let shared = Player()
  var snapshot: RemoteSnapshot {
    guard api != nil else { return RemoteSnapshot(notice: "Войдите в SideB на iPhone.") }
    guard let current else { return RemoteSnapshot(title: "SideB", artist: "Выберите музыку") }
    return RemoteSnapshot(
      title: current.title, artist: current.artist, playing: playing || buffering,
      liked: isLiked(current), trackID: current.id, canLike: canLikeCurrent)
  }
  func prepareRemote() async {
    #if os(iOS)
      if api == nil { await restore() }
    #endif
    for _ in 0..<80 where busy && songs.isEmpty {
      if Task.isCancelled { return }
      try? await Task.sleep(for: .milliseconds(100))
    }
  }
  func execute(_ action: RemoteAction, trackID: String? = nil) async -> RemoteSnapshot {
    let target = trackID ?? current?.id
    let client = api
    await prepareRemote()
    guard api != nil, !Task.isCancelled else { return snapshot }
    func problem(_ message: String) -> RemoteSnapshot {
      var result = snapshot
      result.notice = message
      return result
    }
    switch action {
    case .status: break
    case .wave:
      guard !songs.isEmpty else { return problem("В библиотеке нет треков.") }
      guard startWave(.mix) else { return problem("Нет подходящих треков.") }
    case .favorites:
      guard !favorites.isEmpty else { return problem("В любимых пока нет треков.") }
      play(favorites, shuffled: true)
    case .downloads:
      guard let tracks = saved?.tracks, !tracks.isEmpty else {
        return problem("Сначала скачайте музыку в SideB.")
      }
      play(tracks, shuffled: true)
    case .resume, .pause, .toggle:
      guard current != nil else { return problem("Сначала выберите музыку.") }
      if action == .toggle { toggle() } else { setPlaying(action == .resume) }
    case .next:
      guard canAdvance else { return problem("Очередь закончилась.") }
      move(1)
    case .previous:
      guard index > 0 else { return problem("Это первый трек.") }
      move(-1)
    case .like:
      guard let current else { return problem("Сначала выберите трек.") }
      guard (client == nil || client === api), target == nil || target == current.id
      else { return problem("Трек уже сменился.") }
      guard current.meshVersion == nil else { return problem("Для этого трека лайк недоступен.") }
      guard perform(.like(true)) == .success else { return problem("Не удалось сохранить лайк.") }
    }
    #if os(iOS)
      WatchLink.shared.publish(snapshot)
    #endif
    return snapshot
  }
}
