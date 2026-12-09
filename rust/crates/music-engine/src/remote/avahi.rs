//! Advertising the remote on the LAN through Avahi, over the system bus (Swift: `Avahi`).
//!
//! D-Bus rather than libavahi-client: no new library to build against or install, and a
//! desktop without Avahi running just goes unannounced -- the phone can still add it by
//! address. Avahi drops the entry by itself when the bus connection closes, so the
//! advertisement lives exactly as long as the connection it was made on.

use zbus::Connection;

/// The service the phone browses for (Swift: `RemoteControl.SERVICE_TYPE`), and the TXT
/// records it reads: this installation's stable id and the protocol version.
pub fn txt_records(id: &str) -> Vec<String> {
    vec![format!("id={id}"), "v=1".into()]
}

/// An advertisement kept alive: the entry lives while the connection does.
pub struct Advertisement {
    // Held so Avahi keeps the entry; dropping it withdraws.
    _connection: Connection,
}

/// Publishes the service, replacing whatever was advertised before. A name already taken
/// on this network gets a number, as Avahi's own tools do.
pub async fn publish(name: &str, service_type: &str, port: u16, txt: Vec<String>) -> zbus::Result<Advertisement> {
    let connection = Connection::system().await?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.Avahi"),
            "/",
            Some("org.freedesktop.Avahi.Server"),
            "EntryGroupNew",
            &(),
        )
        .await?;
    let group: (zbus::OwnedObjectPath,) = reply.body().deserialize()?;
    let group = group.0;
    let records: Vec<Vec<u8>> = txt.into_iter().map(|entry| entry.into_bytes()).collect();
    for candidate in [name.to_string(), format!("{name} (2)"), format!("{name} (3)")] {
        let added = connection
            .call_method(
                Some("org.freedesktop.Avahi"),
                group.as_str(),
                Some("org.freedesktop.Avahi.EntryGroup"),
                "AddService",
                &(
                    -1i32,
                    -1i32,
                    0u32,
                    candidate.as_str(),
                    service_type,
                    "",
                    "",
                    port,
                    records.clone(),
                ),
            )
            .await;
        if added.is_err() {
            continue;
        }
        let _ = connection
            .call_method(
                Some("org.freedesktop.Avahi"),
                group.as_str(),
                Some("org.freedesktop.Avahi.EntryGroup"),
                "Commit",
                &(),
            )
            .await;
        return Ok(Advertisement {
            _connection: connection,
        });
    }
    // Every candidate taken: unannounced, as a desktop without Avahi is.
    Err(zbus::Error::Failure("every service name was taken".into()))
}
