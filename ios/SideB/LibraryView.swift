import SwiftUI
import UniformTypeIdentifiers

private struct OfflineKey: EnvironmentKey {
  static let defaultValue = false
}
extension EnvironmentValues {
  var downloadsOnly: Bool {
    get { self[OfflineKey.self] }
    set { self[OfflineKey.self] = newValue }
  }
}

struct Artwork: View {
  @Environment(\.downloadsOnly) private var offline
  @Environment(Offline.self) private var saved: Offline?
  let api: API
  let track: Track
  var size: ArtworkSize = .row
  @State private var loaded: (id: String, image: UIImage)?

  var body: some View {
    let id = "\(size)-\(offline)-\(track.cover == true)-\(track.artworkHash ?? "")-\(track.id)"
    Group {
      if let (key, image) = loaded, key == id {
        Image(uiImage: image).resizable().interpolation(.high).aspectRatio(contentMode: .fit)
      } else {
        Rectangle().fill(Color(hue: track.vinylHue, saturation: 0.28, brightness: 0.9))
          .overlay { RecordView().scaleEffect(0.66) }
      }
    }
    .aspectRatio(1, contentMode: .fit)
    .clipShape(RoundedRectangle(cornerRadius: 10))
    .task(id: id) {
      guard track.cover == true || api.isGuest else { loaded = nil; return }
      let local = saved?.coverFile(track)
      if size == .full {
        if let data = try? await api.artwork(track, local: local, offline: offline),
          !Task.isCancelled, let image = UIImage(data: data)
        { loaded = (id, image) }
        return
      }
      if size == .card, track.fromMesh, !offline,
        let preview = await api.thumbnail(track, local: local, offline: true, size: size),
        !Task.isCancelled
      {
        loaded = (id, UIImage(cgImage: preview))
        if preview.width > 128 { return }
      }
      if let image = await api.thumbnail(track, local: local, offline: offline, size: size),
        !Task.isCancelled
      { loaded = (id, UIImage(cgImage: image)) }
    }
  }
}

struct LibrarySearch: ViewModifier {
  let player: Player
  let api: API
  @Binding var query: String
  @State private var submitted: String?
  private var term: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }

  func body(content: Content) -> some View {
    content
      .safeAreaInset(edge: .top) {
        if !term.isEmpty {
          VStack(alignment: .leading, spacing: 3) {
            Button("Найти", systemImage: "magnifyingglass") { submitted = term }
            if !player.offline, player.meshReader != nil {
              Text("Медиатека и SiftMesh. Участники SiftMesh увидят текст запроса и IP.")
                .font(.caption).foregroundStyle(.secondary)
            }
          }.frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal).padding(.vertical, 6)
            .background(.regularMaterial)
        }
      }
      .searchable(text: $query, prompt: "Треки, альбомы, исполнители")
      .onSubmit(of: .search) { if !term.isEmpty { submitted = term } }
      .navigationDestination(item: $submitted) { text in
        GlobalSearch(player: player, api: api, query: text)
      }
  }
}

private struct GlobalSearch: View {
  let player: Player
  let api: API
  let query: String
  @State private var remote: [Track]?
  @State private var preview: [GuestHit] = []
  @State private var cached = false
  @State private var request: UUID?
  @State private var notice = ""
  private func songs(_ title: String, _ tracks: [Track]) -> some View {
    Section(title + " · " + String(tracks.count)) {
      if tracks.count > 6 {
        NavigationLink("Все треки") {
          SongList(player: player, api: api, tracks: tracks).navigationTitle(title)
        }
      }
      ForEach(Array(tracks.prefix(6).enumerated()), id: \.offset) { i, t in
        Button { player.play(tracks, at: i) } label: {
          HStack {
            Artwork(api: api, track: t).frame(width: 44, height: 44)
            SongTitle(track: t)
          }
        }.buttonStyle(.plain)
          .contextMenu {
            Button("В очередь") { player.enqueue(t, next: false) }
          }
      }
    }
  }

  private func matches(_ text: String) -> Bool { text.musicName.contains(query.musicName) }

