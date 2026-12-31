import SwiftUI

struct LibraryLinks: View {
  let player: Player
  let api: API
  var body: some View {
    ScrollView(.horizontal, showsIndicators: false) {
      HStack {
        FavoritesLink(player: player, api: api)
        NavigationLink {
          MixShelf(player: player, api: api)
        } label: {
          Label("Миксы", systemImage: "square.stack.3d.up.fill")
        }
        if !player.offline || api.isGuest {
          NavigationLink {
            StatisticsView(player: player)
          } label: {
            Label("Статистика", systemImage: "chart.bar.fill")
          }
        }
        NavigationLink {
          SongList(
            player: player, api: api,
            tracks: Array(
              player.songs.filter { $0.added != nil }.sorted { ($0.added ?? 0) > ($1.added ?? 0) }
                .prefix(100))
          ).navigationTitle("Недавние")
        } label: {
          Label(
            "Недавно добавлены",
            systemImage: "clock.badge.plus")
        }
        if !player.offline && player.meshReader != nil {
          NavigationLink {
            MeshView(player: player, api: api)
          } label: {
            Label("SiftMesh", systemImage: "network")
          }
        }
        if !player.offline || api.isGuest {
          NavigationLink {
            HistoryView(player: player)
          } label: {
            Label("История", systemImage: "clock.arrow.circlepath")
          }
        }
      }.buttonStyle(.bordered).buttonBorderShape(.capsule)
    }.listRowSeparator(.hidden)
  }
}

struct LibraryCatalog: View {
  @Namespace private var covers
  @Environment(\.accessibilityReduceMotion) private var reduce
  let player: Player
  let api: API
  let artists: Bool
  @State private var query = ""
  @State private var sort = 0
  @AppStorage("libraryList") private var list = false

  private struct Order: Equatable {
    let revision: UUID
    let artists: Bool
    let sort: Int
  }
  private struct Filter: Equatable {
    let order: Order?
    let query: String
  }
  @State private var ordered: (key: Order, groups: [CatalogGroup])?
  @State private var filtered: (key: Filter, groups: [CatalogGroup])?

  var body: some View {
    let catalog = player.catalog
    let order = Order(revision: catalog.revision, artists: artists, sort: sort)
    let groups = ordered?.key == order ? ordered?.groups : nil
    let filter = Filter(order: groups == nil ? nil : order, query: query)
    let matches = filtered?.key == filter ? filtered?.groups : nil
    let items = query.isEmpty ? groups : matches
    ScrollView {
      LazyVGrid(
        columns: [list ? GridItem(.flexible()) : GridItem(.adaptive(minimum: 138), spacing: 16)],
        spacing: list ? 12 : 22
      ) {
        ForEach(items ?? []) { item in
          card(item)
        }
      }.padding()
    }.sidePage()
      .task(id: order) {
        guard ordered?.key != order else { return }
        let rows = await catalog.groups(artists: artists, sort: sort)
        if !Task.isCancelled { ordered = (order, rows) }
      }
      .task(id: filter) {
        guard let groups, !query.isEmpty else { filtered = nil; return }
        guard filtered?.key != filter else { return }
        let rows = await groups.matching(query)
        if !Task.isCancelled { filtered = (filter, rows) }
      }
      .navigationTitle(artists ? "Исполнители" : "Альбомы")
      .modifier(LibrarySearch(player: player, api: api, query: $query))
      .overlay {
        if items == nil {
          ProgressView()
        } else if items?.isEmpty == true {
          if query.isEmpty {
            ContentUnavailableView("Нет музыки", systemImage: "music.note")
          } else {
            ContentUnavailableView.search(text: query)
          }
        }
      }
      .toolbar {
        Menu {
          Picker("Вид", selection: $list) {
            Label("Сетка", systemImage: "square.grid.2x2").tag(false)
            Label("Список", systemImage: "list.bullet").tag(true)
          }
          Picker("Сортировка", selection: $sort) {
            Text(artists ? "По имени" : "По названию").tag(0)
            Text(artists ? "По числу треков" : "По исполнителю").tag(1)
            if !artists { Text("По году выпуска").tag(2) }
          }
        } label: {
          Label("Вид и сортировка", systemImage: "line.3.horizontal.decrease.circle")
        }
      }
      .refreshable { await player.refresh() }

  }

