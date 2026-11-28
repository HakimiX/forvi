//! Background scan worker: at most one scan in flight.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::output;
use crate::probe::Probe;
use crate::report::Report;
use crate::scan::{self, ScanOptions};

pub type ScanResult = Result<Arc<Report>, super::app::Failure>;

pub struct Worker {
    requests: Sender<()>,
    pub results: Receiver<ScanResult>,
}

impl Worker {
    pub fn start(opts: ScanOptions, probe: Arc<dyn Probe>) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<()>();
        let (res_tx, res_rx) = mpsc::channel::<ScanResult>();
        thread::Builder::new()
            .name("forvi-scan".into())
            .spawn(move || {
                while req_rx.recv().is_ok() {
                    // Coalesce requests that queued up during the last scan.
                    while req_rx.try_recv().is_ok() {}
                    let result = scan::scan(&opts, Arc::clone(&probe))
                        .map(Arc::new)
                        .map_err(|e| super::app::Failure {
                            kind: e.kind(),
                            message: output::text::error(&e),
                        });
                    if res_tx.send(result).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn scan worker");
        Self {
            requests: req_tx,
            results: res_rx,
        }
    }

    pub fn request(&self) {
        let _ = self.requests.send(());
    }
}