  @ViewBuilder private func links(_ tracks: [Track]) -> some View {
    let top = tracks.exactArtist(query)
    let credits: [Track.Credit] = tracks.flatMap(\.credits)
    let other = credits.filter { credit in
      guard matches(credit.name), credit.key != top?.key else { return false }
      return credit.name.musicName != query.musicName || credit.key != credit.name.lowercased()
    }
    let artists = Dictionary(grouping: other, by: \.key)
      .values.compactMap(\.first).sorted { $0.name < $1.name }
    let albums = Dictionary(grouping: tracks.filter { matches($0.album) }, by: \.editionKey)
      .values.compactMap(\.first).sorted { $0.album < $1.album }
    let lists = player.lists.filter { matches($0.name) }
    if let top {
      let songs = tracks.artistSongs(top)
      if let cover = songs.first(where: { $0.cover == true }) ?? songs.first {
        NavigationLink {
          ArtistView(player: player, api: api, artist: top, context: remote ?? [])
        } label: {
          HStack(spacing: 14) {
            ArtistArtwork(api: api, track: cover, name: top.name, key: top.key, size: .row).frame(width: 64, height: 64)
            VStack(alignment: .leading, spacing: 4) {
              Text(top.name).font(.title3.bold())
              Text("Исполнитель").font(.subheadline).foregroundStyle(.secondary)
            }
          }.padding(.vertical, 6)
        }
      }
    }
    if !artists.isEmpty || !albums.isEmpty || !lists.isEmpty {
      Section("Исполнители, альбомы и плейлисты") {
        ForEach(artists, id: \.key) { artist in
          NavigationLink {
            ArtistView(player: player, api: api, artist: artist, context: remote ?? [])
          } label: { Label(artist.name, systemImage: "person") }
        }
        ForEach(albums) { track in
          NavigationLink {
            AlbumView(player: player, api: api, track: track, context: remote ?? [])
          } label: { Label(track.album + " · " + track.owner, systemImage: "opticaldisc") }
        }
        ForEach(lists) { list in
          NavigationLink {
            SongList(player: player, api: api, tracks: list.resolve(in: player.catalog, profile: player.profile))
              .navigationTitle(list.name)
          } label: { Label(list.name, systemImage: "music.note.list") }
        }
      }
    }
  }

  var body: some View {
    let words = query.musicName.split(separator: " ")
    let local = player.songs.filter { t in
      if t.networkSong && player.saved?.hasFile(t) != true { return false }
      let fields = ([t.title, t.artist, t.owner, t.album] + t.credits.map(\.name)).joined(separator: " ").musicName
      return words.allSatisfy { fields.contains($0) }
    }
    List {
      links(local + (remote ?? []))
      songs("Медиатека", local)
      if !player.offline, player.meshReader != nil {
        if let remote {
          songs("SiftMesh", remote)
        } else if !preview.isEmpty {
          Section(cached ? "SiftMesh · Из кеша · Обновляем…" : "SiftMesh · Проверяем доступность…") {
            ForEach(Array(preview.prefix(6)), id: \.key) { hit in
              VStack(alignment: .leading) {
                Text(hit.card.title)
                Text(hit.card.artist + " · " + hit.card.album).font(.subheadline).foregroundStyle(.secondary)
              }.lineLimit(1)
            }
          }
        } else { ProgressView("Ищем в SiftMesh") }
        if !notice.isEmpty { Text(notice).font(.footnote).foregroundStyle(.secondary) }
      }
    }.navigationTitle(query).navigationBarTitleDisplayMode(.inline)
      .task {
        guard remote == nil, !player.offline, let reader = player.meshReader else { return }
        let token = UUID()
        request = token
        preview = []
        defer { if request == token { request = nil; preview = [] } }
        do {
          let (hits, partial) = try await reader.searchTracks(query, preview: { rows, fromCache in
            guard request == token, reader.peers, reader.online else { return }
            preview = rows
            cached = fromCache
          })
          guard !Task.isCancelled else { return }
          remote = hits
          if partial { notice = "Выдача SiftMesh может быть неполной" }
        } catch {
          if !Task.isCancelled { remote = []; notice = "SiftMesh недоступен" }
        }
      }
  }
}

struct LibraryView: View {
  let player: Player
  let api: API
  @State private var query = ""
  @State private var account = false
  @State private var renew = false
  @State private var listsQuery = ""
  @State private var offlineQuery = ""
  @State private var tab = 0
  @State private var sort = 0

  private struct Request: Equatable {
    let revision: UUID
    let query: String
    let guest: Bool
    let sort: Int
  }
  @State private var displayed: (request: Request, tracks: [Track])?