  private func card(_ item: CatalogGroup) -> some View {
    let t = item.tracks[0]
    let layout =
      list
      ? AnyLayout(HStackLayout(spacing: 12))
      : AnyLayout(VStackLayout(alignment: artists ? .center : .leading, spacing: 9))
    return ZStack(alignment: list ? .trailing : .bottomTrailing) {
      NavigationLink {
        if artists {
          ArtistView(player: player, api: api, artist: .init(name: item.title, key: item.id))
        } else {
          AlbumView(player: player, api: api, track: t).albumZoom(item.id, covers, reduce)
        }
      } label: {
        layout {
          Group {
            if artists {
              ArtistArtwork(api: api, track: item.artwork, name: item.title, key: item.id, size: list ? .row : .card)
            } else {
              Artwork(api: api, track: item.artwork, size: list ? .row : .card)
                .albumSource(item.id, covers, reduce)
            }
          }.frame(width: list ? 54 : nil, height: list ? 54 : nil)
          VStack(alignment: artists && !list ? .center : .leading, spacing: 3) {
            Text(item.title).font(.subheadline.weight(.semibold))
            Text(
              artists
                ? trackCount(item.tracks.count)
                : [t.owner, t.year].filter { !$0.isEmpty }.joined(separator: " · ")
            )
            .font(.caption).foregroundStyle(.secondary)
          }.lineLimit(1).frame(
            maxWidth: .infinity, alignment: artists && !list ? .center : .leading
          )
          .padding(.trailing, list ? 44 : 0)
        }.contentShape(Rectangle())
      }.buttonStyle(DeckPress())
      Button {
        player.play(artists ? item.tracks : item.tracks.albumOrder)
      } label: {
        Image(systemName: "play.fill").font(.subheadline)
          .foregroundStyle(Color.paper).frame(width: 34, height: 34)
          .background(Color.ink, in: Circle()).frame(width: 44, height: 44)
      }.accessibilityLabel("Слушать «" + item.title + "»")
        .padding(.bottom, list ? 0 : 52).padding(.trailing, list ? 0 : artists ? 14 : 4)
    }
  }
}

struct ArtistArtwork: View {
  let api: API
  let track: Track
  let name: String
  var key: String?
  var size: ArtworkSize = .card
  @Environment(\.downloadsOnly) private var offline
  @State private var photo: UIImage?
  @State private var useCover = false
  var body: some View {
    Group {
      if let photo {
        Color.clear.aspectRatio(1, contentMode: .fit).overlay {
          Image(uiImage: photo).resizable().interpolation(.high).scaledToFill()
        }.clipShape(Circle())
      } else if (useCover || key == nil || offline || api.isGuest)
        && (track.cover == true || track.artworkHash != nil) {
        Artwork(api: api, track: track, size: size).clipShape(Circle())
      } else {
        let hue = Double(name.unicodeScalars.reduce(0) { ($0 * 31 + Int($1.value)) % 360 }) / 360
        Circle().fill(Color(hue: hue, saturation: 0.28, brightness: 0.9))
          .aspectRatio(1, contentMode: .fit)
          .overlay {
            GeometryReader { geo in
              Text(
                name.split(separator: " ").prefix(2).compactMap(\.first).map(String.init).joined()
                  .uppercased()
              )
              .font(.system(size: geo.size.width * 0.32, weight: .bold)).foregroundStyle(
                .black.opacity(0.75)
              )
              .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
          }
      }
    }.aspectRatio(1, contentMode: .fit).task(id: offline ? nil : key.map { "\($0)-\(size)" }) {
      photo = nil
      guard !offline, !api.isGuest, let key else { return }
      // Avoid a second artwork download when the artist has a portrait.
      useCover = false
      defer { if !Task.isCancelled { useCover = photo == nil } }
      guard let card = try? await api.artistCard(key), !Task.isCancelled,
        let path = card.photoPath(full: false) else { return }
      if let bytes = try? await api.artistImage(path), !Task.isCancelled {
        photo = UIImage(data: bytes)
      }
      if let photo, size.thumbnail || photo.size.width >= 512 { return }
      guard !Task.isCancelled,
        let full = card.photoPath(full: true), full != path,
        let bytes = try? await api.artistImage(full), !Task.isCancelled else { return }
      if let image = UIImage(data: bytes) { photo = image }
    }
  }
}

private struct CatalogLookup {
  var songs: [Track] = []
  var status = ""

