use std::time::Instant;

use super::PlaybackController;

impl PlaybackController {
    pub fn flow_switched(&mut self) {
        self.log_command("DJ Flow switched");
        self.flowed.clear();
        if self.remote.is_some() {
            return;
        }
        if self.app.flows() {
            self.flow();
        } else if self.queue.unflow() {
            self.queue_reordered();
        }
    }

    /// Only songs that came since the last answer: those already put in order, and any the
    /// listener moved after that, stay.
    pub(super) fn flow(&mut self) {
        if self.remote.is_some() || self.is_flowing || !self.app.flows() {
            return;
        }
        let Some(asked) = self.queue.unflowed(&self.flowed) else {
            return;
        };
        self.is_flowing = true;
        let (app, list, started) = (self.app.clone(), self.queue.list_id(), Instant::now());
        let (after, count) = (asked.after.clone(), asked.ids.len());
        let mut ids = vec![asked.after];
        ids.extend(asked.ids);
        self.ask(
            move || app.smooth_order(&ids, &after).filter(|a| a.first() == Some(&after)),
            move |c, answer| {
                c.is_flowing = false;
                let Some(answer) = answer else {
                    c.log("guest dj", "DJ Flow: no answer from sonic, the order stays");
                    return;
                };
                if c.queue.list_id() != list {
                    c.flow();
                    return;
                }
                if !c.app.flows() || !c.queue.flow(&answer[1..]) {
                    return;
                }
                c.flowed = c.queue.flowing_ids();
                c.log(
                    "guest dj",
                    &format!(
                        "DJ Flow put {count} songs in order in {:.1} s",
                        started.elapsed().as_secs_f64()
                    ),
                );
                c.queue_reordered();
            },
        );
    }

    fn queue_reordered(&mut self) {
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }
}
