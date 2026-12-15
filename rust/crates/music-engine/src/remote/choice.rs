//! Which device a press of play takes the music from, kept apart from the network so it can be
//! tested.

use super::*;

/// Which device a press of play should take the music from, if any: the decision at the
/// heart of `Handoff`, kept apart from the network so it can be tested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffChoice {
    /// Another device is playing: take it over at its exact place, and pause it.
    TakeOver { peer: String },
    /// Another paired device was listened to last, and is paused: carry on from it.
    ContinueFrom { peer: String },
    /// The queue on the server is the newest, saved by a device not reachable directly.
    Server,
    /// This device's own queue is the newest: just play.
    Here,
}

/// `peers` are the devices that answered; `serverSavedAt` is when the server's queue was
/// saved by some other device, if it was; `localSavedAt` is this device's own. A second's
/// leeway, because two devices' clocks are never quite the same.
pub fn choose(peers: &[RemoteNow], server_saved_at: Option<Date>, local_saved_at: Option<Date>) -> HandoffChoice {
    let candidates: Vec<&RemoteNow> = peers.iter().filter(|peer| peer.count > 0).collect();
    let saved = |peer: &RemoteNow| peer.saved_at.unwrap_or_else(Date::distant_past);
    if let Some(playing) =
        candidates
            .iter()
            .filter(|peer| peer.state.is_playing)
            .fold(None::<&&RemoteNow>, |best, peer| match best {
                Some(best) if saved(best) >= saved(peer) => Some(best),
                _ => Some(peer),
            })
    {
        return HandoffChoice::TakeOver {
            peer: playing.id.clone(),
        };
    }
    let local = local_saved_at.unwrap_or_else(Date::distant_past);
    // The newest peer's saved time, first among equals.
    let mut newest_peer: Option<(String, Date)> = None;
    for peer in candidates
        .iter()
        .filter_map(|peer| peer.saved_at.map(|at| (peer.id.clone(), at)))
    {
        let better = newest_peer.as_ref().is_none_or(|(_, kept)| peer.1 > *kept);
        if better {
            newest_peer = Some(peer);
        }
    }
    let peer_is_newer = newest_peer.as_ref().is_some_and(|(_, at)| *at > local.adding(1.0));
    let server_is_newer = server_saved_at.is_some_and(|at| at > local.adding(1.0));
    match (peer_is_newer, server_is_newer) {
        (true, true) => {
            // The same pause usually lands in both; the device itself has the exact one.
            let server = server_saved_at.unwrap();
            let (peer, at) = newest_peer.unwrap();
            if server > at.adding(5.0) {
                HandoffChoice::Server
            } else {
                HandoffChoice::ContinueFrom { peer }
            }
        }
        (true, false) => HandoffChoice::ContinueFrom {
            peer: newest_peer.unwrap().0,
        },
        (false, true) => HandoffChoice::Server,
        (false, false) => HandoffChoice::Here,
    }
}
