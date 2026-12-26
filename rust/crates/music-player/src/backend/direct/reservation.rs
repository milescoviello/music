//! The desktop's protocol for handing a sound card over (org.freedesktop.ReserveDevice1): a sound
//! server that holds the card lets go of it, and takes it back when the name is given up.

use std::sync::mpsc;

use tokio::sync::oneshot;
use zbus::Connection;
use zbus::connection::Builder;
use zbus::fdo::{RequestNameFlags, RequestNameReply};

const INTERFACE: &str = "org.freedesktop.ReserveDevice1";
const PRIORITY: i32 = 10;

struct Held {
    device: String,
}

#[zbus::interface(name = "org.freedesktop.ReserveDevice1")]
impl Held {
    fn request_release(&self, _priority: i32) -> bool {
        false
    }

    #[zbus(property)]
    fn priority(&self) -> i32 {
        PRIORITY
    }

    #[zbus(property)]
    fn application_name(&self) -> &str {
        "Sonic"
    }

    #[zbus(property)]
    fn application_device_name(&self) -> &str {
        &self.device
    }
}

pub struct Reservation {
    given_up: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Reservation {
    pub fn take(card: i32, device: &str) -> Result<Reservation, String> {
        Self::take_on(None, card, device)
    }

    fn take_on(bus: Option<String>, card: i32, device: &str) -> Result<Reservation, String> {
        let (given_up, until) = oneshot::channel();
        let (answer, answered) = mpsc::channel();
        let device = device.to_string();
        let thread = std::thread::Builder::new()
            .name("Music card reservation".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
                let Ok(runtime) = runtime else {
                    let _ = answer.send(Err("no runtime".to_string()));
                    return;
                };
                runtime.block_on(async {
                    match ask(bus, card, device).await {
                        Ok(connection) => {
                            let _ = answer.send(Ok(()));
                            let _ = until.await;
                            let _ = connection.release_name(name(card)).await;
                        }
                        Err(error) => {
                            let _ = answer.send(Err(error.to_string()));
                        }
                    }
                });
            })
            .map_err(|e| e.to_string())?;
        answered.recv().map_err(|e| e.to_string())??;
        Ok(Reservation {
            given_up: Some(given_up),
            thread: Some(thread),
        })
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        drop(self.given_up.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn name(card: i32) -> String {
    format!("{INTERFACE}.Audio{card}")
}

async fn ask(bus: Option<String>, card: i32, device: String) -> zbus::Result<Connection> {
    let connection = match bus {
        Some(address) => Builder::address(address.as_str()).build().await?,
        None => Connection::session().await?,
    };
    let path = format!("/org/freedesktop/ReserveDevice1/Audio{card}");
    connection.object_server().at(path.as_str(), Held { device }).await?;
    let alone = RequestNameFlags::DO_NOT_QUEUE;
    match connection.request_name_with_flags(name(card), alone).await {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => return Ok(connection),
        Ok(_) | Err(zbus::Error::NameTaken) => {}
        Err(error) => return Err(error),
    }
    let answer = connection
        .call_method(
            Some(name(card).as_str()),
            path.as_str(),
            Some(INTERFACE),
            "RequestRelease",
            &PRIORITY,
        )
        .await?;
    if !answer.body().deserialize::<bool>()? {
        return Err(zbus::Error::Failure("another app keeps it to itself".into()));
    }
    connection
        .request_name_with_flags(name(card), alone | RequestNameFlags::REPLACE_EXISTING)
        .await?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    use super::*;

    struct Bus {
        daemon: Child,
        address: String,
    }

    impl Bus {
        fn start() -> Bus {
            let mut daemon = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("dbus-daemon");
            let mut address = String::new();
            BufReader::new(daemon.stdout.take().unwrap())
                .read_line(&mut address)
                .unwrap();
            Bus {
                daemon,
                address: address.trim().to_string(),
            }
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    struct SoundServer {
        lets_go: bool,
    }

    #[zbus::interface(name = "org.freedesktop.ReserveDevice1")]
    impl SoundServer {
        async fn request_release(&self, _priority: i32, #[zbus(connection)] bus: &Connection) -> bool {
            if self.lets_go {
                let _ = bus.release_name(name(7)).await;
            }
            self.lets_go
        }
    }

    fn holding(bus: &Bus, lets_go: bool) -> (tokio::runtime::Runtime, Connection) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let connection = runtime
            .block_on(async {
                let path = "/org/freedesktop/ReserveDevice1/Audio7";
                Builder::address(bus.address.as_str())
                    .serve_at(path, SoundServer { lets_go })
                    .name(name(7))
                    .build()
                    .await
            })
            .unwrap();
        (runtime, connection)
    }

    fn owner_of(server: &(tokio::runtime::Runtime, Connection)) -> bool {
        server.0.block_on(async {
            let flags = RequestNameFlags::DO_NOT_QUEUE;
            server.1.request_name_with_flags(name(7), flags).await.is_ok()
        })
    }

    #[test]
    fn a_sound_server_lets_go_of_the_card_and_can_have_it_back() {
        let bus = Bus::start();
        let server = holding(&bus, true);
        let held = Reservation::take_on(Some(bus.address.clone()), 7, "DAC").unwrap();
        assert!(!owner_of(&server), "it is ours while music plays");
        drop(held);
        assert!(owner_of(&server), "given up, it is free again");
    }

    #[test]
    fn a_card_another_app_keeps_is_not_taken() {
        let bus = Bus::start();
        let _server = holding(&bus, false);
        let refused = Reservation::take_on(Some(bus.address.clone()), 7, "DAC").err().unwrap();
        assert!(refused.contains("another app keeps it to itself"), "{refused}");
    }
}
