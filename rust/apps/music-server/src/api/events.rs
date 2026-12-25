use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use serde_json::{Map, Value, json};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use super::Kind::{Integer, Text};
use super::{
    Answer, Api, Call, Endpoint, answer, blocking, changing, defaulting, optional, reading, refusal, token_of,
};
use crate::events::{Event, TYPES, matches};
use crate::keys::Scope;
use crate::query::Query;
use crate::reply::Refused;
use crate::sse::{self, Feed};

pub fn endpoints() -> Vec<Endpoint> {
    let (admin, one) = (Scope::Admin, "/webhooks/{hook_id}");
    let add = "Add a webhook: {url, types: [..], name?, secret?, style: plain|hermes}; its secret is shown once";
    vec![
        reading(
            "/events",
            events,
            "Recent events after an id (types: prefixes, comma-separated)",
        )
        .with([
            defaulting("since", Integer, "0"),
            optional("types", Text),
            defaulting("limit", Integer, "100"),
        ]),
        reading("/events/types", types, "Every event type"),
        reading(
            "/events/stream",
            stream,
            "Events as they happen (server-sent events; Last-Event-ID resumes)",
        )
        .with([optional("types", Text), optional("since", Integer)]),
        changing(
            Method::GET,
            "/webhooks",
            admin,
            hooks,
            "Every webhook (without secrets)",
        ),
        changing(Method::POST, "/webhooks", admin, add_hook, add),
        changing(
            Method::PATCH,
            one,
            admin,
            change_hook,
            "Change a webhook, or switch it on/off",
        ),
        changing(Method::DELETE, one, admin, remove_hook, "Remove a webhook"),
        changing(
            Method::POST,
            "/webhooks/{hook_id}/test",
            admin,
            test_hook,
            "Send a test event to one webhook",
        )
        .without_a_body(),
    ]
}

fn events(call: &Call) -> Answer {
    let after = call.number("since").unwrap_or(0);
    let events = call
        .api
        .bus
        .since(after, &call.query.list("types"), call.count("limit", 1000));
    let events: Vec<&Event> = events.iter().map(|event| &**event).collect();
    answer(json!({"items": events}))
}

fn types(_: &Call) -> Answer {
    let types: Map<String, Value> = TYPES
        .iter()
        .map(|(kind, about)| (kind.to_string(), json!(about)))
        .collect();
    answer(json!({"types": types}))
}

struct Following {
    events: broadcast::Receiver<Arc<Event>>,
    wanted: Vec<String>,
    after: u64,
}

impl Following {
    async fn event(&mut self) -> Option<Arc<Event>> {
        loop {
            match self.events.recv().await {
                Ok(event) => {
                    let is_wanted = self.wanted.is_empty() || matches(&event.kind, &self.wanted);
                    if is_wanted && event.id > self.after {
                        return Some(event);
                    }
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return None,
            }
        }
    }
}

impl Feed for Following {
    async fn next(&mut self) -> Option<String> {
        self.event().await.map(|event| event.frame())
    }
}

fn stream(call: &Call) -> Answer {
    let resumed = call
        .headers
        .get("last-event-id")
        .and_then(|id| id.to_str().ok()?.parse().ok());
    let after: u64 = call.number("since").or(resumed).unwrap_or(0);
    let mut following = Following {
        events: call.api.bus.subscribe(),
        wanted: call.query.list("types"),
        after,
    };
    let mut missed = Vec::new();
    if after > 0 {
        missed = call.api.bus.since(after, &following.wanted, 1000);
        following.after = missed.last().map_or(after, |event| event.id);
    }
    Ok(sse::response(
        missed.iter().map(|event| event.frame()).collect(),
        following,
    ))
}

async fn send(mut socket: WebSocket, mut following: Following) {
    loop {
        tokio::select! {
            event = following.event() => {
                let Some(event) = event else { return };
                let text = serde_json::to_string(&*event).unwrap_or_default();
                if socket.send(Message::from(text)).await.is_err() {
                    return;
                }
            }
            told = socket.recv() => match told {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

pub async fn socket(
    State(api): State<Arc<Api>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    upgrade: WebSocketUpgrade,
) -> Response {
    let query = Query::parse(query.as_deref().unwrap_or(""));
    let token = token_of(&headers, &query);
    let events = api.bus.subscribe();
    let key = blocking(move || api.keys.check(token.as_deref())).await;
    let refused = match key {
        Ok(key) if key.allows(Scope::Read) => None,
        Ok(_) => Some(Refused::new(403, "this key cannot do that: it needs the 'read' scope")),
        Err(refused) => Some(refused),
    };
    if let Some(refused) = refused {
        return refusal(refused);
    }
    let following = Following {
        events,
        wanted: query.list("types"),
        after: 0,
    };
    upgrade.on_upgrade(move |socket| send(socket, following))
}

fn hooks(call: &Call) -> Answer {
    answer(json!({"items": call.api.bus.hooks.listed()}))
}

fn no_such_hook() -> Refused {
    Refused::new(404, "no such webhook")
}

fn add_hook(call: &Call) -> Answer {
    answer(call.api.bus.hooks.add(&call.object()?)?)
}

fn change_hook(call: &Call) -> Answer {
    let changed = call.api.bus.hooks.update(call.named("hook_id"), &call.object()?)?;
    answer(changed.ok_or_else(no_such_hook)?)
}

fn remove_hook(call: &Call) -> Answer {
    let id = call.named("hook_id");
    if !call.api.bus.hooks.remove(id)? {
        return Err(no_such_hook());
    }
    answer(json!({"removed": id}))
}

fn test_hook(call: &Call) -> Answer {
    answer(
        call.api
            .bus
            .hooks
            .test(call.named("hook_id"))
            .ok_or_else(no_such_hook)?,
    )
}
