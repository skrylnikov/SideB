import SwiftUI
import UniformTypeIdentifiers

struct HomeShelf: View {
  let player: Player
  let api: API

  private var recent: [Track] {
    var albums = [String: Track]()
    for t in player.songs where !t.album.isEmpty {
      let key = t.editionKey
      if let old = albums[key], (old.added ?? 0) >= (t.added ?? 0) { continue }
      albums[key] = t
    }
    return Array(
      albums.values.sorted {
        if $0.added == $1.added {
          return $0.album.localizedStandardCompare($1.album) == .orderedAscending
        }
        return ($0.added ?? 0) > ($1.added ?? 0)
      }.prefix(10))
  }

  var body: some View {
    let albums = recent
    VStack(alignment: .leading, spacing: 16) {
      if let t = player.current, !player.playing, !player.buffering {
        Text("Продолжить").font(.sideTitle(21))
        Button {
          player.toggle()
        } label: {
          HStack(spacing: 12) {
            Artwork(api: api, track: t).frame(width: 58, height: 58)
            VStack(alignment: .leading) {
              SongTitle(track: t)
              MiniProgress(player: player, duration: t.duration).tint(.coral)
            }
            Spacer()
            Image(systemName: "play.fill").foregroundStyle(Color.brandInk)
          }
        }.buttonStyle(.plain)
      }
      if !albums.isEmpty {
        Text(albums[0].added == nil ? "Альбомы" : "Недавно добавлены").font(.sideTitle(21))
        ScrollView(.horizontal, showsIndicators: false) {
          LazyHStack(alignment: .top, spacing: 14) {
            ForEach(albums) { track in
              NavigationLink {
                AlbumView(player: player, api: api, track: track)
              } label: {
                VStack(alignment: .leading, spacing: 4) {
                  Artwork(api: api, track: track, size: .card).frame(width: 132, height: 132)
                  Text(track.album).font(.subheadline.bold())
                  Text(track.owner).font(.caption).foregroundStyle(.secondary)
                }.frame(width: 132, alignment: .leading).lineLimit(1)
              }.buttonStyle(.plain)
            }
          }
        }
      }
      let mixes = [Mix.daily, .discoveries, .forgotten].filter { !player.mixTracks($0).isEmpty }
      if !mixes.isEmpty {
        Text("Для тебя").font(.sideTitle(21))
        ForEach(mixes, id: \.self) { mix in
          let songs = player.mixTracks(mix)
          if let first = songs.first {
            Button {
              player.play(songs)
            } label: {
              HStack(spacing: 12) {
                Artwork(api: api, track: first).frame(width: 48, height: 48)
                VStack(alignment: .leading, spacing: 4) {
                  Text(mix.title).font(.headline)
                  Text(songs.prefix(3).map(\.artist).joined(separator: " · ")).font(.caption)
                    .foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer()
                Image(systemName: "play.fill").foregroundStyle(Color.brandInk)
              }
            }.buttonStyle(.plain)
          }
        }
      }
    }.onAppear { player.refreshMixes() }
  }
}

struct LyricsSheet: View {
  let player: Player
  @Binding var lines: [LyricLine]
  @State private var choosing = false
  @State private var problem = false
  @Environment(\.dismiss) private var dismiss
  @Environment(\.accessibilityReduceMotion) private var reduce
  var body: some View {
    let active = lines.lastIndex { $0.at <= player.position }
    NavigationStack {
      ScrollViewReader { reader in
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 18) {
            if lines.isEmpty {
              Text(
                "Откройте локальный файл LRC с временными метками. Текст останется на устройстве до смены трека или закрытия плеера."
              )
            }
            ForEach(lines.indices, id: \.self) { i in
              if !lines[i].words.isEmpty {
                Button(lines[i].words) { player.seek(lines[i].at) }
                  .font(.sideTitle(22)).multilineTextAlignment(.leading)
                  .foregroundStyle(i == active ? Color.brandInk : Color.secondary).id(i)
              }
            }
          }.padding()
        }.onChange(of: active, initial: true) { _, i in
          if let i {
            withAnimation(reduce ? nil : .easeOut) { reader.scrollTo(i, anchor: .center) }
          }
        }
      }.navigationTitle("Текст песни").navigationBarTitleDisplayMode(.inline)
        .toolbar {
          ToolbarItem(placement: .topBarLeading) { Button("Готово") { dismiss() } }
          ToolbarItem(placement: .topBarTrailing) { Button("Открыть LRC") { choosing = true } }
        }
    }.fileImporter(
      isPresented: $choosing, allowedContentTypes: [UTType(filenameExtension: "lrc") ?? .data]
    ) { result in
      do {
        let file = try result.get()
        let access = file.startAccessingSecurityScopedResource()
        defer { if access { file.stopAccessingSecurityScopedResource() } }
        lines = try LyricLine.load(file)
      } catch { problem = true }
    }.alert("Нужен файл LRC в UTF-8 до 512 КБ", isPresented: $problem) { Button("OK") {} }
  }
}
