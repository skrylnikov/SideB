// One short-lived handoff per owner. The single-owner server has one process.
// Never persist the listener's queue or issue a second claim for the same offer.
use super::*;
use axum::Extension;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Deserialize, Serialize)]
pub struct Queue {
    source: String,
    ids: Vec<String>,
    index: usize,
    seconds: f64,
}

#[derive(Serialize)]
struct Offer {
    id: String,
    #[serde(flatten)]
    queue: Queue,
    #[serde(skip)]
    created: Instant,
}

#[derive(Default, Clone)]
pub struct Slot(Arc<Mutex<Option<Offer>>>);

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum Command {
    Publish {
        previous: Option<String>,
        queue: Queue,
    },
    Claim {
        id: String,
    },
}

fn current(slot: &mut Option<Offer>) -> Option<&Offer> {
    if slot.as_ref().is_some_and(|o| o.created.elapsed() >= TTL) {
        *slot = None;
    }
    slot.as_ref()
}

fn reply(offer: Option<&Offer>) -> Response {
    ([("cache-control", "no-store")], Json(offer)).into_response()
}

pub async fn read(Extension(slot): Extension<Slot>) -> Response {
    let mut slot = slot.0.lock().await;
    reply(current(&mut slot))
}

pub async fn write(Extension(slot): Extension<Slot>, Json(cmd): Json<Command>) -> Response {
    let mut slot = slot.0.lock().await;
    let version = current(&mut slot).map(|o| o.id.as_str());
    match cmd {
        Command::Publish { previous, queue } if version == previous.as_deref() => {
            if !matches!(queue.source.as_str(), "web" | "ios")
                || queue.ids.len() > 10000
                || queue.index >= queue.ids.len()
                || queue.ids.iter().any(|id| id.is_empty() || id.len() > 128)
                || !queue.seconds.is_finite()
                || !(0.0..=604800.0).contains(&queue.seconds)
            {
                return (
                    StatusCode::BAD_REQUEST,
                    "Некорректная очередь SideB Connect",
                )
                    .into_response();
            }
            *slot = Some(Offer {
                id: uuid::Uuid::new_v4().to_string(),
                queue,
                created: Instant::now(),
            });
            reply(slot.as_ref())
        }
        Command::Claim { id } if version == Some(&id) => reply(slot.take().as_ref()),
        _ => (
            StatusCode::CONFLICT,
            "Передача изменилась или истекла. Обновите SideB Connect.",
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_queue_is_discarded() {
        let mut slot = Some(Offer {
            id: "old".into(),
            queue: Queue {
                source: "web".into(),
                ids: vec!["a".into()],
                index: 0,
                seconds: 0.,
            },
            created: Instant::now() - TTL,
        });
        assert!(current(&mut slot).is_none());
        assert!(slot.is_none());
    }
}
