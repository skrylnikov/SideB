import AVFoundation
#if os(iOS)
import MediaPlayer
import SwiftUI
#endif
import Observation
import UniformTypeIdentifiers

@MainActor @Observable final class MusicSources {
  @ObservationIgnored private var access: [URL] = []
  private(set) var scanTask: Task<Void, Never>?
  var scanning: Bool { scanTask != nil }
  private(set) var message = ""
  deinit { for url in access { url.stopAccessingSecurityScopedResource() } }

  func cancelScan() {
    scanTask?.cancel()
    scanTask = nil
  }

  func rescan(_ store: Offline, documents: URL = .documentsDirectory,
    completed: @escaping (Error?) -> Void)
  {
    scanTask?.cancel()
    scanTask = Task {
      let problem: Error?
      do {
        try Task.checkCancellation()
        try await store.analyzeImports()
        try Task.checkCancellation()
        try await scan(store, documents: documents)
        problem = nil
      } catch { problem = error }
      guard !Task.isCancelled else { return }
      scanTask = nil
      completed(problem)
    }
  }

  func connectFolder(_ url: URL, store: Offline) throws {
    guard url.startAccessingSecurityScopedResource() else { throw CocoaError(.fileReadNoPermission) }
    defer { url.stopAccessingSecurityScopedResource() }
    var prefs = store.preferences
    var folders = prefs.musicFolders ?? [:]
    let bookmark = try url.bookmarkData(options: .minimalBookmark)
    guard !folders.values.contains(bookmark) else { return }
    var name = url.lastPathComponent
    var i = 1
    while folders[name] != nil { i += 1; name = url.lastPathComponent + " (\(i))" }
    folders[name] = bookmark
    prefs.musicFolders = folders
    try store.configure(prefs)
  }

  func importFiles(_ urls: [URL], into store: Offline, api: API) async -> String? {
    var failures = [String]()
    for url in urls {
      guard !Task.isCancelled, api.guestStorage === store.journal else { return nil }
      do { try await store.importAudio(url, api: api) }
      catch { failures.append(url.lastPathComponent) }
    }
    guard !failures.isEmpty else { return nil }
    return "Не удалось импортировать файлов: \(failures.count). " + failures.prefix(3).joined(separator: ", ")
  }

  private struct File {
    let url: URL
    let key: String
  }

  private nonisolated static func files(in root: URL) throws -> [File] {
    let keys: Set<URLResourceKey> = [.isRegularFileKey, .isSymbolicLinkKey, .contentTypeKey,
      .contentModificationDateKey, .fileSizeKey, .ubiquitousItemDownloadingStatusKey]
    guard let items = FileManager.default.enumerator(at: root, includingPropertiesForKeys: Array(keys),
      options: [.skipsHiddenFiles, .skipsPackageDescendants]) else { throw CocoaError(.fileReadNoPermission) }
    var result: [File] = []
    for case let url as URL in items {
      try Task.checkCancellation()
      guard let values = try? url.resourceValues(forKeys: keys), values.isRegularFile == true,
        values.isSymbolicLink != true, values.contentType?.conforms(to: .audio) == true,
        values.ubiquitousItemDownloadingStatus != .notDownloaded,
        let size = values.fileSize, let date = values.contentModificationDate else { continue }
      result.append(File(url: url, key: "\(size):\(date.timeIntervalSince1970):\(url.path)"))
    }
    return result
  }

  @concurrent nonisolated private static func readIndex(_ url: URL) async -> [String: Track] {
    (try? JSONDecoder().decode([String: Track].self, from: Data(contentsOf: url))) ?? [:]
  }

