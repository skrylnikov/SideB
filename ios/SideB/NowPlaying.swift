import AVKit
import SwiftUI

func clock(_ seconds: Double) -> String {
  let value = Int(max(0, seconds))
  return String(format: "%d:%02d", value / 60, value % 60)
}

struct PlayButton: View {
  @Environment(\.accessibilityReduceMotion) private var reduce
  let player: Player
  let size: CGFloat
  var body: some View {
    Button {
      player.toggle()
    } label: {
      ZStack {
        Circle().fill(Color.coral)
        if player.buffering {
          ProgressView().tint(.white)
        } else {
          Image(systemName: player.playing ? "pause.fill" : "play.fill").font(
            .system(size: size * 0.4)
          ).foregroundStyle(.white).contentTransition(reduce ? .identity : .symbolEffect(.replace))
            .symbolEffect(.bounce, value: !reduce && player.playing)
        }
      }.frame(width: size, height: size)
    }.accessibilityLabel(player.playing || player.buffering ? "Пауза" : "Играть")
  }
}

struct TransportButton: View {
  @Environment(\.accessibilityReduceMotion) private var reduce
  @State private var presses = 0
  let player: Player
  let step: Int
  var body: some View {
    Button {
      player.move(step)
      if !reduce { presses += 1 }
    } label: {
      Image(systemName: step > 0 ? "forward.end.fill" : "backward.end.fill").font(.title2).frame(
        width: 44, height: 44).symbolEffect(.bounce,value:presses)
    }.disabled(step > 0 ? !player.canAdvance : player.index == 0)
      .accessibilityLabel(step > 0 ? "Следующий" : "Предыдущий")
  }
}

struct AirPlay: UIViewRepresentable {
  func makeUIView(context: Context) -> AVRoutePickerView { AVRoutePickerView() }
  func updateUIView(_ uiView: AVRoutePickerView, context: Context) {}
}

extension Track {
  var vinylHue: Double {
    if let coverHue { return coverHue / 360 }
    return Double(editionKey.utf8.reduce(17) { ($0 * 31 + Int($1)) % 360 }) / 360
  }
}

private struct Detail: Identifiable {
  let track: Track
  let artist: Track.Credit?
  var id: String { artist?.key ?? track.editionKey }
}

struct NowPlaying: View {
  @Environment(\.colorScheme) private var scheme
  @State private var detail: Detail?
  @State private var levels: [UInt8] = []
  let player: Player
  let api: API
  @AppStorage("vinyl.pressing") private var pressing = Pressing.classic
  @State private var scrubbing: Double?
  @State private var origin: Double?
  @State private var showQueue = false
  @State private var showLyrics = false
  @State private var lyrics = [LyricLine]()
  @AppStorage("sideb.showSleeve") private var sleeve = true
  @State private var showEQ = false
  @State private var why = false
  @Environment(\.dismiss) private var dismiss
  @Environment(\.accessibilityReduceMotion) private var reduce
  @Environment(\.dynamicTypeSize) private var textSize

  private var motion: Animation? { reduce ? nil : .smooth(duration: 0.35) }
  var body: some View {
    if let t = player.current {
      GeometryReader { geo in
        let wide = geo.size.width > geo.size.height && geo.size.width > 560
        let compact = geo.size.height < 705
        let padding: CGFloat = geo.size.width < 365 ? 16 : 24
        let available = geo.size.width - 2 * padding
        let deck =
          wide
          ? min(available * 0.44, max(180, (geo.size.height - 80) * 1.134))
          : min(available, max(195, (geo.size.height - (compact ? 396 : 448)) * 1.134))
        ScrollView(.vertical, showsIndicators: false) {
          VStack(spacing: compact ? 6 : 12) {
            header(t)
            if wide {
              HStack(spacing: 30) {
                turntable(t, width: deck)
                controls(t, compact: true)
              }
            } else {
              Spacer(minLength: 0)
              turntable(t, width: deck)
              Spacer(minLength: compact ? 4 : 10)
              controls(t, compact: compact)
            }
          }.padding(.horizontal, padding).padding(.top, 10).padding(.bottom, 12)
            .frame(width: geo.size.width).frame(minHeight: geo.size.height)
        }.scrollBounceBehavior(.basedOnSize)
          .background {
            ZStack {
              Color.paper
              RadialGradient(
                colors: [
                  Color(
                    hue: t.vinylHue, saturation: 0.51, brightness: scheme == .dark ? 0.38 : 0.98
                  ).opacity(0.65), .clear,
                ], center: UnitPoint(x: wide ? 0.22 : 0.62, y: 0.29), startRadius: 0,
                endRadius: max(geo.size.width, geo.size.height) * 0.63
              )
              .id(t.editionKey).transition(.opacity)
            }.animation(reduce ? nil : .easeInOut(duration: 0.8), value: t.editionKey)
              .ignoresSafeArea()
          }
      }
      .foregroundStyle(Color.ink).tint(.brandInk).fontDesign(.rounded)
      .task(id: t.id + (player.offline ? "-offline" : "")) {
        levels = []
        let local = player.saved?.file(t)
        let data: [UInt8]?
        if let local {
          data = try? await Offline.localWaveform(local, cacheInPlace: player.saved?.entries[t.id] != nil)
        } else {
          data = nil
        }
        if data == nil && !api.isGuest && !t.fromMesh && t.meshVersion == nil && !player.offline && !Task.isCancelled {
          let remote = try? await api.waveform(t)
          if !Task.isCancelled { levels = remote ?? [] }
          return
        }
        if !Task.isCancelled { levels = data ?? [] }
      }
      .sheet(item: $detail) { target in
        NavigationStack {
          Group {
            if let artist = target.artist {
              ArtistView(player: player, api: api, artist: artist, context: [target.track])
            } else {
              AlbumView(player: player, api: api, track: target.track)
            }
          }.toolbar { Button("Готово") { detail = nil } }
        }
        .environment(\.inPlayerSheet, true)
        .presentationBackground(Color.paper)
        .presentationDragIndicator(.visible)
      }
      .onChange(of: player.index) { cancelSeek() }
      .onChange(of: t.id) {
        cancelSeek()
        why = false
        lyrics = []
      }
      .sheet(isPresented: $showLyrics) { LyricsSheet(player:player, lines:$lyrics) }
      .sheet(isPresented: $showEQ) {
        EqualizerSheet(player: player).presentationDragIndicator(.visible)
      }
      .sheet(isPresented: $showQueue) { queueSheet }
    }
  }