  var body: some View {
    let catalog = player.catalog
    let request = Request(revision: catalog.revision, query: query, guest: player.meshReader != nil, sort: sort)
    let ready = displayed?.request == request
    VStack(spacing: 0) {
      TabView(selection: $tab) {
        NavigationStack {
          SongList(
            player: player, api: api,
            tracks: ready ? displayed?.tracks ?? [] : [],
            showWave: query.isEmpty, guestQuery: request.guest && query.isEmpty ? "" : nil,
            loading: !ready && !catalog.tracks.isEmpty
          )
          .task(id: request) {
            guard displayed?.request != request else { return }
            let rows = await catalog.displayTracks(request.query, guest: request.guest, sort: request.sort)
            if !Task.isCancelled { displayed = (request, rows) }
          }
          .navigationTitle(query.isEmpty ? "Главная" : "Треки")
          .toolbar {
            ToolbarItem(placement: .topBarLeading) {
              Menu {
                Picker("Сортировка", selection: $sort) {
                  Text("По альбому").tag(0)
                  Text("По названию").tag(1)
                  Text("По исполнителю").tag(2)
                  Text("Сначала новые").tag(3)
                }
              } label: {
                Label("Сортировка", systemImage: "arrow.up.arrow.down")
              }
            }
          }
          .modifier(LibrarySearch(player: player, api: api, query: $query))
          .toolbar {
            if let store = player.saved {
              NavigationLink {
                DownloadSettings(player: player, store: store)
              } label: {
                Image(systemName: "gearshape").accessibilityLabel("Настройки")
              }
            }
            if api.isGuest, let store = player.saved { ImportMusic(player: player, store: store) }
            ConnectButton(player: player, api: api)
            if !api.isGuest {
              Button {
                account = true
              } label: {
                Image(systemName: "person.crop.circle").accessibilityLabel("Подключение")
              }
            }
          }
        }.tabItem { Label("Главная", systemImage: "house.fill") }.tag(0)
        NavigationStack {
          LibraryCatalog(player: player, api: api, artists: false)
        }.tabItem { Label("Альбомы", systemImage: "square.stack.fill") }.tag(1)
        NavigationStack {
          LibraryCatalog(player: player, api: api, artists: true)
        }.tabItem { Label("Исполнители", systemImage: "person.2.fill") }.tag(2)
        NavigationStack {
          ListsView(player: player, api: api, query: listsQuery).navigationTitle("Плейлисты")
            .modifier(LibrarySearch(player: player, api: api, query: $listsQuery))
        }.tabItem { Label("Плейлисты", systemImage: "music.note.square.stack") }.tag(3)
        NavigationStack {
          let downloads = player.saved?.tracks ?? []
          SongList(player: player, api: api,
            tracks: offlineQuery.isEmpty ? downloads : downloads.filter { $0.matches(offlineQuery) }, downloads: true)
            .modifier(LibrarySearch(player: player, api: api, query: $offlineQuery))
            .navigationTitle("Офлайн")
            .toolbar {
              if let store = player.saved {
                NavigationLink {
                  DownloadSettings(player: player, store: store)
                } label: {
                  Image(systemName: "gearshape").accessibilityLabel("Настройки")
                }
              }
            }
        }.tabItem { Label("Офлайн", systemImage: "arrow.down.circle.fill") }.tag(4)
      }
      if player.needsLogin {
        Button("Сессия истекла · Войти снова", systemImage: "key.fill") {
          player.error = nil
          renew = true
        }
        .padding(.vertical, 8)
      } else if player.offline || !player.pending.isEmpty {
        HStack {
          if player.offline {
            Label(
              player.session.waitingForServer && !api.isGuest ? "Сервер недоступен" : "Только скачанное",
              systemImage: "wifi.slash")
            Spacer()
            Button("Подключиться") { Task { await player.refresh() } }.disabled(player.busy)
          } else {
            ProgressView()
            Text("Осталось скачать: \(player.pending.count)")
            Spacer()
            Button("Отменить") { player.downloads.cancelManual() }
          }
        }.font(.subheadline).padding(.horizontal).padding(.vertical, 8)
      }
      if let problem = player.downloads.problem {
        HStack {
          Text(problem).font(.footnote).lineLimit(3)
          Button("Закрыть") { player.downloads.problem = nil }
        }.padding(.horizontal)
      }
      MiniPlayer(player: player, api: api)
    }
    .environment(player.saved)
    .environment(\.downloadsOnly, player.offline)
    .sheet(isPresented: $renew) { RenewAccess(player: player, api: api) }
    .confirmationDialog(
      "Сервер SideB", isPresented: $account, titleVisibility: .visible
    ) {
      if api.root.scheme == "https" {
        Button("Настроить автовход") { renew = true }
      }
      Button("Обновить библиотеку") { Task { await player.refresh() } }
      Button("Выйти из аккаунта", role: .destructive) {
        player.logout()
        player.enterGuest()
      }.disabled(player.busy)
    } message: {
      Text(api.root.host ?? "")
    }
  }
}

private struct MiniPlayer: View {
  let player: Player
  let api: API
  @Environment(\.accessibilityReduceMotion) private var reduce
  @State private var previousIndex = 0
  @State private var full = false

