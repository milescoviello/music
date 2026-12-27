use super::*;

pub struct TerminalDevices(pub Arc<Remote>);

impl music_engine::local_more::Devices for TerminalDevices {
    fn page(&self, has_queue: bool) -> serde_json::Value {
        use music_engine::local::action;
        use serde_json::json;
        let remote = &self.0;
        remote.start_browsing();
        let session = remote.session();
        let (computers, nearby, _) = remote.computers();
        let choice = |label: &str, value: bool| json!({ "label": label, "value": value });
        let mut here = json!({
            "title": "This Computer",
            "detail": if session.is_none() { json!("Playing here now") } else { serde_json::Value::Null },
            "item": { "kind": "device", "id": "here", "title": "This Computer" },
            "marks": if session.is_none() { json!(["playing"]) } else { serde_json::Value::Null },
        });
        if session.is_some() {
            let mut act = action("Play Here", "playHere", json!({}));
            if has_queue {
                act["ask"] = json!("choice");
                act["prompt"] = json!("Play Here");
                act["choices"] = json!([
                    choice("Move What's Playing Here", true),
                    choice("Play Here Separately", false)
                ]);
            }
            here["do"] = act;
        }
        let mut rows = vec![here];
        for computer in computers.iter().filter(|c| c.id != remote.server.id) {
            let is_current = session.as_ref().is_some_and(|s| s.computer.id == computer.id);
            let detail = if is_current {
                match session.as_ref().unwrap().status() {
                    Status::Connecting => "Connecting…".to_string(),
                    Status::Connected if remote.plays_from_another_server() => "Signed in to a different server".into(),
                    Status::Connected => "Playing here now".into(),
                    Status::Reconnecting => "Reconnecting…".into(),
                    Status::Unreachable => "Can't be reached".into(),
                }
            } else if computer.is_paired() {
                if nearby.contains(&computer.id) {
                    "Paired".into()
                } else {
                    "Paired, not seen on this network".into()
                }
            } else if nearby.contains(&computer.id) {
                "On this network: choose it to connect".into()
            } else {
                "Choose it to connect".into()
            };
            let mut row = json!({
                "title": computer.name, "detail": detail,
                "item": { "kind": "device", "id": computer.id, "title": computer.name },
                "marks": if is_current { json!(["playing"]) } else { serde_json::Value::Null },
            });
            if !is_current {
                let mut act = action(
                    &format!("Play on {}", computer.name),
                    "playOn",
                    json!({ "device": computer.id }),
                );
                if has_queue && session.is_none() {
                    act["ask"] = json!("choice");
                    act["prompt"] = json!(format!("Play on {}", computer.name));
                    act["choices"] = json!([choice("Move What's Playing", true), choice("Just Control It", false)]);
                }
                row["do"] = act;
            }
            rows.push(row);
        }
        let mut page = json!({
            "route": "devices", "title": "Play On",
            "sections": [{ "rows": rows, "footer": remote.problem() }],
            "actions": [
                music_engine::local::action_asked("Add by Address…", "addComputer", json!({}), "text",
                    "Its address is in Settings → Remote Control on that computer."),
                action("Remote Control Settings", "open", json!({ "route": "settings/remote" })),
            ],
        });
        if let Some(pairing) = remote.pairing_with() {
            page["banner"] = json!(format!("Type the code {} is showing", pairing.name));
            let ask = music_engine::local::action_asked(
                "Enter the Code",
                "pairCode",
                json!({}),
                "text",
                &format!("The code {} shows", pairing.name),
            );
            page["actions"].as_array_mut().unwrap().insert(0, ask);
        }
        page
    }