  @MainActor static func load(_ guest: Guest, artist: String, album: String? = nil) async -> Self {
    do {
      let (songs, partial) = try await guest.discography(artist: artist, album: album)
      return Self(songs: songs, status: partial ? "Выдача SiftMesh может быть неполной" : "")
    } catch {
      return Self(status: "Не удалось обновить данные SiftMesh")
    }
  }
}

struct AlbumView: View {
  let player: Player
  let api: API
  let track: Track
  var context: [Track] = []
  @State private var lookup = CatalogLookup()
  var body: some View {
    let reader = player.offline ? nil : player.meshReader
    let network = reader == nil ? [] : context + lookup.songs
    let songs = (player.songs + network + [track]).albumSongs(track)
    SongList(
      player: player, api: api,
      tracks: songs, collection: true, album: true, catalogStatus: lookup.status
    )
    .navigationTitle("Альбом").navigationBarTitleDisplayMode(.inline)
    .task(id: reader?.online) {
      guard let reader, reader.online, !track.album.isEmpty else {
        lookup = CatalogLookup()
        return
      }
      lookup.status = "Ищем в SiftMesh…"
      let result = await CatalogLookup.load(reader, artist: track.owner, album: track.album)
      if !Task.isCancelled { lookup = result }
    }
  }
}

extension EnvironmentValues {
  @Entry var inPlayerSheet = false
}

extension View {
  @ViewBuilder fileprivate func albumSource(_ id: String, _ namespace: Namespace.ID, _ skipZoom: Bool)
    -> some View
  {
    if #available(iOS 18, *), !skipZoom {
      matchedTransitionSource(id: id, in: namespace)
    } else {
      self
    }
  }
  @ViewBuilder fileprivate func albumZoom(_ id: String, _ namespace: Namespace.ID, _ skipZoom: Bool)
    -> some View
  {
    if #available(iOS 18, *), !skipZoom {
      navigationTransition(.zoom(sourceID: id, in: namespace))
    } else {
      self
    }
  }
}

struct ArtistView: View {
  let player: Player
  let api: API
  let artist: Track.Credit
  var context: [Track] = []
  @State private var lookup = CatalogLookup()
  @State private var card: ArtistCard?
  @State private var portrait: UIImage?
  @State private var showBio = false
  @State private var showPhoto = false
  @State private var page = 0
  @Namespace private var covers
  @Environment(\.inPlayerSheet) private var inPlayerSheet
  @Environment(\.accessibilityReduceMotion) private var reduce
  @ScaledMetric private var rowHeight: CGFloat = 56

  private func guest(_ album: [Track]) -> Bool {
    guard let t = album.first else { return false }
    return ["сборник", "разные исполнители", "various artists", "va", "v.a."].contains(
      t.owner.musicName)
      || album.allSatisfy { t in
        t.credits.contains { $0.key == artist.key && $0.role == "featured" }
      }
  }

  private func date(_ album: [Track]) -> String {
    if let date = album.compactMap(\.date).first(where: { !$0.isEmpty }) { return date }
    guard let t = album.first, !guest(album) else { return "" }
    return card?.details?.dates?[t.album] ?? ""
  }

  private func similar(_ songs: [Track]) -> [Track.Credit] {
    guard let sound = player.mixes.sound else { return [] }
    let ids = Set(songs.map(\.id))
    var weights: [String: Double] = [:]
    for (i, id) in sound.ids.enumerated() where ids.contains(id) {
      for rows in sound.rankings.values where rows.indices.contains(i) {
        for (rank, j) in rows[i].prefix(20).enumerated() where sound.ids.indices.contains(j) {
          let next = sound.ids[j]
          if !ids.contains(next) { weights[next, default: 0] += 1 / Double(rank + 1) }
        }
      }
    }
    var score: [String: Double] = [:]
    var people: [String: Track.Credit] = [:]
    for t in player.songs {
      guard let w = weights[t.id] else { continue }
      for c in t.credits where c.key != artist.key {
        score[c.key, default: 0] += w
        people[c.key] = c
      }
    }
    return score.sorted { $0.value == $1.value ? $0.key < $1.key : $0.value > $1.value }
      .prefix(5).compactMap { people[$0.key] }
  }