  var body: some View {
    if let t = player.current {
      HStack(spacing: 12) {
        Button {
          full = true
        } label: {
          HStack {
            MiniVinyl(api: api, player: player, track: t)
            SongTitle(track: t).id(t.id)
              .transition(reduce ? .identity : .push(from: player.index < previousIndex ? .leading : .trailing))
            Spacer(minLength: 0)
          }.contentShape(Rectangle())
        }
        PlayButton(player: player, size: 44)
        TransportButton(player: player, step: 1)
      }.buttonStyle(DeckPress())
        .onChange(of: player.index, initial: true) { _, next in previousIndex = next }
        .animation(reduce ? nil : .easeInOut(duration: 0.24), value: t.id)
        .padding(.horizontal).padding(.vertical, 8)
        .background(Color.panel, in: RoundedRectangle(cornerRadius: 24))
        .foregroundStyle(Color.ink)
        .overlay(alignment: .top) {
          MiniProgress(player: player, duration: t.duration)
        }
        .fullScreenCover(isPresented: $full) {
          NowPlaying(player: player, api: api)
        }
    }
  }
}

struct MiniProgress: View {
  let player: Player
  let duration: Double
  var body: some View {
    ProgressView(value: min(1, player.position / max(1, duration)))
  }
}

struct SongTitle: View {
  let track: Track
  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      Text(track.title).font(.body.weight(.medium))
      Text(track.artist.isEmpty ? "Без исполнителя" : track.artist).font(.subheadline)
        .foregroundStyle(.secondary)
    }.lineLimit(1)
  }
}

func trackCount(_ count: Int) -> String {
  let n = count % 10
  let ending =
    (11...14).contains(count % 100) ? "ов" : n == 1 ? "" : (2...4).contains(n) ? "а" : "ов"
  return "\(count) трек" + ending
}

private enum SongDestination: Hashable {
  case artist(Track.Credit)
  case album(String)
}

struct SongList: View {
  let player: Player
  let api: API
  let tracks: [Track]
  var unavailable = 0
  var showWave = false
  var guestQuery: String?
  var loading = false
  var downloads = false
  var collection = false
  var album = false
  var catalogStatus = ""
  @State private var destination: SongDestination?
  @State private var seed: Track?
  @State private var draft: Playlist?

