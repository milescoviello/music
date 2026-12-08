Read rust/PORT.md first (the plan, the rules, safety, how to work together), then this brief, then keep
rust/progress/<your slug>.md current. You are one of four agents porting The owner's Music app (iPhone + Linux) to Rust.
The Swift code is the spec: everything must end up looking and acting the same. You have a lot of freedom in HOW you
build your part: pick crates, structure modules, write the tests you need. Port faithfully, test hard, commit often
(small commits with clear messages) on your branch. When your list is done, keep going: harden, add tests, help the
other agents, then report done with `wsx status set done --message "..."` and a summary in your progress file.