  private func hero(_ songs: [Track], _ first: Track, _ count: Int) -> some View {
    VStack(alignment: .leading, spacing: 14) {
      Button {
        showPhoto = true
      } label: {
        if let portrait {
          Image(uiImage: portrait).resizable().scaledToFill().frame(width: 98, height: 98)
            .clipShape(Circle())
        } else {
          ArtistArtwork(
            api: api, track: songs.first { $0.cover == true } ?? first, name: artist.name
          )
          .frame(width: 98, height: 98)
        }
      }.buttonStyle(.plain).disabled(portrait == nil).accessibilityLabel("Фотография исполнителя")
      Text(artist.name).font(.sideTitle(34, relativeTo: .largeTitle)).tracking(-1)
      Button {
        showBio = true
      } label: {
        HStack {
          Text(trackCount(songs.count) + " · Альбомов " + String(count))
          Image(systemName: "info.circle")
        }.font(.subheadline).foregroundStyle(.secondary)
      }.accessibilityLabel("Об исполнителе, " + trackCount(songs.count))
      ViewThatFits(in: .horizontal) {
        HStack { actions(songs, first) }
        VStack { actions(songs, first) }
      }.buttonBorderShape(.capsule).controlSize(.large)
    }.padding(.vertical, 12).frame(maxWidth: .infinity, alignment: .leading)
      .background(alignment: .topTrailing) {
        ZStack {
          Circle().fill(Color.coral).frame(width: 126, height: 126).offset(x: 18, y: -8)
          if let portrait {
            Image(uiImage: portrait).resizable().scaledToFill().grayscale(1).contrast(1.2)
              .frame(width: 180, height: 135).clipped().blendMode(.multiply)
              .mask(
                LinearGradient(
                  colors: [.clear, .black, .black], startPoint: .leading, endPoint: .trailing))
          }
        }.compositingGroup().clipped().accessibilityHidden(true)
      }
  }

  @ViewBuilder private func actions(_ songs: [Track], _ first: Track) -> some View {
    Button("Слушать", systemImage: "play.fill") { player.play(songs) }
      .buttonStyle(.borderedProminent).tint(.coral).foregroundStyle(Color.waxBlack)
    Button("Моя волна", systemImage: "dot.radiowaves.left.and.right") {
      player.radio(first, artist: artist)
    }.buttonStyle(.bordered)
  }

  private func tracks(_ songs: [Track], popular: Bool) -> some View {
    let pages = (songs.count + 4) / 5
    return VStack(alignment: .leading) {
      HStack {
        Text(popular ? "Популярные треки" : "Треки").font(.sideTitle(22))
        Spacer()
        NavigationLink("Все · " + String(songs.count)) {
          SongList(player: player, api: api, tracks: songs).navigationTitle(artist.name)
        }.font(.subheadline)
      }
      TabView(selection: $page) {
        ForEach(0..<pages, id: \.self) { part in
          VStack(spacing: 0) {
            ForEach(part * 5..<min(songs.count, part * 5 + 5), id: \.self) { index in
              let song = songs[index]
              HStack(spacing: 4) {
                Button {
                  if player.current?.id == song.id {
                    player.toggle()
                  } else {
                    player.play(songs, at: index)
                  }
                } label: {
                  HStack(spacing: 12) {
                    Artwork(api: api, track: song).frame(width: 44, height: 44)
                    SongTitle(track: song)
                    Spacer(minLength: 0)
                    if player.current?.id == song.id {
                      Image(systemName: player.playing ? "waveform" : "pause.fill").foregroundStyle(
                        Color.coral)
                    }
                    Text(clock(song.duration)).font(.caption.monospacedDigit()).foregroundStyle(
                      .secondary)
                  }.frame(height: rowHeight).contentShape(Rectangle())
                }.buttonStyle(DeckPress())
                Button {
                  Task { await player.like(song) }
                } label: {
                  Image(systemName: player.isLiked(song) ? "heart.fill" : "heart")
                    .foregroundStyle(player.isLiked(song) ? Color.coral : Color.secondary)
                    .symbolEffect(.bounce, value: !reduce && player.isLiked(song))
                    .frame(width: 44, height: 44)
                }.buttonStyle(DeckPress()).accessibilityLabel(
                  player.isLiked(song) ? "Убрать из любимых" : "В любимые")
              }
            }
            Spacer(minLength: 0)
          }.tag(part)
        }
      }.tabViewStyle(.page(indexDisplayMode: .never)).frame(
        height: rowHeight * CGFloat(min(5, songs.count))
      )
      .onChange(of: pages) { _, n in page = min(page, max(0, n - 1)) }
      if pages > 1 {
        HStack(spacing: 5) {
          ForEach(max(0, min(page - 2, pages - 5))..<min(pages, max(5, page + 3)), id: \.self) {
            i in
            Capsule().fill(i == page ? Color.coral : Color.secondary.opacity(0.3))
              .frame(width: i == page ? 18 : 6, height: 6)
          }
        }.frame(maxWidth: .infinity).animation(reduce ? nil : .snappy, value: page)
          .accessibilityElement().accessibilityLabel("Страница \(page+1) из \(pages)")
      }
    }
  }

