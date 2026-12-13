//! Keep volume presses off the network/Bluetooth status worker. Consecutive
//! steps in the same direction can be applied with one PipeWire transaction.
use std::{
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub(super) struct Mixer {
    input: SyncSender<i32>,
    queued: Arc<AtomicUsize>,
    error: Arc<AtomicBool>,
}
impl Mixer {
    pub fn new() -> Self {
        let (input, rx) = mpsc::sync_channel::<i32>(32);
        let queued = Arc::new(AtomicUsize::new(0));
        let error = Arc::new(AtomicBool::new(false));
        let (left, failed) = (queued.clone(), error.clone());
        thread::spawn(move || {
            let mut next = None;
            while let Some(mut action) = next.take().or_else(|| rx.recv().ok()) {
                let mut count = 1;
                while let Ok(step) = rx.try_recv() {
                    if step == 0 || action.signum() != step.signum() {
                        next = Some(step);
                        break;
                    }
                    action += step;
                    count += 1;
                }
                if !apply(action) {
                    failed.store(true, Ordering::Release)
                }
                left.fetch_sub(count, Ordering::Release);
            }
        });
        Self {
            input,
            queued,
            error,
        }
    }
    pub fn send(&self, step: i32) -> bool {
        self.queued.fetch_add(1, Ordering::Relaxed);
        if self.input.try_send(step).is_err() {
            self.queued.fetch_sub(1, Ordering::Relaxed);
            return false;
        }
        true
    }
    pub fn busy(&self) -> bool {
        self.queued.load(Ordering::Acquire) > 0
    }
    pub fn failed(&self) -> bool {
        self.error.swap(false, Ordering::AcqRel)
    }
}

fn apply(step: i32) -> bool {
    let mut cmd = Command::new("wpctl");
    let sink = "@DEFAULT_AUDIO_SINK@";
    if step == 0 {
        cmd.args(["set-mute", sink, "toggle"]);
    } else {
        cmd.args(["set-volume", "-l", "1", sink]).arg(format!(
            "{}%{}",
            step.abs().min(100),
            if step > 0 { "+" } else { "-" }
        ));
    }
    let Ok(mut child) = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if start.elapsed() < Duration::from_secs(2) => {
                thread::sleep(Duration::from_millis(4))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}