  var body: some View {
    List {
      if showWave && (!tracks.isEmpty || guestQuery != nil) {
        WaveCard(player: player).listRowSeparator(.hidden).listRowBackground(Color.clear)
        LibraryLinks(player: player, api: api).listRowBackground(Color.clear).listRowSeparator(.hidden)
        HomeShelf(player: player, api: api).listRowBackground(Color.clear).listRowSeparator(.hidden)
        Text("Треки").font(.sideTitle(22)).listRowBackground(Color.clear).listRowSeparator(.hidden)
      }
      if let guestQuery, let guest = player.meshReader, !player.offline {
        if guest.loading {
          ProgressView("Ищем в SiftMesh")
        } else {
          if !guest.message.isEmpty {
            Text(guest.message).font(.footnote).foregroundStyle(.secondary)
          }
          if !guestQuery.isEmpty || tracks.isEmpty {
            Button(
              guestQuery.isEmpty ? "Обновить подборку" : "Искать в SiftMesh", systemImage: "network"
            ) {
              guest.search(guestQuery.trimmingCharacters(in: .whitespacesAndNewlines))
            }
          }
        }
      }
      if !catalogStatus.isEmpty { Text(catalogStatus).font(.footnote).foregroundStyle(.secondary) }
      if album, let first = tracks.first {
        HStack(spacing: 16) {
          Artwork(api: api, track: tracks.first { $0.cover == true } ?? first, size: .card)
            .frame(width: 108, height: 108).shadow(color: .black.opacity(0.12), radius: 5, y: 3)
          VStack(alignment: .leading, spacing: 5) {
            Text(first.albumTitle).font(.sideTitle(24)).lineLimit(3)
            if let artist = first.credits.first(where: { $0.name == first.owner }) {
              Button(artist.name) { destination = .artist(artist) }.buttonStyle(DeckPress())
            } else {
              Text(first.owner)
            }
            Text(
              [
                first.year, trackCount(tracks.count),
                String(Int((tracks.reduce(0) { $0 + $1.duration } / 60).rounded())) + " мин.",
              ]
              .filter { !$0.isEmpty }.joined(separator: " · ")
            )
            .font(.caption).foregroundStyle(.secondary)
          }
        }.padding(.vertical, 8).listRowBackground(Color.clear).listRowSeparator(.hidden)
      }
      if downloads && !tracks.isEmpty {
        if !player.offline {
          Button("Перейти в офлайн", systemImage: "wifi.slash") { player.useDownloads() }
            .disabled(player.busy || !player.pending.isEmpty)
        }
        Text(
          "На устройстве · "
            + ByteCountFormatter.string(fromByteCount: player.saved?.bytes ?? 0, countStyle: .file)
        ).foregroundStyle(.secondary)
      }
      if collection && !player.offline
        && tracks.contains(where: {
          player.saved?.hasFile($0) != true || player.saved?.isCached($0) == true
        })
      {
        Button("Скачать для офлайна", systemImage: "arrow.down.circle") { player.download(tracks) }
          .disabled(!player.pending.isEmpty)
      }
      if unavailable > 0 { Text("Недоступных записей: \(unavailable)").foregroundStyle(.secondary) }
      if !tracks.isEmpty {
        HStack {
          Button {
            player.play(tracks)
          } label: {
            Label("Слушать", systemImage: "play.fill").frame(maxWidth: .infinity)
          }.buttonStyle(.borderedProminent)
          Button {
            player.play(tracks, shuffled: true)
          } label: {
            Label("Перемешать", systemImage: "shuffle").frame(maxWidth: .infinity)
          }
        }.buttonStyle(.bordered).buttonBorderShape(.capsule).listRowBackground(Color.clear)
          .listRowSeparator(.hidden)
      }
      if album && tracks.first?.discNumber != tracks.last?.discNumber {
        ForEach(tracks.indices, id: \.self) { i in
          let track = tracks[i]
          if i == 0 || tracks[i - 1].discNumber != track.discNumber {
            Text("Диск " + track.discNumber)
              .font(.headline).listRowBackground(Color.clear)
          }
          song(track, at: i)
        }
      } else {
        ForEach(tracks.indices, id: \.self) { i in
          song(tracks[i], at: i)
        }
      }
    }.listStyle(.plain).navigationDestination(item: $destination) { target in
      switch target {
      case .artist(let artist): ArtistView(player: player, api: api, artist: artist, context: tracks.filter(\.networkSong))
      case .album(let key):
        if let track = tracks.first(where: { $0.editionKey == key }) {
          AlbumView(player: player, api: api, track: track, context: tracks.filter(\.networkSong))
        }
      }
    }.sidePage().sheet(item: $seed) { t in
      NavigationStack { MeshView(player: player, api: api, seed: t) }.presentationDragIndicator(
        .visible)
    }.sheet(item: $draft) { PlaylistEditor(player: player, list: $0) }
      .overlay {
        if loading { ProgressView() }
        else if tracks.isEmpty && unavailable == 0 && (guestQuery == nil || player.offline && !showWave)
        {
          ContentUnavailableView(
            downloads ? "Нет загрузок" : "Нет треков", systemImage: "music.note",
            description: Text(
              downloads
                ? "Удерживайте трек и выберите «Скачать» или скачайте альбом целиком."
                : api.isGuest && showWave
                  ? "Нажмите + вверху, чтобы добавить файлы, папки или медиатеку."
                  : "Потяните вниз для обновления"))
        }
      }.refreshable { await player.refresh() }
  }

  private func song(_ t: Track, at i: Int) -> some View {
    let active = player.current?.id == t.id
    return HStack(spacing: 6) {
      Button {
        if active { player.toggle() } else { player.play(tracks, at: i) }
      } label: {
        HStack(spacing: 10) {
          if album {
            Group {
              if active {
                Image(systemName: player.playing ? "waveform" : "pause.fill").foregroundStyle(
                  Color.coral)
              } else {
                Text(t.trackNumber ?? String(i + 1))
                  .font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
              }
            }.frame(width: 26)
          } else {
            Artwork(api: api, track: t).frame(width: 44, height: 44)
          }
          if album && t.artist == tracks.first?.owner {
            Text(t.title).font(.body.weight(.medium)).lineLimit(1)
          } else {
            SongTitle(track: t)
          }
          Spacer(minLength: 0)
          if player.pending.contains(t.id) || player.downloads.favoritePending.contains(t.id) {
            ProgressView()
          } else if player.saved?.isCached(t) == true {
            Image(systemName: "clock.arrow.circlepath").foregroundStyle(.secondary)
              .accessibilityLabel("Автокеш")
          } else if player.saved?.hasFile(t) == true {
            Image(systemName: "arrow.down.circle.fill").foregroundStyle(.secondary)
              .accessibilityLabel("Скачано")
          }
          if player.isLiked(t) {
            Image(systemName: "heart.fill").font(.caption).foregroundStyle(Color.coral)
          }
          Text(clock(t.duration)).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
        }.frame(minHeight: 44).contentShape(Rectangle())
      }.buttonStyle(DeckPress()).foregroundStyle(active ? Color.coral : Color.ink)
        .contextMenu { actions(t) }
      Menu {
        actions(t)
      } label: {
        Image(systemName: "ellipsis").frame(width: 36, height: 44).contentShape(Rectangle())
      }.buttonStyle(.borderless).foregroundStyle(.secondary).accessibilityLabel(
        "Действия с треком «" + t.title + "»")
    }.listRowBackground(active ? Color.coral.opacity(0.10) : Color.clear)
      .listRowInsets(EdgeInsets(top: 5, leading: 16, bottom: 5, trailing: 8))
  }