  @ViewBuilder private func grid(_ title: String, _ albums: [[Track]]) -> some View {
    // The cover zoom can expose NowPlaying behind the sheet during navigation.
    let skipZoom = reduce || inPlayerSheet
    if !albums.isEmpty {
      Text(title).font(.sideTitle(22))
      LazyVGrid(columns: [.init(.flexible()), .init(.flexible())], spacing: 18) {
        ForEach(albums, id: \.first?.editionKey) { album in
          if let t = album.first {
            NavigationLink {
              AlbumView(player: player, api: api, track: t, context: album)
                .albumZoom(t.editionKey, covers, skipZoom)
            } label: {
              VStack(alignment: .leading, spacing: 5) {
                Artwork(api: api, track: album.first { $0.cover == true } ?? t, size: .card)
                  .albumSource(t.editionKey, covers, skipZoom)
                Text(t.albumTitle).font(.headline)
                Text(String(date(album).prefix(4))).font(.caption).foregroundStyle(.secondary)
              }.lineLimit(1)
            }.buttonStyle(DeckPress())
          }
        }
      }
    }
  }

  private func info(_ songs: [Track]) -> some View {
    NavigationStack {
      List {
        if let text = card?.details?.bio ?? card?.description { Text(text) }
        if let title = card?.article {
          Link(
            "Википедия · авторы статьи",
            destination: URL(string: "https://ru.wikipedia.org/wiki/")!.appendingPathComponent(
              title))
          if card?.details?.bio != nil {
            Link(
              "CC BY-SA 4.0",
              destination: URL(string: "https://creativecommons.org/licenses/by-sa/4.0/")!)
          }
        }
        let genres = Set(songs.compactMap(\.genre).filter { !$0.isEmpty })
        if !genres.isEmpty { Section("Жанры") { Text(genres.sorted().joined(separator: " · ")) } }
        if let members = card?.members, !members.isEmpty {
          Section("Участники · Wikidata") { Text(members.map(\.name).joined(separator: ", ")) }
        }
        Section("В коллекции") { Text(trackCount(songs.count)) }
      }.navigationTitle(artist.name).toolbar { Button("Готово") { showBio = false } }
    }.presentationDetents([.medium, .large])
  }

