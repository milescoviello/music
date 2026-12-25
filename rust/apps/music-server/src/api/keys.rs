use axum::http::Method;
use serde_json::{Value, json};

use super::{Answer, Call, Endpoint, Kind, Needs, Run, answer, changing, defaulting, endpoint, reading};
use crate::keys::{self, Key, Scope};
use crate::reply::Refused;

pub fn endpoints() -> Vec<Endpoint> {
    let admin = Scope::Admin;
    let linking = "Link an app: its music-server sign-in for a device key";
    vec![
        endpoint(
            Method::POST,
            "/auth/app",
            Needs::Nothing,
            Run::Blocking(link_app),
            linking,
        )
        .noted(
            "`{device, name, kind, version?, u, p}` (or `t` and `s` instead of `p`). The sign-in is checked with the \
             music server; an admin's gets a key with every scope. Asking again for the same device returns a fresh \
             key and retires the old one.",
        ),
        reading("/me", me, "The key this request used"),
        changing(Method::GET, "/keys", admin, list, "Every key (never their tokens)").with([defaulting(
            "revoked",
            Kind::Flag,
            "false",
        )]),
        changing(
            Method::POST,
            "/keys",
            admin,
            create,
            "Make a key; its token is shown once",
        ),
        changing(
            Method::PATCH,
            "/keys/{key_id}",
            admin,
            update,
            "Rename a key or change its scopes",
        ),
        changing(Method::DELETE, "/keys/{key_id}", admin, revoke, "Revoke a key"),
    ]
}

fn with_token(key: &Key, token: &str) -> Value {
    let mut key = json!(key);
    key["key"] = json!(token);
    key
}

fn link_app(call: &Call) -> Answer {
    let body = call.object()?;
    let text = |name: &str| body[name].as_str().unwrap_or("");
    let device = text("device");
    if device.is_empty() || device.chars().count() > 64 || text("u").is_empty() {
        return Err(Refused::new(400, "device and u are needed"));
    }
    let user = call.api.subsonic.adopt(&body)?;
    let is_admin = user["adminRole"] == true;
    let scopes = Scope::ALL
        .into_iter()
        .filter(|scope| is_admin || *scope != Scope::Admin);
    let name = match text("name") {
        "" => "Device",
        name => name,
    };
    let keys = &call.api.keys;
    let old = keys.of_device(device)?;
    let (key, token) = keys.create(&format!("{name} (app)"), scopes.collect(), "device", Some(device))?;
    if let Some(old) = old {
        keys.revoke(&old.id)?;
    }
    answer(json!({"key": token, "id": key.id, "scopes": key.scopes, "device": device}))
}

fn me(call: &Call) -> Answer {
    answer(&call.key)
}

fn list(call: &Call) -> Answer {
    answer(json!({"items": call.api.keys.all(call.flag("revoked"))?, "scopes": Scope::ALL}))
}

fn create(call: &Call) -> Answer {
    let body = call.object()?;
    let scopes = match &body["scopes"] {
        Value::Null => keys::scopes(["read"])?,
        asked => keys::asked_scopes(asked)?,
    };
    let kind = body["kind"].as_str().unwrap_or("integration");
    let (key, token) = call
        .api
        .keys
        .create(body["name"].as_str().unwrap_or(""), scopes, kind, None)?;
    let made = json!({"id": key.id, "name": key.name, "scopes": key.scopes});
    call.api.bus.emit("key.created", made);
    answer(with_token(&key, &token))
}

fn update(call: &Call) -> Answer {
    let body = call.object()?;
    let scopes = match &body["scopes"] {
        Value::Null => None,
        asked => Some(keys::asked_scopes(asked)?),
    };
    let id = call.named("key_id");
    let changed = call.api.keys.update(id, body["name"].as_str(), scopes.as_ref())?;
    answer(changed.ok_or_else(|| Refused::new(404, "no such key"))?)
}

fn revoke(call: &Call) -> Answer {
    let id = call.named("key_id");
    if !call.api.keys.revoke(id)? {
        return Err(Refused::new(404, "no such key, or already revoked"));
    }
    call.api.bus.emit("key.revoked", json!({"id": id}));
    answer(json!({"revoked": id}))
}