  private func header(_ t: Track) -> some View {
    HStack(spacing: 4) {
      Button {
        dismiss()
      } label: {
        Image(systemName: "chevron.down").frame(width: 44, height: 44)
          .background(Color.panel, in: Circle())
      }.accessibilityLabel("Свернуть")
      Text("SideB").font(.sideTitle(22)).tracking(-1).padding(.leading, 6)
      Spacer(minLength: 0)
      ConnectButton(player: player, api: api).frame(width: 44, height: 44)
      AirPlay().frame(width: 44, height: 44).accessibilityLabel("AirPlay")
      Menu {
        Toggle("Обложка рядом с винилом", isOn: $sleeve)
        Picker("Винил", selection: $pressing) {
          ForEach(Pressing.allCases, id: \.self) { Text($0.title).tag($0) }
        }.pickerStyle(.menu)
        Picker(
          "Переходы",
          selection: Binding(get: { player.transition }, set: { player.transition = $0 })
        ) {
          ForEach(Transition.allCases, id: \.self) { Text($0.rawValue).tag($0) }
        }.pickerStyle(.menu)
        Button("Радио по треку", systemImage: "dot.radiowaves.left.and.right") { player.radio(t) }
        if t.meshVersion == nil && player.saved?.hasFile(t) != true && !player.offline {
          Button("Скачать", systemImage: "arrow.down.circle") { player.download([t]) }.disabled(
            !player.pending.isEmpty)
        }
      } label: {
        Image(systemName: "ellipsis").frame(width: 44, height: 44).contentShape(Rectangle())
      }
      .accessibilityLabel("Винил, переходы и радио")
    }.font(.title3.weight(.medium)).buttonStyle(DeckPress())
      .contentShape(Rectangle())
      .simultaneousGesture(
        DragGesture(minimumDistance: 30).onEnded { v in if v.translation.height > 70 { dismiss() } }
      )
  }

