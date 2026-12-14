//! A command from another device, written to the log with where it came from: a skip the
//! log cannot explain is a skip nobody can fix.

use super::RemoteCommand;

/// One line in the log for `command`, sent by `from`.
pub fn note(command: &RemoteCommand, from: &str) {
    music_player::log::record("remote", &format!("{} from {from}", describe(command)));
}

/// The command in a few words: "next", "seek 83.0 s", "jump to number 4", "playSongs, 12 songs".
pub fn describe(command: &RemoteCommand) -> String {
    let mut text = serde_json::to_value(command.action)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default();
    if let Some(seconds) = command.seconds {
        text.push_str(&format!(" {seconds:.1} s"));
    }
    if let Some(value) = command.value {
        text.push_str(&format!(" to {value}"));
    }
    if let Some(index) = command.index {
        text.push_str(&format!(" at number {}", index + 1));
    }
    if let Some(songs) = &command.songs {
        text.push_str(&format!(", {} songs", songs.len()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::Action;

    #[test]
    fn a_command_is_described_with_what_it_carries() {
        assert_eq!(describe(&RemoteCommand::new(Action::Next)), "next");
        assert_eq!(describe(&RemoteCommand::at(Action::Jump, 3, None)), "jump at number 4");
        let mut seek = RemoteCommand::new(Action::Seek);
        seek.seconds = Some(83.0);
        assert_eq!(describe(&seek), "seek 83.0 s");
    }
}
