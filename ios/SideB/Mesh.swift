import Foundation

enum MeshQuery {
  case text(String)
  case publicCatalog(String)
  case similar(String)
  var path: String {
    if case .publicCatalog = self { return "siftmesh/community/search" }
    return "siftmesh/query"
  }
  var payload: [String: String] {
    switch self {
    case .text(let text): ["mode": "text", "text": text]
    case .publicCatalog(let text): ["text": text]
    case .similar(let id): ["mode": "similar", "id": id]
    }
  }
}

struct MeshResult: Decodable {
  struct Fields: Decodable { let artist, title, album: String? }
  struct Hit: Decodable {
    let fields, card: Fields?
    let sources: [String]?
    let cosine: Double?
    var name: String { fields?.title ?? card?.title ?? "" }
    var performer: String { fields?.artist ?? card?.artist ?? "" }
    var record: String { fields?.album ?? card?.album ?? "" }
    func matches(_ tracks: [Track]) -> [Track] {
      guard !name.isEmpty, !performer.isEmpty else { return [] }
      return tracks.filter {
        $0.title.caseInsensitiveCompare(name) == .orderedSame
          && $0.artist.caseInsensitiveCompare(performer) == .orderedSame
          && (record.isEmpty || $0.album.caseInsensitiveCompare(record) == .orderedSame)
      }
    }
  }
  let hits: [Hit]?
  let names: [String: String]?
  let partial: Bool?
  let status: String?
  var incomplete: Bool { partial == true || status == "partial" }
}
