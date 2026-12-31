import SwiftUI

struct MeshView: View {
  let player: Player
  let api: API
  var seed: Track?
  @State private var text = ""
  @State private var guest = false
  @State private var busy = false
  @State private var problem: String?
  @State private var result: MeshResult?
  @State private var remote: [Track] = []
  private var direct: Guest? {
    if player.serverPaused || seed?.fromMesh == true || (seed == nil && guest) { return player.meshReader }
    return player.guest
  }
  private func searchStreams(_ track: Track) {
    busy = true
    remote = []
    problem = nil
    searchTask = Task {
      defer { busy = false }
      do {
        let tracks: [Track]
        if let source = direct {
          tracks = try await source.similar(track)
        } else {
          tracks = try await api.distributedTracks(for: track)
        }
        guard !Task.isCancelled else { return }
        remote = tracks
        if tracks.isEmpty { problem = "Сейчас на других узлах нет доступных раздач." }
      } catch {
        if !Task.isCancelled { problem = "Не удалось получить раздачи. Попробуйте позже." }
      }
    }
  }
  @State private var searchTask: Task<Void, Never>?
  private var trimmed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }
  private var valid: Bool {
    if seed != nil { return true }
    return trimmed.utf8.count <= 192 && trimmed.filter { $0.isLetter || $0.isNumber }.count >= 2
      && trimmed.split(whereSeparator: { !$0.isLetter && !$0.isNumber }).count <= 12
  }
  private func search() {
    guard valid, !busy, !player.offline else { return }
    if let source = direct {
      if let seed { searchStreams(seed) } else { source.search(trimmed) }
      return
    }
    let query: MeshQuery =
      seed.map { .similar($0.id) } ?? (guest ? .publicCatalog(trimmed) : .text(trimmed))
    busy = true
    result = nil
    problem = nil
    searchTask = Task {
      defer { busy = false }
      do { result = try await api.mesh(query) } catch APIError.failed(429) {
        problem = "Узел занят. Повторите поиск позже."
      } catch APIError.failed(422) {
        problem = "Для трека ещё нет индекса звучания."
      } catch APIError.failed(409) {
        problem = "Обновите библиотеку и выберите трек заново."
      } catch APIError.failed(400) { problem = "Проверьте текст запроса." } catch {
        if !Task.isCancelled {
          problem = "Не удалось выполнить поиск. " + error.localizedDescription
        }
      }
    }
  }
  var body: some View {
    List {
      Section {
        if let seed {
          SongTitle(track: seed)
          if !api.isGuest && !player.serverPaused && !seed.fromMesh {
            Button("Найти треки на других узлах", systemImage: "network") {
              searchStreams(seed)
            }.disabled(busy || player.offline)
          }
        } else {
          if !api.isGuest && !player.serverPaused {
            Picker("Каталог", selection: $guest) {
              Text("Мои узлы").tag(false)
              Text("Публичный").tag(true)
            }.pickerStyle(.segmented).disabled(busy)
          }
          TextField("Исполнитель, трек или альбом", text: $text).submitLabel(.search).onSubmit {
            search()
          }.disabled(busy)
        }
        Button(action: search) {
          if busy || (seed == nil && direct?.loading == true) {
            ProgressView()
          } else {
            Label(seed == nil ? "Искать" : "Найти похожие в сети", systemImage: "magnifyingglass")
          }
        }.disabled(
          !valid || busy || player.offline || (seed == nil && direct?.loading == true))
      } footer: {
        if player.offline {
          Text("Сетевой поиск доступен после подключения.")
        } else if seed != nil {
          Text("При поиске подключённые узлы получат вектор звучания трека.")
        } else {
          Text(
            guest || direct != nil
              ? "Публичные узлы получат текст запроса после нажатия «Искать». От двух букв или цифр, до 12 слов."
              : "Поиск по метаданным на подключённых узлах. Можно слушать совпадения из вашей библиотеки."
          )
        }
      }
      if seed == nil, let source = direct {
        if !source.message.isEmpty { Text(source.message).font(.footnote) }
        if !trimmed.isEmpty {
          let matches = player.catalog.matching(trimmed, guest: true)
          if !matches.isEmpty {
            NavigationLink("Слушать результаты · \(matches.count)") {
              SongList(player: player, api: api, tracks: matches).navigationTitle(trimmed)
            }
          }
        }
      }
      if !remote.isEmpty {
        Section("Слушать через Z-Torrent") {
          ForEach(Array(remote.enumerated()), id: \.element.id) { index, track in
            Button {
              player.play(remote, at: index)
            } label: {
              HStack {
                SongTitle(track: track)
                Spacer()
                Image(systemName: "play.circle.fill").foregroundStyle(Color.coral)
              }
            }.buttonStyle(.plain)
          }
        }
      }
      if let problem { Text(problem) }
      if let result {
        if result.incomplete {
          Label("Получена только часть результатов", systemImage: "exclamationmark.triangle")
        }
        let hits = result.hits ?? []
        if hits.isEmpty && !result.incomplete { Text("Совпадений нет") }
        ForEach(Array(hits.enumerated()), id: \.offset) { _, hit in
          VStack(alignment: .leading, spacing: 4) {
            Text(hit.name.isEmpty ? "Без названия" : hit.name).font(.headline)
            Text([hit.performer, hit.record].filter { !$0.isEmpty }.joined(separator: " · ")).font(
              .subheadline)
            let sources = (hit.sources ?? []).compactMap { result.names?[$0] }
            if !sources.isEmpty {
              Text(sources.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
            }
            let local = hit.matches(player.songs)
            if local.count == 1, let track = local.first {
              Button("Слушать из библиотеки", systemImage: "play.fill") { player.play([track]) }
                .buttonStyle(.borderless)
            } else if !local.isEmpty {
              NavigationLink("Версии в библиотеке") {
                SongList(player: player, api: api, tracks: local)
              }
            }
          }
        }
      }
      if let seed, let index = player.mixes.sound {
        let near = index.neighbours(seed.id, "CLAP Music")
        let tracks = player.songs.filter { near[$0.id] != nil }.sorted {
          (near[$0.id] ?? 0) > (near[$1.id] ?? 0)
        }
        if !tracks.isEmpty {
          Section("Похожее из вашей библиотеки") {
            ForEach(Array(tracks.prefix(8).enumerated()), id: \.offset) { i, t in
              Button {
                player.play(tracks, at: i)
              } label: {
                SongTitle(track: t)
              }
            }
          }
        }
      }
    }.sidePage().navigationTitle("SiftMesh").navigationBarTitleDisplayMode(.inline)
      .onChange(of: guest) {
        result = nil
        problem = nil
      }
      .onChange(of: text) {
        result = nil
        problem = nil
      }
      .onDisappear { searchTask?.cancel() }
  }
}