  @ViewBuilder private func actions(_ t: Track) -> some View {
    if !album && !t.album.isEmpty
      && (!downloads || player.songs.contains(where: { $0.editionKey == t.editionKey }))
    {
      Button("Открыть альбом", systemImage: "square.stack") { destination = .album(t.editionKey) }
    }
    ForEach(t.credits, id: \.key) { artist in
      Button(artist.name, systemImage: "person") { destination = .artist(artist) }
    }
    Divider()
    Button("Радио по треку", systemImage: "dot.radiowaves.left.and.right") {
      player.radio(t)
    }
    if player.meshReader != nil && !t.isImported && player.saved?.linked[t.id] == nil {
      Button("Похожие треки", systemImage: "waveform.badge.magnifyingglass") { seed = t }
    }
    if player.supportsLists {
      Menu("В плейлист", systemImage: "text.badge.plus") {
        Button("Новый плейлист") { draft = .draft([t]) }
        ForEach(player.lists.filter { $0.content.rules == nil }) { list in
          Button(list.name) {
            var next = list
            next.content.items.append(.init(t))
            draft = next
          }
        }
      }
    }
    if player.saved?.linked[t.id] != nil && player.saved?.entries[t.id] == nil {
      Label("Подключённый источник", systemImage: "link")
    } else if player.saved?.hasFile(t) == true {
      if player.saved?.isCached(t) == true {
        Button("Закрепить на iPhone", systemImage: "pin") { player.pin(t) }
      }
      Button("Удалить с iPhone", systemImage: "trash", role: .destructive) {
        player.remove(t)
      }
    } else if !player.offline {
      Button("Скачать", systemImage: "arrow.down.circle") { player.download([t]) }.disabled(
        !player.pending.isEmpty)
    }
    Button("Играть следующим", systemImage: "text.insert") { player.enqueue(t, next: true) }
    Button("В конец очереди", systemImage: "text.append") { player.enqueue(t, next: false) }
    Button(player.isLiked(t) ? "Убрать из любимых" : "В любимые", systemImage: "heart") {
      Task { await player.like(t) }
    }
  }
}

struct FavoritesLink: View {
  let player: Player
  let api: API
  var body: some View {
    NavigationLink {
      SongList(player: player, api: api, tracks: player.favorites).navigationTitle("Любимые")
    } label: {
      Label("Любимые", systemImage: "heart.fill")
    }
  }
}

struct ListsView: View {
  let player: Player
  let api: API
  var query: String = ""
  @State private var draft: Playlist?
  var body: some View {
    List {
      FavoritesLink(player: player, api: api)
      if player.lists.isEmpty {
        Text(
          player.supportsLists
            ? "Нажмите + для создания плейлиста"
            : "Эта версия SideB пока не поддерживает плейлисты."
        )
        .foregroundStyle(.secondary)
      }
      ForEach(player.lists.filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) }) { list in
        NavigationLink {
          let live = player.lists.first { $0.id == list.id } ?? list
          let tracks = live.resolve(in: player.catalog, profile: player.profile)
          SongList(
            player: player, api: api, tracks: tracks,
            unavailable: max(0, live.content.items.count - tracks.count), collection: true
          )
          .navigationTitle(live.name)
          .toolbar { if player.supportsLists { Button("Изменить") { draft = live } } }
        } label: {
          HStack(spacing: 14) {
            Image(systemName: list.content.rules == nil ? "music.note.list" : "sparkles")
              .font(.title3).foregroundStyle(Color.waxBlack).frame(width: 46, height: 46)
              .background(Color.coral.gradient, in: Circle())
            Text(list.name).font(.headline)
          }.padding(.vertical, 4)
        }
      }
    }.sidePage().sheet(item: $draft) { PlaylistEditor(player: player, list: $0) }
      .toolbar {
        if player.supportsLists {
          Menu {
            Button("Обычный плейлист") { draft = .draft() }
            Button("Умный плейлист") {
              var next = Playlist.draft()
              next.content.rules = .init(genre: "", liked: false)
              draft = next
            }
            if !player.queue.isEmpty { Button("Из очереди") { draft = .draft(player.queue) } }
          } label: {
            Image(systemName: "plus").accessibilityLabel("Создать плейлист")
          }
        }
      }.refreshable { await player.refresh() }
  }
}

