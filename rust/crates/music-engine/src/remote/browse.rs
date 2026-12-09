//! Finds the computers running Music on this network, for Play On (Swift: `AvahiBrowser`).
//!
//! Avahi's service browser over the system bus, as `avahi::publish` announces this one.
//! Each one found is resolved to an address, port and TXT record; its `id` tells a
//! computer seen twice, and this computer itself, which is left out. Runs until the
//! stream ends -- the subscription, and with it the browsing, dies with the connection.

use std::collections::HashMap;

use futures::StreamExt;
use zbus::{Connection, MessageStream};

/// What Play On shows: another computer, found and resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Sighting {
    /// The installation's stable id, from the TXT record.
    pub id: String,
    /// Avahi's name for the service -- what a removal says.
    pub name: String,
    pub host: String,
    pub port: u16,
}

/// Browses for `service_type`, reporting the whole set of sightings every time it
/// changes. Resolving happens here, on the runtime this runs on -- Swift needed a thread
/// of its own because GDBus blocks; this does not.
pub async fn browse(
    service_type: &str,
    own_id: &str,
    mut report: impl FnMut(Vec<Sighting>) + Send + 'static,
) -> zbus::Result<()> {
    let connection = Connection::system().await?;
    // Subscribed before the browser exists, so nothing it says first is missed.
    let mut stream =
        MessageStream::for_match_rule("interface='org.freedesktop.Avahi.ServiceBrowser'", &connection, None).await?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.Avahi"),
            "/",
            Some("org.freedesktop.Avahi.Server"),
            "ServiceBrowserNew",
            // Interface, protocol (IPv4: a link-local IPv6 needs its interface in a URL),
            // type, domain, flags -- as Swift's.
            &(-1i32, 0i32, service_type, "", 0u32),
        )
        .await?;
    let browser: (zbus::OwnedObjectPath,) = reply.body().deserialize()?;
    let browser = browser.0.as_str().to_string();
    let mut sightings: HashMap<String, Sighting> = HashMap::new();
    while let Some(message) = stream.next().await {
        let Ok(message) = message else { continue };
        if message.header().path().map(|p| p.as_str()) != Some(browser.as_str()) {
            continue;
        }
        // `(iisssu)`: interface, protocol, name, type, domain, flags.
        let Ok(item) = message.body().deserialize::<(i32, i32, String, String, String, u32)>() else {
            continue;
        };
        if item.3 != service_type {
            continue;
        }
        // `header()` hands back a temporary, so the member is copied out before it goes.
        let member = message
            .header()
            .member()
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        match member.as_str() {
            "ItemRemove" => {
                if sightings.remove(&item.2).is_some() {
                    report(sightings.values().cloned().collect());
                }
            }
            "ItemNew" => {
                // `ResolveService`, answered `(iissssisqaayu)`: the address, port and TXT.
                let resolved = connection
                    .call_method(
                        Some("org.freedesktop.Avahi"),
                        "/",
                        Some("org.freedesktop.Avahi.Server"),
                        "ResolveService",
                        &(
                            item.0,
                            item.1,
                            item.2.as_str(),
                            item.3.as_str(),
                            item.4.as_str(),
                            0i32,
                            0u32,
                        ),
                    )
                    .await;
                let Ok(reply) = resolved else { continue };
                // interface, protocol, name, type, domain, host, address protocol, address,
                // port, TXT, flags.
                let Ok((_, _, _, _, _, _host, _aprotocol, address, port, txt, _flags)) = reply.body().deserialize::<(
                    i32,
                    i32,
                    String,
                    String,
                    String,
                    String,
                    i32,
                    String,
                    u16,
                    Vec<Vec<u8>>,
                    u32,
                )>(
                ) else {
                    continue;
                };
                let mut id = None;
                for entry in txt {
                    if let Ok(text) = String::from_utf8(entry) {
                        if let Some(rest) = text.strip_prefix("id=") {
                            id = Some(rest.to_string());
                        }
                    }
                }
                let Some(id) = id else { continue };
                if id == own_id {
                    continue;
                }
                sightings.insert(
                    item.2.clone(),
                    Sighting {
                        id,
                        name: item.2.clone(),
                        host: address,
                        port,
                    },
                );
                report(sightings.values().cloned().collect());
            }
            _ => {}
        }
    }
    Ok(())
}
