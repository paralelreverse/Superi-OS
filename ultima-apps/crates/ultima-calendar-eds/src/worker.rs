//! [`EdsClient`] on a dedicated thread, for synchronous callers.
//!
//! GUI toolkits such as iced run `update()` outside any async runtime, and an app may
//! not want to block its own runtime on D-Bus. `EdsHandle` owns a thread with a
//! single-threaded tokio runtime and one EDS connection; calls are queued to it and
//! the caller waits for the reply with a timeout.

use std::future::Future;
use std::sync::mpsc;
use std::time::Duration;

use crate::client::{EdsClient, Error, Result};

type Job = Box<dyn FnOnce(&tokio::runtime::Runtime, &mut Option<EdsClient>) + Send>;

/// A handle to the EDS worker thread. Cheap to clone; the thread exits when the
/// last handle is dropped.
#[derive(Clone)]
pub struct EdsHandle {
    jobs: mpsc::Sender<Job>,
}

impl EdsHandle {
    /// Start the worker thread. It connects on first use, and reconnects after a
    /// call fails with a D-Bus error.
    pub fn spawn() -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (jobs, queue) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("ultima-eds".into())
            .spawn(move || {
                let mut client = None;
                for job in queue {
                    job(&runtime, &mut client);
                }
            })?;
        Ok(Self { jobs })
    }

    /// Run `f` with the client on the worker thread and wait up to `timeout`.
    pub fn call<R, F, Fut>(&self, timeout: Duration, f: F) -> Result<R>
    where
        F: FnOnce(EdsClient) -> Fut + Send + 'static,
        Fut: Future<Output = Result<R>>,
        R: Send + 'static,
    {
        let (reply, answer) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |runtime, slot| {
            let result = (|| {
                let client = match slot {
                    Some(client) => client.clone(),
                    None => {
                        let client = runtime.block_on(EdsClient::connect())?;
                        *slot = Some(client.clone());
                        client
                    }
                };
                let result = runtime.block_on(f(client));
                if matches!(result, Err(Error::Bus(_))) {
                    // The bus or a backend may have restarted: reconnect next time.
                    *slot = None;
                }
                result
            })();
            let _ = reply.send(result);
        });
        self.jobs
            .send(job)
            .map_err(|_| Error::Unavailable("the EDS worker thread stopped".into()))?;
        match answer.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err(Error::Unavailable(format!("no reply within {timeout:?}")))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(Error::Unavailable("the EDS worker thread stopped".into()))
            }
        }
    }
}