struct WaveCard: View {
  let player: Player
  @AppStorage private var mode: Wave
  init(player: Player) {
    self.player = player
    _mode = AppStorage(wrappedValue: Wave.mix, player.guest == nil ? "waveMode" : "guest.waveMode")
  }
  @State private var showArtists = false
  private var offerArtists: Bool {
    !player.offline && !player.busy && (!player.songs.isEmpty || player.meshReader != nil)
      && player.profile.taste.isEmpty
      && player.saved?.preferences.artistNames == nil
  }
  private var loadingWave: Bool { player.wave != nil && player.buffering }
  private var subtitle: String {
    if loadingWave { return "Загружаем трек…" }
    if player.guest != nil {
      return player.meshReader == nil
        ? "По звучанию, тегам и предпочтениям" : "На iPhone и в SiftMesh"
    }
    if player.mixes.indexLoading { return "Загрузка индекса…" }
    guard let sound = player.mixes.sound else { return "По тегам и предпочтениям" }
    return "По звучанию · \(sound.ids.count)" + (player.mixes.indexCached ? " · кеш" : "")
  }
  var body: some View {
    HStack {
      VStack(alignment: .leading, spacing: 10) {
        HStack {
          Image(systemName: "waveform").symbolEffect(
            .variableColor.iterative, isActive: player.wave != nil && player.playing)
          Text("Моя волна")
        }.font(.sideTitle(25)).minimumScaleFactor(0.75)
        Text(subtitle).font(.caption).foregroundStyle(Color.waxBlack.opacity(0.8))
        Menu {
          Button("Любимые исполнители", systemImage: "heart") { showArtists = true }
          Picker(
            "Новые исполнители · Для меня",
            selection: Binding<Int>(
              get: { player.saved?.preferences.discovery ?? -1 },
              set: { v in player.configure { $0.discovery = v < 0 ? nil : v } })
          ) {
            Text("Авто").tag(-1)
            ForEach([0, 25, 50, 75, 100], id: \.self) { Text(String($0) + " %").tag($0) }
          }
          Picker("Настроение", selection: $mode) {
            ForEach(Wave.allCases, id: \.self) { Text($0.rawValue).tag($0) }
          }
        } label: {
          HStack {
            Text(mode.rawValue)
            Image(systemName: "chevron.down").font(.caption.bold())
          }
          .padding(.horizontal, 12).padding(.vertical, 7).background(
            .white.opacity(0.38), in: Capsule())
        }
      }
      Spacer()
      Button {
        if player.songs.isEmpty && player.guest != nil {
          showArtists = true
        } else if player.wave == mode, player.current != nil {
          player.toggle()
        } else {
          player.startWave(mode)
        }
      } label: {
        Group {
          if loadingWave {
            ProgressView().tint(.white)
          } else {
            Image(systemName: player.wave == mode && player.playing ? "pause.fill" : "play.fill").font(.title2).foregroundStyle(.white)
          }
        }.frame(width: 56, height: 56).background(Color.waxBlack, in: Circle())
      }.disabled(loadingWave)
        .accessibilityLabel(loadingWave ? "Загружаем трек" : (player.wave == mode && player.playing ? "Пауза" : "Запустить волну · " + mode.rawValue))
    }.buttonStyle(DeckPress()).padding(20).foregroundStyle(Color.waxBlack)
      .background(Color.sleeveGlow, in: RoundedRectangle(cornerRadius: 22))
      .onChange(of: offerArtists, initial: true) { _, offer in
        if offer { showArtists = true }
      }
      .sheet(isPresented: $showArtists) { picker }
  }

  private var picker: ArtistPicker {
    let source = player.offline ? nil : player.meshReader
    let cellular: Binding<Bool>? = source.map { guest in
      Binding(get: { guest.cellular }, set: { guest.cellular = $0 })
    }
    let search: ((String) -> Void)? = source.map { guest in { text in guest.search(text) } }
    let refresh: (() -> Void)? = source.map { guest in { guest.search("") } }
    let names = player.songs.flatMap { $0.credits.map(\.name) }
    return ArtistPicker(
      artists: names, selected: player.saved?.preferences.artistNames ?? [],
      loading: source?.loading == true, message: source?.message ?? "",
      cellular: cellular, onSearch: search, onRefresh: refresh,
      onDone: { selected in
        player.configure { $0.artistNames = selected }
        if !selected.isEmpty {
          mode = .mix
          player.startWave(.mix)
        }
      })
  }
}

