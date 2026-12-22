use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send>;

pub fn on_gtk(job: impl FnOnce() + Send + 'static) {
    static JOBS: OnceLock<Mutex<mpsc::Sender<(Job, mpsc::Sender<bool>)>>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(Job, mpsc::Sender<bool>)>();
        std::thread::spawn(move || {
            gtk4::init().expect("GTK needs a display: run the tests under xvfb-run");
            for (job, done) in rx {
                let passed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_ok();
                let _ = done.send(passed);
            }
        });
        Mutex::new(tx)
    });
    let (done, finished) = mpsc::channel();
    jobs.lock().unwrap().send((Box::new(job), done)).unwrap();
    assert!(finished.recv().unwrap(), "the test failed on the GTK thread");
}