  func scan(_ store: Offline, documents: URL = .documentsDirectory) async throws {
    var roots = [documents]
    var opened = [URL]()
    var issues = [String]()
    var prefs = store.preferences
    var renewed = false
    for (name, data) in prefs.musicFolders ?? [:] {
      var stale = false
      guard let url = try? URL(resolvingBookmarkData: data, bookmarkDataIsStale: &stale),
        url.startAccessingSecurityScopedResource() else {
        issues.append("Подключите папку «\(name)» заново")
        continue
      }
      opened.append(url)
      roots.append(url)
      if stale, let bookmark = try? url.bookmarkData(options: .minimalBookmark) {
        prefs.musicFolders?[name] = bookmark
        renewed = true
      }
    }
    defer { for url in opened { url.stopAccessingSecurityScopedResource() } }
    if renewed { try store.configure(prefs) }
    let old = await Self.readIndex(store.sourcesURL)
    var changed = false
    var cache = [String: Track]()
    var found = Offline.Linked()
    var failures = 0
    for root in roots {
      let work = Task.detached(priority: .utility) { try Self.files(in: root) }
      let files: [File]
      do {
        files = try await withTaskCancellationHandler {
          try await work.value
        } onCancel: { work.cancel() }
      } catch {
        try Task.checkCancellation()
        issues.append("Нет доступа к «\(root.lastPathComponent)»")
        continue
      }
      for file in files {
        try Task.checkCancellation()
        let track: Track
        if let known = old[file.key] { track = known }
        else {
          message = "Анализ файлов · \(found.count + 1)"
          guard let item = try? await Offline.inspectAudio(file.url, name: file.url.deletingPathExtension().lastPathComponent)
          else { failures += 1; continue }
          track = item
          changed = true
        }
        cache[file.key] = track
        found[track.id] = (track, file.url)
      }
    }
    #if os(iOS)
    if prefs.musicLibrary == true {
      if MPMediaLibrary.authorizationStatus() == .authorized {
        let items = MPMediaQuery.songs().items ?? []
        var count = 0
        for item in items {
          try Task.checkCancellation()
          guard !item.isCloudItem, !item.hasProtectedAsset, let url = item.assetURL,
            item.playbackDuration.isFinite, item.playbackDuration > 0 else { continue }
          let id = "music-\(item.persistentID)"
          var track = Track(id: id, title: item.title ?? "Без названия", artist: item.artist ?? "",
            album: item.albumTitle ?? "Музыка", format: url.pathExtension, albumArtist: item.albumArtist,
            track: String(item.albumTrackNumber), disc: String(item.discNumber), date: nil, genre: item.genre,
            recording: nil, release: nil, duration: item.playbackDuration, cover: false,
            added: Int(item.dateAdded.timeIntervalSince1970 * 1000), bitrate: nil, artists: nil)
          if let known = old[id], known.duration == track.duration {
            track.localSound = known.localSound
          } else {
            message = "Анализ медиатеки · \(count + 1)"
            track.localSound = try? await LocalSound.analyze(AVURLAsset(url: url), seconds: track.duration)
          }
          track.energy = track.localSound?.energy
          changed = true
          cache[id] = track
          found[id] = (track, url)
          count += 1
        }
        if count == 0 { issues.append("В «Музыке» нет доступных локальных треков без защиты") }
      } else { issues.append("Разрешите SideB доступ к медиатеке в настройках iOS") }
    }
    #endif
    try Task.checkCancellation()
    try await store.replaceLinked(found)
    swap(&access, &opened)
    if failures > 0 { issues.append("Не удалось прочитать файлов · \(failures)") }
    message = (["В подключённых источниках · \(found.count)"] + issues).joined(separator: "\n")
    if changed || cache.count != old.count { try store.saveSourceIndex(cache) }
  }
}

#if os(iOS)
struct MusicSourceSettings: View {
  let player: Player
  let store: Offline
  @State private var picking = false
  @State private var folder = false
  @State private var problem: String?
  @State private var requesting = false
  @Environment(\.openURL) private var openURL

  var body: some View {
    Form {
      Section {
        Button("Импортировать файлы", systemImage: "square.and.arrow.down") {
          folder = false
          picking = true
        }.disabled(player.busy)
        if player.busy { ProgressView("Импорт музыки") }
      } footer: {
        Text("SideB сохранит копии. Можно также открыть аудиофайл через «Поделиться» → SideB.")
      }
      Section {
        Toggle("Медиатека iPhone", isOn: Binding(
          get: { store.preferences.musicLibrary == true },
          set: { enabled in
            requesting = true
            Task {
              defer { requesting = false }
              if enabled, await MPMediaLibrary.requestAuthorization() != .authorized {
                problem = "Разрешите доступ к медиатеке в настройках iOS."
                return
              }
              guard player.saved === store else { return }
              player.configure { $0.musicLibrary = enabled }
              player.scanMusic()
            }
          })).disabled(requesting)
        if MPMediaLibrary.authorizationStatus() == .denied {
          Button("Открыть настройки iOS") { openURL(URL(string: UIApplication.openSettingsURLString)!) }
        }
      } footer: {
        Text("Доступны загруженные на iPhone записи из «Музыки» без защиты от копирования.")
      }
      Section {
        Label("На iPhone → SideB", systemImage: "folder.fill")
        ForEach((store.preferences.musicFolders ?? [:]).keys.sorted(), id: \.self) { name in
          HStack {
            Label(name, systemImage: "folder")
            Spacer()
            Button("Отключить") {
              player.configure { $0.musicFolders?[name] = nil }
              player.scanMusic()
            }.buttonStyle(.borderless)
          }
        }
        Button("Подключить папку", systemImage: "folder.badge.plus") {
          folder = true
          picking = true
        }
      } footer: {
        Text("Положите музыку в папку SideB в «Файлах» или подключите другую папку. При открытии приложения SideB проверяет вложенные папки и читает музыку без копирования.")
      }
      Section {
        if store.sources.scanning { ProgressView("Обновление библиотеки") }
        if !store.sources.message.isEmpty { Text(store.sources.message).font(.footnote) }
        Button("Обновить библиотеку", systemImage: "arrow.clockwise") { player.scanMusic() }
          .disabled(store.sources.scanning)
        if let message = problem ?? player.error { Text(message).foregroundStyle(.red) }
      }
    }
    .sidePage().navigationTitle("Музыка на iPhone").navigationBarTitleDisplayMode(.inline)
    .fileImporter(isPresented: $picking, allowedContentTypes: folder ? [.folder] : [.audio],
                  allowsMultipleSelection: !folder) { result in
      problem = nil
      do {
        let urls = try result.get()
        guard player.saved === store else { return }
        if folder, let url = urls.first {
          try store.sources.connectFolder(url, store: store)
          player.scanMusic()
        }
        else { Task { await player.importMusic(urls) } }
      } catch { problem = error.localizedDescription }
    }
  }
}
#endif