struct ConnectButton: View {
  let player: Player
  let api: API
  @State private var opened = false
  var body: some View {
    if !api.isGuest && !player.serverPaused {
      Button {
        opened = true
      } label: {
        Image(systemName: "laptopcomputer.and.iphone").accessibilityLabel("SideB Connect")
      }.disabled(player.offline)
        .sheet(isPresented: $opened) { ConnectView(player: player, api: api) }
    }
  }
}

private struct ConnectView: View {
  let player: Player
  let api: API
  @Environment(\.dismiss) private var dismiss
  @State private var busy = false
  @State private var loaded = false
  @State private var offer: API.Offer?
  @State private var notice = ""
  func perform(_ operation: @escaping @MainActor () async throws -> Void) async {
    guard !busy else { return }
    busy = true
    notice = ""
    defer { busy = false }
    do {
      try await operation()
      loaded = true
    } catch {
      notice = error.localizedDescription
      loaded = false
      offer = nil
    }
  }
  func refresh() async { await perform { offer = try await api.handoff() } }
  var body: some View {
    NavigationStack {
      Form {
        if let offer, offer.ids.indices.contains(offer.index) {
          Section {
            if let song = player.catalog[offer.ids[offer.index]] {
              SongTitle(track: song)
              Text(
                String(
                  format: "%d из %d · %d:%02d", offer.index + 1, offer.ids.count,
                  Int(offer.seconds) / 60, Int(offer.seconds) % 60))
              Button("Продолжить здесь") {
                Task {
                  await perform {
                    try await player.receiveQueue(offer)
                    dismiss()
                  }
                }
              }
            } else {
              Text("Трек недоступен. Обновите библиотеку.")
            }
          } header: {
            Text(offer.source == "ios" ? "iPhone" : "Браузер")
          } footer: {
            Text("Текущая очередь будет заменена.")
          }
        } else if loaded {
          Text(
            "Нет ожидающих передач. Чтобы продолжить здесь, отправьте очередь со второго устройства."
          )
        }
        if loaded, let current = player.current {
          Section {
            SongTitle(track: current)
            Button(offer == nil ? "Передать очередь" : "Заменить передачу") {
              Task {
                await perform {
                  offer = try await player.sendQueue(previous: offer?.id)
                  notice =
                    "На втором устройстве откройте SideB Connect и нажмите «Продолжить здесь». Передача доступна 30 минут."
                }
              }
            }
          } header: {
            Text("На этом iPhone")
          } footer: {
            Text("Передача поставит этот плеер на паузу.")
          }
        }
        if !notice.isEmpty { Text(notice) }
        Button("Обновить") { Task { await refresh() } }
        if busy { ProgressView() }
      }.sidePage().disabled(busy).navigationTitle("SideB Connect").navigationBarTitleDisplayMode(
        .inline
      )
      .toolbar { Button("Закрыть") { dismiss() }.disabled(busy) }
    }.interactiveDismissDisabled(busy).task { await refresh() }
  }
}

private struct MiniVinyl: View {
  let api: API
  let player: Player
  let track: Track
  @Environment(\.accessibilityReduceMotion) private var reduce
  @Environment(\.scenePhase) private var phase
  var body: some View {
    ZStack {
      Circle().fill(
        player.isLiked(track)
          ? Color(hue: track.vinylHue, saturation: 0.77, brightness: 0.68) : Color.waxBlack)
      Circle().strokeBorder(.white.opacity(0.18), lineWidth: 1).padding(3)
      Artwork(api: api, track: track).id(track.id).frame(width: 29, height: 29).clipShape(Circle())
    }.frame(width: 46, height: 46).id(track.id)
      .rotationEffect(.degrees(reduce || phase != .active ? 0 : player.position * 360 / 13))
      .animation(reduce || !player.playing ? nil : .linear(duration: 0.5), value: player.position)
      .accessibilityHidden(true)
  }
}

private struct ImportMusic: View {
  let player: Player
  let store: Offline
  @State private var choosing = false
  var body: some View {
    Button {
      choosing = true
    } label: {
      if player.busy || store.sources.scanning { ProgressView() } else { Image(systemName: "plus") }
    }
    .accessibilityLabel("Добавить музыку")
    .sheet(isPresented: $choosing) {
      NavigationStack {
        MusicSourceSettings(player: player, store: store)
          .toolbar { Button("Готово") { choosing = false } }
      }
    }
  }
}
