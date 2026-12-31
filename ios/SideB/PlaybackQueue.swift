import Foundation
import SwiftUI

struct PlaybackQueue {
  private(set) var tracks: [Track] = []
  private(set) var index = 0
  var loop = RepeatMode.off
  var sleepAtEnd = false

  var current: Track? { tracks.indices.contains(index) ? tracks[index] : nil }
  var automaticNext: Int? { next(after: index, automatic: true) }

  private func next(after cursor: Int, automatic: Bool) -> Int? {
    guard tracks.indices.contains(cursor) else { return nil }
    if automatic {
      if sleepAtEnd { return nil }
      if loop == .one { return cursor }
    }
    if cursor + 1 < tracks.count { return cursor + 1 }
    return loop == .all ? 0 : nil
  }

  func destination(_ step: Int) -> Int? {
    if step == 1 { return next(after: index, automatic: false) }
    let target = index + step
    return tracks.indices.contains(target) ? target : nil
  }

  func upcoming(_ count: Int) -> [Track] {
    var result: [Track] = []
    var cursor = index
    while result.count < count,
      let next = next(after: cursor, automatic: true), next != index
    {
      result.append(tracks[next])
      cursor = next
    }
    return result
  }

  mutating func replace(_ tracks: [Track], at index: Int = 0, shuffled: Bool = false) {
    precondition(tracks.indices.contains(index) || (tracks.isEmpty && index == 0))
    self.tracks = shuffled ? tracks.shuffled() : tracks
    self.index = index
  }

  mutating func select(_ index: Int) {
    precondition(tracks.indices.contains(index))
    self.index = index
  }

  mutating func updateDuration(_ seconds: Double) {
    guard current != nil else { return }
    tracks[index].duration = seconds
  }

  #if os(iOS)
    mutating func updatePreviews(hash: String, previews: [String: GuestHit.Preview],
      isSaved: (Track) -> Bool) -> Double?
    {
      var duration: Double?
      for i in tracks.indices {
        guard tracks[i].artworkHash == hash, let info = previews[tracks[i].id], !isSaved(tracks[i]) else { continue }
        tracks[i].energy = info.energy
        tracks[i].duration = info.duration
        if i == index { duration = info.duration }
      }
      return duration
    }

    mutating func insertSuggestions(_ suggestions: [Track]) {
      // Keep the next track already prepared by the audio engine.
      tracks.insert(contentsOf: suggestions.prefix(2), at: min(tracks.count, index + 2))
    }
  #endif

  func recent(newOnly: Bool) -> [Track] {
    newOnly ? tracks : Array(tracks.suffix(30))
  }

  mutating func fill(newOnly: Bool, librarySize: Int, picks: ([Track]) -> [Track]) -> Bool {
    let remaining = tracks.count - index
    guard current != nil, remaining <= 4, librarySize > 0 else { return false }
    var more = picks(recent(newOnly: newOnly))
    if more.isEmpty && !newOnly && remaining <= 2 {
      let keep = max(remaining, min(30, librarySize / 2))
      more = picks(Array(tracks.suffix(keep)))
    }
    tracks += more
    return !more.isEmpty
  }

  mutating func redirect(librarySize: Int, picks: ([Track]) -> [Track]) {
    guard current != nil, tracks.dropFirst(index + 1).allSatisfy({ $0.recommendation != nil }) else { return }
    let recent = tracks.prefix(index + 1).suffix(max(2, min(30, librarySize / 2)))
    let replacement = picks(Array(recent))
    if !replacement.isEmpty { tracks.replaceSubrange((index + 1)..., with: replacement) }
  }

  mutating func enqueue(_ track: Track, next: Bool) {
    var manual = track
    manual.recommendation = nil
    tracks.insert(manual, at: next && current != nil ? index + 1 : tracks.count)
  }

  mutating func reorder(_ from: IndexSet, to: Int) -> Bool {
    guard !from.isEmpty, from.allSatisfy(tracks.indices.contains), (0...tracks.count).contains(to)
    else { return false }
    // A track may occur more than once. Follow the playing row by its original position.
    var order = Array(tracks.indices)
    order.move(fromOffsets: from, toOffset: to)
    tracks = order.map { old in
      var track = tracks[old]
      if from.contains(old) { track.recommendation = nil }
      return track
    }
    index = order.firstIndex(of: index) ?? 0
    return true
  }

  mutating func remove(_ offsets: IndexSet, includingCurrent: Bool = false) -> Bool {
    guard !offsets.isEmpty, offsets.allSatisfy(tracks.indices.contains),
      includingCurrent || !offsets.contains(index) else { return false }
    let before = offsets.count(in: 0..<index)
    tracks.remove(atOffsets: offsets)
    index = min(index - before, max(0, tracks.count - 1))
    return true
  }
}
