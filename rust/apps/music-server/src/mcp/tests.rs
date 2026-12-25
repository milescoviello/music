use super::*;
use crate::api::tests::{Fixture, fixture};
use crate::routes;

async fn send(fixture: &Fixture, headers: &[(&str, &str)], message: Value) -> (u16, Value) {
    let mut request = Request::builder().method(Method::POST).uri("/mcp");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::from(message.to_string())).unwrap();
    let response = routes::all(&fixture.api).oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn ask_as(fixture: &Fixture, key: &str, method: &str, params: Value) -> Value {
    let bearer = format!("Bearer {key}");
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let (status, answer) = send(fixture, &[("authorization", &bearer)], message).await;
    assert_eq!(status, 200, "{answer}");
    answer
}

async fn call(fixture: &Fixture, key: &str, name: &str, arguments: Value) -> (String, bool) {
    let answer = ask_as(
        fixture,
        key,
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    )
    .await;
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str().unwrap().to_string();
    (text, result["isError"] == true)
}

#[tokio::test]
async fn a_client_shakes_hands_and_lists_the_tools() {
    let fixture = fixture();
    assert_eq!(send(&fixture, &[], json!({})).await.0, 401);
    let hello = async |version: &str| {
        let hello =
            json!({"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}});
        ask_as(&fixture, &fixture.admin, "initialize", hello).await["result"].clone()
    };
    let welcome = hello("2025-06-18").await;
    assert_eq!(
        (&welcome["protocolVersion"], &welcome["serverInfo"]["name"]),
        (&json!("2025-06-18"), &json!("music"))
    );
    assert_eq!(hello("1999-01-01").await["protocolVersion"], "2025-11-25");
    let listed = ask_as(&fixture, &fixture.admin, "tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 28);
    let control = tools.iter().find(|tool| tool["name"] == "control").unwrap();
    assert_eq!(control["inputSchema"]["required"], json!(["action"]));
    assert_eq!(
        control["inputSchema"]["properties"]["index"],
        json!({"anyOf": [{"type": "integer"}, {"type": "null"}], "default": null})
    );
    let bearer = format!("Bearer {}", fixture.admin);
    let told = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    assert_eq!(send(&fixture, &[("authorization", &bearer)], told).await.0, 202);
    let unknown = ask_as(&fixture, &fixture.admin, "tools/fly", json!({})).await;
    assert_eq!(unknown["error"]["code"], -32601);
}

#[tokio::test]
async fn a_client_without_a_handshake_says_who_it_is_each_time() {
    let fixture = fixture();
    let bearer = format!("Bearer {}", fixture.admin);
    let ask = async |version: &str, header: &str, method: &str| {
        let params = json!({"_meta": {VERSION_KEY: version, CAPABILITIES_KEY: {}}});
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let headers = [
            ("authorization", bearer.as_str()),
            ("mcp-protocol-version", version),
            ("mcp-method", header),
        ];
        send(&fixture, &headers, message).await
    };
    let (status, found) = ask(WITHOUT, "server/discover", "server/discover").await;
    assert_eq!(
        (status, &found["result"]["supportedVersions"]),
        (200, &json!([WITHOUT]))
    );
    assert_eq!(found["result"]["resultType"], "complete");
    let (_, listed) = ask(WITHOUT, "tools/list", "tools/list").await;
    assert_eq!(
        (
            listed["result"]["tools"].as_array().unwrap().len(),
            &listed["result"]["ttlMs"]
        ),
        (28, &json!(0))
    );
    let (status, refused) = ask(WITHOUT, "tools/call", "tools/list").await;
    assert_eq!((status, &refused["error"]["code"]), (400, &json!(HEADERS_DISAGREE)));
    let (status, refused) = ask("2099-01-01", "tools/list", "tools/list").await;
    assert_eq!(
        (status, &refused["error"]["data"]["supported"]),
        (400, &json!([WITHOUT]))
    );
    assert_eq!(ask(WITHOUT, "ping", "ping").await.0, 404);
}

#[tokio::test]
async fn deleting_asks_first() {
    let fixture = fixture();
    let admin = &fixture.admin;
    for (name, arguments) in [
        ("delete_playlist", json!({"id": "p1"})),
        ("edit_playlist", json!({"id": "p1", "remove_indexes": "[0]"})),
        ("control", json!({"action": "clearQueue"})),
        ("subsonic", json!({"method": "deletePlaylist", "params": {"id": "p1"}})),
        ("api", json!({"method": "delete", "path": "/v2/keys/k"})),
        (
            "api",
            json!({"method": "POST", "path": "/v2/subsonic/deletePlaylist", "body": {"id": "p1"}}),
        ),
        (
            "api",
            json!({"method": "GET", "path": "/v2/subsonic/deletePlaylist?id=p1"}),
        ),
        (
            "api",
            json!({"method": "PATCH", "path": "/v2/playlists/p1", "body": {"remove": [0]}}),
        ),
    ] {
        let (text, is_error) = call(&fixture, admin, name, arguments).await;
        assert!(text.contains("Ask the user") && !is_error, "{name}: {text}");
    }
    assert!(fixture.asked().is_empty());
    let (_, is_error) = call(&fixture, admin, "delete_playlist", json!({"id": "p1", "confirm": true})).await;
    assert!(!is_error);
    assert!(fixture.asked()[0].contains("deletePlaylist"));
}

#[tokio::test]
async fn a_tool_does_what_its_key_may() {
    let fixture = fixture();
    let (refused, is_error) = call(&fixture, &fixture.reader, "like", json!({"id": "s1"})).await;
    assert!(is_error && refused.starts_with("Error executing tool like: 403: this key cannot do that"));
    let (found, is_error) = call(
        &fixture,
        &fixture.reader,
        "search",
        json!({"query": "a b&c", "songs": "3"}),
    )
    .await;
    assert!(!is_error && found.contains("\n  \"songs\": ["), "{found}");
    assert!(fixture.asked()[0].ends_with("&query=a+b%26c&artistCount=5&albumCount=10&songCount=3"));
    call(
        &fixture,
        &fixture.admin,
        "like",
        json!({"id": "a/1", "kind": "album", "liked": false}),
    )
    .await;
    assert!(fixture.asked()[0].ends_with("&albumId=a%2F1"));
}

#[tokio::test]
async fn what_a_tool_cannot_take_is_said() {
    let fixture = fixture();
    let wrong = async |name: &str, arguments: Value| {
        let (text, is_error) = call(&fixture, &fixture.admin, name, arguments).await;
        assert!(is_error);
        text
    };
    assert_eq!(wrong("fly", json!({})).await, "Unknown tool: fly");
    assert_eq!(
        wrong("rate", json!({"id": "x"})).await,
        "Error executing tool rate: rating is needed"
    );
    let nine = wrong("rate", json!({"id": "x", "rating": "nine"})).await;
    assert_eq!(
        nine,
        "Error executing tool rate: rating is not a whole number: \"nine\""
    );
    let thing = wrong("about", json!({"kind": "thing", "id": "x"})).await;
    assert_eq!(thing, "Error executing tool about: kind is song, album or artist");
    let outside = wrong("api", json!({"method": "GET", "path": "/v1/status"})).await;
    assert_eq!(outside, "Error executing tool api: path starts with /v2/");
}