  private func cancelSeek() {
    origin = nil
    scrubbing = nil
  }
  private func commitSeek() {
    if let scrubbing { player.seek(scrubbing) }
    cancelSeek()
  }
  private func turntable(_ t: Track, width: CGFloat) -> some View {
    let size = sleeve ? width * 0.69 : width
    return ZStack(alignment:.leading) {
    RecordDeck(
      direction: player.slideDirection, toggle: player.toggle, move: player.move,
      dragArm: { delta in
        if origin == nil { origin = player.position }
        scrubbing = min(max(0, t.duration - 0.1), max(0, (origin ?? 0) + delta * t.duration))
      }, releaseArm: commitSeek,
      trackID: "\(t.id):\(player.index)", hue: t.vinylHue,
      pressing: player.isLiked(t) && pressing == .classic
        ? ((player.profile.taste[t.key]?.plays ?? 0) >= 5 ? .fleck : .dyed) : pressing,
      playing: player.playing, progress: (scrubbing ?? player.position) / max(1, t.duration),
      cue: scrubbing != nil, rightArm: sleeve
    ) {
      ZStack {
        Circle().fill(Color.coral)
        Text("B").font(.system(size: width * 0.39, weight: .black)).italic().rotationEffect(
          .degrees(-14)
        ).offset(x: -width * 0.16, y: -width * 0.055)
        if t.cover == true || api.isGuest { Artwork(api: api, track: t, size: .full).id(t.id) }
      }
    }.frame(width: size, height: size / 1.134)
      .frame(width:width,alignment:.trailing)
    if sleeve {
      Artwork(api:api,track:t,size:.full)
        .id(t.id).frame(width:width*0.61,height:width*0.61)
        .shadow(color:.black.opacity(0.25),radius:12,y:8)
        .onTapGesture { player.toggle() }
        .simultaneousGesture(DragGesture(minimumDistance:30).onEnded { v in
          if abs(v.translation.width) > max(45,abs(v.translation.height)*1.3) {
            player.move(v.translation.width < 0 ? 1 : -1)
          }
        })
    }
    }.contentShape(Rectangle())
      .accessibilityElement(children: .ignore).accessibilityLabel("Пластинка")
      .accessibilityValue(clock(scrubbing ?? player.position))
      .accessibilityHint(
        "Коснитесь для воспроизведения или паузы. Смахните пластинку для смены трека. Передвигайте тонарм для перемотки."
      )
      .accessibilityAction { player.toggle() }
      .accessibilityAdjustableAction { d in
        player.seek(player.position + (d == .increment ? 10 : -10))
      }
  }
  private func controls(_ t: Track, compact: Bool) -> some View {
    VStack(spacing: compact ? 5 : 10) {
      HStack {
        VStack(alignment: .leading, spacing: 4) {
          HStack(spacing: 5) {
            Text(player.queueSource).lineLimit(1)
            Text("·")
            Text(player.qualityLabel).lineLimit(2).minimumScaleFactor(0.85).layoutPriority(1)
          }.font(.caption.weight(.medium).monospacedDigit()).foregroundStyle(.secondary)
          Text(t.title).font(.sideTitle(25)).tracking(-0.45).lineLimit(
            textSize.isAccessibilitySize ? nil : 2)
          HStack(spacing: 5) {
            if let credit = t.credits.first {
              if t.credits.count == 1 {
                Button(credit.name) { detail = Detail(track: t, artist: credit) }
              } else {
                Menu(t.artist) {
                  ForEach(t.credits, id: \.key) { artist in
                    Button(artist.name) { detail = Detail(track: t, artist: artist) }
                  }
                }
              }
              if !t.album.isEmpty { Text("·") }
            }
            if !t.album.isEmpty {
              Button(t.album) { detail = Detail(track: t, artist: nil) }
            }
          }.buttonStyle(DeckPress()).font(.subheadline).foregroundStyle(.secondary)
            .lineLimit(textSize.isAccessibilitySize ? nil : 1)
            .padding(.vertical, 7).contentShape(Rectangle())
        }.frame(maxWidth: .infinity, alignment: .leading).id(t.id)
          .transition(reduce ? .identity : .opacity.combined(with: .offset(y: 5)))
          .animation(motion, value: t.id)
          .contentShape(Rectangle())
          .simultaneousGesture(
            DragGesture(minimumDistance: 45).onEnded { v in
              if abs(v.translation.width) > abs(v.translation.height) {
                player.move(v.translation.width < 0 ? 1 : -1)
              }
            })
        Button {
          Task { await player.like(t) }
        } label: {
          Image(systemName: player.isLiked(t) ? "heart.fill" : "heart")
            .font(.title2).foregroundStyle(player.isLiked(t) ? Color.coral : Color.ink)
            .contentTransition(.symbolEffect(.replace)).frame(width: 48, height: 48)
            .background(Color.panel, in: Circle())
        }.buttonStyle(DeckPress()).disabled(t.meshVersion != nil).accessibilityLabel(
          player.isLiked(t) ? "Убрать из любимых" : "В любимые"
        )
        .sensoryFeedback(.selection, trigger: player.isLiked(t))
      }
      if let rec = t.recommendation {
        Button {
          why = true
        } label: {
          Label(rec.reason, systemImage: "sparkles").lineLimit(1).font(.footnote.weight(.medium))
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        }.buttonStyle(DeckPress()).alert("Почему этот трек", isPresented: $why) {
          Button("Готово") {}
        } message: {
          Text(
            rec.reason + ((rec.context.first ?? 0) > 0 ? "\nУчтено сходство по CLAP Music." : "")
              + ((rec.context.dropFirst().first ?? 0) > 0
                ? "\nУчтены акустические признаки DSP." : ""))
        }
      }
      VStack(spacing: 0) {
        #if os(iOS)
          let waveform = levels.isEmpty ? (player.meshReader?.preview(t)?.levels ?? []) : levels
        #else
          let waveform = levels
        #endif
        CueRuler(
          levels: waveform, duration: t.duration, position: player.position, preview: $scrubbing,
          seek: player.seek).id(t.id)
        HStack {
          Text(clock(scrubbing ?? player.position))
          Spacer()
          Text("−" + clock(t.duration - (scrubbing ?? player.position)))
        }.font(.caption.monospacedDigit()).foregroundStyle(.secondary)
      }
      HStack(spacing: 0) {
        Button {
          player.loop = player.loop.cycled
        } label: {
          Image(systemName: player.loop == .one ? "repeat.1" : "repeat")
            .foregroundStyle(player.loop == .off ? Color.ink : Color.coral).frame(
              width: 44, height: 44)
        }.accessibilityLabel(player.loop.label)
        Spacer()
        TransportButton(player: player, step: -1)
        Spacer()
        PlayButton(player: player, size: compact ? 64 : 76).shadow(
          color: Color.coral.opacity(0.28), radius: 10, y: 6)
        Spacer()
        TransportButton(player: player, step: 1)
        Spacer()
        sleepMenu
      }.font(.title3).buttonStyle(DeckPress())
      HStack(spacing: 10) {
        Button {
          showQueue = true
        } label: {
          Label(player.wave != nil || player.station != nil
            ? "Очередь"
            : "Очередь  \(player.index+1)/\(player.queue.count)", systemImage: "list.bullet")
            .frame(maxWidth: .infinity, minHeight: 46).background(
              Color.panel, in: Capsule())
        }
        Button { showLyrics = true } label: {
          Image(systemName:"mic").frame(width:46,height:46).background(Color.panel,in:Circle())
        }.accessibilityLabel("Текст песни")
        Button {
          showEQ = true
        } label: {
          Label("Звук", systemImage: "slider.vertical.3").frame(minWidth: 96, minHeight: 46)
            .background(
              player.equalizer.enabled ? Color.coral.opacity(0.21) : Color.panel,
              in: Capsule())
        }.accessibilityLabel("Эквалайзер")
      }.buttonStyle(DeckPress()).font(.subheadline.weight(.semibold))
    }
  }
  private var sleepMenu: some View {
    Menu {
      if let date = player.sleepUntil {
        Text("До " + date.formatted(date: .omitted, time: .shortened))
      }
      if player.sleepAtEnd { Text("До конца трека") }
      ForEach([15, 30, 45, 60], id: \.self) { m in Button("\(m) мин") { player.sleep(minutes: m) } }
      Button("До конца трека") { player.sleep(end: true) }
      Button("Выключить таймер") { player.sleep() }
    } label: {
      let active = player.sleepUntil != nil || player.sleepAtEnd
      Image(systemName: active ? "moon.fill" : "moon").foregroundStyle(
        active ? Color.coral : Color.ink
      ).frame(width: 44, height: 44)
    }.accessibilityLabel("Таймер сна")
  }
  private var queueSheet: some View {
    NavigationStack {
      ScrollViewReader { reader in
        List {
          Section {
            if player.wave != nil || player.station != nil {
              Text("Новые треки добавляются автоматически, пока есть подходящие записи.")
            } else {
              Text("После последнего трека воспроизведение остановится, если повтор выключен.")
              if player.index <= 3 {
                Button("Продолжить волной после списка", systemImage: "waveform") {
                  player.continueWave()
                }
              }
            }
          } header: { Text(player.queueSource) }
          ForEach(Array(player.queue.enumerated()), id: \.offset) { i, track in
            Button {
              player.select(i)
              showQueue = false
            } label: {
              HStack {
                Artwork(api: api, track: track).frame(width: 42, height: 42)
                VStack(alignment: .leading, spacing: 4) {
                  SongTitle(track: track)
                  if let r = track.recommendation {
                    Text(r.reason).font(.caption).lineLimit(1).foregroundStyle(.secondary)
                  }
                }
                Spacer()
                if i == player.index {
                  if player.buffering { ProgressView().accessibilityLabel("Загрузка трека") }
                  else { Image(systemName: "waveform").foregroundStyle(Color.coral) }
                } else if player.automatic.track?.id == track.id {
                  ProgressView().accessibilityLabel("Скачивается")
                } else if player.saved?.hasFile(track) == true {
                  Image(systemName: "checkmark.circle").foregroundStyle(.secondary)
                    .accessibilityLabel("Готов к воспроизведению")
                }
              }
            }.id(i).deleteDisabled(i == player.index)
          }.onMove(perform: player.reorder).onDelete(perform: player.discard)
          if player.index > 3 && player.station == nil && player.wave == nil {
            Button("Продолжить волной после списка", systemImage: "waveform") {
              player.continueWave()
            }
          }
        }.sidePage().onAppear { if player.index > 3 { reader.scrollTo(player.index, anchor: .center) } }
      }.navigationTitle("Очередь").toolbar { EditButton() }
    }
  }
}
