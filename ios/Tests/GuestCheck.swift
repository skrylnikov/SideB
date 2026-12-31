import Foundation

@main enum GuestCatalogCheck {
  @MainActor static func main() async throws {
    let downloads = GuestDownloads()
    let url = URL(fileURLWithPath: "/track.opus")
    var gate: CheckedContinuation<GuestDownloads.File, Never>?
    var requests = 0
    let preload = Task {
      try await downloads.file("same-file", automaticFor: "same") {
        requests += 1
        return await withCheckedContinuation { gate = $0 }
      }
    }
    while gate == nil { await Task.yield() }
    preload.cancel()
    downloads.prioritize("same")
    Task { @MainActor in gate?.resume(returning: (url, 64)) }
    let playback = try await downloads.file("same-file", automaticFor: "same") { requests += 1; return (url, 160) }
    assert(playback.url == url && playback.rate == 64 && requests == 1)
    do {
      _ = try await preload.value
      assertionFailure("Cancelled prefetch should not import the file")
    } catch is CancellationError {}
    _ = try await downloads.file("same-file") { requests += 1; return (url, 160) }
    assert(requests == 2)

    let skipped = Task {
      try await downloads.file("old", automaticFor: "old") {
        try await Task.sleep(for: .seconds(10))
        return (url, 160)
      }
    }
    while !downloads.contains("old") { await Task.yield() }
    let saving = Task {
      try await downloads.file("save", automaticFor: "old") {
        while downloads.contains("old") { try await Task.sleep(for: .milliseconds(5)) }
        try Task.checkCancellation()
        return (url, 64)
      }
    }
    while !downloads.contains("save") { await Task.yield() }
    Task { @MainActor in downloads.prioritize("next") }
    // A manual save joins this automatic transfer before the skip.
    let manual = try await downloads.file("save") { fatalError("duplicate transfer") }
    do {
      _ = try await skipped.value
      assertionFailure("Skipped audio kept downloading")
    } catch is CancellationError {}
    let kept = try await saving.value
    assert(kept.rate == 64 && kept.url == manual.url)

    func track(_ artist: String, _ index: Int, _ recording: String) -> GuestHit {
      GuestHit(
        author: "source", id: String(index), revision: Int64(Date().timeIntervalSince1970 * 1000),
        card: .init(artist: artist, title: recording, album: "Demo"),
        appearance: .init(
          recording: recording,
          torrent: .init(variants: [
            .init(
              hash: String(repeating: "a", count: 64), format: "opus", index: index,
              rate: 160, bytes: 100, original: false, parents: [])
          ])))
    }
    let a = track("A", 0, "a")
    let compact = GuestHit.Variant(
      hash: String(repeating: "a", count: 64), format: "opus",
      index: 10, rate: 64, bytes: 65, original: false, parents: [])
    let published = [compact, a.opus!]
    assert(GuestHit.Variant.published(published, rate: 160)?.index == 0)
    assert(GuestHit.Variant.published(published, rate: 64)?.index == 10)
    assert(GuestHit.Variant.published(published, rate: nil) == nil)
    assert(GuestHit.Variant.published([compact], rate: 160) == nil)
    assert(compact.estimatedDuration == 65.0 / 8000)
    assert(a.opus?.estimatedDuration == 100.0 / 20000)
    let multi = GuestHit(
      author: a.author, id: a.id, revision: a.revision, card: a.card,
      appearance: .init(recording: "a", torrent: .init(variants: [compact, a.opus!])))
    let cues = try JSONDecoder().decode([GuestHit.Preview].self, from: Data(
      #"[{"durationMs":123456,"indices":[0,10],"energy":0.41,"levels":[3,4,255]}]"#.utf8))
    assert(multi.preview(cues, hash: compact.hash)?.duration == 123.456)
    assert(multi.preview(cues, hash: compact.hash)?.levels == [3,4,255])
    assert(multi.preview(cues, hash: "wrong") == nil)
    assert(track("B", 2, "b").preview(cues, hash: compact.hash) == nil)
    assert(multi.opus(rate: 64)?.index == 10 && multi.opus(rate: 160)?.index == 0)
    assert(multi.opus(rate: 96)?.rate == 64)
    assert(multi.opus(rate: 48)?.rate == 64)
    assert(multi.opus(rate: nil)?.rate == 160)
    assert(multi.smaller(than: a.opus!).map(\.rate) == [64])
    assert(multi.smaller(than: compact).isEmpty)
    func legacy(_ rate: Int) -> GuestHit.Variant {
      .init(hash: compact.hash, format: "opus", index: rate, rate: rate, bytes: 60, original: false, parents: [])
    }
    func variantSet(_ variants: [GuestHit.Variant]) -> GuestHit {
      .init(author: a.author, id: a.id, revision: a.revision, card: a.card,
        appearance: .init(recording: "a", torrent: .init(variants: variants)))
    }
    let mixed = variantSet([legacy(48), legacy(96), a.opus!, compact])
    assert(mixed.smaller(than: a.opus!).map(\.rate) == [64])
    let previous = variantSet([legacy(48), legacy(96), a.opus!])
    assert(previous.smaller(than: a.opus!).isEmpty && previous.opus(rate: 64)?.rate == 160)
    assert(variantSet([legacy(96)]).opus(rate: 160)?.rate == 96)
    let b = track("B", 1, "b")
    let c = track("A", 2, "c")
    assert(GuestHit.merge([a], with: [b, a, c]).map(\.id) == ["0", "1", "2"])
    let hits = [a, c, b, track("C", 3, "d"), track("A", 4, "a")]
    assert(GuestHit.mix([[a, c], [b]]).map(\.id) == ["0", "1", "2"])
    assert(GuestHit.mix([hits], excluding: [a, c, b]).map(\.id) == ["3"])
    assert(GuestHit.mix([hits]).count == 4)
    let expired = GuestHit(
      author: a.author, id: a.id, revision: 1, card: a.card,
      appearance: a.appearance)
    assert(GuestHit.merge([], with: [expired]).isEmpty)
    assert(GuestHit.merge([], with: [expired], cached: { _ in true }).count == 1)
    let another = GuestHit.Variant(
      hash: String(repeating: "b", count: 64), format: "opus",
      index: 0, rate: 64, bytes: 65, original: false, parents: [])
    let catalog = [b, variantSet([a.opus!, another]), c]
    let next = [a.key, b.key, c.key, "missing"]
    let combined = [catalog.prefix(1), catalog.dropFirst()].joined()
    assert(GuestHit.metadataHashes(next, in: combined, rate: 64) { _ in false } == [another.hash, compact.hash])
    assert(GuestHit.metadataHashes(next, in: catalog, rate: 160) { _ in false } == [compact.hash])
    assert(GuestHit.metadataHashes(next, in: catalog, rate: 64) { $0.hash == compact.hash } == [another.hash])
    assert(GuestHit.metadataHashes(next, in: [expired], rate: 160) { _ in false }.isEmpty)
    let restored = try JSONDecoder().decode([GuestHit].self, from: JSONEncoder().encode(hits))
    assert(restored.map(\.key) == hits.map(\.key))
  }
}