  var body: some View {
    let reader = player.offline ? nil : player.meshReader
    let network = reader == nil ? [] : context + lookup.songs
    let source = (player.songs + network).artistSongs(artist)
    let songs = source.map { ($0, card?.rank($0) ?? Int.max) }.sorted { $0.1 < $1.1 }.map { $0.0 }
    let groups = Dictionary(
      grouping: songs.filter { !$0.album.isEmpty || $0.release?.isEmpty == false }, by: \.editionKey
    )
    let albums = groups.values.sorted {
      date($0) == date($1) ? $0[0].album < $1[0].album : date($0) > date($1)
    }
    let related = similar(songs)
    ScrollView {
      LazyVStack(alignment: .leading, spacing: 20) {
        if let t = songs.first {
          hero(songs, t, albums.count)
          tracks(songs, popular: (card?.rank(t) ?? Int.max) != Int.max)
          grid("Альбомы", albums.filter { !guest($0) })
          grid("Сборники и фиты", albums.filter(guest))
          if !related.isEmpty {
            Text("Похожие исполнители").font(.sideTitle(22))
            ScrollView(.horizontal, showsIndicators: false) {
              HStack(spacing: 16) {
                ForEach(related, id: \.key) { person in
                  if let track = player.songs.first(where: {
                    $0.credits.contains { $0.key == person.key }
                  }) {
                    NavigationLink {
                      ArtistView(player: player, api: api, artist: person)
                    } label: {
                      VStack {
                        ArtistArtwork(api: api, track: track, name: person.name, key: person.key).frame(
                          width: 94, height: 94)
                        Text(person.name).font(.caption.bold()).lineLimit(1)
                      }.frame(width: 108)
                    }.buttonStyle(DeckPress())
                  }
                }
              }
            }
          }
        }
        if !lookup.status.isEmpty {
          Text(lookup.status).font(.footnote).foregroundStyle(.secondary)
        }
      }.padding(.horizontal).padding(.bottom, 24)
    }.sidePage().navigationTitle("Исполнитель").navigationBarTitleDisplayMode(.inline)
      .sheet(isPresented: $showBio) { info(songs) }
      .sheet(isPresented: $showPhoto) {
        if let portrait {
          Image(uiImage: portrait).resizable().scaledToFit().background(.black)
            .presentationBackground(.black).presentationDragIndicator(.visible)
        }
      }
      .task(id: player.offline) {
        guard !player.offline, !api.isGuest else { return }
        guard let data = try? await api.artistCard(artist.key), !Task.isCancelled else { return }
        card = data
        if let path = data.photoPath(full: true), let bytes = try? await api.artistImage(path),
          !Task.isCancelled
        {
          withAnimation(reduce ? nil : .easeOut(duration: 0.22)) { portrait = UIImage(data: bytes) }
        }
      }
      .task(id: reader?.online) {
        guard let reader, reader.online else {
          lookup = CatalogLookup()
          return
        }
        lookup.status = "Ищем в SiftMesh…"
        let result = await CatalogLookup.load(reader, artist: artist.name)
        if !Task.isCancelled { lookup = result }
      }
  }
}

struct HistoryView: View {
  let player: Player
  @State private var events: [API.Event] = []
  @State private var cursor: API.Event?
  @State private var request: UUID?
  @State private var problem: String?

  private func load(_ before: API.Event? = nil) async {
    if before == nil {
      cursor = nil
      events = []
      problem = nil
    }
    guard let history = player.history else { request = nil; return }
    let id = UUID()
    request = id
    defer { if request == id { request = nil } }
    do {
      let page = try await history.heard(before: before)
      guard request == id, history == player.history else { return }
      events.append(contentsOf: page.events)
      cursor = page.next
      problem = nil
    } catch {
      if !Task.isCancelled && request == id { problem = error.localizedDescription }
    }
  }

  var body: some View {
    let lookup = ListeningHistory.files(player.songs)
    List {
      if !player.profile.dates {
        Text("Сохранение дат отключено в профиле SideB.")
      } else if player.history == nil {
        Text("Подключитесь к серверу, чтобы загрузить историю.")
      } else {
        if let problem { Text(problem) }
        if events.isEmpty && request == nil && problem == nil { Text("История пока пуста") }
        ForEach(events, id: \.seq) { event in
          let track = lookup[event.item?.id ?? ""] ?? lookup[event.track]
          Button {
            if let track { player.play([track]) }
          } label: {
            VStack(alignment: .leading, spacing: 4) {
              if let track {
                SongTitle(track: track)
              } else {
                Text(event.item?.title ?? "Недоступный трек")
              }
              Text(
                Date(timeIntervalSince1970: Double(event.at) / 1000).formatted(
                  date: .abbreviated, time: .shortened)
              ).font(.caption).foregroundStyle(.secondary)
            }
          }.disabled(track == nil)
        }
        if request != nil {
          ProgressView()
        } else if let cursor {
          Button("Показать ещё") { Task { await load(cursor) } }
        }
      }
    }.sidePage().navigationTitle("История")
      .task(id: player.history) { await load() }
      .refreshable { await load() }
  }
}