    fn perform(
        &self,
        name: String,
        ask: serde_json::Value,
    ) -> futures::future::BoxFuture<'static, Option<serde_json::Value>> {
        use serde_json::json;
        let remote = self.0.clone();
        Box::pin(async move {
            let said = |m: &str| json!({ "ok": true, "message": m });
            let failed = |m: &str| json!({ "ok": false, "message": m });
            let find = |id: &str| remote.computers().0.into_iter().find(|c| c.id == id);
            Some(match name.as_str() {
                "playOn" => {
                    let Some(computer) = ask["device"].as_str().and_then(find) else {
                        return Some(failed("No such device"));
                    };
                    let moving = ask["value"].as_bool().unwrap_or(false);
                    remote.select(computer.clone(), moving).await;
                    match remote.problem() {
                        Some(problem) if remote.session().is_none() => failed(&problem),
                        _ => said(&format!("Playing on {}", computer.name)),
                    }
                }
                "playHere" => {
                    remote.play_here(ask["value"].as_bool().unwrap_or(true)).await;
                    said("Playing here")
                }
                "addComputer" => {
                    let Some(address) = ask["text"].as_str().filter(|a| !a.is_empty()) else {
                        return Some(failed("An address, please"));
                    };
                    remote.add_address(address).await;
                    match remote.problem() {
                        Some(problem) => failed(&problem),
                        None => said("Added"),
                    }
                }
                "pairCode" => {
                    let Some(code) = ask["text"].as_str() else {
                        return Some(failed("The code, please"));
                    };
                    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                    remote.finish_pairing(&digits).await;
                    match remote.problem() {
                        Some(problem) => failed(&problem),
                        None => said("Paired"),
                    }
                }
                "forgetComputer" => {
                    let Some(computer) = ask["device"].as_str().and_then(find) else {
                        return Some(failed("No such device"));
                    };
                    let name = computer.name.clone();
                    remote.forget_computer(computer).await;
                    said(&format!("Forgot {name}"))
                }
                "forgetPaired" => {
                    let id = ask["device"].as_str().unwrap_or("");
                    let Some(device) = remote
                        .devices()
                        .into_iter()
                        .find(|d| d.id.0.to_string().eq_ignore_ascii_case(id))
                    else {
                        return Some(failed("No such device"));
                    };
                    remote.forget(&device);
                    said(&format!("Forgot {}", device.name))
                }
                "makeKey" => {
                    let text = ask["text"].as_str().unwrap_or("");
                    let powers = ["read", "library", "play", "grab", "admin"];
                    let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
                    let scopes: Vec<String> = words
                        .iter()
                        .filter(|w| powers.contains(w))
                        .map(|w| w.to_string())
                        .collect();
                    let title = words
                        .iter()
                        .filter(|w| !powers.contains(w))
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if title.is_empty() {
                        return Some(failed("Name the key first: what it's for."));
                    }
                    let scopes = if scopes.is_empty() {
                        vec!["read".to_string()]
                    } else {
                        scopes
                    };
                    match remote.link.make_key(&title, &scopes).await {
                        Ok((_, token)) => {
                            json!({ "ok": true, "message": "Copy it now: it isn't shown again.", "value": token })
                        }
                        Err(why) => failed(&why.0),
                    }
                }
                "revokeKey" => {
                    let Some(id) = ask["id"].as_str() else {
                        return Some(failed("Which key?"));
                    };
                    match remote.link.revoke_key(id).await {
                        Ok(()) => said("Revoked"),
                        Err(why) => failed(&why.0),
                    }
                }
                _ => return None,
            })
        })
    }

    fn set_remote(&self, key: &str, value: &serde_json::Value) -> bool {
        match key {
            "remote.enabled" => match value.as_bool() {
                Some(on) => {
                    self.0.set_enabled(on);
                    true
                }
                None => false,
            },
            "remote.name" => match value.as_str() {
                Some(name) => {
                    self.0.set_name(name);
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn remote_sections(&self) -> Vec<serde_json::Value> {
        use serde_json::json;
        let remote = &self.0;
        let addresses = crate::remote::local_addresses();
        let address = match remote.port() {
            Some(port) if addresses.is_empty() => format!("Port {port}"),
            Some(port) => addresses
                .iter()
                .map(|a| format!("{a}:{port}"))
                .collect::<Vec<_>>()
                .join(", "),
            None => {
                if remote.app.remote_enabled() {
                    "Not listening".into()
                } else {
                    "Off".into()
                }
            }
        };
        let devices = remote.devices();
        vec![
            json!({ "style": "facts", "rows": [
                { "title": "Address", "detail": address },
                { "title": "Connected Now", "detail": remote.listener_count().to_string() },
                { "title": "Home Server", "detail": if remote.link.status() == music_engine::server_link::Status::Linked { "Linked" } else { "Not linked" } },
            ]}),
            json!({ "title": "Paired Devices", "rows": devices.iter().map(|d| json!({
                "title": d.name,
                "subtitle": format!("Paired {}", chrono::DateTime::<chrono::Local>::from(std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(d.paired_at.unix().max(0.0))).format("%-d %b %Y")),
                "do": music_engine::local::action_confirmed("Forget", "forgetPaired", json!({ "device": d.id.0.to_string().to_uppercase() }),
                    &format!("Forget {}?", d.name), true),
            })).collect::<Vec<_>>(),
            "footer": if devices.is_empty() { json!("No other devices yet. Your own devices need no pairing.") } else { serde_json::Value::Null } }),
        ]
    }

    fn api_page(&self) -> futures::future::BoxFuture<'static, serde_json::Value> {
        use serde_json::json;
        let remote = self.0.clone();
        Box::pin(async move {
            let link = &remote.link;
            let linked = link.status() == music_engine::server_link::Status::Linked;
            let mut sections = vec![json!({ "style": "facts", "rows": [
                { "title": "Server", "detail": if linked { if link.is_admin() { "Linked" } else { "Linked, can't make keys" } } else { "Not linked" } },
            ], "footer": "The server is an MCP server at /mcp. Make a key named for it, then: claude mcp add --transport http music <server>/mcp --header \"Authorization: Bearer <key>\"." })];
            if let Ok(keys) = link.keys().await {
                let rows: Vec<serde_json::Value> = keys
                    .iter()
                    .map(|key| {
                        let used = key
                            .last_used
                            .map(|at| {
                                format!(
                                    "Used {}",
                                    chrono::DateTime::<chrono::Local>::from(
                                        std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(at.max(0.0))
                                    )
                                    .format("%-d %b %Y")
                                )
                            })
                            .unwrap_or_else(|| "Not used".into());
                        let mine = key.device.as_deref() == Some(remote.server.id.as_str());
                        json!({
                            "title": key.name, "subtitle": key.scopes.join(", "), "detail": used,
                            "do": if mine { serde_json::Value::Null } else {
                                music_engine::local::action_confirmed("Revoke", "revokeKey", json!({ "id": key.id }),
                                    &format!("Revoke {}? Anything using it stops working.", key.name), true)
                            },
                        })
                    })
                    .collect();
                let empty = rows.is_empty();
                sections.push(json!({ "title": "Keys", "rows": rows, "footer": if empty { json!("No keys yet") } else { serde_json::Value::Null } }));
            }
            let mut page =
                json!({ "route": "settings/api", "title": "Server API", "sections": sections, "actions": [] });
            if link.is_admin() {
                page["actions"] = json!([music_engine::local::action_asked(
                    "Make a Key",
                    "makeKey",
                    json!({}),
                    "text",
                    "Name, then its powers: read library play grab admin (e.g. \"laptop scripts read play\")"
                )]);
            }
            page
        })
    }
}