extension Playlist {
  static func draft(_ tracks: [Track] = []) -> Playlist {
    Playlist(id: 0, name: "", content: .init(items: tracks.map(Entry.init), rules: nil))
  }
}

struct PlaylistEditor: View {
  let player: Player
  @State var list: Playlist
  @State private var query = ""
  @State private var saving = false
  @State private var problem: String?
  @State private var deleting = false
  @Environment(\.dismiss) private var dismiss
  func commit(_ delete: Bool = false) {
    saving = true
    let snapshot = list
    Task {
      defer { saving = false }
      do {
        try await player.saveList(snapshot, delete: delete)
        dismiss()
      } catch { problem = error.localizedDescription }
    }
  }
  var body: some View {
    NavigationStack {
      Form {
        TextField("Название", text: $list.name)
        if list.content.rules != nil {
          Section("Условия отбора") {
            if player.guest == nil {
              TextField(
                "Жанр",
                text: Binding(
                  get: { list.content.rules?.genre ?? "" }, set: { list.content.rules?.genre = $0 })
              )
            }
            Toggle(
              "Только любимые",
              isOn: Binding(
                get: { list.content.rules?.liked ?? false }, set: { list.content.rules?.liked = $0 }
              ))
            if player.guest == nil {
              number("С года", \.from)
              number("По год", \.to)
              number("Энергия от, %", \.low)
              number("Энергия до, %", \.high)
            }
            number("Минимум прослушиваний", \.plays)
            number("Не слушал, дней", \.days)
          }
        } else {
          Section("Треки · " + String(list.content.items.count)) {
            ForEach(Array(list.content.items.enumerated()), id: \.offset) { _, entry in
              VStack(alignment: .leading) {
                Text(entry.title)
                Text(entry.artist).font(.caption)
              }
            }.onMove { list.content.items.move(fromOffsets: $0, toOffset: $1) }.onDelete {
              list.content.items.remove(atOffsets: $0)
            }
          }
          Section("Добавить треки") {
            TextField("Найти в библиотеке", text: $query)
            if !query.isEmpty {
              ForEach(Array(player.songs.lazy.filter { $0.matches(query) }.prefix(30))) { t in
                Button {
                  list.content.items.append(.init(t))
                  query = ""
                } label: {
                  Label(t.title + " · " + t.artist, systemImage: "plus.circle")
                }
              }
            }
          }
        }
        if list.id != 0 { Button("Удалить плейлист", role: .destructive) { deleting = true } }
      }.sidePage().navigationTitle(list.id == 0 ? "Новый плейлист" : "Редактирование")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
          ToolbarItem(placement: .cancellationAction) { Button("Отмена") { dismiss() } }
          ToolbarItem(placement: .confirmationAction) {
            Button("Сохранить") { commit() }.disabled(
              list.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                || list.name.trimmingCharacters(in: .whitespacesAndNewlines).unicodeScalars.count > 100)
          }
          if list.content.rules == nil { ToolbarItem(placement: .bottomBar) { EditButton() } }
        }.disabled(saving).interactiveDismissDisabled(saving)
        .confirmationDialog("Удалить плейлист?", isPresented: $deleting) {
          Button("Удалить", role: .destructive) { commit(true) }
        }
        .alert(
          "Плейлист",
          isPresented: Binding(get: { problem != nil }, set: { if !$0 { problem = nil } })
        ) {
          Button("Закрыть") {}
        } message: {
          Text(problem ?? "")
        }
    }
  }
  private func number(_ title: String, _ key: WritableKeyPath<Playlist.Rules, Int?>) -> some View {
    HStack {
      Text(title)
      Spacer()
      TextField(
        "Любое",
        value: Binding(
          get: { list.content.rules?[keyPath: key] },
          set: { list.content.rules?[keyPath: key] = $0 }), format: .number.grouping(.never)
      ).keyboardType(.numberPad).multilineTextAlignment(.trailing)
    }
  }
}
